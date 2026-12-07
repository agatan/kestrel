package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/property_accessors (kotlinc 2.4.21
// FirPropertyAccessorsTypesChecker).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

type accessorsProperty struct {
	ctx          *Context
	d            *DeclNode
	p            *hir.PropertyDecl
	symbol       sema.CallableSymbol
	propertyType sema.TypeId
}

// propertyAccessorsTypesChecker is FirPropertyAccessorsTypesChecker.
func propertyAccessorsTypesChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok {
		return
	}
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	pt, ok := symbol.Data().ReturnType.Get()
	if !ok {
		return
	}
	acc, _ := symbol.Data().Accessors.Get()
	property := &accessorsProperty{ctx, d, p, symbol, pt}
	if p.Getter != 0 && acc.Getter != 0 {
		property.checkGetter(p.Getter, acc.Getter, r)
	}
	if p.Setter != 0 && acc.Setter != 0 {
		property.checkSetter(p.Setter, acc.Setter, r)
	}
}

func (p *accessorsProperty) accessor(id sema.DeclId) (*hir.Decl, *hir.AccessorDecl, bool) {
	decl := p.d.Arena.Decl(id)
	a, ok := decl.Kind.(*hir.AccessorDecl)
	return decl, a, ok
}

func (p *accessorsProperty) visibility(s sema.CallableSymbol) sema.Visibility {
	return resolver.CallableVisibility(p.ctx.R, s)
}

func (p *accessorsProperty) isMember() bool { return !p.p.IsLocal && p.symbol.Data().Id.Class != 0 }

// isLegallyAbstract: an abstract property of a class that can have abstract members.
func (p *accessorsProperty) isLegallyAbstract() bool {
	if resolver.CallableStatus(p.ctx.R, p.symbol).Modality != sema.Abstract {
		return false
	}
	for i := len(p.ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		c := &p.ctx.ContainingDeclarations[i]
		k, ok := c.Decl.Kind.(*hir.ClassDecl)
		if !ok {
			continue
		}
		if k.IsAnonymousObject || c.Symbol.Kind != resolver.DeclClass {
			return false
		}
		m := p.ctx.R.Modality(c.Symbol.Class)
		return k.ClassKind == sema.KindInterface || k.ClassKind == sema.KindEnumClass || m == sema.Abstract || m == sema.Sealed
	}
	return false
}

func (p *accessorsProperty) checkAccessorForDelegatedProperty(decl *hir.Decl, a *hir.AccessorDecl, r *Reporter) {
	if p.p.Delegate == nil || a.Body == nil {
		return
	}
	if !p.hasGeneratedDelegateBody(*a.Body) {
		r.Report(decl.Source, "ACCESSOR_FOR_DELEGATED_PROPERTY")
	}
}

// hasGeneratedDelegateBody: the first statement of the body is generated for the delegate.
func (p *accessorsProperty) hasGeneratedDelegateBody(code hir.Code) bool {
	arena, root := p.d.Arena.A, code.Root
	if p.d.Arena.IsFile() {
		b, rt, ok := p.ctx.Bodies.Resolved(code.Body)
		if !ok {
			return true
		}
		arena, root = b, rt
	}
	block, ok := arena.Expr(root).Kind.(*hir.Block)
	if !ok || len(block.Statements) == 0 {
		return false
	}
	s := block.Statements[0]
	var source hir.Source
	if s.IsDecl {
		source = arena.Decl(s.Decl).Source
	} else {
		source = arena.Expr(s.Expr).Source
	}
	return source.IsDesugared(sema.DDelegatedPropertyGetter) || source.IsDesugared(sema.DDelegatedPropertySetter)
}

func isImplicitDelegateAccessor(decl *hir.Decl) bool {
	return decl.Source.IsDesugared(sema.DDelegatedPropertyGetter) || decl.Source.IsDesugared(sema.DDelegatedPropertySetter)
}

