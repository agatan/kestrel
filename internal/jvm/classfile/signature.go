package classfile

// Generic signatures (JVMS 4.7.9.1) and descriptors (JVMS 4.3) parsed into an AST that shares
// the signature string. Descriptors are the generic-free subset of the grammar, so one parser
// handles both; field signatures accept any JavaTypeSignature for robustness against
// non-javac producers.

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/rsdebug"
)

const maxSignatureDepth = 256

// maxArrayDimensions is the limit of JVMS §4.3.2.
const maxArrayDimensions = 255

// SignatureError is a malformed signature or descriptor.
type SignatureError struct {
	Signature string
	Position  int
	Reason    string
}

func (e *SignatureError) Error() string {
	var p rsdebug.Printer
	p.Value(e.Signature)
	return fmt.Sprintf("malformed signature %s at %d: %s", p.B, e.Position, e.Reason)
}

// BaseType is a primitive type.
type BaseType uint8

const (
	Byte BaseType = iota
	Char
	Double
	Float
	Int
	Long
	Short
	Boolean
)

var baseNames = [...]string{"Byte", "Char", "Double", "Float", "Int", "Long", "Short", "Boolean"}

func (b BaseType) RustDebug(p *rsdebug.Printer) { p.Str(baseNames[b]) }

// Descriptor is the descriptor character of the primitive type.
func (b BaseType) Descriptor() byte { return "BCDFIJSZ"[b] }

// JavaTypeKind tells which JavaType variant a type is.
type JavaTypeKind uint8

const (
	JTBase JavaTypeKind = iota
	JTClass
	JTTypeVariable
	JTArray
)

// JavaType is Base(Base), Class(Class), TypeVariable(Name) or Array(Elem).
type JavaType struct {
	Kind  JavaTypeKind
	Base  BaseType
	Class *ClassTypeSignature
	Name  string
	Elem  *JavaType
}

func (t JavaType) RustDebug(p *rsdebug.Printer) {
	switch t.Kind {
	case JTBase:
		p.Variant("Base", t.Base)
	case JTClass:
		p.Variant("Class", *t.Class)
	case JTTypeVariable:
		p.Variant("TypeVariable", t.Name)
	case JTArray:
		p.Variant("Array", *t.Elem)
	}
}

type ClassTypeSignature struct {
	Package  string            `rs:"package"`
	Segments []SimpleClassType `rs:"segments"`
}

// InternalName is the internal name (`java/util/Map$Entry`).
func (c *ClassTypeSignature) InternalName() string {
	var b strings.Builder
	if c.Package != "" {
		b.WriteString(c.Package)
		b.WriteByte('/')
	}
	for i, s := range c.Segments {
		if i > 0 {
			b.WriteByte('$')
		}
		b.WriteString(s.Name)
	}
	return b.String()
}

type SimpleClassType struct {
	Name          string         `rs:"name"`
	TypeArguments []TypeArgument `rs:"type_arguments"`
}

// TypeArgumentKind: Star, Invariant, Extends or Super.
type TypeArgumentKind uint8

const (
	Star TypeArgumentKind = iota
	Invariant
	Extends
	Super
)

type TypeArgument struct {
	Kind TypeArgumentKind
	Type JavaType
}

func (a TypeArgument) RustDebug(p *rsdebug.Printer) {
	switch a.Kind {
	case Star:
		p.Str("Star")
	case Invariant:
		p.Variant("Invariant", a.Type)
	case Extends:
		p.Variant("Extends", a.Type)
	case Super:
		p.Variant("Super", a.Type)
	}
}

type TypeParameter struct {
	Name            string                `rs:"name"`
	ClassBound      rsdebug.Opt[JavaType] `rs:"class_bound"`
	InterfaceBounds []JavaType            `rs:"interface_bounds"`
}

type ClassSignature struct {
	TypeParameters []TypeParameter      `rs:"type_parameters"`
	Superclass     ClassTypeSignature   `rs:"superclass"`
	Interfaces     []ClassTypeSignature `rs:"interfaces"`
}

type MethodSignature struct {
	TypeParameters []TypeParameter       `rs:"type_parameters"`
	Parameters     []JavaType            `rs:"parameters"`
	ReturnType     rsdebug.Opt[JavaType] `rs:"return_type"`
	Throws         []JavaType            `rs:"throws"`
}

