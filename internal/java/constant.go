package java

// Port of crates/kestrel_java/src/source/constant.rs: Java constant expressions (JLS 15.29):
// literal values (JLS 3.10), unary/binary/conditional operators, casts to primitive types and
// String, with Java's numeric promotion, wrapping integer arithmetic and string conversion.
// Names are resolved by the caller through the resolve callback.

import (
	"math"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf16"

	"github.com/agatan/kestrel/internal/java/syntax"
	"github.com/agatan/kestrel/internal/sema"
)

// nameResolver resolves a (possibly qualified) constant name: nil for not a constant; the error
// is reserved for real failures (I/O, class files).
type nameResolver func(parts []sema.Name) (*Constant, error)

func evaluateConstant(text string, e *syntax.Expr, resolve nameResolver) (*Constant, error) {
	switch e.Kind {
	case syntax.ELiteral:
		return literalConstant(e.Lit, text[e.Span.Start:e.Span.End]), nil
	case syntax.EName:
		names := make([]sema.Name, len(e.Names))
		for i, n := range e.Names {
			names[i] = n.Name
		}
		return resolve(names)
	case syntax.EParen:
		return evaluateConstant(text, e.Operand, resolve)
	case syntax.EUnary:
		// `-2147483648` / `-9223372036854775808L`: the literal is only valid under unary minus.
		if o := e.Operand; e.UnOp == syntax.UMinus && o.Kind == syntax.ELiteral && (o.Lit == syntax.LitInt || o.Lit == syntax.LitLong) {
			if v := negatedMinLiteral(o.Lit, text[o.Span.Start:o.Span.End]); v != nil {
				return v, nil
			}
		}
		v, err := evaluateConstant(text, e.Operand, resolve)
		if err != nil || v == nil {
			return nil, err
		}
		return unaryConstant(e.UnOp, *v), nil
	case syntax.EBinary:
		acc, err := evaluateConstant(text, e.Operand, resolve)
		if err != nil || acc == nil {
			return nil, err
		}
		for i := range e.Rest {
			r, err := evaluateConstant(text, &e.Rest[i].Expr, resolve)
			if err != nil || r == nil {
				return nil, err
			}
			if acc = binaryConstant(e.Rest[i].Op, *acc, *r); acc == nil {
				return nil, nil
			}
		}
		return acc, nil
	case syntax.EConditional:
		c, err := evaluateConstant(text, e.Cond, resolve)
		if err != nil || c == nil || c.Kind != ConstBoolean {
			return nil, err
		}
		x, err := evaluateConstant(text, e.Then, resolve)
		if err != nil {
			return nil, err
		}
		y, err := evaluateConstant(text, e.Else, resolve)
		if err != nil || x == nil || y == nil {
			return nil, err
		}
		return conditionalConstant(c.I != 0, *x, *y), nil
	case syntax.ECast:
		v, err := evaluateConstant(text, e.Operand, resolve)
		if err != nil || v == nil {
			return nil, err
		}
		switch t := e.Type; {
		case t.Kind == syntax.TyPrimitive && t.Prim != syntax.PVoid:
			return castConstant(*v, PrimitiveType(t.Prim)), nil
		case t.Kind == syntax.TyClass && isStringTypeName(t.Parts):
			if v.Kind == ConstString {
				return v, nil
			}
		}
	}
	return nil, nil
}

// isStringTypeName: `String` or `java.lang.String` without type arguments.
func isStringTypeName(parts []syntax.TypePart) bool {
	for i := range parts {
		if parts[i].HasTypeArguments {
			return false
		}
	}
	switch len(parts) {
	case 1:
		return parts[0].Name.Name.String() == "String"
	case 3:
		return parts[0].Name.Name.String() == "java" && parts[1].Name.Name.String() == "lang" && parts[2].Name.Name.String() == "String"
	}
	return false
}

func negatedMinLiteral(kind syntax.LiteralKind, text string) *Constant {
	digits := strings.ReplaceAll(text, "_", "")
	switch {
	case kind == syntax.LitInt && digits == "2147483648":
		return &Constant{Kind: ConstInt, I: math.MinInt32}
	case kind == syntax.LitLong && strings.TrimRight(digits, "lL") == "9223372036854775808":
		return &Constant{Kind: ConstLong, I: math.MinInt64}
	}
	return nil
}

// ---------------------------------------------------------------------------- literals

