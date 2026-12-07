package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/supertypes (kotlinc 2.4.21
// FirSupertypesChecker, FirPrimaryConstructorSuperTypeChecker, FirSealedSupertypeChecker,
// FirDelegationInInterfaceSyntaxChecker, FirDelegateFieldTypeMismatchChecker).

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

var javaRecordClassId = sema.ParseClassId("java/lang/Record")

// classAndSupertypes is the class of a check on FirClass and the resolved types of its super
// type refs (one per ref).
func classAndSupertypes(d *DeclNode) (*hir.ClassDecl, []sema.TypeId, bool) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return nil, nil, false
	}
	class, ok := d.Class()
	if !ok {
		return nil, nil, false
	}
	types, ok := class.Data().Supertypes.Get()
	if !ok || len(types) != len(k.SuperTypes) {
		return nil, nil, false
	}
	return k, types, true
}

// isTypealiasToAny is ConeKotlinType.isTypealiasToAny.
func isTypealiasToAny(expanded sema.TypeId) bool {
	a := expanded.Attrs()
	return a != nil && a.Abbreviation != 0 && !expanded.IsMarkedNullable() && expanded.ClassId() == sema.StandardClassIDs().Any
}

func isConflictingOrNotInvariant(p sema.Projection) bool { return p.Kind != sema.ProjInvariant }

// supertypesChecker is FirSupertypesChecker.
func supertypesChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if !d.Decl.Source.IsReal() {
		return
	}
	k, types, ok := classAndSupertypes(d)
	if !ok {
		return
	}
	isInterface := !k.IsAnonymousObject && k.ClassKind == sema.KindInterface
	var superClassSymbols []sema.ClassSymbol
	classAppeared := false
	for i, ref := range k.SuperTypes {
		ty := types[i]
		typeRef := d.Arena.TypeRef(ref)
		source := typeRef.Source
		if source.Src.IsNone() || source.IsDesugared(sema.DEnumSuperTypeRef) {
			continue
		}
		for _, a := range typeRef.Annotations {
			if call, ok := d.Arena.Expr(a).Kind.(*hir.AnnotationCall); ok && call.UseSiteTarget != hir.TargetNone {
				r.Report(d.Arena.Expr(a).Source, "ANNOTATION_ON_SUPERCLASS_ERROR")
			}
		}
		checkNamedFunctionTypeParameter(ctx, typeRef, r)
		if ty.IsError() {
			continue
		}
		expanded := fullyExpanded(ctx, ty)
		original := expanded
		at := expanded.Attrs()
		if at != nil && at.Abbreviation != 0 {
			original = at.Abbreviation
		}
		if original.IsMarkedNullable() {
			r.Report(source, "NULLABLE_SUPERTYPE")
		} else if expanded.IsMarkedNullable() {
			r.ReportDeprecation(source, "NULLABLE_SUPERTYPE_THROUGH_TYPEALIAS", ctx.Language())
		}
		if at != nil && (at.Flags&sema.AttrExtensionFunctionType != 0 || at.ContextFunctionTypeParams > 0) && !supports(ctx, FeatureFunctionalTypeWithExtensionAsSupertype) {
			r.Report(source, "SUPERTYPE_IS_EXTENSION_OR_CONTEXT_FUNCTION_TYPE")
		}
		notTypealiasToAny := !isTypealiasToAny(expanded) || ctx.Settings.CompilerBefore(2, 5, 0)
		if symbol, ok := regularClassOf(ctx, expanded); ok {
			if slices.Contains(superClassSymbols, symbol) {
				r.Report(source, "SUPERTYPE_APPEARS_TWICE")
			} else {
				superClassSymbols = append(superClassSymbols, symbol)
			}
			kind, hasKind := ctx.R.ClassKind(symbol)
			if !hasKind || kind != sema.KindInterface {
				if classAppeared {
					if notTypealiasToAny {
						r.Report(source, "MANY_CLASSES_IN_SUPERTYPE_LIST")
					}
				} else if notTypealiasToAny {
					classAppeared = true
				}
				if isInterface && notTypealiasToAny {
					r.Report(source, "INTERFACE_WITH_SUPERCLASS")
				}
			}
			isObject := hasKind && kind == sema.KindObject
			if !isObject && ctx.R.ClassStatus(symbol).Modality == sema.Final {
				r.Report(source, "FINAL_SUPERTYPE")
			}
			if isObject {
				r.Report(source, "SINGLETON_IN_SUPERTYPE")
			}
			if symbol.ClassId() == sema.StandardClassIDs().Enum {
				r.Report(source, "CLASS_CANNOT_BE_EXTENDED_DIRECTLY", resolver.RenderClassSymbol(ctx.R, ctx.Session, symbol))
			}
		}
		if !checkProjectionInImmediateArgumentToSupertype(d, original, typeRef, r) {
			if at != nil && at.Abbreviation != 0 && slices.ContainsFunc(expanded.TypeArguments(), isConflictingOrNotInvariant) {
				r.ReportDeprecation(source, "CONSTRUCTOR_OR_SUPERTYPE_ON_TYPEALIAS_WITH_TYPE_PROJECTION", ctx.Language())
			}
		}
	}
	checkDelegationNotToInterface(ctx, d, k, types, r)
	checkDelegationWithoutPrimaryConstructor(d, k, r)
	if len(k.SuperTypes) > 1 {
		if class, ok := d.Class(); ok {
			checkInconsistentTypeParameters(ctx, []classWithType{{0, class}}, d.Decl.Source, true, r)
		}
	}
}

