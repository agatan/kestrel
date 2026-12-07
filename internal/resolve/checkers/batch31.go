package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/functions (kotlinc 2.4.21
// FirMemberFunctionsChecker, FirFunctionNameChecker, FirNonMemberFunctionsChecker,
// FirInfixFunctionDeclarationChecker, FirFunctionParameterChecker).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

func canHaveAbstractDeclaration(ctx *Context, class sema.ClassSymbol, kind sema.ClassKind) bool {
	m := ctx.R.Modality(class)
	return kind == sema.KindInterface || kind == sema.KindEnumClass || m == sema.Abstract || m == sema.Sealed
}

// memberFunctionsChecker is FirMemberFunctionsChecker.
func memberFunctionsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	f, ok := d.Decl.Kind.(*hir.FunctionDecl)
	if !ok {
		return
	}
	containing, ok := ctx.ContainingClass()
	if !ok {
		return
	}
	class := containing.Symbol.Class
	k, ok := containing.Decl.Kind.(*hir.ClassDecl)
	if !ok || !d.Decl.Source.IsReal() {
		return
	}
	isRegularClass := !k.IsAnonymousObject
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	status := resolver.CallableStatus(ctx.R, symbol)
	hasAbstractModifier := d.Decl.Modifiers.Has(hir.ModAbstract)
	isAbstract := status.Modality == sema.Abstract || hasAbstractModifier
	hasBody := f.Body != nil
	name := resolver.DeclarationName(resolver.CallableSym(symbol))
	if isAbstract {
		if isRegularClass && !canHaveAbstractDeclaration(ctx, class, k.ClassKind) {
			r.Report(d.Decl.Source, "ABSTRACT_FUNCTION_IN_NON_ABSTRACT_CLASS", name, resolver.DeclarationName(resolver.ClassSym(class)))
		}
		if hasBody {
			r.Report(d.Decl.Source, "ABSTRACT_FUNCTION_WITH_BODY", name)
		}
	}
	insideExpect := isInsideClassWith(ctx, nil, sema.StatusExpect)
	insideExternal := isInsideClassWith(ctx, nil, sema.StatusExternal)
	if hasBody {
		return
	}
	if k.ClassKind == sema.KindInterface {
		if v := resolver.CallableVisibility(ctx.R, symbol); v == sema.Private || v == sema.PrivateToThis {
			r.Report(d.Decl.Source, "PRIVATE_FUNCTION_WITH_NO_BODY", name)
		}
		if d.Decl.Modifiers.Has(hir.ModOpen) && !hasAbstractModifier && status.Modality == sema.Abstract && !insideExpect {
			r.Report(d.Decl.Source, "REDUNDANT_OPEN_IN_INTERFACE")
		}
	} else if !insideExpect && !hasAbstractModifier && !status.Has(sema.StatusExternal) && !insideExternal {
		r.Report(d.Decl.Source, "NON_ABSTRACT_FUNCTION_WITH_NO_BODY", name)
	}
}

// functionNameChecker is FirFunctionNameChecker.
func functionNameChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := d.Decl.Kind.(*hir.FunctionDecl); !ok || !d.Decl.Source.IsReal() || d.Decl.Name != sema.KnownNoNameProvided {
		return
	}
	n := len(ctx.ContainingDeclarations)
	if n == 0 || ctx.ContainingDeclarations[n-1].Symbol.Kind == resolver.DeclClass {
		r.Report(d.Decl.Source, "FUNCTION_DECLARATION_WITH_NO_NAME")
	}
}

// nonMemberFunctionsChecker is FirNonMemberFunctionsChecker.
func nonMemberFunctionsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	var hasBody bool
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		hasBody = k.Body != nil
	case *hir.AnonymousFunctionDecl:
		hasBody = k.Body != nil
	default:
		return
	}
	symbol, ok := d.Callable()
	if !ok || symbol.Data().DispatchClass != 0 || !d.Decl.Source.IsReal() || d.Decl.Modifiers.Has(hir.ModAbstract) {
		return
	}
	status := resolver.CallableStatus(ctx.R, symbol)
	if status.Has(sema.StatusExternal) {
		return
	}
	if !hasBody && !status.Has(sema.StatusExpect) {
		r.Report(d.Decl.Source, "NON_MEMBER_FUNCTION_NO_BODY", resolver.DeclarationName(resolver.CallableSym(symbol)))
	}
}

