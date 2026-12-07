package body

// Contracts of callees as seen by body resolution: the resolved contract description of a
// callable (deserialized, or resolved from source by contractsource.go), the inputs of
// FirDataFlowAnalyzer.processConditionalContract (orderedArguments, getSubstitutor) and
// FirCallCompleter.replaceLambdaArgumentEffects (invocation kinds and inline status of lambda
// arguments).
//
// Port of parts of FirDataFlowAnalyzer.kt (orderedArguments, getSubstitutor, the callee
// selection of processConditionalContract), FirCallCompleter.kt (replaceLambdaArgumentEffects),
// TransformUtils.kt (transformInlineStatus) and TypeAliasConstructorsSubstitutingScope.kt
// (contractOwner) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
// Programming Language contributors, Apache License 2.0). Modified: translated to Go.

import (
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/library"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ResolvedContract is symbol.resolvedContractDescription (nil when the callable has no contract or
// no effects could be loaded).
func ResolvedContract(p *Phase, symbol sema.CallableSymbol) *contract.ResolvedContract {
	if c := library.ContractOf(symbol); c != nil {
		return c
	}
	if symbol.Data().Origin.Kind == sema.OriginSource {
		return SourceContract(p, symbol)
	}
	return nil
}

// sourceContractDescriptionOf is the contract description of the declaration of a source symbol
// and its body (nil: none).
func sourceContractDescriptionOf(p *Phase, symbol sema.CallableSymbol) (*hir.ContractDescription, *hir.Code) {
	o := symbol.Data().Origin
	if o.Kind != sema.OriginSource {
		return nil, nil
	}
	switch k := p.R.HirFile(o.File).Arena.Decl(o.Decl).Kind.(type) {
	case *hir.FunctionDecl:
		return k.Contract, k.Body
	case *hir.ConstructorDecl:
		return k.Contract, k.Body
	case *hir.AccessorDecl:
		return k.Contract, k.Body
	}
	return nil, nil
}

// HasContractDescription is FirContractDescriptionOwner.contractDescription != null.
func HasContractDescription(p *Phase, symbol sema.CallableSymbol) bool {
	if symbol.Data().Origin.Kind == sema.OriginSource {
		c, _ := sourceContractDescriptionOf(p, symbol)
		return c != nil
	}
	return library.ContractOf(symbol) != nil
}

// contractOwner is FirFunction.contractOwner(): the class constructor of a type alias
// constructor, and the declaration behind fake overrides.
func contractOwner(symbol sema.CallableSymbol) sema.CallableSymbol {
	function := symbol
	if symbol.Kind() == sema.CallableConstructor && symbol.Data().Origin.Kind == sema.OriginSynthetic && calls.TypeAliasOfConstructor(symbol) != 0 {
		if o := symbol.Data().Original; o != 0 {
			function = o
		}
	}
	return memberscope.UnwrapFakeOverrides(function)
}

var booleanNotId = sema.MemberCallableId(sema.StandardClassIDs().Boolean, sema.NewName("not"))

// callShape is the arguments of a call as orderedArguments collects them, with the callee.
type callShape struct {
	// callee is the function, getter or setter.
	callee sema.CallableSymbol
	// owner is callee.contractOwner() and ownerTypeParameters its type parameters (the
	// property's for accessors).
	owner               sema.CallableSymbol
	ownerTypeParameters []sema.TypeParamId
	// typeParameters of the callee (propertySymbol.fir.typeParameters for accessors) and the
	// resolved typeArguments in type parameter order (0: none).
	typeParameters  []sema.TypeParamId
	typeArguments   []sema.TypeId
	receiver        dfa.ExprRef
	dispatch        dfa.ExprRef
	hasValueMapping bool
	// valueArguments in parameter order (0: none).
	valueArguments   []dfa.ExprRef
	contextArguments []dfa.ExprRef
	rvalue           dfa.ExprRef
}

// contractInfoOfCall is dfa.Host.CallContractInfo.
func (b *Transformer) contractInfoOfCall(call dfa.ExprRef) (dfa.CallContractInfo, bool) {
	// Contracts are resolved before IMPLICIT_TYPES_BODY_RESOLVE and apply there too; they have no
	// effect inside contract descriptions.
	if b.InsideContractDescription {
		return dfa.CallContractInfo{}, false
	}
	shape, ok := b.callShape(call)
	if !ok {
		return dfa.CallContractInfo{}, false
	}
	if shape.callee.Data().Id == booleanNotId {
		return dfa.CallContractInfo{BooleanNotReceiver: shape.dispatch, HasBooleanNotReceiver: shape.dispatch != 0}, true
	}
	c := ResolvedContract(b.Phase, shape.owner)
	if c == nil {
		return dfa.CallContractInfo{}, false
	}
	info := dfa.CallContractInfo{Contract: c, Substitution: b.contractSubstitution(&shape)}
	if shape.hasValueMapping {
		n := 1 + len(shape.valueArguments) + len(shape.contextArguments)
		if shape.rvalue != 0 {
			n++
		}
		info.OrderedArguments = make([]dfa.ExprRef, 0, n)
		info.OrderedArgumentSet = make([]bool, 0, n)
		add := func(r dfa.ExprRef) {
			info.OrderedArguments = append(info.OrderedArguments, r)
			info.OrderedArgumentSet = append(info.OrderedArgumentSet, r != 0)
		}
		add(shape.receiver)
		for _, v := range shape.valueArguments {
			add(v)
		}
		for _, a := range shape.contextArguments {
			add(a)
		}
		if shape.rvalue != 0 {
			add(shape.rvalue)
		}
		info.HasOrderedArguments = true
	}
	return info, true
}

// contractSubstitution is getSubstitutor(callee, qualifiedAccess, originalFunction) as one map.
func (b *Transformer) contractSubstitution(shape *callShape) []dfa.TypeParamSubstitution {
	var typeArguments []ts.ParamSubstitution
	for i, p := range shape.typeParameters {
		if i < len(shape.typeArguments) && shape.typeArguments[i] != 0 {
			typeArguments = append(typeArguments, ts.ParamSubstitution{Param: p, Type: shape.typeArguments[i]})
		}
	}
	out := make([]dfa.TypeParamSubstitution, 0, len(typeArguments)+len(shape.ownerTypeParameters))
	if shape.owner != shape.callee {
		// substitutorByMap(original -> callee type parameters).chain(typeArgumentsSubstitutor).
		byArguments := ts.SubstitutorByMap(typeArguments, false)
		for i, o := range shape.ownerTypeParameters {
			if i >= len(shape.typeParameters) {
				break
			}
			out = append(out, dfa.TypeParamSubstitution{Param: o, Type: ts.SubstituteOrSelf(byArguments, b.TC, sema.TypeParameterType(shape.typeParameters[i], false))})
		}
	}
	for _, a := range typeArguments {
		out = append(out, dfa.TypeParamSubstitution{Param: a.Param, Type: a.Type})
	}
	return out
}

func typeArgumentsOfAccess(r *hir.ResolvedAccess) []sema.TypeId {
	if r == nil {
		return nil
	}
	out := make([]sema.TypeId, len(r.TypeArguments))
	for i, p := range r.TypeArguments {
		if p.Kind != sema.ProjStar {
			out[i] = p.Type
		}
	}
	return out
}

// callShape is the callee and arguments of a function call, property access or assignment
// (processConditionalContract's callee and orderedArguments).
func (b *Transformer) callShape(call dfa.ExprRef) (callShape, bool) {
	body, _ := b.DerefXref(call)
	x := func(e sema.ExprId) dfa.ExprRef {
		if e == 0 {
			return 0
		}
		return b.XrefIn(body, e)
	}
	e := b.ExprOf(call)
	if e == nil {
		return callShape{}, false
	}
	receivers := func(r *hir.ResolvedAccess) (receiver, dispatch dfa.ExprRef, contextArgs []dfa.ExprRef) {
		if r == nil {
			return 0, 0, nil
		}
		rec := r.ExtensionReceiver
		if rec == 0 {
			rec = r.DispatchReceiver
		}
		contextArgs = make([]dfa.ExprRef, len(r.ContextArguments))
		for i, a := range r.ContextArguments {
			contextArgs[i] = x(a)
		}
		return x(rec), x(r.DispatchReceiver), contextArgs
	}
	accessorShape := func(callee *hir.Reference, r *hir.ResolvedAccess, isGetter bool, rvalue dfa.ExprRef) (callShape, bool) {
		symbol, _, ok := b.calleeSymbol(callee)
		if !ok {
			return callShape{}, false
		}
		accessor := accessorOf(symbol, isGetter)
		if accessor == 0 {
			return callShape{}, false
		}
		propertyOwner := contractOwner(symbol)
		owner := accessor
		if propertyOwner != symbol {
			if owner = accessorOf(propertyOwner, isGetter); owner == 0 {
				return callShape{}, false
			}
		}
		receiver, dispatch, contextArgs := receivers(r)
		return callShape{callee: accessor, owner: owner, ownerTypeParameters: propertyOwner.Data().TypeParameters, typeParameters: symbol.Data().TypeParameters,
			typeArguments: typeArgumentsOfAccess(r), receiver: receiver, dispatch: dispatch, hasValueMapping: true, contextArguments: contextArgs, rvalue: rvalue}, true
	}
	var callee *hir.Reference
	var resolved *hir.ResolvedAccess
	switch k := e.Kind.(type) {
	case *hir.Call:
		callee, resolved = &k.Callee, k.Resolved
	case *hir.ComponentCall:
		// FirComponentCall is a FirFunctionCall.
		callee, resolved = &k.Callee, k.Resolved
	case *hir.QualifiedAccess:
		return accessorShape(&k.Callee, k.Resolved, true, 0)
	case *hir.Assignment:
		// An assignment without (resolved) left-hand side has no setter contract.
		lv := b.ExprOf(x(k.LValue))
		if lv == nil {
			return callShape{}, false
		}
		q, ok := lv.Kind.(*hir.QualifiedAccess)
		if !ok {
			return callShape{}, false
		}
		return accessorShape(&q.Callee, q.Resolved, false, x(k.RValue))
	default:
		return callShape{}, false
	}
	symbol, candidate, ok := b.calleeSymbol(callee)
	if !ok || symbol.Kind() != sema.CallableFunction {
		return callShape{}, false
	}
	typeParameters := symbol.Data().TypeParameters
	if candidate != nil {
		return b.candidateCallShape(symbol, typeParameters, candidate), true
	}
	owner := contractOwner(symbol)
	shape := callShape{callee: symbol, owner: owner, ownerTypeParameters: owner.Data().TypeParameters, typeParameters: typeParameters, typeArguments: typeArgumentsOfAccess(resolved)}
	shape.receiver, shape.dispatch, shape.contextArguments = receivers(resolved)
	if resolved != nil && resolved.HasArgumentMapping {
		n := 0
		if sig := SignatureOf(symbol); sig != nil {
			n = len(sig.ValueParameters)
		}
		shape.hasValueMapping = true
		shape.valueArguments = make([]dfa.ExprRef, n)
		for i := range shape.valueArguments {
			for _, m := range resolved.ArgumentMapping {
				if m.Parameter == uint32(i) {
					shape.valueArguments[i] = x(m.Expr)
					break
				}
			}
		}
	}
	return shape, true
}

// calleeSymbol is calleeReference.symbol (the candidate's symbol before completion).
func (b *Transformer) calleeSymbol(callee *hir.Reference) (sema.CallableSymbol, *calls.Candidate, bool) {
	switch callee.Kind {
	case hir.RefResolvedNamed:
		if callee.ResolvedSymbol.Kind == hir.SymCallable {
			return callee.ResolvedSymbol.Callable, nil, true
		}
	case hir.RefResolvedError:
		if s := callee.ResolvedError.Symbol; s.Kind == hir.SymCallable {
			return s.Callable, nil, true
		}
	case hir.RefWithCandidate:
		if c := b.Calls.candidate(callee.Candidate); c != nil {
			if s := c.Symbol().CallableOrZero(); s != 0 {
				return s, c, true
			}
		}
	}
	return 0, nil, false
}

func atomExpr(a *calls.Atom) dfa.ExprRef {
	if a == nil {
		return 0
	}
	if e, ok := a.Expr.BodyExpr(); ok {
		return e
	}
	return 0
}

// candidateCallShape is orderedArguments of a call that is not completed yet (from its
// candidate).
func (b *Transformer) candidateCallShape(callee sema.CallableSymbol, typeParameters []sema.TypeParamId, c *calls.Candidate) callShape {
	owner := contractOwner(callee)
	shape := callShape{callee: callee, owner: owner, ownerTypeParameters: owner.Data().TypeParameters, typeParameters: typeParameters}
	if c.ArgumentMappingInitialized() {
		n := 0
		if sig := SignatureOf(callee); sig != nil {
			n = len(sig.ValueParameters)
		}
		mapping := c.ArgumentMapping()
		shape.hasValueMapping = true
		shape.valueArguments = make([]dfa.ExprRef, n)
		for i := range shape.valueArguments {
			for _, m := range mapping {
				if !m.Param.IsContext && m.Param.Index == uint32(i) {
					shape.valueArguments[i] = atomExpr(m.Argument)
					break
				}
			}
		}
	}
	shape.dispatch = atomExpr(c.DispatchReceiver())
	// qualifiedAccess.typeArguments before completion: the written ones.
	if c.TypeArgumentMapping.IsMapped {
		shape.typeArguments = make([]sema.TypeId, len(c.TypeArgumentMapping.Mapped))
		for i, a := range c.TypeArgumentMapping.Mapped {
			if a.Kind == calls.TypeArgType {
				shape.typeArguments[i] = a.Type
			}
		}
	}
	shape.receiver = atomExpr(c.ChosenExtensionReceiver())
	if shape.receiver == 0 {
		shape.receiver = shape.dispatch
	}
	if args, ok := c.ContextArguments(); ok {
		for _, a := range args {
			if r := atomExpr(a); r != 0 {
				shape.contextArguments = append(shape.contextArguments, r)
			}
		}
	}
	return shape
}

// replaceLambdaArgumentEffects is FirCallCompleter.replaceLambdaArgumentEffects(call): the
// invocation kind (from callsInPlace effects, or UNKNOWN for inline functional parameters) and the
// inline status of the lambda arguments of a call about to be completed.
func (b *Transformer) replaceLambdaArgumentEffects(call sema.ExprId, candidate *calls.Candidate) {
	symbol := candidate.Symbol().CallableOrZero()
	if symbol == 0 || (symbol.Kind() != sema.CallableFunction && symbol.Kind() != sema.CallableConstructor) {
		return
	}
	signature := SignatureOf(symbol)
	if signature == nil {
		return
	}
	isInline := isArrayConstructorWithLambda(symbol)
	if status, ok := symbol.Data().Status.Get(); ok && status.Flags&sema.StatusInline != 0 {
		isInline = true
	}
	// Recursive contracts are prohibited: no contract is applied during contract resolution.
	var c *contract.ResolvedContract
	if !b.InsideContractDescription {
		c = ResolvedContract(b.Phase, contractOwner(symbol))
	}
	type kindOf struct {
		index uint32
		kind  contract.EventOccurrencesRange
	}
	var kinds []kindOf
	var holdsIn []uint32
	if c != nil {
		n := int32(len(signature.ValueParameters))
		for _, effect := range c.Effects {
			// TODO upstream: callsInPlace contracts on receivers (KT-59681).
			switch {
			case effect.Kind == contract.EffectCallsInPlace && effect.Parameter >= 0 && effect.Parameter < n:
				found := false
				for i := range kinds {
					if kinds[i].index == uint32(effect.Parameter) {
						kinds[i].kind, found = effect.Range, true
					}
				}
				if !found {
					kinds = append(kinds, kindOf{uint32(effect.Parameter), effect.Range})
				}
			case effect.Kind == contract.EffectHoldsIn && effect.Parameter >= 0 && effect.Parameter < n:
				holdsIn = append(holdsIn, uint32(effect.Parameter))
			}
		}
	}
	if len(kinds) == 0 && !isInline {
		return
	}
	if !candidate.ArgumentMappingInitialized() {
		return
	}
	for _, m := range candidate.ArgumentMapping() {
		if m.Param.IsContext {
			continue
		}
		index := m.Param.Index
		argument := atomExpr(m.Argument)
		if argument == 0 {
			continue
		}
		body, e := b.DerefXref(argument)
		if body != b.BodyId {
			continue
		}
		lf, ok := b.Arena.Exprs[e.Idx()].Kind.(*hir.AnonymousFunctionExpr)
		if !ok {
			continue
		}
		p := &signature.ValueParameters[index]
		inlineStatus := b.inlineStatusForParameter(symbol, index, isInline)
		functionKind, isFunction := b.TC.FunctionTypeKind(p.Type)
		var kind contract.EventOccurrencesRange
		hasKind := false
		for _, k := range kinds {
			if k.index == index {
				kind, hasKind = k.kind, true
			}
		}
		if !hasKind && isInline && !p.IsNoinline && !p.IsCrossinline && isFunction && !functionKind.IsReflectType() {
			// Inline functional parameters have to be called in-place.
			kind, hasKind = contract.Unknown, true
		}
		af, ok := b.Arena.Decl(lf.Decl).Kind.(*hir.AnonymousFunctionDecl)
		if !ok {
			continue
		}
		if af.Resolved == nil {
			// The function type is written by completion.
			af.Resolved = &hir.ResolvedAnonymousFunction{InlineStatus: hir.InlineStatusUnknown, FunctionType: errorTypeOf("lambda is not completed")}
		}
		af.Resolved.InlineStatus = inlineStatus
		if hasKind {
			af.Resolved.HasInvocationKind, af.Resolved.InvocationKind = true, toInvocationKind(kind)
		}
		for _, h := range holdsIn {
			if h == index {
				af.Resolved.LambdaArgumentParent = call
			}
		}
	}
}

// inlineStatusForParameter is FirAnonymousFunction.transformInlineStatus(parameter,
// functionIsInline, session).
func (b *Transformer) inlineStatusForParameter(function sema.CallableSymbol, index uint32, functionIsInline bool) hir.InlineStatus {
	parameter := &SignatureOf(function).ValueParameters[index]
	original := parameter
	if unwrapped := memberscope.UnwrapFakeOverrides(function); unwrapped != function {
		if sig := SignatureOf(unwrapped); sig != nil {
			for i := range sig.ValueParameters {
				if sig.ValueParameters[i].Name == parameter.Name {
					original = &sig.ValueParameters[i]
					break
				}
			}
		}
	}
	k, ok := b.TC.FunctionTypeKind(original.Type)
	switch {
	case !ok, !k.IsInlineable(), original.IsNoinline:
		return hir.InlineStatusNoInline
	case original.IsCrossinline && functionIsInline:
		return hir.InlineStatusCrossInline
	case functionIsInline:
		return hir.InlineStatusInline
	}
	return hir.InlineStatusNoInline
}

func toInvocationKind(k contract.EventOccurrencesRange) hir.InvocationKind {
	switch k {
	case contract.AtMostOnce:
		return hir.AtMostOnce
	case contract.ExactlyOnce:
		return hir.ExactlyOnce
	case contract.AtLeastOnce:
		return hir.AtLeastOnce
	}
	return hir.UnknownInvocation
}

// isArrayConstructorWithLambda is FirFunctionSymbol.isArrayConstructorWithLambda: Array(size) {
// init } and the primitive array constructors with an init parameter.
func isArrayConstructorWithLambda(symbol sema.CallableSymbol) bool {
	if symbol.Kind() != sema.CallableConstructor {
		return false
	}
	class := symbol.Data().Id.Class
	if class == 0 || class.Package().String() != "kotlin" || !strings.HasSuffix(class.Relative().String(), "Array") {
		return false
	}
	sig := SignatureOf(symbol)
	return sig != nil && len(sig.ValueParameters) == 2
}

// accessorOf is the getter (isGetter) or setter of a property (FirProperty.getter/setter; 0:
// none).
func accessorOf(property sema.CallableSymbol, isGetter bool) sema.CallableSymbol {
	if property.Kind() != sema.CallableProperty {
		return 0
	}
	a, ok := property.Data().Accessors.Get()
	if !ok {
		return 0
	}
	if isGetter {
		return a.Getter
	}
	return a.Setter
}
