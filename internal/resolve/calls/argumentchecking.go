package calls

// Port of ArgumentCheckingProcessor.kt, CheckArguments.kt, CheckExtensionReceiver /
// CheckDispatchReceiver / CheckContextArguments / CheckLambdaAgainstTypeVariableContradiction of
// ResolutionStages.kt, ArgumentUtils.kt (prepareCapturedType,
// captureFromTypeParameterUpperBoundIfNeeded, getExpectedType) and InferenceUtils.kt
// (extractLambdaInfoFromFunctionType), via
// crates/kestrel_resolve/src/calls/stages/argument_checking.rs.

import (
	"fmt"
	"slices"
	"strconv"

	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ArgumentContext is ArgumentCheckingProcessor.ArgumentContext.
type ArgumentContext struct {
	Candidate    *Candidate
	ExpectedType sema.TypeId  // 0: none
	Sink         *CheckerSink // nil: none
	IsReceiver   bool
	IsDispatch   bool
	// AnonymousFunctionIfReturnExpression (HasReturnExpression).
	AnonymousFunctionIfReturnExpression ExprRef
	HasReturnExpression                 bool
	// CsOwner is the candidate whose system is csBuilder when it is not the containing
	// candidate's (completion of postponed atoms uses the top-level call's system).
	CsOwner *Candidate
}

func (c *ArgumentContext) report(d *ResolutionDiagnostic) {
	if c.Sink != nil {
		c.Sink.ReportDiagnostic(d)
	}
}

func (c *ArgumentContext) cs() *inference.System {
	if c.CsOwner != nil {
		return c.CsOwner.System()
	}
	return c.Candidate.System()
}

// prepareCapturedType is prepareCapturedType(argumentType, session).
func prepareCapturedType(h Host, t sema.TypeId) sema.TypeId {
	if ts.IsRaw(t) {
		return t
	}
	x := h.Session().Ctx
	if c, ok := x.CaptureFromExpression(x.FullyExpandedType(t)); ok {
		return c
	}
	return t
}

// captureFromTypeParameterUpperBoundIfNeeded is captureFromTypeParameterUpperBoundIfNeeded(
// argumentType, expectedType, session).
func captureFromTypeParameterUpperBoundIfNeeded(h Host, argumentType, expectedType sema.TypeId) sema.TypeId {
	u := expectedType.UpperBoundIfFlexible()
	if u.Kind() != sema.KClass {
		return argumentType
	}
	expectedClass := u.ClassId()
	simplified := argumentType.LowerBoundIfFlexible()
	if simplified.Kind() == sema.KDefinitelyNotNull {
		simplified = simplified.Data().Original()
	}
	if simplified.Kind() != sema.KTypeParameter {
		return argumentType
	}
	x := h.Session().Ctx
	var bounds []sema.TypeId
	collectUpperBounds(h, simplified.Value().Param, &bounds, nil)
	var chosen sema.TypeId
	n := 0
	for _, b := range bounds {
		if x.AnySuperTypeConstructor(b, func(s sema.TypeId) bool { return s.Kind() == sema.KClass && s.ClassId() == expectedClass }) {
			n++
			chosen = b
			if n > 1 {
				return argumentType
			}
		}
	}
	if n != 1 {
		return argumentType
	}
	captured, ok := x.CaptureFromExpression(chosen)
	if !ok {
		return argumentType
	}
	if argumentType.Kind() == sema.KDefinitelyNotNull {
		if d, ok := x.CreateDefinitelyNotNull(captured, false); ok {
			return d
		}
	}
	return captured
}

// collectUpperBounds is collectUpperBounds(): the class-like bounds reachable through type
// parameter bounds.
func collectUpperBounds(h Host, p sema.TypeParamId, out *[]sema.TypeId, visited []sema.TypeParamId) []sema.TypeParamId {
	for _, v := range visited {
		if v == p {
			return visited
		}
	}
	visited = append(visited, p)
	for _, b := range h.Session().Ctx.GetUpperBounds(p) {
		if l := b.LowerBoundIfFlexible(); l.Kind() == sema.KTypeParameter {
			visited = collectUpperBounds(h, l.Value().Param, out, visited)
		} else {
			*out = append(*out, b)
		}
	}
	return visited
}

// expectedTypeOfParameter is getExpectedType(session, parameter): the vararg element type for
// unwrapped vararg arguments.
func expectedTypeOfParameter(a *Atom, p *sema.ValueParam) sema.TypeId {
	if a.Wrapper == nil && p.VarargElement != 0 {
		return p.VarargElement
	}
	return p.Type
}

// ----------------------------------------------------------------------------- receivers

// prepareImplicitArgument is prepareImplicitArgument.
func prepareImplicitArgument(h Host, receiver *Atom, expectedType sema.TypeId) sema.TypeId {
	t := captureFromTypeParameterUpperBoundIfNeeded(h, receiver.ResolvedType(h), expectedType)
	t = prepareCapturedType(h, t)
	if d := t.Value(); d.Kind == sema.KIntegerLiteral && d.Lit.IsOperatorResult {
		possible := h.Session().Ctx.PossibleIntegerTypes(t)
		if len(possible) == 0 {
			panic("calls: integer operator type has no possible types")
		}
		return possible[0]
	}
	return t
}

// checkExtensionReceiver is CheckExtensionReceiver.
func checkExtensionReceiver(h Host, c *Candidate, sink *CheckerSink) bool {
	if site := c.CallInfo.CallSite; site.Kind == SiteFunctionCall && site.IsImplicitInvoke {
		if !isInvokeFromExtensionFunctionType(h, c) && site.IsCallWithExplicitReceiver {
			sink.ReportDiagnostic(Diagnostic(DNoReceiverAllowed))
		}
	}
	s := c.Symbol()
	if s.Kind != SymbolCallable {
		return true
	}
	expectedReceiver := receiverTypeOf(s.Callable)
	if expectedReceiver == 0 {
		return true
	}
	x := h.Session().Ctx
	expected := ts.SubstituteOrSelf(c.Substitutor(), x, expectedReceiver)
	given := c.GivenExtensionReceiver
	if given == nil {
		return true
	}
	prepared := prepareImplicitArgument(h, given, expected)
	ac := ArgumentContext{Candidate: c, ExpectedType: expected, Sink: sink, IsReceiver: true}
	resolvePlainArgumentType(h, &ac, given, prepared, false)
	c.SetChosenExtensionReceiver(given)
	return sink.YieldIfNeed()
}

// checkDispatchReceiver is CheckDispatchReceiver.
func checkDispatchReceiver(h Host, c *Candidate, sink *CheckerSink) bool {
	s := c.Symbol()
	if isSuperCall(h, c) && s.Kind == SymbolCallable && isAbstractCallable(s.Callable) {
		sink.ReportDiagnostic(Diagnostic(DResolvedWithLowPriority))
	}
	dispatch := c.DispatchReceiver()
	if dispatch == nil {
		return true
	}
	ss := h.Session()
	x := ss.Ctx
	t := dispatch.ResolvedType(h)
	receiverUnsafe := !ts.IsSubtypeOfAnyCtx(x, t)
	fromUnstableSmartcast := c.OriginScope.Kind == OriginTypeScope && s.Kind == SymbolCallable && memberscope.IsSymbolFromUnstableSmartcast(c.OriginScope.Type, s.Callable)
	// Unstable smart casts on the explicit receiver.
	if r := c.CallInfo.ExplicitReceiver; r != nil && !r.IsStub {
		e := r.Expr
		if k := h.ExprKind(e); k.Tag == ExprCheckNotNull {
			e = k.Original
		}
		if k := h.ExprKind(e); k.Tag == ExprSmartCast && !k.IsStable {
			if fromUnstableSmartcast || (receiverUnsafe && ts.IsSubtypeOfAnyCtx(x, k.SmartcastType)) {
				target := k.SmartcastType
				if s.Kind == SymbolCallable {
					if d := memberscope.DispatchReceiverType(ss.Scopes.Env, s.Callable); d != 0 {
						target = d
						if a, ok := ss.Approximator.ApproximateToSuperType(d, ts.Conf{Kind: ts.ConfFinalApproximationAfterResolutionAndInference}); ok {
							target = a
						}
					}
				}
				return sink.YieldDiagnostic(&ResolutionDiagnostic{Kind: DUnstableSmartCast, Expr: e, TargetType: target,
					IsCastToNotNull: isTypeMismatchDueToNullability(h, h.ResolvedType(k.Original), target), IsImplicitInvokeReceiver: c.CallInfo.IsImplicitInvoke()})
			}
		}
	}
	if receiverUnsafe {
		actual := t
		if dispatch.Expr.Kind == AtomExprBody {
			if k := h.ExprKind(dispatch.Expr.Expr); k.Tag == ExprCheckedSafeCallSubject {
				actual = h.ResolvedType(k.Original)
			}
		}
		return sink.YieldDiagnostic(&ResolutionDiagnostic{Kind: DInapplicableUnsafeReceiver, ActualType: actual})
	}
	if fromUnstableSmartcast {
		return sink.YieldDiagnostic(Diagnostic(DInapplicableWrongReceiver))
	}
	return true
}

// isTypeMismatchDueToNullability is isTypeMismatchDueToNullability(actualType, expectedType).
// Asked for every argument of every inapplicable candidate (mostly for the same types against
// the parameters of the same overloads), so the answers for types it is a function of are kept
// per session.
func isTypeMismatchDueToNullability(h Host, actual, expected sema.TypeId) bool {
	ss := h.Session()
	compute := func() bool {
		x := ss.Ctx
		return x.IsSubtypeOfTypes(actual, x.WithNullability(expected, true), false) || x.IsSubtypeOfTypes(x.WithNullability(actual, false), expected, false)
	}
	if !hasNoUniqueParts(actual) || !hasNoUniqueParts(expected) {
		return compute()
	}
	key := [2]sema.TypeId{actual, expected}
	if v, ok := ss.nullabilityMismatches.Load(key); ok {
		return v.(bool)
	}
	r := compute()
	ss.nullabilityMismatches.Store(key, r)
	return r
}

// hasNoUniqueParts: a type has no type variable, stub, captured or error type in it. The others
// are unique to one constraint system or expression, and a captured type's supertypes are set
// after it is created, so a subtype check involving one is not a function of the type. Such a
// type is also left unchanged by a substitution of type variables.
func hasNoUniqueParts(t sema.TypeId) bool {
	if t.IsDirect() {
		return false // a type variable or stub type
	}
	d := t.Data()
	switch d.Kind {
	case sema.KClass:
		for _, p := range d.Args() {
			if x, ok := p.TypeOrNone(); ok && !hasNoUniqueParts(x) {
				return false
			}
		}
		return true
	case sema.KTypeParameter, sema.KIntegerLiteral:
		return true
	case sema.KFlexible, sema.KDynamic:
		return hasNoUniqueParts(d.Lower) && hasNoUniqueParts(d.Upper)
	case sema.KDefinitelyNotNull:
		return hasNoUniqueParts(d.Lower)
	case sema.KIntersection:
		for _, x := range d.Types() {
			if !hasNoUniqueParts(x) {
				return false
			}
		}
		return d.Upper == 0 || hasNoUniqueParts(d.Upper)
	}
	return false
}

type implicitGroup struct {
	owner  towerdata.Owner
	values []*towerdata.ImplicitValue
}

// checkContextArguments is CheckContextArguments.
func checkContextArguments(h Host, c *Candidate, sink *CheckerSink) bool {
	s := c.Symbol()
	if s.Kind != SymbolCallable {
		return true
	}
	sig := signatureOf(s.Callable)
	invokeCount := c.ExpectedContextParameterCountForInvoke
	var params []ParamRef
	switch {
	case invokeCount >= 0:
		params = make([]ParamRef, invokeCount)
		for i := range params {
			params[i] = ParamRef{Index: uint32(i)}
		}
	case len(sig.ContextParameters) != 0:
		params = make([]ParamRef, len(sig.ContextParameters))
		for i := range params {
			params[i] = ParamRef{IsContext: true, Index: uint32(i)}
		}
	default:
		return true
	}
	ss := h.Session()
	if !ss.Supports(ts.ContextParameters) && !ss.Supports(ts.ContextReceivers) {
		sink.ReportDiagnostic(Diagnostic(DUnsupportedContextualDeclarationCall))
		return true
	}
	x := ss.Ctx
	// Implicit values grouped by their containing declaration, innermost group first.
	var groups []implicitGroup
	for _, v := range h.TowerDataContext().Values.ImplicitValues() {
		key := v.Bound.ContainingDeclarationIfParameter()
		found := false
		for i := range groups {
			if groups[i].owner == key {
				groups[i].values = append(groups[i].values, v)
				found = true
				break
			}
		}
		if !found {
			groups = append(groups, implicitGroup{key, []*towerdata.ImplicitValue{v}})
		}
	}
	for i, j := 0, len(groups)-1; i < j; i, j = i+1, j-1 {
		groups[i], groups[j] = groups[j], groups[i]
	}
	var named []ArgumentParam
	if c.ArgumentMappingInitialized() {
		for _, ap := range c.ArgumentMapping() {
			if ap.Param.IsContext {
				named = append(named, ap)
			}
		}
	}
	result := make([]*Atom, 0, len(params))
	errorReported := false
	sub := c.Substitutor()
	for _, p := range params {
		if i := indexOfParam(named, p); i >= 0 {
			result = append(result, named[i].Argument)
			continue
		}
		expected := ts.SubstituteOrSelf(sub, x, p.Get(sig).Type)
		var found *Atom
		var foundType sema.TypeId
		count := 0
		for _, g := range groups {
			for _, v := range g.values {
				if v.IsInaccessible() {
					continue
				}
				atom := leafAtom(AtomExpr{Kind: AtomExprImplicit, Value: v, Type: v.Type()})
				t := prepareImplicitArgument(h, atom, expected)
				if c.System().IsSubtypeConstraintCompatible(t, expected) {
					count++
					found, foundType = atom, t
				}
			}
			if count != 0 {
				break
			}
		}
		switch count {
		case 0:
			sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DNoContextArgument, Parameter: p})
			errorReported = true
		case 1:
			c.System().AddSubtypeConstraint(foundType, expected, inference.Position(inference.PosSimpleConstraintSystem))
			result = append(result, found)
		default:
			sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DAmbiguousContextArgument, Parameter: p})
			errorReported = true
		}
	}
	if invokeCount < 0 {
		if errorReported {
			c.SetContextArguments(nil, false)
		} else {
			c.SetContextArguments(result, true)
		}
		return true
	}
	prefix := result
	if errorReported {
		prefix = make([]*Atom, invokeCount)
		for i := range prefix {
			prefix[i] = leafAtom(AtomExpr{Kind: AtomExprStub, Type: x.CreateErrorType("Unresolved context argument", 0), Source: sema.SourceNone})
		}
	}
	c.ReplaceArgumentPrefix(prefix[:invokeCount])
	return true
}

