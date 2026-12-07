// Package rsdebug prints Go values in the format of Rust's `{:?}` (derived Debug), so that the
// differential tests can compare Go structures with the Rust kestrel's Debug output byte for byte.
//
// Mapping: a struct prints as `Name { field: value, .. }` with its Go type name and the field
// names of the `rs:"name"` tags (else the snake_case Go name; `rs:"-"` skips a field); Opt as
// Some(v)/None; a pointer as Some(v)/None unless tagged `rs:",box"` (a Rust Box, printed as its
// target) or `rs:",zero"` (a plain Rust value kept behind a pointer that is nil when empty,
// printed as its target or the zero value); slices as [a, b]; strings quoted and escaped like Rust; floats like Rust. Types with
// a RustDebug method print themselves (Rust enums). A layout registered for a type name
// (RegisterLayout) fixes the field order and adds Rust-only fields printed with a fixed text.
package rsdebug

import (
	"math"
	"math/big"
	"reflect"
	"strconv"
	"strings"
	"sync"
	"unicode"
	"unicode/utf8"
)

// Opt is an optional value (Rust Option<T> of a non-pointer T).
type Opt[T any] struct {
	V   T
	Set bool
}

func Some[T any](v T) Opt[T] { return Opt[T]{V: v, Set: true} }

// Debugger is implemented by types that print themselves (Rust enums).
type Debugger interface {
	RustDebug(p *Printer)
}

// Field is one field of a registered layout: Empty is printed for a field the Go type lacks.
type Field struct {
	Name  string
	Empty string
}

var layouts sync.Map // reflect.Type -> []Field

// RegisterLayout fixes the Rust field order of a struct type.
func RegisterLayout(t reflect.Type, fields []Field) { layouts.Store(t, fields) }

// Printer accumulates Debug text.
type Printer struct {
	B []byte
}

func Sprint(v any) string {
	var p Printer
	p.Value(v)
	return string(p.B)
}

func (p *Printer) Str(s string) { p.B = append(p.B, s...) }

// Value prints any value.
func (p *Printer) Value(v any) { p.value(reflect.ValueOf(v), "") }

// Variant prints a tuple variant `Name(a, b)` (no parentheses without values).
func (p *Printer) Variant(name string, values ...any) {
	p.Str(name)
	if len(values) == 0 {
		return
	}
	p.B = append(p.B, '(')
	for i, v := range values {
		if i > 0 {
			p.Str(", ")
		}
		p.Value(v)
	}
	p.B = append(p.B, ')')
}

// StructVariant prints `Name { k: v, .. }` from alternating names and values.
func (p *Printer) StructVariant(name string, kv ...any) {
	p.Str(name)
	if len(kv) == 0 {
		return
	}
	p.Str(" { ")
	for i := 0; i < len(kv); i += 2 {
		if i > 0 {
			p.Str(", ")
		}
		p.Str(kv[i].(string))
		p.Str(": ")
		p.Value(kv[i+1])
	}
	p.Str(" }")
}

// Tuple prints `(a, b)`.
func (p *Printer) Tuple(values ...any) {
	p.B = append(p.B, '(')
	for i, v := range values {
		if i > 0 {
			p.Str(", ")
		}
		p.Value(v)
	}
	if len(values) == 1 {
		p.B = append(p.B, ',')
	}
	p.B = append(p.B, ')')
}

var debuggerType = reflect.TypeFor[Debugger]()

func snake(name string) string {
	var b strings.Builder
	for i, r := range name {
		if unicode.IsUpper(r) {
			if i > 0 {
				b.WriteByte('_')
			}
			b.WriteRune(unicode.ToLower(r))
		} else {
			b.WriteRune(r)
		}
	}
	return b.String()
}

