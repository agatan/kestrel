package classfile

// Constant pool (JVMS 4.4) with lazy, zero-copy modified UTF-8 decoding.

import (
	"encoding/binary"
	"fmt"
	"math"
	"unicode/utf8"
	"unsafe"

	"github.com/agatan/ktrs/go/internal/rsdebug"
)

// Constant pool tags.
const (
	tagUtf8               = 1
	tagInteger            = 3
	tagFloat              = 4
	tagLong               = 5
	tagDouble             = 6
	tagClass              = 7
	tagString             = 8
	tagFieldRef           = 9
	tagMethodRef          = 10
	tagInterfaceMethodRef = 11
	tagNameAndType        = 12
	tagMethodHandle       = 15
	tagMethodType         = 16
	tagDynamic            = 17
	tagInvokeDynamic      = 18
	tagModule             = 19
	tagPackage            = 20
	tagUnusable           = 0
)

// cpEntry is one constant pool slot: a, b are the indices of reference entries, u the value of
// numeric entries, and for Utf8 the offset (u) and length (a) of the bytes in the class data.
type cpEntry struct {
	tag  uint8
	a, b uint16
	u    uint64
}

// ConstantPool is the parsed constant pool of a class.
type ConstantPool struct {
	data []byte
	// offsets[i] is the offset in data of the tag byte of entry i (validated by parsing): the
	// entry is decoded from the class bytes on access. 0 marks index 0 and the unusable slot
	// after a Long or Double (no tag can be at offset 0, the magic is there).
	offsets []uint32
	// st is the scratch state of the parse in progress (nil afterwards).
	st *parseState
}

// parseState is what parseAttributes reuses across the members of one class.
type parseState struct {
	// attrs backs the raw attributes of the whole class: one growing array instead of a slice
	// per member.
	attrs []RawAttribute
	// bodies are the attribute readers, one per nesting level (class or member, then record
	// component), so that they are not allocated per member.
	bodies [3]reader
	depth  int
}

var cpNames = [...]string{tagUnusable: "Unusable", tagUtf8: "Utf8", tagInteger: "Integer", tagFloat: "Float", tagLong: "Long",
	tagDouble: "Double", tagClass: "Class", tagString: "String", tagFieldRef: "FieldRef", tagMethodRef: "MethodRef",
	tagInterfaceMethodRef: "InterfaceMethodRef", tagNameAndType: "NameAndType", tagMethodHandle: "MethodHandle",
	tagMethodType: "MethodType", tagDynamic: "Dynamic", tagInvokeDynamic: "InvokeDynamic", tagModule: "Module", tagPackage: "Package"}

// cpSize is the size after the tag of a constant pool entry, by tag: -1 for Utf8 (sized by its
// length), 0 for an unknown tag.
var cpSize = [256]int8{tagUtf8: -1, tagInteger: 4, tagFloat: 4, tagLong: 8, tagDouble: 8, tagClass: 2,
	tagString: 2, tagFieldRef: 4, tagMethodRef: 4, tagInterfaceMethodRef: 4, tagNameAndType: 4,
	tagMethodHandle: 3, tagMethodType: 2, tagDynamic: 4, tagInvokeDynamic: 4, tagModule: 2, tagPackage: 2}

func parseConstantPool(r *reader) (ConstantPool, error) {
	if cp, ok := scanConstantPool(r); ok {
		return cp, nil
	}
	return parseConstantPoolChecked(r)
}

// scanConstantPool is the fast path over a well-formed pool: a local cursor and a size table.
// It gives up (false, r unchanged) on anything unusual, which the checked loop then reports.
func scanConstantPool(r *reader) (ConstantPool, bool) {
	d, pos := r.data, r.pos
	if pos+2 > len(d) {
		return ConstantPool{}, false
	}
	count := int(d[pos])<<8 | int(d[pos+1])
	pos += 2
	offsets := make([]uint32, max(count, 1))
	for i := 1; i < count; i++ {
		if pos >= len(d) {
			return ConstantPool{}, false
		}
		tag := d[pos]
		offsets[i] = uint32(pos)
		size := int(cpSize[tag])
		switch size {
		case 0:
			return ConstantPool{}, false
		case -1:
			if pos+3 > len(d) {
				return ConstantPool{}, false
			}
			size = 2 + (int(d[pos+1])<<8 | int(d[pos+2]))
		}
		pos += 1 + size
		if pos > len(d) {
			return ConstantPool{}, false
		}
		if tag == tagLong || tag == tagDouble {
			i++ // the next slot is unusable (offset 0)
			if i >= count {
				return ConstantPool{}, false
			}
		}
	}
	r.pos = pos
	return ConstantPool{data: d, offsets: offsets}, true
}

