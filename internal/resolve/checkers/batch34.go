package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/small_checkers (kotlinc 2.4.21
// FirAnonymousFunctionParametersChecker, FirSuspendAnonymousFunctionChecker,
// FirTypeParameterVarianceChecker, FirPropertyTypeParametersChecker,
// FirLocalExtensionPropertyChecker, FirMethodOfAnyImplementedInInterfaceChecker,
// FirSealedInterfaceAllowedChecker, FirDelegationSuperCallInEnumConstructorChecker,
// FirDataObjectContentChecker, FirExplicitBackingFieldForbiddenChecker,
// FirSingleNamedFunctionChecker, FirFunctionTypeParametersSyntaxChecker,
// FirMissingConstructorKeywordSyntaxChecker, FirDelegateUsesExtensionPropertyTypeParameterChecker,
// FirReturnValueAnnotationsChecker, FirBadInheritedJavaSignaturesChecker).

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// anonymousFunctionChecker is FirAnonymousFunctionParametersChecker and FirSuspendAnonymousFunctionChecker.
func anonymousFunctionChecker(_ *Context, d *DeclNode, r *Reporter) {
	f, ok := d.Decl.Kind.(*hir.AnonymousFunctionDecl)
	if !ok {
		return
	}
	for _, p := range f.ValueParameters {
		parameter := d.Arena.Decl(p)
		v, ok := parameter.Kind.(*hir.ValueParameterDecl)
		if !ok || parameter.Source.Src.IsNone() {
			continue
		}
		if v.DefaultValue != nil {
			r.Report(parameter.Source, "ANONYMOUS_FUNCTION_PARAMETER_WITH_DEFAULT_VALUE")
		}
		if v.IsVararg {
			r.Report(parameter.Source, "USELESS_VARARG_ON_PARAMETER")
		}
	}
	if !f.IsLambda && d.Decl.Modifiers.Has(hir.ModSuspend) {
		r.Report(d.Decl.Source, "ANONYMOUS_SUSPEND_FUNCTION")
	}
}

// typeParameterVarianceChecker is FirTypeParameterVarianceChecker.
func typeParameterVarianceChecker(ctx *Context, d *DeclNode, r *Reporter) {
	tp, ok := d.Decl.Kind.(*hir.TypeParameterDecl)
	n := len(ctx.ContainingDeclarations)
	if !ok || n == 0 || tp.Variance == sema.Invariant {
		return
	}
	switch ctx.ContainingDeclarations[n-1].Decl.Kind.(type) {
	case *hir.FunctionDecl, *hir.TypeAliasDecl, *hir.PropertyDecl:
		r.Report(d.Decl.Source, "VARIANCE_ON_TYPE_PARAMETER_NOT_ALLOWED")
	}
}

// propertyTypeParametersChecker is FirPropertyTypeParametersChecker and FirLocalExtensionPropertyChecker.
func propertyTypeParametersChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok {
		return
	}
	if isLocalPropertyDecl(d.Decl, p) {
		if p.Receiver != nil {
			r.Report(p.Receiver.Source, "LOCAL_EXTENSION_PROPERTY")
		}
		return
	}
	if len(p.TypeParameters) == 0 {
		return
	}
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	sig, ok := symbol.Data().Signature.Get()
	if !ok || sig == nil {
		return
	}
	type param struct {
		decl sema.DeclId
		p    sema.TypeParamId
	}
	var params []param
	for _, tp := range p.TypeParameters {
		if s := ctx.SymbolOf(d.Arena, tp); s.Kind == resolver.DeclTypeParameter {
			params = append(params, param{tp, s.Param})
		}
	}
	var used []sema.TypeId
	var collect func(t sema.TypeId)
	collect = func(t sema.TypeId) {
		t = t.LowerBoundIfFlexible()
		if t.Kind() == sema.KDefinitelyNotNull {
			t = t.Value().Lower
		}
		if slices.Contains(used, t) {
			return
		}
		used = append(used, t)
		for _, a := range t.TypeArguments() {
			if x, ok := a.TypeOrNone(); ok {
				collect(x)
			}
		}
		if t.Kind() == sema.KTypeParameter {
			name := t.Value().Param.Data().Name
			for _, own := range params {
				if own.p.Data().Name != name {
					continue
				}
				bounds, _ := own.p.Data().Bounds.Get()
				for _, b := range bounds {
					collect(b)
				}
			}
		}
	}
	if sig.Receiver != 0 {
		collect(sig.Receiver)
	}
	for _, c := range sig.ContextParameters {
		collect(c.Type)
	}
	var usedNames []sema.Name
	for _, t := range used {
		if t.Kind() == sema.KTypeParameter {
			usedNames = append(usedNames, t.Value().Param.Data().Name)
		}
	}
	for _, x := range params {
		if !slices.Contains(usedNames, x.p.Data().Name) {
			r.Report(d.Arena.Decl(x.decl).Source, "INCORRECT_TYPE_PARAMETER_OF_PROPERTY")
		}
	}
}