func (p *Printer) value(v reflect.Value, tag string) {
	if !v.IsValid() {
		p.Str("None")
		return
	}
	// A pointer prints as Some/None (or its target): its target prints itself.
	if v.Kind() != reflect.Pointer && v.Type().Implements(debuggerType) {
		v.Interface().(Debugger).RustDebug(p)
		return
	}
	if v.Kind() != reflect.Pointer && reflect.PointerTo(v.Type()).Implements(debuggerType) && v.CanAddr() {
		v.Addr().Interface().(Debugger).RustDebug(p)
		return
	}
	switch v.Kind() {
	case reflect.Bool:
		p.B = strconv.AppendBool(p.B, v.Bool())
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64:
		p.B = strconv.AppendInt(p.B, v.Int(), 10)
	case reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		p.B = strconv.AppendUint(p.B, v.Uint(), 10)
	case reflect.Float32:
		p.B = AppendFloat(p.B, v.Float(), 32)
	case reflect.Float64:
		p.B = AppendFloat(p.B, v.Float(), 64)
	case reflect.String:
		p.B = AppendQuoted(p.B, v.String())
	case reflect.Slice, reflect.Array:
		p.B = append(p.B, '[')
		for i := 0; i < v.Len(); i++ {
			if i > 0 {
				p.Str(", ")
			}
			p.value(v.Index(i), "")
		}
		p.B = append(p.B, ']')
	case reflect.Pointer:
		box := strings.HasSuffix(tag, ",box")
		if strings.HasSuffix(tag, ",zero") {
			// A non-optional Rust value stored behind a pointer that is nil when empty.
			if v.IsNil() {
				p.value(reflect.Zero(v.Type().Elem()), "")
			} else {
				p.value(v.Elem(), "")
			}
			return
		}
		if v.IsNil() {
			p.Str("None")
			return
		}
		if box {
			p.value(v.Elem(), "")
			return
		}
		p.Str("Some(")
		p.value(v.Elem(), "")
		p.B = append(p.B, ')')
	case reflect.Interface:
		if v.IsNil() {
			p.Str("None")
			return
		}
		p.value(v.Elem(), tag)
	case reflect.Struct:
		t := v.Type()
		if strings.HasPrefix(t.Name(), "Opt[") {
			if v.Field(1).Bool() {
				p.Str("Some(")
				p.value(v.Field(0), "")
				p.B = append(p.B, ')')
			} else {
				p.Str("None")
			}
			return
		}
		p.structValue(v)
	default:
		panic("rsdebug: unsupported kind " + v.Kind().String())
	}
}

func fieldName(f reflect.StructField) (name, opts string) {
	tag, ok := f.Tag.Lookup("rs")
	if !ok {
		return snake(f.Name), ""
	}
	name, opts, _ = strings.Cut(tag, ",")
	if opts != "" {
		opts = "," + opts
	}
	if name == "" {
		name = snake(f.Name)
	}
	return name, opts
}

func (p *Printer) structValue(v reflect.Value) {
	t := v.Type()
	name := t.Name()
	p.Str(name)
	type fv struct {
		name, opts string
		v          reflect.Value
	}
	var fields []fv
	byName := map[string]fv{}
	for i := 0; i < t.NumField(); i++ {
		f := t.Field(i)
		if !f.IsExported() {
			continue
		}
		n, o := fieldName(f)
		if n == "-" {
			continue
		}
		x := fv{n, o, v.Field(i)}
		fields = append(fields, x)
		byName[n] = x
	}
	if l, ok := layouts.Load(t); ok {
		lay := l.([]Field)
		fields = fields[:0]
		for _, f := range lay {
			if x, ok := byName[f.Name]; ok {
				fields = append(fields, x)
			} else {
				fields = append(fields, fv{name: f.Name, opts: "=" + f.Empty})
			}
		}
	}
	if len(fields) == 0 {
		return
	}
	p.Str(" { ")
	for i, f := range fields {
		if i > 0 {
			p.Str(", ")
		}
		p.Str(f.name)
		p.Str(": ")
		if strings.HasPrefix(f.opts, "=") {
			p.Str(f.opts[1:])
			continue
		}
		p.value(f.v, f.opts)
	}
	p.Str(" }")
}

// AppendFloat formats like Rust's Debug for f32/f64: the shortest round-tripping digits, in
// exponent form (`1e16`, `1.5e-7`) when the magnitude is below 1e-4 or at least 1e16, else in
// decimal form with at least one fractional digit (`1.0`).
func AppendFloat(b []byte, f float64, bits int) []byte {
	switch {
	case math.IsNaN(f):
		return append(b, "NaN"...)
	case math.IsInf(f, 1):
		return append(b, "inf"...)
	case math.IsInf(f, -1):
		return append(b, "-inf"...)
	}
	neg, digits, exp := shortest(f, bits)
	if neg {
		b = append(b, '-')
	}
	a := math.Abs(f)
	if a != 0 && (a < 1e-4 || a >= 1e16) {
		b = append(b, digits[0])
		if len(digits) > 1 {
			b = append(b, '.')
			b = append(b, digits[1:]...)
		}
		b = append(b, 'e')
		return strconv.AppendInt(b, int64(exp), 10)
	}
	b = appendPlain(b, digits, exp)
	if exp >= len(digits)-1 {
		b = append(b, ".0"...)
	}
	return b
}

// AppendDisplayFloat appends Rust's `{}` of a float: the shortest round-trip digits, never in
// exponential form, without a fractional part for integral values.
func AppendDisplayFloat(b []byte, f float64, bits int) []byte {
	switch {
	case math.IsNaN(f):
		return append(b, "NaN"...)
	case math.IsInf(f, 1):
		return append(b, "inf"...)
	case math.IsInf(f, -1):
		return append(b, "-inf"...)
	}
	neg, digits, exp := shortest(f, bits)
	if neg {
		b = append(b, '-')
	}
	return appendPlain(b, digits, exp)
}

