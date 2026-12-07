package body

// isPrivateToThisBySignature of crates/kestrel_resolve/src/checkers/expression/private_to_this.rs
// (FirPrivateToThisAccessChecker's signature check): a member of a class with variant type
// parameters whose signature uses one of them against its variance.

import (
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// IsPrivateToThisBySignature is isPrivateToThisBySignature.
func IsPrivateToThisBySignature(r *resolver.Resolver, session sema.SessionId, symbol sema.CallableSymbol, class sema.ClassSymbol) bool {
	if symbol.Data().Kind == sema.CallableConstructor {
		return false
	}
	allInvariant := true
	for _, p := range class.Data().TypeParameters {
		if p.Variance() != sema.Invariant {
			allInvariant = false
			break
		}
	}
	if allInvariant {
		return false
	}
	sig := calls.SignatureOfCallable(symbol)
	if sig.Receiver != 0 && contradictsWith(r, session, sig.Receiver, sema.In) {
		return true
	}
	isVar := symbol.Data().Kind == sema.CallableProperty && memberscope.Status(symbol).Has(sema.StatusIsVar)
	returnPosition := sema.Out
	if isVar {
		returnPosition = sema.Invariant
	}
	if t, ok := symbol.Data().ReturnType.Get(); ok && contradictsWith(r, session, t, returnPosition) {
		return true
	}
	if symbol.Data().Kind != sema.CallableProperty {
		for _, p := range sig.ValueParameters {
			if contradictsWith(r, session, p.Type, sema.In) {
				return true
			}
		}
	}
	for _, p := range sig.ContextParameters {
		if contradictsWith(r, session, p.Type, sema.In) {
			return true
		}
	}
	return false
}

// allowsPosition is Variance.allowsPosition.
func allowsPosition(v, position sema.Variance) bool {
	switch position {
	case sema.In:
		return v != sema.Out
	case sema.Out:
		return v != sema.In
	}
	return v == sema.Invariant
}

func oppositeVariance(v sema.Variance) sema.Variance {
	switch v {
	case sema.In:
		return sema.Out
	case sema.Out:
		return sema.In
	}
	return sema.Invariant
}

// contradictsWith is ConeKotlinType.contradictsWith(requiredVariance).
func contradictsWith(r *resolver.Resolver, session sema.SessionId, t sema.TypeId, required sema.Variance) bool {
	d := t.Value()
	switch d.Kind {
	case sema.KTypeParameter:
		return !allowsPosition(d.Param.Variance(), required)
	case sema.KClass:
		c, ok := r.ClassLike(session, d.Class)
		if !ok {
			return false
		}
		params := c.Data().TypeParameters
		for i, a := range d.Args() {
			if i >= len(params) {
				continue
			}
			var av sema.Variance
			switch a.Kind {
			case sema.ProjStar:
				// CONFLICTING_PROJECTION was reported.
				continue
			case sema.ProjInvariant, sema.ProjConflicting:
				av = sema.Invariant
			case sema.ProjIn:
				av = sema.In
			case sema.ProjOut:
				av = sema.Out
			}
			// EnrichedProjectionKind.getEffectiveProjectionKind.
			pv := params[i].Variance()
			var effective sema.Variance
			switch {
			case pv == sema.Invariant:
				effective = av
			case av == sema.Invariant, pv == av:
				effective = pv
			default:
				continue
			}
			req := sema.Invariant
			switch effective {
			case sema.Out:
				req = required
			case sema.In:
				req = oppositeVariance(required)
			}
			if contradictsWith(r, session, a.Type, req) {
				return true
			}
		}
		return false
	case sema.KFlexible:
		return contradictsWith(r, session, d.Lower, required)
	case sema.KDefinitelyNotNull:
		return contradictsWith(r, session, d.Original(), required)
	case sema.KIntersection:
		for _, x := range d.Types() {
			if contradictsWith(r, session, x, required) {
				return true
			}
		}
	}
	return false
}
