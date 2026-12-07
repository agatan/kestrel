package calls

// Port of FirDelegatedPropertyInferenceSession.kt via
// crates/kestrel_resolve/src/calls/completion/delegate.rs.
//
// Body resolution creates the session for `val x by <delegate>` after resolving the delegate
// expression in ModeDelegate, returns it from Host.InferenceSession while it resolves the
// provideDelegate/getValue/setValue operator calls, and finally calls
// DelegateSession.CompleteSessionOrPostponeIfNonRoot.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type partiallyResolvedCall struct {
	expr      ExprRef
	candidate *Candidate
}

// DelegateSession is FirDelegatedPropertyInferenceSession.
type DelegateSession struct {
	delegateExpression    ExprRef
	hasDelegateExpression bool
	delegateCandidate     *Candidate
	nonTrivialParent      *PclaSession
	// parentOwn is parentConstraintSystem when it is not delegateCandidate.system (a fresh
	// system, or a copy of the PCLA common system written back at completion).
	parentOwn              *inference.System
	current                *inference.System
	partiallyResolvedCalls []partiallyResolvedCall
	wasCompletionRun       bool
}

// DelegateCompletion is the result of CompleteSessionOrPostponeIfNonRoot.
type DelegateCompletion struct {
	// Postponed: inside a PCLA lambda, integrated into the parent session and written with the
	// outer call. Otherwise the writes for the delegate expression and the operator calls, and
	// the final substitutor (onCompletionResultsWriting(finalSubstitutor)).
	Postponed   bool
	Writes      []CompletionWrite
	Substitutor ts.Substitutor
}

// isAnyOfDelegateOperators is isAnyOfDelegateOperators().
func isAnyOfDelegateOperators(site CallSite, name sema.Name) bool {
	if site.Kind != SiteFunctionCall || site.Origin != hir.OriginOperator {
		return false
	}
	// calleeReference.name of the call site: an implicit invoke of a delegate operator
	// property (`getValue(...)` -> `getValue.invoke(...)`) is a delegate operator call too.
	if site.CalleeName != 0 {
		name = site.CalleeName
	}
	switch name.String() {
	case "provideDelegate", "getValue", "setValue":
		return true
	}
	return false
}

// NewDelegateSession is FirDelegatedPropertyInferenceSession(resolutionContext, callCompleter,
// delegateExpression).
func NewDelegateSession(h Host, delegateExpression ExprRef, hasDelegateExpression bool) *DelegateSession {
	d := &DelegateSession{delegateExpression: delegateExpression, hasDelegateExpression: hasDelegateExpression}
	// (delegateExpression as? FirResolvable)?.candidate(): a call, or the synthetic call of expr!!.
	if hasDelegateExpression {
		if k := h.ExprKind(delegateExpression); k.Tag == ExprOther || k.Tag == ExprCheckNotNull {
			d.delegateCandidate = k.Candidate
		}
	}
	if is := h.InferenceSession(); is != nil {
		d.nonTrivialParent = is.PCLA
	}
	inf := h.Session().Inference
	var parent *inference.System
	switch {
	case d.delegateCandidate != nil:
		parent = d.delegateCandidate.System()
	case d.nonTrivialParent != nil:
		d.parentOwn = inf.NewSystem(h.Arena().inference())
		d.parentOwn.AddOtherSystem(d.nonTrivialParent.CommonSystem().CurrentStorage())
		parent = d.parentOwn
	default:
		d.parentOwn = inf.NewSystem(h.Arena().inference())
		parent = d.parentOwn
	}
	d.current = inf.NewSystem(h.Arena().inference())
	d.current.AddOuterSystem(parent.CurrentStorage())
	return d
}

func (d *DelegateSession) parent() *inference.System {
	if d.delegateCandidate != nil {
		return d.delegateCandidate.System()
	}
	return d.parentOwn
}

func isDelegateOperator(c *Candidate) bool {
	return isAnyOfDelegateOperators(c.CallInfo.CallSite, c.CallInfo.Name)
}

// BaseForCandidate is baseConstraintStorageForCandidate: applies when true.
func (d *DelegateSession) BaseForCandidate(c *Candidate) bool {
	return !d.wasCompletionRun && isDelegateOperator(c)
}

// CurrentStorage is the storage of currentConstraintSystem.
func (d *DelegateSession) CurrentStorage() *inference.Storage { return d.current.CurrentStorage() }

// CustomCompletionMode is customCompletionModeInsteadOfFull (false: none).
func (d *DelegateSession) CustomCompletionMode(c *Candidate) (inference.CompletionMode, bool) {
	if isDelegateOperator(c) && !d.wasCompletionRun {
		return inference.CompletionPartial, true
	}
	return 0, false
}

// ProcessPartiallyResolvedCall is processPartiallyResolvedCall.
func (d *DelegateSession) ProcessPartiallyResolvedCall(call ExprRef, c *Candidate) {
	if d.wasCompletionRun || !isDelegateOperator(c) {
		return
	}
	// An error candidate (no provideDelegate found) is unsuccessful.
	s := c.Symbol()
	isError := s.Kind == SymbolErrorFunction || s.Kind == SymbolErrorProperty
	if c.CallInfo.Name.String() == "provideDelegate" && (isError || !c.IsSuccessful()) {
		return
	}
	d.partiallyResolvedCalls = append(d.partiallyResolvedCalls, partiallyResolvedCall{call, c})
	d.current.ReplaceContentWith(c.System().CurrentStorage())
}