// appendPlain writes digits d.ddd x 10^exp in positional notation.
func appendPlain(b []byte, digits string, exp int) []byte {
	switch {
	case exp < 0:
		b = append(b, "0."...)
		b = append(b, strings.Repeat("0", -exp-1)...)
		return append(b, digits...)
	case exp >= len(digits)-1:
		b = append(b, digits...)
		return append(b, strings.Repeat("0", exp-len(digits)+1)...)
	}
	b = append(b, digits[:exp+1]...)
	b = append(b, '.')
	return append(b, digits[exp+1:]...)
}

// shortest are the shortest round-trip decimal digits of f (d.ddd x 10^exp) as Rust's
// flt2dec chooses them: of two shortest candidates exactly as far from f, the one of larger
// magnitude (Go's strconv rounds that tie to even).
func shortest(f float64, bits int) (neg bool, digits string, exp int) {
	s := strconv.FormatFloat(f, 'e', -1, bits) // -1.2345e+06
	if s[0] == '-' {
		neg, s = true, s[1:]
	}
	mant, e, _ := strings.Cut(s, "e")
	exp, _ = strconv.Atoi(e)
	digits = strings.Replace(mant, ".", "", 1)
	if f == 0 || len(digits) == 0 {
		return neg, digits, exp
	}
	up := []byte(digits)
	i := len(up) - 1
	for ; i >= 0 && up[i] == '9'; i-- {
		up[i] = '0'
	}
	if i < 0 {
		return neg, digits, exp // carrying into a new digit: not a same-length candidate
	}
	up[i]++
	alt := string(up)
	altText := alt[:1] + "." + alt[1:] + "e" + strconv.Itoa(exp)
	if v, err := strconv.ParseFloat(altText, bits); err != nil || v != math.Abs(f) {
		return neg, digits, exp
	}
	exact := new(big.Rat).SetFloat64(math.Abs(f))
	cand, ok1 := new(big.Rat).SetString(digits[:1] + "." + digits[1:] + "e" + strconv.Itoa(exp))
	other, ok2 := new(big.Rat).SetString(altText)
	if !ok1 || !ok2 {
		return neg, digits, exp
	}
	d1 := new(big.Rat).Sub(exact, cand)
	d2 := new(big.Rat).Sub(other, exact)
	if d1.Cmp(d2) == 0 {
		return neg, alt, exp
	}
	return neg, digits, exp
}

// AppendQuoted quotes s like Rust's Debug for str (char::escape_debug).
func AppendQuoted(b []byte, s string) []byte {
	b = append(b, '"')
	for i := 0; i < len(s); {
		r, size := utf8.DecodeRuneInString(s[i:])
		if r == utf8.RuneError && size == 1 {
			// Not representable in a Rust str; never produced by the decoders.
			b = append(b, `\u{fffd}`...)
			i++
			continue
		}
		i += size
		switch r {
		case '\t':
			b = append(b, `\t`...)
		case '\r':
			b = append(b, `\r`...)
		case '\n':
			b = append(b, `\n`...)
		case '\\':
			b = append(b, `\\`...)
		case '"':
			b = append(b, `\"`...)
		case 0:
			b = append(b, `\0`...)
		default:
			if r < 0x20 || r == 0x7f || !printable(r) {
				b = append(b, `\u{`...)
				b = strconv.AppendUint(b, uint64(r), 16)
				b = append(b, '}')
			} else {
				b = utf8.AppendRune(b, r)
			}
		}
	}
	return append(b, '"')
}

// printable approximates Rust's char::is_printable without grapheme extenders (which
// escape_debug escapes): graphic characters except non-ASCII spaces (Zs) and grapheme extenders.
// Checked against rustc 1.95 for U+0080..U+00FF and a sample of other classes
// (TestQuotedMatchesRust).
func printable(r rune) bool {
	if r < 0x80 {
		return true
	}
	// Grapheme_Extend = Mn + Me + Other_Grapheme_Extend (e.g. U+09BE, a spacing mark).
	return unicode.IsGraphic(r) && !unicode.In(r, unicode.Zs, unicode.Mn, unicode.Me, unicode.Other_Grapheme_Extend)
}

// AppendEscapedChar appends char::escape_debug of r (both quotes escaped).
func AppendEscapedChar(b []byte, r rune) []byte {
	switch r {
	case '\'':
		return append(b, `\'`...)
	case '"':
		return append(b, `\"`...)
	}
	q := AppendQuoted(nil, string(r))
	return append(b, q[1:len(q)-1]...)
}
