package checkers

// Inline functions and properties: FirInlineDeclarationChecker, FirInlinePropertyChecker,
// FirReifiedTypeParameterChecker, and the inline body checks of
// FirInlineBodyResolvableExpressionChecker / FirInlineBodyVariableAssignmentChecker.
//
// Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
// {declaration/FirInlineDeclarationChecker,declaration/FirInlinePropertyChecker,
// declaration/FirReifiedTypeParameterChecker,expression/FirInlineBodyResolvableExpressionChecker,
// expression/FirInlineBodyVariableAssignmentChecker}.kt, checkers.jvm/.../
// FirJvmInlineCheckerComponent.kt, `isInlinable` of declarationUtils.kt and
// `computePublishedApiEffectiveVisibility` of publishedApiEffectiveVisibility.kt from the Kotlin
// project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
// Apache License 2.0). Modified: translated to Go (from the Rust port); the inline function of
// the body context is the innermost inline function on the containing declarations
// (Context.InlineFunction). Also declaration/FirInlineBodyNamedFunctionChecker.kt and
// FirInlineBodyRegularClassChecker.kt and `checkParametersWithInheritedDefaultValues` of
// FirInlineCheckerPlatformSpecificComponent.kt. Not ported:
// NON_PUBLIC_DATA_COPY_CALL_FROM_PUBLIC_INLINE,
// CALLABLE_REFERENCE_TO_LESS_VISIBLE_DECLARATION_IN_INLINE.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

func inlineDeclSymbol(ctx *Context, a Arena, d sema.DeclId) sema.CallableSymbol {
	if d == 0 {
		return 0
	}
	if s := ctx.SymbolOf(a, d); s.Kind == resolver.DeclCallable {
		return s.Callable
	}
	return 0
}

// functionTypeKindOf is `ConeKotlinType.functionTypeKind(session)` of a fully expanded type.
func functionTypeKindOf(ctx *Context, t sema.TypeId) (sema.FunctionTypeKind, bool) {
	cid := fullyExpanded(ctx, t).LowerBoundIfFlexible().ClassId()
	if cid == 0 {
		return 0, false
	}
	return sema.FunctionTypeKindOf(cid)
}

// isInlinableParameter is `FirValueParameter.isInlinable`.
func isInlinableParameter(ctx *Context, p *sema.ValueParam) bool {
	if p.IsNoinline {
		return false
	}
	t := fullyExpanded(ctx, p.Type)
	if t.IsMarkedNullable() {
		return false
	}
	k, ok := functionTypeKindOf(ctx, t)
	return ok && k.IsInlineable()
}

// --------------------------------------------------------------------------- declarations

// reifiedTypeParameterChecker is FirReifiedTypeParameterChecker.
func reifiedTypeParameterChecker(ctx *Context, d *DeclNode, r *Reporter) {
	t, ok := d.Decl.Kind.(*hir.TypeParameterDecl)
	if !ok || !t.IsReified || len(ctx.ContainingDeclarations) == 0 {
		return
	}
	container := &ctx.ContainingDeclarations[len(ctx.ContainingDeclarations)-1]
	forbid := false
	switch k := container.Decl.Kind.(type) {
	case *hir.ClassDecl:
		forbid = !k.IsAnonymousObject
	case *hir.FunctionDecl:
		forbid = container.Symbol.Kind == resolver.DeclCallable && !isInline(container.Symbol.Callable)
	case *hir.PropertyDecl:
		forbid = !areAccessorsInline(ctx, container.Arena, k)
	}
	if forbid {
		r.Report(d.Decl.Source, "REIFIED_TYPE_PARAMETER_NO_INLINE")
	}
	if _, ok := container.Decl.Kind.(*hir.TypeAliasDecl); ok {
		r.ReportDeprecation(d.Decl.Source, "REIFIED_TYPE_PARAMETER_ON_ALIAS", ctx.Language())
	}
}

// areAccessorsInline is `areAccessorsInline`.
func areAccessorsInline(ctx *Context, a Arena, p *hir.PropertyDecl) bool {
	inline := func(d sema.DeclId) bool {
		s := inlineDeclSymbol(ctx, a, d)
		return s != 0 && isInline(s)
	}
	return inline(p.Getter) && (!p.IsVar || inline(p.Setter))
}

// inlineDeclarationChecker is FirInlineDeclarationChecker (a function checker: named
// functions, constructors, accessors and anonymous functions).
func inlineDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	var parameters []sema.DeclId
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		parameters = k.ValueParameters
	case *hir.ConstructorDecl:
		parameters = k.ValueParameters
	case *hir.AccessorDecl:
		parameters = k.ValueParameters
	case *hir.AnonymousFunctionDecl:
		parameters = k.ValueParameters
	default:
		return
	}
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	if !isInline(symbol) {
		// `checkParametersInNotInline`.
		for _, p := range parameters {
			pd := d.Arena.Decl(p)
			if vp, ok := pd.Kind.(*hir.ValueParameterDecl); ok && (vp.IsNoinline || vp.IsCrossinline) {
				r.Report(pd.Source, "ILLEGAL_INLINE_PARAMETER_MODIFIER")
			}
		}
		return
	}
	if _, ok := d.Decl.Kind.(*hir.AnonymousFunctionDecl); ok {
		// isLocalDeclaredInBlock: an anonymous function always is (`inline fun() {}`).
		r.Report(d.Decl.Source, "NOT_YET_SUPPORTED_LOCAL_INLINE_FUNCTION")
		return
	}
	f, ok := d.Decl.Kind.(*hir.FunctionDecl)
	if !ok {
		return
	}
	// `FirJvmInlineCheckerComponent.isGenerallyOk`.
	// `isLocalDeclaredInBlock`: not a member of a local class.
	inClass := false
	if n := len(ctx.ContainingDeclarations); n > 0 {
		_, inClass = ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.ClassDecl)
	}
	if f.IsLocal && !inClass {
		r.Report(d.Decl.Source, "NOT_YET_SUPPORTED_LOCAL_INLINE_FUNCTION")
		return
	}
	checkInlineCallableDeclaration(ctx, d, symbol, r)
}

// checkInlineCallableDeclaration is `checkCallableDeclaration` (named functions and
// properties).
func checkInlineCallableDeclaration(ctx *Context, d *DeclNode, symbol sema.CallableSymbol, r *Reporter) {
	status, ok := symbol.Data().Status.Get()
	if !ok {
		return
	}
	overrides := status.Has(sema.StatusOverride) && hasDirectOverridden(ctx, symbol)
	if f, ok := d.Decl.Kind.(*hir.FunctionDecl); ok {
		checkInlineParameters(ctx, d, f, symbol, status, overrides, r)
		checkNothingToInline(ctx, d, f, symbol, status, r)
	}
	checkInlineContextParameters(ctx, d, symbol, r)
	canBeInlined := checkCanBeInlined(ctx, d, symbol, status, r)
	if canBeInlined && overrides {
		r.Report(d.Decl.Source, "OVERRIDE_BY_INLINE")
	}
}

// containingClassSymbol is the class symbol of the innermost containing declaration.
func containingClassSymbol(ctx *Context) (sema.ClassSymbol, bool) {
	if n := len(ctx.ContainingDeclarations); n > 0 {
		if s := ctx.ContainingDeclarations[n-1].Symbol; s.Kind == resolver.DeclClass {
			return s.Class, true
		}
	}
	return 0, false
}

// hasDirectOverridden is `directOverriddenSymbolsSafe().isNotEmpty()`.
func hasDirectOverridden(ctx *Context, member sema.CallableSymbol) bool {
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return false
	}
	class, ok := containingClassSymbol(ctx)
	if !ok || classReachesItself(ctx, class) {
		return false
	}
	var kind memberscope.OverriddenKind
	switch member.Kind() {
	case sema.CallableFunction:
		kind = memberscope.OverriddenFunction
	case sema.CallableProperty:
		kind = memberscope.OverriddenProperty
	default:
		return false
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	memberscope.Prewarm(scope, kind, member.Name())
	return len(memberscope.GetDirectOverridden(scope, member, true)) > 0
}

