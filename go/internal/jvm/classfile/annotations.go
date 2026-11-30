package classfile

// Annotation structures (JVMS 4.7.16 - 4.7.22).

import (
	"fmt"

	"github.com/agatan/ktrs/go/internal/rsdebug"
)

const maxAnnotationDepth = 128

// Element is one name = value pair of an annotation.
type Element struct {
	Name  string
	Value ElementValue
}

func (e Element) RustDebug(p *rsdebug.Printer) { p.Tuple(e.Name, e.Value) }

type Annotation struct {
	TypeDescriptor string    `rs:"type_descriptor"`
	Elements       []Element `rs:"elements"`
}

// Element is the value of the element called name.
func (a *Annotation) Element(name string) (*ElementValue, bool) {
	for i := range a.Elements {
		if a.Elements[i].Name == name {
			return &a.Elements[i].Value, true
		}
	}
	return nil, false
}

// ElementValueKind tells which ElementValue variant a value is.
type ElementValueKind uint8

const (
	EVByte ElementValueKind = iota
	EVChar
	EVDouble
	EVFloat
	EVInt
	EVLong
	EVShort
	EVBoolean
	EVString
	EVEnum
	EVClass
	EVAnnotation
	EVArray
)

// ElementValue is an annotation element value: I holds integral values (and booleans as 0/1), F
// floating ones, S strings, class descriptors and enum types (Name the enum constant).
type ElementValue struct {
	Kind       ElementValueKind
	I          int64
	F          float64
	S          string
	Name       string
	Annotation *Annotation
	Array      []ElementValue
}

func (v ElementValue) RustDebug(p *rsdebug.Printer) {
	switch v.Kind {
	case EVByte:
		p.Variant("Byte", int8(v.I))
	case EVChar:
		p.Variant("Char", uint16(v.I))
	case EVDouble:
		p.Variant("Double", v.F)
	case EVFloat:
		p.Variant("Float", float32(v.F))
	case EVInt:
		p.Variant("Int", int32(v.I))
	case EVLong:
		p.Variant("Long", v.I)
	case EVShort:
		p.Variant("Short", int16(v.I))
	case EVBoolean:
		p.Variant("Boolean", v.I != 0)
	case EVString:
		p.Variant("String", v.S)
	case EVEnum:
		p.StructVariant("Enum", "type_descriptor", v.S, "const_name", v.Name)
	case EVClass:
		p.Variant("Class", v.S)
	case EVAnnotation:
		p.Variant("Annotation", *v.Annotation)
	case EVArray:
		p.Variant("Array", v.Array)
	}
}

// TypeAnnotationTarget is a type_annotation target_info (JVMS 4.7.20.1).
type TypeAnnotationTarget struct {
	// Variant is the Rust variant name (TypeParameter, Supertype, ...).
	Variant    string
	TargetType uint8
	// A and B are the variant's u1/u2 fields in declaration order.
	A, B  uint16
	C     uint8
	Table []LocalVarTargetEntry
}

func (t TypeAnnotationTarget) RustDebug(p *rsdebug.Printer) {
	switch t.Variant {
	case "TypeParameter":
		p.StructVariant(t.Variant, "target_type", t.TargetType, "index", uint8(t.A))
	case "Supertype":
		p.StructVariant(t.Variant, "index", t.A)
	case "TypeParameterBound":
		p.StructVariant(t.Variant, "target_type", t.TargetType, "type_parameter", uint8(t.A), "bound", uint8(t.B))
	case "Empty":
		p.StructVariant(t.Variant, "target_type", t.TargetType)
	case "FormalParameter":
		p.StructVariant(t.Variant, "index", uint8(t.A))
	case "Throws":
		p.StructVariant(t.Variant, "index", t.A)
	case "LocalVar":
		p.StructVariant(t.Variant, "target_type", t.TargetType, "table", t.Table)
	case "Catch":
		p.StructVariant(t.Variant, "exception_table_index", t.A)
	case "Offset":
		p.StructVariant(t.Variant, "target_type", t.TargetType, "offset", t.A)
	case "TypeArgument":
		p.StructVariant(t.Variant, "target_type", t.TargetType, "offset", t.A, "index", t.C)
	}
}

