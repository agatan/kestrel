package calls

// Inference sessions: a port of FirInferenceSession.kt and FirPCLAInferenceSession.kt via
// crates/kestrel_resolve/src/calls/completion/pcla.rs.
//
// The session of the lambda being analyzed lives in body resolution's context (upstream
// BodyResolveContext.inferenceSession): body resolution returns it from Host.InferenceSession
// while it analyzes a lambda whose LambdaAnalysisRequest.PCLASession is set.
// currentCommonSystem is either the session's own shared system or, while a nested lambda is
// completed (runLambdaCompletion), the system of that nested call's candidate.

import (
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// commonSystem is a currentCommonSystem entry: own (candidate nil) or
// runWithSpecifiedCurrentCommonSystem(candidate.system).
type commonSystem struct {
	own       *inference.System
	candidate *Candidate
}

// PclaSession is FirPCLAInferenceSession.
type PclaSession struct {
	OuterCandidate *Candidate
	common         []commonSystem
	// SemiFixedVariables are semiFixedVariables.
	SemiFixedVariables []inference.VarType
}

// NewPclaSession is FirPCLAInferenceSession(outerCandidate):
// prepareSharedBaseSystem(outerCandidate.system).
func NewPclaSession(outer *Candidate) *PclaSession {
	s := outer.Session.Inference.NewSystem(outer.System().Arena())
	s.AddOuterSystem(outer.System().CurrentStorage())
	return &PclaSession{OuterCandidate: outer, common: []commonSystem{{own: s}}}
}

// CommonSystem is currentCommonSystem.
func (p *PclaSession) CommonSystem() *inference.System {
	top := p.common[len(p.common)-1]
	if top.candidate != nil {
		return top.candidate.System()
	}
	return top.own
}

// RunWithCandidateSystem is runLambdaCompletion(candidate, forOverloadByLambdaReturnType = false,
// block).
func (p *PclaSession) RunWithCandidateSystem(c *Candidate, block func()) {
	p.common = append(p.common, commonSystem{candidate: c})
	block()
	p.common = p.common[:len(p.common)-1]
}

// RunWithConstraintAccumulator is runLambdaCompletion(candidate, forOverloadByLambdaReturnType =
// true, block): the lambda shared by several candidates is analyzed against a constraint
// accumulator based on the current common system; its storage is merged into every candidate
// afterwards.
func (p *PclaSession) RunWithConstraintAccumulator(block func()) *inference.System {
	accumulator := p.OuterCandidate.Session.Inference.NewSystem(p.CommonSystem().Arena())
	accumulator.SetBaseSystem(p.CommonSystem().CurrentStorage())
	p.common = append(p.common, commonSystem{own: accumulator})
	block()
	top := p.common[len(p.common)-1]
	if top.own != accumulator {
		panic("calls: the constraint accumulator is not the current common system")
	}
	p.common = p.common[:len(p.common)-1]
	return accumulator
}

// ApplyResultsToMainCandidate is applyResultsToMainCandidate().
func (p *PclaSession) ApplyResultsToMainCandidate() {
	p.OuterCandidate.System().ReplaceContentWith(p.CommonSystem().CurrentStorage())
}

// SemiFixed are semiFixedVariables as additional bindings of a substitutor.
func (p *PclaSession) SemiFixed() []inference.VarType {
	return append([]inference.VarType(nil), p.SemiFixedVariables...)
}

func (p *PclaSession) containsNotFixedTypeVariables(t sema.TypeId) bool {
	all := p.CommonSystem().AllTypeVariables()
	return ts.Contains(t, func(x sema.TypeId) bool { return x.Kind() == sema.KTypeVariable && containsVar(all, x.TypeVar()) })
}

// MightBeAnalyzedAndCompletedIndependently is mightBeAnalyzedAndCompletedIndependently.
func (p *PclaSession) MightBeAnalyzedAndCompletedIndependently(h Host, c *Candidate) bool {
	switch m := &c.CallInfo.ResolutionMode; m.Kind {
	case ModeDelegate:
		return false
	case ModeWithExpected:
		if p.containsNotFixedTypeVariables(m.Type) {
			return false
		}
	}
	switch c.CallInfo.CallSite.Kind {
	case SiteAnnotationCall:
		return true
	case SiteSynthetic:
		return false
	}
	postponed := func(a *Atom) bool {
		return a != nil && (p.containsNotFixedTypeVariables(a.ResolvedType(h)) || (a.Candidate != nil && a.Candidate.UsedOuterCS()))
	}
	if postponed(c.DispatchReceiver()) || postponed(c.GivenExtensionReceiver) {
		return false
	}
	if s := c.Symbol(); s.Kind == SymbolCallable {
		if len(signatureOf(s.Callable).ContextParameters) != 0 || p.containsNotFixedTypeVariables(h.ReturnType(s.Callable)) {
			return false
		}
	}
	for _, a := range c.CallInfo.Arguments {
		if !p.isTrivialArgument(h, a.Expr) {
			return false
		}
	}
	return true
}

// isTrivialArgument is isTrivialArgument.
func (p *PclaSession) isTrivialArgument(h Host, e ExprRef) bool {
	switch k := h.ExprKind(e); k.Tag {
	case ExprCallableReference, ExprCollectionLiteral, ExprAnonymousFunction:
		return false
	case ExprOther:
		if k.Candidate != nil {
			return !k.Candidate.UsedOuterCS()
		}
		return !p.containsNotFixedTypeVariables(h.ResolvedType(e))
	case ExprSmartCast, ExprCheckedSafeCallSubject:
		return p.isTrivialArgument(h, k.Original)
	case ExprLiteral, ExprResolvedQualifier:
		return true
	case ExprThisReceiver:
		return !p.containsNotFixedTypeVariables(h.ResolvedType(e))
	}
	return false
}

// SemiFixCurrentResultIfTypeVariableAndReturnBinding is
// semiFixCurrentResultIfTypeVariableAndReturnBinding(type, myCs, allowFixationToOtherTypeVariables).
func (p *PclaSession) SemiFixCurrentResultIfTypeVariableAndReturnBinding(t sema.TypeId, cs *inference.System, allowFixationToOtherTypeVariables bool) (inference.VarType, bool) {
	u := ts.UnwrapToSimpleTypeUsingLowerBound(t)
	if u.Kind() != sema.KTypeVariable {
		return inference.VarType{}, false
	}
	v := u.TypeVar()
	if !containsVar(cs.AllTypeVariables(), v) {
		panic("calls: type variable " + v.Data().DebugName.String() + " not found")
	}
	if !cs.NotFixedTypeVariables().Has(v) {
		return inference.VarType{}, false
	}
	is21 := cs.Ctx().Supports(ts.PCLAEnhancementsIn21)
	outer := cs.OuterTypeVariables()
	counted := outer
	if is21 {
		counted = make(map[sema.TypeVarId]struct{}, cs.NotFixedTypeVariables().Len())
		for _, k := range cs.NotFixedTypeVariables().Keys() {
			counted[k] = struct{}{}
		}
	}
	if counted == nil {
		counted = map[sema.TypeVarId]struct{}{}
	}
	_, isOuter := outer[v]
	var result sema.TypeId
	found := false
	if isOuter && !is21 {
		cs.WithTypeVariablesThatAreCountedAsProperTypes(counted, allowFixationToOtherTypeVariables, func() {
			if cs.TypeVariableHasProperConstraint(v) {
				result, found = cs.FindResultIfThereIsEqualsConstraint(v, true)
			}
		})
		return inference.VarType{Var: v, Type: result}, found
	}
	cs.WithTypeVariablesThatAreCountedAsProperTypes(counted, allowFixationToOtherTypeVariables, func() {
		if cs.TypeVariableHasProperConstraint(v) {
			result, found = cs.FindResultType(v, inference.UnknownDirection), true
		}
	})
	if !found {
		return inference.VarType{}, false
	}
	cs.AddEqualityConstraint(sema.TypeVariableType(v, false), result, inference.ConstraintPosition{Kind: inference.PosSemiFixVariable, Variable: v})
	b := inference.VarType{Var: v, Type: result}
	p.SemiFixedVariables = append(p.SemiFixedVariables, b)
	return b, true
}

// GetAndSemiFixCurrentResultIfTypeVariable is getAndSemiFixCurrentResultIfTypeVariable(type)
// (receivers of calls inside the lambda; 0: none).
func (p *PclaSession) GetAndSemiFixCurrentResultIfTypeVariable(t sema.TypeId) sema.TypeId {
	if b, ok := p.SemiFixCurrentResultIfTypeVariableAndReturnBinding(t, p.CommonSystem(), false); ok {
		return b.Type
	}
	return 0
}

// SemiFixTypeVariablesAllowingFixationToOtherOnes is
// semiFixTypeVariablesAllowingFixationToOtherOnes(type, myCs).
func (p *PclaSession) SemiFixTypeVariablesAllowingFixationToOtherOnes(t sema.TypeId, cs *inference.System) {
	var parts []sema.TypeId
	ts.Contains(t, func(x sema.TypeId) bool {
		parts = append(parts, x)
		return false
	})
	for _, x := range parts {
		p.SemiFixCurrentResultIfTypeVariableAndReturnBinding(x, cs, true)
	}
}

// AddSubtypeConstraintIfCompatible is addSubtypeConstraintIfCompatible(lowerType, upperType,
// element) (expected types of statements inside the lambda).
func (p *PclaSession) AddSubtypeConstraintIfCompatible(lower, upper sema.TypeId) {
	p.CommonSystem().AddSubtypeConstraintIfCompatible(lower, upper, inference.Position(inference.PosExpectedType))
}

// ProcessPartiallyResolvedCall is processPartiallyResolvedCall(call, resolutionMode,
// completionMode) minus the type update (returned by CompleteCall).
func (p *PclaSession) ProcessPartiallyResolvedCall(call ExprRef, c *Candidate, mode *Mode, completionMode inference.CompletionMode) {
	if !c.UsedOuterCS() || mode.Kind == ModeDelegate {
		return
	}
	p.CommonSystem().ReplaceContentWith(c.System().CurrentStorage())
	if completionMode == inference.CompletionPCLAPostponedCall {
		p.OuterCandidate.AddPostponedPCLACalls(&Atom{Expr: AtomExpr{Kind: AtomExprBody, Expr: call}, Kind: AtomWithCandidate, Candidate: c})
	}
}