// checkInlineParameters is `checkParameters`.
func checkInlineParameters(ctx *Context, d *DeclNode, f *hir.FunctionDecl, symbol sema.CallableSymbol, status sema.Status, overrides bool, r *Reporter) {
	isSuspend := status.Has(sema.StatusSuspend)
	signature := calls.SignatureOfCallable(symbol)
	for i, p := range f.ValueParameters {
		pd := d.Arena.Decl(p)
		vp, ok := pd.Kind.(*hir.ValueParameterDecl)
		if !ok || i >= len(signature.ValueParameters) {
			continue
		}
		param := &signature.ValueParameters[i]
		t := fullyExpanded(ctx, param.Type)
		kind, isFunctional := functionTypeKindOf(ctx, t)
		isSuspendFunctionType := isFunctional && (kind == sema.SuspendFunctionKind || kind == sema.KSuspendFunctionKind)
		if !isFunctional && (vp.IsNoinline || vp.IsCrossinline) {
			r.Report(pd.Source, "ILLEGAL_INLINE_PARAMETER_MODIFIER")
		}
		if vp.IsNoinline {
			continue
		}
		if isSuspend && vp.DefaultValue != nil && isSuspendFunctionType {
			r.Report(pd.Source, "NOT_YET_SUPPORTED_IN_INLINE", "Suspend functional parameters with default values")
		}
		if isSuspendFunctionType && !vp.IsCrossinline && !isSuspend {
			r.Report(pd.Source, "INLINE_SUSPEND_FUNCTION_TYPE_UNSUPPORTED")
		}
		if t.IsMarkedNullable() && isFunctional {
			r.Report(pd.Source, "NULLABLE_INLINE_PARAMETER", resolver.RenderValueParameter(ctx.R, ctx.Session, param), resolver.RenderCallableSymbol(ctx.R, ctx.Session, symbol))
		}
		if isFunctional && vp.DefaultValue != nil {
			if root, ok := codeRoot(ctx, d.Arena, *vp.DefaultValue); ok && !isInlinableDefaultValue(ctx, root) {
				r.Report(root.Expr.Source, "INVALID_DEFAULT_FUNCTIONAL_PARAMETER_FOR_INLINE", resolver.RenderValueParameter(ctx.R, ctx.Session, param))
			}
		}
	}
	if overrides {
		for _, t := range f.TypeParameters {
			td := d.Arena.Decl(t)
			if tp, ok := td.Kind.(*hir.TypeParameterDecl); ok && tp.IsReified {
				r.Report(td.Source, "REIFIED_TYPE_PARAMETER_IN_OVERRIDE")
			}
		}
		checkParametersWithInheritedDefaultValues(ctx, d, f, symbol, r)
	}
}

// checkParametersWithInheritedDefaultValues is
// `FirInlineCheckerPlatformSpecificComponent.checkParametersWithInheritedDefaultValues`.
func checkParametersWithInheritedDefaultValues(ctx *Context, d *DeclNode, f *hir.FunctionDecl, symbol sema.CallableSymbol, r *Reporter) {
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return
	}
	class, ok := containingClassSymbol(ctx)
	if !ok {
		return
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	memberscope.Prewarm(scope, memberscope.OverriddenFunction, symbol.Name())
	hasDefault := make([]bool, len(f.ValueParameters))
	// Every overridden function (the direct ones and theirs).
	memberscope.ProcessAllOverridden(scope, memberscope.OverriddenFunction, symbol, func(o sema.CallableSymbol) memberscope.ProcessorAction {
		if signature, ok := o.Data().Signature.Get(); ok && signature != nil {
			for i, p := range signature.ValueParameters {
				if p.HasDefault && i < len(hasDefault) {
					hasDefault[i] = true
				}
			}
		}
		return memberscope.Next
	})
	for i, p := range f.ValueParameters {
		pd := d.Arena.Decl(p)
		if vp, ok := pd.Kind.(*hir.ValueParameterDecl); ok && vp.DefaultValue == nil && hasDefault[i] {
			r.Report(pd.Source, "NOT_YET_SUPPORTED_IN_INLINE", "Parameters with inherited default values")
		}
	}
}

// isInsideInlineContext is `FirInlineBodyNamedFunctionChecker.isInsideInlineContext`: the
// declaration is in the body of a non-local inline function, not inside an object in it.
func isInsideInlineContext(ctx *Context) bool {
	for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		c := &ctx.ContainingDeclarations[i]
		inline := c.Symbol.Kind == resolver.DeclCallable && isInline(c.Symbol.Callable)
		switch k := c.Decl.Kind.(type) {
		case *hir.FunctionDecl:
			if inline && !k.IsLocal {
				return true
			}
		case *hir.AccessorDecl:
			if inline {
				return true
			}
		case *hir.ClassDecl:
			if k.IsAnonymousObject || k.ClassKind == sema.KindObject {
				return false
			}
		}
	}
	return false
}

// inlineBodyNamedFunctionChecker is FirInlineBodyNamedFunctionChecker.
func inlineBodyNamedFunctionChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.FunctionDecl); ok && ctx.InlineFunction != 0 && isInsideInlineContext(ctx) {
		r.Report(d.Decl.Source, "NOT_YET_SUPPORTED_IN_INLINE", "Local functions")
	}
}

// inlineBodyRegularClassChecker is FirInlineBodyRegularClassChecker.
func inlineBodyRegularClassChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok {
		return
	}
	if k.ClassKind != sema.KindObject && k.ClassKind != sema.KindEnumEntry && ctx.InlineFunction != 0 && isInsideInlineContext(ctx) {
		r.Report(d.Decl.Source, "NOT_YET_SUPPORTED_IN_INLINE", "Local classes")
	}
}

// isInlinableDefaultValue is `isInlinableDefaultValue`.
func isInlinableDefaultValue(ctx *Context, e ExprNode) bool {
	switch k := e.Expr.Kind.(type) {
	case *hir.CallableReference, *hir.AnonymousFunctionExpr:
		return true
	case *hir.Literal:
		return k.Kind == hir.LitNull
	case *hir.Call:
		return !supports(ctx, FeatureProhibitFunctionCallsInDefaultParametersOfInline)
	}
	return false
}

// checkInlineContextParameters is `checkContextParameters`.
func checkInlineContextParameters(ctx *Context, d *DeclNode, symbol sema.CallableSymbol, r *Reporter) {
	var decls []sema.DeclId
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		decls = k.ContextParameters
	case *hir.PropertyDecl:
		decls = k.ContextParameters
	default:
		return
	}
	signature := calls.SignatureOfCallable(symbol)
	for i, p := range decls {
		pd := d.Arena.Decl(p)
		vp, ok := pd.Kind.(*hir.ValueParameterDecl)
		if !ok || i >= len(signature.ContextParameters) {
			continue
		}
		param := &signature.ContextParameters[i]
		if _, ok := functionTypeKindOf(ctx, param.Type); !ok {
			if vp.IsNoinline || vp.IsCrossinline {
				r.Report(pd.Source, "ILLEGAL_INLINE_PARAMETER_MODIFIER")
			}
			continue
		}
		if !vp.IsNoinline {
			r.Report(pd.Source, "CONTEXT_PARAMETER_MUST_BE_NOINLINE", resolver.RenderValueParameter(ctx.R, ctx.Session, param), resolver.RenderCallableSymbol(ctx.R, ctx.Session, symbol))
		}
	}
}

// checkNothingToInline is `checkNothingToInline`.
func checkNothingToInline(ctx *Context, d *DeclNode, f *hir.FunctionDecl, symbol sema.CallableSymbol, status sema.Status, r *Reporter) {
	if status.Has(sema.StatusExpect) || status.Has(sema.StatusSuspend) {
		return
	}
	for _, t := range f.TypeParameters {
		if tp, ok := d.Arena.Decl(t).Kind.(*hir.TypeParameterDecl); ok && tp.IsReified {
			return
		}
	}
	signature := calls.SignatureOfCallable(symbol)
	for i := range signature.ValueParameters {
		if isInlinableParameter(ctx, &signature.ValueParameters[i]) {
			return
		}
	}
	for i := range signature.ContextParameters {
		if isInlinableParameter(ctx, &signature.ContextParameters[i]) {
			return
		}
	}
	// `isInlineOnly`.
	inlineOnly := sema.StandardClassIDs().Annotations.InlineOnly
	annotations, ok := symbol.Data().Annotations.Get()
	if !ok {
		return
	}
	for _, a := range annotations {
		if a.ClassId == inlineOnly {
			return
		}
	}
	r.Report(d.Decl.Source, "NOTHING_TO_INLINE")
}

