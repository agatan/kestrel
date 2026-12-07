// Package contract is the resolved contract model: EventOccurrencesRange.kt of
// core/compiler.common, the cone contract description values (KtEffectDeclaration specialized
// to cone types, compiler/fir/tree .../contracts/description/ConeValues.kt) of kotlinc 2.4.21
// (Kotlin project, Apache License 2.0), via the data half of
// crates/kestrel_resolve/src/dfa/contracts.rs.
//
// Only the resolved form (FirResolvedContractDescription.effects) is modeled; the metadata
// deserializer and source contract resolution produce it, data flow analysis reads it.
package contract

import (
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/sema"
)

// EventOccurrencesRange is the number of times a lambda runs.
type EventOccurrencesRange uint8

const (
	Zero EventOccurrencesRange = iota
	AtMostOnce
	ExactlyOnce
	AtLeastOnce
	MoreThanOnce
	Unknown
)

var rangeNames = [...]string{"Zero", "AtMostOnce", "ExactlyOnce", "AtLeastOnce", "MoreThanOnce", "Unknown"}

func (r EventOccurrencesRange) String() string { return rangeNames[r] }

func (r EventOccurrencesRange) bounds() (uint8, uint8) {
	switch r {
	case Zero:
		return 0, 0
	case AtMostOnce:
		return 0, 1
	case ExactlyOnce:
		return 1, 1
	case AtLeastOnce:
		return 1, 3
	case MoreThanOnce:
		return 2, 3
	}
	return 0, 3
}

func fromRange(left, right uint8) EventOccurrencesRange {
	left, right = min(left, 2), min(right, 3)
	switch {
	case left == 0 && right == 0:
		return Zero
	case left == 0 && right == 1:
		return AtMostOnce
	case left == 0:
		return Unknown
	case left == 1 && right == 1:
		return ExactlyOnce
	case left == 1 && right >= 2:
		return AtLeastOnce
	case left == 2 && right >= 2:
		return MoreThanOnce
	}
	panic("contract: invalid occurrences range")
}

func (r EventOccurrencesRange) Or(o EventOccurrencesRange) EventOccurrencesRange {
	a0, a1 := r.bounds()
	b0, b1 := o.bounds()
	return fromRange(min(a0, b0), max(a1, b1))
}

func (r EventOccurrencesRange) Plus(o EventOccurrencesRange) EventOccurrencesRange {
	a0, a1 := r.bounds()
	b0, b1 := o.bounds()
	return fromRange(a0+b0, a1+b1)
}

func (r EventOccurrencesRange) Contains(o EventOccurrencesRange) bool {
	a0, a1 := r.bounds()
	b0, b1 := o.bounds()
	return a0 <= b0 && b1 <= a1
}

func (r EventOccurrencesRange) IsDefinitelyVisited() bool {
	return r == ExactlyOnce || r == AtLeastOnce || r == MoreThanOnce
}
func (r EventOccurrencesRange) CanBeVisited() bool { return r != Zero }
func (r EventOccurrencesRange) CanBeRevisited() bool {
	return r == Unknown || r == AtLeastOnce || r == MoreThanOnce
}

// ConstantReference is ConeConstantReference (ConeContractConstantValues).
type ConstantReference uint8

const (
	Null ConstantReference = iota
	Wildcard
	NotNull
	True
	False
)

var constantNames = [...]string{"Null", "Wildcard", "NotNull", "True", "False"}

func (c ConstantReference) String() string { return constantNames[c] }

// LogicOperationKind is LogicOperationKind.
type LogicOperationKind uint8

const (
	And LogicOperationKind = iota
	Or
)

// BoolKind is the variant of a BooleanExpression.
type BoolKind uint8

const (
	// BoolConstant is ConeBooleanConstantReference (Value).
	BoolConstant BoolKind = iota
	// BoolNot is ConeLogicalNot (of Left).
	BoolNot
	// BoolIsInstance is ConeIsInstancePredicate (Parameter, Type, Negated).
	BoolIsInstance
	// BoolIsNull is ConeIsNullPredicate (Parameter, Negated).
	BoolIsNull
	// BoolParameter is ConeBooleanValueParameterReference (Parameter).
	BoolParameter
	// BoolBinary is ConeBinaryLogicExpression (Left Op Right).
	BoolBinary
	// BoolOther is any other element (error elements, ...): it approves nothing.
	BoolOther
)