// checkNamedFunctionTypeParameter is checkNamedFunctionTypeParameter.
func checkNamedFunctionTypeParameter(ctx *Context, typeRef *hir.TypeRef, r *Reporter) {
	f, ok := typeRef.Kind.(*hir.FunctionTypeRef)
	if !ok || ctx.Tree == nil {
		return
	}
	for _, p := range f.Parameters {
		if p.Name == 0 || p.Source.Src.IsNone() {
			continue
		}
		name := p.Name.String()
		id, ok := firstChildNode(ctx.Tree, syntax.NodeID(p.Source.Src), func(k syntax.Kind) bool { return k == syntax.IDENTIFIER })
		for ok && ctx.Tree.Str(id) != name {
			id, ok = nextSiblingOfKind(ctx.Tree, id, syntax.IDENTIFIER)
		}
		if ok {
			r.Report(sema.RealSource(sema.Src(id)), "UNSUPPORTED", "Named parameter in function type as supertype is unsupported.")
		}
	}
}

func nextSiblingOfKind(tree *syntax.Tree, n syntax.NodeID, kind syntax.Kind) (syntax.NodeID, bool) {
	for c, ok := tree.NextSibling(n); ok; c, ok = tree.NextSibling(c) {
		if tree.Kind(c) == kind {
			return c, true
		}
	}
	return 0, false
}

// argumentSources is extractArgumentsTypeRefAndSource(typeRef) (false: neither user nor
// function type).
func argumentSources(d *DeclNode, typeRef *hir.TypeRef) ([]hir.Source, bool) {
	var out []hir.Source
	switch k := typeRef.Kind.(type) {
	case *hir.UserTypeRef:
		for i := len(k.Qualifier) - 1; i >= 0; i-- {
			for _, a := range k.Qualifier[i].TypeArguments {
				out = append(out, a.Source)
			}
		}
	case *hir.FunctionTypeRef:
		src := func(t sema.TypeRefId) hir.Source { return d.Arena.TypeRef(t).Source }
		for _, t := range k.ContextParameters {
			out = append(out, src(t))
		}
		if k.Receiver != 0 {
			out = append(out, src(k.Receiver))
		}
		for _, p := range k.Parameters {
			out = append(out, src(p.TypeRef))
		}
		out = append(out, src(k.ReturnType))
	default:
		return nil, false
	}
	return out, true
}

// checkProjectionInImmediateArgumentToSupertype is checkProjectionInImmediateArgumentToSupertype.
func checkProjectionInImmediateArgumentToSupertype(d *DeclNode, original sema.TypeId, typeRef *hir.TypeRef, r *Reporter) bool {
	args := original.TypeArguments()
	if !slices.ContainsFunc(args, isConflictingOrNotInvariant) {
		return false
	}
	sources, ok := argumentSources(d, typeRef)
	if !ok {
		return false
	}
	result := false
	for i, a := range args {
		if !isConflictingOrNotInvariant(a) || i >= len(sources) {
			continue
		}
		s := sources[i]
		if s.Src.IsNone() {
			s = typeRef.Source
		}
		r.Report(s, "PROJECTION_IN_IMMEDIATE_ARGUMENT_TO_SUPERTYPE")
		result = true
	}
	return result
}