type LocalVarTargetEntry struct {
	StartPc uint16 `rs:"start_pc"`
	Length  uint16 `rs:"length"`
	Index   uint16 `rs:"index"`
}

// TypePathStep is one step of a type_path: Kind 0 Array, 1 Nested, 2 WildcardBound,
// 3 TypeArgument(Arg).
type TypePathStep struct {
	Kind, Arg uint8
}

func (s TypePathStep) RustDebug(p *rsdebug.Printer) {
	switch s.Kind {
	case 0:
		p.Str("Array")
	case 1:
		p.Str("Nested")
	case 2:
		p.Str("WildcardBound")
	default:
		p.Variant("TypeArgument", s.Arg)
	}
}

type TypeAnnotation struct {
	Target     TypeAnnotationTarget `rs:"target"`
	TypePath   []TypePathStep       `rs:"type_path"`
	Annotation Annotation           `rs:"annotation"`
}

type Annotations struct {
	Visible       []Annotation     `rs:"visible"`
	Invisible     []Annotation     `rs:"invisible"`
	VisibleType   []TypeAnnotation `rs:"visible_type"`
	InvisibleType []TypeAnnotation `rs:"invisible_type"`
}

// annotationsAttribute handles the four annotation attributes into *dst, allocated on the
// first one; false for any other name.
func annotationsAttribute(dst **Annotations, name string, r *reader, cp *ConstantPool) (bool, error) {
	switch name {
	case "RuntimeVisibleAnnotations", "RuntimeInvisibleAnnotations", "RuntimeVisibleTypeAnnotations", "RuntimeInvisibleTypeAnnotations":
	default:
		return false, nil
	}
	if *dst == nil {
		*dst = new(Annotations)
	}
	return (*dst).parseAttribute(name, r, cp)
}

// parseAttribute handles the four annotation attributes; false for any other name.
func (a *Annotations) parseAttribute(name string, r *reader, cp *ConstantPool) (bool, error) {
	var err error
	switch name {
	case "RuntimeVisibleAnnotations":
		a.Visible, err = parseAnnotations(r, cp)
	case "RuntimeInvisibleAnnotations":
		a.Invisible, err = parseAnnotations(r, cp)
	case "RuntimeVisibleTypeAnnotations":
		a.VisibleType, err = parseTypeAnnotations(r, cp)
	case "RuntimeInvisibleTypeAnnotations":
		a.InvisibleType, err = parseTypeAnnotations(r, cp)
	default:
		return false, nil
	}
	return true, err
}

func (a *Annotations) IsEmpty() bool {
	return a == nil || len(a.Visible) == 0 && len(a.Invisible) == 0 && len(a.VisibleType) == 0 && len(a.InvisibleType) == 0
}

// Find is the first visible or invisible annotation with the given descriptor.
func (a *Annotations) Find(descriptor string) (*Annotation, bool) {
	if a == nil {
		return nil, false
	}
	for _, list := range [2][]Annotation{a.Visible, a.Invisible} {
		for i := range list {
			if list[i].TypeDescriptor == descriptor {
				return &list[i], true
			}
		}
	}
	return nil, false
}

func parseAnnotations(r *reader, cp *ConstantPool) ([]Annotation, error) {
	n, err := r.u2()
	if err != nil {
		return nil, err
	}
	out := make([]Annotation, 0, r.capFor(int(n), 4))
	for range n {
		a, err := parseAnnotation(r, cp, 0)
		if err != nil {
			return nil, err
		}
		out = append(out, a)
	}
	return out, nil
}