// slab hands out nodes and lists of one kind from a shared array. A full slab is replaced by
// a bigger one: what was handed out stays valid (the old array is no longer written).
type slab[T any] struct{ buf []T }

func (s *slab[T]) room(n int) {
	if cap(s.buf)-len(s.buf) < n {
		s.buf = make([]T, 0, max(16, 2*cap(s.buf), n))
	}
}

func (s *slab[T]) one(v T) *T {
	s.room(1)
	s.buf = append(s.buf, v)
	return &s.buf[len(s.buf)-1]
}

// list copies xs into the slab; the result has no spare capacity (appending to it copies).
func (s *slab[T]) list(xs []T) []T {
	if len(xs) == 0 {
		return nil
	}
	s.room(len(xs))
	start := len(s.buf)
	s.buf = append(s.buf, xs...)
	return s.buf[start:len(s.buf):len(s.buf)]
}

// sized makes the slab hold exactly n more values without growing (n == 0: nothing).
func (s *slab[T]) sized(n int) {
	if n > 0 {
		s.buf = make([]T, 0, n)
	}
}

// SignatureParser parses signatures and descriptors into trees allocated from slabs it keeps:
// after the first calls, parsing allocates nothing. A tree it returns is valid until the next
// call on the same parser (which reuses the slabs); the package functions ParseClassSignature,
// ParseMethodSignature and ParseFieldSignature return independent trees instead. The zero value
// is ready to use; a SignatureParser must not be used concurrently.
type SignatureParser struct {
	p sigParser
}

func (sp *SignatureParser) reset(s string) *sigParser {
	p := &sp.p
	p.s, p.pos = s, 0
	p.classes.buf = p.classes.buf[:0]
	p.segments.buf = p.segments.buf[:0]
	p.types.buf = p.types.buf[:0]
	p.args.buf = p.args.buf[:0]
	p.params.buf = p.params.buf[:0]
	return p
}

func (sp *SignatureParser) ClassSignature(s string) (ClassSignature, error) {
	return sp.reset(s).classSignature()
}

func (sp *SignatureParser) MethodSignature(s string) (MethodSignature, error) {
	return sp.reset(s).methodSignature()
}

func (sp *SignatureParser) FieldSignature(s string) (JavaType, error) {
	return sp.reset(s).fieldSignature()
}

type sigParser struct {
	s   string
	pos int
	// Node and list storage: class types, segments, types (array elements and type lists),
	// type arguments, type parameters.
	classes  slab[ClassTypeSignature]
	segments slab[SimpleClassType]
	types    slab[JavaType]
	args     slab[TypeArgument]
	params   slab[TypeParameter]
}

// newSigParser sizes the slabs for s by upper bounds, so that an independent tree takes a few
// allocations and no slab grows: every type starts with one of BCDFIJSZLT[ (class types with
// L, segments past the first with '.'), type arguments are types or '*', and each type
// parameter has a ':'.
func newSigParser(s string) *sigParser {
	var classes, dots, types, stars, colons int
	for i := 0; i < len(s); i++ {
		switch s[i] {
		case 'L':
			classes++
			types++
		case 'B', 'C', 'D', 'F', 'I', 'J', 'S', 'Z', 'T', '[':
			types++
		case '.':
			dots++
		case '*':
			stars++
		case ':':
			colons++
		}
	}
	p := &sigParser{s: s}
	p.classes.sized(classes)
	p.segments.sized(classes + dots)
	p.types.sized(types)
	if strings.IndexByte(s, '<') >= 0 {
		p.args.sized(types + stars)
		p.params.sized(colons)
	}
	return p
}

// ParseClassSignature parses a class Signature attribute.
func ParseClassSignature(s string) (ClassSignature, error) { return newSigParser(s).classSignature() }

// ParseMethodSignature parses a method signature or descriptor.
func ParseMethodSignature(s string) (MethodSignature, error) {
	return newSigParser(s).methodSignature()
}

// ParseFieldSignature parses a field signature or descriptor.
func ParseFieldSignature(s string) (JavaType, error) { return newSigParser(s).fieldSignature() }