func parseConstantPoolChecked(r *reader) (ConstantPool, error) {
	count16, err := r.u2()
	if err != nil {
		return ConstantPool{}, err
	}
	count := int(count16)
	offsets := make([]uint32, 1, max(count, 1))
	for len(offsets) < count {
		at := uint32(r.offset())
		tag, err := r.u1()
		if err != nil {
			return ConstantPool{}, err
		}
		var size int // of the entry after its tag
		switch tag {
		case tagUtf8:
			n, err := r.u2()
			if err != nil {
				return ConstantPool{}, err
			}
			size = int(n)
		case tagInteger, tagFloat, tagFieldRef, tagMethodRef, tagInterfaceMethodRef, tagNameAndType, tagDynamic, tagInvokeDynamic:
			size = 4
		case tagLong, tagDouble:
			size = 8
		case tagClass, tagString, tagMethodType, tagModule, tagPackage:
			size = 2
		case tagMethodHandle:
			size = 3
		default:
			return ConstantPool{}, r.error(fmt.Sprintf("unknown constant pool tag %d", tag))
		}
		if _, err := r.bytes(size); err != nil {
			return ConstantPool{}, err
		}
		offsets = append(offsets, at)
		if tag == tagLong || tag == tagDouble {
			offsets = append(offsets, 0)
		}
	}
	if len(offsets) > max(count, 1) {
		return ConstantPool{}, r.error("Long/Double occupies the last constant pool slot")
	}
	return ConstantPool{data: r.data, offsets: offsets}, nil
}

func cpError(index uint16, reason string) error {
	return &Error{0, fmt.Sprintf("constant pool #%d: %s", index, reason)}
}

func (cp *ConstantPool) Len() int { return len(cp.offsets) }

func (cp *ConstantPool) get(index uint16) (cpEntry, error) {
	if int(index) >= len(cp.offsets) || cp.offsets[index] == 0 {
		return cpEntry{}, cpError(index, "invalid constant pool index")
	}
	return cp.entry(cp.offsets[index]), nil
}

// entry decodes the entry whose tag is at data[at] (bounds checked by parseConstantPool).
func (cp *ConstantPool) entry(at uint32) cpEntry {
	d := cp.data[at:]
	e := cpEntry{tag: d[0]}
	u2 := func(i int) uint16 { return uint16(d[i])<<8 | uint16(d[i+1]) }
	switch e.tag {
	case tagUtf8:
		e.a, e.u = u2(1), uint64(at)+3
	case tagInteger, tagFloat:
		e.u = uint64(binary.BigEndian.Uint32(d[1:]))
	case tagLong, tagDouble:
		e.u = binary.BigEndian.Uint64(d[1:])
	case tagClass, tagString, tagMethodType, tagModule, tagPackage:
		e.a = u2(1)
	case tagMethodHandle:
		e.u, e.a = uint64(d[1]), u2(2)
	default: // the two-reference kinds
		e.a, e.b = u2(1), u2(3)
	}
	return e
}

// debugEntry is the Rust Debug text of an entry (used in error messages).
func (cp *ConstantPool) debugEntry(e cpEntry) string {
	var p rsdebug.Printer
	switch e.tag {
	case tagUtf8:
		bs := cp.data[e.u : e.u+uint64(e.a)]
		p.Variant("Utf8", bs)
	case tagInteger:
		p.Variant("Integer", int32(e.u))
	case tagFloat:
		p.Variant("Float", math.Float32frombits(uint32(e.u)))
	case tagLong:
		p.Variant("Long", int64(e.u))
	case tagDouble:
		p.Variant("Double", math.Float64frombits(e.u))
	case tagClass, tagModule, tagPackage:
		p.StructVariant(cpNames[e.tag], "name", e.a)
	case tagString:
		p.StructVariant("String", "utf8", e.a)
	case tagMethodType:
		p.StructVariant("MethodType", "descriptor", e.a)
	case tagFieldRef, tagMethodRef, tagInterfaceMethodRef:
		p.StructVariant(cpNames[e.tag], "class", e.a, "name_and_type", e.b)
	case tagNameAndType:
		p.StructVariant("NameAndType", "name", e.a, "descriptor", e.b)
	case tagMethodHandle:
		p.StructVariant("MethodHandle", "kind", uint8(e.u), "reference", e.a)
	case tagDynamic, tagInvokeDynamic:
		p.StructVariant(cpNames[e.tag], "bootstrap_method", e.a, "name_and_type", e.b)
	}
	return string(p.B)
}

