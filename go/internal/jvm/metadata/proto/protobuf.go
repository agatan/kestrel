// Package proto holds kotlinc's metadata protobuf messages (proto_gen.go, generated from the
// upstream schemas by ../protogen) and the proto2 wire-format reader they decode with.
package proto

//go:generate sh -c "cd ../../../../.. && python3 -I go/internal/jvm/metadata/protogen/protogen.py"

import (
	"fmt"
	"math"
	"unicode/utf8"
	"unsafe"

	"github.com/agatan/ktrs/go/internal/rsdebug"
)

// Minimal proto2 wire-format reader. Semantics follow the protobuf-java 2.6 lite runtime that
// kotlinc uses:
//   - repeated scalar fields accept both packed and unpacked encodings,
//   - a known field number with an unexpected wire type is treated as unknown and skipped,
//   - unknown enum values leave the field unset,
//   - missing required fields are an error,
//   - strings are decoded as UTF-8 with replacement of malformed sequences,
//   - nesting is limited (protobuf-java's default recursion limit is 100).
//
// Deviation from protobuf-java, shared with the Rust port: a non-repeated message field that
// occurs twice replaces the earlier value instead of being merged into it (kotlinc never emits
// that).

const (
	VARINT     = 0
	FIXED64    = 1
	LEN        = 2
	startGroup = 3
	endGroup   = 4
	FIXED32    = 5
)

const recursionLimit = 100

// Opt is a proto2 optional scalar: V is meaningful when Set.
type Opt[T any] = rsdebug.Opt[T]

func init() {
	for t, fields := range rustLayout {
		rsdebug.RegisterLayout(t, fields)
	}
}

// ProtobufError is a malformed message.
type ProtobufError struct {
	Offset int
	Reason string
}

func (e *ProtobufError) Error() string {
	return fmt.Sprintf("malformed protobuf at offset %d: %s", e.Offset, e.Reason)
}

type reader struct {
	data  []byte
	pos   int
	base  int
	depth int
	// stable is true when data outlives the decoded messages (strings may alias it).
	stable bool
	st     *parseState
}

// parseState is shared by the readers of one parse.
type parseState struct {
	// missing is the first missing required field, reported if the parse succeeds.
	missing error
	// types is a slab for the Type messages, by far the most numerous: one allocation per
	// chunk, not per message (they all belong to the same result).
	types []Type
}

func (r *reader) newType() *Type {
	st := r.st
	if len(st.types) == cap(st.types) {
		st.types = make([]Type, 0, min(max(8, 2*cap(st.types)), 512))
	}
	st.types = st.types[:len(st.types)+1]
	return &st.types[len(st.types)-1]
}

func (r *reader) error(reason string) error {
	return &ProtobufError{Offset: r.base + r.pos, Reason: reason}
}

func (r *reader) missing(field string) {
	if r.st.missing == nil {
		r.st.missing = r.error("message missing required field " + field)
	}
}

func (r *reader) atEnd() bool { return r.pos >= len(r.data) }

// nextField returns the next field key; ok is false at the end of the message.
func (r *reader) nextField() (field, wireType uint32, ok bool, err error) {
	if r.pos >= len(r.data) {
		return 0, 0, false, nil
	}
	tag, err := r.varint()
	if err != nil {
		return 0, 0, false, err
	}
	if tag > math.MaxUint32 {
		return 0, 0, false, r.error("invalid tag")
	}
	field, wireType = uint32(tag)>>3, uint32(tag)&7
	if field == 0 {
		return 0, 0, false, r.error("invalid tag (zero field number)")
	}
	return field, wireType, true, nil
}

func (r *reader) varint() (uint64, error) {
	var result uint64
	for i := 0; i < 10; i++ {
		if r.pos >= len(r.data) {
			return 0, r.error("truncated varint")
		}
		b := r.data[r.pos]
		r.pos++
		result |= uint64(b&0x7f) << (7 * i)
		if b&0x80 == 0 {
			return result, nil
		}
	}
	return 0, r.error("malformed varint")
}

func (r *reader) int32() (int32, error) {
	v, err := r.varint()
	return int32(v), err
}

func (r *reader) sint64() (int64, error) {
	v, err := r.varint()
	return int64(v>>1) ^ -int64(v&1), err
}

func (r *reader) bool() (bool, error) {
	v, err := r.varint()
	return v != 0, err
}

func (r *reader) raw(n int) ([]byte, error) {
	if n < 0 || n > len(r.data)-r.pos {
		return nil, r.error("truncated message")
	}
	s := r.data[r.pos : r.pos+n]
	r.pos += n
	return s, nil
}

func (r *reader) float() (float32, error) {
	b, err := r.raw(4)
	if err != nil {
		return 0, err
	}
	return math.Float32frombits(uint32(b[0]) | uint32(b[1])<<8 | uint32(b[2])<<16 | uint32(b[3])<<24), nil
}

func (r *reader) double() (float64, error) {
	b, err := r.raw(8)
	if err != nil {
		return 0, err
	}
	var v uint64
	for i := 7; i >= 0; i-- {
		v = v<<8 | uint64(b[i])
	}
	return math.Float64frombits(v), nil
}

func (r *reader) bytes() ([]byte, error) {
	n, err := r.varint()
	if err != nil {
		return nil, err
	}
	if n > math.MaxInt32 {
		return nil, r.error("negative size")
	}
	return r.raw(int(n))
}