func indexOfParam(list []ArgumentParam, p ParamRef) int {
	for i, ap := range list {
		if ap.Param == p {
			return i
		}
	}
	return -1
}

// ----------------------------------------------------------------------------- arguments

// checkArguments is CheckArguments.
func checkArguments(h Host, c *Candidate, sink *CheckerSink) bool {
	mapping := c.ArgumentMapping()
	arguments := c.Arguments()
	invokeFromExtensionFunctionType := isInvokeFromExtensionFunctionType(h, c)
	contextOfInvoke := max(c.ExpectedContextParameterCountForInvoke, 0)
	sig := c.Signature()
	for i, a := range arguments {
		if i < contextOfInvoke {
			continue
		}
		if a.Expr.Kind == AtomExprImplicit && a.Expr.Value.ProducesInapplicableCandidate() {
			sink.ReportDiagnostic(OfInaccessibleReceiver(a.Expr.Value))
		}
		var expected sema.TypeId
		if sig != nil {
			for _, ap := range mapping {
				if ap.Argument == a {
					expected = prepareExpectedType(h, c, a, ap.Param.Get(sig))
					break
				}
			}
		}
		ac := ArgumentContext{Candidate: c, ExpectedType: expected, Sink: sink, IsReceiver: i == 0 && invokeFromExtensionFunctionType}
		ResolveArgumentExpression(h, &ac, a)
	}
	switch {
	case c.System().HasContradiction() && len(c.CallInfo.Arguments) != 0:
		return sink.YieldDiagnostic(Diagnostic(DInapplicableCandidate))
	case shouldHaveLowPriorityDueToSam(h, c):
		if !h.Session().Supports(ts.DisableCompatibilityModeForNewInference) {
			sink.ReportDiagnostic(Diagnostic(DLowerPriorityToPreserveCompatibility))
		}
	case c.UsesNumericClassConversion():
		sink.ReportDiagnostic(Diagnostic(DLowerPriorityForNumericClassConversion))
	}
	return true
}

