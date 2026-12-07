package resolver

// Port of phases/imports.rs: the IMPORTS phase (FirImportResolveTransformer) and the import
// checkers (FirImportsChecker, FirUnresolvedInMiddleOfImportChecker).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/library"
	"github.com/agatan/kestrel/internal/sema"
)

// ResolvedImport is FirResolvedImport.
type ResolvedImport struct {
	// Source is the source of the import directive.
	Source         sema.Source
	ImportedFqName sema.FqName
	IsAllUnder     bool
	// Alias is 0 without alias.
	Alias         sema.Name
	PackageFqName sema.FqName
	// RelativeParentClassName is 0 when the import names a package member.
	RelativeParentClassName sema.FqName
}

// ResolvedParentClassId is resolvedParentClassId.
func (i *ResolvedImport) ResolvedParentClassId() (sema.ClassId, bool) {
	if i.RelativeParentClassName == 0 {
		return 0, false
	}
	return sema.NewClassId(i.PackageFqName, i.RelativeParentClassName, false), true
}

// ImportedName is importedName (false for star imports).
func (i *ResolvedImport) ImportedName() (sema.Name, bool) {
	if i.IsAllUnder || i.ImportedFqName.IsRoot() {
		return 0, false
	}
	return i.ImportedFqName.ShortName(), true
}

// FileImports are the resolved imports of one file (unresolvable directives are dropped, as
// non-FirResolvedImports are ignored by the importing scopes).
type FileImports struct {
	Imports []ResolvedImport
}

// FindLongestExistingPackage is findLongestExistingPackage: (package, relative class name; 0
// when the whole name is a package).
func FindLongestExistingPackage(r *Resolver, session sema.SessionId, fq sema.FqName) (sema.FqName, sema.FqName) {
	segments := fq.Segments()
	current := fq
	prefix := len(segments)
	for !current.IsRoot() && prefix > 0 {
		if r.HasPackage(session, current) {
			break
		}
		current, _ = current.Parent()
		prefix--
	}
	if current == fq {
		return current, 0
	}
	return current, sema.FqNameOf(segments[prefix:]...)
}

// ResolveImport is FirImportResolveTransformer.transformImport.
func ResolveImport(r *Resolver, session sema.SessionId, source sema.Source, fq sema.FqName, isAllUnder bool, alias sema.Name) (ResolvedImport, bool) {
	if fq.IsRoot() {
		return ResolvedImport{}, false
	}
	parent := fq
	if !isAllUnder {
		parent, _ = fq.Parent()
	}
	pkg, rel := FindLongestExistingPackage(r, session, parent)
	return ResolvedImport{Source: source, ImportedFqName: fq, IsAllUnder: isAllUnder, Alias: alias, PackageFqName: pkg, RelativeParentClassName: rel}, true
}

// FileImportsOf are the resolved imports of a file (IMPORTS phase), computed on first use.
func FileImportsOf(r *Resolver, session sema.SessionId, fileIdx uint32) *FileImports {
	s := r.Session(session)
	slot := &s.imports[fileIdx]
	if v, ok := slot.Get(); ok {
		return v
	}
	file := s.File(fileIdx)
	imports := &FileImports{}
	for _, i := range file.Imports {
		if i.FqName == 0 {
			continue
		}
		if ri, ok := ResolveImport(r, session, i.Source, i.FqName, i.IsAllUnder, i.Alias); ok {
			imports.Imports = append(imports.Imports, ri)
		}
	}
	slot.Set(imports)
	imports, _ = slot.Get()
	return imports
}

func isSingleton(r *Resolver, sym sema.ClassSymbol) bool {
	k, ok := r.ClassKind(sym)
	return ok && (k == sema.KindObject || k == sema.KindEnumEntry)
}

type importStatus uint8

const (
	importOk importStatus = iota
	importInvisible
	importCannotBeImported
	importUnresolved
)

