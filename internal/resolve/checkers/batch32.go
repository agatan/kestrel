package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/class_kinds (kotlinc 2.4.21
// FirLocalEntityNotAllowedChecker, FirConstructorAllowedChecker, FirTypeParametersInObjectChecker,
// FirManyCompanionObjectsChecker, FirNestedClassChecker, FirThrowableSubclassChecker,
// FirEnumClassSimpleChecker, FirDataClassPrimaryConstructorChecker,
// FirNotImplementedOverrideSimpleEnumEntryChecker, FirEnumEntriesRedeclarationChecker,
// FirInlineClassDeclarationChecker).

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// localEntityNotAllowedChecker is FirLocalEntityNotAllowedChecker.
func localEntityNotAllowedChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok || !d.Decl.Modifiers.Has(hir.ModLocal) {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	n := len(ctx.ContainingDeclarations)
	containerIsClass := n > 0 && ctx.ContainingDeclarations[n-1].Symbol.Kind == resolver.DeclClass
	name := d.Decl.Name.String()
	switch {
	case k.ClassKind == sema.KindObject && !ctx.R.IsCompanion(class):
		r.Report(d.Decl.Source, "LOCAL_OBJECT_NOT_ALLOWED", name)
	case k.ClassKind == sema.KindInterface && !containerIsClass:
		r.Report(d.Decl.Source, "LOCAL_INTERFACE_NOT_ALLOWED", name)
	}
}

// constructorAllowedChecker is FirConstructorAllowedChecker.
func constructorAllowedChecker(ctx *Context, d *DeclNode, r *Reporter) {
	n := len(ctx.ContainingDeclarations)
	if n == 0 || ctx.Tree == nil {
		return
	}
	container := &ctx.ContainingDeclarations[n-1]
	if container.Symbol.Kind != resolver.DeclClass {
		return
	}
	k, ok := container.Decl.Kind.(*hir.ClassDecl)
	source := d.Decl.Source
	if !ok || source.Src.IsNone() {
		return
	}
	node := syntax.NodeID(source.Src)
	if kind := ctx.Tree.Kind(node); kind != syntax.PRIMARY_CONSTRUCTOR && kind != syntax.SECONDARY_CONSTRUCTOR {
		return
	}
	switch k.ClassKind {
	case sema.KindObject, sema.KindEnumEntry:
		r.Report(source, "CONSTRUCTOR_IN_OBJECT")
	case sema.KindInterface:
		r.Report(source, "CONSTRUCTOR_IN_INTERFACE")
	case sema.KindEnumClass:
		if c, ok := d.Callable(); ok && resolver.CallableStatus(ctx.R, c).Visibility != sema.Private {
			r.Report(source, "NON_PRIVATE_CONSTRUCTOR_IN_ENUM")
		}
	case sema.KindClass:
		if k.IsAnonymousObject {
			r.Report(source, "CONSTRUCTOR_IN_OBJECT")
		} else if ctx.R.ClassStatus(container.Symbol.Class).Modality == sema.Sealed {
			list, ok := firstChildNode(ctx.Tree, node, func(k syntax.Kind) bool { return k == syntax.MODIFIER_LIST })
			if !ok {
				return
			}
			for m, ok := ctx.Tree.FirstChild(list); ok; m, ok = ctx.Tree.NextSibling(m) {
				if kind := ctx.Tree.Kind(m); kind == syntax.PUBLIC_KEYWORD || kind == syntax.INTERNAL_KEYWORD {
					r.Report(source, "NON_PRIVATE_OR_PROTECTED_CONSTRUCTOR_IN_SEALED")
					return
				}
			}
		}
	}
}

// typeParametersInObjectChecker is FirTypeParametersInObjectChecker.
func typeParametersInObjectChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok || ctx.Tree == nil {
		return
	}
	isObject := (!k.IsAnonymousObject && k.ClassKind == sema.KindObject) || (k.IsAnonymousObject && k.ClassKind == sema.KindClass)
	if !isObject || d.Decl.Source.Src.IsNone() {
		return
	}
	if _, ok := ctx.Tree.FindChild(syntax.NodeID(d.Decl.Source.Src), syntax.TYPE_PARAMETER_LIST); ok {
		r.Report(d.Decl.Source, "TYPE_PARAMETERS_IN_OBJECT")
	}
}

// manyCompanionObjectsChecker is FirManyCompanionObjectsChecker.
func manyCompanionObjectsChecker(_ *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok {
		return
	}
	hasCompanion := false
	for _, m := range k.Declarations {
		member := d.Arena.Decl(m)
		if _, ok := isRegularClassDecl(member); ok && member.Modifiers.Has(hir.ModCompanion) {
			if hasCompanion {
				r.Report(member.Source, "MANY_COMPANION_OBJECTS")
			}
			hasCompanion = true
		}
	}
}