// shouldHaveLowPriorityDueToSam is shouldHaveLowPriorityDueToSAM (Java SAM types used by a
// non-Java candidate).
func shouldHaveLowPriorityDueToSam(h Host, c *Candidate) bool {
	if !c.UsesSamConversion() {
		return false
	}
	s := c.Symbol()
	if s.Kind != SymbolCallable || isJavaOrEnhancement(s.Callable) {
		return false
	}
	sig := c.Signature()
	if sig == nil {
		return false
	}
	ss := h.Session()
	for _, ap := range c.ArgumentMapping() {
		t := ap.Param.Get(sig).Type
		if _, ok := ss.Scopes.SamInfoForPossibleSamType(t); !ok || t.Kind() != sema.KClass {
			continue
		}
		if class, ok := ss.Resolver.ClassLike(ss.SessionId, t.ClassId()); ok && class.Data().Origin.IsJava() {
			return true
		}
	}
	return false
}

// prepareExpectedType is prepareExpectedType(callInfo, argument, parameter).
func prepareExpectedType(h Host, c *Candidate, a *Atom, p *sema.ValueParam) sema.TypeId {
	basic := expectedTypeOfParameter(a, p)
	expected := basic
	if t, ok := expectedTypeWithSamConversion(h, c, a, basic); ok {
		expected = t
	}
	return ts.SubstituteOrSelf(c.Substitutor(), h.Session().Ctx, expected)
}

// expectedTypeWithSamConversion is getExpectedTypeWithSAMConversion.
func expectedTypeWithSamConversion(h Host, c *Candidate, a *Atom, candidateExpected sema.TypeId) (sema.TypeId, bool) {
	ss := h.Session()
	if ss.Ctx.IsSomeFunctionType(candidateExpected) {
		return 0, false
	}
	info, ok := ss.Scopes.SamInfoForPossibleSamType(candidateExpected)
	if !ok || a.Expr.Kind != AtomExprBody {
		return 0, false
	}
	e := a.Expr.Expr
	if !shouldUseSamConversion(h, c, e, candidateExpected) {
		return 0, false
	}
	c.SetSamConversionOfArgument(e, SamConversionInfo{FunctionType: info.FunctionalType, SamType: info.SamType})
	return info.FunctionalType, true
}

