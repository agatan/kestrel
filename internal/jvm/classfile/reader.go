// Package classfile parses JVM class files (JVMS chapter 4): the port of
// crates/kestrel_jvm/src/classfile. Attribute handling follows ASM, which kotlinc reads binary Java
// classes with: attributes are recognised by name regardless of class file version, a repeated
// attribute replaces the earlier one, declared attribute lengths bound the parse but trailing
// bytes are tolerated, and unknown attributes (Code, Module, ...) are kept as raw bytes.
//
// Parsing is zero-copy: names and descriptors that are plain UTF-8 share the class bytes, which
// must therefore not be modified while the ClassFile is in use.
package classfile

import "fmt"

// Error is a malformed class file.
type Error struct {
	Offset int
	Reason string
}

func (e *Error) Error() string {
	return fmt.Sprintf("malformed class file at offset %d: %s", e.Offset, e.Reason)
}

type reader struct {
	data []byte
	pos  int
	base int
}

func (r *reader) offset() int { return r.base + r.pos }

func (r *reader) error(reason string) error { return &Error{r.offset(), reason} }

func (r *reader) bytes(n int) ([]byte, error) {
	if n < 0 || n > len(r.data)-r.pos {
		return nil, r.error(fmt.Sprintf("unexpected end of data reading %d bytes", n))
	}
	s := r.data[r.pos : r.pos+n]
	r.pos += n
	return s, nil
}

func (r *reader) sub(n int) (reader, error) {
	base := r.offset()
	data, err := r.bytes(n)
	return reader{data: data, base: base}, err
}

func (r *reader) u1() (uint8, error) {
	if r.pos >= len(r.data) {
		return 0, r.error("unexpected end of data reading 1 bytes")
	}
	b := r.data[r.pos]
	r.pos++
	return b, nil
}

func (r *reader) u2() (uint16, error) {
	if len(r.data)-r.pos < 2 {
		return 0, r.error("unexpected end of data reading 2 bytes")
	}
	v := uint16(r.data[r.pos])<<8 | uint16(r.data[r.pos+1])
	r.pos += 2
	return v, nil
}

func (r *reader) u4() (uint32, error) {
	if len(r.data)-r.pos < 4 {
		return 0, r.error("unexpected end of data reading 4 bytes")
	}
	d := r.data[r.pos:]
	r.pos += 4
	return uint32(d[0])<<24 | uint32(d[1])<<16 | uint32(d[2])<<8 | uint32(d[3]), nil
}

func (r *reader) u8() (uint64, error) {
	hi, err := r.u4()
	if err != nil {
		return 0, err
	}
	lo, err := r.u4()
	return uint64(hi)<<32 | uint64(lo), err
}

func (r *reader) remaining() []byte { return r.data[r.pos:] }

// capFor is the capacity to reserve for n declared items of at least minSize bytes each: no
// more than the remaining data can hold, so a forged count cannot allocate megabytes from a
// few input bytes (a short read then fails as usual).
func (r *reader) capFor(n, minSize int) int { return min(n, (len(r.data)-r.pos)/minSize) }

// fits fails when n items of at least minSize bytes cannot fit in the remaining data.
func (r *reader) fits(n, minSize int) error {
	if n*minSize > len(r.data)-r.pos {
		return r.error("unexpected end of data: " + uitoa(uint64(n)) + " entries declared")
	}
	return nil
}