// infixFunctionDeclarationChecker is FirInfixFunctionDeclarationChecker.
func infixFunctionDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	var params []sema.DeclId
	var hasReceiver, isInfix bool
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		params, hasReceiver, isInfix = k.ValueParameters, k.Receiver != nil, resolver.CallableStatus(ctx.R, symbol).Has(sema.StatusInfix)
	case *hir.AnonymousFunctionDecl:
		params, hasReceiver, isInfix = k.ValueParameters, k.Receiver != nil, d.Decl.Modifiers.Has(hir.ModInfix)
	default:
		return
	}
	if !isInfix {
		return
	}
	hasExtensionOrDispatch := hasReceiver || symbol.Data().DispatchClass != 0
	singleIsVararg := func() bool {
		v, ok := d.Arena.Decl(params[0]).Kind.(*hir.ValueParameterDecl)
		return ok && v.IsVararg
	}
	if len(params) != 1 || !hasExtensionOrDispatch || singleIsVararg() {
		r.Report(d.Decl.Source, "INAPPLICABLE_INFIX_MODIFIER")
	}
}

type checkedFunction struct {
	valueParameters, contextParameters    []sema.DeclId
	isAnonymous, isConstructor, isPrimary bool
}

func checkedFunctionOf(d *DeclNode) (checkedFunction, bool) {
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		return checkedFunction{k.ValueParameters, k.ContextParameters, false, false, false}, true
	case *hir.ConstructorDecl:
		return checkedFunction{k.ValueParameters, k.ContextParameters, false, true, k.IsPrimary}, true
	case *hir.AccessorDecl:
		return checkedFunction{k.ValueParameters, nil, false, false, false}, true
	case *hir.AnonymousFunctionDecl:
		return checkedFunction{k.ValueParameters, k.ContextParameters, true, false, false}, true
	}
	return checkedFunction{}, false
}

// functionParameterChecker is FirFunctionParameterChecker.
func functionParameterChecker(ctx *Context, d *DeclNode, r *Reporter) {
	f, ok := checkedFunctionOf(d)
	if !ok {
		return
	}
	checkVarargParameters(ctx, d, &f, r)
	checkParameterTypes(d, &f, r)
	checkUninitializedParameter(ctx, d, &f, r)
	checkValOrVarParameter(ctx, d, &f, r)
}

func checkParameterTypes(d *DeclNode, f *checkedFunction, r *Reporter) {
	if f.isAnonymous {
		return
	}
	for _, p := range append(append([]sema.DeclId(nil), f.valueParameters...), f.contextParameters...) {
		parameter := d.Arena.Decl(p)
		vp, ok := parameter.Kind.(*hir.ValueParameterDecl)
		if !ok || parameter.Name == sema.KnownNoNameProvided {
			continue
		}
		if e, ok := d.Arena.TypeRef(vp.TypeRef).Kind.(*hir.ErrorTypeRef); ok && e.Diagnostic.Kind == hir.DiagValueParameterWithNoTypeAnnotation {
			r.Report(parameter.Source, "VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE")
		}
	}
}

func checkVarargParameters(ctx *Context, d *DeclNode, f *checkedFunction, r *Reporter) {
	type vararg struct {
		index int
		id    sema.DeclId
	}
	var varargs []vararg
	for i, p := range f.valueParameters {
		if v, ok := d.Arena.Decl(p).Kind.(*hir.ValueParameterDecl); ok && v.IsVararg {
			varargs = append(varargs, vararg{i, p})
		}
	}
	if len(varargs) > 1 {
		for _, v := range varargs {
			r.Report(d.Arena.Decl(v.id).Source, "MULTIPLE_VARARG_PARAMETERS")
		}
	}
	var sig *sema.Signature
	if c, ok := d.Callable(); ok {
		sig, _ = c.Data().Signature.Get()
	}
	ids := sema.StandardClassIDs()
	_, anonymous := d.Decl.Kind.(*hir.AnonymousFunctionDecl)
	for _, v := range varargs {
		var element sema.TypeId
		switch {
		case anonymous:
			// The type of the parameter itself (no array type for an anonymous function).
			if s := ctx.SymbolOf(d.Arena, v.id); s.Kind == resolver.DeclCallable {
				element, _ = s.Callable.Data().ReturnType.Get()
			}
		case sig != nil && v.index < len(sig.ValueParameters):
			p := sig.ValueParameters[v.index]
			element = p.VarargElement
			if element == 0 {
				element = p.Type
			}
		}
		if element == 0 {
			continue
		}
		if element.IsError() {
			continue
		}
		element = fullyExpanded(ctx, element)
		lub := fullyExpanded(ctx, leastUpperBound(ctx, element))
		isNothing := lub.Kind() == sema.KClass && lub.ClassId() == ids.Nothing
		isInline := false
		if element.Kind() == sema.KClass {
			if c, ok := ctx.classLike(element.ClassId()); ok {
				isInline = ctx.R.ClassStatus(c).Has(sema.StatusValueClass)
			}
		}
		isUnsigned := element.Kind() == sema.KClass && ids.IsUnsignedType(element.ClassId())
		if isNothing || (isInline && !isUnsigned) {
			r.Report(d.Arena.Decl(v.id).Source, "FORBIDDEN_VARARG_PARAMETER_TYPE", renderType(element))
		}
	}
}