// checkCanBeInlined is `checkCanBeInlined`.
func checkCanBeInlined(ctx *Context, d *DeclNode, symbol sema.CallableSymbol, status sema.Status, r *Reporter) bool {
	// `containingClassLookupTag() == null`.
	n := len(ctx.ContainingDeclarations)
	if n == 0 {
		return true
	}
	if _, ok := ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.ClassDecl); !ok {
		return true
	}
	v, ok := callableEffectiveVisibility(ctx, symbol)
	if !ok || v.Kind == evPrivateInClass {
		return true
	}
	if !isInlineEffectivelyFinal(ctx, d, symbol, status) {
		if !d.Decl.Source.IsDesugared(sema.DPropertyFromParameter) {
			r.Report(d.Decl.Source, "DECLARATION_CANT_BE_INLINED")
		}
		return false
	}
	return true
}

// isInlineEffectivelyFinal is `isEffectivelyFinal`: final, or a member of a final class other than
// an enum class.
func isInlineEffectivelyFinal(ctx *Context, d *DeclNode, symbol sema.CallableSymbol, status sema.Status) bool {
	// The status of members of local classes does not make overrides open: the modality as
	// written (an override is open unless `final`).
	var isFinal bool
	if symbol.Data().Origin.Kind == sema.OriginLocal {
		m := d.Decl.Modifiers
		isFinal = m.Has(hir.ModFinal) || !(m.Has(hir.ModOpen) || m.Has(hir.ModAbstract) || m.Has(hir.ModOverride))
	} else {
		isFinal = status.Modality == sema.Final
	}
	if isFinal {
		return true
	}
	n := len(ctx.ContainingDeclarations)
	if n == 0 {
		return true
	}
	container := &ctx.ContainingDeclarations[n-1]
	k, ok := isRegularClassDecl(container.Decl)
	if !ok {
		return true
	}
	if container.Symbol.Kind == resolver.DeclClass {
		return k.ClassKind != sema.KindEnumClass && ctx.R.ClassStatus(container.Symbol.Class).Modality == sema.Final
	}
	// A local class without a symbol here: its modality as written.
	m := container.Decl.Modifiers
	return k.ClassKind == sema.KindClass && !(m.Has(hir.ModOpen) || m.Has(hir.ModAbstract) || m.Has(hir.ModSealed))
}

// inlinePropertyChecker is FirInlinePropertyChecker.
func inlinePropertyChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok {
		return
	}
	inline := func(a sema.DeclId) bool {
		s := inlineDeclSymbol(ctx, d.Arena, a)
		return s != 0 && isInline(s)
	}
	if !inline(p.Getter) && !inline(p.Setter) {
		return
	}
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	checkInlineCallableDeclaration(ctx, d, symbol, r)
	status, ok := symbol.Data().Status.Get()
	if !ok {
		return
	}
	if propertyHasBackingField(ctx, d.Arena, p, symbol, status) || p.Delegate != nil {
		if d.Decl.Source.IsDesugared(sema.DPropertyFromParameter) {
			r.ReportDeprecation(d.Decl.Source, "INLINE_PROPERTY_WITH_BACKING_FIELD_DEPRECATION", ctx.Language())
		} else {
			r.Report(d.Decl.Source, "INLINE_PROPERTY_WITH_BACKING_FIELD")
		}
	}
}

// --------------------------------------------------------------------------- inline bodies

// callArena is the arena of an element of callsOrAssignments (ok false: its body is gone).
func callArena(ctx *Context, current Arena, b sema.BodyId) (Arena, bool) {
	if b == current.Body {
		return current, true
	}
	if b == 0 {
		return Arena{A: &ctx.File.Arena}, true
	}
	a, _, ok := ctx.Bodies.Resolved(b)
	if !ok {
		return Arena{}, false
	}
	return Arena{A: a, Body: b}, true
}

// resolvedAccessOf is the resolution of a qualified access, call, callable reference or
// component call.
func resolvedAccessOf(e *hir.Expr) *hir.ResolvedAccess {
	switch k := e.Kind.(type) {
	case *hir.QualifiedAccess:
		return k.Resolved
	case *hir.Call:
		return k.Resolved
	case *hir.CallableReference:
		return k.Resolved
	case *hir.ComponentCall:
		return k.Resolved
	}
	return nil
}

// inlineBodyChecker is FirInlineBodyResolvableExpressionChecker (qualified accesses and
// delegated constructor calls) and FirInlineBodyVariableAssignmentChecker (assignments,
// checked with the setter).
func inlineBodyChecker(ctx *Context, e *ExprNode, r *Reporter) {
	inlineFunction := ctx.InlineFunction
	if inlineFunction == 0 {
		return
	}
	// `isContractBody`: the legacy `contract { }` call of the function is not part of its body.
	if isInsideContractCall(ctx) {
		return
	}
	b := inlineBody{ctx, inlineFunction}
	var target sema.CallableSymbol
	switch e.Expr.Kind.(type) {
	case *hir.QualifiedAccess, *hir.Call, *hir.CallableReference, *hir.ComponentCall, *hir.DelegatedConstructorCall:
		target = resolvedCallable(*e)
		if target == 0 {
			return
		}
	case *hir.Assignment:
		property := assignedProperty(*e)
		if property == 0 {
			return
		}
		accessors, _ := property.Data().Accessors.Get()
		setter := accessors.Setter
		if setter == 0 || e.Expr.Source.Src.IsNone() {
			return
		}
		if !ctx.InlineBodySuppressed {
			b.checkVisibilityAndAccess(*e, setter, property, r)
			checkRecursion(ctx, inlineFunction, setter, e.Expr.Source, r)
		}
		return
	default:
		return
	}
	if e.Expr.Source.Src.IsNone() {
		return
	}
	if !ctx.InlineBodySuppressed {
		b.checkVisibilityAndAccess(*e, target, 0, r)
		checkRecursion(ctx, inlineFunction, target, e.Expr.Source, r)
	}
	b.checkInlinableParameters(*e, target, r)
}

// isInsideContractCall: the checked element is inside the legacy `contract { }` call of the
// innermost containing function or accessor.
func isInsideContractCall(ctx *Context) bool {
	for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		var code *hir.Code
		var contract *hir.ContractDescription
		switch k := ctx.ContainingDeclarations[i].Decl.Kind.(type) {
		case *hir.FunctionDecl:
			code, contract = k.Body, k.Contract
		case *hir.AccessorDecl:
			code, contract = k.Body, k.Contract
		case *hir.ClassDecl:
			return false
		default:
			continue
		}
		contract = contractCallBlock(ctx, ctx.ContainingDeclarations[i].Arena, ctx.ContainingDeclarations[i].Symbol, contract)
		if code == nil || contract == nil {
			return false
		}
		for _, c := range ctx.callsOrAssignments {
			if c.Body == code.Body && c.Expr == contract.ContractCall {
				return true
			}
		}
		return false
	}
	return false
}

// assignedProperty is the property assigned by an assignment
// (`calleeReference?.toResolvedCallableSymbol() as? FirPropertySymbol`).
func assignedProperty(e ExprNode) sema.CallableSymbol {
	k, ok := e.Expr.Kind.(*hir.Assignment)
	if !ok {
		return 0
	}
	c := resolvedCallable(e.at(k.LValue))
	if c == 0 || c.Kind() != sema.CallableProperty {
		return 0
	}
	return c
}

// checkRecursion is `checkRecursion`.
func checkRecursion(ctx *Context, inlineFunction, target sema.CallableSymbol, source sema.Source, r *Reporter) {
	if target == inlineFunction {
		r.Report(source, "RECURSION_IN_INLINE", resolver.RenderCallableSymbol(ctx.R, ctx.Session, target))
	}
}