// isDeclaredMethodOfAny: the declared signature makes it hashCode(), toString() or equals(Any?).
func isDeclaredMethodOfAny(ctx *Context, f sema.CallableSymbol, name string) bool {
	sig, ok := f.Data().Signature.Get()
	if !ok || sig == nil || len(sig.ContextParameters) > 0 || sig.Receiver != 0 {
		return false
	}
	switch name {
	case "hashCode", "toString":
		return len(sig.ValueParameters) == 0
	case "equals":
		if len(sig.ValueParameters) != 1 {
			return false
		}
		t := fullyExpanded(ctx, sig.ValueParameters[0].Type)
		return t.Kind() == sema.KClass && t.Value().Nullable && t.Value().Class == sema.StandardClassIDs().Any
	}
	return false
}

// classMembersChecker is FirMethodOfAnyImplementedInInterfaceChecker, FirSealedInterfaceAllowedChecker
// and FirDelegationSuperCallInEnumConstructorChecker.
func classMembersChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok {
		return
	}
	if k.ClassKind == sema.KindInterface {
		for _, m := range k.Declarations {
			member := d.Arena.Decl(m)
			f, ok := member.Kind.(*hir.FunctionDecl)
			if !ok || f.Body == nil {
				continue
			}
			s := ctx.SymbolOf(d.Arena, m)
			if s.Kind == resolver.DeclCallable && isDeclaredMethodOfAny(ctx, s.Callable, member.Name.String()) {
				r.Report(member.Source, "METHOD_OF_ANY_IMPLEMENTED_IN_INTERFACE")
			}
		}
		if d.Decl.Modifiers.Has(hir.ModFun) {
			if kw, ok := modifierKeyword(ctx, d.Decl.Source, syntax.SEALED_KEYWORD); ok {
				r.Report(kw, "UNSUPPORTED_SEALED_FUN_INTERFACE")
			}
		}
	}
	if k.ClassKind == sema.KindEnumClass {
		for _, m := range k.Declarations {
			c, ok := d.Arena.Decl(m).Kind.(*hir.ConstructorDecl)
			if !ok || c.IsPrimary || c.DelegatedCall == nil {
				continue
			}
			var call *hir.Expr
			if d.Arena.IsFile() {
				a, root, ok := ctx.Bodies.Resolved(c.DelegatedCall.Body)
				if !ok {
					continue
				}
				call = a.Expr(root)
			} else {
				call = d.Arena.Expr(c.DelegatedCall.Root)
			}
			if dc, ok := call.Kind.(*hir.DelegatedConstructorCall); ok && !dc.IsThis && call.Source.Kind == sema.SrcReal {
				r.Report(call.Source, "DELEGATION_SUPER_CALL_IN_ENUM_CONSTRUCTOR")
			}
		}
	}
}

// dataObjectContentChecker is FirDataObjectContentChecker.
func dataObjectContentChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.FunctionDecl); !ok || !d.Decl.Modifiers.Has(hir.ModOverride) || d.Decl.Source.Kind != sema.SrcReal {
		return
	}
	n := len(ctx.ContainingDeclarations)
	if n == 0 {
		return
	}
	container := ctx.ContainingDeclarations[n-1]
	k, ok := isRegularClassDecl(container.Decl)
	if !ok || k.ClassKind != sema.KindObject || !container.Decl.Modifiers.Has(hir.ModData) {
		return
	}
	f, ok := d.Callable()
	if !ok {
		return
	}
	if name := d.Decl.Name.String(); name != "toString" && isDeclaredMethodOfAny(ctx, f, name) {
		r.Report(d.Decl.Source, "DATA_OBJECT_CUSTOM_EQUALS_OR_HASH_CODE")
	}
}

