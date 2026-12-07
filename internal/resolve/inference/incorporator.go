package inference

// Port of ConstraintIncorporator.kt via crates/kestrel_resolve/src/inference/incorporator.rs; the
// incorporator's Context is the injector.

import (
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// incorporate is incorporate(typeVariable, constraint, isCausedByFixation): \alpha is v,
// \beta another type variable registered in the storage.
func (h *injector) incorporate(v sema.TypeVarId, constraint *Constraint, isCausedByFixation bool) {
	// Recursive constraints are not incorporated: it is too dangerous.
	x := h.ctx()
	target := tvConstructor(v)
	if x.Contains(constraint.Type, func(it sema.TypeId) bool {
		return x.UnwrapStubTypeVariableConstructor(x.NonClassTypeConstructor(it)) == target
	}) {
		return
	}
	h.directWithVariable(v, constraint)
	h.insideOtherConstraint(v, constraint, isCausedByFixation)
}

// forEachConstraint is TypeVariableMarker.forEachConstraint(action): an index loop over the
// variable's constraint list (it may grow during the iteration; if it is replaced, the old list
// stops growing).
func (h *injector) forEachConstraint(v sema.TypeVarId, action func(*Constraint)) {
	list := h.constraintsForVariable(v)
	for i := 0; i < len(list.Items); i++ {
		action(list.Items[i])
	}
}

// directWithVariable: A <:(=) \alpha <:(=) B => A <: B.
func (h *injector) directWithVariable(v sema.TypeVarId, constraint *Constraint) {
	x := h.ctx()
	flexible := shouldBeFlexible(x, v)
	// \alpha <: constraint.type
	if constraint.Kind != Lower {
		h.forEachConstraint(v, func(it *Constraint) {
			if it != constraint && it.Kind != Upper {
				h.processNewInitialConstraintFromIncorporation(it.Type, constraint.Type, flexible, h.computeNewDerivedFrom(constraint, it),
					it.IsNullabilityConstraint, false, constraint.IsNoInfer || it.IsNoInfer)
			}
		})
	}
	// constraint.type <: \alpha
	if constraint.Kind != Upper {
		h.forEachConstraint(v, func(it *Constraint) {
			if it != constraint && it.Kind != Lower {
				fromDeclaredUpperBound := it.Position.From().IsDeclaredUpperBound() && x.TypeConstructor(it.Type).Kind != ts.TCTypeVariable
				h.processNewInitialConstraintFromIncorporation(constraint.Type, it.Type, flexible, h.computeNewDerivedFrom(constraint, it),
					false, fromDeclaredUpperBound, constraint.IsNoInfer || it.IsNoInfer)
			}
		})
	}
}

// computeNewDerivedFrom is Constraint.computeNewDerivedFrom(other).
func (h *injector) computeNewDerivedFrom(this, other *Constraint) DerivedFrom {
	if !h.c.Components.Features.StricterConstraintIncorporationRecursionDetector {
		return nil
	}
	return this.DerivedFrom.Union(other.DerivedFrom)
}

// insideOtherConstraint: \alpha <: Number, \beta <: Inv<\alpha> => \beta <: Inv<out Number>.
func (h *injector) insideOtherConstraint(v sema.TypeVarId, constraint *Constraint, isCausedByFixation bool) {
	if constraint.DerivedFrom.Contains(v) {
		return
	}
	x := h.ctx()
	for _, other := range h.variablesWithConstraintsContainingGivenTypeVariable(v) {
		storage, ok := h.c.storage.NotFixed.Get(other)
		if !ok {
			continue
		}
		for _, oc := range storage.ConstraintsContainingTypeVariable(x, v) {
			h.generateNewConstraintForSecondIncorporationKind(v, constraint, isCausedByFixation, other, oc)
		}
	}
}

func (h *injector) generateNewConstraintForSecondIncorporationKind(cause sema.TypeVarId, causeConstraint *Constraint, isCausedByFixation bool,
	other sema.TypeVarId, otherConstraint *Constraint) {
	x := h.ctx()
	if otherConstraint.DerivedFrom.Contains(cause) {
		return
	}
	if h.c.Components.Features.EnhancementsOfSecondIncorporationKind25 &&
		// The constraint will soon be used to fix the variable (EQUALITY constraints are the
		// most prioritized): incorporation can wait, avoiding constraint explosion (KT-66469).
		causeConstraint.Kind == Equality &&
		// Variable fixation is never blocked.
		!isCausedByFixation {
		isNotFixed := func(v sema.TypeVarId) bool { return h.c.storage.NotFixed.Has(v) }
		// It should be possible to use this constraint for variable fixation.
		if isProperTypeForFixation(x, causeConstraint.Type, h.c.allowSemiFixationToOtherTypeVariables, isNotFixed, func(t sema.TypeId) bool {
			return !x.Contains(t, func(it sema.TypeId) bool {
				v, ok := asTypeVariable(x.TypeConstructor(it))
				return ok && isNotFixed(v)
			})
		}) {
			return
		}
	}
	t, needApproximation := h.computeConstraintTypeForSecondIncorporationKind(cause, causeConstraint, otherConstraint)
	prepare := func(toSuper bool) sema.TypeId {
		if needApproximation {
			return h.approximateCapturedTypes(t, toSuper)
		}
		return t
	}
	if otherConstraint.Kind != Lower {
		h.addNewConstraintForSecondIncorporationKind(cause, causeConstraint, other, otherConstraint, prepare(true), false)
	}
	if otherConstraint.Kind != Upper {
		h.addNewConstraintForSecondIncorporationKind(cause, causeConstraint, other, otherConstraint, prepare(false), true)
	}
}

// computeConstraintTypeForSecondIncorporationKind: \alpha <: Number, \beta <: Inv<\alpha> =>
// (Inv<Captured(out Number)>, true); the flag tells whether approximation is required.
func (h *injector) computeConstraintTypeForSecondIncorporationKind(cause sema.TypeVarId, causeConstraint, otherConstraint *Constraint) (sema.TypeId, bool) {
	x := h.ctx()
	isBaseGeneric := x.ArgumentsCount(otherConstraint.Type) != 0
	isCaptured := x.IsCapturedType(otherConstraint.Type) || x.IsCapturedType(causeConstraint.Type)
	simple := !isBaseGeneric && !isCaptured
	causeType := causeConstraint.Type
	replacement, needs := causeType, false
	switch causeConstraint.Kind {
	case Upper:
		// No captured type is needed: it would be approximated to Nothing or itself.
		switch {
		case otherConstraint.Kind == Lower && simple:
			replacement = x.NothingType()
		case otherConstraint.Kind == Upper && simple:
		default:
			replacement, needs = x.CreateCapturedType(sema.OutOf(causeType), []sema.TypeId{causeType}, 0, sema.CaptureForIncorporation), true
		}
	case Lower:
		// No captured type is needed: it would be approximated to Any? or itself.
		switch {
		case otherConstraint.Kind == Upper && simple:
			replacement = x.NullableAnyType()
		case otherConstraint.Kind == Lower && simple:
		default:
			replacement, needs = x.CreateCapturedType(sema.InOf(causeType), nil, causeType, sema.CaptureForIncorporation), true
		}
	}
	sub := ts.NewConeTypeSubstitutorByTypeConstructor([]ts.ConstructorSubstitution{{Constructor: tvConstructor(cause), Type: replacement}}, false)
	return ts.SubstituteOrSelf(sub, x, otherConstraint.Type), needs
}

func (h *injector) addNewConstraintForSecondIncorporationKind(cause sema.TypeVarId, causeConstraint *Constraint, target sema.TypeVarId,
	otherConstraint *Constraint, newType sema.TypeId, isSubtype bool) {
	x := h.ctx()
	if h.containsNestedTypeVariable(newType, target) {
		return
	}
	oracle := trivialOracle{x}
	usefulForNullability := isPotentialUsefulNullabilityConstraint(x, newType, causeConstraint.Type, causeConstraint.Kind)
	_, otherFix := otherConstraint.Position.From().FixVariable()
	_, causeFix := causeConstraint.Position.From().FixVariable()
	if causeConstraint.Kind != Equality && !usefulForNullability && !otherFix && !causeFix &&
		!h.containsConstrainingTypeWithoutProjection(newType, causeConstraint) {
		return
	}
	if oracle.isGeneratedConstraintTrivial(otherConstraint, causeConstraint, newType, isSubtype) {
		return
	}
	derivedFrom := otherConstraint.DerivedFrom.UnionWith(causeConstraint.DerivedFrom, cause)
	kind := Upper
	if isSubtype {
		kind = Lower
	}
	inputTypePosition := otherConstraint.InputTypePositionBeforeIncorporation
	if from := otherConstraint.Position.From(); from.IsOnlyInputType() {
		p := *from
		inputTypePosition = &p
	}
	isNullability := (usefulForNullability && x.IsNullableNothingMarker(newType)) ||
		(causeConstraint.IsNullabilityConstraint && x.IsNullableNothingMarker(causeConstraint.Type))
	h.addNewIncorporatedConstraint(target, newType, constraintContext{kind: kind, derivedFrom: derivedFrom,
		inputTypePositionBeforeIncorporation: inputTypePosition, isNullabilityConstraint: isNullability,
		isNoInfer: causeConstraint.IsNoInfer || otherConstraint.IsNoInfer})
}

func (h *injector) containsConstrainingTypeWithoutProjection(t sema.TypeId, other *Constraint) bool {
	x := h.ctx()
	otherConstructor := x.TypeConstructor(other.Type)
	return h.anyNestedArgument(t, func(p sema.Projection) bool {
		pt, ok := p.TypeOrNone()
		v, _ := p.Variance()
		return ok && x.TypeConstructor(pt) == otherConstructor && v == sema.Invariant
	})
}

func isPotentialUsefulNullabilityConstraint(x ts.Context, t, other sema.TypeId, kind ConstraintKind) bool {
	if (trivialOracle{x}).isSuitableResultedType(t) {
		return false
	}
	thisNullable := x.CanBeNull(t, false)
	otherNullable := x.CanBeNull(other, false)
	return (!thisNullable && otherNullable && kind == Lower) || (thisNullable && !otherNullable && kind == Upper)
}

func (h *injector) containsNestedTypeVariable(t sema.TypeId, target sema.TypeVarId) bool {
	x := h.ctx()
	return h.anyNestedArgument(t, func(p sema.Projection) bool {
		pt, ok := p.TypeOrNone()
		if !ok {
			return false
		}
		v, ok := h.typeVariable(x.UnwrapStubTypeVariableConstructor(x.NonClassTypeConstructor(pt)))
		return ok && v == target
	})
}

func (h *injector) approximateCapturedTypes(t sema.TypeId, toSuper bool) sema.TypeId {
	a := h.c.Components.Approximator
	conf := ts.Conf{Kind: ts.ConfIncorporation}
	var r sema.TypeId
	var ok bool
	if h.c.storage.ApproximatorCaches == nil {
		h.c.storage.ApproximatorCaches = ts.ApproximatorCaches{}
	}
	if toSuper {
		r, ok = a.ApproximateToSuperTypeWithCaches(t, conf, h.c.storage.ApproximatorCaches)
	} else {
		r, ok = a.ApproximateToSubTypeWithCaches(t, conf, h.c.storage.ApproximatorCaches)
	}
	if ok {
		return r
	}
	return t
}

// anyNestedArgument is KotlinTypeMarker.anyNestedArgument(predicate): a deque-based walk
// (push/pop at the front, add at the back, as java.util.ArrayDeque).
func (h *injector) anyNestedArgument(t sema.TypeId, predicate func(sema.Projection) bool) bool {
	x := h.ctx()
	var dq deque
	if lower, upper, ok := ts.FlexibleBounds(t); ok {
		dq.pushFront(x.CreateTypeArgument(lower, sema.Invariant))
		if !x.IsTriviallyFlexible(t) {
			dq.pushFront(x.CreateTypeArgument(upper, sema.Invariant))
		}
	} else {
		dq.pushFront(x.CreateTypeArgument(t, sema.Invariant))
	}
	dq.pushFront(x.CreateTypeArgument(t, sema.Invariant))
	addArguments := func(projected sema.TypeId) {
		for i := range x.ArgumentsCount(projected) {
			dq.pushBack(x.GetArgument(projected, i))
		}
	}
	for !dq.empty() {
		p := dq.popFront()
		pt, ok := p.TypeOrNone()
		if !ok {
			continue
		}
		if predicate(p) {
			return true
		}
		if lower, upper, ok := ts.FlexibleBounds(pt); ok {
			addArguments(lower)
			if !x.IsTriviallyFlexible(pt) {
				addArguments(upper)
			}
		} else {
			addArguments(pt)
		}
	}
	return false
}

// deque is a minimal double-ended queue of projections.
type deque struct {
	front []sema.Projection // reversed: the last element is the head
	back  []sema.Projection
	bi    int
}

func (d *deque) pushFront(p sema.Projection) { d.front = append(d.front, p) }
func (d *deque) pushBack(p sema.Projection)  { d.back = append(d.back, p) }
func (d *deque) empty() bool                 { return len(d.front) == 0 && d.bi == len(d.back) }
func (d *deque) popFront() sema.Projection {
	if n := len(d.front); n > 0 {
		p := d.front[n-1]
		d.front = d.front[:n-1]
		return p
	}
	p := d.back[d.bi]
	d.bi++
	return p
}
