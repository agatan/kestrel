package java

// Port of crates/ktrs_java/src/render.rs: a stable textual dump of the Java model (tests,
// differential oracle). Origins and source spans are left out; type parameter references are
// rendered by name.

import (
	"fmt"
	"math"
	"slices"
	"strconv"
	"strings"
	"unicode"
)

// RenderClass renders a class, one line per element.
func RenderClass(c *Class) string {
	var b strings.Builder
	var flags []string
	for _, f := range []struct {
		on   bool
		name string
	}{{c.IsInterface, "interface"}, {c.IsAnnotationType, "annotation"}, {c.IsEnum, "enum"}, {c.IsRecord, "record"},
		{c.IsValue, "value"}, {c.IsSealed, "sealed"}, {c.IsDeprecatedInJavadoc, "deprecated-doc"}} {
		if f.on {
			flags = append(flags, f.name)
		}
	}
	b.WriteString(modifiers(&c.Modifiers))
	b.WriteString("class ")
	b.WriteString(c.ClassId.String())
	typeParameters(&b, c.TypeParameters)
	b.WriteString(" [")
	b.WriteString(strings.Join(flags, " "))
	b.WriteString("]\n")
	for i := range c.Annotations {
		b.WriteString("  ")
		annotation(&b, &c.Annotations[i])
		b.WriteByte('\n')
	}
	for i := range c.Supertypes {
		b.WriteString("  super ")
		classifier(&b, &c.Supertypes[i])
		b.WriteByte('\n')
	}
	for i := range c.PermittedTypes {
		b.WriteString("  permits ")
		classifier(&b, &c.PermittedTypes[i])
		b.WriteByte('\n')
	}
	if len(c.InnerClassNames) > 0 {
		inner := make([]string, len(c.InnerClassNames))
		for i, n := range c.InnerClassNames {
			inner[i] = n.String()
		}
		slices.Sort(inner)
		b.WriteString("  inner ")
		b.WriteString(strings.Join(inner, ", "))
		b.WriteByte('\n')
	}
	for i := range c.Fields {
		b.WriteString("  ")
		renderField(&b, &c.Fields[i])
		b.WriteByte('\n')
	}
	for i := range c.Constructors {
		b.WriteString("  ")
		renderConstructor(&b, &c.Constructors[i])
		b.WriteByte('\n')
	}
	for i := range c.Methods {
		b.WriteString("  ")
		renderMethod(&b, &c.Methods[i])
		b.WriteByte('\n')
	}
	for i := range c.RecordComponents {
		rc := &c.RecordComponents[i]
		b.WriteString("  component ")
		annotations(&b, rc.Annotations)
		b.WriteString(modifiers(&rc.Modifiers))
		b.WriteByte(' ')
		b.WriteString(rc.Name.String())
		b.WriteString(": ")
		renderType(&b, &rc.Type)
		if rc.IsVararg {
			b.WriteString(" vararg")
		}
		b.WriteByte('\n')
	}
	if c.HasDefaultConstructor {
		b.WriteString("  has-default-constructor\n")
	}
	return b.String()
}

func renderField(b *strings.Builder, f *Field) {
	annotations(b, f.Annotations)
	b.WriteString(modifiers(&f.Modifiers))
	b.WriteString("field ")
	b.WriteString(f.Name.String())
	b.WriteString(": ")
	renderType(b, &f.Type)
	if f.IsEnumEntry {
		b.WriteString(" enum-entry")
	}
	if f.InitializerValue != nil {
		b.WriteString(" = ")
		constant(b, f.InitializerValue)
	}
	if f.IsDeprecatedInJavadoc {
		b.WriteString(" deprecated-doc")
	}
}

func renderMethod(b *strings.Builder, m *Method) {
	annotations(b, m.Annotations)
	b.WriteString(modifiers(&m.Modifiers))
	if m.IsNative {
		b.WriteString("native ")
	}
	b.WriteString("fun ")
	typeParameters(b, m.TypeParameters)
	b.WriteString(m.Name.String())
	b.WriteByte('(')
	parameters(b, m.ValueParameters)
	b.WriteString("): ")
	renderType(b, &m.ReturnType)
	if m.AnnotationParameterDefaultValue != nil {
		b.WriteString(" default ")
		argumentValue(b, &m.AnnotationParameterDefaultValue.Value)
	}
	if m.IsDeprecatedInJavadoc {
		b.WriteString(" deprecated-doc")
	}
}