// shouldUseSamConversion is shouldUseSamConversion.
func shouldUseSamConversion(h Host, c *Candidate, e ExprRef, candidateExpected sema.TypeId) bool {
	x := h.Session().Ctx
	switch k := h.ExprKind(e); k.Tag {
	case ExprCollectionLiteral:
		return false
	case ExprAnonymousFunction, ExprCallableReference:
		return true
	case ExprOther:
		if inner := k.Candidate; inner != nil {
			t := h.ResolvedType(e)
			for _, a := range inner.PostponedAtoms {
				if a.Kind == PostponedLambdaWithTypeVariableAsExpectedType {
					if et := a.ExpectedTypeOf(); et != 0 && x.TypeConstructor(et) == x.TypeConstructor(t) {
						return true
					}
				}
			}
		}
	}
	expressionType := h.ResolvedType(e)
	substituted := ts.SubstituteOrSelf(c.Substitutor(), x, candidateExpected)
	if c.System().IsSubtypeConstraintCompatible(expressionType, substituted) {
		return false
	}
	return x.AnySuperTypeConstructor(expressionType, x.IsSomeFunctionType)
}

// ResolveArgumentExpression is ArgumentCheckingProcessor.resolveArgumentExpression(atom).
func ResolveArgumentExpression(h Host, c *ArgumentContext, a *Atom) {
	switch a.Kind {
	case AtomWithPostponedChild:
		if a.Expr.Kind != AtomExprBody {
			panic("calls: postponed child atom of a non-expression")
		}
		e := a.Expr.Expr
		switch k := h.ExprKind(e); k.Tag {
		case ExprAnonymousFunction:
			preprocessLambdaArgument(h, c, a, k.AnonymousFunction)
		case ExprCallableReference:
			preprocessCallableReference(h, c, a, e)
		case ExprCollectionLiteral:
			// useArrayLiteralResolution(): collection literals are array literals (annotation
			// arguments) until the CollectionLiterals feature.
			a.SetPostponedSubAtom(leafAtom(AtomExpr{Kind: AtomExprBody, Expr: e}))
			ResolveArgumentExpression(h, c, a.SubAtom)
		default:
			panic(fmt.Sprintf("calls: unknown kind of atom with postponed child: %v", k.Tag))
		}
	case AtomSimpleLeaf, AtomWithCandidate:
		resolvePlainExpressionArgument(h, c, a, false)
	case AtomPostponed:
		panic("calls: unexpected type of atom: postponed")
	case AtomWithSingleChild:
		sub := a.SubAtom
		if a.Wrapper != nil {
			if sub != nil {
				ResolveArgumentExpression(h, c, sub)
			} else {
				resolvePlainExpressionArgument(h, c, a, false)
			}
			return
		}
		if a.Expr.Kind != AtomExprBody {
			panic("calls: single child atom of a non-expression")
		}
		e := a.Expr.Expr
		switch h.ExprKind(e).Tag {
		case ExprSafeCall:
			if sub == nil {
				checkApplicabilityForArgumentType(h, c, a, ts.Standard().Unit, inference.Position(inference.PosSimpleConstraintSystem))
			} else {
				resolvePlainExpressionArgument(h, c, sub, true)
			}
		case ExprBlock:
			if sub == nil {
				nc := *c
				nc.IsReceiver, nc.IsDispatch = false, false
				checkApplicabilityForArgumentType(h, &nc, a, h.ResolvedType(e), inference.Position(inference.PosSimpleConstraintSystem))
			} else {
				ResolveArgumentExpression(h, c, sub)
			}
		default:
			if sub == nil {
				resolvePlainExpressionArgument(h, c, a, false)
			} else {
				ResolveArgumentExpression(h, c, sub)
			}
		}
	}
}

func resolvePlainExpressionArgument(h Host, c *ArgumentContext, a *Atom, useNullableArgumentType bool) {
	if c.ExpectedType == 0 {
		return
	}
	resolvePlainArgumentType(h, c, a, a.ResolvedType(h), useNullableArgumentType)
}

func (c *ArgumentContext) argumentPosition(a *Atom) inference.ConstraintPosition {
	if c.HasReturnExpression {
		return inference.ConstraintPosition{Kind: inference.PosLambdaArgument, Element: elementOf(c.AnonymousFunctionIfReturnExpression),
			ReturnExpression: a.ElementRef(), HasReturnExpression: true}
	}
	return inference.ArgumentPosition(a.ElementRef())
}

// resolvePlainArgumentType is resolvePlainArgumentType.
func resolvePlainArgumentType(h Host, c *ArgumentContext, a *Atom, argumentType sema.TypeId, useNullableArgumentType bool) {
	var position inference.ConstraintPosition
	if c.IsReceiver {
		position = inference.ConstraintPosition{Kind: inference.PosReceiver, Element: a.ElementRef()}
	} else {
		position = c.argumentPosition(a)
	}
	x := h.Session().Ctx
	captured := prepareCapturedType(h, argumentType)
	forCheck := captured
	if useNullableArgumentType {
		forCheck = x.WithNullability(captured, true)
	}
	if expected := c.ExpectedType; expected != 0 && shouldRunConversion(h, c) {
		fromSimpleToCustom, forUnitCoercion := false, false
		var originalFunctionType sema.TypeId
		if after, original, ok := argumentTypeWithCustomConversion(h, expected, forCheck); ok {
			forCheck, originalFunctionType, fromSimpleToCustom = after, original, true
		}
		if after, original, ok := argumentTypeWithUnitConversion(h, c, expected, forCheck); ok {
			forCheck = after
			if originalFunctionType == 0 {
				originalFunctionType = original
			}
			forUnitCoercion = true
		}
		if (fromSimpleToCustom || forUnitCoercion) && a.Expr.Kind == AtomExprBody {
			c.Candidate.AddFunctionKindConversionOfArgument(a.Expr.Expr, FunctionConversionDescription{IsFromSimpleToCustom: fromSimpleToCustom,
				IsForUnitCoercion: forUnitCoercion, ExpectedType: expected, OriginalArgumentAsFunctionType: originalFunctionType})
		}
	}
	checkApplicabilityForArgumentType(h, c, a, forCheck, position)
}

func shouldRunConversion(h Host, c *ArgumentContext) bool {
	if c.HasReturnExpression {
		return !h.Session().Supports(ts.DoNotRunSuspendConversionForLambdaReturnStatements)
	}
	// Receivers too: `(::f).ext()` with `fun (suspend () -> Unit).ext()` (KT-46288).
	return true
}