// leastUpperBound is ConeKotlinType.leastUpperBound.
func leastUpperBound(ctx *Context, t sema.TypeId) sema.TypeId {
	bounds := collectTypeUpperBounds(ctx, t)
	if len(bounds) == 0 {
		return ts.Standard().NullableAny
	}
	return ctx.Types().IntersectTypes(bounds)
}

// checkUninitializedParameter is checkUninitializedParameter.
func checkUninitializedParameter(ctx *Context, d *DeclNode, f *checkedFunction, r *Reporter) {
	var sig *sema.Signature
	if c, ok := d.Callable(); ok {
		sig, _ = c.Data().Signature.Get()
	}
	symbols := make([]sema.CallableSymbol, len(f.valueParameters))
	for i, p := range f.valueParameters {
		if sig != nil && i < len(sig.ValueParameters) && sig.ValueParameters[i].Symbol != 0 {
			symbols[i] = sig.ValueParameters[i].Symbol
		} else if s := ctx.SymbolOf(d.Arena, p); s.Kind == resolver.DeclCallable {
			symbols[i] = s.Callable
		}
	}
	for index, p := range f.valueParameters {
		vp, ok := d.Arena.Decl(p).Kind.(*hir.ValueParameterDecl)
		if !ok || vp.DefaultValue == nil {
			continue
		}
		arena, root := d.Arena.A, vp.DefaultValue.Root
		if d.Arena.IsFile() {
			b, rt, ok := ctx.Bodies.Resolved(vp.DefaultValue.Body)
			if !ok {
				continue
			}
			arena, root = b, rt
		}
		type invokeName struct {
			receiver sema.ExprId
			name     hir.Source
		}
		var invokeNames []invokeName
		body.Walk(arena, root, func(e sema.ExprId) {
			expr := arena.Expr(e)
			if call, ok := expr.Kind.(*hir.Call); ok && call.IsImplicitInvoke {
				receiver := call.ExplicitReceiver
				if call.Resolved != nil && call.Resolved.DispatchReceiver != 0 {
					receiver = call.Resolved.DispatchReceiver
				}
				name := sema.SourceNone
				switch call.Callee.Kind {
				case hir.RefResolvedNamed, hir.RefNamed:
					name = call.Callee.Source
				case hir.RefResolvedError:
					if call.Callee.ResolvedError != nil {
						name = call.Callee.ResolvedError.Source
					}
				}
				if receiver != 0 && !name.Src.IsNone() {
					invokeNames = append(invokeNames, invokeName{receiver, name.RealElement()})
				}
			}
			var callee *hir.Reference
			switch k := expr.Kind.(type) {
			case *hir.QualifiedAccess:
				callee = &k.Callee
			case *hir.Call:
				callee = &k.Callee
			case *hir.CallableReference:
				callee = &k.Callee
			default:
				return
			}
			var referred sema.CallableSymbol
			switch callee.Kind {
			case hir.RefResolvedNamed:
				if callee.ResolvedSymbol.Kind == hir.SymCallable {
					referred = callee.ResolvedSymbol.Callable
				}
			case hir.RefResolvedError:
				if callee.ResolvedError != nil && callee.ResolvedError.Symbol.Kind == hir.SymCallable {
					referred = callee.ResolvedError.Symbol.Callable
				}
			}
			if referred == 0 {
				return
			}
			referredIndex := -1
			for i, s := range symbols {
				if s != 0 && s == referred {
					referredIndex = i
					break
				}
			}
			if referredIndex < 0 || index > referredIndex {
				return
			}
			source := expr.Source
			for _, n := range invokeNames {
				if n.receiver == e {
					source = n.name
					break
				}
			}
			r.Report(source, "UNINITIALIZED_PARAMETER", referred.Name().String())
		})
	}
}

// checkValOrVarParameter: val/var is valid on the parameters of a primary constructor only.
func checkValOrVarParameter(ctx *Context, d *DeclNode, f *checkedFunction, r *Reporter) {
	if f.isPrimary || ctx.Tree == nil {
		return
	}
	for _, p := range f.valueParameters {
		source := d.Arena.Decl(p).Source
		if !source.IsReal() || source.Src.IsNone() {
			continue
		}
		keyword := ""
		for c, ok := ctx.Tree.FirstChild(syntax.NodeID(source.Src)); ok && keyword == ""; c, ok = ctx.Tree.NextSibling(c) {
			switch ctx.Tree.Kind(c) {
			case syntax.VAL_KEYWORD:
				keyword = "val"
			case syntax.VAR_KEYWORD:
				keyword = "var"
			}
		}
		if keyword == "" {
			continue
		}
		factory := "VAL_OR_VAR_ON_FUN_PARAMETER"
		if f.isConstructor {
			factory = "VAL_OR_VAR_ON_SECONDARY_CONSTRUCTOR_PARAMETER"
		}
		r.Report(source, factory, keyword)
	}
}
