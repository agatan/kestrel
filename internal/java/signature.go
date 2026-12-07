package java

// Port of crates/kestrel_java/src/binary/signature.rs: upstream's BinaryClassSignatureParser.kt
// (Kotlin project, Apache License 2.0). Parsing produces rawTypes (names unresolved) that a
// resolutionContext resolves once the whole class file is known, the state upstream's lazy
// resolution observes. Grammar leniency (spaces, `.Inner` groups appended outer-last, `.`/`=`
// variance markers) follows upstream rather than JVMS.

import "strings"

type rawKind uint8

const (
	rawClass rawKind = iota
	rawTypeVariable
	rawPrimitive
	rawArray
	rawWildcard
)

// rawType: rawClass Name (internal name, `$` nesting) and Args (groups innermost first,
// flattened); rawTypeVariable Name; rawPrimitive Prim (PrimVoid for V); rawArray Elem;
// rawWildcard Elem (nil: unbounded) and IsExtends.
type rawType struct {
	Kind      rawKind
	Prim      PrimitiveType
	IsExtends bool
	Name      string
	Args      []rawType
	Elem      *rawType
}

type rawTypeParameter struct {
	Name   string
	Bounds []rawType
	// HasImplicitObjectClassBound: `T::Ljava/lang/Comparable;` (all bounds interfaces).
	HasImplicitObjectClassBound bool
}

type sigReader struct {
	s   string
	pos int
}

const maxSignatureDepth = 256

// maxArrayDimensions is the limit of JVMS §4.3.2 (and of javac).
const maxArrayDimensions = 255

// current is CharacterIterator.current(); 0 is DONE (signatures never contain NUL as a
// meaningful character: a NUL ends parsing like DONE would mis-handle it, so it is an error
// where DONE is).
func (r *sigReader) current() (byte, bool) {
	if r.pos < len(r.s) {
		return r.s[r.pos], true
	}
	return 0, false
}

func (r *sigReader) is(c byte) bool { return r.pos < len(r.s) && r.s[r.pos] == c }
func (r *sigReader) done() bool     { return r.pos >= len(r.s) }

func (r *sigReader) next() {
	if r.pos < len(r.s) {
		r.pos++
	}
}

func (r *sigReader) error(reason string) error {
	return &MalformedSignatureError{Signature: r.s, Reason: reason}
}

func (r *sigReader) parseTypeParametersDeclaration() ([]rawTypeParameter, error) {
	if !r.is('<') {
		return nil, nil
	}
	var tps []rawTypeParameter
	r.next()
	for !r.is('>') {
		if r.done() {
			return nil, r.error("unterminated type parameters")
		}
		tp, err := r.parseTypeParameter()
		if err != nil {
			return nil, err
		}
		tps = append(tps, tp)
	}
	r.next()
	return tps, nil
}

func (r *sigReader) parseTypeParameter() (rawTypeParameter, error) {
	start := r.pos
	for !r.done() && !r.is(':') {
		r.next()
	}
	if r.done() {
		return rawTypeParameter{}, r.error("type parameter without bound")
	}
	tp := rawTypeParameter{Name: r.s[start:r.pos]}
	for r.is(':') {
		r.next()
		// '::' means that the implicit object bound is between ':'
		if r.is(':') {
			tp.HasImplicitObjectClassBound = true
			continue
		}
		b, ok, err := r.parseClassifierRefSignature(0)
		if err != nil {
			return rawTypeParameter{}, err
		}
		if ok {
			tp.Bounds = append(tp.Bounds, b)
		}
	}
	return tp, nil
}

// parseClassifierRefSignature: ok false when not at a class or type variable reference.
func (r *sigReader) parseClassifierRefSignature(depth int) (rawType, bool, error) {
	switch {
	case r.is('L'):
		t, err := r.parseParameterizedClassRefSignature(depth)
		return t, err == nil, err
	case r.is('T'):
		t, err := r.parseTypeVariableRefSignature()
		return t, err == nil, err
	}
	return rawType{}, false, nil
}

func (r *sigReader) parseTypeVariableRefSignature() (rawType, error) {
	r.next()
	start := r.pos
	for !r.done() && !r.is(';') && !r.is('>') {
		r.next()
	}
	if r.done() {
		return rawType{}, r.error("unterminated type variable")
	}
	name := r.s[start:r.pos]
	if r.is(';') {
		r.next()
	}
	return rawType{Kind: rawTypeVariable, Name: name}, nil
}