// argumentTypeWithCustomConversion is argumentTypeWithCustomConversion (suspend conversion).
func argumentTypeWithCustomConversion(h Host, expected, argumentType sema.TypeId) (sema.TypeId, sema.TypeId, bool) {
	x := h.Session().Ctx
	kind, ok := x.FunctionTypeKind(expected)
	// supportsConversionFromSimpleFunctionType: only SuspendFunction among builtin kinds.
	if !ok || kind != sema.SuspendFunctionKind {
		return 0, 0, false
	}
	expectedFunctionType := customFunctionTypeToSimpleFunctionType(x, expected)
	if !x.IsSomeFunctionType(argumentType) && !x.AnySuperTypeConstructor(argumentType, x.IsSomeFunctionType) {
		return 0, 0, false
	}
	found, ok := x.FastCorrespondingSupertypes(ts.UnwrapLowerBound(argumentType), x.TypeConstructor(expectedFunctionType))
	if !ok || len(found) == 0 {
		return 0, 0, false
	}
	functionType := x.WithNullability(found[0], expectedFunctionType.IsMarkedNullable())
	args := functionType.TypeArguments()
	if len(args) == 0 {
		return 0, 0, false
	}
	params := make([]sema.TypeId, len(args)-1)
	for i := range params {
		params[i] = functionArgType(args[i])
	}
	return createFunctionType(kind, params, 0, functionArgType(args[len(args)-1]), nil, false), functionType, true
}

// argumentTypeWithUnitConversion is argumentTypeWithUnitConversion.
func argumentTypeWithUnitConversion(h Host, c *ArgumentContext, expected, argumentType sema.TypeId) (sema.TypeId, sema.TypeId, bool) {
	if !h.Session().Supports(ts.UnitConversionsOnArbitraryExpressions) {
		return 0, 0, false
	}
	x := h.Session().Ctx
	if _, ok := x.FunctionTypeKind(expected); !ok {
		return 0, 0, false
	}
	expectedClassLike := expected.LowerBoundIfFlexible()
	if expectedClassLike.Kind() != sema.KClass {
		return 0, 0, false
	}
	if c.cs().IsSubtypeConstraintCompatible(argumentType, expected) {
		return 0, 0, false
	}
	expectedReturn := functionReturnType(x, expectedClassLike)
	if !ts.IsUnit(expectedReturn.LowerBoundIfFlexible()) {
		return 0, 0, false
	}
	state := x.NewTypeCheckerState(false, false)
	found := ts.FindCorrespondingSupertypes(state, ts.UnwrapLowerBound(argumentType), x.TypeConstructor(expectedClassLike))
	if len(found) != 1 {
		return 0, 0, false
	}
	asFunction := found[0]
	if ts.IsUnit(functionReturnType(x, asFunction)) {
		return 0, 0, false
	}
	args := append([]sema.Projection(nil), asFunction.TypeArguments()...)
	args[len(args)-1] = sema.InvariantOf(expectedReturn)
	return ts.WithArguments(asFunction, args), asFunction, true
}

// checkApplicabilityForArgumentType is checkApplicabilityForArgumentType.
func checkApplicabilityForArgumentType(h Host, c *ArgumentContext, a *Atom, beforeCapturing sema.TypeId, position inference.ConstraintPosition) {
	expected := c.ExpectedType
	if expected == 0 {
		return
	}
	x := h.Session().Ctx
	argumentType := captureFromTypeParameterUpperBoundIfNeeded(h, beforeCapturing, expected)
	if c.IsReceiver && c.IsDispatch {
		if !ts.IsMarkedOrFlexiblyNullable(expected) && argumentType.IsMarkedNullable() {
			c.report(Diagnostic(DInapplicableWrongReceiver))
		}
		return
	}
	cs := c.cs()
	if cs.AddSubtypeConstraintIfCompatible(argumentType, expected, position) {
		return
	}
	if a.Expr.Kind == AtomExprBody {
		e := a.Expr.Expr
		if k := h.ExprKind(e); k.Tag == ExprSmartCast && !k.IsStable {
			if cs.AddSubtypeConstraintIfCompatible(k.SmartcastType, expected, position) {
				c.report(&ResolutionDiagnostic{Kind: DUnstableSmartCast, Expr: e, TargetType: expected,
					IsCastToNotNull: isTypeMismatchDueToNullability(h, argumentType, expected)})
				return
			}
		}
	}
	if !c.IsReceiver {
		c.report(subtypeError(h, c, a, argumentType, expected))
		return
	}
	if cs.AddSubtypeConstraintIfCompatible(argumentType, x.WithNullability(expected, true), position) {
		actual := argumentType
		if a.Expr.Kind == AtomExprBody {
			if k := h.ExprKind(a.Expr.Expr); k.Tag == ExprCheckedSafeCallSubject {
				actual = h.ResolvedType(k.Original)
			}
		}
		c.report(&ResolutionDiagnostic{Kind: DInapplicableUnsafeReceiver, ActualType: actual})
	} else {
		cs.AddSubtypeConstraint(argumentType, expected, position)
		c.report(Diagnostic(DInapplicableWrongReceiver))
	}
}

// subtypeError is subtypeError.
func subtypeError(h Host, c *ArgumentContext, a *Atom, argumentType, expected sema.TypeId) *ResolutionDiagnostic {
	if a.Expr.Kind == AtomExprBody {
		if k := h.ExprKind(a.Expr.Expr); k.Tag == ExprLiteral && k.IsNull && !ts.IsMarkedOrFlexiblyNullable(expected) {
			return &ResolutionDiagnostic{Kind: DNullForNotNullType, Argument: a, ExpectedType: expected}
		}
	}
	if argumentType.Kind() == sema.KError || expected.Kind() == sema.KError {
		return Diagnostic(DErrorTypeInArguments)
	}
	// Without type variables (also none inside captured or error types) the substitution is the
	// identity.
	preparedExpected, preparedActual := expected, argumentType
	cs := c.cs()
	if !hasNoUniqueParts(expected) || !hasNoUniqueParts(argumentType) {
		sub := cs.BuildCurrentSubstitutor()
		preparedExpected = ts.SubstituteOrSelf(sub, cs.Ctx(), expected)
		preparedActual = ts.SubstituteOrSelf(sub, cs.Ctx(), argumentType)
	}
	return &ResolutionDiagnostic{Kind: DArgumentTypeMismatch, ExpectedType: preparedExpected, ActualType: preparedActual, Argument: a,
		IsMismatchDueToNullability:          isTypeMismatchDueToNullability(h, argumentType, expected),
		AnonymousFunctionIfReturnExpression: c.AnonymousFunctionIfReturnExpression, HasAnonymousFunctionIfReturnExpression: c.HasReturnExpression,
		SystemHadContradiction: cs.HasContradiction()}
}

func preprocessCallableReference(h Host, c *ArgumentContext, a *Atom, e ExprRef) {
	lhs := resolveLhsAsType(h, e)
	p := NewResolvedCallableReference(h.Session(), e, c.ExpectedType, lhs, c.Candidate, c.AnonymousFunctionIfReturnExpression, c.HasReturnExpression)
	a.SetPostponedSubAtom(postponedAtom(AtomExpr{Kind: AtomExprBody, Expr: e}, p))
	c.Candidate.AddPostponedAtom(p)
}