func parseParameterAnnotations(r *reader, cp *ConstantPool) ([][]Annotation, error) {
	n, err := r.u1()
	if err != nil {
		return nil, err
	}
	out := make([][]Annotation, 0, r.capFor(int(n), 2))
	for range n {
		a, err := parseAnnotations(r, cp)
		if err != nil {
			return nil, err
		}
		out = append(out, a)
	}
	return out, nil
}

func parseTypeAnnotations(r *reader, cp *ConstantPool) ([]TypeAnnotation, error) {
	n, err := r.u2()
	if err != nil {
		return nil, err
	}
	out := make([]TypeAnnotation, 0, r.capFor(int(n), 6))
	for range n {
		a, err := parseTypeAnnotation(r, cp)
		if err != nil {
			return nil, err
		}
		out = append(out, a)
	}
	return out, nil
}

func parseAnnotation(r *reader, cp *ConstantPool, depth int) (Annotation, error) {
	if depth > maxAnnotationDepth {
		return Annotation{}, r.error("annotation nesting too deep")
	}
	idx, err := r.u2()
	if err != nil {
		return Annotation{}, err
	}
	desc, err := cp.Utf8(idx)
	if err != nil {
		return Annotation{}, err
	}
	n, err := r.u2()
	if err != nil {
		return Annotation{}, err
	}
	a := Annotation{TypeDescriptor: desc, Elements: make([]Element, 0, r.capFor(int(n), 5))}
	for range n {
		idx, err := r.u2()
		if err != nil {
			return Annotation{}, err
		}
		name, err := cp.Utf8(idx)
		if err != nil {
			return Annotation{}, err
		}
		v, err := parseElementValue(r, cp, depth+1)
		if err != nil {
			return Annotation{}, err
		}
		a.Elements = append(a.Elements, Element{name, v})
	}
	return a, nil
}

func parseElementValue(r *reader, cp *ConstantPool, depth int) (ElementValue, error) {
	if depth > maxAnnotationDepth {
		return ElementValue{}, r.error("annotation nesting too deep")
	}
	tag, err := r.u1()
	if err != nil {
		return ElementValue{}, err
	}
	u2 := func() (uint16, error) { return r.u2() }
	integer := func(kind ElementValueKind, conv func(int32) int64) (ElementValue, error) {
		i, err := u2()
		if err != nil {
			return ElementValue{}, err
		}
		v, err := cp.Integer(i)
		return ElementValue{Kind: kind, I: conv(v)}, err
	}
	utf := func(kind ElementValueKind) (ElementValue, error) {
		i, err := u2()
		if err != nil {
			return ElementValue{}, err
		}
		s, err := cp.Utf8(i)
		return ElementValue{Kind: kind, S: s}, err
	}
	// Narrow types are stored as CONSTANT_Integer and truncated, as the JVM does.
	switch tag {
	case 'B':
		return integer(EVByte, func(v int32) int64 { return int64(int8(v)) })
	case 'C':
		return integer(EVChar, func(v int32) int64 { return int64(uint16(v)) })
	case 'S':
		return integer(EVShort, func(v int32) int64 { return int64(int16(v)) })
	case 'Z':
		return integer(EVBoolean, func(v int32) int64 {
			if v != 0 {
				return 1
			}
			return 0
		})
	case 'I':
		return integer(EVInt, func(v int32) int64 { return int64(v) })
	case 'J', 'F', 'D':
		i, err := u2()
		if err != nil {
			return ElementValue{}, err
		}
		c, err := cp.Constant(i)
		if err != nil {
			return ElementValue{}, err
		}
		switch {
		case tag == 'J' && c.Kind == ConstLong:
			return ElementValue{Kind: EVLong, I: c.I}, nil
		case tag == 'F' && c.Kind == ConstFloat:
			return ElementValue{Kind: EVFloat, F: c.F}, nil
		case tag == 'D' && c.Kind == ConstDouble:
			return ElementValue{Kind: EVDouble, F: c.F}, nil
		}
		return ElementValue{}, r.error(fmt.Sprintf("element value tag %c with constant %s", tag, rsdebug.Sprint(c)))
	case 's':
		return utf(EVString)
	case 'e':
		t, err := utf(EVEnum)
		if err != nil {
			return t, err
		}
		n, err := utf(EVEnum)
		t.Name = n.S
		return t, err
	case 'c':
		return utf(EVClass)
	case '@':
		a, err := parseAnnotation(r, cp, depth+1)
		return ElementValue{Kind: EVAnnotation, Annotation: &a}, err
	case '[':
		n, err := u2()
		if err != nil {
			return ElementValue{}, err
		}
		vs := make([]ElementValue, 0, r.capFor(int(n), 3))
		for range n {
			v, err := parseElementValue(r, cp, depth+1)
			if err != nil {
				return ElementValue{}, err
			}
			vs = append(vs, v)
		}
		return ElementValue{Kind: EVArray, Array: vs}, nil
	}
	return ElementValue{}, r.error(fmt.Sprintf("unknown element value tag %#x", tag))
}

