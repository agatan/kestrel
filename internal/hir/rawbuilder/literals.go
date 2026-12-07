package rawbuilder

// Port of crates/kestrel_hir_builder/src/literals.rs: generateConstantExpressionByLiteral
// (AbstractRawFirBuilder.kt), parseCharacter, escapedStringToCharacter (ConversionUtils.kt),
// parseNumericLiteral and hasIllegallyPositionedUnderscore (ConstantExpressionUtils.kt);
// java.lang.Long/Double/Float parsing is emulated.

import (
	"strconv"
	"strings"
	"unicode/utf16"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

type numberKind uint8

const (
	numLong numberKind = iota
	numFloat
	numDouble
)

// number is the result of parseNumericLiteral.
type number struct {
	kind numberKind
	i    int64
	f    float64
}

// generateConstantExpressionByLiteral is generateConstantExpressionByLiteral.
func (b *builder) generateConstantExpressionByLiteral(expression syntax.NodeID) sema.ExprId {
	text := b.text(expression)
	source := b.src(expression)
	reportIncorrectConstant := func(kind hir.DiagnosticKind) sema.ExprId {
		return b.errorExpr(source, hir.NewDiagnostic(kind, "Incorrect constant expression: "+text))
	}
	k := b.kind(expression)
	switch k {
	case syntax.INTEGER_CONSTANT, syntax.FLOAT_CONSTANT:
		isFloat := k == syntax.FLOAT_CONSTANT
		if hasIllegallyPositionedUnderscore(text, isFloat) {
			return reportIncorrectConstant(hir.DiagIllegalUnderscore)
		}
		converted, ok := parseNumericLiteral(text, isFloat)
		if isFloat {
			switch {
			case ok && converted.kind == numFloat:
				return b.literal(source, hir.LitFloat, hir.LiteralValue{Kind: hir.ValFloat, F: converted.f})
			case ok && converted.kind == numDouble:
				return b.literal(source, hir.LitDouble, hir.LiteralValue{Kind: hir.ValDouble, F: converted.f})
			}
			return b.errorExpr(source, hir.NewDiagnostic(hir.DiagFloatLiteralOutOfRange, "Incorrect double: "+text))
		}
		diagnostic := hir.DiagIllegalConstExpression
		var kind hir.LiteralKind
		hasNumber := false
		var v int64
		switch {
		case !ok:
			diagnostic = hir.DiagIntLiteralOutOfRange
			kind = hir.LitIntegerLiteral
		case converted.kind != numLong:
			return reportIncorrectConstant(hir.DiagIllegalConstExpression)
		case hasUnsignedLongSuffix(text):
			if strings.HasSuffix(text, "l") {
				diagnostic = hir.DiagWrongLongSuffix
			} else {
				v, hasNumber = converted.i, true
			}
			kind = hir.LitUnsignedLong
		case hasLongSuffix(text):
			if strings.HasSuffix(text, "l") {
				diagnostic = hir.DiagWrongLongSuffix
			} else {
				v, hasNumber = converted.i, true
			}
			kind = hir.LitLong
		case hasUnsignedSuffix(text):
			v, hasNumber = converted.i, true
			kind = hir.LitUnsignedIntegerLiteral
		default:
			v, hasNumber = converted.i, true
			kind = hir.LitIntegerLiteral
		}
		if hasLeadingZeros(text) {
			diagnostic = hir.DiagIntLiteralWithLeadingZeros
			hasNumber = false
		}
		if hasNumber {
			return b.literal(source, kind, hir.LiteralValue{Kind: hir.ValInteger, I: v})
		}
		return b.errorExpr(source, hir.NewDiagnostic(diagnostic, "Incorrect integer: "+text))
	case syntax.CHARACTER_CONSTANT:
		c, d, ok := parseCharacter(text)
		if ok {
			return b.literal(source, hir.LitChar, hir.LiteralValue{Kind: hir.ValChar, I: int64(c)})
		}
		return b.errorExpr(source, hir.NewDiagnostic(d, "Incorrect character: "+text))
	case syntax.BOOLEAN_CONSTANT:
		switch text {
		case "true":
			return b.literal(source, hir.LitBoolean, hir.LiteralValue{Kind: hir.ValBool, I: 1})
		case "false":
			return b.literal(source, hir.LitBoolean, hir.LiteralValue{Kind: hir.ValBool})
		}
		// parseBoolean throws in Kotlin; only reachable for malformed trees.
		return reportIncorrectConstant(hir.DiagIllegalConstExpression)
	case syntax.NULL:
		return b.literal(source, hir.LitNull, hir.LiteralValue{Kind: hir.ValNull})
	}
	return b.errorExpr(source, hir.SyntaxDiagnostic("Unknown literal type: "+text))
}

func (b *builder) literal(source hir.Source, kind hir.LiteralKind, value hir.LiteralValue) sema.ExprId {
	return b.expr(source, alloc(&b.slabs.Literal, hir.Literal{Kind: kind, Value: value}))
}

func hasLeadingZeros(text string) bool {
	return len(text) > 1 && text[0] == '0' && (text[1] >= '0' && text[1] <= '9' || text[1] == '_')
}

func hasLongSuffix(text string) bool {
	return strings.HasSuffix(text, "l") || strings.HasSuffix(text, "L")
}
func hasUnsignedSuffix(text string) bool {
	return strings.HasSuffix(text, "u") || strings.HasSuffix(text, "U")
}
func hasUnsignedLongSuffix(text string) bool {
	return strings.HasSuffix(text, "ul") || strings.HasSuffix(text, "uL") || strings.HasSuffix(text, "Ul") || strings.HasSuffix(text, "UL")
}
func hasFloatSuffix(text string) bool {
	return strings.HasSuffix(text, "f") || strings.HasSuffix(text, "F")
}

// parseNumericLiteral is parseNumericLiteral(text, isFloatingPointLiteral).
func parseNumericLiteral(text string, isFloatingPoint bool) (number, bool) {
	canonical := strings.ReplaceAll(text, "_", "")
	if isFloatingPoint {
		return parseDecimalNumberLiteral(canonical)
	}
	v, ok := parseLongNumericLiteral(canonical)
	return number{kind: numLong, i: v}, ok
}

func parseLongNumericLiteral(text string) (int64, bool) {
	isUnsigned, n := false, text
	switch {
	case hasUnsignedLongSuffix(text):
		isUnsigned, n = true, text[:len(text)-2]
	case hasUnsignedSuffix(text):
		isUnsigned, n = true, text[:len(text)-1]
	case hasLongSuffix(text):
		n = text[:len(text)-1]
	}
	digits, radix := n, 10
	switch {
	case strings.HasPrefix(n, "0x") || strings.HasPrefix(n, "0X"):
		digits, radix = n[2:], 16
	case strings.HasPrefix(n, "0b") || strings.HasPrefix(n, "0B"):
		digits, radix = n[2:], 2
	}
	if isUnsigned {
		// Long.parseUnsignedLong rejects a leading `-` and takes a leading `+`.
		if strings.HasPrefix(digits, "-") {
			return 0, false
		}
		v, err := strconv.ParseUint(strings.TrimPrefix(digits, "+"), radix, 64)
		return int64(v), err == nil && digits != "+"
	}
	v, err := strconv.ParseInt(digits, radix, 64)
	return v, err == nil
}

func parseDecimalNumberLiteral(text string) (number, bool) {
	if hasFloatSuffix(text) {
		f, ok := javaParseFloat(text[:len(text)-1])
		return number{kind: numFloat, f: f}, ok
	}
	d, ok := javaParseDouble(text)
	return number{kind: numDouble, f: d}, ok
}

// javaParseDouble is java.lang.Double.parseDouble for the decimal literal syntax of Kotlin (an
// optional d/D suffix is accepted as in Java).
func javaParseDouble(text string) (float64, bool) {
	t := strings.TrimSpace(text)
	t = strings.TrimSuffix(strings.TrimSuffix(t, "d"), "D")
	if !isJavaDecimal(t) {
		return 0, false
	}
	v, err := strconv.ParseFloat(t, 64)
	return v, err == nil || isRangeErr(err)
}

func javaParseFloat(text string) (float64, bool) {
	t := strings.TrimSpace(text)
	if !isJavaDecimal(t) {
		return 0, false
	}
	v, err := strconv.ParseFloat(t, 32)
	return v, err == nil || isRangeErr(err)
}

func isRangeErr(err error) bool {
	ne, ok := err.(*strconv.NumError)
	return ok && ne.Err == strconv.ErrRange
}

// isJavaDecimal: a decimal floating literal accepted by Java
// (`[+-]digits[.digits][(e|E)[+-]digits]`, at least one digit in the mantissa).
func isJavaDecimal(t string) bool {
	i := 0
	if i < len(t) && (t[i] == '+' || t[i] == '-') {
		i++
	}
	mantissa := 0
	for i < len(t) && isDigit(t[i]) {
		i++
		mantissa++
	}
	if i < len(t) && t[i] == '.' {
		i++
		for i < len(t) && isDigit(t[i]) {
			i++
			mantissa++
		}
	}
	if mantissa == 0 {
		return false
	}
	if i < len(t) && (t[i] == 'e' || t[i] == 'E') {
		i++
		if i < len(t) && (t[i] == '+' || t[i] == '-') {
			i++
		}
		start := i
		for i < len(t) && isDigit(t[i]) {
			i++
		}
		if i == start {
			return false
		}
	}
	return i == len(t)
}

func isDigit(c byte) bool { return c >= '0' && c <= '9' }

// hasIllegallyPositionedUnderscore is hasIllegallyPositionedUnderscore(text, isFloatingPoint).
func hasIllegallyPositionedUnderscore(text string, isFloatingPoint bool) bool {
	bad := func(s string) bool { return strings.HasPrefix(s, "_") || strings.HasSuffix(s, "_") }
	if !isFloatingPoint {
		start, end := 0, len(text)
		if len(text) >= 2 && text[0] == '0' && strings.IndexByte("xXbB", text[1]) >= 0 {
			start += 2
		}
		if strings.HasSuffix(text, "l") || strings.HasSuffix(text, "L") {
			end = max(end-1, 0)
		}
		if start > end {
			return false
		}
		return bad(text[start:end])
	}
	// `([_\d]*)\.?([_\d]*)e?[+-]?([_\d]*)[f]?` with findAll; every component is optional and
	// the character classes are disjoint, so greedy matching equals the regex semantics.
	digitOrUnderscore := func(c byte) bool { return c == '_' || isDigit(c) }
	for pos := 0; pos <= len(text); {
		start, i := pos, pos
		for i < len(text) && digitOrUnderscore(text[i]) {
			i++
		}
		g1 := text[start:i]
		if i < len(text) && text[i] == '.' {
			i++
		}
		g2s := i
		for i < len(text) && digitOrUnderscore(text[i]) {
			i++
		}
		g2 := text[g2s:i]
		if i < len(text) && text[i] == 'e' {
			i++
		}
		if i < len(text) && (text[i] == '+' || text[i] == '-') {
			i++
		}
		g3s := i
		for i < len(text) && digitOrUnderscore(text[i]) {
			i++
		}
		g3 := text[g3s:i]
		if i < len(text) && text[i] == 'f' {
			i++
		}
		if bad(text[start:i]) || bad(g1) || bad(g2) || bad(g3) {
			return true
		}
		if i == start {
			pos = i + 1
		} else {
			pos = i
		}
		// findAll continues after an empty match at the end; stop there.
		if i == len(text) && i == start {
			break
		}
	}
	return false
}

// parseCharacter is String.parseCharacter(): the UTF-16 unit, or the diagnostic.
func parseCharacter(text string) (uint32, hir.DiagnosticKind, bool) {
	rs := []rune(text)
	if len(rs) < 2 || rs[0] != '\'' || rs[len(rs)-1] != '\'' {
		return 0, hir.DiagIncorrectCharacterLiteral, false
	}
	inner := string(rs[1 : len(rs)-1])
	u := utf16.Encode([]rune(inner))
	if len(u) == 0 {
		return 0, hir.DiagEmptyCharacterLiteral, false
	}
	if u[0] != '\\' {
		if len(u) == 1 {
			return uint32(u[0]), 0, true
		}
		return 0, hir.DiagTooManyCharactersInCharacterLiteral, false
	}
	return escapedStringToCharacter(inner)
}

// escapedStringToCharacter is escapedStringToCharacter(text).
func escapedStringToCharacter(text string) (uint32, hir.DiagnosticKind, bool) {
	escape, ok := strings.CutPrefix(text, `\`)
	if !ok {
		return 0, hir.DiagIllegalEscape, false
	}
	u := utf16.Encode([]rune(escape))
	switch {
	case len(u) == 1:
		return translateEscape(u[0])
	case len(u) == 5 && u[0] == 'u':
		// toIntOrNull(16) accepts a sign; toChar() keeps the low 16 bits.
		v, err := strconv.ParseInt(escape[1:], 16, 32)
		if err != nil {
			return 0, hir.DiagIllegalEscape, false
		}
		return uint32(v) & 0xFFFF, 0, true
	}
	return 0, hir.DiagIllegalEscape, false
}

func translateEscape(c uint16) (uint32, hir.DiagnosticKind, bool) {
	switch c {
	case 't':
		return '\t', 0, true
	case 'b':
		return 0x08, 0, true
	case 'n':
		return '\n', 0, true
	case 'r':
		return '\r', 0, true
	case '\'', '"', '\\', '$':
		return uint32(c), 0, true
	}
	return 0, hir.DiagIllegalEscape, false
}

// appendUTF16 appends the UTF-16 encoding of s.
func appendUTF16(dst []uint16, s string) []uint16 {
	for _, r := range s {
		dst = utf16.AppendRune(dst, r)
	}
	return dst
}

// utf16Lossy is String::from_utf16_lossy (lone surrogates become U+FFFD).
func utf16Lossy(u []uint16) string { return string(utf16.Decode(u)) }