type inlineBody struct {
	ctx            *Context
	inlineFunction sema.CallableSymbol
}

// publicApi is `EffectiveVisibility.publicApi`.
func publicApi(v effectiveVisibility) bool {
	return v.Kind == evPublic || v.Kind == evProtected || v.Kind == evProtectedBound
}

// privateApi is `EffectiveVisibility.privateApi`.
func privateApi(v effectiveVisibility) bool {
	return v.Kind == evPrivateInClass || v.Kind == evPrivateInFile
}

func hasPublishedApi(annotations []sema.AnnotationValue) bool {
	id := sema.StandardClassIDs().Annotations.PublishedApi
	for _, a := range annotations {
		if a.ClassId == id {
			return true
		}
	}
	return false
}

// publishedEffectiveVisibility is `publishedApiEffectiveVisibility ?: effectiveVisibility` of
// a callable; an accessor takes the published visibility of its property (property, or the
// containing property). Not ok (not checked) for declarations whose recorded visibility is not
// modelled here: SAM constructors through type aliases, type alias constructors, intersection
// and delegated members, plugin members.
func (b inlineBody) publishedEffectiveVisibility(c, property sema.CallableSymbol) (effectiveVisibility, bool) {
	ctx := b.ctx
	for {
		d := c.Data()
		if d.Origin.Kind == sema.OriginPlugin {
			return effectiveVisibility{}, false
		}
		if d.Origin.Kind != sema.OriginSynthetic {
			break
		}
		switch d.Origin.Synthetic {
		case sema.SynFakeOverride, sema.SynSubstitutionOverrideCallSite:
			if d.Original == 0 {
				return effectiveVisibility{}, false
			}
			c = d.Original
			continue
		case sema.SynSamConstructor:
			// The SAM constructor of a fun interface has the interface's status
			// (`buildSamConstructorForRegularClass`).
			if d.Original != 0 {
				return effectiveVisibility{}, false
			}
			t, ok := d.ReturnType.Get()
			if !ok || t.ClassId() == 0 {
				return effectiveVisibility{}, false
			}
			class, ok := ctx.R.ClassLike(ctx.Session, t.ClassId())
			if !ok {
				return effectiveVisibility{}, false
			}
			return b.classPublishedEffectiveVisibility(class)
		case sema.SynTypeAliasConstructor, sema.SynIntersectionOverride, sema.SynDelegated:
			return effectiveVisibility{}, false
		}
		break
	}
	normal, ok := callableEffectiveVisibility(ctx, c)
	if !ok {
		return effectiveVisibility{}, false
	}
	if calls.IsLocalSymbol(c) {
		return normal, true
	}
	if c.Kind() == sema.CallablePropertyAccessor {
		if property != 0 {
			c = property
		} else if p := b.containingPropertyOf(c); p != 0 {
			c = p
		}
	}
	status, ok := c.Data().Status.Get()
	if !ok {
		return effectiveVisibility{}, false
	}
	annotations, _ := c.Data().Annotations.Get()
	return b.withPublishedApi(normal, status.Visibility, hasPublishedApi(annotations), c.Data().DispatchClass)
}

// classPublishedEffectiveVisibility is `publishedApiEffectiveVisibility ?:
// effectiveVisibility` of a class (a companion object accessed through its qualifier).
func (b inlineBody) classPublishedEffectiveVisibility(class sema.ClassSymbol) (effectiveVisibility, bool) {
	normal, ok := classEffectiveVisibility(b.ctx, class)
	if !ok {
		return effectiveVisibility{}, false
	}
	if class.ClassId().IsLocal() {
		return normal, true
	}
	annotations, _ := class.Data().Annotations.Get()
	status, ok := class.Data().Status.Get()
	if !ok {
		return effectiveVisibility{}, false
	}
	outer, _ := class.ClassId().Outer()
	return b.withPublishedApi(normal, status.Visibility, hasPublishedApi(annotations), outer)
}

// withPublishedApi is the effective visibility of a declaration of visibility in container
// (normal without @PublishedApi), with @PublishedApi of the declaration (annotated) and its
// containing classes taken into account.
func (b inlineBody) withPublishedApi(normal effectiveVisibility, visibility sema.Visibility, annotated bool, container sema.ClassId) (effectiveVisibility, bool) {
	ctx := b.ctx
	selfPublished := annotated && visibility == sema.Internal
	// Containing classes, outermost first, with their published flags.
	type link struct {
		id        sema.ClassId
		v         sema.Visibility
		published bool
	}
	var chain []link
	anyPublished := false
	for next := container; next != 0; {
		if next.IsLocal() {
			return normal, true
		}
		class, ok := ctx.R.ClassLike(ctx.Session, next)
		if !ok {
			return effectiveVisibility{}, false
		}
		st, ok := class.Data().Status.Get()
		if !ok {
			return effectiveVisibility{}, false
		}
		annotations, _ := class.Data().Annotations.Get()
		p := hasPublishedApi(annotations) && st.Visibility == sema.Internal
		anyPublished = anyPublished || p
		chain = append(chain, link{next, st.Visibility, p})
		next, _ = next.Outer()
	}
	if !selfPublished && !anyPublished {
		return normal, true
	}
	result := ev(evPublic)
	for i := len(chain) - 1; i >= 0; i-- {
		own := ev(evPublic)
		if !chain[i].published {
			outer, _ := chain[i].id.Outer()
			own = toEffectiveVisibility(chain[i].v, outer, true)
		}
		result = inlineLowerBound(ctx, result, own)
	}
	own := ev(evPublic)
	if !selfPublished {
		own = toEffectiveVisibility(visibility, container, false)
	}
	return inlineLowerBound(ctx, result, own), true
}

// containingPropertyOf is the property of an accessor among the containing declarations.
func (b inlineBody) containingPropertyOf(accessor sema.CallableSymbol) sema.CallableSymbol {
	for i := len(b.ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		c := &b.ctx.ContainingDeclarations[i]
		if _, ok := c.Decl.Kind.(*hir.PropertyDecl); !ok || c.Symbol.Kind != resolver.DeclCallable {
			continue
		}
		p := c.Symbol.Callable
		if a, ok := p.Data().Accessors.Get(); ok && (a.Getter == accessor || a.Setter == accessor) {
			return p
		}
	}
	return 0
}

// checkVisibilityAndAccess is `checkVisibilityAndAccess` with `checkAccessedDeclaration`;
// property: the property of an accessed setter.
func (b inlineBody) checkVisibilityAndAccess(e ExprNode, called, property sema.CallableSymbol, r *Reporter) {
	ctx := b.ctx
	// Access of a backing field (e.g. from a getter) is not important (`BACKING_FIELD`).
	isBackingField := false
	if o := called.Data().Origin; o.Kind == sema.OriginSource {
		_, isBackingField = ctx.R.HirFile(o.File).Arena.Decl(o.Decl).Kind.(*hir.BackingFieldDecl)
	}
	if called.Name().String() == "field" || isBackingField {
		return
	}
	inlineEv, ok := b.publishedEffectiveVisibility(b.inlineFunction, 0)
	if !ok {
		return
	}
	recorded, ok := b.publishedEffectiveVisibility(called, property)
	if !ok {
		return
	}
	// `accessedDeclarationEffectiveVisibility`.
	accessed := recorded
	if recorded.Kind == evLocal || b.isReachableDueToLocalDispatchReceiver(e, recorded) {
		accessed = ev(evPublic)
	}
	source := e.Expr.Source
	if publicApi(inlineEv) && !publicApi(accessed) && accessed.Kind != evLocal {
		r.Report(source, b.nonPublicCallFactory(e, called), symbolKind(called), symbolKind(b.inlineFunction))
	} else if !privateApi(inlineEv) && isInsidePrivateClass(ctx, called) {
		r.Report(source, "PRIVATE_CLASS_MEMBER_FROM_INLINE", resolver.RenderCallableSymbol(ctx.R, ctx.Session, called), resolver.RenderCallableSymbol(ctx.R, ctx.Session, b.inlineFunction))
	}
	if publicApi(inlineEv) && publicApi(accessed) {
		b.checkSuperCalls(e, called, r)
	}
	_, isDelegatedConstructorCall := e.Expr.Kind.(*hir.DelegatedConstructorCall)
	if publicApi(inlineEv) && publicApi(accessed) && inlineEv.toVisibility() != sema.Protected && accessed.toVisibility() == sema.Protected && !isDelegatedConstructorCall {
		factory := "PROTECTED_CALL_FROM_PUBLIC_INLINE_ERROR"
		if called.Kind() == sema.CallableConstructor {
			factory = "PROTECTED_CONSTRUCTOR_CALL_FROM_PUBLIC_INLINE"
		}
		r.Report(source, factory, symbolKind(b.inlineFunction), resolver.RenderCallableSymbol(ctx.R, ctx.Session, called))
	}
}