func preprocessLambdaArgument(h Host, c *ArgumentContext, a *Atom, f *AnonymousFunction) {
	if createLambdaWithTypeVariableAsExpectedTypeAtomIfNeeded(h, c, a, f) {
		return
	}
	CreateResolvedLambdaAtom(h, c, a, f, false, 0)
}

// createLambdaWithTypeVariableAsExpectedTypeAtomIfNeeded is
// createLambdaWithTypeVariableAsExpectedTypeAtomIfNeeded.
func createLambdaWithTypeVariableAsExpectedTypeAtomIfNeeded(h Host, c *ArgumentContext, a *Atom, f *AnonymousFunction) bool {
	expected := c.ExpectedType
	if expected == 0 {
		return false
	}
	cs := c.cs()
	if !cs.IsTypeVariable(expected) {
		return false
	}
	l := h.Session().Ctx.LowerBoundIfFlexible(expected)
	if l.Kind() != sema.KTypeVariable {
		return false
	}
	vc, ok := cs.NotFixedTypeVariables().Get(l.TypeVar())
	if !ok {
		return false
	}
	for _, k := range vc.Constraints().Items {
		if k.Kind == inference.Equality && k.Position.From().Kind == inference.PosExplicitTypeParameter {
			if len(k.Type.TypeArguments()) == 0 {
				return false
			}
			break
		}
	}
	p := NewLambdaWithTypeVariableAsExpectedType(h.Session(), f, expected, c.Candidate, c.AnonymousFunctionIfReturnExpression, c.HasReturnExpression)
	c.Candidate.AddPostponedAtom(p)
	a.SetPostponedSubAtom(postponedAtom(AtomExpr{Kind: AtomExprBody, Expr: f.Expr}, p))
	return true
}

// CreateResolvedLambdaAtom is createResolvedLambdaAtom(atom, duringCompletion,
// returnTypeVariable); returnTypeVariable 0 for none.
func CreateResolvedLambdaAtom(h Host, c *ArgumentContext, a *Atom, f *AnonymousFunction, duringCompletion bool, returnTypeVariable sema.TypeVarId) *PostponedAtom {
	resolved := ExtractLambdaInfoFromFunctionType(h, c.ExpectedType, f, returnTypeVariable, duringCompletion, c.Candidate)
	if resolved == nil {
		resolved = extractLambdaInfo(h, c, f)
	}
	a.SetPostponedSubAtom(postponedAtom(AtomExpr{Kind: AtomExprBody, Expr: f.Expr}, resolved))
	c.Candidate.AddPostponedAtom(resolved)
	expected := c.ExpectedType
	if expected == 0 {
		return resolved
	}
	kind := sema.FunctionKind
	switch {
	case f.IsSuspend:
		kind = sema.SuspendFunctionKind
	case resolved.HasExpectedFunctionTypeKind:
		kind = resolved.ExpectedFunctionTypeKind.NonReflectKind()
	}
	lambdaType := createFunctionType(kind, resolved.ParameterTypes, resolved.ReceiverType, resolved.ReturnType(), resolved.ContextParameterTypes, false)
	var position inference.ConstraintPosition
	if c.HasReturnExpression {
		position = inference.ConstraintPosition{Kind: inference.PosLambdaArgument, Element: elementOf(c.AnonymousFunctionIfReturnExpression),
			ReturnExpression: elementOf(f.Expr), HasReturnExpression: true}
	} else {
		position = inference.ArgumentPosition(elementOf(f.Expr))
	}
	cs := c.cs()
	if duringCompletion {
		cs.AddSubtypeConstraint(lambdaType, expected, position)
	} else if !cs.AddSubtypeConstraintIfCompatible(lambdaType, expected, position) {
		c.report(&ResolutionDiagnostic{Kind: DArgumentTypeMismatch, ExpectedType: expected, ActualType: lambdaType, Argument: a,
			IsMismatchDueToNullability:          isTypeMismatchDueToNullability(h, lambdaType, expected),
			AnonymousFunctionIfReturnExpression: c.AnonymousFunctionIfReturnExpression, HasAnonymousFunctionIfReturnExpression: c.HasReturnExpression})
	}
	return resolved
}

// extractLambdaInfo is extractLambdaInfo(argument, sourceForFunctionExpression).
func extractLambdaInfo(h Host, c *ArgumentContext, f *AnonymousFunction) *PostponedAtom {
	typeVariable := inference.NewTypeVariableForLambdaReturnType(inference.TypeVariableNameForLambdaReturnType)
	tvType := sema.TypeVariableType(typeVariable, false)
	returnType := f.ReturnType
	if returnType == 0 {
		returnType = tvType
	}
	cs := c.cs()
	parameters := make([]sema.TypeId, len(f.ValueParameterTypes))
	for i, t := range f.ValueParameterTypes {
		if t != 0 {
			parameters[i] = t
			continue
		}
		// The parameters of a lambda passed to a dynamic call are dynamic.
		if isDynamicScopeCandidate(c.Candidate) {
			parameters[i] = memberscope.DynamicType()
			continue
		}
		v := inference.NewTypeVariable(inference.TypeVariableNamePrefixForLambdaParameterType+strconv.Itoa(i), 0, sema.TypeVarLambdaParameterType)
		cs.RegisterVariable(v)
		parameters[i] = sema.TypeVariableType(v, false)
	}
	var used sema.TypeVarId
	if returnType == tvType {
		cs.RegisterVariable(typeVariable)
		used = typeVariable
	}
	return NewResolvedLambda(h.Session(), f, c.ExpectedType, 0, false, f.ReceiverType, f.ContextParameterTypes, parameters, returnType, used, false,
		c.Candidate, f.Source, true)
}