func literalConstant(kind syntax.LiteralKind, text string) *Constant {
	switch kind {
	case syntax.LitInt:
		v, ok := integerLiteral(text, false)
		switch {
		case !ok:
			return nil
		case v <= math.MaxInt32:
			return &Constant{Kind: ConstInt, I: int64(v)}
		case !isDecimalLiteral(text) && v <= math.MaxUint32:
			// Non-decimal literals may use all 32 bits.
			return &Constant{Kind: ConstInt, I: int64(int32(uint32(v)))}
		}
		return nil
	case syntax.LitLong:
		v, ok := integerLiteral(text, true)
		switch {
		case !ok:
			return nil
		case v <= math.MaxInt64:
			return &Constant{Kind: ConstLong, I: int64(v)}
		case !isDecimalLiteral(text):
			return &Constant{Kind: ConstLong, I: int64(v)}
		}
		return nil
	case syntax.LitFloat:
		if v, ok := floatLiteral(text, 32); ok {
			return &Constant{Kind: ConstFloat, F: v}
		}
		return nil
	case syntax.LitDouble:
		if v, ok := floatLiteral(text, 64); ok {
			return &Constant{Kind: ConstDouble, F: v}
		}
		return nil
	case syntax.LitChar:
		if len(text) < 2 {
			return nil
		}
		units, ok := unescapeJava(text[1:len(text)-1], false)
		if !ok || len(units) != 1 {
			return nil
		}
		return &Constant{Kind: ConstChar, I: int64(units[0])}
	case syntax.LitString:
		if len(text) < 2 {
			return nil
		}
		units, ok := unescapeJava(text[1:len(text)-1], false)
		if !ok {
			return nil
		}
		return &Constant{Kind: ConstString, S: utf16ToString(units)}
	case syntax.LitTextBlock:
		units, ok := textBlock(text)
		if !ok {
			return nil
		}
		return &Constant{Kind: ConstString, S: utf16ToString(units)}
	case syntax.LitTrue:
		return &Constant{Kind: ConstBoolean, I: 1}
	case syntax.LitFalse:
		return &Constant{Kind: ConstBoolean, I: 0}
	}
	return nil
}

func isDecimalLiteral(text string) bool {
	if len(text) > 1 && text[0] == '0' {
		for i := 1; i < len(text); i++ {
			c := text[i]
			if (c >= '0' && c <= '9' || c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z') && c != 'l' && c != 'L' {
				return false
			}
		}
	}
	return true
}

// integerLiteral is the unsigned magnitude of an integer literal (sign handled by unary
// minus); ok false beyond 64 bits.
func integerLiteral(text string, long bool) (uint64, bool) {
	t := strings.ReplaceAll(text, "_", "")
	if long && t != "" {
		t = t[:len(t)-1]
	}
	digits, radix := t, 10
	switch {
	case strings.HasPrefix(t, "0x") || strings.HasPrefix(t, "0X"):
		digits, radix = t[2:], 16
	case strings.HasPrefix(t, "0b") || strings.HasPrefix(t, "0B"):
		digits, radix = t[2:], 2
	case len(t) > 1 && t[0] == '0':
		digits, radix = t[1:], 8
	}
	if digits == "" || len(digits) > 70 || digits[0] == '+' || digits[0] == '-' {
		return 0, false
	}
	v, err := strconv.ParseUint(digits, radix, 64)
	return v, err == nil
}

// floatLiteral parses a float (bits 32) or double literal, rounding once to the literal's
// type like javac (Float.parseFloat / Double.parseDouble; the Rust model rounded float
// literals through double, see GO_REWRITE.md R9).
func floatLiteral(text string, bits int) (float64, bool) {
	t := strings.ReplaceAll(text, "_", "")
	if n := len(t); n > 0 && strings.ContainsRune("fFdD", rune(t[n-1])) {
		t = t[:n-1]
	}
	if strings.HasPrefix(t, "0x") || strings.HasPrefix(t, "0X") {
		if !strings.ContainsAny(t, "pP") {
			return 0, false
		}
	} else {
		for i := 0; i < len(t); i++ {
			c := t[i]
			if !(c >= '0' && c <= '9' || c == '.' || c == 'e' || c == 'E' || c == '+' || c == '-') {
				return 0, false
			}
		}
	}
	v, err := strconv.ParseFloat(t, bits)
	if err != nil {
		// Out of range: javac rejects the literal ("floating-point number too large").
		return 0, false
	}
	// A nonzero literal that rounds to zero is "floating-point number too small" (JLS 3.10.2).
	if v == 0 && !mantissaIsZero(t) {
		return 0, false
	}
	return v, true
}