func checkDelegationNotToInterface(ctx *Context, d *DeclNode, k *hir.ClassDecl, types []sema.TypeId, r *Reporter) {
	for _, df := range k.DelegateFields {
		f, ok := d.Arena.Decl(df.Field).Kind.(*hir.FieldDecl)
		if !ok || int(df.Index) >= len(types) {
			continue
		}
		ty := types[df.Index]
		if ty.IsError() {
			continue
		}
		if c, ok := regularClassOf(ctx, fullyExpanded(ctx, ty)); ok {
			if kind, ok := ctx.R.ClassKind(c); !ok || kind != sema.KindInterface {
				r.Report(d.Arena.TypeRef(f.TypeRef).Source, "DELEGATION_NOT_TO_INTERFACE")
			}
		}
	}
}

func checkDelegationWithoutPrimaryConstructor(d *DeclNode, k *hir.ClassDecl, r *Reporter) {
	if len(k.DelegateFields) == 0 || (!k.IsAnonymousObject && k.ClassKind == sema.KindInterface) || d.Decl.Modifiers.Has(hir.ModExpect) {
		return
	}
	if primaryConstructorDecl(d, k) != nil {
		return
	}
	for _, df := range k.DelegateFields {
		field := d.Arena.Decl(df.Field)
		if field.Origin == hir.OriginDelegateField {
			r.Report(field.Source, "UNSUPPORTED", "Delegation without primary constructor is unsupported.")
		}
	}
}

// primaryConstructorDecl is primaryConstructorIfAny (an error primary constructor included).
func primaryConstructorDecl(d *DeclNode, k *hir.ClassDecl) *hir.ConstructorDecl {
	for _, id := range k.Declarations {
		if c, ok := d.Arena.Decl(id).Kind.(*hir.ConstructorDecl); ok && c.IsPrimary {
			return c
		}
	}
	return nil
}

func parentKindIs(ctx *Context, s hir.Source, kind syntax.Kind) bool {
	if s.Src.IsNone() || ctx.Tree == nil {
		return false
	}
	p, ok := ctx.Tree.ParentOK(syntax.NodeID(s.Src))
	return ok && ctx.Tree.Kind(p) == kind
}

// primaryConstructorSuperTypeChecker is FirPrimaryConstructorSuperTypeChecker.
func primaryConstructorSuperTypeChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	reportInitialized := func(factory string) {
		for _, ref := range k.SuperTypes {
			if s := d.Arena.TypeRef(ref).Source; parentKindIs(ctx, s, syntax.CONSTRUCTOR_CALLEE) {
				r.Report(s, factory)
			}
		}
	}
	if k.ClassKind == sema.KindInterface {
		reportInitialized("SUPERTYPE_INITIALIZED_IN_INTERFACE")
		return
	}
	if k.ClassKind == sema.KindEnumEntry {
		return
	}
	if primary := primaryConstructorDecl(d, k); primary != nil && !primary.IsError {
		checkSuperTypeNotInitialized(ctx, d, primary, r)
	} else {
		reportInitialized("SUPERTYPE_INITIALIZED_WITHOUT_PRIMARY_CONSTRUCTOR")
	}
}

// checkSuperTypeNotInitialized is checkSuperTypeNotInitialized.
func checkSuperTypeNotInitialized(ctx *Context, d *DeclNode, primary *hir.ConstructorDecl, r *Reporter) {
	if primary.DelegatedCall == nil {
		return
	}
	call, ok := codeRoot(ctx, d.Arena, *primary.DelegatedCall)
	if !ok {
		return
	}
	k, ok := call.Expr.Kind.(*hir.DelegatedConstructorCall)
	if !ok {
		return
	}
	constructed := call.Arena.TypeRef(k.ConstructedType)
	if _, ok := constructed.Kind.(*hir.ImplicitBuiltinTypeRef); ok {
		return
	}
	if constructed.Ty == 0 || constructed.Ty.IsError() {
		return
	}
	expanded := fullyExpanded(ctx, constructed.Ty)
	superClass, ok := regularClassOf(ctx, expanded)
	if !ok {
		return
	}
	if kind, ok := ctx.R.ClassKind(superClass); ok && (kind == sema.KindObject || kind == sema.KindEnumEntry) {
		return
	}
	if isEffectivelyExpect(ctx, d) || isEffectivelyExternal(ctx, d) {
		return
	}
	callSource := call.Expr.Source
	if callSource.Src.IsNone() || callSource.IsReal() {
		return
	}
	ids := sema.StandardClassIDs()
	if superClass.ClassId() == ids.Enum || superClass.ClassId() == javaRecordClassId {
		return
	}
	if ctx.Tree == nil || ctx.Tree.Kind(syntax.NodeID(callSource.Src)) == syntax.SUPER_TYPE_CALL_ENTRY {
		return
	}
	allow := false
	if !ctx.Settings.CompilerBefore(2, 5, 0) && !expanded.IsMarkedNullable() && expanded.ClassId() == ids.Any {
		if class, ok := d.Class(); ok {
			if ts, ok := class.Data().Supertypes.Get(); ok {
				for _, t := range ts {
					if !t.IsError() && isTypealiasToAny(fullyExpanded(ctx, t)) {
						allow = true
					}
				}
			}
		}
	}
	if !allow {
		r.Report(constructed.Source, "SUPERTYPE_NOT_INITIALIZED")
	}
}