func parseTypeAnnotation(r *reader, cp *ConstantPool) (TypeAnnotation, error) {
	var ta TypeAnnotation
	tt, err := r.u1()
	if err != nil {
		return ta, err
	}
	t := TypeAnnotationTarget{TargetType: tt}
	u1 := func() uint16 {
		if err != nil {
			return 0
		}
		var v uint8
		v, err = r.u1()
		return uint16(v)
	}
	u2 := func() uint16 {
		if err != nil {
			return 0
		}
		var v uint16
		v, err = r.u2()
		return v
	}
	switch {
	case tt <= 0x01:
		t.Variant, t.A = "TypeParameter", u1()
	case tt == 0x10:
		t.Variant, t.A = "Supertype", u2()
	case tt == 0x11 || tt == 0x12:
		t.Variant = "TypeParameterBound"
		t.A = u1()
		t.B = u1()
	case tt >= 0x13 && tt <= 0x15:
		t.Variant = "Empty"
	case tt == 0x16:
		t.Variant, t.A = "FormalParameter", u1()
	case tt == 0x17:
		t.Variant, t.A = "Throws", u2()
	case tt == 0x40 || tt == 0x41:
		t.Variant = "LocalVar"
		n := u2()
		t.Table = make([]LocalVarTargetEntry, 0, r.capFor(int(n), 6))
		for range n {
			e := LocalVarTargetEntry{StartPc: u2()}
			e.Length = u2()
			e.Index = u2()
			t.Table = append(t.Table, e)
		}
	case tt == 0x42:
		t.Variant, t.A = "Catch", u2()
	case tt >= 0x43 && tt <= 0x46:
		t.Variant, t.A = "Offset", u2()
	case tt >= 0x47 && tt <= 0x4B:
		t.Variant = "TypeArgument"
		t.A = u2()
		t.C = uint8(u1())
	default:
		return ta, r.error(fmt.Sprintf("unknown type annotation target %#x", tt))
	}
	if err != nil {
		return ta, err
	}
	pathLen, err := r.u1()
	if err != nil {
		return ta, err
	}
	path := make([]TypePathStep, 0, r.capFor(int(pathLen), 2))
	for range pathLen {
		kind, err := r.u1()
		if err != nil {
			return ta, err
		}
		arg, err := r.u1()
		if err != nil {
			return ta, err
		}
		if kind > 3 {
			return ta, r.error(fmt.Sprintf("unknown type path kind %d", kind))
		}
		path = append(path, TypePathStep{kind, arg})
	}
	a, err := parseAnnotation(r, cp, 0)
	if err != nil {
		return ta, err
	}
	return TypeAnnotation{Target: t, TypePath: path, Annotation: a}, nil
}
