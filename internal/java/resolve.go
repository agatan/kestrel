package java

// Port of crates/kestrel_java/src/source/resolve.rs: upstream java-direct's
// resolution/{JavaScopeContext,JavaScopeResolver,JavaTypeResolver,JavaInheritedClassResolver}.kt
// and the name lookup of util/ConstantEvaluator.kt (Kotlin project, Apache License 2.0).
// Classes are identified by ClassId and probed through the session.

import (
	"slices"

	"github.com/agatan/kestrel/internal/java/syntax"
	"github.com/agatan/kestrel/internal/sema"
)

type tpEntry struct {
	name sema.Name
	ref  TypeParameterRef
}

// scope is JavaResolutionContext = file context + JavaScopeContext.
type scope struct {
	file *ParsedFile
	// containing is the innermost enclosing class (0: none).
	containing sema.ClassId
	// own are the HIGH priority type parameters (own, and non-static outer classes'); later
	// entries shadow earlier ones.
	own []tpEntry
	// inherited are the LOW priority type parameters of outer classes seen from static nested
	// classes (a PSI parity quirk java-direct keeps, KT-87797).
	inherited []tpEntry
}

func fileScope(f *ParsedFile) *scope { return &scope{file: f} }

func effectivelyStaticNested(d *syntax.TypeDecl) bool {
	if d.Modifiers.Has(syntax.ModStatic) {
		return true
	}
	switch d.Kind {
	case syntax.DeclInterface, syntax.DeclAnnotation, syntax.DeclEnum, syntax.DeclRecord:
		return true
	}
	return false
}

func appendRefs(list []tpEntry, owner TypeParameterOwner, tps []syntax.TypeParameterAst) []tpEntry {
	if len(tps) == 0 {
		return list
	}
	out := make([]tpEntry, len(list), len(list)+len(tps))
	copy(out, list)
	for _, tp := range tps {
		out = append(out, tpEntry{tp.Name.Name, TypeParameterRef{Owner: owner, Name: tp.Name.Name}})
	}
	return out
}

// classResolutionScope is JavaClassOverAst.resolutionContext: the context the class was
// created in.
func classResolutionScope(r *sourceClassRef) *scope {
	if r.outer == nil {
		return fileScope(r.file)
	}
	sc := *classResolutionScope(r.outer)
	sc.containing = r.outer.id
	owner := TypeParameterOwner{Kind: OwnerClass, Class: r.outer.id}
	if effectivelyStaticNested(r.decl) {
		sc.inherited = appendRefs(sc.inherited, owner, r.outer.decl.TypeParameters)
	} else {
		sc.own = appendRefs(sc.own, owner, r.outer.decl.TypeParameters)
	}
	return &sc
}

// memberScope is JavaClassOverAst.memberResolutionContext.
func memberScope(r *sourceClassRef) *scope {
	sc := supertypeScope(r)
	sc.containing = r.id
	return sc
}

// supertypeScope is where extends/implements/permits clauses are resolved. Deviation from
// java-direct, which uses the member scope: like javac (and PSI), a class's own member types,
// declared or inherited, are not in scope in its own supertype clauses (e.g. JDK's
// Nodes.InternalNodeSpliterator.OfInt extends OfPrimitive<...> denotes the enclosing class's
// OfPrimitive, not the inherited Spliterator.OfPrimitive).
func supertypeScope(r *sourceClassRef) *scope {
	sc := *classResolutionScope(r)
	sc.own = appendRefs(sc.own, TypeParameterOwner{Kind: OwnerClass, Class: r.id}, r.decl.TypeParameters)
	return &sc
}

func (sc *scope) withOwnTypeParameters(tps []syntax.TypeParameterAst, owner TypeParameterOwner) *scope {
	if len(tps) == 0 {
		return sc
	}
	c := *sc
	c.own = appendRefs(c.own, owner, tps)
	return &c
}

func (sc *scope) pkg() sema.FqName { return sc.file.Package }

func findTP(list []tpEntry, name sema.Name) (TypeParameterRef, bool) {
	for i := len(list) - 1; i >= 0; i-- {
		if list[i].name == name {
			return list[i].ref, true
		}
	}
	return TypeParameterRef{}, false
}

func outerOf(id sema.ClassId) sema.ClassId {
	if o, ok := id.Outer(); ok {
		return o
	}
	return 0
}