// mantissaIsZero: the digits before the exponent are all zero (javac's isZero).
func mantissaIsZero(t string) bool {
	exp := "eE"
	if strings.HasPrefix(t, "0x") || strings.HasPrefix(t, "0X") {
		t, exp = t[2:], "pP"
	}
	if i := strings.IndexAny(t, exp); i >= 0 {
		t = t[:i]
	}
	for i := 0; i < len(t); i++ {
		if c := t[i]; c != '0' && c != '.' {
			return false
		}
	}
	return true
}

// unescapeJava interprets escape sequences (JLS 3.10.7) into UTF-16 code units.
func unescapeJava(s string, inTextBlock bool) ([]uint16, bool) {
	out := make([]uint16, 0, len(s))
	rs := []rune(s)
	for i := 0; i < len(rs); i++ {
		c := rs[i]
		if c != '\\' {
			out = utf16.AppendRune(out, c)
			continue
		}
		i++
		if i >= len(rs) {
			return nil, false
		}
		var unit uint16
		switch e := rs[i]; {
		case e == 'b':
			unit = 8
		case e == 't':
			unit = 9
		case e == 'n':
			unit = 10
		case e == 'f':
			unit = 12
		case e == 'r':
			unit = 13
		case e == 's':
			unit = 32
		case e == '"':
			unit = 34
		case e == '\'':
			unit = 39
		case e == '\\':
			unit = 92
		case e == 'u':
			// Only lone surrogates reach here (see TranslateUnicodeEscapes).
			for i+1 < len(rs) && rs[i+1] == 'u' {
				i++
			}
			end := min(i+5, len(rs))
			hex := string(rs[i+1 : end])
			i = end - 1
			v, err := strconv.ParseUint(hex, 16, 16)
			if err != nil || hex == "" || hex[0] == '+' {
				return nil, false
			}
			unit = uint16(v)
		case e == '\n' && inTextBlock:
			continue
		case e == '\r' && inTextBlock:
			if i+1 < len(rs) && rs[i+1] == '\n' {
				i++
			}
			continue
		case e >= '0' && e <= '7':
			v := uint32(e - '0')
			maxDigits := 2
			if e <= '3' {
				maxDigits = 3
			}
			for range maxDigits - 1 {
				if i+1 < len(rs) && rs[i+1] >= '0' && rs[i+1] <= '7' {
					v = v*8 + uint32(rs[i+1]-'0')
					i++
				} else {
					break
				}
			}
			unit = uint16(v)
		default:
			return nil, false
		}
		out = append(out, unit)
	}
	return out, true
}

func isBlankLine(l string) bool {
	for _, c := range l {
		if c != ' ' && c != '\t' && c != '\f' {
			return false
		}
	}
	return true
}

// textBlock is JLS 3.10.6: strip incidental indentation and trailing spaces, then interpret
// escapes.
func textBlock(text string) ([]uint16, bool) {
	if !strings.HasPrefix(text, `"""`) || !strings.HasSuffix(text, `"""`) || len(text) < 6 {
		return nil, false
	}
	inner := text[3 : len(text)-3]
	// Content starts after the line terminator following the opening delimiter.
	at := strings.IndexAny(inner, "\n\r")
	if at < 0 {
		return nil, false
	}
	content := inner[at:]
	switch {
	case strings.HasPrefix(content, "\r\n"):
		content = content[2:]
	default:
		content = content[1:]
	}
	lines := strings.Split(content, "\n")
	for i, l := range lines {
		lines[i] = strings.TrimSuffix(l, "\r")
	}
	lastIsClosing := isBlankLine(lines[len(lines)-1])
	minIndent := -1
	for i, l := range lines {
		if !isBlankLine(l) || (i == len(lines)-1 && lastIsClosing) {
			n := 0
			for _, c := range l {
				if !unicode.Is(unicode.White_Space, c) {
					break
				}
				n++
			}
			if minIndent < 0 || n < minIndent {
				minIndent = n
			}
		}
	}
	minIndent = max(minIndent, 0)
	var out strings.Builder
	for i, l := range lines {
		stripped := ""
		if !isBlankLine(l) {
			rs := []rune(l)
			stripped = string(rs[min(minIndent, len(rs)):])
		}
		out.WriteString(strings.TrimRight(stripped, " \t\f"))
		if i+1 < len(lines) {
			out.WriteByte('\n')
		}
	}
	return unescapeJava(out.String(), true)
}