// BooleanExpression is ConeBooleanExpression. Parameter is parameterIndex (-1: the receiver).
type BooleanExpression struct {
	Kind        BoolKind
	Value       bool
	Negated     bool
	Op          LogicOperationKind
	Parameter   int32
	Type        sema.TypeId
	Left, Right *BooleanExpression
}

// EffectKind is the variant of an EffectDeclaration.
type EffectKind uint8

const (
	// EffectReturns is ConeReturnsEffectDeclaration (Value).
	EffectReturns EffectKind = iota
	// EffectCallsInPlace is ConeCallsEffectDeclaration (Parameter, Range).
	EffectCallsInPlace
	// EffectConditional is ConeConditionalEffectDeclaration: Effect -> Condition.
	EffectConditional
	// EffectConditionalReturns is ConeConditionalReturnsDeclaration: Condition -> Effect.
	EffectConditionalReturns
	// EffectHoldsIn is ConeHoldsInEffectDeclaration (Condition, Parameter).
	EffectHoldsIn
	// EffectOther: ConeReturnsResultOfDeclaration (not used by data flow analysis).
	EffectOther
)

// EffectDeclaration is ConeEffectDeclaration.
type EffectDeclaration struct {
	Kind      EffectKind
	Value     ConstantReference
	Range     EventOccurrencesRange
	Parameter int32
	Effect    *EffectDeclaration
	Condition *BooleanExpression
}

// ResolvedContract is FirResolvedContractDescription.
type ResolvedContract struct {
	Effects []EffectDeclaration
}

// Render prints a contract for dumps (the differential oracle prints the same form).
func (c *ResolvedContract) Render() string {
	var b strings.Builder
	b.WriteByte('[')
	for i := range c.Effects {
		if i > 0 {
			b.WriteString(", ")
		}
		renderEffect(&b, &c.Effects[i])
	}
	b.WriteByte(']')
	return b.String()
}

func renderEffect(b *strings.Builder, e *EffectDeclaration) {
	switch e.Kind {
	case EffectReturns:
		b.WriteString("returns(" + e.Value.String() + ")")
	case EffectCallsInPlace:
		b.WriteString("callsInPlace(" + strconv.Itoa(int(e.Parameter)) + ", " + e.Range.String() + ")")
	case EffectConditional:
		renderEffect(b, e.Effect)
		b.WriteString(" -> ")
		renderBool(b, e.Condition)
	case EffectConditionalReturns:
		renderBool(b, e.Condition)
		b.WriteString(" => ")
		renderEffect(b, e.Effect)
	case EffectHoldsIn:
		b.WriteString("holdsIn(")
		renderBool(b, e.Condition)
		b.WriteString(", " + strconv.Itoa(int(e.Parameter)) + ")")
	default:
		b.WriteString("other")
	}
}

func renderBool(b *strings.Builder, e *BooleanExpression) {
	neg := func() {
		if e.Negated {
			b.WriteString("!")
		}
	}
	switch e.Kind {
	case BoolConstant:
		b.WriteString(strconv.FormatBool(e.Value))
	case BoolNot:
		b.WriteString("!(")
		renderBool(b, e.Left)
		b.WriteString(")")
	case BoolIsInstance:
		neg()
		b.WriteString("is(" + strconv.Itoa(int(e.Parameter)) + ", " + sema.RenderType(e.Type) + ")")
	case BoolIsNull:
		neg()
		b.WriteString("isNull(" + strconv.Itoa(int(e.Parameter)) + ")")
	case BoolParameter:
		b.WriteString("p" + strconv.Itoa(int(e.Parameter)))
	case BoolBinary:
		op := " && "
		if e.Op == Or {
			op = " || "
		}
		b.WriteString("(")
		renderBool(b, e.Left)
		b.WriteString(op)
		renderBool(b, e.Right)
		b.WriteString(")")
	default:
		b.WriteString("other")
	}
}