// walkMembers calls f on the declared members named name of sym, then on the members of its
// supertypes (an approximation of unsubstitutedScope without overrides), until f returns true;
// it reports whether f did. Supertypes are only loaded when the walk gets to them.
func walkMembers(r *Resolver, session sema.SessionId, sym sema.ClassSymbol, name sema.Name, visited *[]sema.ClassSymbol, f func(sema.CallableSymbol) bool) bool {
	for _, v := range *visited {
		if v == sym {
			return false
		}
	}
	*visited = append(*visited, sym)
	if m, ok := firjava.ClassMembers(sym); ok {
		for _, c := range m.Callables[name] {
			if f(c) {
				return true
			}
		}
		for _, c := range m.StaticCallables[name] {
			if f(c) {
				return true
			}
		}
	}
	for _, st := range r.Supertypes(sym) {
		if st.Kind() != sema.KClass {
			continue
		}
		if c, ok := r.ClassLike(session, st.ClassId()); ok {
			if c, ok := fullyExpandedClass(r, session, c); ok {
				if walkMembers(r, session, c, name, visited, f) {
					return true
				}
			}
		}
	}
	return false
}

func isStaticCallable(r *Resolver, c sema.CallableSymbol) bool {
	d := c.Data()
	if d.Kind == sema.CallableEnumEntry {
		return true
	}
	if st, ok := d.Status.Get(); ok {
		return st.Has(sema.StatusStatic)
	}
	if d.Origin.Kind == sema.OriginSource {
		return r.HirFile(d.Origin.File).Arena.Decl(d.Origin.Decl).Modifiers.Has(hir.ModStatic)
	}
	return false
}

// importStatusOfCallableMembers is getImportStatusOfCallableMembers.
func importStatusOfCallableMembers(r *Resolver, session sema.SessionId, file sema.FileId, sym sema.ClassSymbol, name sema.Name) (importStatus, sema.CallableSymbol) {
	singleton := isSingleton(r, sym)
	applicable := func(c sema.CallableSymbol) bool { return singleton || isStaticCallable(r, c) }
	var visited []sema.ClassSymbol
	var last sema.CallableSymbol
	ok := walkMembers(r, session, sym, name, &visited, func(c sema.CallableSymbol) bool {
		if IsCallableVisibleInImport(r, session, file, c) && applicable(c) {
			return true
		}
		last = c
		return false
	})
	if ok {
		return importOk, 0
	}
	switch {
	case last == 0:
		return importUnresolved, 0
	case applicable(last):
		return importInvisible, last
	}
	return importCannotBeImported, 0
}

// invisible is INVISIBLE_REFERENCE(symbol, visibility, containing class).
func invisible(r *Resolver, session sema.SessionId, file sema.FileId, source sema.Source, symbol Sym, p Positioning) Diagnostic {
	return ErrorDiagnostic(file, source, p, "INVISIBLE_REFERENCE", InvisibleReferenceArgs(r, session, symbol)...)
}

var requiresOptInId = sema.ParseClassId("kotlin/RequiresOptIn")

func segment(n uint32) Positioning { return Positioning{Kind: PositionImportSegmentFromLast, N: n} }

// CheckImports is FirImportsChecker + FirUnresolvedInMiddleOfImportChecker for one file.
func CheckImports(r *Resolver, session sema.SessionId, fileIdx uint32) []Diagnostic {
	return checkImports(r, session, fileIdx, importsAll)
}

// ImportCheckPart selects the imports CheckImportsPart checks.
type ImportCheckPart uint8

const (
	importsAll ImportCheckPart = iota
	// ImportsOfHeaderState are the imports whose checks read state that STATUS, IMPLICIT_TYPES
	// or BODY changes (see importReadsHeaderState): they are checked in the header phases.
	ImportsOfHeaderState
	// ImportsOfFixedState are the others (and the conflicting imports check): they read only
	// library and builtin declarations, whose state is fixed when built, and whether classes
	// exist, so they give the same diagnostics at any time after the header phases.
	ImportsOfFixedState
)

// CheckImportsPart is CheckImports over part of the file's imports: the diagnostics of the
// two parts together are CheckImports'.
func CheckImportsPart(r *Resolver, session sema.SessionId, fileIdx uint32, part ImportCheckPart) []Diagnostic {
	if part == importsAll {
		panic("resolver: CheckImportsPart of all imports")
	}
	return checkImports(r, session, fileIdx, part)
}