// resolveClassifier is JavaClassifierTypeOverAst.computeClassifier (ok false: unresolved).
func (rs *resolver) resolveClassifier(sc *scope, parts []sema.Name) (Classifier, bool, error) {
	if len(parts) == 1 {
		name := parts[0]
		if tp, ok := findTP(sc.own, name); ok {
			return Classifier{Kind: ClassifierTypeParameter, Param: tp}, true, nil
		}
		id, err := rs.resolveLocal(sc, name, true)
		if err != nil || id != 0 {
			return Classifier{Kind: ClassifierClass, Class: id}, id != 0, err
		}
		if tp, ok := findTP(sc.inherited, name); ok {
			return Classifier{Kind: ClassifierTypeParameter, Param: tp}, true, nil
		}
		id, err = rs.resolveImported(sc, name, true)
		return Classifier{Kind: ClassifierClass, Class: id}, id != 0, err
	}
	id, err := rs.resolve(sc, parts)
	return Classifier{Kind: ClassifierClass, Class: id}, id != 0, err
}

// resolve resolves a type name to a class id (0: none).
func (rs *resolver) resolve(sc *scope, parts []sema.Name) (sema.ClassId, error) {
	return rs.resolveWith(sc, parts, true)
}

func (rs *resolver) resolveWith(sc *scope, parts []sema.Name, full bool) (sema.ClassId, error) {
	switch len(parts) {
	case 0:
		return 0, nil
	case 1:
		return rs.simpleName(sc, parts[0], full)
	}
	return rs.qualifiedName(sc, parts, full)
}

// simpleName is resolveSimpleNameToClassIdImpl: the JLS 6.4.1 shadowing ladder.
func (rs *resolver) simpleName(sc *scope, name sema.Name, full bool) (sema.ClassId, error) {
	id, err := rs.resolveLocal(sc, name, full)
	if err != nil || id != 0 {
		return id, err
	}
	return rs.resolveImported(sc, name, full)
}

// resolveLocal is steps 1-2: member types of the enclosing classes (declared, then inherited,
// level by level), then same-file top-level types.
func (rs *resolver) resolveLocal(sc *scope, name sema.Name, full bool) (sema.ClassId, error) {
	s := rs.s
	for c := sc.containing; c != 0; c = outerOf(c) {
		declared := c.Nested(name)
		ok, err := s.ClassExists(declared)
		if err != nil || ok {
			return declared, err
		}
		if full {
			id, err := rs.inheritedMemberType(sc, name, c)
			if err != nil || id != 0 {
				return id, err
			}
		}
	}
	if sc.file.topLevelType(name) != nil {
		id := sema.TopLevelClassId(sc.pkg(), name)
		ok, err := s.ClassExists(id)
		if err != nil || ok {
			return id, err
		}
	}
	return 0, nil
}

