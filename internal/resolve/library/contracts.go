package library

// Port of FirContractDeserializer.kt and ProtoBufContractDeserializer.kt via
// crates/kestrel_resolve/src/library/contracts.rs. Effects are produced in the resolved form data
// flow analysis uses. Effects that cannot be loaded (unknown expression shapes, references to
// missing parameters) are dropped, as upstream (loadPossiblyConditionalEffect returns null).

import (
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/sema"
)

// contractOwner are the parameters an effect may reference (extractVariable): the receiver
// of the owning callable (the property for accessors), the owner function's value parameters,
// then the owning callable's context parameters.
type contractOwner struct {
	receiver          sema.TypeId
	valueParameters   []sema.TypeId
	contextParameters []sema.TypeId
}

// contractOwnerOf: sig is the owning callable's; valueParametersOf the signature of the
// function whose value parameters are referenced (the accessor), nil when it is the owner.
func contractOwnerOf(sig, valueParametersOf *sema.Signature) *contractOwner {
	vp := valueParametersOf
	if vp == nil {
		vp = sig
	}
	o := &contractOwner{receiver: sig.Receiver}
	for _, p := range vp.ValueParameters {
		o.valueParameters = append(o.valueParameters, p.Type)
	}
	for _, p := range sig.ContextParameters {
		o.contextParameters = append(o.contextParameters, p.Type)
	}
	return o
}

// parameterReference is KtValueParameterReference / KtBooleanValueParameterReference.
type parameterReference struct {
	index     int32
	isBoolean bool
}

// isBoolean is typeRef.isBoolean (unexpanded, not nullable).
func isBooleanType(t sema.TypeId) bool {
	return t.Kind() == sema.KClass && !t.Data().Nullable && t.ClassId() == sema.StandardClassIDs().Boolean
}

// loadContract is FirContractDeserializer.loadContract: nil when no effect could be loaded.
func (c *context) loadContract(p *proto.Contract, owner *contractOwner) (*contract.ResolvedContract, error) {
	var effects []contract.EffectDeclaration
	for i := range p.Effect {
		e, ok, err := c.loadPossiblyConditionalEffect(&p.Effect[i], owner)
		if err != nil {
			return nil, err
		}
		if ok {
			effects = append(effects, e)
		}
	}
	if len(effects) == 0 {
		return nil, nil
	}
	return &contract.ResolvedContract{Effects: effects}, nil
}

func (c *context) loadPossiblyConditionalEffect(p *proto.Effect, owner *contractOwner) (contract.EffectDeclaration, bool, error) {
	if conclusion := p.ConclusionOfConditionalEffect; conclusion != nil {
		condition, ok, err := c.loadExpression(conclusion, owner)
		if err != nil || !ok {
			return contract.EffectDeclaration{}, false, err
		}
		switch p.ConditionKind.V {
		case proto.EffectConditionKindConclusionCondition:
			effect, ok, err := c.loadSimpleEffect(p, owner)
			if err != nil || !ok {
				return contract.EffectDeclaration{}, false, err
			}
			return contract.EffectDeclaration{Kind: contract.EffectConditional, Effect: &effect, Condition: condition}, true, nil
		case proto.EffectConditionKindReturnsCondition:
			effect, ok, err := c.loadSimpleEffect(p, owner)
			if err != nil || !ok {
				return contract.EffectDeclaration{}, false, err
			}
			return contract.EffectDeclaration{Kind: contract.EffectConditionalReturns, Condition: condition, Effect: &effect}, true, nil
		case proto.EffectConditionKindHoldsinCondition:
			if len(p.EffectConstructorArgument) == 0 {
				return contract.EffectDeclaration{}, false, nil
			}
			r, ok := c.extractVariableOf(&p.EffectConstructorArgument[0], owner)
			if !ok {
				return contract.EffectDeclaration{}, false, nil
			}
			return contract.EffectDeclaration{Kind: contract.EffectHoldsIn, Condition: condition, Parameter: r.index}, true, nil
		}
		return contract.EffectDeclaration{}, false, nil
	}
	return c.loadSimpleEffect(p, owner)
}