// checkAccessedClassDeclaration is `checkAccessedDeclaration` of a class (a companion object
// accessed through its qualifier, which has no dispatch receiver).
func (b inlineBody) checkAccessedClassDeclaration(class sema.ClassSymbol, source sema.Source, r *Reporter) {
	ctx := b.ctx
	inlineEv, ok := b.publishedEffectiveVisibility(b.inlineFunction, 0)
	if !ok {
		return
	}
	recorded, ok := b.classPublishedEffectiveVisibility(class)
	if !ok {
		return
	}
	accessed := recorded
	if recorded.Kind == evLocal {
		accessed = ev(evPublic)
	}
	if publicApi(inlineEv) && !publicApi(accessed) && accessed.Kind != evLocal {
		r.Report(source, "NON_PUBLIC_CALL_FROM_PUBLIC_INLINE", "object", symbolKind(b.inlineFunction))
		return
	}
	// `isInsidePrivateClass`: the containing class is private.
	inPrivateClass := false
	if outer, ok := class.ClassId().Outer(); ok {
		if o, ok := ctx.R.ClassLike(ctx.Session, outer); ok {
			if s, ok := o.Data().Status.Get(); ok {
				inPrivateClass = s.Visibility == sema.Private || s.Visibility == sema.PrivateToThis
			}
		}
	}
	if !privateApi(inlineEv) && inPrivateClass {
		r.Report(source, "PRIVATE_CLASS_MEMBER_FROM_INLINE", resolver.RenderSym(ctx.R, ctx.Session, resolver.ClassSym(class)), resolver.RenderCallableSymbol(ctx.R, ctx.Session, b.inlineFunction))
	}
}

// checkSuperCalls is `checkSuperCalls`: `super.member` where `super` is not that of a class
// declared in the inline function.
func (b inlineBody) checkSuperCalls(e ExprNode, called sema.CallableSymbol, r *Reporter) {
	var access *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		access = k.Resolved
	case *hir.Call:
		access = k.Resolved
	}
	if access == nil || access.DispatchReceiver == 0 {
		return
	}
	receiver := e.at(access.DispatchReceiver)
	q, ok := receiver.Expr.Kind.(*hir.QualifiedAccess)
	if !ok || q.Callee.Kind != hir.RefSuper || q.Resolved == nil || q.Resolved.DispatchReceiver == 0 {
		return
	}
	// `receiver.dispatchReceiver?.resolvedType`: the class `super` belongs to.
	owner := e.Arena.Expr(q.Resolved.DispatchReceiver).Ty
	if owner == 0 {
		return
	}
	class := fullyExpanded(b.ctx, owner).LowerBoundIfFlexible().ClassId()
	// `isDefinedInInlineFunction`: an anonymous object or a local class.
	if class != 0 && !class.IsLocal() {
		r.Report(receiver.Expr.Source, "SUPER_CALL_FROM_PUBLIC_INLINE", symbolKind(called))
	}
}

// isReachableDueToLocalDispatchReceiver is `isReachableDueToLocalDispatchReceiver`: the
// dispatch receiver is of a local class from which a declaration of visibility accessed is
// reachable as a protected member.
func (b inlineBody) isReachableDueToLocalDispatchReceiver(e ExprNode, accessed effectiveVisibility) bool {
	access := resolvedAccessOf(e.Expr)
	if access == nil || access.DispatchReceiver == 0 {
		return false
	}
	t := e.Arena.Expr(access.DispatchReceiver).Ty
	if t == 0 {
		return false
	}
	class := fullyExpanded(b.ctx, t).LowerBoundIfFlexible().ClassId()
	if class == 0 || !class.IsLocal() {
		return false
	}
	switch b.ctx.evRelation(effectiveVisibility{Kind: evProtected, Container: class}, accessed) {
	case permSame, permLess:
		return true
	}
	return false
}

// nonPublicCallFactory is `getNonPublicCallFromPublicInlineFactory`
// (ProhibitPrivateOperatorCallInInline is enabled since 2.1).
func (b inlineBody) nonPublicCallFactory(e ExprNode, called sema.CallableSymbol) string {
	if isInline(called) {
		return "NON_PUBLIC_INLINE_CALL_FROM_PUBLIC_INLINE"
	}
	if called.Kind() == sema.CallableProperty {
		accessors, _ := called.Data().Accessors.Get()
		_, isAssignment := e.Expr.Kind.(*hir.Assignment)
		assigned := isAssignment || b.isAssignmentLhs(e)
		if assigned && accessors.Setter != 0 && isInline(accessors.Setter) {
			return "NON_PUBLIC_INLINE_CALL_FROM_PUBLIC_INLINE"
		} else if accessors.Getter != 0 && isInline(accessors.Getter) {
			return "NON_PUBLIC_INLINE_CALL_FROM_PUBLIC_INLINE"
		}
	}
	return "NON_PUBLIC_CALL_FROM_PUBLIC_INLINE"
}

// isAssignmentLhs: the access is the lhs of the containing assignment.
func (b inlineBody) isAssignmentLhs(e ExprNode) bool {
	n := len(b.ctx.callsOrAssignments)
	if n == 0 {
		return false
	}
	last := b.ctx.callsOrAssignments[n-1]
	a, ok := callArena(b.ctx, e.Arena, last.Body)
	if !ok || a.Body != e.Arena.Body {
		return false
	}
	k, ok := a.Expr(last.Expr).Kind.(*hir.Assignment)
	return ok && k.LValue == e.Id
}

// checkInlinableParameters is `InlinableParameterContext.check`.
func (b inlineBody) checkInlinableParameters(e ExprNode, target sema.CallableSymbol, r *Reporter) {
	ctx := b.ctx
	params, ok := b.inlinableParameters()
	if !ok {
		return
	}
	for _, p := range params {
		if p.Symbol == target {
			if !b.partOfCall(e) {
				r.Report(e.Expr.Source, "USAGE_IS_NOT_INLINABLE", resolver.RenderCallableSymbol(ctx.R, ctx.Session, target))
			}
			break
		}
	}
	if a := resolvedAccessOf(e.Expr); a != nil {
		for _, receiver := range []sema.ExprId{a.DispatchReceiver, a.ExtensionReceiver} {
			if receiver != 0 {
				b.checkReceiver(e, receiver, target, params, r)
			}
		}
	}
	switch e.Expr.Kind.(type) {
	case *hir.Call, *hir.ComponentCall, *hir.DelegatedConstructorCall:
		b.checkArgumentsOfCall(e, target, params, r)
	}
}

// inlinableParameters are the inlinable value parameters of the inline function.
func (b inlineBody) inlinableParameters() ([]*sema.ValueParam, bool) {
	sig, ok := b.inlineFunction.Data().Signature.Get()
	if !ok || sig == nil {
		return nil, false
	}
	var out []*sema.ValueParam
	for i := range sig.ValueParameters {
		if isInlinableParameter(b.ctx, &sig.ValueParameters[i]) {
			out = append(out, &sig.ValueParameters[i])
		}
	}
	return out, true
}

func findParam(params []*sema.ValueParam, symbol sema.CallableSymbol) *sema.ValueParam {
	for _, p := range params {
		if p.Symbol == symbol {
			return p
		}
	}
	return nil
}