func (p *sigParser) error(reason string) error {
	return &SignatureError{p.s, p.pos, reason}
}

func (p *sigParser) atEnd() bool { return p.pos >= len(p.s) }

func (p *sigParser) peek() (byte, error) {
	if p.pos >= len(p.s) {
		return 0, p.error("unexpected end")
	}
	return p.s[p.pos], nil
}

func (p *sigParser) expect(c byte) error {
	b, err := p.peek()
	if err != nil {
		return err
	}
	if b != c {
		return p.error("unexpected character")
	}
	p.pos++
	return nil
}

func (p *sigParser) identifier() (string, error) {
	start := p.pos
	for p.pos < len(p.s) {
		switch p.s[p.pos] {
		case '.', ';', '[', '/', '<', '>', ':':
			goto done
		}
		p.pos++
	}
done:
	if p.pos == start {
		return "", p.error("empty identifier")
	}
	return p.s[start:p.pos], nil
}

func (p *sigParser) classSignature() (ClassSignature, error) {
	var cs ClassSignature
	var err error
	if cs.TypeParameters, err = p.typeParameters(); err != nil {
		return cs, err
	}
	if err = p.classType(&cs.Superclass, 0); err != nil {
		return cs, err
	}
	var buf [8]ClassTypeSignature
	interfaces := buf[:0]
	for !p.atEnd() {
		var c ClassTypeSignature
		if err := p.classType(&c, 0); err != nil {
			return cs, err
		}
		interfaces = append(interfaces, c)
	}
	cs.Interfaces = p.classes.list(interfaces)
	return cs, nil
}

func (p *sigParser) methodSignature() (MethodSignature, error) {
	var ms MethodSignature
	var err error
	if ms.TypeParameters, err = p.typeParameters(); err != nil {
		return ms, err
	}
	if err := p.expect('('); err != nil {
		return ms, err
	}
	// Lists are collected on the stack, then copied to a slab at their exact length.
	var buf [16]JavaType
	params := buf[:0]
	for {
		c, err := p.peek()
		if err != nil {
			return ms, err
		}
		if c == ')' {
			break
		}
		t, err := p.javaType(0)
		if err != nil {
			return ms, err
		}
		params = append(params, t)
	}
	ms.Parameters = p.types.list(params)
	p.pos++
	c, err := p.peek()
	if err != nil {
		return ms, err
	}
	if c == 'V' {
		p.pos++
	} else {
		t, err := p.javaType(0)
		if err != nil {
			return ms, err
		}
		ms.ReturnType = rsdebug.Some(t)
	}
	throws := buf[:0]
	for !p.atEnd() {
		if err := p.expect('^'); err != nil {
			return ms, err
		}
		c, err := p.peek()
		if err != nil {
			return ms, err
		}
		var t JavaType
		if c == 'T' {
			t, err = p.javaType(0)
		} else {
			ct := p.classes.one(ClassTypeSignature{})
			err = p.classType(ct, 0)
			t = JavaType{Kind: JTClass, Class: ct}
		}
		if err != nil {
			return ms, err
		}
		throws = append(throws, t)
	}
	ms.Throws = p.types.list(throws)
	return ms, nil
}

func (p *sigParser) fieldSignature() (JavaType, error) {
	t, err := p.javaType(0)
	if err != nil {
		return t, err
	}
	if !p.atEnd() {
		return t, p.error("trailing characters")
	}
	return t, nil
}

func (p *sigParser) typeParameters() ([]TypeParameter, error) {
	if p.atEnd() || p.s[p.pos] != '<' {
		return nil, nil
	}
	p.pos++
	var buf [8]TypeParameter
	out := buf[:0]
	for {
		name, err := p.identifier()
		if err != nil {
			return nil, err
		}
		if err := p.expect(':'); err != nil {
			return nil, err
		}
		tp := TypeParameter{Name: name}
		c, err := p.peek()
		if err != nil {
			return nil, err
		}
		if c != ':' && c != '>' {
			t, err := p.javaType(0)
			if err != nil {
				return nil, err
			}
			tp.ClassBound = rsdebug.Some(t)
		}
		var bbuf [4]JavaType
		bounds := bbuf[:0]
		for {
			c, err := p.peek()
			if err != nil {
				return nil, err
			}
			if c != ':' {
				break
			}
			p.pos++
			t, err := p.javaType(0)
			if err != nil {
				return nil, err
			}
			bounds = append(bounds, t)
		}
		tp.InterfaceBounds = p.types.list(bounds)
		out = append(out, tp)
		c, err = p.peek()
		if err != nil {
			return nil, err
		}
		if c == '>' {
			p.pos++
			return p.params.list(out), nil
		}
	}
}