func (c *context) loadSimpleEffect(p *proto.Effect, owner *contractOwner) (contract.EffectDeclaration, bool, error) {
	if !p.EffectType.Set {
		return contract.EffectDeclaration{}, false, nil
	}
	var first *proto.Expression
	if len(p.EffectConstructorArgument) > 0 {
		first = &p.EffectConstructorArgument[0]
	}
	switch p.EffectType.V {
	case proto.EffectTypeReturnsConstant:
		value := contract.Wildcard
		if first != nil {
			// loadExpression(argument) as? KtConstantReference: only boolean constants survive
			// extractPrimitiveExpression, null constants are dropped.
			e, ok, err := c.loadExpression(first, owner)
			if err != nil {
				return contract.EffectDeclaration{}, false, err
			}
			if !ok || e.Kind != contract.BoolConstant {
				return contract.EffectDeclaration{}, false, nil
			}
			value = contract.False
			if e.Value {
				value = contract.True
			}
		}
		return contract.EffectDeclaration{Kind: contract.EffectReturns, Value: value}, true, nil
	case proto.EffectTypeReturnsNotNull:
		return contract.EffectDeclaration{Kind: contract.EffectReturns, Value: contract.NotNull}, true, nil
	case proto.EffectTypeCalls:
		if first == nil {
			return contract.EffectDeclaration{}, false, nil
		}
		r, ok := c.extractVariableOf(first, owner)
		if !ok {
			return contract.EffectDeclaration{}, false, nil
		}
		kind := contract.Unknown
		if p.Kind.Set {
			switch p.Kind.V {
			case proto.InvocationKindAtMostOnce:
				kind = contract.AtMostOnce
			case proto.InvocationKindExactlyOnce:
				kind = contract.ExactlyOnce
			case proto.InvocationKindAtLeastOnce:
				kind = contract.AtLeastOnce
			}
		}
		return contract.EffectDeclaration{Kind: contract.EffectCallsInPlace, Parameter: r.index, Range: kind}, true, nil
	case proto.EffectTypeReturnsResultOf:
		if first == nil {
			return contract.EffectDeclaration{}, false, nil
		}
		if _, ok := c.extractVariableOf(first, owner); !ok {
			return contract.EffectDeclaration{}, false, nil
		}
		return contract.EffectDeclaration{Kind: contract.EffectOther}, true, nil
	}
	return contract.EffectDeclaration{}, false, nil
}

func (c *context) loadExpression(p *proto.Expression, owner *contractOwner) (*contract.BooleanExpression, bool, error) {
	primitive, hasPrimitive, err := c.extractPrimitiveExpression(p, primitiveTypeOf(p), owner)
	if err != nil {
		return nil, false, err
	}
	var arguments []proto.Expression
	var kind contract.LogicOperationKind
	switch {
	case len(p.AndArgument) > 0 && len(p.OrArgument) == 0:
		arguments, kind = p.AndArgument, contract.And
	case len(p.AndArgument) == 0 && len(p.OrArgument) > 0:
		arguments, kind = p.OrArgument, contract.Or
	default:
		return primitive, hasPrimitive, nil
	}
	children := make([]*contract.BooleanExpression, 0, len(arguments)+1)
	if hasPrimitive {
		children = append(children, primitive)
	}
	for i := range arguments {
		b, ok, err := c.loadExpression(&arguments[i], owner)
		if err != nil || !ok {
			return nil, false, err
		}
		children = append(children, b)
	}
	// childs.reduce { acc, e -> KtBinaryLogicExpression(acc, e, kind) }.
	acc := children[0]
	for _, e := range children[1:] {
		acc = &contract.BooleanExpression{Kind: contract.BoolBinary, Left: acc, Right: e, Op: kind}
	}
	return acc, true, nil
}