// checkReceiver is `checkReceiver`.
func (b inlineBody) checkReceiver(e ExprNode, receiver sema.ExprId, target sema.CallableSymbol, params []*sema.ValueParam, r *Reporter) {
	ctx := b.ctx
	x := unwrapErrorAndSmartcast(e.at(receiver))
	symbol := resolvedCallable(x)
	if symbol == 0 {
		return
	}
	param := findParam(params, symbol)
	if param == nil {
		return
	}
	source := x.Expr.Source
	if source.Src.IsNone() {
		source = e.Expr.Source
	}
	_, isReference := e.Expr.Kind.(*hir.CallableReference)
	if !isInvokeOfSomeFunctionType(ctx, target) || isReference {
		r.Report(source, "USAGE_IS_NOT_INLINABLE", resolver.RenderCallableSymbol(ctx.R, ctx.Session, symbol))
	} else if !param.IsCrossinline && !b.isNonLocalReturnAllowed() {
		r.Report(source, "NON_LOCAL_RETURN_NOT_ALLOWED", resolver.RenderCallableSymbol(ctx.R, ctx.Session, symbol))
	}
}

// checkArgumentsOfCall is `checkArgumentsOfCall`.
func (b inlineBody) checkArgumentsOfCall(e ExprNode, target sema.CallableSymbol, params []*sema.ValueParam, r *Reporter) {
	ctx := b.ctx
	if ctx.IsContractBody {
		return
	}
	switch target.Kind() {
	case sema.CallableFunction, sema.CallableConstructor, sema.CallablePropertyAccessor, sema.CallableAnonymousFunction:
	default:
		return
	}
	var access *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.Call:
		access = k.Resolved
	case *hir.ComponentCall:
		access = k.Resolved
	case *hir.DelegatedConstructorCall:
		access = k.Resolved
	}
	if access == nil || !access.HasArgumentMapping {
		return
	}
	calledSignature, ok := target.Data().Signature.Get()
	if !ok || calledSignature == nil {
		return
	}
	for _, m := range access.ArgumentMapping {
		argument := unwrapErrorAndSmartcast(e.at(m.Expr))
		symbol := resolvedCallable(argument)
		if symbol == 0 {
			continue
		}
		original := findParam(params, symbol)
		if original == nil || int(m.Parameter) >= len(calledSignature.ValueParameters) {
			continue
		}
		valueParameter := &calledSignature.ValueParameters[m.Parameter]
		factory := "USAGE_IS_NOT_INLINABLE"
		if isInline(target) {
			switch {
			case !isInlinableParameter(ctx, valueParameter):
			case !original.IsCrossinline && (valueParameter.IsCrossinline || !b.isNonLocalReturnAllowed()):
				factory = "NON_LOCAL_RETURN_NOT_ALLOWED"
			default:
				continue
			}
		}
		r.Report(argument.Expr.Source, factory, resolver.RenderCallableSymbol(ctx.R, ctx.Session, symbol))
	}
}

// partOfCall is `partOfCall`: the access is the explicit receiver or an argument of the
// containing call.
func (b inlineBody) partOfCall(e ExprNode) bool {
	n := len(b.ctx.callsOrAssignments)
	if n == 0 {
		return false
	}
	last := b.ctx.callsOrAssignments[n-1]
	if last.Body != e.Arena.Body {
		return false
	}
	is := func(x sema.ExprId) bool { return x != 0 && unwrapErrorAndSmartcast(e.at(x)).Id == e.Id }
	mappedOrArguments := func(resolved *hir.ResolvedAccess, arguments []hir.Argument) bool {
		if resolved != nil && resolved.HasArgumentMapping {
			for _, a := range resolved.ArgumentMapping {
				if is(a.Expr) {
					return true
				}
			}
			return false
		}
		for _, a := range arguments {
			if is(a.Expr) {
				return true
			}
		}
		return false
	}
	switch k := e.Arena.Expr(last.Expr).Kind.(type) {
	case *hir.QualifiedAccess:
		return is(k.ExplicitReceiver)
	case *hir.CallableReference:
		return is(k.ExplicitReceiver)
	case *hir.Call:
		if is(k.ExplicitReceiver) {
			return true
		}
		// The receiver of an implicit `invoke` (`11.ext(11)` is `ext.invoke(11, 11)`).
		if k.Resolved != nil && is(k.Resolved.DispatchReceiver) {
			return true
		}
		// An unresolved or inapplicable call: its receiver and arguments are not known as
		// upstream has them.
		if k.Callee.Kind != hir.RefResolvedNamed {
			return true
		}
		return mappedOrArguments(k.Resolved, k.Arguments)
	case *hir.DelegatedConstructorCall:
		return mappedOrArguments(k.Resolved, k.Arguments)
	}
	return false
}

// isNonLocalReturnAllowed is `isNonLocalReturnAllowed`.
func (b inlineBody) isNonLocalReturnAllowed() bool {
	declarations := b.ctx.ContainingDeclarations
	index := -1
	for i := range declarations {
		if s := declarations[i].Symbol; s.Kind == resolver.DeclCallable && s.Callable == b.inlineFunction {
			index = i
			break
		}
	}
	if index < 0 {
		return true
	}
	for i := index + 1; i < len(declarations); i++ {
		c := &declarations[i]
		switch c.Decl.Kind.(type) {
		case *hir.AnonymousFunctionDecl:
		case *hir.FunctionDecl, *hir.ConstructorDecl, *hir.AccessorDecl, *hir.ClassDecl:
			return false
		default:
			continue
		}
		callee, parameter := b.callAndParameterOfLambda(c)
		if callee == 0 {
			return false
		}
		if !isInline(callee) && !isArrayLambdaConstructor(callee) {
			return false
		}
		if parameter.IsNoinline || parameter.IsCrossinline {
			return false
		}
	}
	return true
}

// callAndParameterOfLambda is `extractCallAndParameter`: the call (on callsOrAssignments)
// that takes the lambda c as an argument, and the parameter it is mapped to.
func (b inlineBody) callAndParameterOfLambda(c *Containing) (sema.CallableSymbol, *sema.ValueParam) {
	for _, x := range b.ctx.callsOrAssignments {
		if x.Body != c.Arena.Body {
			continue
		}
		call, ok := c.Arena.Expr(x.Expr).Kind.(*hir.Call)
		if !ok || call.Resolved == nil || !call.Resolved.HasArgumentMapping {
			continue
		}
		for _, m := range call.Resolved.ArgumentMapping {
			if f, ok := c.Arena.Expr(m.Expr).Kind.(*hir.AnonymousFunctionExpr); ok && f.Decl == c.Id {
				callee := resolvedCallable(newExprNode(c.Arena, x.Expr))
				if callee == 0 {
					return 0, nil
				}
				sig, ok := callee.Data().Signature.Get()
				if !ok || sig == nil || int(m.Parameter) >= len(sig.ValueParameters) {
					return 0, nil
				}
				return callee, &sig.ValueParameters[m.Parameter]
			}
		}
	}
	return 0, nil
}

func inlineLowerBound(ctx *Context, a, b effectiveVisibility) effectiveVisibility {
	switch ctx.evRelation(a, b) {
	case permSame, permLess:
		return a
	case permMore:
		return b
	}
	if (a.Kind == evProtected && b.Kind == evInternal) || (a.Kind == evInternal && b.Kind == evProtected) {
		return ev(evInternalProtectedBound)
	}
	return ev(evPrivateInClass)
}

// isArrayLambdaConstructor is `isArrayLambdaConstructor`: `Array(size) { }` and the primitive
// array constructors.
func isArrayLambdaConstructor(c sema.CallableSymbol) bool {
	if c.Kind() != sema.CallableConstructor {
		return false
	}
	ids := sema.StandardClassIDs()
	k := c.Data().DispatchClass
	isArray := k != 0 && k == ids.Array
	if !isArray && k != 0 {
		for _, a := range ids.PrimitiveArrayTypeByElementType {
			if a == k {
				isArray = true
				break
			}
		}
	}
	sig, ok := c.Data().Signature.Get()
	return isArray && ok && sig != nil && len(sig.ValueParameters) == 2
}

