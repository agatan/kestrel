package calls

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

// Tier0Reason is the first condition of the planned direct call path (a call resolved and
// completed without candidates, constraint systems or completion writes) that a resolved call
// fails; Tier0Eligible when it passes them all. Measurement only (KESTREL_PERF_COUNTERS): the
// conditions are evaluated on the result of the full resolution.
type Tier0Reason uint8

const (
	Tier0Eligible Tier0Reason = iota
	Tier0InferenceSession
	Tier0Mode
	Tier0NoExplicitReceiver
	Tier0Receiver
	Tier0Candidates
	Tier0Symbol
	Tier0Arguments
	Tier0ArgumentTypes
	Tier0Diagnostics
	Tier0ReturnType
	Tier0NoCandidate
	Tier0Reasons
)

var tier0ReasonNames = [Tier0Reasons]string{
	"eligible", "inference session", "resolution mode", "no explicit receiver", "receiver",
	"not one member candidate", "callable", "arguments", "argument types", "diagnostics",
	"return type", "no candidate",
}

func (r Tier0Reason) String() string { return tier0ReasonNames[r] }

// Tier0Classify evaluates the conditions of the direct call path on a call resolved to
// candidate c (nil: none) among numCandidates candidates, before its completion.
func Tier0Classify(h Host, c *Candidate, mode Mode, numCandidates int) Tier0Reason {
	if c == nil {
		return Tier0NoCandidate
	}
	// (1) No inference session (PCLA, delegate inference): nothing merges into an outer system.
	if h.InferenceSession() != nil {
		return Tier0InferenceSession
	}
	// (2) Full completion decided by the mode alone (ComputeCompletionMode's first test): the
	// result feeds no outer system; an expected type without inference or flexible parts.
	if !mode.ForceFullCompletion() {
		return Tier0Mode
	}
	if t := mode.ExpectedType(); t != 0 && !tier0ProperType(t, true) {
		return Tier0Mode
	}
	// (3) An explicit receiver (no safe call) of a proper, non-null class type without
	// arguments.
	info := c.CallInfo
	if info == nil || info.ExplicitReceiver == nil || info.ExplicitReceiver.IsStub {
		return Tier0NoExplicitReceiver
	}
	recv := info.ExplicitReceiver.Expr
	if h.ExprKind(recv).Tag == ExprCheckedSafeCallSubject {
		return Tier0Receiver
	}
	rt := h.ResolvedType(recv)
	if rt == 0 {
		return Tier0Receiver
	}
	if d := rt.Value(); d.Kind != sema.KClass || d.Nullable || len(d.Args()) != 0 {
		return Tier0Receiver
	}
	// (4) Exactly one candidate, a member of the receiver, not an implicit invoke.
	if numCandidates != 1 || c.ExplicitReceiverKind != DispatchReceiverKind || c.symbol.Kind != SymbolCallable {
		return Tier0Candidates
	}
	// (5) A plain non-generic function: no operator/infix/inline/suspend/tailrec/expect,
	// context parameters, extension receiver, varargs or used defaults.
	sym := c.symbol.Callable
	d := sym.Data()
	if d.Kind != sema.CallableFunction || len(d.TypeParameters) != 0 || c.NumDefaults != 0 {
		return Tier0Symbol
	}
	st, ok := d.Status.Get()
	if !ok || st.Has(sema.StatusOperator|sema.StatusInfix|sema.StatusInline|sema.StatusSuspend|sema.StatusTailrec|sema.StatusExpect) {
		return Tier0Symbol
	}
	sig, ok := d.Signature.Get()
	if !ok || sig == nil || sig.Receiver != 0 || len(sig.ContextParameters) != 0 {
		return Tier0Symbol
	}
	for _, p := range sig.ValueParameters {
		if p.VarargElement != 0 {
			return Tier0Symbol
		}
	}
	// (6) Positional arguments, one per parameter, none a lambda, callable reference or
	// collection literal.
	if len(info.Arguments) != len(sig.ValueParameters) || len(info.TypeArguments) != 0 {
		return Tier0Arguments
	}
	for _, a := range info.Arguments {
		if a.Kind != hir.ArgPositional {
			return Tier0Arguments
		}
		switch h.ExprKind(a.Expr).Tag {
		case ExprAnonymousFunction, ExprCallableReference, ExprCollectionLiteral:
			return Tier0Arguments
		}
	}
	// (7) Proper argument types (no inference parts, flexible, captured, error or integer
	// literal types).
	for _, a := range info.Arguments {
		if t := h.ResolvedType(a.Expr); t == 0 || !tier0ProperType(t, true) {
			return Tier0ArgumentTypes
		}
	}
	// (8) Successful without any diagnostic.
	if !c.IsSuccessful() || len(c.diagnostics) != 0 {
		return Tier0Diagnostics
	}
	// (9) A proper return type.
	if rt, ok := d.ReturnType.Get(); !ok || !tier0ProperType(rt, true) {
		return Tier0ReturnType
	}
	return Tier0Eligible
}

// tier0ProperType: a class type (nullable when allowed) whose arguments are proper too.
func tier0ProperType(t sema.TypeId, nullable bool) bool {
	d := t.Value()
	if d.Kind != sema.KClass || (d.Nullable && !nullable) {
		return false
	}
	for _, a := range d.Args() {
		if a.Type != 0 && !tier0ProperType(a.Type, true) {
			return false
		}
	}
	return true
}