// importReadsHeaderState: the checks of imp may read the state of a declaration of the
// project's sources (Kotlin or Java, of the session or its dependencies; plugin-generated
// classes too), whose status, implicit types and signatures STATUS, IMPLICIT_TYPES and BODY
// set: an INVISIBLE_REFERENCE renders the declaration and its visibility can be inherited.
// Those checks must run in the header phases, where they always ran. So does every star import,
// and an import of a class's member or nested declaration unless libraryMemberImportFixed (a
// library class's member scope can reach a source supertype).
func importReadsHeaderState(r *Resolver, session sema.SessionId, imp *hir.Import, ri *ResolvedImport) bool {
	if imp.IsAllUnder {
		return true
	}
	if ri != nil {
		if id, ok := ri.ResolvedParentClassId(); ok {
			return !r.libraryMemberImportFixed(session, id)
		}
	}
	fq := imp.FqName
	name := fq.ShortName()
	parent, _ := fq.Parent()
	if name.IsSpecial() || name.String() == "" {
		return false
	}
	return r.sourceClassLikeExists(session, sema.NewClassId(parent, sema.FqRoot.Child(name), false)) ||
		r.sourceTopLevelCallablesExist(session, parent, name)
}

// libraryMemberImportFixed: the import of a member or nested declaration of the class parent
// reads only fixed state. parent and every class around it (the RequiresOptIn check walks them)
// are library classes whose hierarchies contain no class of the project's sources
// (libraryHierarchyFixed), so the members, statuses and renderings the check reads are the
// library's (Wave 3 B4).
func (r *Resolver) libraryMemberImportFixed(session sema.SessionId, parent sema.ClassId) bool {
	for c, ok := parent, true; ok; c, ok = c.Outer() {
		if r.sourceClassLikeExists(session, c) || !r.libraryHierarchyFixed(session, library.InternalName(c)) {
			return false
		}
	}
	return true
}

func checkImports(r *Resolver, session sema.SessionId, fileIdx uint32, part ImportCheckPart) []Diagnostic {
	s := r.Session(session)
	file := s.File(fileIdx)
	fid := file.Id
	var out []Diagnostic
	resolved := FileImportsOf(r, session, fileIdx)
	bySource := map[sema.Source]*ResolvedImport{}
	for i := range resolved.Imports {
		bySource[resolved.Imports[i].Source] = &resolved.Imports[i]
	}
	for ii := range file.Imports {
		imp := &file.Imports[ii]
		if !imp.Source.IsReal() || imp.FqName == 0 {
			continue
		}
		fq := imp.FqName
		ri := bySource[imp.Source]
		if part != importsAll && importReadsHeaderState(r, session, imp, ri) != (part == ImportsOfHeaderState) {
			continue
		}
		if ri != nil {
			if referenced, ok := ri.ResolvedParentClassId(); ok {
				if _, ok := r.ClassLike(session, referenced); !ok {
					parentClassId := referenced
					if ri.IsAllUnder && isEnumEntryClassId(r, session, parentClassId) {
						out = append(out, ErrorDiagnostic(fid, imp.Source, Position(PositionImportLastName), "CANNOT_ALL_UNDER_IMPORT_FROM_SINGLETON", parentClassId.ShortName().String()))
					} else {
						index := uint32(1)
						if ri.IsAllUnder {
							index = 0
						}
						for c, ok := parentClassId.Outer(); ok; c, ok = c.Outer() {
							if _, found := r.ClassLike(session, c); found {
								break
							}
							index++
						}
						outermost := parentClassId.Relative().Segments()[0]
						out = append(out, ErrorDiagnostic(fid, imp.Source, segment(index), "UNRESOLVED_IMPORT", outermost.String()))
					}
				}
			}
		}
		if ri != nil {
			if id, ok := ri.ResolvedParentClassId(); ok {
				if c, ok := r.ClassLike(session, id); ok {
					if parent, ok := fullyExpandedClass(r, session, c); ok {
						for class, ok := parent, true; ok; {
							if class.Data().Like.Tag == sema.LikeClass && hasClassAnnotation(class, requiresOptInId) {
								out = append(out, ErrorDiagnostic(fid, imp.Source, Position(PositionDefault), "OPT_IN_MARKER_CAN_ONLY_BE_USED_AS_ANNOTATION_OR_ARGUMENT_IN_OPT_IN"))
							}
							outer, has := class.ClassId().Outer()
							if !has {
								break
							}
							class, ok = r.ClassLike(session, outer)
						}
					}
				}
			}
		}
		if imp.IsAllUnder {
			if ri != nil {
				out = checkAllUnderFromObject(r, session, fid, imp, fq, out)
			} else {
				out = checkAllUnderFromEnumEntry(r, session, fid, imp, fq, out)
			}
		} else {
			out = checkCanBeImported(r, session, fid, imp, fq, ri, out)
		}
	}
	if part == ImportsOfHeaderState {
		return out
	}
	return checkConflictingImports(r, session, fid, resolved.Imports, out)
}