func (p *accessorsProperty) checkGetter(id sema.DeclId, getter sema.CallableSymbol, r *Reporter) {
	decl, a, ok := p.accessor(id)
	if !ok {
		return
	}
	p.checkAccessorForDelegatedProperty(decl, a, r)
	if isImplicitDelegateAccessor(decl) {
		return
	}
	if p.visibility(getter) != p.visibility(p.symbol) {
		r.Report(decl.Source, "GETTER_VISIBILITY_DIFFERS_FROM_PROPERTY_VISIBILITY")
	}
	if p.isMember() && a.Body != nil && p.p.Delegate == nil && p.isLegallyAbstract() {
		r.Report(decl.Source, "ABSTRACT_PROPERTY_WITH_GETTER")
	}
	rt := p.d.Arena.TypeRef(a.ReturnType)
	if !rt.Source.IsReal() {
		return
	}
	gt, ok := getter.Data().ReturnType.Get()
	if !ok || p.propertyType.IsError() || gt.IsError() {
		return
	}
	if !ts.ConeEquals(gt, p.propertyType) {
		rr := resolver.NewTypeRenderer([]sema.TypeId{p.propertyType, gt})
		r.Report(rt.Source, "WRONG_GETTER_RETURN_TYPE", rr.Render(p.propertyType), rr.Render(gt))
	}
}

// compareKotlinVisibilities is Visibility.compareTo (Visibilities.compareLocal).
func compareKotlinVisibilities(a, b sema.Visibility) (int, bool) {
	if a == b {
		return 0, true
	}
	order := func(v sema.Visibility) int {
		switch v {
		case sema.PrivateToThis, sema.Private:
			return 0
		case sema.Internal, sema.Protected:
			return 1
		case sema.Public:
			return 2
		}
		return -1
	}
	x, y := order(a), order(b)
	if x < 0 || y < 0 || x == y {
		return 0, false
	}
	return x - y, true
}

func (p *accessorsProperty) checkSetter(id sema.DeclId, setter sema.CallableSymbol, r *Reporter) {
	decl, a, ok := p.accessor(id)
	if !ok {
		return
	}
	if !p.p.IsVar {
		r.Report(decl.Source, "VAL_WITH_SETTER")
	}
	p.checkAccessorForDelegatedProperty(decl, a, r)
	if isImplicitDelegateAccessor(decl) {
		return
	}
	sv, pv := p.visibility(setter), p.visibility(p.symbol)
	if c, ok := compareKotlinVisibilities(sv, pv); !ok || c > 0 {
		r.Report(decl.Source, "SETTER_VISIBILITY_INCONSISTENT_WITH_PROPERTY_VISIBILITY")
	}
	if p.isMember() {
		abstract := p.isLegallyAbstract()
		if sv == sema.Private && pv != sema.Private {
			if abstract {
				r.Report(decl.Source, "PRIVATE_SETTER_FOR_ABSTRACT_PROPERTY")
			} else if !p.isEffectivelyFinal() {
				r.Report(decl.Source, "PRIVATE_SETTER_FOR_OPEN_PROPERTY")
			}
		}
		if abstract && a.Body != nil {
			r.Report(decl.Source, "ABSTRACT_PROPERTY_WITH_SETTER")
		}
	}
	if len(a.ValueParameters) == 0 {
		return
	}
	pd, ok := p.d.Arena.Decl(a.ValueParameters[0]).Kind.(*hir.ValueParameterDecl)
	if !ok || pd.IsVararg {
		return
	}
	sig, ok := setter.Data().Signature.Get()
	if !ok || sig == nil || len(sig.ValueParameters) == 0 {
		return
	}
	paramType := sig.ValueParameters[0].Type
	if p.propertyType.IsError() || paramType.IsError() {
		return
	}
	bare := func(t sema.TypeId) sema.TypeId { return ts.WithAttributes(t, sema.Attrs{}) }
	if !ts.ConeEquals(bare(paramType), bare(p.propertyType)) && !ts.HasError(paramType) {
		rr := resolver.NewTypeRenderer([]sema.TypeId{p.propertyType, paramType})
		r.Report(p.d.Arena.TypeRef(pd.TypeRef).Source, "WRONG_SETTER_PARAMETER_TYPE", rr.Render(p.propertyType), rr.Render(paramType))
	}
	rt, ok := setter.Data().ReturnType.Get()
	if !ok {
		return
	}
	if !ts.IsUnit(fullyExpanded(p.ctx, rt)) {
		r.Report(p.d.Arena.TypeRef(a.ReturnType).Source, "WRONG_SETTER_RETURN_TYPE")
	}
}