func renderConstructor(b *strings.Builder, m *Constructor) {
	annotations(b, m.Annotations)
	b.WriteString(modifiers(&m.Modifiers))
	b.WriteString("constructor ")
	typeParameters(b, m.TypeParameters)
	b.WriteByte('(')
	parameters(b, m.ValueParameters)
	b.WriteByte(')')
	if m.IsDeprecatedInJavadoc {
		b.WriteString(" deprecated-doc")
	}
}

func parameters(b *strings.Builder, ps []ValueParameter) {
	for i := range ps {
		if i > 0 {
			b.WriteString(", ")
		}
		p := &ps[i]
		annotations(b, p.Annotations)
		if p.Name == 0 {
			b.WriteByte('_')
		} else {
			b.WriteString(p.Name.String())
		}
		b.WriteString(": ")
		renderType(b, &p.Type)
		if p.IsVararg {
			b.WriteString("...")
		}
	}
}

var visibilityNames = [...]string{"public ", "private ", "protectedandpackage ", "protectedstatic ", "package ", "local "}

func modifiers(m *Modifiers) string {
	s := visibilityNames[m.Visibility]
	if m.IsAbstract {
		s += "abstract "
	}
	if m.IsStatic {
		s += "static "
	}
	if m.IsFinal {
		s += "final "
	}
	return s
}

func typeParameters(b *strings.Builder, tps []TypeParameter) {
	if len(tps) == 0 {
		return
	}
	b.WriteByte('<')
	for i := range tps {
		if i > 0 {
			b.WriteString(", ")
		}
		tp := &tps[i]
		annotations(b, tp.Annotations)
		b.WriteString(tp.Name.String())
		for j := range tp.UpperBounds {
			if j == 0 {
				b.WriteString(" : ")
			} else {
				b.WriteString(" & ")
			}
			classifier(b, &tp.UpperBounds[j])
		}
	}
	b.WriteByte('>')
}

// RenderType renders a type.
func RenderType(t *Type) string {
	var b strings.Builder
	renderType(&b, t)
	return b.String()
}

func renderType(b *strings.Builder, t *Type) {
	switch t.Kind {
	case TypeClassifier:
		classifier(b, t.Classifier)
	case TypePrimitive:
		annotations(b, t.annotations)
		b.WriteString(t.Primitive.JavaName())
	case TypeArray:
		renderType(b, t.Component)
		for i := range t.annotations {
			b.WriteByte(' ')
			annotation(b, &t.annotations[i])
		}
		b.WriteString("[]")
	case TypeWildcard:
		annotations(b, t.annotations)
		b.WriteByte('?')
		if t.Bound != nil {
			if t.IsExtends {
				b.WriteString(" extends ")
			} else {
				b.WriteString(" super ")
			}
			renderType(b, t.Bound)
		}
	}
}

func classifier(b *strings.Builder, c *ClassifierType) {
	annotations(b, c.Annotations)
	switch c.Classifier.Kind {
	case ClassifierClass:
		b.WriteString(c.Classifier.Class.String())
	case ClassifierTypeParameter:
		b.WriteByte('^')
		b.WriteString(c.Classifier.Param.Name.String())
	default:
		b.WriteByte('?')
		b.WriteString(c.Classifier.Unresolved.String())
	}
	if len(c.TypeArguments) > 0 {
		b.WriteByte('<')
		for i := range c.TypeArguments {
			if i > 0 {
				b.WriteString(", ")
			}
			renderType(b, &c.TypeArguments[i])
		}
		b.WriteByte('>')
	}
	if c.IsRaw {
		b.WriteString("(raw)")
	}
}

func annotations(b *strings.Builder, list []Annotation) {
	for i := range list {
		annotation(b, &list[i])
		b.WriteByte(' ')
	}
}

// RenderAnnotation renders an annotation.
func RenderAnnotation(a *Annotation) string {
	var b strings.Builder
	annotation(&b, a)
	return b.String()
}

func annotation(b *strings.Builder, a *Annotation) {
	b.WriteByte('@')
	if a.ClassId == 0 {
		b.WriteByte('?')
	} else {
		b.WriteString(a.ClassId.String())
	}
	if len(a.Arguments) == 0 {
		return
	}
	b.WriteByte('(')
	for i := range a.Arguments {
		if i > 0 {
			b.WriteString(", ")
		}
		if n := a.Arguments[i].Name; n != 0 {
			b.WriteString(n.String())
			b.WriteByte('=')
		}
		argumentValue(b, &a.Arguments[i].Value)
	}
	b.WriteByte(')')
}

