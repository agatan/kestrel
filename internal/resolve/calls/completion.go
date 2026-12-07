package calls

// Call completion: a port of FirCallCompleter.kt, PostponedArgumentsAnalyzer.kt,
// CompletionModeCalculator.kt, the call-tree part of ConstraintSystemCompleter.kt
// (getOrderedNotAnalyzedPostponedArguments, findStatementOfFirstAtomWithVariable, candidate
// traversal of CandidateTraversal.kt), via crates/kestrel_resolve/src/calls/completion/mod.rs.
//
// Boundary with body resolution: lambda bodies are analyzed by body resolution through
// Host.AnalyzeLambda (LambdaAnalyzer.analyzeAndGetLambdaReturnArguments). The results writer does
// not mutate a tree: CompleteCall returns the CompletionWrites for the call and every nested
// call / lambda / callable reference of its tree, in the order
// FirCallCompletionResultsWriterTransformer visits them. Not supported yet: collection literal
// and context-sensitive resolution atoms, eager lambda analysis.

import (
	"strconv"
	"sync"

	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// InferenceSession is the FirInferenceSession of the current context (nil is DEFAULT).
type InferenceSession struct {
	PCLA     *PclaSession
	Delegate *DelegateSession
}

// InvokeReceiverRequest is the request of Host.BuildInvokeReceiver.
type InvokeReceiverRequest struct {
	// Candidate of the receiver variable (f of f()).
	Candidate *Candidate
	// OriginalExplicitReceiver of the original call when the variable is accessed on it (x.f()).
	OriginalExplicitReceiver *ExplicitReceiver
	CallSite                 CallSite
}

// LambdaAnalysisRequest is the request of Host.AnalyzeLambda (analyzeAndGetLambdaReturnArguments).
type LambdaAnalysisRequest struct {
	Lambda *AnonymousFunction
	// ExpectedType is lambda.matchingParameterFunctionType (0: none).
	ExpectedType sema.TypeId
	// ReceiverType of the lambda (already approximated; 0 when the first parameter is coerced to
	// the receiver or there is none).
	ReceiverType      sema.TypeId
	ContextParameters []sema.TypeId
	// Parameters are the value parameter types to assign to the declared parameters, in order
	// (the receiver type first when coerceFirstParameterToExtensionReceiver), approximated.
	Parameters []sema.TypeId
	// NeedItParameter: an implicit `it` parameter of Parameters[0] must be created.
	NeedItParameter bool
	// ExpectedReturnType is expectedReturnTypeRef when proper (0: none).
	ExpectedReturnType sema.TypeId
	Candidate          *Candidate
	// PCLASession to install as inferenceSession while the body is resolved (nil: none).
	PCLASession *PclaSession
}

// LambdaAnalysisResult is the result of Host.AnalyzeLambda.
type LambdaAnalysisResult struct {
	// ReturnExpressions are returnExpressionsOfAnonymousFunction(lambda) (in body order).
	ReturnExpressions []ExprRef
	// LastExpression is lambda.lastStatement() when it is an expression.
	LastExpression    ExprRef
	HasLastExpression bool
}

// CompletionResult is the result of FirCallCompleter.completeCall(call, resolutionMode).
type CompletionResult struct {
	Mode inference.CompletionMode
	// ResultType is call.resultType after completion (the initial type for partial completion).
	ResultType sema.TypeId
	// Writes of the completion results writer (FULL mode only).
	Writes []CompletionWrite
}

// CannotInferReceiverParameterType is the reason of the error type of a lambda receiver that was
// still a type variable when the lambda was analyzed (ConeCannotInferReceiverParameterType).
const CannotInferReceiverParameterType = "Cannot infer receiver parameter type"

// Synthetic call names (SyntheticCallableId).
const (
	CheckNotNullCallName = "CHECK_NOT_NULL_CALL"
	ElvisCallName        = "ELVIS_CALL"
)

func isFakeFunction(s sema.CallableSymbol) bool {
	o := s.Data().Origin
	return o.Kind == sema.OriginSynthetic && o.Synthetic == sema.SynFakeFunction
}

// InitialTypeOfCandidate is typeFromCallee / initialTypeOfCandidate: the return type of the
// candidate with fresh type variables substituted.
func InitialTypeOfCandidate(h Host, c *Candidate) sema.TypeId {
	x := h.Session().Ctx
	var t sema.TypeId
	switch s := c.Symbol(); s.Kind {
	case SymbolCallable:
		if c.ResultingTypeForCallableReference() != 0 {
			return c.ResultingTypeForCallableReference()
		}
		t = h.ReturnType(s.Callable)
	case SymbolClass:
		t = buildResolvedQualifierForClass(h, s.Class, sema.SourceNone, 0, false, nil).ResolvedType
	case SymbolErrorFunction, SymbolErrorProperty:
		if c.ErrorSymbolType() == 0 {
			panic("calls: error candidates are made by createErrorCandidate")
		}
		return c.ErrorSymbolType()
	default:
		return x.CreateErrorType("error candidate", 0)
	}
	if !c.SubstitutorInitialized() {
		return t
	}
	// initialTypeOfCandidate: variables fixed already (e.g. by the analysis of overloads by lambda
	// return type) are substituted.
	t = ts.SubstituteOrSelf(c.Substitutor(), x, t)
	s := c.System()
	if s.NotFixedTypeVariables().Len() == len(s.AllTypeVariables()) {
		return t
	}
	return ts.SubstituteOrSelf(s.BuildCurrentSubstitutor(), x, t)
}

// CompleteCall is FirCallCompleter.completeCall(call, resolutionMode): call is the expression
// being completed (an implicit invoke receiver access shares its candidate's call site with the
// invoke call).
func CompleteCall(h Host, call ExprRef, c *Candidate, mode *Mode) CompletionResult {
	initial := InitialTypeOfCandidate(h, c)
	addConstraintFromExpectedType(h, c, initial, mode)
	m := ComputeCompletionMode(h, c, mode, initial)
	is := h.InferenceSession()
	if m == inference.CompletionFull && is != nil {
		// customCompletionModeInsteadOfFull
		switch {
		case is.PCLA != nil && c.UsedOuterCS():
			m = inference.CompletionPCLAPostponedCall
		case is.Delegate != nil:
			if cm, ok := is.Delegate.CustomCompletionMode(c); ok {
				m = cm
			}
		}
	}
	RunCompletionForCall(h, c, m, initial)
	if m == inference.CompletionFull {
		// buildAbstractResultingSubstitutor(typeContext): variables still not fixed (those of the
		// parameters of a lambda without a function type expected) become error types.
		s := c.System()
		var sub ts.Substitutor
		if a := inference.BuildAbstractResultingSubstitutor(h.Session().Ctx, s.CurrentStorage(), true); a != nil {
			sub = a
		} else {
			sub = s.BuildCurrentSubstitutor()
		}
		w := newResultsWriter(sub)
		w.writeCall(h, c, c.CallInfo.CallSite.Expr)
		return CompletionResult{Mode: m, ResultType: w.finalTypeOfCall(h, c, initial), Writes: w.writes}
	}
	// processPartiallyResolvedCall: the type with the current substitutor.
	result := initial
	switch {
	case is != nil && is.Delegate != nil:
		is.Delegate.ProcessPartiallyResolvedCall(call, c)
	case is != nil && is.PCLA != nil:
		var bindings []inference.VarType
		if mode.Kind == ModeReceiverResolution {
			if b, ok := is.PCLA.SemiFixCurrentResultIfTypeVariableAndReturnBinding(initial, c.System(), false); ok {
				bindings = append(bindings, b)
			}
		}
		result = ts.SubstituteOrSelf(c.System().BuildCurrentSubstitutorWith(bindings), h.Session().Ctx, initial)
		is.PCLA.ProcessPartiallyResolvedCall(call, c, mode, m)
	}
	return CompletionResult{Mode: m, ResultType: result}
}

// addConstraintFromExpectedType is addConstraintFromExpectedType.
func addConstraintFromExpectedType(h Host, c *Candidate, initial sema.TypeId, mode *Mode) {
	if mode.Kind != ModeWithExpected || mode.ArrayLiteralPosition == AnnotationArgumentPosition {
		return
	}
	x := h.Session().Ctx
	expected := x.FullyExpandedType(mode.Type)
	position := inference.Position(inference.PosExpectedType)
	s := c.System()
	// Only add equality constraint in independent contexts (forceFullCompletion) for K1
	// compatibility.
	switch {
	case mode.ForceFullCompletion_ && isSyntheticFunctionCallThatShouldUseEqualityConstraint(h, c, s, expected):
		s.AddEqualityConstraintIfCompatible(initial, expected, position)
		c.WasExpectedTypeAddedAsEqualityForSyntheticCall = true
	case mode.FromCast:
		if isFunctionForExpectTypeFromCastFeature(c) {
			s.AddSubtypeConstraint(initial, expected, position)
		}
	case ts.IsUnit(expected.UpperBoundIfFlexible().LowerBoundIfFlexible()) && mode.LastStatementInBlock:
		if s.NotFixedTypeVariables().Len() == 0 {
			return
		}
		if ts.IsUnit(expected) {
			s.AddEqualityConstraintIfCompatible(initial, expected, position)
		} else {
			s.AddSubtypeConstraintIfCompatible(initial, expected, position)
		}
	default:
		s.AddSubtypeConstraintIfCompatible(initial, expected, position)
	}
}

// isSyntheticFunctionCallThatShouldUseEqualityConstraint is
// isSyntheticFunctionCallThatShouldUseEqualityConstraint. EqualityConstraintForOperatorsUnderAssignments
// (2.3) is assumed: the check of isInsideAssignmentRhs is not needed.
func isSyntheticFunctionCallThatShouldUseEqualityConstraint(h Host, c *Candidate, s *inference.System, expected sema.TypeId) bool {
	sym := c.Symbol()
	if sym.Kind != SymbolCallable {
		return false
	}
	f := sym.Callable
	// isUnitOrAnyWithArbitraryNullability
	unitOrAny := false
	if expected.Kind() != sema.KDynamic {
		if u := expected.UpperBoundIfFlexible(); u.Kind() == sema.KClass {
			ids := sema.StandardClassIDs()
			unitOrAny = u.ClassId() == ids.Unit || u.ClassId() == ids.Any
		}
	}
	if !isFakeFunction(f) || unitOrAny {
		return false
	}
	// No equality constraint to a nullable type for a `!!` call.
	if f.Name().String() == CheckNotNullCallName && h.Session().Ctx.CanBeNull(expected, false) {
		return false
	}
	// An elvis anywhere in the expression: the equality constraint might influence the inferred
	// type of its right-hand side.
	for _, v := range s.AllTypeVariables() {
		if p := v.Data().OriginalTypeParameter; p != 0 {
			if o, ok := p.Data().Owner.Get(); ok && o.Kind == sema.OwnerCallable && isFakeFunction(o.Callable) && o.Callable.Name().String() == ElvisCallName {
				return false
			}
		}
	}
	return true
}

// isFunctionForExpectTypeFromCastFeature is isFunctionForExpectTypeFromCastFeature.
func isFunctionForExpectTypeFromCastFeature(c *Candidate) bool {
	if c.TypeArgumentMapping.IsMapped {
		return false
	}
	s := c.Symbol()
	if s.Kind != SymbolCallable {
		return false
	}
	d := s.Callable.Data()
	if len(d.TypeParameters) != 1 {
		return false
	}
	p := d.TypeParameters[0]
	rt, ok := d.ReturnType.Get()
	if !ok {
		return false
	}
	u := rt.LowerBoundIfFlexible()
	if u.Kind() == sema.KDefinitelyNotNull {
		u = u.Data().Original()
	}
	if u.Kind() != sema.KTypeParameter || u.Value().Param != p {
		return false
	}
	mentions := func(t sema.TypeId) bool {
		return ts.Contains(t, func(x sema.TypeId) bool { return x.Kind() == sema.KTypeParameter && x.Value().Param == p })
	}
	sig := signatureOf(s.Callable)
	for _, v := range sig.ValueParameters {
		if mentions(v.Type) {
			return false
		}
	}
	return sig.Receiver == 0 || !mentions(sig.Receiver)
}

// ComputeCompletionMode is Candidate.computeCompletionMode(components, resolutionMode,
// currentReturnType).
func ComputeCompletionMode(h Host, c *Candidate, mode *Mode, currentReturnType sema.TypeId) inference.CompletionMode {
	if mode.ForceFullCompletion() {
		return inference.CompletionFull
	}
	if c.CallInfo.IsNonTrivialCollectionLiteralCall() {
		panic("calls: should not run completion for collection literal")
	}
	if c.System().IsProperType(currentReturnType) {
		return inference.CompletionFull
	}
	return calculatorForNestedCall(h, c, currentReturnType)
}

type fixationDirection uint8

const (
	directionToSubtype fixationDirection = iota
	directionEquality
)

type variance3 uint8

const (
	var3In variance3 = iota
	var3Out
	var3Inv
)

type varDirection struct {
	v sema.TypeVarId
	d fixationDirection
}

// calculatorForNestedCall is CalculatorForNestedCall.
func calculatorForNestedCall(h Host, c *Candidate, returnType sema.TypeId) inference.CompletionMode {
	cs := c.System()
	x := cs.Ctx()
	notFixed := cs.NotFixedTypeVariables()
	varOf := func(t sema.TypeId) (sema.TypeVarId, bool) {
		tc := x.TypeConstructor(t)
		if tc.Kind == ts.TCTypeVariable && notFixed.Has(tc.Var) {
			return tc.Var, true
		}
		return 0, false
	}
	var directions []varDirection
	var queued []sema.TypeVarId
	types := []sema.TypeId{returnType}
	for len(types) != 0 {
		t := types[0]
		types = types[1:]
		if !ts.Contains(t, func(y sema.TypeId) bool { _, ok := varOf(y); return ok }) {
			continue
		}
		var found []varDirection
		found = collectRequiredDirections(x, t, var3Out, varOf, found)
		for _, f := range found {
			seen := false
			for i := range directions {
				if directions[i].v == f.v {
					seen = true
					if directions[i].d != directionEquality && directions[i].d != f.d {
						directions[i].d = directionEquality
					}
					break
				}
			}
			if !seen {
				directions = append(directions, f)
			}
			if !containsVar(queued, f.v) {
				vc, _ := notFixed.Get(f.v)
				for _, k := range vc.Constraints().Items {
					types = append(types, k.Type)
				}
				queued = append(queued, f.v)
			}
		}
	}
	postponed := OrderedNotAnalyzedPostponedArguments(c)
	for _, d := range directions {
		if !hasProperConstraint(cs, d.v, d.d, postponed) {
			return inference.CompletionPartial
		}
	}
	return inference.CompletionFull
}

func containsVar(vs []sema.TypeVarId, v sema.TypeVarId) bool {
	for _, x := range vs {
		if x == v {
			return true
		}
	}
	return false
}

func collectRequiredDirections(x ts.Context, t sema.TypeId, outer variance3, varOf func(sema.TypeId) (sema.TypeVarId, bool), out []varDirection) []varDirection {
	unwrapped := x.LowerBoundIfFlexible(t)
	n := x.ArgumentsCount(unwrapped)
	tc := x.TypeConstructor(unwrapped)
	if n > 0 && unwrapped.Kind() != sema.KError && n == x.ParametersCount(tc) {
		for i := range n {
			a := x.GetArgument(unwrapped, i)
			at, ok := a.TypeOrNone()
			if !ok {
				continue
			}
			declared := x.GetParameter(tc, i).Variance()
			useSite, ok := a.Variance()
			if !ok {
				useSite = sema.Invariant
			}
			effective := var3Inv
			if v, ok := ts.EffectiveVariance(declared, useSite); ok {
				switch v {
				case sema.In:
					effective = var3In
				case sema.Out:
					effective = var3Out
				}
			}
			composite := var3Inv
			switch outer {
			case var3Out:
				composite = effective
			case var3In:
				switch effective {
				case var3In:
					composite = var3Out
				case var3Out:
					composite = var3In
				}
			}
			out = collectRequiredDirections(x, at, composite, varOf, out)
		}
	} else if v, ok := varOf(t); ok {
		d := directionEquality
		if outer == var3Out {
			d = directionToSubtype
		}
		e := varDirection{v, d}
		for _, o := range out {
			if o == e {
				return out
			}
		}
		out = append(out, e)
	}
	return out
}

func hasProperConstraint(cs *inference.System, v sema.TypeVarId, d fixationDirection, postponed []*PostponedAtom) bool {
	x := cs.Ctx()
	vc, ok := cs.NotFixedTypeVariables().Get(v)
	if !ok {
		return true
	}
	ilt, proper, nonNothing := false, false, false
	defaultType := sema.TypeVariableType(v, false)
	for _, k := range vc.Constraints().Items {
		required := k.Kind == inference.Equality
		if d == directionToSubtype {
			required = required || k.Kind == inference.Lower
		}
		if !required || !cs.IsProperType(k.Type) {
			continue
		}
		switch {
		case x.IsIntegerLiteralTypeConstructor(x.TypeConstructor(k.Type)):
			ilt = true
		case inference.IsSuitableResultedType(x, k.Type):
			proper, nonNothing = true, true
		default:
			lowerFromPostponed := false
			if k.Kind == inference.Lower {
				for _, a := range postponed {
					if e := a.ExpectedTypeOf(); e != 0 && ts.Contains(e, func(y sema.TypeId) bool { return y == defaultType }) {
						lowerFromPostponed = true
						break
					}
				}
			}
			if !lowerFromPostponed {
				proper = true
			}
		}
	}
	return proper && (!ilt || nonNothing)
}

// ----------------------------------------------------------------------------- traversal

type traversal struct {
	visitedAtoms     []*Atom
	visitedPostponed []*PostponedAtom
	onCandidate      func(*Candidate)
	onPostponed      func(*PostponedAtom)
}

// processCandidatesAndPostponedAtoms is processCandidatesAndPostponedAtoms from a top-level
// candidate.
func processCandidatesAndPostponedAtoms(c *Candidate, onCandidate func(*Candidate), onPostponed func(*PostponedAtom)) {
	t := traversals.Get().(*traversal)
	t.onCandidate, t.onPostponed = onCandidate, onPostponed
	t.candidate(c)
	clear(t.visitedAtoms)
	clear(t.visitedPostponed)
	*t = traversal{visitedAtoms: t.visitedAtoms[:0], visitedPostponed: t.visitedPostponed[:0]}
	traversals.Put(t)
}

// traversals are released traversals with their visited lists: a traversal runs for every
// completion step of a call and escaped to the heap each time (its methods store into it); a
// callback that starts another traversal takes another one.
var traversals = sync.Pool{New: func() any { return &traversal{} }}

func (t *traversal) candidate(c *Candidate) {
	if t.onCandidate != nil {
		t.onCandidate(c)
	}
	if !c.ArgumentMappingInitialized() {
		return
	}
	for _, a := range c.Arguments() {
		t.atom(a)
	}
	for _, a := range c.PostponedPCLACalls() {
		t.atom(a)
	}
}

func (t *traversal) postponed(p *PostponedAtom) {
	for _, v := range t.visitedPostponed {
		if v == p {
			return
		}
	}
	t.visitedPostponed = append(t.visitedPostponed, p)
	if t.onPostponed != nil {
		t.onPostponed(p)
	}
	switch p.Kind {
	case PostponedResolvedLambda:
		if p.Analyzed {
			for _, r := range p.ReturnStatements {
				t.atom(r)
			}
		}
	case PostponedLambdaWithTypeVariableAsExpectedType:
		if p.SubAtom != nil {
			t.postponed(p.SubAtom)
		}
	case PostponedResolvedCallableReference:
		if r := p.ResultingReference; r != nil && r.Kind == RefWithCandidate {
			t.candidate(r.Candidate)
		}
	}
}

func (t *traversal) atom(a *Atom) {
	for _, v := range t.visitedAtoms {
		if v == a {
			return
		}
	}
	t.visitedAtoms = append(t.visitedAtoms, a)
	switch a.Kind {
	case AtomPostponed:
		t.postponed(a.Postponed)
	case AtomWithCandidate:
		t.candidate(a.Candidate)
	case AtomWithSingleChild, AtomWithPostponedChild:
		if a.SubAtom != nil {
			t.atom(a.SubAtom)
		}
	}
}

// OrderedNotAnalyzedPostponedArguments is getOrderedNotAnalyzedPostponedArguments(candidate).
func OrderedNotAnalyzedPostponedArguments(c *Candidate) []*PostponedAtom {
	var result []*PostponedAtom
	processCandidatesAndPostponedAtoms(c, nil, func(p *PostponedAtom) {
		if !p.Analyzed {
			result = append(result, p)
		}
	})
	return result
}

// ----------------------------------------------------------------------------- completion host

// callCompletionHost is the PostponedAtomAnalyzer + call tree view the completer works on.
type callCompletionHost struct {
	h Host
	// roots are the top-level atoms (one call, or the calls of a delegate inference session).
	roots []*Candidate
}

// withInstalledSystem installs the system the completer works on into the candidate while
// analysis code that accesses candidate.System() runs.
func withInstalledSystem(c *Candidate, s *inference.System, f func()) {
	previous := c.system
	c.system = s
	f()
	c.system = previous
}

func (ch *callCompletionHost) OrderedNotAnalyzedPostponedArguments() []inference.PostponedAtom {
	var out []inference.PostponedAtom
	for _, r := range ch.roots {
		for _, p := range OrderedNotAnalyzedPostponedArguments(r) {
			out = append(out, p.Marker())
		}
	}
	return out
}

func (ch *callCompletionHost) OrderedTypeVariables() []sema.TypeVarId {
	var result []sema.TypeVarId
	for _, root := range ch.roots {
		processCandidatesAndPostponedAtoms(root, func(c *Candidate) { result = append(result, c.FreshVariables()...) }, func(p *PostponedAtom) {
			if p.Kind == PostponedResolvedLambda {
				if v := p.TypeVariableForLambdaReturnType(); v != 0 {
					result = append(result, v)
				}
			} else {
				result = append(result, p.registeredTypeVariables...)
			}
		})
	}
	return result
}

func (ch *callCompletionHost) FindStatementOfFirstAtomWithVariable(v sema.TypeVarId) (inference.ElementRef, bool) {
	var result inference.ElementRef
	found := false
	for _, root := range ch.roots {
		processCandidatesAndPostponedAtoms(root, func(c *Candidate) {
			if !found && containsVar(c.FreshVariables(), v) {
				result, found = elementOf(c.CallInfo.CallSite.Expr), true
			}
		}, func(p *PostponedAtom) {
			if !found && p.Kind == PostponedResolvedLambda && p.TypeVariableForLambdaReturnType() == v {
				result, found = elementOf(p.AnonymousFunction.Expr), true
			}
		})
	}
	return result, found
}

func (ch *callCompletionHost) FirstTopLevelAtomExpression() (inference.ElementRef, bool) {
	if len(ch.roots) == 0 {
		return noElement, false
	}
	return elementOf(ch.roots[0].CallInfo.CallSite.Expr), true
}

func (ch *callCompletionHost) Analyze(s *inference.System, atom inference.PostponedAtom, withPCLASession bool) {
	c, a := findAtom(ch.roots, atomOfMarker(atom))
	withInstalledSystem(c, s, func() { analyzePostponed(ch.h, c, a, withPCLASession) })
}

func (ch *callCompletionHost) AnalyzeContextSensitiveAlternative(*inference.System, inference.PostponedAtom) {
	panic("calls: context-sensitive alternatives exist only in IDE mode")
}

func (ch *callCompletionHost) AnalyzeStaticReceiverState(*inference.System, inference.StaticReceiverState) {
	panic("calls: collection literal / context-sensitive atoms are not supported yet")
}

func (ch *callCompletionHost) FindFirstAtomWithExpectedTypeAsStaticReceiverForFixation(*inference.System, []inference.PostponedAtom, *inference.DependencyProvider) (inference.StaticReceiverState, bool, bool) {
	var none inference.StaticReceiverState
	return none, false, false
}

func (ch *callCompletionHost) TransformToResolvedLambda(s *inference.System, atom inference.PostponedAtom, revisedExpectedType sema.TypeId) {
	c, a := findAtom(ch.roots, atomOfMarker(atom))
	withInstalledSystem(c, s, func() { transformToResolvedLambda(ch.h, c, a, revisedExpectedType, 0) })
}

func (ch *callCompletionHost) IsIDEMode() bool { return false }

// findAtom is the root call containing a postponed atom (getCurrentCandidate: the last root
// whose tree contains the atom).
func findAtom(roots []*Candidate, atom *PostponedAtom) (*Candidate, *PostponedAtom) {
	for i := len(roots) - 1; i >= 0; i-- {
		found := false
		processCandidatesAndPostponedAtoms(roots[i], nil, func(p *PostponedAtom) { found = found || p == atom })
		if found {
			return roots[i], atom
		}
	}
	panic("calls: postponed atom outside the completed call tree")
}

// RunCompletionForCall is runCompletionForCall(candidate, completionMode, call, initialType,
// analyzer).
func RunCompletionForCall(h Host, c *Candidate, mode inference.CompletionMode, initial sema.TypeId) {
	s := c.System()
	s.AsConstraintSystemCompleterContext().Complete(mode, initial, &callCompletionHost{h: h, roots: []*Candidate{c}}, false)
}

// ----------------------------------------------------------------------------- analyzer

// analyzePostponed is PostponedArgumentsAnalyzer.analyze(c, argument, candidate,
// withPCLASession) (the system is installed in the candidate).
func analyzePostponed(h Host, c *Candidate, atom *PostponedAtom, withPCLASession bool) {
	switch atom.Kind {
	case PostponedResolvedLambda:
		analyzeLambdaWith(h, c, atom, lambdaAnalysisMode{withPCLASession: withPCLASession})
	case PostponedLambdaWithTypeVariableAsExpectedType:
		resolved := transformToResolvedLambda(h, c, atom, 0, 0)
		analyzeLambdaWith(h, c, resolved, lambdaAnalysisMode{withPCLASession: withPCLASession})
	case PostponedResolvedCallableReference:
		processCallableReference(h, c, atom)
	}
}

// processCallableReference is processCallableReference.
func processCallableReference(h Host, c *Candidate, atom *PostponedAtom) {
	if atom.State.NeedsResolution() {
		before := atom.State
		ResolveCallableReference(h, c, atom, false)
		if atom.IsPostponedBecauseOfAmbiguity() && h.Session().Supports(ts.CallableReferenceOverloadResolutionInLambda) {
			if before != NotResolvedYet {
				panic("calls: callable reference postponed twice")
			}
			return
		}
	}
	atom.Analyzed = true
	// callableReferenceAccess.replaceConeTypeOrNull(resolvedType): the type is known as soon as the
	// reference is resolved, before the results of its call are written.
	t := atom.ResultingTypeForCallableReference
	if t == 0 {
		t = h.Session().Ctx.CreateErrorType("Unresolved callable reference", 0)
	}
	h.CallableReferenceAnalyzed(atom.Expr, t)
}

// transformToResolvedLambda is ConeLambdaWithTypeVariableAsExpectedTypeAtom.
// transformToResolvedLambda(csBuilder, context, expectedType, returnTypeVariable) (0: none).
func transformToResolvedLambda(h Host, c *Candidate, atom *PostponedAtom, expected sema.TypeId, returnTypeVariable sema.TypeVarId) *PostponedAtom {
	if expected == 0 {
		expected = atom.ExpectedTypeOf()
		if expected == 0 {
			panic("calls: lambda with type variable without expected type")
		}
	}
	fixed := ts.SubstituteOrSelf(c.System().BuildCurrentSubstitutor(), h.Session().Ctx, expected)
	containing := atom.ContainingCallCandidate
	if containing == nil {
		panic("calls: lambda without containing candidate")
	}
	ac := ArgumentContext{Candidate: containing, ExpectedType: fixed, AnonymousFunctionIfReturnExpression: atom.AnonymousFunctionIfReturnExpression,
		HasReturnExpression: atom.HasAnonymousFunctionIfReturnExpression, CsOwner: c}
	holder := &Atom{Expr: AtomExpr{Kind: AtomExprBody, Expr: atom.AnonymousFunction.Expr}, Kind: AtomWithPostponedChild}
	resolved := CreateResolvedLambdaAtom(h, &ac, holder, atom.AnonymousFunction, true, returnTypeVariable)
	atom.SubAtom = resolved
	atom.Analyzed = true
	return resolved
}

// returnArgumentsAnalysisResult is ReturnArgumentsAnalysisResult, with the expressions of the
// return atoms and the last statement of the lambda.
type returnArgumentsAnalysisResult struct {
	returnAtoms       []*Atom
	returnExpressions []ExprRef
	lastExpression    ExprRef
	hasLastExpression bool
	// additionalConstraints: what the calls of the lambda added to the common system of a PCLA
	// session while it was analyzed for overload resolution by lambda return type (nil: none).
	additionalConstraints *inference.System
}

// lambdaAnalysisMode are the flags of PostponedArgumentsAnalyzer.analyzeLambda.
type lambdaAnalysisMode struct {
	withPCLASession bool
	// forOverloadByLambdaReturnType (withPCLASession false).
	forOverloadByLambdaReturnType     bool
	allowFixationToOtherTypeVariables bool
}

// analyzeLambdaWith is PostponedArgumentsAnalyzer.analyzeLambda.
func analyzeLambdaWith(h Host, c *Candidate, atom *PostponedAtom, mode lambdaAnalysisMode) returnArgumentsAnalysisResult {
	if atom.Analyzed {
		r := returnArgumentsAnalysisResult{returnAtoms: atom.ReturnStatements}
		for _, a := range atom.ReturnStatements {
			if a.Expr.Kind == AtomExprBody {
				r.returnExpressions = append(r.returnExpressions, a.Expr.Expr)
			}
		}
		return r
	}
	ss := h.Session()
	x := ss.Ctx
	var outer *PclaSession
	if is := h.InferenceSession(); is != nil {
		outer = is.PCLA
	}
	if outer != nil && atom.ReceiverType != 0 {
		outer.SemiFixCurrentResultIfTypeVariableAndReturnBinding(atom.ReceiverType, c.System(), mode.allowFixationToOtherTypeVariables)
	}
	var semiFixed []inference.VarType
	if outer != nil {
		semiFixed = outer.SemiFixed()
	}
	sub := c.System().BuildCurrentSubstitutorWith(semiFixed)
	substitute := func(t sema.TypeId) sema.TypeId { return ts.SubstituteOrSelf(sub, x, t) }
	var receiver sema.TypeId
	if atom.ReceiverType != 0 {
		receiver = substitute(atom.ReceiverType)
	}
	contextParameters := make([]sema.TypeId, len(atom.ContextParameterTypes))
	for i, t := range atom.ContextParameterTypes {
		contextParameters[i] = substitute(t)
	}
	lambdaReturnType := atom.ReturnType()
	var expectedReturn sema.TypeId
	cs := c.System()
	switch {
	case cs.CanBeProper(lambdaReturnType):
		expectedReturn = substitute(lambdaReturnType)
	case !lambdaReturnType.IsMarkedNullable() && cs.HasUpperOrEqualUnitConstraint(lambdaReturnType):
		expectedReturn = ts.Standard().Unit
	case mode.withPCLASession && ss.Supports(ts.PCLAEnhancementsIn21):
		expectedReturn = substitute(lambdaReturnType)
	}
	atom.AnalyzedReturnTypeRef = expectedReturn
	inPCLA := mode.withPCLASession || outer != nil
	f := atom.AnonymousFunction
	parametersCount := len(atom.ParameterTypes)
	needIt := len(f.ValueParameterTypes) == 0 && !f.HasExplicitParameterList && parametersCount == 1
	topLevelLambda := c.CallInfo.Name.String() == AcceptSpecificTypeCallName
	// approximateLambdaInputType(valueParameter): parameter is the index of the value parameter
	// (-1 for the receiver and context parameters).
	approximate := func(t sema.TypeId, parameter int) sema.TypeId {
		// useErrorTypeInsteadOfTypeVariableForParameterType
		if t.Kind() == sema.KTypeVariable {
			v := t.TypeVar()
			if parameter < 0 || !inPCLA || v.Data().OriginalTypeParameter == 0 {
				fresh := v.Data().Kind == sema.TypeVarLambdaParameterType
				switch {
				case parameter >= 0 && fresh:
					// ConeCannotInferValueParameterType(parameter, isTopLevelLambda); only for the
					// variables created for the parameters of a lambda without a function type
					// expected (nothing can fix them).
					var name sema.Name
					if !needIt && parameter < len(f.ValueParameterNames) {
						name = f.ValueParameterNames[parameter]
					}
					return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrCannotInferValueParameterType, Name: name, TopLevelLambda: topLevelLambda})
				case parameter >= 0:
					return x.CreateErrorType("Cannot infer lambda parameter type", 0)
				}
				return x.CreateErrorType(CannotInferReceiverParameterType, 0)
			}
		}
		if a, ok := ss.Approximator.ApproximateToSuperType(t, ts.Conf{Kind: ts.ConfIntermediateApproximationToSupertypeAfterCompletionInK2}); ok {
			return a
		}
		return t
	}
	var theParameters []sema.TypeId
	if atom.CoerceFirstParameterToExtensionReceiver {
		if receiver == 0 {
			panic("calls: coercion to extension receiver while no receiver present")
		}
		theParameters = append(theParameters, receiver)
	}
	for _, t := range atom.ParameterTypes {
		theParameters = append(theParameters, substitute(t))
	}
	req := LambdaAnalysisRequest{Lambda: f, ExpectedType: atom.ExpectedTypeOf(), NeedItParameter: needIt, ExpectedReturnType: expectedReturn, Candidate: c,
		ContextParameters: make([]sema.TypeId, len(contextParameters)), Parameters: make([]sema.TypeId, len(theParameters))}
	if !atom.CoerceFirstParameterToExtensionReceiver && receiver != 0 {
		req.ReceiverType = approximate(receiver, -1)
	}
	for i, t := range contextParameters {
		req.ContextParameters[i] = approximate(t, -1)
	}
	for i, t := range theParameters {
		req.Parameters[i] = approximate(t, i)
	}
	if mode.withPCLASession {
		req.PCLASession = NewPclaSession(c)
		c.extra().lambdasAnalyzedWithPCLA = append(c.extra().lambdasAnalyzedWithPCLA, f.Expr)
	}
	var additional *inference.System
	var result LambdaAnalysisResult
	switch {
	case req.PCLASession != nil:
		session := req.PCLASession
		result = h.AnalyzeLambda(req)
		session.ApplyResultsToMainCandidate()
	case outer != nil && mode.forOverloadByLambdaReturnType:
		// inferenceSession.runLambdaCompletion(candidate, forOverloadByLambdaReturnType)
		additional = outer.RunWithConstraintAccumulator(func() { result = h.AnalyzeLambda(req) })
	case outer != nil:
		outer.RunWithCandidateSystem(c, func() { result = h.AnalyzeLambda(req) })
	default:
		result = h.AnalyzeLambda(req)
	}
	returnAtoms := make([]*Atom, len(result.ReturnExpressions))
	for i, e := range result.ReturnExpressions {
		raw := createRawAtomForExpr(h, e)
		// The return arguments of a lambda analyzed with an expected return type are complete:
		// leaf atoms (but atoms with candidates), so no postponed atom of a nested lambda
		// affects the fixation order.
		if expectedReturn != 0 && ss.Supports(ts.PCLAEnhancementsIn21) && raw.Kind != AtomWithCandidate {
			raw = leafAtom(bodyExpr(e))
		}
		returnAtoms[i] = raw
	}
	r := returnArgumentsAnalysisResult{returnAtoms: returnAtoms, returnExpressions: result.ReturnExpressions, lastExpression: result.LastExpression,
		hasLastExpression: result.HasLastExpression, additionalConstraints: additional}
	applyResultsOfAnalyzedLambdaToCandidateSystem(h, c, atom, returnAtoms, &r, semiFixed)
	return r
}