// explicitBackingFieldForbiddenChecker is FirExplicitBackingFieldForbiddenChecker.
func explicitBackingFieldForbiddenChecker(ctx *Context, d *DeclNode, r *Reporter) {
	bf, ok := d.Decl.Kind.(*hir.BackingFieldDecl)
	n := len(ctx.ContainingDeclarations)
	if !ok || bf.IsDefault || n == 0 {
		return
	}
	property := &ctx.ContainingDeclarations[n-1]
	p, ok := property.Decl.Kind.(*hir.PropertyDecl)
	if !ok || property.Symbol.Kind != resolver.DeclCallable {
		return
	}
	status, ok := property.Symbol.Callable.Data().Status.Get()
	if !ok {
		return
	}
	var class *Containing
	for i := n - 2; i >= 0; i-- {
		if _, ok := ctx.ContainingDeclarations[i].Decl.Kind.(*hir.ClassDecl); ok {
			class = &ctx.ContainingDeclarations[i]
			break
		}
	}
	var classKind sema.ClassKind
	hasKind := false
	classIsFinal := false
	if class != nil {
		k := class.Decl.Kind.(*hir.ClassDecl)
		classKind, hasKind = k.ClassKind, true
		if class.Symbol.Kind == resolver.DeclClass {
			classIsFinal = classKind != sema.KindEnumClass && ctx.R.ClassStatus(class.Symbol.Class).Modality == sema.Final
		}
	}
	switch {
	case hasKind && classKind == sema.KindInterface:
		r.Report(d.Decl.Source, "EXPLICIT_BACKING_FIELD_IN_INTERFACE")
	case status.Modality == sema.Abstract:
		r.Report(d.Decl.Source, "EXPLICIT_BACKING_FIELD_IN_ABSTRACT_PROPERTY")
	case !(status.Modality == sema.Final || classIsFinal):
		r.Report(d.Decl.Source, "NON_FINAL_PROPERTY_WITH_EXPLICIT_BACKING_FIELD")
	}
	if p.Receiver != nil {
		r.Report(d.Decl.Source, "EXPLICIT_BACKING_FIELD_IN_EXTENSION")
	}
	if status.Has(sema.StatusExpect) {
		r.Report(property.Decl.Source, "EXPECT_PROPERTY_WITH_EXPLICIT_BACKING_FIELD")
	}
	if status.Visibility == sema.Private || status.Visibility == sema.PrivateToThis {
		r.Report(property.Decl.Source, "EXPLICIT_FIELD_VISIBILITY_MUST_BE_LESS_PERMISSIVE")
	}
}

// singleNamedFunctionChecker is FirSingleNamedFunctionChecker.
func singleNamedFunctionChecker(ctx *Context, e *ExprNode, r *Reporter) {
	b, ok := e.Expr.Kind.(*hir.Block)
	if !ok || !e.Expr.Source.IsDesugared(sema.DSingleExpressionBlock) || len(b.Statements) != 1 || !b.Statements[0].IsDecl {
		return
	}
	f := e.Arena.Decl(b.Statements[0].Decl)
	if _, ok := f.Kind.(*hir.FunctionDecl); ok {
		r.ReportDeprecation(f.Source, "SINGLE_ANONYMOUS_FUNCTION_WITH_NAME", ctx.Language())
	}
}

// functionTypeParametersSyntaxChecker is FirFunctionTypeParametersSyntaxChecker.
func functionTypeParametersSyntaxChecker(ctx *Context, d *DeclNode, r *Reporter) {
	source := d.Decl.Source
	if _, ok := d.Decl.Kind.(*hir.FunctionDecl); !ok || source.Kind != sema.SrcReal || source.Src.IsNone() || ctx.Tree == nil {
		return
	}
	node := syntax.NodeID(source.Src)
	tps, ok1 := ctx.Tree.FindChild(node, syntax.TYPE_PARAMETER_LIST)
	name, ok2 := ctx.Tree.FindChild(node, syntax.IDENTIFIER)
	if ok1 && ok2 && ctx.Tree.Start(tps) > ctx.Tree.Start(name) {
		r.Report(source, "DEPRECATED_TYPE_PARAMETER_SYNTAX")
	}
}

