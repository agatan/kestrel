package library

// Port of FirConstDeserializer.kt and FirJvmConstDeserializer.kt via
// crates/kestrel_resolve/src/library/consts.rs.

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/sema"
)

// constDeserializer is FirConstDeserializer.loadConstant (nil: no constant).
type constDeserializer interface {
	loadConstant(p *proto.Property, name sema.Name, n *names, unsigned bool) (*sema.ConstValue, error)
}

// builtinConstDeserializer is FirConstDeserializer(BuiltInSerializerProtocol): the value is
// the compileTimeValue extension of the property.
type builtinConstDeserializer struct{}

func (builtinConstDeserializer) loadConstant(p *proto.Property, _ sema.Name, n *names, unsigned bool) (*sema.ConstValue, error) {
	if !metadata.HasConstant.Get(p.FlagsOrDefault()) {
		return nil, nil
	}
	v := p.BuiltinsCompileTimeValue
	if v == nil {
		return nil, nil
	}
	i := v.IntValue.V
	var c sema.ConstValue
	// buildFirConstant(protoValue, null, value.type.name, ...).
	switch v.Type.V {
	case proto.AnnotationValueTypeByte:
		c = signedOrUnsigned(sema.ConstByte, i, unsigned)
	case proto.AnnotationValueTypeShort:
		c = signedOrUnsigned(sema.ConstShort, i, unsigned)
	case proto.AnnotationValueTypeInt:
		c = signedOrUnsigned(sema.ConstInt, i, unsigned)
	case proto.AnnotationValueTypeLong:
		c = signedOrUnsigned(sema.ConstLong, i, unsigned)
	case proto.AnnotationValueTypeChar:
		c = intConst(sema.ConstChar, int64(uint16(int32(i))))
	case proto.AnnotationValueTypeFloat:
		c = sema.ConstValue{Kind: sema.ConstFloat, F: float64(v.FloatValue.V)}
	case proto.AnnotationValueTypeDouble:
		c = sema.ConstValue{Kind: sema.ConstDouble, F: v.DoubleValue.V}
	case proto.AnnotationValueTypeBoolean:
		b := int64(0)
		if int32(i) != 0 {
			b = 1
		}
		c = intConst(sema.ConstBool, b)
	case proto.AnnotationValueTypeString:
		s, err := n.str(v.StringValue.V)
		if err != nil {
			return nil, err
		}
		c = sema.ConstValue{Kind: sema.ConstString, S: strings.Clone(s)}
	default:
		return nil, nil
	}
	return &c, nil
}

// fieldConstantKind is the tag of a field's ConstantValue attribute.
type fieldConstantKind uint8

const (
	fieldInt fieldConstantKind = iota
	fieldFloat
	fieldLong
	fieldDouble
	fieldString
)

// fieldConstant is a field ConstantValue attribute (what ASM hands to visitField as
// initializer).
type fieldConstant struct {
	kind fieldConstantKind
	i    int64
	f    float64
	s    string
}

func (c fieldConstant) String() string {
	switch c.kind {
	case fieldInt:
		return fmt.Sprintf("Int(%d)", c.i)
	case fieldFloat:
		return fmt.Sprintf("Float(%v)", float32(c.f))
	case fieldLong:
		return fmt.Sprintf("Long(%d)", c.i)
	case fieldDouble:
		return fmt.Sprintf("Double(%v)", c.f)
	}
	return fmt.Sprintf("String(%q)", c.s)
}

// fieldConstantEntry is the descriptor and initializer of a field.
type fieldConstantEntry struct {
	desc  string
	value fieldConstant
}

// jvmConstDeserializer is FirJvmConstDeserializer: constants are the ConstantValue of the field
// named like the property in the binary class (the facade for multifile parts, the outer class
// for companion objects).
type jvmConstDeserializer struct {
	fields map[sema.Name]fieldConstantEntry
}

func (d *jvmConstDeserializer) loadConstant(p *proto.Property, name sema.Name, _ *names, unsigned bool) (*sema.ConstValue, error) {
	if !metadata.HasConstant.Get(p.FlagsOrDefault()) {
		return nil, nil
	}
	e, ok := d.fields[name]
	if !ok {
		return nil, nil
	}
	return buildConstantFromField(e.desc, e.value, unsigned)
}

// buildConstantFromField is buildFirConstant(null, sourceValue, desc, ...). A
// descriptor/initializer mismatch is a ClassCastException upstream.
func buildConstantFromField(desc string, v fieldConstant, unsigned bool) (*sema.ConstValue, error) {
	mismatch := func() (*sema.ConstValue, error) {
		return nil, fail("constant %s does not match field descriptor %s", v, desc)
	}
	integral := v.kind == fieldInt || v.kind == fieldLong
	var c sema.ConstValue
	switch desc {
	case "B":
		if !integral {
			return mismatch()
		}
		c = signedOrUnsigned(sema.ConstByte, v.i, unsigned)
	case "S":
		if !integral {
			return mismatch()
		}
		c = signedOrUnsigned(sema.ConstShort, v.i, unsigned)
	case "I":
		if v.kind != fieldInt {
			return mismatch()
		}
		c = signedOrUnsigned(sema.ConstInt, v.i, unsigned)
	case "J":
		if v.kind != fieldLong {
			return mismatch()
		}
		c = signedOrUnsigned(sema.ConstLong, v.i, unsigned)
	case "C":
		if !integral {
			return mismatch()
		}
		c = intConst(sema.ConstChar, int64(uint16(int32(v.i))))
	case "F":
		if v.kind != fieldFloat {
			return mismatch()
		}
		c = sema.ConstValue{Kind: sema.ConstFloat, F: v.f}
	case "D":
		if v.kind != fieldDouble {
			return mismatch()
		}
		c = sema.ConstValue{Kind: sema.ConstDouble, F: v.f}
	case "Z":
		if v.kind != fieldInt {
			return mismatch()
		}
		b := int64(0)
		if v.i != 0 {
			b = 1
		}
		c = intConst(sema.ConstBool, b)
	case "Ljava/lang/String;":
		if v.kind != fieldString {
			return mismatch()
		}
		c = sema.ConstValue{Kind: sema.ConstString, S: v.s}
	default:
		return nil, nil
	}
	return &c, nil
}