// isInvokeOfSomeFunctionType is `isInvokeOfSomeFunctionType`.
func isInvokeOfSomeFunctionType(ctx *Context, c sema.CallableSymbol) bool {
	if c.Kind() != sema.CallableFunction || c.Name().String() != "invoke" {
		return false
	}
	k := c.Data().DispatchClass
	if k == 0 {
		return false
	}
	if _, ok := sema.FunctionTypeKindOf(k); ok {
		return true
	}
	_, ok := ctx.R.ClassLike(ctx.Session, k)
	return !ok
}

// unwrapErrorAndSmartcast is `unwrapErrorExpression` (and smart casts, which are expressions
// of the same access).
func unwrapErrorAndSmartcast(e ExprNode) ExprNode {
	for {
		switch k := e.Expr.Kind.(type) {
		case *hir.ErrorExpr:
			if k.Expression == 0 {
				return e
			}
			e = e.at(k.Expression)
		case *hir.SmartCast:
			e = e.at(k.Original)
		default:
			return e
		}
	}
}

// isInsidePrivateClass is `isInsidePrivateClass`.
func isInsidePrivateClass(ctx *Context, c sema.CallableSymbol) bool {
	owner := c.Data().DispatchClass
	// Not for a class declared in the inline function itself (kotlinc 2.4.21 accepts the
	// constructor call of a `private inner class` of an object literal there).
	if owner == 0 || owner.IsLocal() {
		return false
	}
	class, ok := ctx.R.ClassLike(ctx.Session, owner)
	if !ok {
		return false
	}
	status := ctx.R.ClassStatus(class)
	if status.Visibility == sema.Private || status.Visibility == sema.PrivateToThis {
		return true
	}
	if status.Has(sema.StatusCompanion) {
		// The companion's own containing class.
		if outer, ok := owner.Outer(); ok {
			if o, ok := ctx.R.ClassLike(ctx.Session, outer); ok {
				v := ctx.R.ClassStatus(o).Visibility
				return v == sema.Private || v == sema.PrivateToThis
			}
		}
	}
	return false
}

// symbolKind is `FirDiagnosticRenderers.SYMBOL_KIND` of a callable.
func symbolKind(c sema.CallableSymbol) string {
	switch c.Kind() {
	case sema.CallablePropertyAccessor:
		return "property accessor"
	case sema.CallableConstructor:
		return "constructor"
	case sema.CallableFunction, sema.CallableAnonymousFunction:
		return "function"
	case sema.CallableProperty:
		return "property"
	case sema.CallableField:
		return "field"
	case sema.CallableEnumEntry:
		return "enum entry"
	case sema.CallableValueParameter:
		return "value parameter"
	}
	return "declaration"
}

// ------------------------------------------------- FirInlineExposedLessVisibleType*Checker

// lessVisibleVisibility is `InlineFunctionBodyContext.lessVisibleVisibilityOrNull` with
// `isLessVisibleThanInlineFunction`: the effective visibility of a class-like symbol when it
// is less visible than the inline function (inlineEv).
func lessVisibleVisibility(ctx *Context, class sema.ClassSymbol, ignoreLocal bool, inlineEv effectiveVisibility) (effectiveVisibility, bool) {
	if class.ClassId().IsLocal() && ignoreLocal {
		return effectiveVisibility{}, false
	}
	// `publishedApiEffectiveVisibility ?: effectiveVisibility`.
	published := func(c sema.ClassSymbol) bool {
		annotations, _ := c.Data().Annotations.Get()
		s, ok := c.Data().Status.Get()
		return hasPublishedApi(annotations) && ok && s.Visibility == sema.Internal
	}
	var chain []sema.ClassSymbol
	for next := class; next != 0; {
		if next.ClassId().IsLocal() {
			chain = nil
			break
		}
		chain = append(chain, next)
		outer, ok := next.ClassId().Outer()
		if !ok {
			break
		}
		o, ok := ctx.R.ClassLike(ctx.Session, outer)
		if !ok {
			break
		}
		next = o
	}
	anyPublished := false
	for _, c := range chain {
		if published(c) {
			anyPublished = true
			break
		}
	}
	var result effectiveVisibility
	if anyPublished {
		result = ev(evPublic)
		for i := len(chain) - 1; i >= 0; i-- {
			c := chain[i]
			own := ev(evPublic)
			if !published(c) {
				s, ok := c.Data().Status.Get()
				if !ok {
					return effectiveVisibility{}, false
				}
				outer, _ := c.ClassId().Outer()
				own = toEffectiveVisibility(s.Visibility, outer, true)
			}
			result = inlineLowerBound(ctx, result, own)
		}
	} else {
		v, ok := classEffectiveVisibility(ctx, class)
		if !ok {
			return effectiveVisibility{}, false
		}
		result = v
	}
	if result.Kind == evLocal && privateApi(inlineEv) {
		return effectiveVisibility{}, false
	}
	switch ctx.evRelation(result, inlineEv) {
	case permLess, permUnknown:
		return result, true
	}
	return effectiveVisibility{}, false
}

// insideAnnotation is `context.callsOrAssignments.any { it is FirAnnotation }`.
func insideAnnotation(ctx *Context, current Arena) bool {
	for _, c := range ctx.callsOrAssignments {
		a, ok := callArena(ctx, current, c.Body)
		if !ok {
			continue
		}
		if _, ok := a.Expr(c.Expr).Kind.(*hir.AnnotationCall); ok {
			return true
		}
	}
	return false
}

// classLikeOfType is the class-like symbol of a type as written (`toClassLikeSymbol`: a type
// alias is one).
func classLikeOfType(ctx *Context, t sema.TypeId) (sema.ClassSymbol, bool) {
	id := t.LowerBoundIfFlexible().ClassId()
	if id == 0 {
		return 0, false
	}
	return ctx.R.ClassLike(ctx.Session, id)
}

// inlineFunctionOfBody is the inline function of the body context (0: none or suppressed).
func inlineFunctionOfBody(ctx *Context) sema.CallableSymbol {
	if ctx.InlineBodySuppressed {
		return 0
	}
	return ctx.InlineFunction
}

// inlineExposedLessVisibleTypeChecker is FirInlineExposedLessVisibleTypeChecker: a type ref in
// an inline declaration names a class less visible than the declaration.
func inlineExposedLessVisibleTypeChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	inlineFunction := inlineFunctionOfBody(ctx)
	if inlineFunction == 0 || t.Ty == 0 || insideAnnotation(ctx, t.Arena) {
		return
	}
	inlineEv, ok := inlineBody{ctx, inlineFunction}.publishedEffectiveVisibility(inlineFunction, 0)
	if !ok {
		return
	}
	expanded := fullyExpanded(ctx, t.Ty)
	class, ok := classLikeOfType(ctx, expanded)
	if !ok {
		return
	}
	v, ok := lessVisibleVisibility(ctx, class, true, inlineEv)
	if !ok {
		return
	}
	r.ReportDeprecation(t.TypeRef.Source, "LESS_VISIBLE_TYPE_ACCESS_IN_INLINE", ctx.Language(), v.render(), renderType(expanded), inlineEv.render())
}

// forEachTypePreorder is `ConeKotlinType.forEachType` in Rust's order (the type before the
// types nested in it).
func forEachTypePreorder(t sema.TypeId, out []sema.TypeId) []sema.TypeId {
	out = append(out, t)
	switch t.Kind() {
	case sema.KFlexible:
		out = forEachTypePreorder(t.Value().Lower, out)
		out = forEachTypePreorder(t.Value().Upper, out)
	case sema.KDefinitelyNotNull:
		out = forEachTypePreorder(t.Value().Lower, out)
	case sema.KIntersection:
		for _, x := range t.Data().Types() {
			out = forEachTypePreorder(x, out)
		}
	case sema.KClass:
		for _, a := range t.TypeArguments() {
			if x, ok := a.TypeOrNone(); ok {
				out = forEachTypePreorder(x, out)
			}
		}
	}
	return out
}