// RetargetPartiallyResolvedCall: the partially resolved call registered as from is completed as
// to (the copy of an implicit invoke call; see FirCallResolver.resolveCallAndSelectCandidate).
func (d *DelegateSession) RetargetPartiallyResolvedCall(from, to ExprRef) {
	for i := range d.partiallyResolvedCalls {
		if d.partiallyResolvedCalls[i].expr == from {
			d.partiallyResolvedCalls[i].expr = to
			return
		}
	}
	panic("calls: no partially resolved call to retarget")
}

// ProvideDelegateResultType is getResolvedProvideDelegateIfSuccessful /
// findResultTypeForInnerVariableIfNeeded: expose the result's member scope without fixing a
// variable to a type that still contains outer variables.
func (d *DelegateSession) ProvideDelegateResultType(c *Candidate, t sema.TypeId) sema.TypeId {
	s := c.System()
	var bindings []inference.VarType
	if u := ts.UnwrapToSimpleTypeUsingLowerBound(t); u.Kind() == sema.KTypeVariable {
		v := u.TypeVar()
		if s.NotFixedTypeVariables().Has(v) {
			counted := s.OuterTypeVariables()
			if counted == nil {
				counted = map[sema.TypeVarId]struct{}{}
			}
			var result sema.TypeId
			found := false
			// allowSemiFixationToOtherTypeVariables = false (the default): K := T (an outer
			// variable) is no result, so a variable equal to a bounded outer one takes its bound.
			s.WithTypeVariablesThatAreCountedAsProperTypes(counted, false, func() { result, found = s.FindResultTypeOrNull(v, inference.UnknownDirection) })
			if found {
				s.AddEqualityConstraint(sema.TypeVariableType(v, false), result, inference.Position(inference.PosProvideDelegateFixation))
				bindings = append(bindings, inference.VarType{Var: v, Type: result})
			}
		}
	}
	d.current.ReplaceContentWith(s.CurrentStorage())
	return ts.SubstituteOrSelf(s.BuildCurrentSubstitutorWith(bindings), s.Ctx(), t)
}

// CompleteSessionOrPostponeIfNonRoot is completeSessionOrPostponeIfNonRoot(onCompletionResultsWriting).
func (d *DelegateSession) CompleteSessionOrPostponeIfNonRoot(h Host) DelegateCompletion {
	if d.wasCompletionRun {
		panic("calls: delegate session completed twice")
	}
	d.wasCompletionRun = true
	d.parent().ReplaceContentWith(d.current.CurrentStorage())
	if pcla := d.nonTrivialParent; pcla != nil {
		if c := d.delegateCandidate; c != nil {
			RunCompletionForCall(h, c, inference.CompletionPCLAPostponedCall, InitialTypeOfCandidate(h, c))
		}
		var atoms []*Atom
		if d.hasDelegateExpression {
			atoms = append(atoms, createRawAtomForExpr(h, d.delegateExpression))
		}
		for _, p := range d.partiallyResolvedCalls {
			atoms = append(atoms, &Atom{Expr: AtomExpr{Kind: AtomExprBody, Expr: p.expr}, Kind: AtomWithCandidate, Candidate: p.candidate})
		}
		pcla.OuterCandidate.AddPostponedPCLACalls(atoms...)
		pcla.CommonSystem().ReplaceContentWith(d.parent().CurrentStorage())
		return DelegateCompletion{Postponed: true}
	}
	roots := d.completeCandidatesForRootSession(h)
	sub := d.parent().BuildCurrentSubstitutor()
	w := newResultsWriter(sub)
	for _, c := range roots {
		// A partially resolved call is written to the expression it was completed as.
		target := c.CallInfo.CallSite.Expr
		for _, p := range d.partiallyResolvedCalls {
			if p.candidate == c {
				target = p.expr
				break
			}
		}
		w.writeCall(h, c, target)
	}
	return DelegateCompletion{Writes: w.writes, Substitutor: sub}
}

// completeCandidatesForRootSession is completeCandidatesForRootSession().
func (d *DelegateSession) completeCandidatesForRootSession(h Host) []*Candidate {
	var roots []*Candidate
	if d.delegateCandidate != nil {
		roots = append(roots, d.delegateCandidate)
	}
	for _, p := range d.partiallyResolvedCalls {
		roots = append(roots, p.candidate)
	}
	s := d.parent()
	s.PrepareForGlobalCompletion()
	s.AsConstraintSystemCompleterContext().Complete(inference.CompletionFull, ts.Standard().Unit, &callCompletionHost{h: h, roots: roots}, false)
	errors := append([]*inference.ConstraintSystemError(nil), s.Errors()...)
	for _, c := range roots {
		for _, e := range errors {
			c.AddDiagnostic(&ResolutionDiagnostic{Kind: DInferenceError, InferenceError: e})
		}
	}
	return roots
}
