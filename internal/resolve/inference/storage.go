package inference

import (
	"slices"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ConstraintList is a shared constraint list (the upstream SmartList object): the
// incorporator iterates it by index while constraints may be appended to it (or the list may
// be replaced, in which case the old list stops growing).
type ConstraintList struct{ Items []*Constraint }

// ForkPointBranchDescription are the constraints a fork point branch adds (a set).
type ForkPointBranchDescription []varConstraint

// ForkPointData are the branches of a fork point.
type ForkPointData []ForkPointBranchDescription

// ForkPointEntry is an element of constraintsFromAllForkPoints (merged systems dedupe by
// identity).
type ForkPointEntry struct {
	Position IncorporationConstraintPosition
	Data     ForkPointData
}

type varConstraint struct {
	Var        sema.TypeVarId
	Constraint *Constraint
}

// VariableWithConstraints is MutableVariableWithConstraints.
type VariableWithConstraints struct {
	TypeVariable sema.TypeVarId
	// mutable is own (a separate pointer field keeps the simplified == mutable aliasing).
	mutable *ConstraintList
	own     ConstraintList
	// simplified is simplifiedConstraints (nil: recomputed on access); it may be mutable.
	simplified *ConstraintList
	// groupedByContainedTypeVariables / groupedByTypeHashCode (nil: not computed).
	groupedByContainedTypeVariables map[sema.TypeVarId][]*Constraint
	groupedByTypeHashCode           map[sema.TypeId][]*Constraint
}

func newVariableWithConstraints(a *Arena, v sema.TypeVarId, constraints []*Constraint) *VariableWithConstraints {
	x := a.variable()
	x.TypeVariable, x.own.Items = v, constraints
	x.mutable, x.simplified = &x.own, &x.own
	return x
}

// copyOf is MutableVariableWithConstraints(context, other): copies the simplified constraints.
func copyOf(a *Arena, o *VariableWithConstraints) *VariableWithConstraints {
	return newVariableWithConstraints(a, o.TypeVariable, slices.Clone(o.Constraints().Items))
}

// mergeOf is MutableVariableWithConstraints(context, first, second): the identity union.
func mergeOf(a *Arena, first, second *VariableWithConstraints) *VariableWithConstraints {
	if first.TypeVariable != second.TypeVariable {
		panic("inference: merging constraints of different variables")
	}
	cs := slices.Clone(first.Constraints().Items)
	for _, c := range second.Constraints().Items {
		if !slices.Contains(cs, c) {
			cs = append(cs, c)
		}
	}
	return newVariableWithConstraints(a, first.TypeVariable, cs)
}

// Constraints are the simplified constraints.
func (v *VariableWithConstraints) Constraints() *ConstraintList {
	if v.simplified == nil {
		v.simplified = &ConstraintList{simplifyConstraints(v.mutable.Items)}
	}
	return v.simplified
}

// ProjectedInputCallTypes is getProjectedInputCallTypes (unCapture is the identity in K2).
func (v *VariableWithConstraints) ProjectedInputCallTypes() []varKindType {
	var out []varKindType
	for _, c := range v.mutable.Items {
		if c.Position.From().IsOnlyInputType() || c.InputTypePositionBeforeIncorporation != nil {
			out = append(out, varKindType{c.Type, c.Kind})
		}
	}
	return out
}

type varKindType struct {
	Type sema.TypeId
	Kind ConstraintKind
}

func (v *VariableWithConstraints) clearGroupedCaches() {
	v.groupedByContainedTypeVariables, v.groupedByTypeHashCode = nil, nil
}

// ConstraintsContainingTypeVariable is getConstraintsContainedSpecifiedTypeVariable: the cached
// group (its callers only queue new constraints while iterating it).
func (v *VariableWithConstraints) ConstraintsContainingTypeVariable(c ts.Context, tv sema.TypeVarId) []*Constraint {
	if v.groupedByContainedTypeVariables == nil {
		m := map[sema.TypeVarId][]*Constraint{}
		for _, constraint := range v.Constraints().Items {
			for _, other := range extractAllContainingTypeVariables(c, constraint.Type) {
				m[other] = append(m[other], constraint)
			}
		}
		v.groupedByContainedTypeVariables = m
	}
	return v.groupedByContainedTypeVariables[tv]
}

func (v *VariableWithConstraints) constraintsWithSameTypeHashCode(c *Constraint) []*Constraint {
	if v.groupedByTypeHashCode == nil {
		m := map[sema.TypeId][]*Constraint{}
		for _, x := range v.Constraints().Items {
			m[x.TypeHashCode] = append(m[x.TypeHashCode], x)
		}
		v.groupedByTypeHashCode = m
	}
	// addConstraint returns as soon as it mutates the constraints: no snapshot is needed.
	return v.groupedByTypeHashCode[c.TypeHashCode]
}

func (v *VariableWithConstraints) RawConstraintsCount() int { return len(v.mutable.Items) }

// smallConstraintList is the most constraints addConstraint scans instead of grouping them.
const smallConstraintList = 16

// addConstraint is addConstraint(constraint): the new actual constraint if it is new, otherwise
// the already existing not redundant constraint, and whether a constraint was added.
func (v *VariableWithConstraints) addConstraint(constraint *Constraint) (*Constraint, bool) {
	lowerFlexibleDnn := isLowerAndFlexibleTypeWithDefNotNullLowerBound(constraint)
	// The constraints with the type hash code of constraint, in order: a scan of the simplified
	// constraints while they are few (the grouping map is their filter by hash code).
	same, scan := v.Constraints().Items, true
	if v.groupedByTypeHashCode != nil || len(same) > smallConstraintList {
		same, scan = v.constraintsWithSameTypeHashCode(constraint), false
	}
	for _, previous := range same {
		if scan && previous.TypeHashCode != constraint.TypeHashCode {
			continue
		}
		if previous.Type == constraint.Type && previous.IsNullabilityConstraint == constraint.IsNullabilityConstraint && previous.IsNoInfer == constraint.IsNoInfer {
			if newConstraintIsUseless(previous, constraint) {
				return previous, false
			}
			matching := true
			switch previous.Kind {
			case Lower:
				matching = constraint.Kind == Upper
			case Upper:
				matching = constraint.Kind == Lower
			}
			if matching {
				actual := constraint
				if constraint.Kind != Equality {
					position := constraint.Position
					if constraint.Position.From().IsDeclaredUpperBound() {
						position = previous.Position
					}
					actual = &Constraint{Kind: Equality, Type: constraint.Type, Position: position, TypeHashCode: constraint.TypeHashCode,
						DerivedFrom: constraint.DerivedFrom, IsNoInfer: constraint.IsNoInfer}
				}
				v.mutable.Items = append(v.mutable.Items, actual)
				v.clearGroupedCaches()
				v.simplified = nil
				return actual, true
			}
		}
		if lowerFlexibleDnn && isStrongerThanLowerAndFlexibleTypeWithDefNotNullLowerBound(previous, constraint) {
			return previous, false
		}
	}
	v.mutable.Items = append(v.mutable.Items, constraint)
	simplifiedAlive := v.simplified != nil
	if simplifiedAlive && v.simplified != v.mutable {
		v.simplified.Items = append(v.simplified.Items, constraint)
	}
	if simplifiedAlive && lowerFlexibleDnn {
		v.clearGroupedCaches()
	} else {
		if v.groupedByTypeHashCode != nil {
			v.groupedByTypeHashCode[constraint.TypeHashCode] = append(v.groupedByTypeHashCode[constraint.TypeHashCode], constraint)
		}
		v.groupedByContainedTypeVariables = nil
	}
	return constraint, true
}

// removeLastConstraints is removeLastConstraints(sinceIndex) (transactions only).
func (v *VariableWithConstraints) removeLastConstraints(since int) {
	clear(v.mutable.Items[since:])
	v.mutable.Items = v.mutable.Items[:since]
	if v.simplified != v.mutable {
		v.simplified = nil
	}
	v.clearGroupedCaches()
}

// removeConstraints is removeConstraints(shouldRemove) (completion only).
func (v *VariableWithConstraints) removeConstraints(shouldRemove func(*Constraint) bool) {
	v.mutable.Items = slices.DeleteFunc(v.mutable.Items, shouldRemove)
	if v.simplified != v.mutable {
		v.simplified = nil
	}
	v.clearGroupedCaches()
}

func (v *VariableWithConstraints) String() string {
	return "Constraints for " + v.TypeVariable.Data().DebugName.String()
}

func newConstraintIsUseless(old, new *Constraint) bool {
	// Constraints from declared upper bound are quite special -- they aren't considered as a
	// proper ones: user-defined constraints have "higher" priority and here we're trying not to
	// lose them.
	if old.Position.From().IsDeclaredUpperBound() && !new.Position.From().IsDeclaredUpperBound() {
		return false
	}
	// Upper expected type constraints are discriminated when finding a result type, so upper
	// non-expected type constraints must not be lost.
	if old.Position.From().IsExpectedType() && !new.Position.From().IsExpectedType() && old.Kind == Upper && new.Kind == Upper {
		return false
	}
	if old.IsNoInfer && !new.IsNoInfer {
		return false
	}
	switch old.Kind {
	case Lower:
		return new.Kind == Lower
	case Upper:
		return new.Kind == Upper
	}
	return true
}

func isLowerAndFlexibleTypeWithDefNotNullLowerBound(c *Constraint) bool {
	return c.Kind == Lower && c.Type.Kind() == sema.KFlexible && c.Type.Value().Lower.Kind() == sema.KDefinitelyNotNull
}

func isStrongerThanLowerAndFlexibleTypeWithDefNotNullLowerBound(this, other *Constraint) bool {
	if this == other || this.TypeHashCode != other.TypeHashCode || this.Kind == Upper {
		return false
	}
	if this.Type.Kind() != sema.KFlexible || other.Type.Kind() != sema.KFlexible {
		return false
	}
	t, o := this.Type.Value(), other.Type.Value()
	if o.Lower.Kind() != sema.KDefinitelyNotNull {
		return false
	}
	return t.Lower == o.Lower.Value().Lower && t.Upper == o.Upper
}

func simplifyConstraints(list []*Constraint) []*Constraint {
	return simplifyEqualityConstraints(simplifyLowerConstraints(list))
}

func simplifyLowerConstraints(list []*Constraint) []*Constraint {
	useful := make([]*Constraint, 0, len(list))
	for _, c := range list {
		if !isLowerAndFlexibleTypeWithDefNotNullLowerBound(c) {
			useful = append(useful, c)
			continue
		}
		// T!!..T? <: K is useless if there is T..T? <: K: CST(T..T?, T!!..T?) == CST(T..T?).
		stronger := false
		for _, it := range list {
			if isStrongerThanLowerAndFlexibleTypeWithDefNotNullLowerBound(it, c) {
				stronger = true
				break
			}
		}
		if !stronger {
			useful = append(useful, c)
		}
	}
	return useful
}

func simplifyEqualityConstraints(list []*Constraint) []*Constraint {
	var equality []sema.TypeId
	for _, c := range list {
		if c.Kind == Equality {
			equality = append(equality, c.Type)
		}
	}
	if equality == nil {
		return list
	}
	out := list[:0:0]
	for _, c := range list {
		if c.Kind == Equality || !slices.Contains(equality, c.Type) {
			out = append(out, c)
		}
	}
	return out
}

// builtFunctionalTypeKey is (top level variable, path to the expected type).
type builtFunctionalTypeKey struct {
	Var  sema.TypeVarId
	Path []PathElement
}

// PathElement is an element of a path to an expected type (type constructor, argument index).
type PathElement struct {
	Constructor ts.TypeConstructor
	Index       int
}

// Storage is MutableConstraintStorage (and its ConstraintStorage view).
type Storage struct {
	// AllTypeVariables are allTypeVariables (keys: the fresh type constructor of each variable).
	AllTypeVariables orderedSet[sema.TypeVarId]
	NotFixed         orderedMap[sema.TypeVarId, *VariableWithConstraints]
	// TypeVariableDependencies: for a type variable X, the variables that may have constraints
	// referring to X (false positives are possible after rollbacks).
	TypeVariableDependencies           orderedMap[sema.TypeVarId, *orderedSet[sema.TypeVarId]]
	InitialConstraints                 []*InitialConstraint
	MaxTypeDepthFromInitialConstraints int
	Errors                             []*ConstraintSystemError
	Fixed                              orderedMap[sema.TypeVarId, sema.TypeId]
	PostponedTypeVariables             []sema.TypeVarId
	// built are the built functional expected types of postponed arguments (nil: none; few
	// systems have any).
	built                        *builtFunctionalTypes
	ConstraintsFromAllForkPoints []*ForkPointEntry
	// OuterSystemVariablesPrefixSize: the first variables of AllTypeVariables belong to the
	// outer constraint system (PCLA, delegates).
	OuterSystemVariablesPrefixSize int
	UsesOuterCS                    bool
	// ApproximatorCaches are created on first use (nil: none yet).
	ApproximatorCaches ts.ApproximatorCaches
}

type builtFunctionalType struct {
	key builtFunctionalTypeKey
	t   sema.TypeId
}

// builtFunctionalTypes are builtFunctionalExpectedTypeForPostponedArgument (byTopLevel: by
// path) and ...ByTypeVariable (byExpected).
type builtFunctionalTypes struct {
	byTopLevel []builtFunctionalType
	byExpected orderedMap[sema.TypeVarId, sema.TypeId]
}

func (s *Storage) builtTypes() *builtFunctionalTypes {
	if s.built == nil {
		s.built = &builtFunctionalTypes{}
	}
	return s.built
}

// HasContradiction is hasContradiction.
func (s *Storage) HasContradiction() bool {
	for _, e := range s.Errors {
		if !e.Applicability().IsSuccess() {
			return true
		}
	}
	return false
}

func pathEqual(a, b []PathElement) bool { return slices.Equal(a, b) }