// ExtractLambdaInfoFromFunctionType is extractLambdaInfoFromFunctionType (nil: the expected type
// is not a function type).
func ExtractLambdaInfoFromFunctionType(h Host, expectedType sema.TypeId, lambda *AnonymousFunction, returnTypeVariable sema.TypeVarId,
	allowCoercionToExtensionReceiver bool, containing *Candidate) *PostponedAtom {
	if expectedType == 0 {
		return nil
	}
	ss := h.Session()
	x := ss.Ctx
	expectedClassLike := x.FullyExpandedType(expectedType).LowerBoundIfFlexible()
	if expectedClassLike.Kind() != sema.KClass {
		return nil
	}
	expectedKind, ok := x.FunctionTypeKind(expectedClassLike)
	if !ok {
		return nil
	}
	actualKind := expectedKind
	if lambda.IsSuspend {
		actualKind = sema.SuspendFunctionKind
	} else if !lambda.IsLambda {
		actualKind = sema.FunctionKind
	}
	returnType := lambda.ReturnType
	if returnType == 0 {
		returnType = functionReturnType(x, expectedClassLike)
	}
	receiverType := lambda.ReceiverType
	contextNumber := len(lambda.ContextParameterTypes)
	if lambda.IsLambda {
		receiverType, _ = functionReceiverType(x, expectedClassLike)
		contextNumber = contextParameterNumber(expectedClassLike)
	}
	including := valueParameterTypesIncludingReceiver(x, expectedClassLike)
	isExtension := x.IsExtensionFunctionType(expectedClassLike)
	toDrop := contextNumber
	if receiverType != 0 && isExtension {
		toDrop++
	}
	var expectedParameters []sema.TypeId
	if toDrop < len(including) {
		expectedParameters = make([]sema.TypeId, len(including)-toDrop)
		for i, t := range including[toDrop:] {
			expectedParameters[i] = removeParameterNameAnnotation(t)
		}
	}
	coerce := false
	declared := lambda.ValueParameterTypes
	var parameters []sema.TypeId
	if lambda.IsLambda && !lambda.HasExplicitParameterList && len(expectedParameters) < 2 {
		parameters = expectedParameters
	} else {
		if allowCoercionToExtensionReceiver && lambda.IsLambda && isExtension && len(including) == len(declared) {
			// (pre-2.4: only when the first declared parameter type is the extension receiver type)
			if ss.Supports(ts.LexicographicVariableReadinessCalculation) || (len(declared) != 0 && declared[0] != 0 && declared[0] == including[0]) {
				coerce = true
			}
		}
		skipped := 0
		if coerce {
			skipped = 1
		}
		parameters = make([]sema.TypeId, len(declared)-skipped)
		for i, t := range declared[skipped:] {
			switch {
			case t != 0:
				parameters[i] = t
			case i < len(expectedParameters):
				parameters[i] = expectedParameters[i]
			default:
				// ConeCannotInferValueParameterType(parameter, "Lambda or anonymous function has
				// more parameters than expected").
				var name sema.Name
				if j := i + skipped; j < len(lambda.ValueParameterNames) {
					name = lambda.ValueParameterNames[j]
				}
				parameters[i] = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrCannotInferValueParameterType, Name: name})
			}
		}
	}
	var contextParameters []sema.TypeId
	if contextNumber != 0 {
		if lambda.IsLambda {
			contextParameters = including[:contextNumber]
		} else {
			contextParameters = lambda.ContextParameterTypes
		}
	}
	return NewResolvedLambda(ss, lambda, expectedClassLike, actualKind, true, receiverType, contextParameters, parameters, returnType,
		returnTypeVariable, coerce, containing, lambda.Source, true)
}

// checkLambdaAgainstTypeVariableContradiction is CheckLambdaAgainstTypeVariableContradiction.
func checkLambdaAgainstTypeVariableContradiction(h Host, c *Candidate, sink *CheckerSink) bool {
	if !h.Session().Supports(ts.CheckLambdaAgainstTypeVariableContradictionInResolution) || c.System().HasContradiction() {
		return true
	}
	x := h.Session().Ctx
	for _, a := range append([]*PostponedAtom(nil), c.PostponedAtoms...) {
		if a.Kind != PostponedLambdaWithTypeVariableAsExpectedType {
			continue
		}
		expected := a.ExpectedTypeOf()
		if expected == 0 {
			panic("calls: lambda with type variable has no expected type")
		}
		hasFunctionTypeConstraint := false
		if l := x.LowerBoundIfFlexible(expected); l.Kind() == sema.KTypeVariable {
			if vc, ok := c.System().NotFixedTypeVariables().Get(l.TypeVar()); ok {
				for _, k := range vc.Constraints().Items {
					if x.IsSomeFunctionType(k.Type) {
						hasFunctionTypeConstraint = true
						break
					}
				}
			}
		}
		if hasFunctionTypeConstraint {
			continue
		}
		lambdaType := sema.ClassType(sema.StandardClassIDs().Function, []sema.Projection{sema.InvariantOf(ts.Standard().Nothing)}, false)
		if !c.System().IsSubtypeConstraintCompatible(lambdaType, expected) {
			atom := leafAtom(AtomExpr{Kind: AtomExprBody, Expr: a.AnonymousFunction.Expr})
			sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DArgumentTypeMismatch, ExpectedType: expected, ActualType: lambdaType, Argument: atom})
		}
	}
	return true
}

// allPlainArguments: every argument of info is a plain resolved expression (no lambda, callable
// reference, nested call to complete or wrapper), so checking a candidate's arguments touches
// nothing but the candidate.
func allPlainArguments(info *CallInfo) bool {
	for _, a := range info.ArgumentAtoms {
		if a.Kind != AtomSimpleLeaf || a.Wrapper != nil || a.Expr.Kind != AtomExprBody {
			return false
		}
	}
	return true
}

// certainArgumentMismatch: an argument of c certainly does not fit its parameter, so
// CheckArguments would make c inapplicable (an argument type mismatch). Only the plainest case
// is decided: a plain argument expression (not a smart cast) of a class type, a non-vararg
// parameter of a class type that no conversion applies to (no function or SAM type, not Any or
// NonError; the argument not Nothing), and no supertype of the argument (all class types) has
// the parameter's class (type arguments do not matter then). Anything else is left to
// CheckArguments.
func certainArgumentMismatch(h Host, c *Candidate) bool {
	if start, ok := mismatchTime.Start(); ok {
		defer mismatchTime.Stop(start)
	}
	if c.ExpectedContextParameterCountForInvoke > 0 || c.CallInfo.Name == sema.KnownInvoke {
		return false
	}
	sig := c.Signature()
	if sig == nil {
		return false
	}
	ss := h.Session()
	x := ss.Ctx
	for _, ap := range c.ArgumentMapping() {
		a := ap.Argument
		if a.Kind != AtomSimpleLeaf || a.Wrapper != nil || a.Expr.Kind != AtomExprBody {
			continue
		}
		p := ap.Param.Get(sig)
		if p.VarargElement != 0 {
			continue
		}
		// A type fits a flexible parameter iff it fits its upper bound; a flexible argument fits
		// iff its lower bound does (raw types aside).
		expected := x.FullyExpandedType(p.Type)
		if expected.Kind() == sema.KFlexible && !ts.IsRaw(expected) {
			expected = x.FullyExpandedType(x.UpperBoundIfFlexible(expected))
		}
		// Any and NonError accept arguments by a special rule of the subtype checker, not by a
		// supertype of their class (isSubtypeOfForSingleClassifierType).
		if expected.Kind() != sema.KClass || x.IsSomeFunctionType(expected) || expected.ClassId() == sema.StandardClassIDs().Any ||
			expected.ClassId() == sema.StandardClassIDs().NonError {
			continue
		}
		supers, ok := c.CallInfo.fastRejects.supertypeClasses(x, a.ResolvedType(h))
		if !ok || slices.Contains(supers, expected.ClassId()) {
			continue
		}
		if h.ExprKind(a.Expr.Expr).Tag == ExprSmartCast {
			continue
		}
		if _, sam := ss.Scopes.SamInfoForPossibleSamType(expected); sam {
			continue
		}
		return true
	}
	return false
}

