package java

import (
	"math"
	"testing"

	"github.com/agatan/kestrel/internal/java/syntax"
	"github.com/agatan/kestrel/internal/sema"
)

func evalSrc(t *testing.T, src string) *Constant {
	t.Helper()
	text := "class A { Object x = " + src + "; }"
	u := syntax.ParseCompilationUnit(text)
	if len(u.Errors) > 0 {
		t.Fatalf("%s: %v", src, u.Errors)
	}
	v, err := evaluateConstant(text, u.Types[0].Members[0].Field.Initializer, func([]sema.Name) (*Constant, error) { return nil, nil })
	if err != nil {
		t.Fatal(err)
	}
	return v
}

// Port of the Rust constant folding test (crates/kestrel_java/src/source/constant.rs).
func TestConstantFolding(t *testing.T) {
	i := func(v int64) *Constant { return &Constant{Kind: ConstInt, I: v} }
	l := func(v int64) *Constant { return &Constant{Kind: ConstLong, I: v} }
	str := func(v string) *Constant { return &Constant{Kind: ConstString, S: v} }
	for _, c := range []struct {
		src  string
		want *Constant
	}{
		{"1 + 2 * 3", i(7)},
		{"-2147483648", i(math.MinInt32)},
		{"0xFFFFFFFF", i(-1)},
		{"2147483648", nil},
		{"Integer.MAX_VALUE", nil},
		{"1 << 33", i(2)},
		{"-1 >>> 28", i(15)},
		{"1L << 33", l(1 << 33)},
		{"1 / 0", nil},
		{"1.0 / 0", &Constant{Kind: ConstDouble, F: math.Inf(1)}},
		{"'a' + 1", i(98)},
		{"(char) ('a' + 1)", &Constant{Kind: ConstChar, I: 98}},
		{`"a" + 1 + 2`, str("a12")},
		{`1 + 2 + "a"`, str("3a")},
		{`"x" + 1.0 + 'c' + true + 1e10 + 0.001f + 1.0E-5`, str("x1.0ctrue1.0E100.0011.0E-5")},
		{"(byte) 200", &Constant{Kind: ConstByte, I: -56}},
		{"(int) 3.9e10", i(math.MaxInt32)},
		{"true ? 1 : 2L", l(1)},
		{"!(1 < 2) || 3 >= 3", &Constant{Kind: ConstBoolean, I: 1}},
		{"0x1p4", &Constant{Kind: ConstDouble, F: 16}},
		{"0x1.0p-1022", &Constant{Kind: ConstDouble, F: 0x1p-1022}},
		{"0x0.0000000000001P-1022", &Constant{Kind: ConstDouble, F: math.Float64frombits(1)}},
		{"0x1.fffffeP+127f", &Constant{Kind: ConstFloat, F: math.MaxFloat32}},
		{"'\\u0041'", &Constant{Kind: ConstChar, I: 65}},
		{`"\t\101\0"`, str("\tA\x00")},
		{"\"\"\"\n    a\n      b\\s\n    \"\"\"", str("a\n  b \n")},
		{`(String) "s"`, str("s")},
		{"null", nil},
		{"1_000_000", i(1_000_000)},
		{"077", i(63)},
		{"100.0f / 3", &Constant{Kind: ConstFloat, F: float64(float32(100) / 3)}},
		// Rounded once to float, like javac (R9): through double this literal would round to
		// 1.00000012f.
		{"1.00000005960464477550f", &Constant{Kind: ConstFloat, F: float64(float32(1.0000001))}},
		// Out of range literals are javac errors (JLS 3.10.2), not infinities or zeros.
		{"1e100f", nil},
		{"1e-100f", nil},
		{"1e400", nil},
		{"1e-400", nil},
		{"0x1p-150f", nil},
		{"0x1p-149f", &Constant{Kind: ConstFloat, F: float64(math.SmallestNonzeroFloat32)}},
		{"1.4e-45f", &Constant{Kind: ConstFloat, F: float64(math.SmallestNonzeroFloat32)}},
		{"0e100f", &Constant{Kind: ConstFloat, F: 0}},
		{"0.0e-999", &Constant{Kind: ConstDouble, F: 0}},
		{"0x0p-9999", &Constant{Kind: ConstDouble, F: 0}},
	} {
		got := evalSrc(t, c.src)
		if (got == nil) != (c.want == nil) || (got != nil && *got != *c.want) {
			t.Errorf("%s: got %+v, want %+v", c.src, got, c.want)
		}
	}
}

func TestCoerceToFieldType(t *testing.T) {
	for _, c := range []struct {
		v    Constant
		to   PrimitiveType
		want *Constant
	}{
		{Constant{Kind: ConstInt, I: 100}, PrimLong, &Constant{Kind: ConstLong, I: 100}},
		{Constant{Kind: ConstInt, I: 1}, PrimByte, &Constant{Kind: ConstByte, I: 1}},
		{Constant{Kind: ConstInt, I: 1000}, PrimByte, nil},
		{Constant{Kind: ConstInt, I: 65}, PrimChar, &Constant{Kind: ConstChar, I: 65}},
		{Constant{Kind: ConstLong, I: 1}, PrimInt, nil},
	} {
		got := coerceToFieldType(c.v, c.to, false)
		if (got == nil) != (c.want == nil) || (got != nil && *got != *c.want) {
			t.Errorf("%+v -> %v: got %+v", c.v, c.to, got)
		}
	}
}