func (cp *ConstantPool) expect(index uint16, tag uint8, what string) (cpEntry, error) {
	e, err := cp.get(index)
	if err != nil {
		return e, err
	}
	if e.tag != tag {
		return e, cpError(index, fmt.Sprintf("expected %s, found %s", what, cp.debugEntry(e)))
	}
	return e, nil
}

// Utf8Bytes is the raw (modified UTF-8) bytes of a Utf8 entry.
func (cp *ConstantPool) Utf8Bytes(index uint16) ([]byte, error) {
	e, err := cp.expect(index, tagUtf8, "Utf8")
	if err != nil {
		return nil, err
	}
	return cp.data[e.u : e.u+uint64(e.a)], nil
}

func (cp *ConstantPool) Utf8(index uint16) (string, error) {
	b, err := cp.Utf8Bytes(index)
	if err != nil {
		return "", err
	}
	s, ok := DecodeModifiedUTF8(b)
	if !ok {
		return "", cpError(index, "malformed modified UTF-8")
	}
	return s, nil
}

func (cp *ConstantPool) optUtf8(index uint16) (rsdebug.Opt[string], error) {
	if index == 0 {
		return rsdebug.Opt[string]{}, nil
	}
	s, err := cp.Utf8(index)
	return rsdebug.Some(s), err
}

func (cp *ConstantPool) named(index uint16, tag uint8, what string) (string, error) {
	e, err := cp.expect(index, tag, what)
	if err != nil {
		return "", err
	}
	return cp.Utf8(e.a)
}

func (cp *ConstantPool) ModuleName(index uint16) (string, error) {
	return cp.named(index, tagModule, "Module")
}
func (cp *ConstantPool) PackageName(index uint16) (string, error) {
	return cp.named(index, tagPackage, "Package")
}
func (cp *ConstantPool) ClassName(index uint16) (string, error) {
	return cp.named(index, tagClass, "Class")
}

func (cp *ConstantPool) optClassName(index uint16) (rsdebug.Opt[string], error) {
	if index == 0 {
		return rsdebug.Opt[string]{}, nil
	}
	s, err := cp.ClassName(index)
	return rsdebug.Some(s), err
}

func (cp *ConstantPool) NameAndType(index uint16) (name, descriptor string, err error) {
	e, err := cp.expect(index, tagNameAndType, "NameAndType")
	if err != nil {
		return "", "", err
	}
	if name, err = cp.Utf8(e.a); err != nil {
		return "", "", err
	}
	descriptor, err = cp.Utf8(e.b)
	return name, descriptor, err
}

func (cp *ConstantPool) Integer(index uint16) (int32, error) {
	e, err := cp.expect(index, tagInteger, "Integer")
	return int32(e.u), err
}

// ConstantKind tells which field of a Constant is set.
type ConstantKind uint8

const (
	ConstInteger ConstantKind = iota
	ConstFloat
	ConstLong
	ConstDouble
	ConstString
)

// Constant is a loadable constant (ConstantValue attributes).
type Constant struct {
	Kind ConstantKind
	I    int64
	F    float64
	S    string
}

func (c Constant) RustDebug(p *rsdebug.Printer) {
	switch c.Kind {
	case ConstInteger:
		p.Variant("Integer", int32(c.I))
	case ConstFloat:
		p.Variant("Float", float32(c.F))
	case ConstLong:
		p.Variant("Long", c.I)
	case ConstDouble:
		p.Variant("Double", c.F)
	case ConstString:
		p.Variant("String", c.S)
	}
}