// isEffectivelyFinal is FirMemberDeclaration.isEffectivelyFinal().
func (p *accessorsProperty) isEffectivelyFinal() bool {
	if resolver.CallableStatus(p.ctx.R, p.symbol).Modality == sema.Final {
		return true
	}
	dc := p.symbol.Data().DispatchClass
	if dc == 0 {
		return true
	}
	class, ok := p.ctx.classLike(dc)
	if !ok {
		return true
	}
	if k, ok := p.ctx.R.ClassKind(class); ok && k == sema.KindEnumClass {
		return false
	}
	return p.ctx.R.Modality(class) == sema.Final
}

// ---- crates/kestrel_resolve/src/checkers/declaration/context_parameters (kotlinc 2.4.21
// FirCoroutineContextAsContextParameter*Checker, FirContextualPropertyWithBackingFieldChecker,
// FirContextParametersDeclarationChecker, FirContextualFunctionTypeChecker).

func declContextParameters(kind hir.DeclKind) []sema.DeclId {
	switch k := kind.(type) {
	case *hir.FunctionDecl:
		return k.ContextParameters
	case *hir.PropertyDecl:
		return k.ContextParameters
	case *hir.ConstructorDecl:
		return k.ContextParameters
	case *hir.AnonymousFunctionDecl:
		return k.ContextParameters
	}
	return nil
}

// coroutineContextAsContextParameterDeclarationChecker is FirCoroutineContextAsContextParameterDeclarationChecker.
func coroutineContextAsContextParameterDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	parameters := declContextParameters(d.Decl.Kind)
	var types []sema.TypeId
	if f, ok := d.Decl.Kind.(*hir.AnonymousFunctionDecl); ok {
		if f.Resolved == nil {
			return
		}
		ft := f.Resolved.FunctionType
		count := 0
		if a := ft.Attrs(); a != nil {
			count = int(a.ContextFunctionTypeParams)
		}
		for i, a := range ft.TypeArguments() {
			if i >= count {
				break
			}
			if t, ok := a.TypeOrNone(); ok {
				types = append(types, t)
			}
		}
	} else {
		c, ok := d.Callable()
		if !ok {
			return
		}
		sig, ok := c.Data().Signature.Get()
		if !ok || sig == nil {
			return
		}
		for _, p := range sig.ContextParameters {
			types = append(types, p.Type)
		}
	}
	cc := sema.StandardClassIDs().CoroutineContext
	for i, t := range types {
		if t.ClassId() != cc {
			continue
		}
		source := d.Decl.Source
		if i < len(parameters) {
			if s := d.Arena.Decl(parameters[i]).Source; s.IsReal() {
				source = s
			}
		}
		r.Report(source, "COROUTINE_CONTEXT_AS_CONTEXT_PARAMETER_IS_RESERVED")
	}
}

// coroutineContextAsContextParameterTypeRefChecker is FirCoroutineContextAsContextParameterTypeRefChecker.
func coroutineContextAsContextParameterTypeRefChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	f, ok := t.TypeRef.Kind.(*hir.FunctionTypeRef)
	if !ok || t.Ty == 0 {
		return
	}
	cc := sema.StandardClassIDs().CoroutineContext
	for i, a := range t.Ty.TypeArguments() {
		if i >= len(f.ContextParameters) {
			break
		}
		if x, ok := a.TypeOrNone(); ok && x.ClassId() == cc {
			r.Report(t.TypeRef.Source, "COROUTINE_CONTEXT_AS_CONTEXT_PARAMETER_IS_RESERVED")
			return
		}
	}
}

// contextualPropertyWithBackingFieldChecker is FirContextualPropertyWithBackingFieldChecker.
func contextualPropertyWithBackingFieldChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || (!supports(ctx, FeatureContextReceivers) && !supports(ctx, FeatureContextParameters)) || len(p.ContextParameters) == 0 {
		return
	}
	isRegular := !(d.Decl.Modifiers.Has(hir.ModLocal) || p.IsLocal || p.IsCatchParameter || p.IsForLoopParameter)
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	status, ok := symbol.Data().Status.Get()
	if !ok {
		return
	}
	if isRegular && !d.Decl.Modifiers.Has(hir.ModLateinit) && propertyHasBackingField(ctx, d.Arena, p, symbol, status) {
		r.Report(d.Decl.Source, "CONTEXT_PARAMETERS_WITH_BACKING_FIELD")
	}
}