// utf16ToString decodes UTF-16, lone surrogates becoming U+FFFD.
func utf16ToString(units []uint16) string { return string(utf16.Decode(units)) }

// ---------------------------------------------------------------------------- operators

type numKind uint8

const (
	numInt numKind = iota
	numLong
	numFloat
	numDouble
)

func numericKind(v *Constant) (numKind, bool) {
	switch v.Kind {
	case ConstByte, ConstShort, ConstChar, ConstInt:
		return numInt, true
	case ConstLong:
		return numLong, true
	case ConstFloat:
		return numFloat, true
	case ConstDouble:
		return numDouble, true
	}
	return 0, false
}

// f2i32 / f2i64 are Rust's saturating float-to-integer `as` casts (NaN is 0), Java's
// narrowing conversion (JLS 5.1.3).
func f2i32(x float64) int32 {
	switch {
	case math.IsNaN(x):
		return 0
	case x >= math.MaxInt32:
		return math.MaxInt32
	case x <= math.MinInt32:
		return math.MinInt32
	}
	return int32(x)
}

func f2i64(x float64) int64 {
	switch {
	case math.IsNaN(x):
		return 0
	case x >= math.MaxInt64:
		return math.MaxInt64
	case x <= math.MinInt64:
		return math.MinInt64
	}
	return int64(x)
}

func asI64(v *Constant) int64 {
	switch v.Kind {
	case ConstFloat, ConstDouble:
		return f2i64(v.F)
	case ConstBoolean, ConstString:
		return 0
	}
	return v.I
}

func asF64(v *Constant) float64 {
	switch v.Kind {
	case ConstFloat, ConstDouble:
		return v.F
	}
	return float64(asI64(v))
}

func f32(x float64) float64 { return float64(float32(x)) }

func unaryConstant(op syntax.UnaryOp, v Constant) *Constant {
	if op == syntax.UNot {
		if v.Kind == ConstBoolean {
			return &Constant{Kind: ConstBoolean, I: 1 - v.I}
		}
		return nil
	}
	k, ok := numericKind(&v)
	if !ok {
		return nil
	}
	switch {
	case op == syntax.UPlus:
		return promote(&v, k)
	case op == syntax.UMinus && k == numInt:
		return &Constant{Kind: ConstInt, I: int64(-int32(asI64(&v)))}
	case op == syntax.UMinus && k == numLong:
		return &Constant{Kind: ConstLong, I: -asI64(&v)}
	case op == syntax.UMinus && k == numFloat:
		return &Constant{Kind: ConstFloat, F: -f32(asF64(&v))}
	case op == syntax.UMinus && k == numDouble:
		return &Constant{Kind: ConstDouble, F: -asF64(&v)}
	case op == syntax.UBitNot && k == numInt:
		return &Constant{Kind: ConstInt, I: int64(^int32(asI64(&v)))}
	case op == syntax.UBitNot && k == numLong:
		return &Constant{Kind: ConstLong, I: ^asI64(&v)}
	}
	return nil
}

func promote(v *Constant, k numKind) *Constant {
	switch k {
	case numInt:
		return &Constant{Kind: ConstInt, I: int64(int32(asI64(v)))}
	case numLong:
		return &Constant{Kind: ConstLong, I: asI64(v)}
	case numFloat:
		return &Constant{Kind: ConstFloat, F: f32(asF64(v))}
	}
	return &Constant{Kind: ConstDouble, F: asF64(v)}
}

