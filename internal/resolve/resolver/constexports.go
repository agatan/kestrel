package resolver

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

// Constant evaluation primitives of CONSTANT_EVALUATION, shared with the checker-stage
// evaluator (FirExpressionEvaluator).

// LiteralConst is the value of a literal expression with the expected type (false: none).
func LiteralConst(kind hir.LiteralKind, v *hir.LiteralValue, expected sema.ClassId) (sema.ConstValue, bool) {
	return literalValue(kind, v, expected)
}

// ConvertConst converts a value to the expected class (integer widths, unsigned types).
func ConvertConst(v sema.ConstValue, expected sema.ClassId) sema.ConstValue {
	return convertConst(v, expected)
}

// ConstToString is the toString of a constant (false: not computed).
func ConstToString(v sema.ConstValue) (string, bool) { return constToString(v) }

// ConstEquals is `==` of two constants (false: not decided).
func ConstEquals(a, b sema.ConstValue) (bool, bool) { return constEquals(a, b) }

// EvaluateConstOperator evaluates a builtin operator over constants (false: not evaluated).
func EvaluateConstOperator(name string, lhs sema.ConstValue, rhs *sema.ConstValue) (sema.ConstValue, bool) {
	return evaluateOperator(name, lhs, rhs)
}