// inlineExposedLessVisibleTypeQualifiedAccessChecker is
// FirInlineExposedLessVisibleTypeQualifiedAccessChecker: the signature of a declaration
// accessed from a non-public inline declaration has a type less visible than it.
func inlineExposedLessVisibleTypeQualifiedAccessChecker(ctx *Context, e *ExprNode, r *Reporter) {
	inlineFunction := inlineFunctionOfBody(ctx)
	if inlineFunction == 0 {
		return
	}
	switch e.Expr.Kind.(type) {
	case *hir.QualifiedAccess, *hir.Call, *hir.CallableReference, *hir.ComponentCall:
	default:
		return
	}
	resolved := resolvedAccessOf(e.Expr)
	symbol := resolvedCallable(*e)
	if symbol == 0 {
		return
	}
	inlineEv, ok := inlineBody{ctx, inlineFunction}.publishedEffectiveVisibility(inlineFunction, 0)
	if !ok {
		return
	}
	// Public functions get other diagnostics.
	if inlineEv.Kind == evPublic || insideAnnotation(ctx, e.Arena) {
		return
	}
	// A value parameter is not a local declaration (its signature type is checked).
	if symbol.Kind() != sema.CallableValueParameter {
		if v, ok := callableEffectiveVisibility(ctx, symbol); ok && v.Kind == evLocal {
			return
		}
	}
	reportIfLessVisible := func(t sema.TypeId, ignoreLocal bool) {
		for _, ty := range forEachTypePreorder(fullyExpanded(ctx, t), nil) {
			class, ok := classLikeOfType(ctx, ty)
			if !ok {
				continue
			}
			v, ok := lessVisibleVisibility(ctx, class, ignoreLocal, inlineEv)
			if !ok {
				continue
			}
			r.ReportDeprecation(e.Expr.Source, "LESS_VISIBLE_TYPE_IN_INLINE_ACCESSED_SIGNATURE", ctx.Language(),
				resolver.RenderSym(ctx.R, ctx.Session, resolver.CallableSym(symbol)), v.render(), renderType(ty), inlineEv.render())
		}
	}
	data := symbol.Data()
	if s, ok := data.Signature.Get(); ok && s != nil {
		for _, p := range s.ContextParameters {
			reportIfLessVisible(p.Type, false)
		}
		if s.Receiver != 0 {
			reportIfLessVisible(s.Receiver, false)
		}
		switch symbol.Kind() {
		case sema.CallableFunction, sema.CallableConstructor, sema.CallableAnonymousFunction, sema.CallablePropertyAccessor:
			for _, p := range s.ValueParameters {
				reportIfLessVisible(p.Type, false)
			}
		}
	}
	for _, p := range data.TypeParameters {
		if bounds, ok := p.Data().Bounds.Get(); ok {
			for _, b := range bounds {
				reportIfLessVisible(b, false)
			}
		}
	}
	if t, ok := data.ReturnType.Get(); ok {
		reportIfLessVisible(t, false)
	}
	if resolved != nil && resolved.DispatchReceiver != 0 && !isUnboundReferenceQualifier(*e) {
		receiver := e.at(resolved.DispatchReceiver)
		var ty sema.TypeId
		if q, ok := receiver.Expr.Kind.(*hir.ResolvedQualifierExpr); ok {
			// `resolvedSymbolOrCompanionSymbol()?.defaultType()`.
			c := q.Q.AccessedObject
			if c == 0 {
				c = q.Q.Symbol
			}
			if c != 0 && c.Data().Like.Tag == sema.LikeClass {
				ty = memberscope.DefaultType(c)
			}
		} else {
			ty = receiver.Expr.Ty
		}
		if ty != 0 {
			reportIfLessVisible(ty, true)
		}
	}
}

// isUnboundReferenceQualifier: the class qualifier of an unbound callable reference
// (`C::member`) is not its dispatch receiver (FirCallableReferenceAccess.dispatchReceiver is
// null).
func isUnboundReferenceQualifier(access ExprNode) bool {
	k, ok := access.Expr.Kind.(*hir.CallableReference)
	if !ok || k.ExplicitReceiver == 0 {
		return false
	}
	q, ok := unwrapSmartcastNode(access.at(k.ExplicitReceiver)).Expr.Kind.(*hir.ResolvedQualifierExpr)
	if !ok || q.Q.AccessedObject != 0 {
		return false
	}
	// A static member (a Java static field or method): the qualifier is its dispatch receiver,
	// as in `C.member` (exposingPackagePrivateTypeInInternal.kt: `Private::foo`).
	if s := resolvedCallable(access); s != 0 {
		if st, ok := s.Data().Status.Get(); ok && st.Has(sema.StatusStatic) {
			return false
		}
	}
	return true
}

// isDispatchReceiver is `FirExpression.isDispatchReceiver()`: the dispatch receiver of the
// enclosing access.
func isDispatchReceiver(ctx *Context, e ExprNode) bool {
	n := len(ctx.containingExprs)
	if n < 2 {
		return false
	}
	parent := e.at(ctx.containingExprs[n-2])
	resolved := resolvedAccessOf(parent.Expr)
	return resolved != nil && resolved.DispatchReceiver != 0 && resolved.DispatchReceiver == e.Id && !isUnboundReferenceQualifier(parent)
}

// checkAccessedClass is `FirInlineExposedLessVisibleTypeChecker.check(accessedClass.
// defaultType(), source)`.
func checkAccessedClass(ctx *Context, class sema.ClassSymbol, source sema.Source, r *Reporter) {
	inlineFunction := inlineFunctionOfBody(ctx)
	if inlineFunction == 0 {
		return
	}
	inlineEv, ok := inlineBody{ctx, inlineFunction}.publishedEffectiveVisibility(inlineFunction, 0)
	if !ok {
		return
	}
	v, ok := lessVisibleVisibility(ctx, class, true, inlineEv)
	if !ok {
		return
	}
	r.ReportDeprecation(source, "LESS_VISIBLE_TYPE_ACCESS_IN_INLINE", ctx.Language(), v.render(), renderType(memberscope.DefaultType(class)), inlineEv.render())
}

// inlineExposedLessVisibleReceiverChecker is the less-visible type part of
// FirInlineBodyResolvedQualifierChecker and FirInlineExposedLessVisibleThisReceiverChecker.
func inlineExposedLessVisibleReceiverChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if ctx.InlineFunction == 0 || e.Expr.Source.Src.IsNone() {
		return
	}
	switch k := e.Expr.Kind.(type) {
	case *hir.ResolvedQualifierExpr:
		q := k.Q
		// `isExplicitParentOfResolvedQualifier`: the qualifier of a longer qualifier.
		if n := len(ctx.containingExprs); n >= 2 {
			if outer, ok := e.Arena.Expr(ctx.containingExprs[n-2]).Kind.(*hir.ResolvedQualifierExpr); ok && outer.Q.ExplicitParent == e.Id {
				return
			}
		}
		class := q.AccessedObject
		if class == 0 {
			class = q.Symbol
		}
		if class == 0 || class.Data().Like.Tag != sema.LikeClass || insideAnnotation(ctx, e.Arena) {
			return
		}
		// `checkAccessedDeclaration` of a companion object (`resolvedSymbolOrCompanionSymbol`:
		// a type alias of the companion stays the alias).
		resolved := q.Symbol
		if q.ResolvedToCompanionObject {
			resolved = q.AccessedObject
		}
		if resolved == class && ctx.R.IsCompanion(class) && !ctx.InlineBodySuppressed {
			inlineBody{ctx, ctx.InlineFunction}.checkAccessedClassDeclaration(class, e.Expr.Source, r)
		}
		if isDispatchReceiver(ctx, *e) {
			return
		}
		checkAccessedClass(ctx, class, e.Expr.Source, r)
	case *hir.QualifiedAccess:
		if k.Callee.Kind != hir.RefBoundThis || k.Callee.BoundThis == nil {
			return
		}
		this := k.Callee.BoundThis
		if !this.HasBound || this.Bound.Kind != hir.ThisClass {
			return
		}
		class := this.Bound.Class
		if !ctx.R.IsCompanion(class) || insideAnnotation(ctx, e.Arena) || isDispatchReceiver(ctx, *e) {
			return
		}
		checkAccessedClass(ctx, class, e.Expr.Source, r)
	}
}