func argumentValue(b *strings.Builder, v *AnnotationArgumentValue) {
	switch v.Kind {
	case ArgLiteral:
		if v.Literal == nil {
			b.WriteString("null")
		} else {
			constant(b, v.Literal)
		}
	case ArgArray:
		b.WriteByte('{')
		for i := range v.Elements {
			if i > 0 {
				b.WriteString(", ")
			}
			argumentValue(b, &v.Elements[i].Value)
		}
		b.WriteByte('}')
	case ArgEnumValue:
		if v.EnumClass == 0 {
			b.WriteByte('?')
		} else {
			b.WriteString(v.EnumClass.String())
		}
		b.WriteByte('.')
		if v.EntryName == 0 {
			b.WriteByte('?')
		} else {
			b.WriteString(v.EntryName.String())
		}
	case ArgClassObject:
		renderType(b, v.ClassObject)
		b.WriteString("::class")
	case ArgAnnotation:
		annotation(b, v.Annotation)
	default:
		b.WriteString("<unknown>")
	}
}

// RenderConstant renders a constant like the Rust model's Debug-based dump.
func RenderConstant(c *Constant) string {
	var b strings.Builder
	constant(&b, c)
	return b.String()
}

func constant(b *strings.Builder, c *Constant) {
	switch c.Kind {
	case ConstBoolean:
		b.WriteString(strconv.FormatBool(c.I != 0))
	case ConstChar:
		fmt.Fprintf(b, "'\\u%04x'", uint16(c.I))
	case ConstByte:
		fmt.Fprintf(b, "%db", int8(c.I))
	case ConstShort:
		fmt.Fprintf(b, "%ds", int16(c.I))
	case ConstInt:
		b.WriteString(strconv.FormatInt(int64(int32(c.I)), 10))
	case ConstLong:
		b.WriteString(strconv.FormatInt(c.I, 10))
		b.WriteByte('L')
	case ConstFloat:
		b.WriteString(RustFloatDebug(c.F, 32))
		b.WriteByte('f')
	case ConstDouble:
		b.WriteString(RustFloatDebug(c.F, 64))
	case ConstString:
		RustStrDebug(b, c.S)
	}
}

// RustFloatDebug is Rust's `{:?}` of an f32 (bits 32) or f64: the shortest round-trip digits,
// in exponential form below 1e-4 and from 1e16 on, otherwise decimal with at least one
// fractional digit.
func RustFloatDebug(v float64, bits int) string {
	switch {
	case math.IsNaN(v):
		return "NaN"
	case math.IsInf(v, 1):
		return "inf"
	case math.IsInf(v, -1):
		return "-inf"
	}
	a := math.Abs(v)
	if v != 0 && (a < 1e-4 || a >= 1e16) {
		s := strconv.FormatFloat(v, 'e', -1, bits) // 1.5e-05
		mant, exp, _ := strings.Cut(s, "e")
		e, _ := strconv.Atoi(exp)
		return mant + "e" + strconv.Itoa(e)
	}
	s := strconv.FormatFloat(v, 'f', -1, bits)
	if !strings.ContainsRune(s, '.') {
		s += ".0"
	}
	return s
}

// RustStrDebug writes Rust's `{:?}` of a string: quoted, with \0 \t \r \n \\ \" escaped,
// grapheme extenders and non-printable characters as \u{hex}.
func RustStrDebug(b *strings.Builder, s string) {
	b.WriteByte('"')
	for _, r := range s {
		switch r {
		case 0:
			b.WriteString(`\0`)
		case '\t':
			b.WriteString(`\t`)
		case '\r':
			b.WriteString(`\r`)
		case '\n':
			b.WriteString(`\n`)
		case '\\':
			b.WriteString(`\\`)
		case '"':
			b.WriteString(`\"`)
		default:
			if isGraphemeExtend(r) || !rustPrintable(r) {
				fmt.Fprintf(b, `\u{%x}`, r)
			} else {
				b.WriteRune(r)
			}
		}
	}
	b.WriteByte('"')
}

// isGraphemeExtend is the Grapheme_Extend property (Mn, Me and Other_Grapheme_Extend).
func isGraphemeExtend(r rune) bool {
	return unicode.In(r, unicode.Mn, unicode.Me, unicode.Other_Grapheme_Extend)
}

// rustPrintable approximates core::unicode::printable::is_printable with Go's tables.
func rustPrintable(r rune) bool {
	if r == ' ' {
		return true
	}
	return unicode.IsPrint(r)
}