func classKindRenderName(ctx *Context, c sema.ClassSymbol) string {
	k, ok := ctx.R.ClassKind(c)
	if !ok {
		return "class"
	}
	switch k {
	case sema.KindInterface:
		return "interface"
	case sema.KindEnumClass:
		return "enum class"
	case sema.KindEnumEntry:
		return "enum entry"
	case sema.KindAnnotationClass:
		return "annotation class"
	case sema.KindObject:
		return "object"
	}
	return "class"
}

// sealedSupertypeChecker is FirSealedSupertypeChecker.
func sealedSupertypeChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, types, ok := classAndSupertypes(d)
	if !ok {
		return
	}
	isLocal := k.IsLocal || k.IsAnonymousObject
	for i, ref := range k.SuperTypes {
		ty := types[i]
		if ty.IsError() {
			continue
		}
		superClass, ok := regularClassOf(ctx, fullyExpanded(ctx, ty))
		if !ok || superClass.ClassId().IsLocal() {
			continue
		}
		status := ctx.R.ClassStatus(superClass)
		if status.Modality != sema.Sealed {
			continue
		}
		source := d.Arena.TypeRef(ref).Source
		if isLocal {
			declarationType := "Local class"
			if k.IsAnonymousObject {
				declarationType = "Anonymous object"
			}
			r.Report(source, "SEALED_SUPERTYPE_IN_LOCAL_CLASS", declarationType, classKindRenderName(ctx, superClass))
			return
		}
		if superClass.Data().Origin.IsJava() {
			r.Report(source, "CLASS_INHERITS_JAVA_SEALED_CLASS")
			continue
		}
		if superClass.ClassId().Package() != k.ClassId.Package() {
			r.Report(source, "SEALED_INHERITOR_IN_DIFFERENT_PACKAGE")
		}
		if s, ok := superClass.Data().Origin.HasSession(); (!ok || s != ctx.Session) && !status.Has(sema.StatusExpect) {
			r.Report(source, "SEALED_INHERITOR_IN_DIFFERENT_MODULE")
		}
	}
}

// delegationInInterfaceChecker is FirDelegationInInterfaceSyntaxChecker.
func delegationInInterfaceChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok || k.ClassKind != sema.KindInterface {
		return
	}
	for _, ref := range k.SuperTypes {
		if s := d.Arena.TypeRef(ref).Source; parentKindIs(ctx, s, syntax.DELEGATED_SUPER_TYPE_ENTRY) {
			r.Report(s, "DELEGATION_IN_INTERFACE")
		}
	}
}

// delegateFieldTypeMismatchChecker is FirDelegateFieldTypeMismatchChecker.
func delegateFieldTypeMismatchChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, types, ok := classAndSupertypes(d)
	if !ok {
		return
	}
	for _, df := range k.DelegateFields {
		if int(df.Index) >= len(types) {
			continue
		}
		supertype := types[df.Index]
		f, ok := d.Arena.Decl(df.Field).Kind.(*hir.FieldDecl)
		if !ok {
			continue
		}
		root, ok := codeRoot(ctx, d.Arena, f.Initializer)
		if !ok {
			continue
		}
		if c, ok := root.Expr.Kind.(*hir.Call); ok {
			switch c.Callee.Kind {
			case hir.RefError, hir.RefResolvedError, hir.RefConeError:
				continue
			}
		}
		actual := root.Expr.Ty
		if actual == 0 || isSubtypeOf(ctx, actual, supertype) {
			continue
		}
		rr := resolver.NewTypeRenderer([]sema.TypeId{supertype, actual})
		r.Report(root.Expr.Source, "TYPE_MISMATCH", rr.Render(supertype), rr.Render(actual), "false")
	}
}