func nestedClassDescription(k *hir.ClassDecl, isCompanion bool) string {
	switch k.ClassKind {
	case sema.KindClass:
		return "Class"
	case sema.KindInterface:
		return "Interface"
	case sema.KindEnumClass:
		return "Enum class"
	case sema.KindEnumEntry:
		return "Enum entry"
	case sema.KindAnnotationClass:
		return "Annotation class"
	}
	if isCompanion {
		return "Companion object"
	}
	return "Object"
}

// nestedClassChecker is FirNestedClassChecker.
func nestedClassChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	isCompanion := ctx.R.IsCompanion(class)
	isLocal := k.ClassId.IsLocal()
	if !isCompanion && (k.ClassKind == sema.KindObject || k.ClassKind == sema.KindEnumEntry || k.ClassKind == sema.KindEnumClass) && isLocal {
		return
	}
	n := len(ctx.ContainingDeclarations)
	if n == 0 {
		return
	}
	container := &ctx.ContainingDeclarations[n-1]
	if container.Symbol.Kind != resolver.DeclClass {
		return
	}
	ck, ok := container.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	containerIsInner := !ck.IsAnonymousObject && ctx.R.IsInner(container.Symbol.Class)
	if isCompanion && !containerIsInner {
		return
	}
	isInner := ctx.R.IsInner(class)
	description := nestedClassDescription(k, isCompanion)
	if ck.ClassKind == sema.KindEnumEntry && !isInner && !isCompanion {
		r.Report(d.Decl.Source, "NESTED_CLASS_NOT_ALLOWED", description)
		return
	}
	insideAnonymous := slices.ContainsFunc(ctx.ContainingDeclarations, func(c Containing) bool {
		x, ok := c.Decl.Kind.(*hir.ClassDecl)
		return ok && x.IsAnonymousObject
	})
	if !isInner && (containerIsInner || ck.ClassId.IsLocal() || insideAnonymous) {
		if isLocal && isCompanion {
			r.ReportDeprecation(d.Decl.Source, "NESTED_CLASS_NOT_ALLOWED_IN_LOCAL", ctx.Language(), description)
		} else {
			r.Report(d.Decl.Source, "NESTED_CLASS_NOT_ALLOWED", description)
		}
	}
}

// throwableSubclassChecker is FirThrowableSubclassChecker.
func throwableSubclassChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	supers, ok := class.Data().Supertypes.Get()
	if !ok {
		return
	}
	throwable := sema.ClassType(sema.StandardClassIDs().Throwable, nil, false)
	if !slices.ContainsFunc(supers, func(t sema.TypeId) bool { return !t.IsError() && isSubtypeOf(ctx, fullyExpanded(ctx, t), throwable) }) {
		return
	}
	isLocal := k.ClassId.IsLocal()
	if len(k.TypeParameters) > 0 || len(k.OuterTypeParameters) > 0 {
		if len(k.TypeParameters) > 0 {
			r.Report(d.Arena.Decl(k.TypeParameters[0]).Source, "GENERIC_THROWABLE_SUBCLASS")
		}
		if k.IsAnonymousObject || ctx.R.IsInner(class) || isLocal {
			r.Report(d.Decl.Source, "INNER_CLASS_OF_GENERIC_THROWABLE_SUBCLASS")
		}
	} else if isLocal && hasGenericOuterDeclaration(ctx) {
		r.Report(d.Decl.Source, "INNER_CLASS_OF_GENERIC_THROWABLE_SUBCLASS")
	}
}

// hasGenericOuterDeclaration is hasGenericOuterDeclaration (for a local class).
func hasGenericOuterDeclaration(ctx *Context) bool {
	for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		c := &ctx.ContainingDeclarations[i]
		has := false
		switch k := c.Decl.Kind.(type) {
		case *hir.FunctionDecl:
			has = len(k.TypeParameters) > 0
		case *hir.PropertyDecl:
			has = len(k.TypeParameters) > 0
		case *hir.ClassDecl:
			has = len(k.TypeParameters) > 0 || len(k.OuterTypeParameters) > 0
		case *hir.TypeAliasDecl:
			has = len(k.TypeParameters) > 0
		}
		if has {
			return true
		}
		if k, ok := isRegularClassDecl(c.Decl); ok && c.Symbol.Kind == resolver.DeclClass && !k.ClassId.IsLocal() && !ctx.R.IsInner(c.Symbol.Class) {
			return false
		}
	}
	return false
}