// resolveImported is steps 3-9: single-type imports, single-static imports, same package,
// java.lang, on-demand imports, module imports, static on-demand imports.
func (rs *resolver) resolveImported(sc *scope, name sema.Name, full bool) (sema.ClassId, error) {
	s := rs.s
	im := &sc.file.imports
	if fq, ok := im.simple[name]; ok {
		id, err := rs.resolveAsClassId(fq)
		if err != nil || id != 0 {
			return id, err
		}
	}
	if fq, ok := im.staticSingle[name]; ok {
		id, err := rs.resolveAsClassId(fq)
		if err != nil || id != 0 {
			return id, err
		}
	}
	samePackage := sema.TopLevelClassId(sc.pkg(), name)
	if ok, err := s.ClassExists(samePackage); err != nil || ok {
		return samePackage, err
	}
	jl := sema.TopLevelClassId(fqJavaLang, name)
	if ok, err := s.ClassExists(jl); err != nil || ok {
		return jl, err
	}
	var found sema.ClassId
	for _, star := range im.typeStar {
		candidate := sema.TopLevelClassId(star, name)
		var hit sema.ClassId
		ok, err := rs.existsAndImportable(sc, candidate)
		if err != nil {
			return 0, err
		}
		if ok {
			hit = candidate
		} else {
			// `import a.D.*` where a.D is a class.
			outer, err := rs.resolveAsClassId(star)
			if err != nil {
				return 0, err
			}
			if outer != 0 {
				ok, err := rs.existsAndImportable(sc, outer.Nested(name))
				if err != nil {
					return 0, err
				}
				if ok {
					hit = outer.Nested(name)
				}
			}
		}
		if hit != 0 {
			if found != 0 && found != hit {
				found = 0
				break // ambiguous
			}
			found = hit
		}
	}
	if found != 0 {
		return found, nil
	}
modules:
	for _, module := range im.modules {
		for _, p := range s.ModulePackages(module) {
			candidate := sema.TopLevelClassId(p, name)
			ok, err := rs.existsAndImportable(sc, candidate)
			if err != nil {
				return 0, err
			}
			if ok {
				if found != 0 && found != candidate {
					found = 0
					break modules
				}
				found = candidate
			}
		}
	}
	if found != 0 {
		return found, nil
	}
	for _, outerFq := range im.staticStar {
		outer, err := rs.resolveAsClassId(outerFq)
		if err != nil {
			return 0, err
		}
		if outer == 0 {
			continue
		}
		declared := outer.Nested(name)
		// Static members include inherited member types (JLS 7.5.4), e.g. javac's
		// `import static ...UninitializedType.*` bringing PoolConstant.LoadableConstant.
		// Deviation from java-direct, which only probes declared ones.
		nested := declared
		ok, err := s.ClassExists(declared)
		if err != nil {
			return 0, err
		}
		if !ok {
			if !full {
				continue
			}
			if nested, err = rs.inheritedMemberType(sc, name, outer); err != nil {
				return 0, err
			}
			if nested == 0 {
				continue
			}
		}
		imp, err := rs.isImportable(sc, nested)
		if err != nil {
			return 0, err
		}
		if imp {
			if !full {
				return nested, nil
			}
			if found != 0 && found != nested {
				return 0, nil
			}
			found = nested
		}
	}
	return found, nil
}

func (rs *resolver) existsAndImportable(sc *scope, id sema.ClassId) (bool, error) {
	ok, err := rs.s.ClassExists(id)
	if err != nil || !ok {
		return false, err
	}
	return rs.isImportable(sc, id)
}

// isImportable: on-demand imports only import accessible types (JLS 7.5.2): an inaccessible
// same-named class (e.g. package-private java.io.FileSystem next to java.nio.file.FileSystem)
// is no ambiguity. Deviation from java-direct, which probes existence only.
func (rs *resolver) isImportable(sc *scope, id sema.ClassId) (bool, error) {
	sh, err := rs.s.ClassShape(id)
	if err != nil || sh == nil {
		return sh == nil && err == nil, err
	}
	switch sh.Visibility {
	case VisPublic:
		return true, nil
	case VisPrivate:
		return false, nil
	}
	return id.Package() == sc.pkg(), nil
}

// qualifiedName is resolveQualifiedNameToClassIdFromParts (JLS 6.5.4/6.5.5): leftmost type,
// then member types.
func (rs *resolver) qualifiedName(sc *scope, parts []sema.Name, full bool) (sema.ClassId, error) {
	s := rs.s
	leftmost, err := rs.simpleName(sc, parts[0], full)
	if err != nil {
		return 0, err
	}
	next := 1
	for leftmost == 0 && next < len(parts) {
		candidate := sema.TopLevelClassId(namesFq(parts[:next]), parts[next])
		ok, err := s.ClassExists(candidate)
		if err != nil {
			return 0, err
		}
		if ok {
			leftmost = candidate
		}
		next++
	}
	if leftmost == 0 {
		return 0, nil
	}
	outer := leftmost
	for ; next < len(parts); next++ {
		declared := outer.Nested(parts[next])
		ok, err := s.ClassExists(declared)
		if err != nil {
			return 0, err
		}
		switch {
		case ok:
			outer = declared
		case full:
			if outer, err = rs.inheritedMemberType(sc, parts[next], outer); err != nil || outer == 0 {
				return 0, err
			}
		default:
			return 0, nil
		}
	}
	return outer, nil
}

// resolveAsClassId tries every package/class split, longest package first.
func (rs *resolver) resolveAsClassId(fq sema.FqName) (sema.ClassId, error) {
	if fq.IsRoot() {
		return 0, nil
	}
	seg := fq.Segments()
	for start := len(seg) - 1; start >= 0; start-- {
		id := sema.NewClassId(namesFq(seg[:start]), namesFq(seg[start:]), false)
		ok, err := rs.s.ClassExists(id)
		if err != nil || ok {
			return id, err
		}
	}
	return 0, nil
}