func binaryConstant(op syntax.BinaryOp, l, r Constant) *Constant {
	if op == syntax.BAdd && (l.Kind == ConstString || r.Kind == ConstString) {
		return &Constant{Kind: ConstString, S: toJavaString(&l) + toJavaString(&r)}
	}
	if l.Kind == ConstBoolean && r.Kind == ConstBoolean {
		a, b := l.I != 0, r.I != 0
		var v bool
		switch op {
		case syntax.BAnd, syntax.BBitAnd:
			v = a && b
		case syntax.BOr, syntax.BBitOr:
			v = a || b
		case syntax.BBitXor, syntax.BNe:
			v = a != b
		case syntax.BEq:
			v = a == b
		default:
			return nil
		}
		return boolConstant(v)
	}
	lk, ok1 := numericKind(&l)
	rk, ok2 := numericKind(&r)
	if !ok1 || !ok2 {
		return nil
	}
	if op == syntax.BShl || op == syntax.BShr || op == syntax.BUShr {
		// Unary promotion of each operand separately; the result has the left operand's type.
		shift := asI64(&r)
		switch lk {
		case numInt:
			a, s := int32(asI64(&l)), uint(shift&31)
			switch op {
			case syntax.BShl:
				a <<= s
			case syntax.BShr:
				a >>= s
			default:
				a = int32(uint32(a) >> s)
			}
			return &Constant{Kind: ConstInt, I: int64(a)}
		case numLong:
			a, s := asI64(&l), uint(shift&63)
			switch op {
			case syntax.BShl:
				a <<= s
			case syntax.BShr:
				a >>= s
			default:
				a = int64(uint64(a) >> s)
			}
			return &Constant{Kind: ConstLong, I: a}
		}
		return nil
	}
	k := max(lk, rk)
	isCmp := op == syntax.BLt || op == syntax.BGt || op == syntax.BLe || op == syntax.BGe || op == syntax.BEq || op == syntax.BNe
	switch k {
	case numInt, numLong:
		a, b := asI64(&l), asI64(&r)
		if isCmp {
			return boolConstant(compareOp(op, cmpInt(a, b)))
		}
		if k == numInt {
			x, y := int32(a), int32(b)
			var v int32
			switch op {
			case syntax.BMul:
				v = x * y
			case syntax.BDiv:
				if y == 0 {
					return nil
				}
				v = x / y // MinInt32 / -1 wraps, as wrapping_neg
			case syntax.BRem:
				if y == 0 {
					return nil
				}
				v = x % y
			case syntax.BAdd:
				v = x + y
			case syntax.BSub:
				v = x - y
			case syntax.BBitAnd:
				v = x & y
			case syntax.BBitOr:
				v = x | y
			case syntax.BBitXor:
				v = x ^ y
			default:
				return nil
			}
			return &Constant{Kind: ConstInt, I: int64(v)}
		}
		var v int64
		switch op {
		case syntax.BMul:
			v = a * b
		case syntax.BDiv:
			if b == 0 {
				return nil
			}
			v = a / b
		case syntax.BRem:
			if b == 0 {
				return nil
			}
			v = a % b
		case syntax.BAdd:
			v = a + b
		case syntax.BSub:
			v = a - b
		case syntax.BBitAnd:
			v = a & b
		case syntax.BBitOr:
			v = a | b
		case syntax.BBitXor:
			v = a ^ b
		default:
			return nil
		}
		return &Constant{Kind: ConstLong, I: v}
	}
	a, b := asF64(&l), asF64(&r)
	if k == numFloat {
		a, b = f32(a), f32(b)
	}
	if isCmp {
		var v bool
		switch op {
		case syntax.BLt:
			v = a < b
		case syntax.BGt:
			v = a > b
		case syntax.BLe:
			v = a <= b
		case syntax.BGe:
			v = a >= b
		case syntax.BEq:
			v = a == b
		default:
			v = a != b
		}
		return boolConstant(v)
	}
	if k == numFloat {
		x, y := float32(a), float32(b)
		var v float32
		switch op {
		case syntax.BMul:
			v = x * y
		case syntax.BDiv:
			v = x / y
		case syntax.BRem:
			v = float32(math.Mod(float64(x), float64(y)))
		case syntax.BAdd:
			v = x + y
		case syntax.BSub:
			v = x - y
		default:
			return nil
		}
		return &Constant{Kind: ConstFloat, F: float64(v)}
	}
	var v float64
	switch op {
	case syntax.BMul:
		v = a * b
	case syntax.BDiv:
		v = a / b
	case syntax.BRem:
		v = math.Mod(a, b)
	case syntax.BAdd:
		v = a + b
	case syntax.BSub:
		v = a - b
	default:
		return nil
	}
	return &Constant{Kind: ConstDouble, F: v}
}

func boolConstant(b bool) *Constant {
	if b {
		return &Constant{Kind: ConstBoolean, I: 1}
	}
	return &Constant{Kind: ConstBoolean}
}

func cmpInt(a, b int64) int {
	switch {
	case a < b:
		return -1
	case a > b:
		return 1
	}
	return 0
}