// prepareLambdaAtomForFactoryPattern is FirCallCompleter.prepareLambdaAtomForFactoryPattern(atom,
// candidate).
func prepareLambdaAtomForFactoryPattern(h Host, atom *PostponedAtom, c *Candidate) {
	x := h.Session().Ctx
	v := inference.NewTypeVariableForLambdaReturnType(inference.TypeVariableNameForLambdaReturnType)
	c.System().RegisterVariable(v)
	expected := atom.ExpectedTypeOf()
	if expected == 0 {
		panic("calls: lambda without expected type")
	}
	functional := ts.SubstituteOrSelf(c.System().BuildCurrentSubstitutor(), x, expected)
	returnType := sema.TypeVariableType(v, false)
	args := append([]sema.Projection(nil), functional.TypeArguments()...)
	args[len(args)-1] = sema.InvariantOf(returnType)
	newExpected := ts.WithArguments(functional.LowerBoundIfFlexible(), args)
	c.System().AddSubtypeConstraint(newExpected, functional, inference.ArgumentPosition(elementOf(atom.AnonymousFunction.Expr)))
	atom.ReplaceExpectedType(newExpected, returnType)
	atom.ReplaceTypeVariableForLambdaReturnType(v)
}

// applyResultsOfAnalyzedLambdaToCandidateSystem is applyResultsOfAnalyzedLambdaToCandidateSystem.
// returnAtoms are the return atoms to resolve (fresh copies of results.returnAtoms for the
// candidates after the first one of an overload resolution by lambda return type); semiFixed are
// the semi-fixed variables of the PCLA session, substituted as fixed ones.
func applyResultsOfAnalyzedLambdaToCandidateSystem(h Host, c *Candidate, atom *PostponedAtom, returnAtoms []*Atom, results *returnArgumentsAnalysisResult, semiFixed []inference.VarType) {
	if results.additionalConstraints != nil {
		c.System().MergeOtherSystem(results.additionalConstraints.CurrentStorage())
	}
	x := h.Session().Ctx
	substitute := func(t sema.TypeId) sema.TypeId {
		return ts.SubstituteOrSelf(c.System().BuildCurrentSubstitutorWith(semiFixed), x, t)
	}
	f := atom.AnonymousFunction
	hasExpressionInReturnArguments := false
	returnType := f.ReturnType
	if returnType == 0 {
		returnType = substitute(atom.ReturnType())
	}
	// isUnitOrFlexibleUnit: Unit, or a flexible type whose lower bound is Unit (Unit! of a Java
	// Function0<Unit>, kt66534.kt).
	unitOrFlexibleUnit := ts.IsUnit(returnType.LowerBoundIfFlexible())
	willBecomeUnit := !returnType.IsMarkedNullable() && c.System().HasUpperOrEqualUnitConstraint(returnType)
	// lambdaWithExplicitEmptyReturns: a bare return@label makes the last expression coerced.
	explicitEmptyReturn := false
	if f.IsLambda {
		for _, e := range results.returnExpressions {
			if h.IsImplicitUnitOfBareReturn(e) {
				explicitEmptyReturn = true
				break
			}
		}
	}
	lastCoercedToUnit := unitOrFlexibleUnit || willBecomeUnit || explicitEmptyReturn
	sink := &CheckerSink{Candidate: c}
	for i, a := range returnAtoms {
		e := results.returnExpressions[i]
		if h.IsImplicitUnitForEmptyLambda(e) {
			continue
		}
		isLast := results.hasLastExpression && e == results.lastExpression
		haveSubsystem := addSubsystemFromAtom(c.System(), a)
		if isLast && lastCoercedToUnit {
			if haveSubsystem {
				c.System().AddSubtypeConstraintIfCompatible(h.ResolvedType(e), returnType, inference.ConstraintPosition{Kind: inference.PosLambdaArgument,
					Element: elementOf(f.Expr), ReturnExpression: elementOf(e), HasReturnExpression: true, Flag: true})
			}
			continue
		}
		hasExpressionInReturnArguments = true
		if !c.System().HasContradiction() || a.Kind == AtomWithPostponedChild {
			containing := atom.ContainingCallCandidate
			if containing == nil {
				containing = c
			}
			ac := ArgumentContext{Candidate: containing, ExpectedType: substitute(atom.ReturnType()), Sink: sink, AnonymousFunctionIfReturnExpression: f.Expr,
				HasReturnExpression: true, CsOwner: c}
			ResolveArgumentExpression(h, &ac, a)
		}
	}
	if !hasExpressionInReturnArguments {
		lambdaReturnType := substitute(atom.ReturnType())
		if lambdaReturnType.Kind() != sema.KError && !c.System().HasContradiction() {
			position := inference.ConstraintPosition{Kind: inference.PosLambdaArgument, Element: elementOf(f.Expr), Flag: true}
			unit := ts.Standard().Unit
			if !c.System().AddSubtypeConstraintIfCompatible(unit, lambdaReturnType, position) {
				if e := atom.ExpectedTypeOf(); e != 0 {
					kind := sema.FunctionKind
					if atom.HasExpectedFunctionTypeKind {
						kind = atom.ExpectedFunctionTypeKind
					}
					lambdaType := createFunctionType(kind, atom.ParameterTypes, atom.ReceiverType, unit, atom.ContextParameterTypes, false)
					sink.ReportDiagnostic(&ResolutionDiagnostic{Kind: DUnitReturnTypeLambdaContradictsExpectedType, Expr: f.Expr, LambdaType: lambdaType,
						WholeLambdaExpectedType: substitute(e)})
				} else {
					c.System().AddSubtypeConstraint(unit, lambdaReturnType, position)
				}
			}
		}
	}
	atom.Analyzed = true
	atom.ReturnStatements = returnAtoms
}

var _ = strconv.Itoa