// enumClassSimpleChecker is FirEnumClassSimpleChecker.
func enumClassSimpleChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok || k.ClassKind != sema.KindEnumClass {
		return
	}
	if _, types, ok := classAndSupertypes(d); ok {
		for i, ref := range k.SuperTypes {
			t := types[i]
			if t.IsError() {
				continue
			}
			id := t.LowerBoundIfFlexible().ClassId()
			if id == 0 {
				continue
			}
			s, ok := ctx.classLike(id)
			if !ok || s.Data().Like.Tag == sema.LikeTypeAlias {
				continue
			}
			if kind, ok := ctx.R.ClassKind(s); ok && kind == sema.KindInterface {
				continue
			}
			if fullyExpanded(ctx, t).ClassId() != sema.StandardClassIDs().Enum {
				r.Report(d.Arena.TypeRef(ref).Source, "CLASS_IN_SUPERTYPE_FOR_ENUM")
			}
			break
		}
	}
	if len(k.TypeParameters) > 0 {
		source := d.Arena.Decl(k.TypeParameters[0]).Source
		if source.Src.IsNone() {
			source = d.Decl.Source
		}
		r.Report(source, "TYPE_PARAMETERS_IN_ENUM")
	} else if len(k.OuterTypeParameters) > 0 {
		r.Report(d.Decl.Source, "TYPE_PARAMETERS_IN_ENUM")
	}
}

// dataClassPrimaryConstructorChecker is FirDataClassPrimaryConstructorChecker.
func dataClassPrimaryConstructorChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok {
		return
	}
	class, ok := d.Class()
	if !ok || k.ClassKind != sema.KindClass || !ctx.R.ClassStatus(class).Has(sema.StatusData) {
		return
	}
	var primary *hir.Decl
	for _, id := range k.Declarations {
		if c, ok := d.Arena.Decl(id).Kind.(*hir.ConstructorDecl); ok && c.IsPrimary {
			primary = d.Arena.Decl(id)
			break
		}
	}
	if primary == nil || primary.Source.Src.IsNone() {
		r.Report(d.Decl.Source, "DATA_CLASS_WITHOUT_PARAMETERS")
		return
	}
	c := primary.Kind.(*hir.ConstructorDecl)
	if len(c.ValueParameters) == 0 {
		r.Report(primary.Source, "DATA_CLASS_WITHOUT_PARAMETERS")
	}
	for _, p := range c.ValueParameters {
		parameter := d.Arena.Decl(p)
		vp, ok := parameter.Kind.(*hir.ValueParameterDecl)
		if !ok {
			continue
		}
		if vp.IsVararg {
			r.Report(parameter.Source, "DATA_CLASS_VARARG_PARAMETER")
		}
		if !vp.HasValOrVar {
			r.Report(parameter.Source, "DATA_CLASS_NOT_PROPERTY_PARAMETER")
		}
	}
}

// notImplementedOverrideSimpleEnumEntryChecker is FirNotImplementedOverrideSimpleEnumEntryChecker.
func notImplementedOverrideSimpleEnumEntryChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok || k.ClassKind != sema.KindEnumClass {
		return
	}
	type entry struct {
		source hir.Source
		name   string
	}
	var entries []entry
	for _, id := range k.Declarations {
		e := d.Arena.Decl(id)
		if ek, ok := e.Kind.(*hir.EnumEntryDecl); ok && ek.Initializer == nil && !e.Source.Src.IsNone() {
			entries = append(entries, entry{e.Source, e.Name.String()})
		}
	}
	if len(entries) == 0 {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil || classReachesItself(ctx, class) {
		return
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	var notImplemented []sema.CallableSymbol
	for _, name := range ctx.sortedCallableNames(scope) {
		memberscope.ProcessCallablesByNameOnce(scope, name, func(s sema.CallableSymbol) {
			if s.Kind() != sema.CallableConstructor && memberscope.Status(s).Modality == sema.Abstract {
				notImplemented = append(notImplemented, s)
			}
		})
	}
	if len(notImplemented) == 0 {
		return
	}
	members := renderMembersPrefixed(ctx, notImplemented, true)
	enumName := k.ClassId.ShortName().String()
	for _, e := range entries {
		r.Report(e.source, "ABSTRACT_MEMBER_NOT_IMPLEMENTED_BY_ENUM_ENTRY", "Enum entry '"+enumName+"."+e.name+"'", members)
	}
}

// enumEntriesRedeclarationChecker is FirEnumEntriesRedeclarationChecker.
func enumEntriesRedeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.EnumEntryDecl); ok && d.Decl.Name.String() == "entries" {
		r.ReportDeprecation(d.Decl.Source, "DECLARATION_OF_ENUM_ENTRY_ENTRIES", ctx.Language())
	}
}

// inlineClassDeclarationChecker is FirInlineClassDeclarationChecker.
func inlineClassDeclarationChecker(_ *Context, d *DeclNode, r *Reporter) {
	if _, ok := isRegularClassDecl(d.Decl); ok && d.Decl.Modifiers.Has(hir.ModInline) {
		r.Report(d.Decl.Source, "INLINE_CLASS_DEPRECATED")
	}
}