func (p *sigParser) javaType(depth int) (JavaType, error) {
	if depth > maxSignatureDepth {
		return JavaType{}, p.error("nesting too deep")
	}
	c, err := p.peek()
	if err != nil {
		return JavaType{}, err
	}
	if i := strings.IndexByte("BCDFIJSZ", c); i >= 0 {
		p.pos++
		return JavaType{Kind: JTBase, Base: BaseType(i)}, nil
	}
	switch c {
	case 'L':
		ct := p.classes.one(ClassTypeSignature{})
		err := p.classType(ct, depth)
		return JavaType{Kind: JTClass, Class: ct}, err
	case 'T':
		p.pos++
		name, err := p.identifier()
		if err != nil {
			return JavaType{}, err
		}
		return JavaType{Kind: JTTypeVariable, Name: name}, p.expect(';')
	case '[':
		dims := 0
		for p.pos < len(p.s) && p.s[p.pos] == '[' {
			if dims++; dims > maxArrayDimensions {
				return JavaType{}, p.error("more than 255 array dimensions")
			}
			p.pos++
		}
		t, err := p.javaType(depth + 1)
		for range dims {
			t = JavaType{Kind: JTArray, Elem: p.types.one(t)}
		}
		return t, err
	}
	return JavaType{}, p.error("expected a type")
}

// classType parses a class type signature into ct.
func (p *sigParser) classType(ct *ClassTypeSignature, depth int) error {
	if depth > maxSignatureDepth {
		return p.error("nesting too deep")
	}
	if err := p.expect('L'); err != nil {
		return err
	}
	start := p.pos
	packageEnd := start
	name, err := p.identifier()
	if err != nil {
		return err
	}
	for {
		c, err := p.peek()
		if err != nil {
			return err
		}
		if c != '/' {
			break
		}
		packageEnd = p.pos
		p.pos++
		if name, err = p.identifier(); err != nil {
			return err
		}
	}
	ct.Package = p.s[start:packageEnd]
	args, err := p.typeArguments(depth)
	if err != nil {
		return err
	}
	var buf [4]SimpleClassType
	segments := append(buf[:0], SimpleClassType{Name: name, TypeArguments: args})
	for {
		c, err := p.peek()
		if err != nil {
			return err
		}
		switch c {
		case ';':
			p.pos++
			ct.Segments = p.segments.list(segments)
			return nil
		case '.':
			p.pos++
			name, err := p.identifier()
			if err != nil {
				return err
			}
			args, err := p.typeArguments(depth)
			if err != nil {
				return err
			}
			segments = append(segments, SimpleClassType{Name: name, TypeArguments: args})
		default:
			return p.error("expected ';' or '.'")
		}
	}
}

func (p *sigParser) typeArguments(depth int) ([]TypeArgument, error) {
	c, err := p.peek()
	if err != nil {
		return nil, err
	}
	if c != '<' {
		return nil, nil
	}
	p.pos++
	var buf [8]TypeArgument
	out := buf[:0]
	for {
		c, err := p.peek()
		if err != nil {
			return nil, err
		}
		var a TypeArgument
		switch c {
		case '*':
			p.pos++
			a.Kind = Star
		case '+', '-':
			p.pos++
			a.Kind = Extends
			if c == '-' {
				a.Kind = Super
			}
			if a.Type, err = p.javaType(depth + 1); err != nil {
				return nil, err
			}
		default:
			a.Kind = Invariant
			if a.Type, err = p.javaType(depth + 1); err != nil {
				return nil, err
			}
		}
		out = append(out, a)
		if c, err = p.peek(); err != nil {
			return nil, err
		}
		if c == '>' {
			p.pos++
			return p.args.list(out), nil
		}
	}
}