// missingConstructorKeywordChecker is FirMissingConstructorKeywordSyntaxChecker.
func missingConstructorKeywordChecker(ctx *Context, d *DeclNode, r *Reporter) {
	source := d.Decl.Source
	if _, ok := d.Decl.Kind.(*hir.ConstructorDecl); !ok || source.Kind != sema.SrcReal || source.Src.IsNone() || ctx.Tree == nil {
		return
	}
	node := syntax.NodeID(source.Src)
	_, hasModifiers := ctx.Tree.FindChild(node, syntax.MODIFIER_LIST)
	_, hasKeyword := ctx.Tree.FindChild(node, syntax.CONSTRUCTOR_KEYWORD)
	if hasModifiers && !hasKeyword {
		r.Report(source, "MISSING_CONSTRUCTOR_KEYWORD")
	}
}

func containsTypeParameterType(t sema.TypeId) bool {
	d := t.Value()
	switch d.Kind {
	case sema.KTypeParameter:
		return true
	case sema.KFlexible:
		return containsTypeParameterType(d.Lower) || containsTypeParameterType(d.Upper)
	case sema.KDefinitelyNotNull:
		return containsTypeParameterType(d.Lower)
	}
	for _, a := range t.TypeArguments() {
		if x, ok := a.TypeOrNone(); ok && containsTypeParameterType(x) {
			return true
		}
	}
	return false
}

// delegateUsesExtensionPropertyTypeParameterChecker is FirDelegateUsesExtensionPropertyTypeParameterChecker.
func delegateUsesExtensionPropertyTypeParameterChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || p.Receiver == nil || p.Delegate == nil {
		return
	}
	var params []sema.TypeParamId
	for _, tp := range p.TypeParameters {
		if s := ctx.SymbolOf(d.Arena, tp); s.Kind == resolver.DeclTypeParameter {
			params = append(params, s.Param)
		}
	}
	if len(params) == 0 {
		return
	}
	root, ok := codeRoot(ctx, d.Arena, *p.Delegate)
	if !ok || root.Expr.Ty == 0 {
		return
	}
	delegateType := root.Expr.Ty
	object := root
	for {
		w, ok := object.Expr.Kind.(*hir.WrappedDelegate)
		if !ok {
			break
		}
		object = object.at(w.Expression)
	}
	if o, ok := object.Expr.Kind.(*hir.AnonymousObjectExpr); ok {
		if s := ctx.SymbolOf(object.Arena, o.Decl); s.Kind == resolver.DeclClass {
			if supers, ok := s.Class.Data().Supertypes.Get(); ok && len(supers) > 0 {
				delegateType = supers[0]
			}
		}
	}
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return
	}
	unwrap := func(t sema.TypeId) sema.TypeId {
		t = t.LowerBoundIfFlexible()
		if t.Kind() == sema.KDefinitelyNotNull {
			return t.Value().Lower
		}
		return t
	}
	id := fullyExpanded(ctx, unwrap(delegateType)).ClassId()
	if id == 0 {
		return
	}
	class, ok := ctx.classLike(id)
	if !ok {
		return
	}
	found, computed := false, false
	propertyWithTypeParameterType := func() bool {
		if !computed {
			computed = true
			scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
			for name := range scope.CallableNames() {
				scope.ProcessPropertiesByName(name, func(s sema.CallableSymbol) {
					if t, ok := s.Data().ReturnType.Get(); ok && containsTypeParameterType(t) {
						found = true
					}
				})
			}
		}
		return found
	}
	var find func(t sema.TypeId) (sema.TypeParamId, bool)
	find = func(t sema.TypeId) (sema.TypeParamId, bool) {
		for _, a := range t.TypeArguments() {
			x, ok := a.TypeOrNone()
			if !ok {
				continue
			}
			l := x.LowerBoundIfFlexible()
			var asParam sema.TypeParamId
			switch l.Kind() {
			case sema.KTypeParameter:
				asParam = l.Value().Param
			case sema.KDefinitelyNotNull:
				if o := l.Value().Lower; o.Kind() == sema.KTypeParameter {
					asParam = o.Value().Param
				}
			}
			if asParam != 0 && slices.Contains(params, asParam) && propertyWithTypeParameterType() {
				return asParam, true
			}
			if used, ok := find(x); ok {
				return used, true
			}
		}
		return 0, false
	}
	if used, ok := find(delegateType); ok {
		r.Report(d.Decl.Source, "DELEGATE_USES_EXTENSION_PROPERTY_TYPE_PARAMETER_ERROR", resolver.RenderSym(ctx.R, ctx.Session, resolver.TypeParameterSym(used)))
	}
}