func hasClassAnnotation(c sema.ClassSymbol, id sema.ClassId) bool {
	as, _ := c.Data().Annotations.Get()
	for _, a := range as {
		if a.ClassId == id {
			return true
		}
	}
	return false
}

func isEnumEntryClassId(r *Resolver, session sema.SessionId, classId sema.ClassId) bool {
	enumId, ok := classId.Outer()
	if !ok {
		return false
	}
	e, ok := r.ClassLike(session, enumId)
	if !ok {
		return false
	}
	if k, ok := r.ClassKind(e); !ok || k != sema.KindEnumClass {
		return false
	}
	m, ok := firjava.ClassMembers(e)
	if !ok {
		return false
	}
	for _, c := range m.EnumEntries {
		if c.Name() == classId.ShortName() {
			return true
		}
	}
	return false
}

func checkAllUnderFromEnumEntry(r *Resolver, session sema.SessionId, fid sema.FileId, imp *hir.Import, fq sema.FqName, out []Diagnostic) []Diagnostic {
	parent, ok := fq.Parent()
	if fq.IsRoot() || !ok || parent.IsRoot() {
		return out
	}
	pp, ok := parent.Parent()
	if !ok {
		pp = sema.FqRoot
	}
	classId := sema.NewClassId(pp, sema.FqRoot.Child(parent.ShortName()), false)
	c, ok := r.ClassLike(session, classId)
	if !ok {
		return out
	}
	c, ok = fullyExpandedClass(r, session, c)
	if !ok {
		return out
	}
	if k, ok := r.ClassKind(c); ok && k == sema.KindEnumClass {
		if m, ok := firjava.ClassMembers(c); ok {
			for _, e := range m.EnumEntries {
				if e.Name() == fq.ShortName() {
					return append(out, ErrorDiagnostic(fid, imp.Source, Position(PositionImportLastName), "CANNOT_ALL_UNDER_IMPORT_FROM_SINGLETON", c.ClassId().ShortName().String()))
				}
			}
		}
	}
	return out
}

func checkAllUnderFromObject(r *Resolver, session sema.SessionId, fid sema.FileId, imp *hir.Import, fq sema.FqName, out []Diagnostic) []Diagnostic {
	pkg, rel := FindLongestExistingPackage(r, session, fq)
	if rel == 0 {
		return out
	}
	classLike, ok := r.ClassLike(session, sema.NewClassId(pkg, rel, false))
	if !ok {
		return out
	}
	if c, ok := fullyExpandedClass(r, session, classLike); ok {
		if k, ok := r.ClassKind(c); ok && k == sema.KindObject {
			out = append(out, ErrorDiagnostic(fid, imp.Source, Position(PositionImportLastName), "CANNOT_ALL_UNDER_IMPORT_FROM_SINGLETON", c.ClassId().ShortName().String()))
		}
	}
	if !IsClassVisibleInImport(r, session, fid, classLike) {
		out = append(out, invisible(r, session, fid, imp.Source, ClassSym(classLike), segment(0)))
	}
	return out
}