func compareOp(op syntax.BinaryOp, c int) bool {
	switch op {
	case syntax.BLt:
		return c < 0
	case syntax.BGt:
		return c > 0
	case syntax.BLe:
		return c <= 0
	case syntax.BGe:
		return c >= 0
	case syntax.BEq:
		return c == 0
	}
	return c != 0
}

// conditionalConstant is JLS 15.25 for constant operands.
func conditionalConstant(cond bool, a, b Constant) *Constant {
	pick := b
	if cond {
		pick = a
	}
	if (a.Kind == ConstBoolean && b.Kind == ConstBoolean) || (a.Kind == ConstString && b.Kind == ConstString) {
		return &pick
	}
	if _, ok := numericKind(&a); !ok {
		return nil
	}
	if _, ok := numericKind(&b); !ok {
		return nil
	}
	return castConstant(pick, conditionalNumericType(&a, &b))
}

// primitiveOf is the type of a constant (ok false: String).
func primitiveOf(v *Constant) (PrimitiveType, bool) {
	switch v.Kind {
	case ConstBoolean:
		return PrimBoolean, true
	case ConstChar:
		return PrimChar, true
	case ConstByte:
		return PrimByte, true
	case ConstShort:
		return PrimShort, true
	case ConstInt:
		return PrimInt, true
	case ConstLong:
		return PrimLong, true
	case ConstFloat:
		return PrimFloat, true
	case ConstDouble:
		return PrimDouble, true
	}
	return 0, false
}

func conditionalNumericType(a, b *Constant) PrimitiveType {
	ta, ok := primitiveOf(a)
	if !ok {
		ta = PrimInt
	}
	tb, ok := primitiveOf(b)
	if !ok {
		tb = PrimInt
	}
	if ta == tb {
		return ta
	}
	fits := func(v *Constant, t PrimitiveType) bool {
		if v.Kind != ConstInt {
			return false
		}
		switch t {
		case PrimByte:
			return v.I >= math.MinInt8 && v.I <= math.MaxInt8
		case PrimShort:
			return v.I >= math.MinInt16 && v.I <= math.MaxInt16
		case PrimChar:
			return v.I >= 0 && v.I <= math.MaxUint16
		}
		return false
	}
	small := func(t PrimitiveType) bool { return t == PrimByte || t == PrimShort || t == PrimChar }
	switch {
	case (ta == PrimByte && tb == PrimShort) || (ta == PrimShort && tb == PrimByte):
		return PrimShort
	case small(ta) && tb == PrimInt && fits(b, ta):
		return ta
	case ta == PrimInt && small(tb) && fits(a, tb):
		return tb
	}
	ka, ok := numericKind(a)
	if !ok {
		ka = numInt
	}
	kb, ok := numericKind(b)
	if !ok {
		kb = numInt
	}
	return [...]PrimitiveType{PrimInt, PrimLong, PrimFloat, PrimDouble}[max(ka, kb)]
}

// castConstant is casting conversion to a primitive type (JLS 5.5) for a constant.
func castConstant(v Constant, to PrimitiveType) *Constant {
	if to == PrimBoolean || v.Kind == ConstBoolean {
		if to == PrimBoolean && v.Kind == ConstBoolean {
			return &v
		}
		return nil
	}
	if _, ok := numericKind(&v); !ok {
		return nil
	}
	isFloat := v.Kind == ConstFloat || v.Kind == ConstDouble
	// Floating to integral narrowing goes through int (or long) first (JLS 5.1.3).
	asInt := func() int32 {
		if isFloat {
			return f2i32(asF64(&v))
		}
		return int32(asI64(&v))
	}
	switch to {
	case PrimByte:
		return &Constant{Kind: ConstByte, I: int64(int8(asInt()))}
	case PrimShort:
		return &Constant{Kind: ConstShort, I: int64(int16(asInt()))}
	case PrimChar:
		return &Constant{Kind: ConstChar, I: int64(uint16(asInt()))}
	case PrimInt:
		return &Constant{Kind: ConstInt, I: int64(asInt())}
	case PrimLong:
		if isFloat {
			return &Constant{Kind: ConstLong, I: f2i64(asF64(&v))}
		}
		return &Constant{Kind: ConstLong, I: asI64(&v)}
	case PrimFloat:
		switch v.Kind {
		case ConstLong:
			return &Constant{Kind: ConstFloat, F: float64(float32(v.I))}
		case ConstDouble:
			return &Constant{Kind: ConstFloat, F: f32(v.F)}
		}
		return &Constant{Kind: ConstFloat, F: f32(asF64(&v))}
	case PrimDouble:
		return &Constant{Kind: ConstDouble, F: asF64(&v)}
	}
	return nil
}