func isIgnorabilityAnnotation(c sema.ClassId) bool {
	switch c.String() {
	case "kotlin/MustUseReturnValues", "kotlin/IgnorableReturnValue", "kotlin/MustUseReturnValue":
		return true
	}
	return false
}

func reportIgnorabilityAnnotations(ctx *Context, a Arena, annotations []sema.ExprId, r *Reporter) {
	if ctx.Language().ReturnValueChecker {
		return
	}
	for _, x := range annotations {
		if t := AnnotationClass(ctx, a, x); t != 0 {
			if c := fullyExpanded(ctx, t).ClassId(); c != 0 && isIgnorabilityAnnotation(c) {
				r.Report(a.Expr(x).Source, "IGNORABILITY_ANNOTATIONS_WITH_CHECKER_DISABLED")
			}
		}
	}
}

// returnValueAnnotationsChecker is FirReturnValueAnnotationsChecker.
func returnValueAnnotationsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if len(d.Decl.Annotations) > 0 {
		reportIgnorabilityAnnotations(ctx, d.Arena, d.Decl.Annotations, r)
	}
}

// returnValueFileAnnotationsChecker is FirReturnValueAnnotationsChecker on the file.
func returnValueFileAnnotationsChecker(ctx *Context, r *Reporter) {
	reportIgnorabilityAnnotations(ctx, Arena{A: &ctx.File.Arena}, ctx.File.FileAnnotations, r)
}

var functionNClassId = sema.ParseClassId("kotlin/jvm/functions/FunctionN")

// badInheritedJavaSignaturesChecker is FirBadInheritedJavaSignaturesChecker.
func badInheritedJavaSignaturesChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.ClassDecl); !ok {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return
	}
	supers, ok := class.Data().Supertypes.Get()
	if !ok || !slices.ContainsFunc(supers, func(t sema.TypeId) bool {
		c, ok := classSymbol(ctx, t)
		return ok && c.Data().Origin.IsJava()
	}) {
		return
	}
	if classReachesItself(ctx, class) {
		return
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	functionN := func(t sema.TypeId) bool {
		return ts.Contains(t, func(x sema.TypeId) bool { return x.ClassId() == functionNClassId })
	}
	for _, name := range ctx.sortedCallableNames(scope) {
		memberscope.ProcessCallablesByNameOnce(scope, name, func(symbol sema.CallableSymbol) {
			if !memberscope.UnwrapFakeOverrides(symbol).Data().Origin.IsJava() {
				return
			}
			data := symbol.Data()
			bad := false
			if t, ok := data.ReturnType.Get(); ok && functionN(t) {
				bad = true
			}
			if sig, ok := data.Signature.Get(); ok && sig != nil && !bad {
				bad = (sig.Receiver != 0 && functionN(sig.Receiver)) ||
					slices.ContainsFunc(sig.ValueParameters, func(p sema.ValueParam) bool { return functionN(p.Type) }) ||
					slices.ContainsFunc(sig.ContextParameters, func(p sema.ValueParam) bool { return functionN(p.Type) })
			}
			if bad {
				r.Report(d.Decl.Source, "UNSUPPORTED_INHERITANCE_FROM_JAVA_MEMBER_REFERENCING_KOTLIN_FUNCTION", resolver.RenderCallableSymbol(ctx.R, ctx.Session, symbol))
			}
		})
	}
}