func typeAstNames(t *syntax.TypeAst) ([]sema.Name, bool) {
	if t.Kind != syntax.TyClass {
		return nil, false
	}
	out := make([]sema.Name, len(t.Parts))
	for i := range t.Parts {
		out[i] = t.Parts[i].Name.Name
	}
	return out, true
}

// inheritedMemberType is resolveInheritedInnerClassToClassId: a member type named name
// inherited by containing. The containing class's own supertypes are resolved from their
// written names (without the inherited lookup, so that a class's supertypes can be resolved in
// its own scope), the rest of the hierarchy through resolved supertypes.
func (rs *resolver) inheritedMemberType(sc *scope, name sema.Name, containing sema.ClassId) (sema.ClassId, error) {
	var initial []sema.ClassId
	// Deviation from java-direct, which always re-resolves a source class's supertypes from
	// their written names without the inherited lookup (missing e.g. a superclass that is
	// itself an inherited member type): resolved supertypes are used unless they are being
	// computed.
	sts, known, err := rs.supertypes(containing)
	if err != nil {
		return 0, err
	}
	if known {
		for i := range sts {
			if sts[i].Classifier.Kind == ClassifierClass {
				initial = append(initial, sts[i].Classifier.Class)
			}
		}
	} else {
		r, err := rs.s.sourceClass(containing)
		if err != nil {
			return 0, err
		}
		if r != nil {
			cs := classResolutionScope(r)
			for _, st := range supertypeRefs(r.decl) {
				if st.written == nil {
					initial = append(initial, st.implicit)
					continue
				}
				if parts, ok := typeAstNames(st.written); ok {
					id, err := rs.resolveWith(cs, parts, false)
					if err != nil {
						return 0, err
					}
					if id != 0 {
						initial = append(initial, id)
					}
				}
			}
		}
	}
	return rs.walkSupertypesForMemberType(sc, name, initial)
}

func (rs *resolver) walkSupertypesForMemberType(sc *scope, name sema.Name, level []sema.ClassId) (sema.ClassId, error) {
	visited := map[sema.ClassId]struct{}{}
	var found sema.ClassId
	for len(level) > 0 {
		var next []sema.ClassId
		for _, ancestor := range level {
			if _, ok := visited[ancestor]; ok {
				continue
			}
			visited[ancestor] = struct{}{}
			inner := ancestor.Nested(name)
			ok, err := rs.s.ClassExists(inner)
			if err != nil {
				return 0, err
			}
			if ok {
				// An inaccessible member type is not inherited, but it still hides same-named
				// member types of the ancestor's own supertypes (JLS 8.5; e.g. the private
				// WeakHashMap.Entry hides Map.Entry). Deviation from java-direct, which keeps
				// searching above it.
				acc, err := rs.isInheritedMemberTypeAccessible(sc, inner)
				if err != nil {
					return 0, err
				}
				if acc {
					if found != 0 && found != inner {
						return 0, nil
					}
					found = inner
				}
			} else {
				// Expand even when a sibling matched, to detect a conflicting deeper match.
				ids, err := rs.directSupertypeIds(ancestor)
				if err != nil {
					return 0, err
				}
				next = append(next, ids...)
			}
		}
		level = next
	}
	return found, nil
}

func (rs *resolver) isInheritedMemberTypeAccessible(sc *scope, inner sema.ClassId) (bool, error) {
	sh, err := rs.s.ClassShape(inner)
	if err != nil || sh == nil {
		return sh == nil && err == nil, err
	}
	switch sh.Visibility {
	case VisPrivate:
		return false, nil
	case VisPackage:
		return inner.Package() == sc.pkg(), nil
	case VisProtectedAndPackage, VisProtectedStatic:
		if inner.Package() == sc.pkg() {
			return true, nil
		}
		declaring, ok := inner.Outer()
		if !ok {
			return true, nil
		}
		for c := sc.containing; c != 0; c = outerOf(c) {
			sub, err := rs.isSubclassOf(c, declaring)
			if err != nil || sub {
				return sub, err
			}
		}
		return false, nil
	}
	return true, nil
}

