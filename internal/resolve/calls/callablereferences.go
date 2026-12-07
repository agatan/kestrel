package calls

// Port of CheckCallableReferenceExpectedType.kt, the EagerResolveOfCallableReferences stage,
// CallableReferenceAdaptation.kt, createKPropertyType (ResolveUtils.kt) and
// FirCallableReferenceLhsResolver.kt, via
// crates/kestrel_resolve/src/calls/stages/callable_references.rs. Plugin function kinds are not
// modeled: the only custom conversion is to suspend function types.

import (
	"strconv"

	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// AcceptSpecificTypeCallName is SyntheticCallableId.ACCEPT_SPECIFIC_TYPE.
const AcceptSpecificTypeCallName = "ACCEPT_SPECIFIC_TYPE_CALL"

var (
	kotlinReflect      = sema.ParseFqName("kotlin.reflect")
	kCallableId        = sema.ParseClassId("kotlin/reflect/KCallable")
	kPropertyId        = sema.ParseClassId("kotlin/reflect/KProperty")
	kMutablePropertyId = sema.ParseClassId("kotlin/reflect/KMutableProperty")
)

// createKPropertyType is createKPropertyType(receiverType, rawReturnType, isMutable).
func createKPropertyType(receiver, returnType sema.TypeId, mutable bool) sema.TypeId {
	args := make([]sema.Projection, 0, 2)
	if receiver != 0 {
		args = append(args, sema.InvariantOf(receiver))
	}
	args = append(args, sema.InvariantOf(returnType))
	name := "KProperty"
	if mutable {
		name = "KMutableProperty"
	}
	name += strconv.Itoa(len(args) - 1)
	return sema.ClassType(sema.TopLevelClassId(kotlinReflect, sema.Identifier(name)), args, false)
}

// resolveLhsAsType is FirCallableReferenceLhsResolver.resolveLhsAsType: the LHS of `T::foo` as a
// type when it is a qualifier of a non-object class. The type is built from the qualifier's own
// symbol, so a type alias keeps the arguments it fixes. The arguments are those written on the
// qualifier and on its explicit parents, in this order; those not written are star projections,
// or the type parameter itself for a local class capturing a type parameter of its enclosing
// function. Not ported: the implicit outer-class arguments of inner classes
// (ProperSupportOfInnerClassesInCallableReferenceLHS, 2.5).
func resolveLhsAsType(h Host, reference ExprRef) *CallableReferenceLhsAsType {
	k := h.ExprKind(reference)
	if k.Tag != ExprCallableReference || !k.CallableReference.HasExplicitReceiver {
		return nil
	}
	info := k.CallableReference
	lhs := info.ExplicitReceiver
	if lk := h.ExprKind(lhs); lk.Tag == ExprSmartCast {
		lhs = lk.Original
	}
	qk := h.ExprKind(lhs)
	if qk.Tag != ExprResolvedQualifier {
		return nil
	}
	q := qk.Qualifier
	if q.ExpandedClass == 0 {
		return nil
	}
	if kind, ok := classKindOf(q.ExpandedClass); !info.HasQuestionMarkAtLHS && ok && kind == sema.KindObject {
		return nil
	}
	symbol := q.Symbol
	if symbol == 0 {
		return nil
	}
	isLocal := symbol.ClassId().IsLocal()
	typeArguments := q.TypeArguments
	for p, has := q.ExplicitParent, q.HasExplicitParent; has; {
		pk := h.ExprKind(p)
		if pk.Tag != ExprResolvedQualifier {
			break
		}
		typeArguments = append(append([]sema.Projection(nil), typeArguments...), pk.Qualifier.TypeArguments...)
		p, has = pk.Qualifier.ExplicitParent, pk.Qualifier.HasExplicitParent
	}
	params := symbol.Data().TypeParameters
	args := make([]sema.Projection, len(params))
	for i, p := range params {
		switch {
		case i < len(typeArguments):
			args[i] = typeArguments[i]
		default:
			o, ok := p.Data().Owner.Get()
			if isLocal && !(ok && (o.Kind == sema.OwnerClass || o.Kind == sema.OwnerTypeAlias)) {
				args[i] = sema.InvariantOf(sema.TypeParameterType(p, false))
			} else {
				args[i] = sema.Projection{Kind: sema.ProjStar}
			}
		}
	}
	t := h.Session().Ctx.FullyExpandedType(sema.ClassType(symbol.ClassId(), args, info.HasQuestionMarkAtLHS))
	return &CallableReferenceLhsAsType{Type: t}
}

// eagerResolveOfCallableReferences is EagerResolveOfCallableReferences.
func eagerResolveOfCallableReferences(h Host, c *Candidate, sink *CheckerSink) bool {
	for _, a := range append([]*PostponedAtom(nil), c.PostponedAtoms...) {
		if a.Kind != PostponedResolvedCallableReference {
			continue
		}
		synthetic := c.CallInfo.Name.String() == AcceptSpecificTypeCallName
		applicability, success := ResolveCallableReference(h, c, a, synthetic)
		if !success {
			if !sink.YieldDiagnostic(Diagnostic(DUnsuccessfulCallableReferenceArgument)) {
				return false
			}
		} else if applicability == inference.ResolvedNeedPreserveCompatibility {
			sink.ReportDiagnostic(Diagnostic(DLowerPriorityToPreserveCompatibility))
		}
	}
	return true
}

// checkCallableReferenceExpectedType is CheckCallableReferenceExpectedType.
func checkCallableReferenceExpectedType(h Host, c *Candidate, sink *CheckerSink) bool {
	data := c.CallInfo.CallableReference
	if data == nil {
		panic("calls: no CallableReferenceInfo")
	}
	expected := data.ExpectedType
	// candidate.symbol !is FirCallableSymbol: the FirErrorFunction of an error candidate is one.
	s := c.Symbol()
	if s.Kind != SymbolCallable && s.Kind != SymbolErrorFunction {
		return true
	}
	explicitIsQualifier := false
	if r := c.CallInfo.ExplicitReceiver; r != nil && !r.IsStub {
		e := r.Expr
		if k := h.ExprKind(e); k.Tag == ExprSmartCast {
			e = k.Original
		}
		explicitIsQualifier = h.ExprKind(e).Tag == ExprResolvedQualifier
	}
	var receiver sema.TypeId
	if data.LhsAsType != nil && !explicitIsQualifier {
		receiver = data.LhsAsType.Type
	}
	ss := h.Session()
	x := ss.Ctx
	reflection := false
	if expected != 0 {
		if k, ok := x.FunctionTypeKind(expected); ok && k.IsReflectType() {
			reflection = true
		}
	}
	var raw sema.TypeId
	var adaptation *CallableReferenceAdaptation
	if s.Kind == SymbolCallable {
		raw, adaptation = buildResultingTypeAndAdaptation(h, s.Callable, receiver, c, reflection)
	} else {
		raw, adaptation = errorFunctionResultingTypeAndAdaptation(h, receiver, c, reflection)
	}
	if adaptation != nil {
		if !ss.Supports(ts.DisableCompatibilityModeForNewInference) {
			sink.ReportDiagnostic(Diagnostic(DLowerPriorityToPreserveCompatibility))
		}
		if reflection {
			sink.ReportDiagnostic(Diagnostic(DAdaptedCallableReferenceIsUsedWithReflection))
		}
	}
	resulting := ts.SubstituteOrSelf(c.Substitutor(), x, raw)
	c.InitializeCallableReferenceAdaptation(adaptation, resulting)
	// An error candidate has no proper system (without the containing call's variables): no
	// constraint is added for it.
	if expected != 0 && s.Kind == SymbolCallable {
		c.System().AddSubtypeConstraint(resulting, expected, inference.ArgumentPosition(elementOf(c.CallInfo.CallSite.Expr)))
	}
	if c.System().HasContradiction() {
		return sink.YieldDiagnostic(Diagnostic(DInapplicableCandidate))
	}
	return true
}

func lowerExpected(c *Candidate) sema.TypeId {
	if d := c.CallInfo.CallableReference; d != nil && d.ExpectedType != 0 {
		return d.ExpectedType.LowerBoundIfFlexible()
	}
	return 0
}

func isKCallable(t sema.TypeId) bool {
	return t.Kind() == sema.KClass && t.ClassId() == kCallableId
}

func nonPlainFunctionKind(x ts.Context, t sema.TypeId) (sema.FunctionTypeKind, bool) {
	k, ok := x.FunctionTypeKind(t)
	if !ok || k == sema.FunctionKind || k == sema.KFunctionKind {
		return 0, false
	}
	return k, true
}

// errorFunctionResultingTypeAndAdaptation is buildResultingTypeAndAdaptation of the
// FirErrorFunction of an error candidate: no value parameters, no receiver, an error return
// type. Its only possible adaptation is the coercion of that return type to Unit (with a suspend
// conversion) against an expected function type without parameters.
func errorFunctionResultingTypeAndAdaptation(h Host, receiver sema.TypeId, c *Candidate, forceReflection bool) (sema.TypeId, *CallableReferenceAdaptation) {
	ss := h.Session()
	x := ss.Ctx
	returnType := c.ErrorSymbolType()
	if returnType == 0 {
		panic("calls: error candidate has no return type")
	}
	unbound := 0
	if receiver != 0 {
		unbound = 1
	}
	var adaptation *CallableReferenceAdaptation
	if expected := lowerExpected(c); expected != 0 && !isKCallable(expected) {
		if inputs, returnExpected, ok := extractInputOutputTypesFromCallableReferenceExpectedType(ss, expected); ok && len(inputs) >= unbound && len(inputs)-unbound == 0 {
			coerce := ts.IsUnit(returnExpected.LowerBoundIfFlexible()) && !ts.IsUnit(x.FullyExpandedType(returnType))
			k, suspend := nonPlainFunctionKind(x, expected)
			if coerce || suspend {
				adaptation = &CallableReferenceAdaptation{CoercionStrategyIsCoerceToUnit: coerce, SuspendConversion: k, HasSuspendConversion: suspend}
			}
		}
	}
	var parameters []sema.TypeId
	if receiver != 0 {
		parameters = []sema.TypeId{receiver}
	}
	rt := returnType
	if adaptation != nil && adaptation.CoercionStrategyIsCoerceToUnit {
		rt = ts.Standard().Unit
	}
	base := sema.FunctionKind
	if adaptation != nil && adaptation.HasSuspendConversion {
		base = adaptation.SuspendConversion
	}
	kind := base.NonReflectKind()
	if adaptation == nil || forceReflection {
		kind = base.ReflectKind()
	}
	return createFunctionType(kind, parameters, 0, rt, nil, false), adaptation
}

// buildResultingTypeAndAdaptation is buildResultingTypeAndAdaptation.
func buildResultingTypeAndAdaptation(h Host, s sema.CallableSymbol, receiver sema.TypeId, c *Candidate, forceReflection bool) (sema.TypeId, *CallableReferenceAdaptation) {
	ss := h.Session()
	returnType := h.ReturnType(s)
	sig := signatureOf(s)
	switch s.Kind() {
	case sema.CallableFunction, sema.CallableConstructor, sema.CallablePropertyAccessor, sema.CallableAnonymousFunction:
		unbound := 0
		if receiver != 0 {
			unbound = 1
		}
		adaptation := callableReferenceAdaptation(h, c, s, lowerExpected(c), unbound)
		parameters := make([]sema.TypeId, 0, len(sig.ValueParameters)+1)
		if sig.Receiver == 0 && receiver != 0 {
			parameters = append(parameters, receiver)
		}
		var rt sema.TypeId
		if adaptation == nil {
			o := s.Data().Origin
			samConstructor := o.Kind == sema.OriginSynthetic && o.Synthetic == sema.SynSamConstructor
			named := (s.Kind() == sema.CallableFunction || s.Kind() == sema.CallableConstructor) && !samConstructor
			for _, p := range sig.ValueParameters {
				if named {
					a := *p.Type.Attrs()
					a.ParameterName = p.Name
					parameters = append(parameters, p.Type.WithAttrs(&a))
				} else {
					parameters = append(parameters, p.Type)
				}
			}
			rt = returnType
		} else {
			parameters = append(parameters, adaptation.ArgumentTypes...)
			synthetic := c.CallInfo.CallableReference != nil && c.CallInfo.CallableReference.HasSyntheticOuterCall
			if !adaptation.CoercionStrategyIsCoerceToUnit || (synthetic && ts.UnwrapToSimpleTypeUsingLowerBound(returnType).Kind() == sema.KTypeParameter) {
				rt = returnType
			} else {
				rt = ts.Standard().Unit
			}
		}
		base := sema.FunctionKind
		switch {
		case adaptation != nil && adaptation.HasSuspendConversion:
			base = adaptation.SuspendConversion
		case hasFlag(s, sema.StatusSuspend):
			base = sema.SuspendFunctionKind
		}
		kind := base.NonReflectKind()
		if adaptation == nil || forceReflection {
			kind = base.ReflectKind()
		}
		var r sema.TypeId
		if sig.Receiver != 0 {
			r = receiver
		}
		return createFunctionType(kind, parameters, r, rt, nil, false), adaptation
	}
	mutable := canBeMutableReference(h, s, c)
	propertyType := returnType
	if mutable && ts.HasCapture(returnType) {
		if a, ok := ss.Approximator.ApproximateToSuperType(returnType, ts.Conf{Kind: ts.ConfInternalTypesApproximation}); ok {
			propertyType = a
		}
	}
	return createKPropertyType(receiver, propertyType, mutable), nil
}

// canBeMutableReference is FirVariable.canBeMutableReference(candidate).
func canBeMutableReference(h Host, s sema.CallableSymbol, c *Candidate) bool {
	if !hasFlag(s, sema.StatusIsVar) {
		return false
	}
	if s.Kind() == sema.CallableField {
		return true
	}
	original := memberscope.OriginalOrSelf(s)
	if a, ok := original.Data().Accessors.Get(); ok && a.Setter != 0 {
		return isVisible(h, a.Setter, c)
	}
	return true
}

type varargMappingState uint8

const (
	varargNone varargMappingState = iota
	varargMappedWithPlainArgs
	varargMappedWithArray
)

type varargCount struct {
	param ParamRef
	n     int
}

// callableReferenceAdaptation is getCallableReferenceAdaptation (defaults and coercion to Unit).
func callableReferenceAdaptation(h Host, c *Candidate, function sema.CallableSymbol, expected sema.TypeId, unbound int) *CallableReferenceAdaptation {
	if expected == 0 || isKCallable(expected) {
		return nil
	}
	ss := h.Session()
	inputs, returnExpected, ok := extractInputOutputTypesFromCallableReferenceExpectedType(ss, expected)
	if !ok || len(inputs) < unbound {
		return nil
	}
	expectedCount := len(inputs) - unbound
	sig := signatureOf(function)
	// Fake arguments FirFakeArgumentForCallableReference(index): positional stubs.
	fake := make([]*Atom, expectedCount)
	for i := range fake {
		var t sema.TypeId
		if j := i + unbound; j < len(inputs) {
			t = inputs[j]
		}
		fake[i] = leafAtom(AtomExpr{Kind: AtomExprStub, Type: t, Source: sema.SourceNone})
	}
	var origin OriginScope
	if t := memberscope.DispatchReceiverType(ss.Scopes.Env, function); t != 0 {
		if scope := ss.Scopes.TypeScope(t, memberscope.CalculatorDoNothing); scope != nil {
			origin = OriginScope{Kind: OriginTypeScope, Type: scope}
		}
	}
	mapping := MapArguments(h, fake, function, origin, false, false)
	if !AllSuccessful(mapping.Diagnostics) {
		return nil
	}
	indexOf := func(a *Atom) int {
		for i, f := range fake {
			if f == a {
				return i
			}
		}
		panic("calls: not a fake argument")
	}
	// `(A, B, C) -> Unit` against `fun foo(a: A, b: B = B(), vararg c: C)`.
	defaults := 0
	state := varargNone
	mappedTypes := make([]sema.TypeId, len(fake))
	var mapped []MappedArgument
	var varargElements []varargCount
	for _, e := range mapping.ParameterToCallArgumentMap {
		p := e.Param
		param := p.Get(sig)
		var arguments []*Atom
		switch e.Argument.Kind {
		case ResolvedArgSimple:
			arguments = []*Atom{e.Argument.Simple}
		case ResolvedArgVararg:
			arguments = e.Argument.Varargs
		}
		for _, a := range arguments {
			i := indexOf(a)
			var mappedType sema.TypeId
			if param.VarargElement != 0 {
				mappedType, state = varargParameterTypeByExpectedParameter(h, c, inputs[i+unbound], param.VarargElement, param.Type, state)
				switch state {
				case varargMappedWithArray:
					// A second argument mapped to the array is always a type mismatch.
					mapped = append(mapped, MappedArgument{p, ResolvedCallArgumentKind{Kind: ResolvedArgSimple}})
				case varargMappedWithPlainArgs:
					found := false
					for j := range varargElements {
						if varargElements[j].param == p {
							varargElements[j].n++
							found = true
						}
					}
					if !found {
						varargElements = append(varargElements, varargCount{p, 1})
					}
				}
			} else {
				mapped = append(mapped, MappedArgument{p, ResolvedCallArgumentKind{Kind: ResolvedArgSimple}})
				mappedType = param.Type
			}
			mappedTypes[i] = mappedType
		}
		if e.Argument.Kind == ResolvedArgDefault {
			defaults++
			mapped = append(mapped, MappedArgument{p, ResolvedCallArgumentKind{Kind: ResolvedArgDefault}})
		}
	}
	for _, t := range mappedTypes {
		if t == 0 {
			return nil
		}
	}
	thereIsVararg := len(varargElements) != 0
	for _, v := range varargElements {
		mapped = append(mapped, MappedArgument{v.param, ResolvedCallArgumentKind{Kind: ResolvedArgVararg, VarargCount: v.n}})
	}
	for i, p := range sig.ValueParameters {
		r := ParamRef{Index: uint32(i)}
		if p.VarargElement == 0 {
			continue
		}
		found := false
		for _, m := range mapped {
			if m.Param == r {
				found = true
				break
			}
		}
		if !found {
			mapped = append(mapped, MappedArgument{r, ResolvedCallArgumentKind{Kind: ResolvedArgVararg}})
			thereIsVararg = true
		}
	}
	returnType := h.ReturnType(function)
	coerce := ts.IsUnit(returnExpected.LowerBoundIfFlexible()) && !ts.IsUnit(ss.Ctx.FullyExpandedType(returnType))
	if isBaseTypeForNumberedReferenceTypes(expected) {
		mapped = nil
	}
	// CallableReferenceConversionStrategy.CustomConversion: a non-suspend function referenced
	// where a suspend function type is expected.
	kind, suspend := nonPlainFunctionKind(ss.Ctx, expected)
	suspend = suspend && !hasFlag(function, sema.StatusSuspend)
	if defaults == 0 && !thereIsVararg && !coerce && !suspend {
		// A trivial adaptation would make the resulting type FunctionN instead of KFunctionN.
		return nil
	}
	return &CallableReferenceAdaptation{ArgumentTypes: mappedTypes, CoercionStrategyIsCoerceToUnit: coerce, Defaults: defaults, MappedArguments: mapped,
		SuspendConversion: kind, HasSuspendConversion: suspend}
}

// varargParameterTypeByExpectedParameter is varargParameterTypeByExpectedParameter: the type an
// expected parameter is mapped to for a vararg parameter (0: no vararg adaptation possible).
func varargParameterTypeByExpectedParameter(h Host, c *Candidate, expectedParameter, element, array sema.TypeId, state varargMappingState) (sema.TypeId, varargMappingState) {
	refined := h.Session().Supports(ts.RefinedVarargConversionRulesForCallableReferences)
	switch state {
	case varargNone:
		x := h.Session().Ctx
		if isArrayOrPrimitiveArray(expectedParameter) || isApplicableTypeVariableForMappingAsArray(c, expectedParameter, ts.SubstituteOrSelf(c.Substitutor(), x, array), refined) {
			return array, varargMappedWithArray
		}
		return element, varargMappedWithPlainArgs
	case varargMappedWithPlainArgs:
		if !refined && (isArrayOrPrimitiveArray(expectedParameter) || expectedParameter.Kind() == sema.KTypeVariable) {
			return 0, varargMappedWithPlainArgs
		}
		return element, varargMappedWithPlainArgs
	}
	return 0, varargMappedWithArray
}

// isApplicableTypeVariableForMappingAsArray is isApplicableTypeVariableForMappingAsArray.
func isApplicableTypeVariableForMappingAsArray(c *Candidate, expectedParameter, array sema.TypeId, refined bool) bool {
	if expectedParameter.Kind() != sema.KTypeVariable {
		return false
	}
	if !refined {
		return true
	}
	cs := c.System()
	v := expectedParameter.TypeVar()
	vc, ok := cs.NotFixedTypeVariables().Get(v)
	if !ok {
		panic("calls: not found type variable: " + v.Data().DebugName.String())
	}
	for _, k := range append([]*inference.Constraint(nil), vc.Constraints().Items...) {
		if k.Kind.ImpliesLower() && !cs.IsSubtypeConstraintCompatible(k.Type, array) {
			return false
		}
	}
	return true
}

// isBaseTypeForNumberedReferenceTypes is ConeKotlinType.isBaseTypeForNumberedReferenceTypes.
func isBaseTypeForNumberedReferenceTypes(t sema.TypeId) bool {
	l := t.LowerBoundIfFlexible()
	if l.Kind() != sema.KClass {
		return false
	}
	switch l.ClassId() {
	case kPropertyId, kMutablePropertyId, kCallableId:
		return true
	}
	return false
}

// isArrayOrPrimitiveArray is ConeKotlinType.isArrayOrPrimitiveArray (unsigned arrays included).
func isArrayOrPrimitiveArray(t sema.TypeId) bool {
	l := t.LowerBoundIfFlexible()
	if l.Kind() != sema.KClass {
		return false
	}
	ids := sema.StandardClassIDs()
	c := l.ClassId()
	if c == ids.Array {
		return true
	}
	for _, a := range ids.PrimitiveArrayTypeByElementType {
		if a == c {
			return true
		}
	}
	for _, a := range ids.UnsignedArrayTypeByElementType {
		if a == c {
			return true
		}
	}
	return false
}