// coerceToFieldType is assignment conversion of a constant to a field type (JLS 5.2):
// widening, or narrowing of an int-ish constant to byte/short/char when representable.
// isString: the field is a String (to is ignored).
func coerceToFieldType(v Constant, to PrimitiveType, isString bool) *Constant {
	if isString {
		if v.Kind == ConstString {
			return &v
		}
		return nil
	}
	if to == PrimBoolean {
		if v.Kind == ConstBoolean {
			return &v
		}
		return nil
	}
	from, ok := primitiveOf(&v)
	if !ok || from == PrimBoolean {
		return nil
	}
	widening := from == to
	switch from {
	case PrimByte:
		widening = widening || to == PrimShort || to == PrimInt || to == PrimLong || to == PrimFloat || to == PrimDouble
	case PrimShort, PrimChar:
		widening = widening || to == PrimInt || to == PrimLong || to == PrimFloat || to == PrimDouble
	case PrimInt:
		widening = widening || to == PrimLong || to == PrimFloat || to == PrimDouble
	case PrimLong:
		widening = widening || to == PrimFloat || to == PrimDouble
	case PrimFloat:
		widening = widening || to == PrimDouble
	}
	narrowing := false
	if (from == PrimByte || from == PrimShort || from == PrimChar || from == PrimInt) && (to == PrimByte || to == PrimShort || to == PrimChar) {
		x := asI64(&v)
		switch to {
		case PrimByte:
			narrowing = x >= math.MinInt8 && x <= math.MaxInt8
		case PrimShort:
			narrowing = x >= math.MinInt16 && x <= math.MaxInt16
		default:
			narrowing = x >= 0 && x <= math.MaxUint16
		}
	}
	if !widening && !narrowing {
		return nil
	}
	return castConstant(v, to)
}

// toJavaString is string conversion (JLS 5.1.11) of a constant.
func toJavaString(v *Constant) string {
	switch v.Kind {
	case ConstBoolean:
		return strconv.FormatBool(v.I != 0)
	case ConstChar:
		return utf16ToString([]uint16{uint16(v.I)})
	case ConstFloat:
		return javaFloatToString(v.F, 32)
	case ConstDouble:
		return javaFloatToString(v.F, 64)
	case ConstString:
		return v.S
	}
	return strconv.FormatInt(v.I, 10)
}

// javaFloatToString is Double.toString / Float.toString (shortest repr, JDK 19+).
func javaFloatToString(x float64, bits int) string {
	switch {
	case math.IsNaN(x):
		return "NaN"
	case math.IsInf(x, 1):
		return "Infinity"
	case math.IsInf(x, -1):
		return "-Infinity"
	case x == 0:
		if math.Signbit(x) {
			return "-0.0"
		}
		return "0.0"
	}
	sci := strconv.FormatFloat(x, 'e', -1, bits) // -1.2345e+06
	mantissa, expText, _ := strings.Cut(sci, "e")
	exp, _ := strconv.Atoi(expText)
	var digits strings.Builder
	for i := 0; i < len(mantissa); i++ {
		if c := mantissa[i]; c >= '0' && c <= '9' {
			digits.WriteByte(c)
		}
	}
	d := digits.String()
	var out strings.Builder
	if mantissa[0] == '-' {
		out.WriteByte('-')
	}
	if exp >= -3 && exp < 7 {
		if exp >= 0 {
			intLen := exp + 1
			padded := d
			for len(padded) < intLen {
				padded += "0"
			}
			out.WriteString(padded[:intLen])
			out.WriteByte('.')
			if frac := padded[intLen:]; frac != "" {
				out.WriteString(frac)
			} else {
				out.WriteByte('0')
			}
		} else {
			out.WriteString("0.")
			out.WriteString(strings.Repeat("0", -exp-1))
			out.WriteString(d)
		}
	} else {
		out.WriteString(d[:1])
		out.WriteByte('.')
		if len(d) > 1 {
			out.WriteString(d[1:])
		} else {
			out.WriteByte('0')
		}
		out.WriteByte('E')
		out.WriteString(strconv.Itoa(exp))
	}
	return out.String()
}