func (rs *resolver) isSubclassOf(class, superclass sema.ClassId) (bool, error) {
	if class == superclass {
		return true, nil
	}
	visited := map[sema.ClassId]struct{}{class: {}}
	ids, err := rs.directSupertypeIds(class)
	if err != nil {
		return false, err
	}
	level := slices.Clone(ids)
	for len(level) > 0 {
		var next []sema.ClassId
		for _, a := range level {
			if a == superclass {
				return true, nil
			}
			if _, ok := visited[a]; !ok {
				visited[a] = struct{}{}
				ids, err := rs.directSupertypeIds(a)
				if err != nil {
					return false, err
				}
				next = append(next, ids...)
			}
		}
		level = next
	}
	return false, nil
}

// ---------------------------------------------------------------------------- constants

// evaluateConstant evaluates a constant expression in sc (JLS 15.29), resolving constant names
// per JLS 6.5.6.
func (rs *resolver) evaluateConstant(sc *scope, e *syntax.Expr) (*Constant, error) {
	return evaluateConstant(sc.file.Text, e, func(parts []sema.Name) (*Constant, error) { return rs.constantName(sc, parts) })
}

func (rs *resolver) constantName(sc *scope, parts []sema.Name) (*Constant, error) {
	field, qualifier := parts[len(parts)-1], parts[:len(parts)-1]
	if len(qualifier) > 0 {
		class, err := rs.resolve(sc, qualifier)
		if err != nil || class == 0 {
			return nil, err
		}
		return rs.fieldInHierarchy(class, field)
	}
	// Fields of the enclosing classes (declared or inherited), innermost first.
	for c := sc.containing; c != 0; c = outerOf(c) {
		owner, err := rs.fieldOwner(c, field)
		if err != nil {
			return nil, err
		}
		if owner != 0 {
			return rs.constantValue(owner, field)
		}
	}
	im := &sc.file.imports
	if fq, ok := im.staticSingle[field]; ok {
		if p, ok := fq.Parent(); ok {
			class, err := rs.resolveAsClassId(p)
			if err != nil {
				return nil, err
			}
			if class != 0 {
				return rs.fieldInHierarchy(class, field)
			}
		}
	}
	for _, star := range im.staticStar {
		class, err := rs.resolveAsClassId(star)
		if err != nil {
			return nil, err
		}
		if class == 0 {
			continue
		}
		owner, err := rs.fieldOwner(class, field)
		if err != nil {
			return nil, err
		}
		if owner != 0 {
			return rs.constantValue(owner, field)
		}
	}
	return nil, nil
}

// staticStarFieldOwner is the class a static on-demand import brings field name from (for
// enum entries written as bare names).
func (rs *resolver) staticStarFieldOwner(sc *scope, name sema.Name) (sema.ClassId, error) {
	for _, star := range sc.file.imports.staticStar {
		class, err := rs.resolveAsClassId(star)
		if err != nil {
			return 0, err
		}
		if class == 0 {
			continue
		}
		owner, err := rs.fieldOwner(class, name)
		if err != nil {
			return 0, err
		}
		if owner != 0 {
			return class, nil
		}
	}
	return 0, nil
}

func (rs *resolver) fieldInHierarchy(class sema.ClassId, field sema.Name) (*Constant, error) {
	owner, err := rs.fieldOwner(class, field)
	if err != nil {
		return nil, err
	}
	if owner != 0 {
		return rs.constantValue(owner, field)
	}
	// Kotlin const vals are not seen as declared fields by every provider.
	return rs.constantValue(class, field)
}

// fieldOwner is the class declaring field name as a member of class (declared or inherited,
// BFS; 0: none).
func (rs *resolver) fieldOwner(class sema.ClassId, name sema.Name) (sema.ClassId, error) {
	visited := map[sema.ClassId]struct{}{}
	level := []sema.ClassId{class}
	for len(level) > 0 {
		var next []sema.ClassId
		for _, c := range level {
			if _, ok := visited[c]; ok {
				continue
			}
			visited[c] = struct{}{}
			ok, err := rs.s.DeclaresField(c, name)
			if err != nil || ok {
				return c, err
			}
			ids, err := rs.directSupertypeIds(c)
			if err != nil {
				return 0, err
			}
			next = append(next, ids...)
		}
		level = next
	}
	return 0, nil
}