func (r *sigReader) parseParameterizedClassRefSignature(depth int) (rawType, error) {
	if depth > maxSignatureDepth {
		return rawType{}, r.error("nesting too deep")
	}
	var buf [96]byte
	name := buf[:0]
	var groups [][]rawType
	r.next()
	for !r.done() && !r.is(';') {
		c := r.s[r.pos]
		if c == '<' {
			var group []rawType
			r.next()
			for {
				t, err := r.parseClassOrTypeVariableElement(depth + 1)
				if err != nil {
					return rawType{}, err
				}
				group = append(group, t)
				if r.is('>') {
					break
				}
			}
			groups = append(groups, group)
		} else if c != ' ' {
			name = append(name, c)
		}
		r.next()
	}
	if r.done() {
		return rawType{}, r.error("unterminated class type")
	}
	r.next()
	t := rawType{Kind: rawClass, Name: strings.ReplaceAll(string(name), ".", "$")}
	for i := len(groups) - 1; i >= 0; i-- {
		t.Args = append(t.Args, groups[i]...)
	}
	return t, nil
}

func (r *sigReader) parseClassOrTypeVariableElement(depth int) (rawType, error) {
	var variance byte = '='
	if c, ok := r.current(); ok {
		switch c {
		case '+', '-', '*':
			variance = c
			r.next()
		case '.', '=':
			r.next()
		}
	}
	if variance == '*' {
		return rawType{Kind: rawWildcard, IsExtends: true}, nil
	}
	t, err := r.parseTypeString(depth)
	if err != nil {
		return rawType{}, err
	}
	if variance == '=' {
		return t, nil
	}
	return rawType{Kind: rawWildcard, Elem: &t, IsExtends: variance == '+'}, nil
}

func (r *sigReader) parseTypeString(depth int) (rawType, error) {
	if depth > maxSignatureDepth {
		return rawType{}, r.error("nesting too deep")
	}
	dims := 0
	for r.is('[') {
		if dims++; dims > maxArrayDimensions {
			return rawType{}, r.error("more than 255 array dimensions")
		}
		r.next()
	}
	t, ok, err := r.parseTypeWithoutVarianceAndArray(depth)
	if err != nil {
		return rawType{}, err
	}
	if !ok {
		return rawType{}, r.error("expected a type")
	}
	for range dims {
		e := t
		t = rawType{Kind: rawArray, Elem: &e}
	}
	return t, nil
}

func (r *sigReader) parseTypeWithoutVarianceAndArray(depth int) (rawType, bool, error) {
	c, ok := r.current()
	if !ok {
		return rawType{}, false, nil
	}
	var p PrimitiveType
	switch c {
	case 'L':
		t, err := r.parseParameterizedClassRefSignature(depth)
		return t, err == nil, err
	case 'T':
		t, err := r.parseTypeVariableRefSignature()
		return t, err == nil, err
	case 'B':
		p = PrimByte
	case 'C':
		p = PrimChar
	case 'D':
		p = PrimDouble
	case 'F':
		p = PrimFloat
	case 'I':
		p = PrimInt
	case 'J':
		p = PrimLong
	case 'Z':
		p = PrimBoolean
	case 'S':
		p = PrimShort
	case 'V':
		p = PrimVoid
	default:
		return rawType{}, false, nil
	}
	r.next()
	return rawType{Kind: rawPrimitive, Prim: p}, true, nil
}

// parseFieldType is parseTypeString(signature ?: desc) for fields and record components.
func parseFieldType(signature string) (rawType, error) {
	r := sigReader{s: signature}
	return r.parseTypeString(0)
}

type rawMethodSignature struct {
	TypeParameters []rawTypeParameter
	Parameters     []rawType
	ReturnType     rawType
}

// parseMethodSignature: BinaryJavaMethodBase.parseMethodSignature / parseMethodDescription.
func parseMethodSignature(signature string) (rawMethodSignature, error) {
	r := sigReader{s: signature}
	var m rawMethodSignature
	var err error
	if m.TypeParameters, err = r.parseTypeParametersDeclaration(); err != nil {
		return m, err
	}
	if !r.is('(') {
		return m, r.error("expected '('")
	}
	r.next()
	for !r.done() && !r.is(')') {
		t, err := r.parseTypeString(0)
		if err != nil {
			return m, err
		}
		m.Parameters = append(m.Parameters, t)
	}
	if !r.is(')') {
		return m, r.error("expected ')'")
	}
	r.next()
	m.ReturnType, err = r.parseTypeString(0)
	return m, err
}

type rawClassSignature struct {
	TypeParameters []rawTypeParameter
	Supertypes     []rawType
}

// parseClassSignature is BinaryJavaClass.parseClassSignature.
func parseClassSignature(signature string) (rawClassSignature, error) {
	r := sigReader{s: signature}
	var s rawClassSignature
	var err error
	if s.TypeParameters, err = r.parseTypeParametersDeclaration(); err != nil {
		return s, err
	}
	t, ok, err := r.parseClassifierRefSignature(0)
	if err != nil {
		return s, err
	}
	if ok {
		s.Supertypes = append(s.Supertypes, t)
	}
	for !r.done() {
		t, ok, err := r.parseClassifierRefSignature(0)
		if err != nil {
			return s, err
		}
		if !ok {
			// Upstream would loop forever here; a malformed signature is an error.
			return s, r.error("expected a supertype")
		}
		s.Supertypes = append(s.Supertypes, t)
	}
	return s, nil
}