// contextLists is findContextParameterListSources.
func contextLists(ctx *Context, source hir.Source) []syntax.NodeID {
	list, ok := modifierListOf(ctx, source)
	if !ok {
		return nil
	}
	var out []syntax.NodeID
	for c, ok := ctx.Tree.FirstChild(list); ok; c, ok = ctx.Tree.NextSibling(c) {
		if ctx.Tree.Kind(c) == syntax.CONTEXT_PARAMETER_LIST {
			out = append(out, c)
		}
	}
	return out
}

func nodeSource(n syntax.NodeID) hir.Source { return sema.RealSource(sema.Src(n)) }

// contextParametersDeclarationChecker is FirContextParametersDeclarationChecker.
func contextParametersDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	lists := contextLists(ctx, d.Decl.Source)
	if len(lists) == 0 {
		return
	}
	source := nodeSource(lists[0])
	if len(lists) > 1 {
		r.Report(source, "MULTIPLE_CONTEXT_LISTS")
	}
	receiversEnabled, parametersEnabled := supports(ctx, FeatureContextReceivers), supports(ctx, FeatureContextParameters)
	name := d.Decl.Name.String()
	isDelegationOperator := d.Decl.Modifiers.Has(hir.ModOperator) && (name == "getValue" || name == "setValue" || name == "provideDelegate")
	whenEnabled := func(m string) string {
		if parametersEnabled {
			return m
		}
		return ""
	}
	inClass := false
	if n := len(ctx.ContainingDeclarations); n > 0 {
		_, inClass = ctx.ContainingDeclarations[n-1].Decl.Kind.(*hir.ClassDecl)
	}
	message := ""
	switch k := d.Decl.Kind.(type) {
	case *hir.TypeAliasDecl:
		message = "Context parameters on type aliases are unsupported."
	case *hir.AnonymousInitializerDecl:
		message = "Context parameters on initializers are unsupported."
	case *hir.EnumEntryDecl:
		message = "Context parameters on enum entries are unsupported."
	case *hir.AccessorDecl:
		message = "Context parameters on property accessors are unsupported."
	case *hir.ConstructorDecl:
		if k.IsPrimary {
			message = "Context parameters on primary constructors are unsupported."
		} else {
			message = whenEnabled("Context parameters on constructors are unsupported.")
		}
	case *hir.ClassDecl:
		message = whenEnabled("Context parameters on classes are unsupported.")
	case *hir.PropertyDecl:
		switch {
		case k.IsLocal && !inClass:
			message = whenEnabled("Context parameters on local properties are unsupported.")
		case isDelegationOperator:
			message = whenEnabled("Context parameters on delegation operators are unsupported.")
		case k.Delegate != nil:
			message = whenEnabled("Context parameters on delegated properties are unsupported.")
		}
	case *hir.FunctionDecl:
		if isDelegationOperator {
			message = whenEnabled("Context parameters on delegation operators are unsupported.")
		}
	case *hir.AnonymousFunctionDecl:
	default:
		message = "Context parameters are unsupported in this position."
	}
	if message != "" {
		r.Report(source, "UNSUPPORTED", message)
	}
	parameters := declContextParameters(d.Decl.Kind)
	if k, ok := d.Decl.Kind.(*hir.ClassDecl); ok && !k.IsAnonymousObject {
		parameters = k.ContextParameters
	}
	if len(parameters) == 0 {
		return
	}
	isPrimary := false
	if k, ok := d.Decl.Kind.(*hir.ConstructorDecl); ok && k.IsPrimary {
		isPrimary = true
	}
	if !isPrimary {
		for _, p := range parameters {
			parameter := d.Arena.Decl(p)
			if v, ok := parameter.Kind.(*hir.ValueParameterDecl); ok && v.DefaultValue != nil {
				r.Report(parameter.Source, "CONTEXT_PARAMETER_WITH_DEFAULT")
			}
		}
	}
	if !receiversEnabled && !parametersEnabled {
		r.Report(source, "UNSUPPORTED_FEATURE", featureUnsupportedMessage(FeatureContextParameters))
		return
	}
	if !parametersEnabled {
		return
	}
	_, isConstructor := d.Decl.Kind.(*hir.ConstructorDecl)
	for _, p := range parameters {
		parameter := d.Arena.Decl(p)
		if v, ok := parameter.Kind.(*hir.ValueParameterDecl); ok && v.Kind == hir.ParamLegacyContextReceiver {
			r.Report(parameter.Source, "CONTEXT_PARAMETER_WITHOUT_NAME")
		}
		if parameter.Source.Src.IsNone() || !parameter.Source.IsReal() || ctx.Tree == nil {
			continue
		}
		node := syntax.NodeID(parameter.Source.Src)
		if list, ok := firstChildNode(ctx.Tree, node, func(k syntax.Kind) bool { return k == syntax.MODIFIER_LIST }); ok {
			for _, m := range modifiersOf(ctx.Tree, list) {
				if m.token != syntax.NOINLINE_KEYWORD && m.token != syntax.CROSSINLINE_KEYWORD {
					r.Report(m.source(), "WRONG_MODIFIER_TARGET", m.text, "context parameter")
				}
			}
		}
		keyword := ""
		for c, ok := ctx.Tree.FirstChild(node); ok && keyword == ""; c, ok = ctx.Tree.NextSibling(c) {
			switch ctx.Tree.Kind(c) {
			case syntax.VAL_KEYWORD:
				keyword = "val"
			case syntax.VAR_KEYWORD:
				keyword = "var"
			}
		}
		if keyword != "" {
			factory := "VAL_OR_VAR_ON_FUN_PARAMETER"
			if isConstructor {
				factory = "VAL_OR_VAR_ON_SECONDARY_CONSTRUCTOR_PARAMETER"
			}
			r.Report(parameter.Source, factory, keyword)
		}
	}
}