func (c *context) extractPrimitiveExpression(p *proto.Expression, t primitiveExpressionType, owner *contractOwner) (*contract.BooleanExpression, bool, error) {
	isInverted := metadata.IsNegated.Get(p.Flags.V)
	invert := func(e *contract.BooleanExpression) *contract.BooleanExpression {
		if isInverted {
			return &contract.BooleanExpression{Kind: contract.BoolNot, Left: e}
		}
		return e
	}
	switch t {
	case primitiveValueParameterReference, primitiveReceiverReference:
		r, ok := c.extractVariableOf(p, owner)
		if !ok || !r.isBoolean {
			return nil, false, nil
		}
		return invert(&contract.BooleanExpression{Kind: contract.BoolParameter, Parameter: r.index}), true, nil
	case primitiveConstant:
		switch {
		case p.ConstantValue.Set && p.ConstantValue.V == proto.ExpressionConstantValueTrue:
			return invert(&contract.BooleanExpression{Kind: contract.BoolConstant, Value: true}), true, nil
		case p.ConstantValue.Set && p.ConstantValue.V == proto.ExpressionConstantValueFalse:
			return invert(&contract.BooleanExpression{Kind: contract.BoolConstant, Value: false}), true, nil
		}
		// ConeContractConstantValues.NULL is not a KtBooleanConstantReference.
		return nil, false, nil
	case primitiveInstanceCheck:
		r, ok := c.extractVariableOf(p, owner)
		if !ok {
			return nil, false, nil
		}
		tp, err := c.table.ExpressionIsInstanceType(p)
		if err != nil || tp == nil {
			return nil, false, err
		}
		ty, err := c.types.typ(tp)
		if err != nil {
			return nil, false, err
		}
		return &contract.BooleanExpression{Kind: contract.BoolIsInstance, Parameter: r.index, Type: ty, Negated: isInverted}, true, nil
	case primitiveNullabilityCheck:
		r, ok := c.extractVariableOf(p, owner)
		if !ok {
			return nil, false, nil
		}
		return &contract.BooleanExpression{Kind: contract.BoolIsNull, Parameter: r.index, Negated: isInverted}, true, nil
	}
	return nil, false, nil
}

// extractVariableOf is extractVariable(proto, owner).
func (c *context) extractVariableOf(p *proto.Expression, owner *contractOwner) (parameterReference, bool) {
	if !p.ValueParameterReference.Set {
		return parameterReference{}, false
	}
	return extractVariable(p.ValueParameterReference.V-1, owner)
}

// extractVariable is FirContractDeserializer.extractVariable(valueParameterIndex, owner).
func extractVariable(index int32, owner *contractOwner) (parameterReference, bool) {
	var t sema.TypeId
	switch {
	case index == -1:
		if owner.receiver == 0 {
			return parameterReference{}, false
		}
		t = owner.receiver
	case index >= 0 && int(index) < len(owner.valueParameters):
		t = owner.valueParameters[index]
	case index >= 0:
		i := int(index) - len(owner.valueParameters)
		if i >= len(owner.contextParameters) {
			return parameterReference{}, false
		}
		t = owner.contextParameters[i]
	default:
		return parameterReference{}, false
	}
	return parameterReference{index: index, isBoolean: isBooleanType(t)}, true
}

type primitiveExpressionType uint8

const (
	primitiveNone primitiveExpressionType = iota
	primitiveValueParameterReference
	primitiveReceiverReference
	primitiveConstant
	primitiveInstanceCheck
	primitiveNullabilityCheck
)

// primitiveTypeOf is getPrimitiveType.
func primitiveTypeOf(p *proto.Expression) primitiveExpressionType {
	hasType := p.IsInstanceType != nil || p.IsInstanceTypeId.Set
	ref := p.ValueParameterReference
	switch {
	case ref.Set && hasType:
		return primitiveInstanceCheck
	case ref.Set && metadata.IsNullCheckPredicate.Get(p.Flags.V):
		return primitiveNullabilityCheck
	case ref.Set && ref.V > 0:
		return primitiveValueParameterReference
	case ref.Set && ref.V == 0:
		return primitiveReceiverReference
	case ref.Set:
		return primitiveNone
	case p.ConstantValue.Set:
		return primitiveConstant
	}
	return primitiveNone
}
