package dfa

// LogicSystem.approveContractStatement of contracts.kt via crates/kestrel_resolve/src/dfa/contracts.rs
// (the contract model is resolve/contract).

import (
	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// isInPlace is EventOccurrencesRange?.isInPlace.
func isInPlace(_ contract.EventOccurrencesRange, ok bool) bool { return ok }

// constantOperation is ConeConstantReference.toOperation() (false: wildcard).
func constantOperation(c contract.ConstantReference) (Operation, bool) {
	switch c {
	case contract.Null:
		return EqNull, true
	case contract.NotNull:
		return NotEqNull, true
	case contract.True:
		return EqTrue, true
	case contract.False:
		return EqFalse, true
	}
	return 0, false
}

// contractArgument is an argument of a contract call (Valid false: absent).
type contractArgument struct {
	Variable DataFlowVariable
	Valid    bool
}

// approveContractStatement is LogicSystem.approveContractStatement: false if the statement is
// always false. arguments[0] is the receiver.
func approveContractStatement(h Host, statement *contract.BooleanExpression, arguments []contractArgument, substitutor ts.Substitutor,
	typesOnlyFromRealVars bool, approve func(OperationStatement) TypeStatements) (TypeStatements, bool) {
	return visitContract(h, statement, false, arguments, substitutor, typesOnlyFromRealVars, approve)
}

func processEqNull(v DataFlowVariable, isEq bool, approve func(OperationStatement) TypeStatements) TypeStatements {
	if isEq {
		return approve(OperationStatement{v, EqNull})
	}
	return approve(OperationStatement{v, NotEqNull})
}

func contractArgumentAt(arguments []contractArgument, parameterIndex int32) (DataFlowVariable, bool) {
	i := int(parameterIndex) + 1
	if i < 0 || i >= len(arguments) || !arguments[i].Valid {
		return DataFlowVariable{}, false
	}
	return arguments[i].Variable, true
}

func visitContract(h Host, e *contract.BooleanExpression, inverted bool, arguments []contractArgument, substitutor ts.Substitutor,
	typesOnlyFromRealVars bool, approve func(OperationStatement) TypeStatements) (TypeStatements, bool) {
	x := h.Ctx()
	switch e.Kind {
	case contract.BoolConstant:
		return TypeStatements{}, inverted != e.Value
	case contract.BoolNot:
		return visitContract(h, e.Left, !inverted, arguments, substitutor, typesOnlyFromRealVars, approve)
	case contract.BoolIsInstance:
		it, ok := contractArgumentAt(arguments, e.Parameter)
		if !ok {
			return TypeStatements{}, true
		}
		isType := inverted == e.Negated
		substituted := e.Type
		if substitutor != nil {
			if s, ok := substitutor.SubstituteOrNull(x, e.Type); ok {
				substituted = s
			}
		}
		switch {
		case ts.IsAny(substituted):
			return processEqNull(it, !isType, approve), true
		case ts.IsNullableNothing(substituted):
			return processEqNull(it, isType, approve), true
		}
		// x is (T & Any) || x !is T? => x != null
		var fromNullability TypeStatements
		if (isType && !x.CanBeNull(e.Type, false)) || (!isType && ts.IsMarkedNullable(e.Type)) {
			fromNullability = processEqNull(it, false, approve)
		}
		var fromType TypeStatements
		if typesOnlyFromRealVars && !it.IsReal() {
			fromType = fromNullability.clone()
		} else {
			s := typeNotEq(it, substituted)
			if isType {
				s = typeEq(it, substituted)
			}
			fromType.Put(it, s)
		}
		return AndForTypeStatements(&fromNullability, &fromType), true
	case contract.BoolIsNull:
		if it, ok := contractArgumentAt(arguments, e.Parameter); ok {
			return processEqNull(it, inverted == e.Negated, approve), true
		}
		return TypeStatements{}, true
	case contract.BoolParameter:
		if it, ok := contractArgumentAt(arguments, e.Parameter); ok {
			return approve(eqBool(it, !inverted)), true
		}
		return TypeStatements{}, true
	case contract.BoolBinary:
		a, aok := visitContract(h, e.Left, inverted, arguments, substitutor, typesOnlyFromRealVars, approve)
		b, bok := visitContract(h, e.Right, inverted, arguments, substitutor, typesOnlyFromRealVars, approve)
		isAnd := inverted != (e.Op == contract.And)
		switch {
		case !aok:
			return b, bok && !isAnd
		case !bok:
			return a, !isAnd
		case isAnd:
			return AndForTypeStatements(&a, &b), true
		}
		return OrForTypeStatements(h, &a, &b), true
	}
	return TypeStatements{}, true
}

var _ = sema.TypeId(0)