func (r *reader) bytesCopy() ([]byte, error) {
	b, err := r.bytes()
	if err != nil {
		return nil, err
	}
	return append([]byte(nil), b...), nil
}

// string decodes UTF-8 with replacement of malformed sequences. Valid strings of a stable buffer
// alias it (no copy).
func (r *reader) string() (string, error) {
	b, err := r.bytes()
	if err != nil {
		return "", err
	}
	if utf8.Valid(b) {
		if r.stable && len(b) > 0 {
			return unsafe.String(&b[0], len(b)), nil
		}
		return string(b), nil
	}
	return lossyUTF8(b), nil
}

// lossyUTF8 is Rust's String::from_utf8_lossy (and Java's new String(b, UTF_8)): each maximal
// invalid subpart becomes one U+FFFD.
func lossyUTF8(b []byte) string {
	out := make([]byte, 0, len(b)+8)
	for len(b) > 0 {
		r, size := utf8.DecodeRune(b)
		if r == utf8.RuneError && size <= 1 {
			out = append(out, "�"...)
			b = b[maximalSubpart(b):]
			continue
		}
		out = append(out, b[:size]...)
		b = b[size:]
	}
	return string(out)
}

// maximalSubpart is the length of the maximal prefix of b that is a valid start of a UTF-8
// sequence but not a complete one (at least 1), per the Unicode "maximal subpart" rule.
func maximalSubpart(b []byte) int {
	c := b[0]
	var need int
	lo, hi := byte(0x80), byte(0xBF)
	switch {
	case c >= 0xC2 && c <= 0xDF:
		need = 1
	case c == 0xE0:
		need, lo = 2, 0xA0
	case c >= 0xE1 && c <= 0xEC, c == 0xEE, c == 0xEF:
		need = 2
	case c == 0xED:
		need, hi = 2, 0x9F
	case c == 0xF0:
		need, lo = 3, 0x90
	case c >= 0xF1 && c <= 0xF3:
		need = 3
	case c == 0xF4:
		need, hi = 3, 0x8F
	default:
		return 1
	}
	i := 1
	for ; i <= need && i < len(b); i++ {
		if b[i] < lo || b[i] > hi {
			break
		}
		lo, hi = 0x80, 0xBF
	}
	return i
}

type decoder interface {
	decode(r *reader, has *uint32) error
	required(r *reader, has uint32)
}

// enter is the reader of an embedded message.
func (r *reader) enter() (reader, error) {
	if r.depth >= recursionLimit {
		return reader{}, r.error("message nesting exceeds recursion limit")
	}
	sub, err := r.delimited()
	sub.depth++
	return sub, err
}

// repeatedInt32 reads one element of a repeated int32 field, or a packed run of them.
func (r *reader) repeatedInt32(wireType uint32, out *[]int32) error {
	if wireType == LEN {
		sub, err := r.delimited()
		if err != nil {
			return err
		}
		for !sub.atEnd() {
			v, err := sub.int32()
			if err != nil {
				return err
			}
			*out = append(*out, v)
		}
		return nil
	}
	v, err := r.int32()
	if err != nil {
		return err
	}
	*out = append(*out, v)
	return nil
}

func (r *reader) skip(wireType, field uint32) error {
	var err error
	switch wireType {
	case VARINT:
		_, err = r.varint()
	case FIXED64:
		_, err = r.raw(8)
	case LEN:
		_, err = r.bytes()
	case FIXED32:
		_, err = r.raw(4)
	case startGroup:
		if r.depth >= recursionLimit {
			return r.error("group nesting exceeds recursion limit")
		}
		r.depth++
		for {
			f, wt, ok, err := r.nextField()
			if err != nil {
				return err
			}
			if !ok {
				return r.error("unterminated group")
			}
			if wt == endGroup && f == field {
				break
			}
			if err := r.skip(wt, f); err != nil {
				return err
			}
		}
		r.depth--
	case endGroup:
		return r.error("unexpected end-group tag")
	default:
		return r.error(fmt.Sprintf("invalid wire type %d", wireType))
	}
	return err
}

// delimited reads a varint length prefix and returns a reader over that many bytes.
func (r *reader) delimited() (reader, error) {
	data, err := r.bytes()
	if err != nil {
		return reader{}, err
	}
	return reader{data: data, base: r.base + r.pos - len(data), depth: r.depth, stable: r.stable, st: r.st}, nil
}

// Parse decodes a whole buffer as one message (parseFrom). With stable, strings alias data.
func Parse[M any, PM interface {
	*M
	decoder
}](data []byte, stable bool) (*M, error) {
	m := new(M)
	var st parseState
	r := reader{data: data, stable: stable, st: &st}
	var has uint32
	if err := PM(m).decode(&r, &has); err != nil {
		return nil, err
	}
	PM(m).required(&r, has)
	if st.missing != nil {
		return nil, st.missing
	}
	return m, nil
}

// ParseDelimited decodes a length-delimited message at the start of data (parseDelimitedFrom)
// and returns the bytes after it. Strings alias data.
func ParseDelimited[M any, PM interface {
	*M
	decoder
}](data []byte) (*M, []byte, error) {
	var st parseState
	r := reader{data: data, stable: true, st: &st}
	sub, err := r.delimited()
	if err != nil {
		return nil, nil, err
	}
	m := new(M)
	var has uint32
	if err := PM(m).decode(&sub, &has); err != nil {
		return nil, nil, err
	}
	PM(m).required(&sub, has)
	if st.missing != nil {
		return nil, nil, st.missing
	}
	return m, data[r.pos:], nil
}