// contextParametersPackageChecker is FirContextParametersDeclarationChecker on the file.
func contextParametersPackageChecker(ctx *Context, r *Reporter) {
	lists := contextLists(ctx, ctx.File.PackageSource)
	if len(lists) == 0 {
		return
	}
	if len(lists) > 1 {
		r.Report(nodeSource(lists[0]), "MULTIPLE_CONTEXT_LISTS")
	}
	r.Report(nodeSource(lists[0]), "UNSUPPORTED", "Context parameters are unsupported in this position.")
}

// contextualFunctionTypeChecker is FirContextualFunctionTypeChecker.
func contextualFunctionTypeChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	f, ok := t.TypeRef.Kind.(*hir.FunctionTypeRef)
	source := t.TypeRef.Source
	if !ok || len(f.ContextParameters) == 0 || source.Src.IsNone() || !source.IsReal() || ctx.Tree == nil {
		return
	}
	tree := ctx.Tree
	node := syntax.NodeID(source.Src)
	for k := tree.Kind(node); k == syntax.TYPE_REFERENCE || k == syntax.NULLABLE_TYPE; k = tree.Kind(node) {
		inner, ok := firstChildNode(tree, node, func(k syntax.Kind) bool {
			return k == syntax.FUNCTION_TYPE || k == syntax.NULLABLE_TYPE || k == syntax.USER_TYPE || k == syntax.DYNAMIC_TYPE || k == syntax.INTERSECTION_TYPE
		})
		if !ok {
			return
		}
		node = inner
	}
	if tree.Kind(node) != syntax.FUNCTION_TYPE {
		return
	}
	list, ok := firstChildNode(tree, node, func(k syntax.Kind) bool { return k == syntax.CONTEXT_PARAMETER_LIST })
	if !ok {
		return
	}
	for c, ok := tree.FirstChild(list); ok; c, ok = tree.NextSibling(c) {
		if tree.Kind(c) == syntax.VALUE_PARAMETER {
			r.Report(nodeSource(c), "NAMED_CONTEXT_PARAMETER_IN_FUNCTION_TYPE")
		}
	}
	if !supports(ctx, FeatureContextParameters) {
		r.Report(nodeSource(list), "UNSUPPORTED_FEATURE", featureUnsupportedMessage(FeatureContextParameters))
	}
}