func (cp *ConstantPool) Constant(index uint16) (Constant, error) {
	e, err := cp.get(index)
	if err != nil {
		return Constant{}, err
	}
	switch e.tag {
	case tagInteger:
		return Constant{Kind: ConstInteger, I: int64(int32(e.u))}, nil
	case tagFloat:
		return Constant{Kind: ConstFloat, F: float64(math.Float32frombits(uint32(e.u)))}, nil
	case tagLong:
		return Constant{Kind: ConstLong, I: int64(e.u)}, nil
	case tagDouble:
		return Constant{Kind: ConstDouble, F: math.Float64frombits(e.u)}, nil
	case tagString:
		s, err := cp.Utf8(e.a)
		return Constant{Kind: ConstString, S: s}, err
	}
	return Constant{}, cpError(index, "expected a loadable constant, found "+cp.debugEntry(e))
}

// DecodeModifiedUTF8 decodes a modified UTF-8 string (JVMS 4.4.7). Bytes that are also standard
// UTF-8 (no raw NUL, no 4-byte forms) are returned without a copy; a lone surrogate becomes
// U+FFFD. ok is false for malformed input.
func DecodeModifiedUTF8(b []byte) (string, bool) {
	plain := true
	for _, c := range b {
		if c == 0 || c >= 0xF0 {
			plain = false
			break
		}
	}
	if plain && utf8.Valid(b) {
		if len(b) == 0 {
			return "", true
		}
		return unsafe.String(&b[0], len(b)), true
	}
	// Transcode in one allocation: no sequence grows (a 2-byte NUL becomes 1 byte, a 6-byte
	// surrogate pair 4, a lone 3-byte surrogate the 3 of U+FFFD).
	out := make([]byte, 0, len(b))
	for i := 0; i < len(b); {
		c := b[i]
		var u rune
		switch c >> 4 {
		case 0, 1, 2, 3, 4, 5, 6, 7:
			if c == 0 {
				return "", false
			}
			out = append(out, c)
			i++
			continue
		case 12, 13:
			if i+1 >= len(b) || b[i+1]&0xC0 != 0x80 {
				return "", false
			}
			u = rune(c&0x1F)<<6 | rune(b[i+1]&0x3F)
			i += 2
		case 14:
			if i+2 >= len(b) || b[i+1]&0xC0 != 0x80 || b[i+2]&0xC0 != 0x80 {
				return "", false
			}
			u = rune(c&0x0F)<<12 | rune(b[i+1]&0x3F)<<6 | rune(b[i+2]&0x3F)
			i += 3
		default:
			return "", false
		}
		if u >= 0xD800 && u < 0xDC00 && i+2 < len(b) && b[i] == 0xED && b[i+1]&0xF0 == 0xB0 && b[i+2]&0xC0 == 0x80 {
			// A high surrogate followed by a low one (ED B0-BF xx) is one code point.
			low := 0xD000 | rune(b[i+1]&0x3F)<<6 | rune(b[i+2]&0x3F)
			u = 0x10000 + (u-0xD800)<<10 + (low - 0xDC00)
			i += 3
		}
		out = utf8.AppendRune(out, u) // a lone surrogate is U+FFFD
	}
	return unsafe.String(unsafe.SliceData(out), len(out)), true
}

// DecodeModifiedUTF8Units decodes modified UTF-8 into UTF-16 code units.
func DecodeModifiedUTF8Units(b []byte) ([]uint16, bool) {
	out := make([]uint16, 0, len(b))
	for i := 0; i < len(b); {
		c := b[i]
		switch c >> 4 {
		case 0, 1, 2, 3, 4, 5, 6, 7:
			if c == 0 {
				return nil, false
			}
			out = append(out, uint16(c))
			i++
		case 12, 13:
			if i+1 >= len(b) || b[i+1]&0xC0 != 0x80 {
				return nil, false
			}
			out = append(out, uint16(c&0x1F)<<6|uint16(b[i+1]&0x3F))
			i += 2
		case 14:
			if i+2 >= len(b) || b[i+1]&0xC0 != 0x80 || b[i+2]&0xC0 != 0x80 {
				return nil, false
			}
			out = append(out, uint16(c&0x0F)<<12|uint16(b[i+1]&0x3F)<<6|uint16(b[i+2]&0x3F))
			i += 3
		default:
			return nil, false
		}
	}
	return out, true
}