func checkCanBeImported(r *Resolver, session sema.SessionId, fid sema.FileId, imp *hir.Import, fq sema.FqName, ri *ResolvedImport, out []Diagnostic) []Diagnostic {
	importedName := fq.ShortName()
	if importedName.IsSpecial() || importedName.String() == "" {
		return out
	}
	if ri != nil {
		if parentClassId, ok := ri.ResolvedParentClassId(); ok {
			parentLike, ok := r.ClassLike(session, parentClassId)
			if !ok {
				return out
			}
			parentClass, ok := fullyExpandedClass(r, session, parentLike)
			if !ok {
				return out
			}
			if parentLike.Data().Like.Tag == sema.LikeTypeAlias && !IsClassVisibleInImport(r, session, fid, parentLike) {
				out = append(out, invisible(r, session, fid, imp.Source, ClassSym(parentLike), segment(1)))
			}
			depth := uint32(1)
			for cur, ok := parentClass, true; ok; depth++ {
				if !IsClassVisibleInImport(r, session, fid, cur) {
					out = append(out, invisible(r, session, fid, imp.Source, ClassSym(cur), segment(depth)))
				}
				outer, has := cur.ClassId().Outer()
				if !has {
					break
				}
				o, found := r.ClassLike(session, outer)
				if !found {
					break
				}
				cur, ok = fullyExpandedClass(r, session, o)
			}
			status, member := importStatusOfCallableMembers(r, session, fid, parentClass, importedName)
			switch status {
			case importOk:
				if parentLike.Data().Like.Tag == sema.LikeTypeAlias {
					f := ChooseDeprecationFactory("TYPEALIAS_AS_CALLABLE_QUALIFIER_IN_IMPORT", r.Language(session))
					out = append(out, Diagnostic{File: fid, Source: imp.Source, Positioning: f.Positioning, Factory: f.Name,
						Args: []string{parentLike.ClassId().ShortName().String(), parentClass.ClassId().ShortName().String()}, Severity: f.DefaultSeverity()})
				}
			case importInvisible:
				out = append(out, invisible(r, session, fid, imp.Source, CallableSym(member), segment(0)))
			default:
				if _, ok := r.ClassLike(session, parentClass.ClassId().Nested(importedName)); ok {
					return out
				}
				factory := "CANNOT_BE_IMPORTED"
				if status == importUnresolved {
					factory = "UNRESOLVED_IMPORT"
				}
				out = append(out, ErrorDiagnostic(fid, imp.Source, Position(PositionImportLastName), factory, importedName.String()))
			}
			return out
		}
	}
	var resolved Sym
	parent, _ := fq.Parent()
	if c, ok := r.ClassLike(session, sema.NewClassId(parent, sema.FqRoot.Child(importedName), false)); ok {
		if IsClassVisibleInImport(r, session, fid, c) {
			return out
		}
		resolved = ClassSym(c)
	}
	for _, c := range r.TopLevelCallables(nil, session, parent, importedName) {
		if IsCallableVisibleInImport(r, session, fid, c) {
			return out
		}
		if resolved.IsNone() {
			resolved = CallableSym(c)
		}
	}
	if !resolved.IsNone() {
		return append(out, invisible(r, session, fid, imp.Source, resolved, segment(0)))
	}
	if r.HasPackage(session, fq) {
		return append(out, ErrorDiagnostic(fid, imp.Source, Position(PositionImportLastName), "PACKAGE_CANNOT_BE_IMPORTED"))
	}
	return append(out, ErrorDiagnostic(fid, imp.Source, Position(PositionImportLastName), "UNRESOLVED_IMPORT", importedName.String()))
}

// resolvesToClass is FirResolvedImport.resolvesToClass.
func resolvesToClass(r *Resolver, session sema.SessionId, i *ResolvedImport) bool {
	var classId sema.ClassId
	if parent, ok := i.ResolvedParentClassId(); ok {
		if i.IsAllUnder {
			return true
		}
		name, ok := i.ImportedName()
		if i.RelativeParentClassName == 0 || !ok {
			return false
		}
		classId = sema.NewClassId(parent.Package(), i.RelativeParentClassName.Child(name), false)
	} else {
		if i.ImportedFqName.IsRoot() {
			return false
		}
		p, _ := i.ImportedFqName.Parent()
		classId = sema.NewClassId(p, sema.FqRoot.Child(i.ImportedFqName.ShortName()), false)
	}
	c, ok := r.ClassLike(session, classId)
	if !ok {
		return false
	}
	_, ok = fullyExpandedClass(r, session, c)
	return ok
}

func checkConflictingImports(r *Resolver, session sema.SessionId, fid sema.FileId, imports []ResolvedImport, out []Diagnostic) []Diagnostic {
	type group struct {
		key     sema.Name
		imports []*ResolvedImport
	}
	var groups []group
	for i := range imports {
		im := &imports[i]
		if im.IsAllUnder || !im.Source.IsReal() {
			continue
		}
		name, ok := im.ImportedName()
		if !ok || name.IsSpecial() || name.String() == "" || !resolvesToClass(r, session, im) {
			continue
		}
		key := name
		if im.Alias != 0 {
			key = im.Alias
		}
		found := false
		for gi := range groups {
			if groups[gi].key == key {
				groups[gi].imports = append(groups[gi].imports, im)
				found = true
				break
			}
		}
		if !found {
			groups = append(groups, group{key, []*ResolvedImport{im}})
		}
	}
	for _, g := range groups {
		if len(g.imports) > 1 {
			for _, im := range g.imports {
				name, _ := im.ImportedName()
				out = append(out, ErrorDiagnostic(fid, im.Source, Position(PositionImportAlias), "CONFLICTING_IMPORT", name.String()))
			}
		}
	}
	return out
}
