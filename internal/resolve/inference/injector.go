package inference

import (
	"fmt"
	"slices"
	"sync"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// allowedDepthDeltaForIncorporation is ConstraintInjector.ALLOWED_DEPTH_DELTA_FOR_INCORPORATION.
const allowedDepthDeltaForIncorporation = 1

// constraintContext is ConstraintContext.
type constraintContext struct {
	kind                                 ConstraintKind
	derivedFrom                          DerivedFrom
	inputTypePositionBeforeIncorporation *ConstraintPosition
	isNullabilityConstraint              bool
	isNoInfer                            bool
}

// injector is TypeCheckerStateForConstraintInjector (with the flag of
// TypeCheckerStateForConstraintSystem): the hooks of the type checker state st.
type injector struct {
	st       *ts.TypeCheckerState
	c        *System
	position IncorporationConstraintPosition
	// possibleNewConstraints (nil: null).
	possibleNewConstraints []varConstraint
	// spareConstraints is a processed list's buffer, reused for the next possibleNewConstraints
	// (kept when the injector is pooled).
	spareConstraints []varConstraint
	hasPossibleNew   bool
	forkPointsData   []ForkPointData
	// stackForConstraintsSetsFromCurrentForkPoint / stackForConstraintSetFromCurrentForkPointBranch.
	forkPointStack                                  [][]ForkPointBranchDescription
	forkPointBranchStack                            [][]varConstraint
	baseLowerType                                   sema.TypeId
	baseUpperType                                   sema.TypeId
	isIncorporatingConstraintFromDeclaredUpperBound bool
	isIncorporatingConstraintFromNoInfer            bool
	currentDerivedFromSet                           DerivedFrom
}

// injectors are released injectors of any system: every initial constraint needs one, and
// they nest (fork point branches); most systems live for one candidate, so a per-system pool
// would allocate one per system.
var injectors = sync.Pool{New: func() any {
	h := &injector{}
	// TypeCheckerStateForConstraintSystem: errors and stubs equal to anything, no DNN/flexible
	// equality, type variables are not allowed (they go to the constraint system).
	h.st = ts.NewTypeCheckerState(ts.Context{}, true, true, false, h)
	h.st.AllowedTypeVariable = false
	return h
}}

// newInjector is TypeCheckerStateForConstraintInjector(c, position) (release returns it).
func newInjector(c *System, position IncorporationConstraintPosition) *injector {
	h := injectors.Get().(*injector)
	h.st.Ctx = c.Ctx()
	h.c, h.position, h.baseLowerType, h.baseUpperType = c, position, position.Initial.A, position.Initial.B
	return h
}

// release returns an injector to the pool. Everything but its reusable buffers (emptied) is
// reset, so a pooled injector keeps no system, position or constraint chain alive.
func (h *injector) release() {
	clear(h.forkPointStack[:cap(h.forkPointStack)])
	clear(h.forkPointBranchStack[:cap(h.forkPointBranchStack)])
	st, stacks, branches := h.st, h.forkPointStack[:0], h.forkPointBranchStack[:0]
	spare := h.spareConstraints
	if pc := h.possibleNewConstraints; cap(pc) > cap(spare) {
		clear(pc[:cap(pc)])
		spare = pc[:0]
	}
	*h = injector{st: st, forkPointStack: stacks, forkPointBranchStack: branches, spareConstraints: spare}
	h.st.Ctx = ts.Context{}
	injectors.Put(h)
}

func (h *injector) ctx() ts.Context { return h.st.Ctx }

// ------------------------------------------------------------------------------ ConstraintInjector

// addInitialSubtypeConstraint is addInitialSubtypeConstraint(lowerType, upperType, position).
func addInitialSubtypeConstraint(c *System, lower, upper sema.TypeId, position ConstraintPosition) {
	initial := c.arena.initial()
	*initial = InitialConstraint{A: lower, B: upper, ConstraintKind: Upper, Position: position}
	c.addInitialConstraint(initial)
	updateAllowedTypeDepth(c, lower)
	updateAllowedTypeDepth(c, upper)
	h := newInjector(c, IncorporationConstraintPosition{Initial: initial})
	h.addSubTypeConstraintAndIncorporateIt(lower, upper)
	h.release()
}

// addInitialEqualityConstraint is addInitialEqualityConstraint(a, b, position).
func addInitialEqualityConstraint(c *System, a, b sema.TypeId, position ConstraintPosition) {
	x := c.Ctx()
	var typeVariable, equalType sema.TypeId
	switch {
	case x.TypeConstructor(a).Kind == ts.TCTypeVariable:
		typeVariable, equalType = a, b
	case x.TypeConstructor(b).Kind == ts.TCTypeVariable:
		typeVariable, equalType = b, a
	default:
		return
	}
	initial := c.arena.initial()
	*initial = InitialConstraint{A: typeVariable, B: equalType, ConstraintKind: Equality, Position: position}
	c.addInitialConstraint(initial)
	h := newInjector(c, IncorporationConstraintPosition{Initial: initial})
	// Constraints like `T? == Foo!` are added in the old way.
	if !x.IsRigidType(typeVariable) || x.IsMarkedNullable(typeVariable) {
		updateAllowedTypeDepth(c, typeVariable)
		updateAllowedTypeDepth(c, equalType)
		h.addSubTypeConstraintAndIncorporateIt(typeVariable, equalType)
		h.addSubTypeConstraintAndIncorporateIt(equalType, typeVariable)
		h.release()
		return
	}
	updateAllowedTypeDepth(c, equalType)
	h.baseLowerType, h.baseUpperType = typeVariable, equalType
	h.addConstraint(x.TypeConstructor(typeVariable), equalType, Equality, false, false)
	h.processConstraints()
	h.release()
}

func (h *injector) addSubTypeConstraintAndIncorporateIt(lower, upper sema.TypeId) {
	h.baseLowerType, h.baseUpperType = lower, upper
	h.runIsSubtypeOf(lower, upper, false, false)
	h.processConstraints()
}

// processGivenForkPointBranchConstraints is processGivenForkPointBranchConstraints(constraintSet, position).
func processGivenForkPointBranchConstraints(c *System, set ForkPointBranchDescription, position IncorporationConstraintPosition) {
	h := newInjector(c, position)
	h.processGivenConstraints(set)
	if c.Components.Features.InferenceEnhancementsIn21 {
		h.processConstraintsIgnoringForksData()
	}
	// The forks found while incorporating the branch join the system: applyForkPointBranch
	// resolves them right after.
	for _, d := range h.forkPointsData {
		c.storage.ConstraintsFromAllForkPoints = append(c.storage.ConstraintsFromAllForkPoints, &ForkPointEntry{h.position, d})
	}
	h.forkPointsData = nil
	h.release()
}

func (h *injector) processConstraints() {
	h.processConstraintsIgnoringForksData()
	if h.forkPointsData == nil {
		return
	}
	all := h.forkPointsData
	h.forkPointsData = nil
	for _, d := range all {
		h.c.storage.ConstraintsFromAllForkPoints = append(h.c.storage.ConstraintsFromAllForkPoints, &ForkPointEntry{h.position, d})
	}
	h.c.onNewConstraintOrForkPoint()
	// During completion, fork constraints are processed immediately.
	if h.c.atCompletionState {
		h.c.ResolveForkPointsConstraints()
	}
}

func (h *injector) processConstraintsIgnoringForksData() {
	for h.hasPossibleNew {
		cs := h.possibleNewConstraints
		h.possibleNewConstraints, h.hasPossibleNew = nil, false
		h.processGivenConstraints(cs)
		clear(cs)
		if cap(cs) > cap(h.spareConstraints) {
			h.spareConstraints = cs[:0]
		}
	}
}

func (h *injector) processGivenConstraints(constraints []varConstraint) {
	x := h.ctx()
	for _, vc := range constraints {
		v, constraint := vc.Var, vc.Constraint
		if shouldWeSkipConstraint(x, v, constraint) {
			continue
		}
		// The constraint is added here (not inside the type checker): incorporation reads
		// constraints.
		vwc, ok := h.c.storage.NotFixed.Get(v)
		if !ok {
			h.fixedTypeVariable(v)
		}
		added, wasAdded := vwc.addConstraint(constraint)
		from := constraint.Position.From()
		fixVar, isFix := from.FixVariable()
		var toIncorporate *Constraint
		if (wasAdded && !constraint.IsNullabilityConstraint) || (isFix && fixVar == v && constraint.Kind == Equality) {
			toIncorporate = added
		}
		if wasAdded {
			h.c.onNewConstraintOrForkPoint()
			for _, referenced := range extractAllContainingTypeVariables(x, constraint.Type) {
				h.c.recordTypeVariableReferenceInConstraint(v, referenced)
			}
		}
		if toIncorporate != nil {
			k := constraint.Position.Initial.Position.Kind
			isCausedByFixation := k == PosFixVariable || k == PosSemiFixVariable || k == PosProvideDelegateFixation
			h.incorporate(v, toIncorporate, isCausedByFixation)
		}
	}
}

func updateAllowedTypeDepth(c *System, t sema.TypeId) {
	if !c.Components.Features.UseMaxTypeDepthFromInitialConstraints {
		return
	}
	c.updateMaxTypeDepthFromInitialConstraints(c.Ctx().TypeDepth(t))
}

func shouldWeSkipConstraint(x ts.Context, v sema.TypeVarId, constraint *Constraint) bool {
	if constraint.Kind == Equality {
		return false
	}
	t := constraint.Type
	if x.NonClassTypeConstructor(t) == tvConstructor(v) {
		// T? <: T is kept; T <: T(?!) is skipped.
		return !(x.IsMarkedNullable(x.LowerBoundIfFlexible(t)) && constraint.Kind == Lower)
	}
	// T <: Any?
	return constraint.Position.From().IsDeclaredUpperBound() && constraint.Kind == Upper && x.IsNullableAnyMarker(t)
}

func (h *injector) isAllowedType(t sema.TypeId) bool {
	return h.ctx().TypeDepth(t) <= h.c.storage.MaxTypeDepthFromInitialConstraints+allowedDepthDeltaForIncorporation
}

// ------------------------------------------------------------------------------ TypeCheckerStateForConstraintInjector

func (h *injector) addPossibleNewConstraint(v sema.TypeVarId, constraint *Constraint) {
	if len(h.forkPointStack) != 0 {
		if len(h.forkPointBranchStack) == 0 {
			panic("inference: constraint has been added not under fork {...} call")
		}
		i := len(h.forkPointBranchStack) - 1
		h.forkPointBranchStack[i] = append(h.forkPointBranchStack[i], varConstraint{v, constraint})
		return
	}
	if h.possibleNewConstraints == nil && h.spareConstraints != nil {
		h.possibleNewConstraints, h.spareConstraints = h.spareConstraints, nil
	}
	h.possibleNewConstraints = append(h.possibleNewConstraints, varConstraint{v, constraint})
	h.hasPossibleNew = true
}

// runIsSubtypeOf is runIsSubtypeOf(lowerType, upperType, shouldTryUseDifferentFlexibilityForUpperType,
// isFromNullabilityConstraint).
func (h *injector) runIsSubtypeOf(lower, upper sema.TypeId, tryDifferentFlexibility, isFromNullabilityConstraint bool) {
	if ts.IsSubtypeOfFull(h.st, lower, upper, isFromNullabilityConstraint) {
		return
	}
	x := h.ctx()
	if tryDifferentFlexibility && x.IsRigidType(upper) {
		// Needed to solve constraint systems when flexibility isn't propagated through a type
		// variable (please don't reuse this logic).
		flexibleUpper := x.CreateTrivialFlexibleTypeOrSelf(upper)
		if !ts.IsSubtypeOfFull(h.st, lower, flexibleUpper, isFromNullabilityConstraint) {
			h.c.AddError(&ConstraintSystemError{Kind: ErrNewConstraintError, LowerType: lower, UpperType: flexibleUpper, Position: h.position})
		}
		return
	}
	h.c.AddError(&ConstraintSystemError{Kind: ErrNewConstraintError, LowerType: lower, UpperType: upper, Position: h.position})
}

// isMyTypeVariable is isMyTypeVariable(type) for a rigid type.
func (h *injector) isMyTypeVariable(t sema.TypeId) bool {
	x := h.ctx()
	v, ok := asTypeVariable(x.UnwrapStubTypeVariableConstructor(x.TypeConstructorRigid(t)))
	return ok && h.c.storage.AllTypeVariables.Has(v)
}

// anyBoundIsMyTypeVariable is KotlinTypeMarker.anyBound(::isMyTypeVariable).
func (h *injector) anyBoundIsMyTypeVariable(t sema.TypeId) bool {
	if k := t.Kind(); k == sema.KFlexible || k == sema.KDynamic {
		d := t.Value()
		return h.isMyTypeVariable(d.Lower) || h.isMyTypeVariable(d.Upper)
	}
	return h.isMyTypeVariable(t)
}

func (h *injector) typeVariableOfConstructor(tc ts.TypeConstructor) sema.TypeVarId {
	u := h.ctx().UnwrapStubTypeVariableConstructor(tc)
	if v, ok := asTypeVariable(u); ok && h.c.storage.AllTypeVariables.Has(v) {
		return v
	}
	panic(fmt.Sprintf("inference: should by type variableConstructor: %v", u))
}

func (h *injector) addConstraint(tc ts.TypeConstructor, t sema.TypeId, kind ConstraintKind, isFromNullabilityConstraint, isNoInfer bool) {
	v := h.typeVariableOfConstructor(tc)
	h.addNewIncorporatedConstraint(v, t, constraintContext{kind: kind, derivedFrom: h.currentDerivedFromSet,
		isNullabilityConstraint: isFromNullabilityConstraint, isNoInfer: isNoInfer})
}

func (h *injector) addUpperConstraint(tc ts.TypeConstructor, super sema.TypeId, isNoInfer bool) {
	h.addConstraint(tc, super, Upper, false, isNoInfer)
}

func (h *injector) addLowerConstraint(tc ts.TypeConstructor, sub sema.TypeId, isFromNullabilityConstraint, isNoInfer bool) {
	h.addConstraint(tc, sub, Lower, isFromNullabilityConstraint, isNoInfer)
}

func (h *injector) isCapturedTypeFromSubtyping(t sema.TypeId) bool {
	if t.Kind() != sema.KCaptured {
		return false
	}
	switch t.Value().Constructor.Data().CaptureStatus {
	case sema.CaptureFromExpression:
		return false
	case sema.CaptureForSubtyping:
		return true
	}
	panic(fmt.Sprintf("inference: captured type for incorporation shouldn't escape from incorporation: %s\n%s", sema.RenderType(t), h.renderBaseConstraint()))
}

// processNewInitialConstraintFromIncorporation is processNewInitialConstraintFromIncorporation
// (ConstraintIncorporator.Context).
func (h *injector) processNewInitialConstraintFromIncorporation(lower, upper sema.TypeId, tryDifferentFlexibility bool, newDerivedFrom DerivedFrom,
	isFromNullabilityConstraint, isFromDeclaredUpperBound, isNoInfer bool) {
	// Trivial incorporated constraints are not checked.
	if lower == upper {
		return
	}
	if !h.c.Components.Features.UseMaxTypeDepthFromInitialConstraints || (h.isAllowedType(lower) && h.isAllowedType(upper)) {
		// No immediate recursive incorporation happens.
		h.currentDerivedFromSet = newDerivedFrom
		h.isIncorporatingConstraintFromDeclaredUpperBound = isFromDeclaredUpperBound
		h.isIncorporatingConstraintFromNoInfer = isNoInfer
		h.runIsSubtypeOf(lower, upper, tryDifferentFlexibility, isFromNullabilityConstraint)
		h.currentDerivedFromSet = nil
		h.isIncorporatingConstraintFromDeclaredUpperBound = false
		h.isIncorporatingConstraintFromNoInfer = false
	}
}

// addNewIncorporatedConstraint is addNewIncorporatedConstraint(typeVariable, type, constraintContext).
func (h *injector) addNewIncorporatedConstraint(v sema.TypeVarId, t sema.TypeId, cc constraintContext) {
	x := h.ctx()
	target := t
	if x.IsUninferredParameter(target) {
		// There already should be an error: no point in reporting one more.
		return
	}
	if x.IsError(target) {
		h.c.AddError(&ConstraintSystemError{Kind: ErrConstrainingTypeIsError, TypeVariable: v, ConstraintType: target, Position: h.position})
		return
	}
	if x.Contains(t, h.isCapturedTypeFromSubtyping) {
		a := h.c.Components.Approximator
		approximated := false
		conf := ts.Conf{Kind: ts.ConfSubtypeCapturedTypesApproximation}
		// TypeVariable <: type -> if TypeVariable <: subType => TypeVariable <: type
		if cc.kind == Upper {
			if sub, ok := a.ApproximateToSubTypeInInference(t, conf); ok {
				target, approximated = sub, true
			}
		}
		if cc.kind == Lower {
			if super, ok := a.ApproximateToSuperTypeInInference(t, conf); ok {
				target, approximated = super, true
			}
		}
		if !approximated {
			h.c.AddError(&ConstraintSystemError{Kind: ErrCapturedTypeFromSubtyping, TypeVariable: v, ConstraintType: t,
				Pos: ConstraintPosition{Kind: PosIncorporation, Incorporation: h.position}})
			return
		}
	}
	position := h.position
	if h.isIncorporatingConstraintFromDeclaredUpperBound {
		position = IncorporationConstraintPosition{Initial: h.position.Initial, FromDeclaredUpperBound: true}
	}
	h.addPossibleNewConstraint(v, newConstraint(h.c.arena, cc.kind, target, position, cc.derivedFrom, cc.isNullabilityConstraint,
		cc.isNoInfer || h.isIncorporatingConstraintFromNoInfer, cc.inputTypePositionBeforeIncorporation))
}

// variablesWithConstraintsContainingGivenTypeVariable is
// getVariablesWithConstraintsContainingGivenTypeVariable (a snapshot).
func (h *injector) variablesWithConstraintsContainingGivenTypeVariable(v sema.TypeVarId) []sema.TypeVarId {
	deps, ok := h.c.storage.TypeVariableDependencies.Get(v)
	if !ok {
		return nil
	}
	var out []sema.TypeVarId
	for _, d := range deps.Items() {
		if h.c.storage.NotFixed.Has(d) {
			out = append(out, d)
		}
	}
	return out
}

// typeVariable is getTypeVariable(typeConstructor): fails if the variable is already fixed.
func (h *injector) typeVariable(tc ts.TypeConstructor) (sema.TypeVarId, bool) {
	v, ok := asTypeVariable(tc)
	if !ok || !h.c.storage.AllTypeVariables.Has(v) {
		return 0, false
	}
	if !h.c.storage.NotFixed.Has(v) {
		h.fixedTypeVariable(v)
	}
	return v, true
}

// constraintsForVariable is getConstraintsForVariable(typeVariable): fails if fixed.
func (h *injector) constraintsForVariable(v sema.TypeVarId) *ConstraintList {
	vwc, ok := h.c.storage.NotFixed.Get(v)
	if !ok {
		h.fixedTypeVariable(v)
	}
	return vwc.Constraints()
}

func (h *injector) fixedTypeVariable(v sema.TypeVarId) {
	panic(fmt.Sprintf("inference: type variable %s should not be fixed!\n%s", v.Data().DebugName, h.renderBaseConstraint()))
}

func (h *injector) renderBaseConstraint() string {
	return fmt.Sprintf("Base constraint: %s <: %s from position: %v", sema.RenderType(h.baseLowerType), sema.RenderType(h.baseUpperType), h.position)
}

// ------------------------------------------------------------------------------ TypeCheckerStateForConstraintSystem (hooks)

func (h *injector) GetLowerCapturedTypePolicy(_ *ts.TypeCheckerState, sub, superCaptured sema.TypeId) ts.LowerCapturedTypePolicy {
	x := h.ctx()
	if h.isMyTypeVariable(sub) {
		cc, ok := x.AsCapturedType(superCaptured)
		if !ok {
			panic("inference: captured super type expected")
		}
		p := x.Projection(cc)
		if pt, ok := p.TypeOrNone(); ok && p.Kind == sema.ProjIn {
			if r, ok := x.AsRigidType(pt); ok && h.isMyTypeVariable(r) {
				return ts.CheckOnlyLower
			}
		}
		return ts.SkipLower
	}
	if x.Contains(sub, h.anyBoundIsMyTypeVariable) {
		return ts.CheckOnlyLower
	}
	return ts.CheckSubtypeAndLower
}

func (h *injector) AddSubtypeConstraint(_ *ts.TypeCheckerState, sub, sup sema.TypeId, isFromNullabilityConstraint bool) (bool, bool) {
	x := h.ctx()
	isNoInfer := h.isTypeVariableWithNoInfer(sub) || h.isTypeVariableWithNoInfer(sup)
	// isK2: NoInfer constraints are kept (marked).
	hasExact := h.isTypeVariableWithExact(sub) || h.isTypeVariableWithExact(sup)
	// Annotations are stripped: incorporation must not be affected by them.
	mySub, mySuper := sub, sup
	if hasExact {
		if t, ok := extractTypeForProjectedType(x, sub, true); ok {
			mySub = t
		} else {
			mySub = x.RemoveExactAnnotation(sub)
		}
		if t, ok := extractTypeForProjectedType(x, sup, false); ok {
			mySuper = t
		} else {
			mySuper = x.RemoveExactAnnotation(sup)
		}
	}
	r, handled := h.internalAddSubtypeConstraint(mySub, mySuper, isFromNullabilityConstraint, isNoInfer)
	if !hasExact {
		return r, handled
	}
	r2, handled2 := h.internalAddSubtypeConstraint(mySuper, mySub, isFromNullabilityConstraint, isNoInfer)
	if !handled && !handled2 {
		return false, false
	}
	return (!handled || r) && (!handled2 || r2), true
}

func (h *injector) RunForEquality(s *ts.TypeCheckerState, _, _ sema.TypeId, block func(*ts.TypeCheckerState) bool) bool {
	return block(s)
}

func (h *injector) CustomIsSubtypeOf(*ts.TypeCheckerState, sema.TypeId, sema.TypeId) (bool, bool) {
	return false, false
}

// RunForkingPoint is TypeCheckerStateForConstraintInjector.runForkingPoint (allowForking is
// always true in K2: isForcedAllowForkingInferenceSystem).
func (h *injector) RunForkingPoint(s *ts.TypeCheckerState, count int, fork func(*ts.TypeCheckerState, int) bool) bool {
	h.forkPointStack = append(h.forkPointStack, nil)
	anySuccessful := false
	for i := range count {
		h.forkPointBranchStack = append(h.forkPointBranchStack, nil)
		if fork(s, i) {
			anySuccessful = true
		}
		branch := h.forkPointBranchStack[len(h.forkPointBranchStack)-1]
		h.forkPointBranchStack = h.forkPointBranchStack[:len(h.forkPointBranchStack)-1]
		if len(branch) != 0 {
			// .toSet(): pairs compare by variable and Constraint.equals.
			set := make(ForkPointBranchDescription, 0, len(branch))
			for _, vc := range branch {
				if !slices.ContainsFunc(set, func(o varConstraint) bool { return o.Var == vc.Var && o.Constraint.upstreamEquals(vc.Constraint) }) {
					set = append(set, vc)
				}
			}
			top := len(h.forkPointStack) - 1
			h.forkPointStack[top] = append(h.forkPointStack[top], set)
		}
	}
	sets := h.forkPointStack[len(h.forkPointStack)-1]
	h.forkPointStack = h.forkPointStack[:len(h.forkPointStack)-1]
	switch len(sets) {
	case 0:
		return anySuccessful
	case 1:
		processGivenForkPointBranchConstraints(h.c, sets[0], h.position)
		return anySuccessful
	}
	h.forkPointsData = append(h.forkPointsData, sets)
	if h.c.Components.Features.ForkIsNotSuccessfulWhenNoBranchIsSuccessful {
		return anySuccessful
	}
	return true
}

func (h *injector) isTypeVariableWithExact(t sema.TypeId) bool {
	return h.ctx().HasExactAnnotation(t) && h.anyBoundIsMyTypeVariable(t)
}

func (h *injector) isTypeVariableWithNoInfer(t sema.TypeId) bool {
	return h.ctx().HasNoInferAnnotation(t) && h.anyBoundIsMyTypeVariable(t)
}

func extractTypeForProjectedType(x ts.Context, t sema.TypeId, out bool) (sema.TypeId, bool) {
	rigid, ok := x.AsRigidType(t)
	if !ok {
		return 0, false
	}
	cc, ok := x.AsCapturedTypeUnwrappingDnn(rigid)
	if !ok {
		return 0, false
	}
	p := x.Projection(cc)
	pt, ok := p.TypeOrNone()
	if !ok {
		if out {
			supertypes := x.Supertypes(x.TypeConstructorRigid(rigid))
			if len(supertypes) == 0 {
				return x.NullableAnyType(), true
			}
			return x.IntersectTypes(supertypes), true
		}
		l := x.LowerType(cc)
		return l, l != 0
	}
	switch p.Kind {
	case sema.ProjIn:
		if !out {
			if l := x.LowerType(cc); l != 0 {
				return l, true
			}
			return pt, true
		}
	case sema.ProjOut:
		if out {
			return pt, true
		}
	}
	return 0, false
}

func (h *injector) internalAddSubtypeConstraint(sub, super sema.TypeId, isFromNullabilityConstraint, isNoInfer bool) (bool, bool) {
	answer, hasAnswer := false, false
	if h.anyBoundIsMyTypeVariable(super) {
		answer, hasAnswer = h.simplifyLowerConstraint(super, sub, isNoInfer, isFromNullabilityConstraint), true
	}
	if h.anyBoundIsMyTypeVariable(sub) {
		return h.simplifyUpperConstraint(sub, super, isNoInfer) && (!hasAnswer || answer), true
	}
	if it, ok := h.extractTypeVariableForSubtype(sub, super, isNoInfer); ok {
		return h.simplifyUpperConstraint(it, super, isNoInfer) && (!hasAnswer || answer), true
	}
	if r, ok := h.simplifyConstraintForPossibleIntersectionSubType(sub, super, isNoInfer); ok {
		return r, true
	}
	return answer, hasAnswer
}

// extractTypeVariableForSubtype extracts a type variable only from a type like Captured(out T).
func (h *injector) extractTypeVariableForSubtype(sub, super sema.TypeId, isNoInfer bool) (sema.TypeId, bool) {
	x := h.ctx()
	cc, ok := x.RigidAsCapturedTypeUnwrappingDnn(sub)
	if !ok {
		return 0, false
	}
	p := x.Projection(cc)
	pt, ok := p.TypeOrNone()
	if !ok {
		return 0, false
	}
	switch p.Kind {
	case sema.ProjIn:
		t, ok := x.AsRigidType(pt)
		if ok && h.isMyTypeVariable(t) {
			h.simplifyLowerConstraint(t, super, isNoInfer, false)
			if superRigid, ok := x.AsRigidType(super); ok && h.isMyTypeVariable(superRigid) {
				h.addLowerConstraint(x.TypeConstructor(super), x.NullableAnyType(), false, isNoInfer)
			}
		}
		return 0, false
	case sema.ProjOut:
		if k := pt.Kind(); k == sema.KFlexible || k == sema.KDynamic {
			if l := pt.Value().Lower; h.isMyTypeVariable(l) {
				return l, true
			}
			return 0, false
		}
		if h.isMyTypeVariable(pt) {
			return pt, true
		}
	}
	return 0, false
}

// simplifyLowerConstraint is simplifyLowerConstraint(typeVariable, subType, isNoInfer,
// isFromNullabilityConstraint):
//
//   - Foo <: T -- leave as is
//   - Foo <: T? -- Foo & Any <: T (or a fork with Foo <: T)
//   - Foo <: T! -- Foo! <: T; Foo? <: T! -- Foo? <: T; (Foo..Bar) <: T! -- (Foo!! .. Bar) <: T
//   - Foo? <: T & Any => ERROR (for K2 only); Foo <: T & Any => Foo <: T
func (h *injector) simplifyLowerConstraint(typeVariable, sub sema.TypeId, isNoInfer, isFromNullabilityConstraint bool) bool {
	x := h.ctx()
	// Only compared with type variable constructors.
	subConstructor := x.NonClassTypeConstructor(sub)
	var lowerConstraint sema.TypeId
	if k := typeVariable.Kind(); k == sema.KFlexible || k == sema.KDynamic {
		switch {
		case !x.IsRigidType(sub):
			// (Foo..Bar) <: T! -- (Foo!! .. Bar) <: T
			lowerConstraint = x.MakeLowerBoundDefinitelyNotNullOrNotNull(sub)
		case !x.IsMarkedNullable(sub):
			// Foo <: T! -- Foo! <: T
			lowerConstraint = x.CreateTrivialFlexibleTypeOrSelf(sub)
		default:
			// Foo? <: T! -- Foo? <: T
			lowerConstraint = sub
		}
	} else {
		switch {
		case x.IsDefinitelyNotNullType(typeVariable) && subConstructor.Kind != ts.TCTypeVariable && !ts.IsSubtypeOfAnyCtx(x, sub):
			// Foo? (any type which cannot be used as dispatch receiver because of nullability)
			// <: T & Any => ERROR (for K2 only)
			return false
		case x.IsMarkedNullable(typeVariable):
			v, ok := asTypeVariable(x.TypeConstructor(typeVariable))
			if !ok {
				panic("inference: unexpected type constructor for " + sema.RenderType(typeVariable))
			}
			if subConstructor.Kind == ts.TCTypeVariable || !v.Data().ContainedInInvariantOrContravariantPositions.Load() {
				lowerConstraint = x.MakeDefinitelyNotNullOrNotNull(sub, false)
			} else {
				notNull := x.WithNullability(sub, false)
				if h.addForkPointForDifferentDnnAndMarkedNotNullable(sub, notNull, v, isFromNullabilityConstraint, isNoInfer) {
					return true
				}
				lowerConstraint = notNull
			}
		default:
			// Foo <: T => Foo <: T
			lowerConstraint = sub
		}
	}
	h.addLowerConstraint(x.TypeConstructor(typeVariable), lowerConstraint, isFromNullabilityConstraint, isNoInfer)
	return true
}

// addForkPointForDifferentDnnAndMarkedNotNullable creates a fork point Foo <: T? -->
// (1) Foo <: T | (2) Foo!! <: T (2.1+); the less conservative Foo <: T is preferred.
func (h *injector) addForkPointForDifferentDnnAndMarkedNotNullable(sub, notNullSub sema.TypeId, v sema.TypeVarId, isFromNullabilityConstraint, isNoInfer bool) bool {
	if !h.c.Components.Features.InferenceEnhancementsIn21 {
		return false
	}
	x := h.ctx()
	dnnSub := x.MakeDefinitelyNotNullOrNotNull(sub, false)
	if dnnSub == notNullSub {
		return false
	}
	variants := [2]sema.TypeId{notNullSub, dnnSub}
	h.RunForkingPoint(h.st, len(variants), func(_ *ts.TypeCheckerState, i int) bool {
		h.addLowerConstraint(tvConstructor(v), variants[i], isFromNullabilityConstraint, isNoInfer)
		return true
	})
	return true
}

// simplifyUpperConstraint is simplifyUpperConstraint(typeVariable, superType, isNoInfer):
// T! <: Foo <=> T <: Foo!, T? <: Foo <=> T <: Foo && Nothing? <: Foo, T <: Foo as is,
// T & Any <: Foo <=> T <: Foo?.
func (h *injector) simplifyUpperConstraint(typeVariable, super sema.TypeId, isNoInfer bool) bool {
	x := h.ctx()
	lowerBound := x.LowerBoundIfFlexible(typeVariable)
	newUpper := super
	switch {
	case x.IsDefinitelyNotNullType(lowerBound):
		// T & Any <: Foo <=> T <: Foo?
		newUpper = x.WithNullability(super, true)
	case x.IsFlexible(typeVariable):
		// T..T? <: Foo => T <: Foo! (see KT-88593)
		newUpper = x.CreateTrivialFlexibleTypeOrSelf(super)
	}
	h.addUpperConstraint(x.TypeConstructor(lowerBound), newUpper, isNoInfer)
	// T? <: F (or F! or F?)
	if x.IsMarkedNullable(lowerBound) {
		return h.anyBoundIsMyTypeVariable(newUpper) || ts.IsSubtypeOf(h.st, x.NullableNothingType(), newUpper)
	}
	return true
}

func (h *injector) simplifyConstraintForPossibleIntersectionSubType(sub, super sema.TypeId, isNoInfer bool) (bool, bool) {
	x := h.ctx()
	// An intersection type is never a type alias: no expansion is needed to rule others out.
	tc := x.NonClassTypeConstructor(sub)
	if !x.IsIntersection(tc) {
		return false, false
	}
	var typeVariables, notTypeVariables []sema.TypeId
	for _, t := range x.Supertypes(tc) {
		// TODO: may be we lose flexibility here
		t = x.LowerBoundIfFlexible(t)
		if h.isMyTypeVariable(t) {
			typeVariables = append(typeVariables, t)
		} else {
			notTypeVariables = append(notTypeVariables, t)
		}
	}
	if len(typeVariables) == 0 {
		return false, false
	}
	if len(notTypeVariables) != 0 && ts.IsSubtypeOfCtx(x, x.IntersectTypes(notTypeVariables), super, true) {
		return true, true
	}
	// {Any & T} <: S: if Any isn't a subtype of S, T <: S is wrong; a weaker upper constraint
	// is used.
	target := super
	if slices.ContainsFunc(notTypeVariables, func(t sema.TypeId) bool { return ts.IsSubtypeOfAnyCtx(x, t) }) {
		target = x.WithNullability(super, true)
	}
	for _, t := range typeVariables {
		if !h.simplifyUpperConstraint(t, target, isNoInfer) {
			return false, true
		}
	}
	return true, true
}
