package inference

import (
	"fmt"
	"slices"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// systemState is NewConstraintSystemImpl.State.
type systemState uint8

const (
	stateBuilding systemState = iota
	stateTransaction
	stateFreezed
	stateCompletion
)

// System is NewConstraintSystemImpl (with NewConstraintSystem, ConstraintSystemBuilder,
// ConstraintSystemCompletionContext). FIR only ever uses this implementation, so the
// components take *System directly. The state checks of upstream are debug assertions in the
// Rust port and are not repeated here.
type System struct {
	Components *Components
	// arena allocates the system's constraints and the systems derived from it (nil: the heap).
	arena                                           *Arena
	storage                                         *Storage
	storageData                                     Storage // storage points here
	state                                           systemState
	typeVariablesTransaction                        []sema.TypeVarId
	properTypesCache                                map[sema.TypeId]struct{}
	notProperTypesCache                             map[sema.TypeId]struct{}
	intersectionTypesCache                          []intersectionCacheEntry
	hasContradictionInForks                         int8 // -1: unknown, 0: false, 1: true
	typeVariablesCountedProper                      map[sema.TypeVarId]struct{}
	countedProperActive                             bool
	couldBeResolvedWithUnrestrictedBuilderInference bool
	atCompletionState                               bool
	allowSemiFixationToOtherTypeVariables           bool
	// postponedOnlyInputTypesChecks are postponedComputationsAfterAllVariablesAreFixed (the only
	// computation is the @OnlyInputTypes check of a fixed variable).
	postponedOnlyInputTypesChecks []onlyInputTypesCheck
	// transactionCounts are the constraint counts of the not fixed variables at each open
	// transaction (a stack: transactions of a system nest).
	transactionCounts []variableCount
	// transactionDepth is the number of open transactions.
	transactionDepth int
}

type intersectionCacheEntry struct {
	types []sema.TypeId
	info  *ts.EmptyIntersectionTypeInfo
}

type onlyInputTypesCheck struct {
	variable   *VariableWithConstraints
	resultType sema.TypeId
}

// Transaction is ConstraintSystemTransaction (TransactionState).
type Transaction struct {
	beforeState                        systemState
	beforeInitialConstraintCount       int
	beforeErrorsCount                  int
	beforeMaxTypeDepth                 int
	beforeTypeVariablesTransactionSize int
	// counts are transactionCounts[countsFrom:countsTo] (the counts of the not fixed variables).
	countsFrom, countsTo int
	// depth is the nesting depth of the transaction (its token: closing checks it is the
	// innermost open one, also when it recorded no counts).
	depth                              int
	beforeConstraintsFromAllForks      int
	beforeHasContradictionInForksCache int8
}

func newSystem(c *Components, a *Arena) *System {
	// The proper type caches are created on first use (most systems never ask).
	// The storage lives in the system (one allocation per candidate system).
	s := a.system()
	s.Components, s.arena, s.hasContradictionInForks = c, a, -1
	s.storageData.MaxTypeDepthFromInitialConstraints = 1
	s.storage = &s.storageData
	return s
}

func (s *System) Ctx() ts.Context { return s.Components.Ctx }

// Arena is the arena the system allocates in (nil: the heap); systems derived from this one
// should be created in it.
func (s *System) Arena() *Arena { return s.arena }

// WithTypeVariablesThatAreCountedAsProperTypes is withTypeVariablesThatAreCountedAsProperTypes.
func (s *System) WithTypeVariablesThatAreCountedAsProperTypes(vars map[sema.TypeVarId]struct{}, allowSemiFixation bool, block func()) {
	// The meaning of "proper type" changes temporarily.
	clear(s.properTypesCache)
	clear(s.notProperTypesCache)
	previous := s.allowSemiFixationToOtherTypeVariables
	if s.countedProperActive {
		panic("inference: nested withTypeVariablesThatAreCountedAsProperTypes calls")
	}
	s.typeVariablesCountedProper, s.countedProperActive = vars, true
	s.allowSemiFixationToOtherTypeVariables = allowSemiFixation
	block()
	s.allowSemiFixationToOtherTypeVariables = previous
	s.typeVariablesCountedProper, s.countedProperActive = nil, false
	clear(s.properTypesCache)
	clear(s.notProperTypesCache)
}

func (s *System) Errors() []*ConstraintSystemError { return s.storage.Errors }

// AsReadOnlyStorage is asReadOnlyStorage(): the system is not mutated through the builder
// afterwards.
func (s *System) AsReadOnlyStorage() *Storage {
	if s.Components.Features.ConsiderForkPointsWhenCheckingContradictions && s.AreThereContradictionsInForks() {
		// With contradictions already, all the forks may be applied: the CS is failed anyway.
		s.ResolveForkPointsConstraints()
	}
	s.state = stateFreezed
	return s.storage
}

// AsConstraintSystemCompleterContext is asConstraintSystemCompleterContext().
func (s *System) AsConstraintSystemCompleterContext() *System {
	s.atCompletionState = true
	return s
}

// RegisterVariable is registerVariable(variable).
func (s *System) RegisterVariable(v sema.TypeVarId) {
	s.transactionRegisterVariable(v)
	if !s.storage.AllTypeVariables.Add(v) {
		panic("inference: type variable already registered: " + v.Data().DebugName.String())
	}
	// A new variable can make a type cached as proper (one already mentioning it) not proper.
	clear(s.notProperTypesCache)
	clear(s.properTypesCache)
	s.storage.NotFixed.Put(v, newVariableWithConstraints(s.arena, v, nil))
}

// RegisterTypeVariableIfNotPresent is registerTypeVariableIfNotPresent(typeVariable).
func (s *System) RegisterTypeVariableIfNotPresent(v sema.TypeVarId) {
	if !s.storage.AllTypeVariables.Has(v) {
		s.RegisterVariable(v)
	}
}

func (s *System) MarkPostponedVariable(v sema.TypeVarId) {
	s.storage.PostponedTypeVariables = append(s.storage.PostponedTypeVariables, v)
}

func (s *System) MarkCouldBeResolvedWithUnrestrictedBuilderInference() {
	s.couldBeResolvedWithUnrestrictedBuilderInference = true
}

func (s *System) CouldBeResolvedWithUnrestrictedBuilderInference() bool {
	return s.couldBeResolvedWithUnrestrictedBuilderInference
}

func (s *System) UnmarkPostponedVariable(v sema.TypeVarId) {
	if i := slices.Index(s.storage.PostponedTypeVariables, v); i >= 0 {
		s.storage.PostponedTypeVariables = slices.Delete(s.storage.PostponedTypeVariables, i, i+1)
	}
}

func (s *System) RemovePostponedVariables() {
	s.storage.PostponedTypeVariables = s.storage.PostponedTypeVariables[:0]
}

// SubstituteFixedVariables is substituteFixedVariables(substitutor).
func (s *System) SubstituteFixedVariables(sub ts.Substitutor) {
	c := s.Ctx()
	vs := s.storage.Fixed.Values()
	for i := range vs {
		vs[i] = ts.SubstituteOrSelf(sub, c, vs[i])
	}
}

func (s *System) PutBuiltFunctionalExpectedTypeForPostponedArgumentByPath(top sema.TypeVarId, path []PathElement, t sema.TypeId) {
	b := s.storage.builtTypes()
	for i := range b.byTopLevel {
		e := &b.byTopLevel[i]
		if e.key.Var == top && pathEqual(e.key.Path, path) {
			e.t = t
			return
		}
	}
	b.byTopLevel = append(b.byTopLevel, builtFunctionalType{builtFunctionalTypeKey{top, path}, t})
}

func (s *System) PutBuiltFunctionalExpectedTypeForPostponedArgument(v sema.TypeVarId, t sema.TypeId) {
	s.storage.builtTypes().byExpected.Put(v, t)
}

func (s *System) BuiltFunctionalExpectedTypeForPostponedArgumentByPath(top sema.TypeVarId, path []PathElement) (sema.TypeId, bool) {
	if s.storage.built == nil {
		return 0, false
	}
	for _, e := range s.storage.built.byTopLevel {
		if e.key.Var == top && pathEqual(e.key.Path, path) {
			return e.t, true
		}
	}
	return 0, false
}

func (s *System) BuiltFunctionalExpectedTypeForPostponedArgument(v sema.TypeVarId) (sema.TypeId, bool) {
	if s.storage.built == nil {
		return 0, false
	}
	return s.storage.built.byExpected.Get(v)
}

// AddSubtypeConstraint is addSubtypeConstraint(lowerType, upperType, position).
func (s *System) AddSubtypeConstraint(lower, upper sema.TypeId, position ConstraintPosition) {
	addInitialSubtypeConstraint(s, lower, upper, position)
}

// AddEqualityConstraint is addEqualityConstraint(a, b, position).
func (s *System) AddEqualityConstraint(a, b sema.TypeId, position ConstraintPosition) {
	addInitialEqualityConstraint(s, a, b, position)
}

// ------------------------------------------------------------- transactions

func (s *System) transactionRegisterVariable(v sema.TypeVarId) {
	if s.state != stateTransaction || s.storage.AllTypeVariables.Has(v) {
		return
	}
	s.typeVariablesTransaction = append(s.typeVariablesTransaction, v)
}

// PrepareTransaction is prepareTransaction().
func (s *System) PrepareTransaction() Transaction {
	from := len(s.transactionCounts)
	for i, k := range s.storage.NotFixed.Keys() {
		s.transactionCounts = append(s.transactionCounts, variableCount{k, s.storage.NotFixed.Values()[i].RawConstraintsCount()})
	}
	s.transactionDepth++
	t := Transaction{s.state, len(s.storage.InitialConstraints), len(s.storage.Errors), s.storage.MaxTypeDepthFromInitialConstraints,
		len(s.typeVariablesTransaction), from, len(s.transactionCounts), s.transactionDepth, len(s.storage.ConstraintsFromAllForkPoints), s.hasContradictionInForks}
	s.state = stateTransaction
	return t
}

// CloseTransaction is ConstraintSystemTransaction.closeTransaction().
func (s *System) CloseTransaction(t Transaction) {
	s.checkInnermostTransaction(t)
	// The variables registered by a transaction nested in another one stay in the log: a
	// rollback of the outer transaction removes them too.
	if t.beforeState != stateTransaction {
		s.typeVariablesTransaction = s.typeVariablesTransaction[:t.beforeTypeVariablesTransactionSize]
	}
	s.popTransactionCounts(t)
	s.state = t.beforeState
}

// variableCount is the constraint count of a variable when a transaction was prepared.
type variableCount struct {
	v     sema.TypeVarId
	count int
}

// checkInnermostTransaction panics unless t is the innermost open transaction (before closing or
// rolling back changes anything).
func (s *System) checkInnermostTransaction(t Transaction) {
	if s.transactionDepth != t.depth || len(s.transactionCounts) != t.countsTo {
		panic("inference: transactions of a system closed out of order")
	}
}

// popTransactionCounts drops the counts of t, the innermost open transaction.
func (s *System) popTransactionCounts(t Transaction) {
	s.transactionCounts = s.transactionCounts[:t.countsFrom]
	s.transactionDepth--
}

// RollbackTransaction is ConstraintSystemTransaction.rollbackTransaction().
func (s *System) RollbackTransaction(t Transaction) {
	s.checkInnermostTransaction(t)
	if added := s.typeVariablesTransaction[t.beforeTypeVariablesTransactionSize:]; len(added) != 0 {
		for _, v := range added {
			s.storage.AllTypeVariables.Remove(v)
			s.storage.NotFixed.Remove(v)
		}
		// Types mentioning the removed variables are proper again.
		clear(s.notProperTypesCache)
		clear(s.properTypesCache)
	}
	s.storage.MaxTypeDepthFromInitialConstraints = t.beforeMaxTypeDepth
	s.storage.Errors = truncate(s.storage.Errors, t.beforeErrorsCount)
	s.storage.ConstraintsFromAllForkPoints = truncate(s.storage.ConstraintsFromAllForkPoints, t.beforeConstraintsFromAllForks)
	counts := s.transactionCounts[t.countsFrom:t.countsTo]
	for i, v := range s.storage.NotFixed.Values() {
		// The variables keep their order (later ones are removed above): the count of a
		// variable is at its index unless one before it was removed meanwhile.
		j := i
		if j >= len(counts) || counts[j].v != v.TypeVariable {
			j = slices.IndexFunc(counts, func(c variableCount) bool { return c.v == v.TypeVariable })
		}
		if j >= 0 {
			v.removeLastConstraints(counts[j].count)
		}
	}
	s.popTransactionCounts(t)
	s.storage.InitialConstraints = truncate(s.storage.InitialConstraints, t.beforeInitialConstraintCount)
	s.hasContradictionInForks = t.beforeHasContradictionInForksCache
	s.typeVariablesTransaction = s.typeVariablesTransaction[:t.beforeTypeVariablesTransactionSize]
	s.state = t.beforeState
}

func truncate[T any](xs []*T, n int) []*T {
	if n >= len(xs) {
		return xs
	}
	clear(xs[n:])
	return xs[:n]
}

// RunTransaction is runTransaction { ... }: the operations are kept if runOperations returns
// true.
func (s *System) RunTransaction(runOperations func() bool) bool {
	t := s.PrepareTransaction()
	if runOperations() {
		s.CloseTransaction(t)
		return true
	}
	s.RollbackTransaction(t)
	return false
}

func (s *System) addConstraint(lower, upper sema.TypeId, position ConstraintPosition, kind ConstraintKind) {
	switch kind {
	case Lower:
		s.AddSubtypeConstraint(lower, upper, position)
	case Upper:
		s.AddSubtypeConstraint(upper, lower, position)
	default:
		s.AddEqualityConstraint(lower, upper, position)
	}
}

func (s *System) addConstraintIfCompatible(lower, upper sema.TypeId, position ConstraintPosition, kind ConstraintKind) bool {
	return s.RunTransaction(func() bool {
		if !s.HasContradiction() {
			s.addConstraint(lower, upper, position, kind)
		}
		return !s.HasContradiction()
	})
}

// AddSubtypeConstraintIfCompatible is addSubtypeConstraintIfCompatible.
func (s *System) AddSubtypeConstraintIfCompatible(lower, upper sema.TypeId, position ConstraintPosition) bool {
	return s.addConstraintIfCompatible(lower, upper, position, Lower)
}

// AddEqualityConstraintIfCompatible is addEqualityConstraintIfCompatible.
func (s *System) AddEqualityConstraintIfCompatible(lower, upper sema.TypeId, position ConstraintPosition) bool {
	return s.addConstraintIfCompatible(lower, upper, position, Equality)
}

func (s *System) isConstraintCompatible(lower, upper sema.TypeId, kind ConstraintKind) bool {
	compatible := false
	s.RunTransaction(func() bool {
		if !s.HasContradiction() {
			// The position is irrelevant: the constraint is always rolled back.
			s.addConstraint(lower, upper, Position(PosSimpleConstraintSystem), kind)
		}
		compatible = !s.HasContradiction()
		return false
	})
	return compatible
}

func (s *System) IsSubtypeConstraintCompatible(lower, upper sema.TypeId) bool {
	return s.isConstraintCompatible(lower, upper, Lower)
}

func (s *System) IsEqualityConstraintCompatible(lower, upper sema.TypeId) bool {
	return s.isConstraintCompatible(lower, upper, Equality)
}

// HasContradiction is hasContradiction: since 2.2 (ConsiderForkPointsWhenCheckingContradictions)
// all forks must be resolvable too.
func (s *System) HasContradiction() bool {
	if s.storage.HasContradiction() {
		return true
	}
	return s.Components.Features.ConsiderForkPointsWhenCheckingContradictions && s.AreThereContradictionsInForks()
}

// ------------------------------------------------------------- other systems

// AddOuterSystem is addOuterSystem(outerSystem).
func (s *System) AddOuterSystem(outer *Storage) {
	if s.storage.UsesOuterCS {
		panic("inference: outer system added twice")
	}
	s.storage.UsesOuterCS = true
	s.storage.OuterSystemVariablesPrefixSize = outer.AllTypeVariables.Len()
	s.doAddOtherSystem(outer, false)
}

// SetBaseSystem is setBaseSystem(baseSystem).
func (s *System) SetBaseSystem(base *Storage) {
	if s.storage.AllTypeVariables.Len() != 0 {
		panic("inference: base system set on a non-empty system")
	}
	s.storage.UsesOuterCS = base.UsesOuterCS
	s.storage.OuterSystemVariablesPrefixSize = base.OuterSystemVariablesPrefixSize
	s.AddOtherSystem(base)
}

// PrepareForGlobalCompletion is prepareForGlobalCompletion().
func (s *System) PrepareForGlobalCompletion() { s.storage.OuterSystemVariablesPrefixSize = 0 }

// AddOtherSystem is addOtherSystem(otherSystem).
func (s *System) AddOtherSystem(other *Storage) {
	if other.UsesOuterCS && s.storage.UsesOuterCS && s.storage.OuterSystemVariablesPrefixSize != other.OuterSystemVariablesPrefixSize {
		panic(fmt.Sprintf("inference: expected to be %d, but %d found", other.OuterSystemVariablesPrefixSize, s.storage.OuterSystemVariablesPrefixSize))
	}
	s.doAddOtherSystem(other, false)
}

// MergeOtherSystem is mergeOtherSystem(otherSystem) (overload resolution by lambda return type).
func (s *System) MergeOtherSystem(other *Storage) { s.doAddOtherSystem(other, true) }

// ReplaceContentWith is replaceContentWith(otherSystem): other is a superset of this system.
func (s *System) ReplaceContentWith(other *Storage) {
	s.storage.NotFixed.Clear()
	s.storage.TypeVariableDependencies.Clear()
	s.storage.InitialConstraints = s.storage.InitialConstraints[:0]
	s.storage.Errors = s.storage.Errors[:0]
	s.storage.ConstraintsFromAllForkPoints = s.storage.ConstraintsFromAllForkPoints[:0]
	s.doAddOtherSystem(other, false)
}

func addAllDistinct[T any](this []*T, other []*T) []*T {
	for _, x := range other {
		if !slices.Contains(this, x) {
			this = append(this, x)
		}
	}
	return this
}

func (s *System) doAddOtherSystem(other *Storage, merge bool) {
	if other.AllTypeVariables.Len() != 0 {
		for _, v := range other.AllTypeVariables.Items() {
			s.transactionRegisterVariable(v)
		}
		for _, v := range other.AllTypeVariables.Items() {
			s.storage.AllTypeVariables.Add(v)
		}
		clear(s.notProperTypesCache)
	}
	if len(other.ApproximatorCaches) != 0 && s.storage.ApproximatorCaches == nil {
		s.storage.ApproximatorCaches = ts.ApproximatorCaches{}
	}
	for k, v := range other.ApproximatorCaches {
		cache, ok := s.storage.ApproximatorCaches[k]
		if !ok {
			cache = ts.NewApproximatorCache()
			s.storage.ApproximatorCaches[k] = cache
		}
		cache.MergeFrom(v)
	}
	for i, v := range other.NotFixed.Keys() {
		constraints := other.NotFixed.Values()[i]
		var n *VariableWithConstraints
		if previous, ok := s.storage.NotFixed.Get(v); merge && ok {
			n = mergeOf(s.arena, previous, constraints)
		} else {
			n = copyOf(s.arena, constraints)
		}
		s.storage.NotFixed.Put(v, n)
	}
	for i, v := range other.TypeVariableDependencies.Keys() {
		refs := other.TypeVariableDependencies.Values()[i]
		if existing, ok := s.storage.TypeVariableDependencies.Get(v); merge && ok {
			for _, r := range refs.Items() {
				existing.Add(r)
			}
		} else {
			s.storage.TypeVariableDependencies.Put(v, refs.clone())
		}
	}
	if merge {
		s.storage.InitialConstraints = addAllDistinct(s.storage.InitialConstraints, other.InitialConstraints)
		s.storage.ConstraintsFromAllForkPoints = addAllDistinct(s.storage.ConstraintsFromAllForkPoints, other.ConstraintsFromAllForkPoints)
		s.storage.Errors = addAllDistinct(s.storage.Errors, other.Errors)
	} else {
		s.storage.InitialConstraints = append(s.storage.InitialConstraints, other.InitialConstraints...)
		s.storage.ConstraintsFromAllForkPoints = append(s.storage.ConstraintsFromAllForkPoints, other.ConstraintsFromAllForkPoints...)
		s.storage.Errors = append(s.storage.Errors, other.Errors...)
	}
	s.storage.MaxTypeDepthFromInitialConstraints = max(s.storage.MaxTypeDepthFromInitialConstraints, other.MaxTypeDepthFromInitialConstraints)
	for i, v := range other.Fixed.Keys() {
		s.storage.Fixed.Put(v, other.Fixed.Values()[i])
	}
	// K1-only, so merging isn't important here.
	s.storage.PostponedTypeVariables = append(s.storage.PostponedTypeVariables, other.PostponedTypeVariables...)
	s.hasContradictionInForks = -1
}

// ------------------------------------------------------------- proper types

// IsProperType is isProperType(type).
func (s *System) IsProperType(t sema.TypeId) bool {
	if s.storage.AllTypeVariables.Len() == 0 {
		return true
	}
	if _, ok := s.notProperTypesCache[t]; ok {
		return false
	}
	if _, ok := s.properTypesCache[t]; ok {
		return true
	}
	r := s.isProperTypeImpl(t)
	if r {
		if s.properTypesCache == nil {
			s.properTypesCache = map[sema.TypeId]struct{}{}
		}
		s.properTypesCache[t] = struct{}{}
	} else {
		if s.notProperTypesCache == nil {
			s.notProperTypesCache = map[sema.TypeId]struct{}{}
		}
		s.notProperTypesCache[t] = struct{}{}
	}
	return r
}

func (s *System) isProperTypeImpl(t sema.TypeId) bool {
	c := s.Ctx()
	return !c.Contains(t, func(it sema.TypeId) bool {
		check := it
		if cc, ok := c.RigidAsCapturedTypeUnwrappingDnn(it); ok && c.CaptureStatus(cc) == sema.CaptureFromExpression {
			pt, ok := c.Projection(cc).TypeOrNone()
			if !ok {
				return false
			}
			check = pt
		}
		v, ok := asTypeVariable(c.NonClassTypeConstructor(check))
		if !ok {
			return false
		}
		if _, counted := s.typeVariablesCountedProper[v]; counted && s.countedProperActive {
			return false
		}
		return s.storage.AllTypeVariables.Has(v)
	})
}

// IsTypeVariable is isTypeVariable(type).
func (s *System) IsTypeVariable(t sema.TypeId) bool {
	v, ok := asTypeVariable(s.Ctx().TypeConstructor(t))
	return ok && s.storage.NotFixed.Has(v)
}

func (s *System) IsPostponedTypeVariable(v sema.TypeVarId) bool {
	return slices.Contains(s.storage.PostponedTypeVariables, v)
}

// ------------------------------------------------------------- storage views

func (s *System) AllTypeVariables() []sema.TypeVarId { return s.storage.AllTypeVariables.Items() }
func (s *System) NotFixedTypeVariables() *orderedMap[sema.TypeVarId, *VariableWithConstraints] {
	return &s.storage.NotFixed
}
func (s *System) FixedTypeVariables() *orderedMap[sema.TypeVarId, sema.TypeId] {
	return &s.storage.Fixed
}
func (s *System) PostponedTypeVariables() []sema.TypeVarId { return s.storage.PostponedTypeVariables }
func (s *System) OuterSystemVariablesPrefixSize() int {
	return s.storage.OuterSystemVariablesPrefixSize
}
func (s *System) UsesOuterCS() bool        { return s.storage.UsesOuterCS }
func (s *System) CurrentStorage() *Storage { return s.storage }

// emptyStorage is the storage of a new, frozen system with nothing added: what the base system
// of a call without argument subsystems would hold. Read-only (AddOtherSystem only reads the
// other storage), so it is shared.
var emptyStorage = Storage{MaxTypeDepthFromInitialConstraints: 1}

// EmptyStorage is the storage of an empty frozen system; it must not be modified.
func EmptyStorage() *Storage { return &emptyStorage }

// outerTypeVariables is outerTypeVariables (VariableFixationFinder.Context; nil: none).
func (s *System) outerTypeVariables() map[sema.TypeVarId]struct{} {
	n := s.storage.OuterSystemVariablesPrefixSize
	if n == 0 {
		return nil
	}
	m := make(map[sema.TypeVarId]struct{}, n)
	for _, v := range s.storage.AllTypeVariables.Items()[:n] {
		m[v] = struct{}{}
	}
	return m
}

func (s *System) updateMaxTypeDepthFromInitialConstraints(depth int) {
	s.storage.MaxTypeDepthFromInitialConstraints = max(s.storage.MaxTypeDepthFromInitialConstraints, depth)
}

func (s *System) addInitialConstraint(c *InitialConstraint) {
	s.storage.InitialConstraints = append(s.storage.InitialConstraints, c)
}

// AddError is addError(error).
func (s *System) AddError(e *ConstraintSystemError) { s.storage.Errors = append(s.storage.Errors, e) }

func (s *System) onNewConstraintOrForkPoint() { s.hasContradictionInForks = -1 }

// recordTypeVariableReferenceInConstraint is recordTypeVariableReferenceInConstraint.
func (s *System) recordTypeVariableReferenceInConstraint(owner, referenced sema.TypeVarId) {
	set, ok := s.storage.TypeVariableDependencies.Get(referenced)
	if !ok {
		set = &orderedSet[sema.TypeVarId]{}
		s.storage.TypeVariableDependencies.Put(referenced, set)
	}
	set.Add(owner)
}

// ------------------------------------------------------------- fork points

// ResolveForkPointsConstraints is resolveForkPointsConstraints(): finds a solution consistent
// with some branch of each fork and applies it immediately. The branches of the forks are
// searched together (`(T = Int | T = String)` and `(T = String | T = Boolean)` give
// T = String); when no combination is consistent, each fork applies its first successful branch,
// else its first branch.
func (s *System) ResolveForkPointsConstraints() {
	if len(s.storage.ConstraintsFromAllForkPoints) == 0 {
		return
	}
	all := s.storage.ConstraintsFromAllForkPoints
	s.storage.ConstraintsFromAllForkPoints = nil
	if s.applyConsistentBranches(all) {
		return
	}
	for _, e := range all {
		s.applyTheBestBranchFromForkPoint(e.Data, e.Position)
	}
}

// applyConsistentBranches applies a branch of each fork such that the system has no
// contradiction (backtracking over the branches in order); false leaves the system as it was.
func (s *System) applyConsistentBranches(forks []*ForkPointEntry) bool {
	if len(forks) == 0 {
		return !s.storage.HasContradiction()
	}
	e := forks[0]
	for _, branch := range e.Data {
		if s.RunTransaction(func() bool {
			s.applyForkPointBranch(branch, e.Position)
			return !s.storage.HasContradiction() && s.applyConsistentBranches(forks[1:])
		}) {
			return true
		}
	}
	return false
}

// AreThereContradictionsInForks is areThereContradictionsInForks(): pure, leaves the system as
// it was.
func (s *System) AreThereContradictionsInForks() bool {
	// Before freezing, contradictions are guaranteed to be applied to the regular storage.
	if s.state == stateFreezed || len(s.storage.ConstraintsFromAllForkPoints) == 0 {
		return false
	}
	if s.hasContradictionInForks >= 0 {
		return s.hasContradictionInForks == 1
	}
	all := s.storage.ConstraintsFromAllForkPoints
	s.storage.ConstraintsFromAllForkPoints = nil
	unsuccessful := false
	s.RunTransaction(func() bool {
		unsuccessful = !s.applyConsistentBranches(all)
		return false
	})
	s.storage.ConstraintsFromAllForkPoints = append(s.storage.ConstraintsFromAllForkPoints, all...)
	if unsuccessful {
		s.hasContradictionInForks = 1
	} else {
		s.hasContradictionInForks = 0
	}
	return unsuccessful
}

// applyTheBestBranchFromForkPoint applies the first successful branch if any, otherwise the
// first branch; whether there is a successful branch.
func (s *System) applyTheBestBranchFromForkPoint(data ForkPointData, position IncorporationConstraintPosition) bool {
	for _, branch := range data {
		if s.RunTransaction(func() bool {
			s.applyForkPointBranch(branch, position)
			return !s.storage.HasContradiction()
		}) {
			return true
		}
	}
	s.applyForkPointBranch(data[0], position)
	return false
}

func (s *System) applyForkPointBranch(branch ForkPointBranchDescription, position IncorporationConstraintPosition) {
	processGivenForkPointBranchConstraints(s, branch, position)
	// New fork points constraints might be introduced; they are applied immediately as the
	// system is already resolving them.
	s.ResolveForkPointsConstraints()
}

// ------------------------------------------------------------- fixation

// FixVariable is fixVariable(variable, resultType, position).
func (s *System) FixVariable(v sema.TypeVarId, resultType sema.TypeId, position ConstraintPosition) {
	s.checkInferredEmptyIntersection(v, resultType)
	addInitialEqualityConstraint(s, s.Ctx().TypeVariableDefaultType(v), resultType, position)
	vwc, ok := s.storage.NotFixed.Remove(v)
	if !ok {
		panic("inference: seems that " + v.Data().DebugName.String() + " is being fixed second time")
	}
	if outer := s.outerTypeVariables(); outer != nil {
		if _, ok := outer[v]; ok {
			panic("inference: outer type variables are not assumed to be fixed during nested calls analysis, but " + v.Data().DebugName.String() + " is being fixed")
		}
	}
	c := s.Ctx()
	for _, other := range s.storage.NotFixed.Values() {
		other.removeConstraints(func(x *Constraint) bool { return containsTypeVariable(c, x.Type, v) })
	}
	s.storage.Fixed.Put(v, resultType)
	if hasOnlyInputTypesAttribute(vwc.TypeVariable) {
		s.postponedOnlyInputTypesChecks = append(s.postponedOnlyInputTypesChecks, onlyInputTypesCheck{vwc, resultType})
	}
	if s.storage.NotFixed.Len() == 0 {
		// Upstream runs the computations without removing them.
		checks := s.postponedOnlyInputTypesChecks
		s.postponedOnlyInputTypesChecks = nil
		for _, x := range checks {
			s.checkOnlyInputTypesAnnotation(x.variable, x.resultType)
		}
		s.postponedOnlyInputTypesChecks = checks
	}
}

// EmptyIntersectionTypeKind is getEmptyIntersectionTypeKind(types).
func (s *System) EmptyIntersectionTypeKind(types []sema.TypeId) *ts.EmptyIntersectionTypeInfo {
	for _, e := range s.intersectionTypesCache {
		if slices.Equal(e.types, types) {
			return e.info
		}
	}
	r := ts.ComputeEmptyIntersectionTypeKind(s.Ctx(), types)
	s.intersectionTypesCache = append(s.intersectionTypesCache, intersectionCacheEntry{slices.Clone(types), r})
	return r
}

func (s *System) checkInferredEmptyIntersection(v sema.TypeVarId, resultType sema.TypeId) {
	c := s.Ctx()
	tc := c.TypeConstructor(resultType)
	if !c.IsIntersection(tc) {
		return
	}
	upper := slices.Clone(c.Supertypes(tc))
	// A diagnostic with these incompatible types has already been reported at the resolution
	// stage.
	if len(upper) <= 1 || slices.ContainsFunc(s.storage.Errors, func(e *ConstraintSystemError) bool {
		return e.Kind == ErrInferredEmptyIntersection && slices.Equal(e.IncompatibleTypes, upper)
	}) {
		return
	}
	info := s.EmptyIntersectionTypeKind(upper)
	if info == nil {
		return
	}
	// A completion stage error is always more precise than those of the resolution stage.
	s.storage.Errors = slices.DeleteFunc(s.storage.Errors, func(e *ConstraintSystemError) bool { return e.Kind == ErrInferredEmptyIntersection })
	s.AddError(&ConstraintSystemError{Kind: ErrInferredEmptyIntersection, IsError: info.Kind.IsError(c), IncompatibleTypes: upper,
		CausingTypes: slices.Clone(info.CasingTypes), TypeVariable: v, EmptyKind: info.Kind})
}

func (s *System) substituteAndApproximateIfNecessary(t sema.TypeId, sub *ts.ConeTypeSubstitutorByTypeConstructor, kind ConstraintKind) sema.TypeId {
	c := s.Ctx()
	substituted := t
	if c.Contains(t, func(it sema.TypeId) bool { return c.TypeConstructor(it).Kind == ts.TCTypeVariable }) {
		substituted = ts.SubstituteOrSelf(sub, c, t)
	}
	// The same approximation as ResultTypeResolver does.
	a := s.Components.Approximator
	var r sema.TypeId
	ok := false
	switch kind {
	case Lower:
		r, ok = a.ApproximateToSuperTypeInInference(substituted, ts.Conf{Kind: ts.ConfInternalTypesApproximation})
	case Upper:
		r, ok = a.ApproximateToSubTypeInInference(substituted, ts.Conf{Kind: ts.ConfInternalTypesApproximation})
	}
	if ok {
		return r
	}
	return substituted
}

func (s *System) checkOnlyInputTypesAnnotation(vwc *VariableWithConstraints, resultType sema.TypeId) {
	c := s.Ctx()
	sub := s.BuildCurrentSubstitutor()
	equal := func(a, b sema.TypeId) bool { return ts.EqualTypesCtx(c, a, b, true, false) }
	for _, x := range vwc.ProjectedInputCallTypes() {
		tc := c.TypeConstructor(x.Type)
		if equal(resultType, s.substituteAndApproximateIfNecessary(x.Type, sub, x.Kind)) {
			return
		}
		if !c.IsIntersection(tc) {
			continue
		}
		for _, it := range c.Supertypes(tc) {
			if equal(resultType, s.substituteAndApproximateIfNecessary(it, sub, x.Kind)) {
				return
			}
		}
	}
	s.AddError(&ConstraintSystemError{Kind: ErrOnlyInputTypesDiagnostic, TypeVariable: vwc.TypeVariable})
}

// ------------------------------------------------------------- completion context queries

// CanBeProper is canBeProper(type): the type contains no not fixed type variables.
func (s *System) CanBeProper(t sema.TypeId) bool {
	c := s.Ctx()
	return !c.Contains(t, func(it sema.TypeId) bool {
		v, ok := asTypeVariable(c.TypeConstructor(it))
		return ok && s.storage.NotFixed.Has(v)
	})
}

// ContainsOnlyFixedOrPostponedVariables is containsOnlyFixedOrPostponedVariables(type).
func (s *System) ContainsOnlyFixedOrPostponedVariables(t sema.TypeId) bool {
	c := s.Ctx()
	return !c.Contains(t, func(it sema.TypeId) bool {
		v, ok := asTypeVariable(c.TypeConstructor(it))
		return ok && s.storage.NotFixed.Has(v) && !slices.Contains(s.storage.PostponedTypeVariables, v)
	})
}

func (s *System) ContainsOnlyFixedVariables(t sema.TypeId) bool { return s.CanBeProper(t) }

// BuildCurrentSubstitutor is buildCurrentSubstitutor().
func (s *System) BuildCurrentSubstitutor() *ts.ConeTypeSubstitutorByTypeConstructor {
	return buildCurrentSubstitutor(s.storage, nil)
}

// BuildCurrentSubstitutorWith is buildCurrentSubstitutor(additionalBindings).
func (s *System) BuildCurrentSubstitutorWith(additional []VarType) *ts.ConeTypeSubstitutorByTypeConstructor {
	return buildCurrentSubstitutor(s.storage, additional)
}

// BuildNotFixedVariablesToStubTypesSubstitutor is buildNotFixedVariablesToStubTypesSubstitutor().
func (s *System) BuildNotFixedVariablesToStubTypesSubstitutor() *ts.ConeTypeSubstitutorByTypeConstructor {
	return buildNotFixedVariablesToNonSubtypableTypesSubstitutor(s.Ctx(), s.storage)
}

// BuildResultingSubstitutor is buildAbstractResultingSubstitutor (nil: empty).
func (s *System) BuildResultingSubstitutor(transformTypeVariablesToErrorTypes bool) *ts.ConeTypeSubstitutorByTypeConstructor {
	return buildAbstractResultingSubstitutor(s.Ctx(), s.storage, transformTypeVariablesToErrorTypes)
}

func (s *System) IsReified(v sema.TypeVarId) bool { return isReified(v) }

// HasUpperOrEqualUnitConstraint is hasUpperOrEqualUnitConstraint(type).
func (s *System) HasUpperOrEqualUnitConstraint(t sema.TypeId) bool {
	c := s.Ctx()
	v, ok := asTypeVariable(c.TypeConstructor(t))
	if !ok {
		return false
	}
	vwc, ok := s.storage.NotFixed.Get(v)
	if !ok {
		return false
	}
	for _, it := range vwc.Constraints().Items {
		if (it.Kind == Upper || it.Kind == Equality) && !it.IsNoInfer && c.IsUnit(c.LowerBoundIfFlexible(it.Type)) {
			return true
		}
	}
	return false
}

// RemovePostponedTypeVariablesFromConstraints is removePostponedTypeVariablesFromConstraints.
func (s *System) RemovePostponedTypeVariablesFromConstraints(postponed map[sema.TypeVarId]struct{}) {
	c := s.Ctx()
	for _, vwc := range s.storage.NotFixed.Values() {
		vwc.removeConstraints(func(x *Constraint) bool {
			return c.Contains(x.Type, func(it sema.TypeId) bool {
				if it.Kind() != sema.KStub {
					return false
				}
				_, ok := postponed[c.GetOriginalTypeVariable(it)]
				return ok
			})
		})
	}
}

// OuterTypeVariables is outerTypeVariables (nil: none).
func (s *System) OuterTypeVariables() map[sema.TypeVarId]struct{} { return s.outerTypeVariables() }