// fastRejects are the candidates of a resolution rejected by certainArgumentMismatch, with the
// state to check them in full later.
//
// A candidate is rejected before its fresh type variables, constraint system and receiver
// checks: CheckArguments would make it inapplicable, and the stages before can only stop it with
// another failure below ResolvedLowPriority (UnsafeCall, a wrong receiver). A resolution that
// succeeds takes the same decisions without them: the tower and the collector only compare
// against ResolvedLowPriority and higher thresholds, and drop failing candidates once one
// succeeds. A resolution that fails needs the exact applicability of every candidate
// (the diagnostics): checkInFull runs the skipped stages then.
type fastRejects struct {
	candidates []rejectedCandidate
	// done: the tower run is over, no more candidates are rejected.
	done bool
	// supers are the classes of the supertypes of the arguments' types (ok false: not decided,
	// see supertypeClasses), computed once per resolution (every candidate checks the same
	// arguments).
	supers []argumentSupertypes
}

// checksArgumentsAfterSubstitutor: the resolution sequence of kind checks the arguments after
// CreateFreshTypeVariableSubstitutor (where the pre-check runs).
func checksArgumentsAfterSubstitutor(kind CallKind) bool {
	return kind == KindFunction || kind == KindDelegatingConstructorCall
}

type argumentSupertypes struct {
	t       sema.TypeId
	classes []sema.ClassId
	ok      bool
}

// supertypeClasses are the classes of t and of all its supertypes, or false when t is not a
// class type (after expansion and the lower bound of a non-raw flexible type), is a function
// type or Nothing, or has a supertype that is not a class type (a decision is left to
// CheckArguments then).
func (r *fastRejects) supertypeClasses(x ts.Context, t sema.TypeId) ([]sema.ClassId, bool) {
	for _, s := range r.supers {
		if s.t == t {
			return s.classes, s.ok
		}
	}
	e := argumentSupertypes{t: t}
	argument := x.FullyExpandedType(t)
	if argument.Kind() == sema.KFlexible && !ts.IsRaw(argument) {
		argument = x.FullyExpandedType(x.LowerBoundIfFlexible(argument))
	}
	if argument.Kind() == sema.KClass && !x.IsSomeFunctionType(argument) && argument.ClassId() != sema.StandardClassIDs().Nothing {
		// The superclasses of the argument's class, from the class hierarchy cache (Wave 2
		// W3b: the walk below once per resolution).
		e.classes, e.ok = ts.Superclasses(x, argument.ClassId())
		if VerifyHierarchy {
			classes, ok := walkedSuperclasses(x, argument)
			// Undecided by the index (a supertype without class info) only leaves the
			// candidate to CheckArguments; a decided answer must be the walk's.
			if e.ok && (!ok || !sameClassSet(classes, e.classes)) {
				panic(fmt.Sprintf("calls: superclasses of %v: walked %v %v, indexed %v %v", sema.RenderType(argument), classes, ok, e.classes, e.ok))
			}
		}
	}
	r.supers = append(r.supers, e)
	return e.classes, e.ok
}

// walkedSuperclasses are the classes of the supertypes of argument by a supertype walk (what
// ts.Superclasses must equal; KESTREL_VERIFY_HIERARCHY).
func walkedSuperclasses(x ts.Context, argument sema.TypeId) ([]sema.ClassId, bool) {
	var classes []sema.ClassId
	ok := true
	x.AnySuperTypeConstructor(argument, func(s sema.TypeId) bool {
		s = x.FullyExpandedType(s)
		if s.Kind() != sema.KClass || x.IsSomeFunctionType(s) {
			ok = false
			return true
		}
		if !slices.Contains(classes, s.ClassId()) {
			classes = append(classes, s.ClassId())
		}
		return false
	})
	return classes, ok
}

func sameClassSet(a, b []sema.ClassId) bool {
	for _, c := range a {
		if !slices.Contains(b, c) {
			return false
		}
	}
	for _, c := range b {
		if !slices.Contains(a, c) {
			return false
		}
	}
	return true
}

type rejectedCandidate struct {
	c           *Candidate
	diagnostics int
	lowest      inference.CandidateApplicability
}

// reject makes c inapplicable without running its stages from CreateFreshTypeVariableSubstitutor
// on (that stage is not counted as passed).
func (r *fastRejects) reject(c *Candidate, sink *CheckerSink) {
	r.candidates = append(r.candidates, rejectedCandidate{c, len(c.diagnostics), c.lowestApplicability})
	sink.YieldDiagnostic(Diagnostic(DInapplicableCandidate))
}

// checkInFull runs the skipped stages of the rejected candidates as ProcessCandidate would have
// (each fails: inapplicable at CheckArguments, or at a receiver stage before), then sets the collector's
// applicability to what a full run gives. Only for a resolution without a success: its collector
// then holds every consumed candidate and the best applicability among them.
func (r *fastRejects) checkInFull(h Host, collector *CandidateCollector) {
	changed := false
	for _, x := range r.candidates {
		c := x.c
		clear(c.diagnostics[x.diagnostics:])
		c.diagnostics, c.lowestApplicability = c.diagnostics[:x.diagnostics], x.lowest
		a := ProcessCandidate(h, c, true, false)
		// CheckArguments makes the candidate inapplicable; a receiver stage before may stop it with
		// another failure (UnsafeCall, a wrong receiver), never with an applicability the tower
		// stops at (ResolvedWithError and above).
		if a >= inference.ResolvedLowPriority {
			panic(fmt.Sprintf("calls: the argument pre-check rejected a candidate of %v whose arguments check gives %v", c.CallInfo.Name, a))
		}
		changed = changed || a != inference.Inapplicable
	}
	if changed && collector.CurrentApplicability < inference.ResolvedLowPriority {
		best := inference.Hidden
		for _, c := range collector.BestCandidates() {
			best = max(best, c.LowestApplicability())
		}
		collector.CurrentApplicability = best
	}
}
