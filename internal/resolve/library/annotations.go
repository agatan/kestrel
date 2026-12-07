package library

// Port of AnnotationDeserializer.kt, AnnotationDeserializationUtil.kt,
// AnnotationDeserializerWithProtocol.kt and FirBuiltinAnnotationDeserializer.kt via
// crates/kestrel_resolve/src/library/annotations.rs. Annotations are AnnotationValues; the
// use-site target is implied by the symbol that carries them (property, getter, setter,
// backing field).

import (
	"strings"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/sema"
)

// callableKind is AnnotationDeserializer.CallableKind.
type callableKind uint8

const (
	kindPropertyGetter callableKind = iota
	kindPropertySetter
	kindOthers
)

// callableProto is the `MessageLite callableProto` argument of upstream: exactly one is set.
type callableProto struct {
	function    *proto.Function
	property    *proto.Property
	constructor *proto.Constructor
}

// annotationDeserializer is AnnotationDeserializer.
type annotationDeserializer interface {
	loadClassAnnotations(c *proto.Class, n *names) ([]sema.AnnotationValue, error)
	loadTypeAliasAnnotations(a *proto.TypeAlias, n *names) ([]sema.AnnotationValue, error)
	loadFunctionAnnotations(f *proto.Function, n *names, table *metadata.TypeTable) ([]sema.AnnotationValue, error)
	loadPropertyAnnotations(p *proto.Property, containingClass *proto.Class, n *names, table *metadata.TypeTable) ([]sema.AnnotationValue, error)
	loadPropertyBackingFieldAnnotations(p *proto.Property, n *names, table *metadata.TypeTable) ([]sema.AnnotationValue, error)
	loadPropertyDelegatedFieldAnnotations(p *proto.Property, n *names, table *metadata.TypeTable) ([]sema.AnnotationValue, error)
	loadPropertyGetterAnnotations(p *proto.Property, n *names, table *metadata.TypeTable, getterFlags int32) ([]sema.AnnotationValue, error)
	loadPropertySetterAnnotations(p *proto.Property, n *names, table *metadata.TypeTable, setterFlags int32) ([]sema.AnnotationValue, error)
	loadConstructorAnnotations(c *proto.Constructor, n *names, table *metadata.TypeTable) ([]sema.AnnotationValue, error)
	loadValueParameterAnnotations(callable callableProto, parameter *proto.ValueParameter, class *proto.Class, n *names,
		table *metadata.TypeTable, kind callableKind, parameterIndex int) ([]sema.AnnotationValue, error)
	loadEnumEntryAnnotations(class sema.ClassId, entry *proto.EnumEntry, n *names) ([]sema.AnnotationValue, error)
	loadExtensionReceiverParameterAnnotations(callable callableProto, n *names, table *metadata.TypeTable, kind callableKind) ([]sema.AnnotationValue, error)
	// loadAnnotationPropertyDefaultValue; expectedUnsigned is
	// expectedPropertyType.coneType.isUnsignedType.
	loadAnnotationPropertyDefaultValue(p *proto.Property, expectedUnsigned bool, n *names, table *metadata.TypeTable) (*sema.ConstValue, error)
	loadTypeAnnotations(t *proto.Type, n *names) ([]sema.AnnotationValue, error)
	loadTypeParameterAnnotations(tp *proto.TypeParameter, n *names) ([]sema.AnnotationValue, error)
	// inheritableMemberAnnotations are the member annotations a companion object's
	// deserializer inherits from its outer class (inheritAnnotationInfo); only the JVM binary
	// deserializer has any.
	inheritableMemberAnnotations() *binaryClassAnnotations
}

// loadAnnotationsFromMetadata is loadAnnotationsFromMetadata.
func loadAnnotationsFromMetadata(annotations []proto.Annotation, n *names) ([]sema.AnnotationValue, error) {
	if len(annotations) == 0 {
		return nil, nil
	}
	out := make([]sema.AnnotationValue, len(annotations))
	for i := range annotations {
		var err error
		if out[i], err = deserializeAnnotation(&annotations[i], n); err != nil {
			return nil, err
		}
	}
	return out, nil
}

// loadAnnotationsFromMetadataGuarded is loadAnnotationsFromMetadataGuarded: ok false when the
// feature is off or the list is empty (the caller then falls back to the class file).
func loadAnnotationsFromMetadataGuarded(enabled bool, annotations []proto.Annotation, n *names) ([]sema.AnnotationValue, bool, error) {
	if !enabled || len(annotations) == 0 {
		return nil, false, nil
	}
	as, err := loadAnnotationsFromMetadata(annotations, n)
	return as, err == nil, err
}

// deserializeAnnotation is deserializeAnnotation.
func deserializeAnnotation(a *proto.Annotation, n *names) (sema.AnnotationValue, error) {
	id, err := n.classID(a.Id)
	if err != nil {
		return sema.AnnotationValue{}, err
	}
	var args []sema.AnnotationArgument
	for i := range a.Argument {
		arg := &a.Argument[i]
		name, err := n.name(arg.NameId)
		if err != nil {
			return sema.AnnotationValue{}, err
		}
		v, err := toConstValue(&arg.Value, n)
		if err != nil {
			return sema.AnnotationValue{}, err
		}
		// toMap(mapping): a repeated name keeps its position and takes the last value.
		args = putArgument(args, name, v)
	}
	return sema.AnnotationValue{ClassId: id, Arguments: args}, nil
}

func putArgument(args []sema.AnnotationArgument, name sema.Name, v sema.ConstValue) []sema.AnnotationArgument {
	for i := range args {
		if args[i].Name == name {
			args[i].Value = v
			return args
		}
	}
	return append(args, sema.AnnotationArgument{Name: name, Value: v})
}

func intConst(kind sema.ConstKind, v int64) sema.ConstValue { return sema.ConstValue{Kind: kind, I: v} }

// signedOrUnsigned narrows an integer to its kind (unsigned ones keep their bits).
func signedOrUnsigned(kind sema.ConstKind, v int64, unsigned bool) sema.ConstValue {
	switch kind {
	case sema.ConstByte:
		if unsigned {
			return intConst(sema.ConstUByte, int64(uint8(v)))
		}
		return intConst(sema.ConstByte, int64(int8(v)))
	case sema.ConstShort:
		if unsigned {
			return intConst(sema.ConstUShort, int64(uint16(v)))
		}
		return intConst(sema.ConstShort, int64(int16(v)))
	case sema.ConstInt:
		if unsigned {
			return intConst(sema.ConstUInt, int64(uint32(v)))
		}
		return intConst(sema.ConstInt, int64(int32(v)))
	}
	if unsigned {
		return intConst(sema.ConstULong, v)
	}
	return intConst(sema.ConstLong, v)
}

// toConstValue is ProtoBuf.Annotation.Argument.Value.toFirExpression. Absent fields read as
// their proto defaults (an absent type is BYTE).
func toConstValue(v *proto.AnnotationValue, n *names) (sema.ConstValue, error) {
	unsigned := metadata.IsUnsigned.Get(v.FlagsOrDefault())
	i := v.IntValue.V
	switch v.Type.V {
	case proto.AnnotationValueTypeByte:
		return signedOrUnsigned(sema.ConstByte, i, unsigned), nil
	case proto.AnnotationValueTypeShort:
		return signedOrUnsigned(sema.ConstShort, i, unsigned), nil
	case proto.AnnotationValueTypeInt:
		return signedOrUnsigned(sema.ConstInt, i, unsigned), nil
	case proto.AnnotationValueTypeLong:
		return signedOrUnsigned(sema.ConstLong, i, unsigned), nil
	case proto.AnnotationValueTypeChar:
		return intConst(sema.ConstChar, int64(uint16(int32(i)))), nil
	case proto.AnnotationValueTypeFloat:
		return sema.ConstValue{Kind: sema.ConstFloat, F: float64(v.FloatValue.V)}, nil
	case proto.AnnotationValueTypeDouble:
		return sema.ConstValue{Kind: sema.ConstDouble, F: v.DoubleValue.V}, nil
	case proto.AnnotationValueTypeBoolean:
		b := int64(0)
		if i != 0 {
			b = 1
		}
		return intConst(sema.ConstBool, b), nil
	case proto.AnnotationValueTypeString:
		s, err := n.str(v.StringValue.V)
		if err != nil {
			return sema.ConstValue{}, err
		}
		return sema.ConstValue{Kind: sema.ConstString, S: strings.Clone(s)}, nil
	case proto.AnnotationValueTypeAnnotation:
		a := v.Annotation
		if a == nil {
			// this.annotation of an unset message field is the default instance (id 0).
			a = &proto.Annotation{}
		}
		an, err := deserializeAnnotation(a, n)
		if err != nil {
			return sema.ConstValue{}, err
		}
		return sema.ConstValue{Kind: sema.ConstAnnotation, Annotation: &an}, nil
	case proto.AnnotationValueTypeClass:
		id, err := n.classID(v.ClassId.V)
		if err != nil {
			return sema.ConstValue{}, err
		}
		return classLiteral(id), nil
	case proto.AnnotationValueTypeEnum:
		id, err := n.classID(v.ClassId.V)
		if err != nil {
			return sema.ConstValue{}, err
		}
		entry, err := n.name(v.EnumValueId.V)
		if err != nil {
			return sema.ConstValue{}, err
		}
		return sema.ConstValue{Kind: sema.ConstEnum, Class: id, Name: entry}, nil
	case proto.AnnotationValueTypeArray:
		items := make([]sema.ConstValue, len(v.ArrayElement))
		for k := range v.ArrayElement {
			var err error
			if items[k], err = toConstValue(&v.ArrayElement[k], n); err != nil {
				return sema.ConstValue{}, err
			}
		}
		return sema.ConstValue{Kind: sema.ConstArray, Array: items}, nil
	}
	return sema.ConstValue{}, fail("annotation argument of unknown type %d", v.Type.V)
}

func classLiteral(id sema.ClassId) sema.ConstValue {
	return sema.ConstValue{Kind: sema.ConstClass, Type: sema.ClassType(id, nil, false)}
}

// builtinAnnotationDeserializer is FirBuiltinAnnotationDeserializer
// (AnnotationDeserializerWithProtocol over BuiltInSerializerProtocol): annotations come from
// the .kotlin_builtins protocol extensions.
type builtinAnnotationDeserializer struct {
	// classAnnotationsInMetadata: the annotationDeserializer of
	// OptionalAnnotationClassesProvider. Since 2.2 the annotations of an optional annotation
	// class are in ProtoBuf.Class.annotation, before in the classAnnotation extension, so both
	// places are read.
	classAnnotationsInMetadata bool
}

var (
	builtinsAnnotations            = &builtinAnnotationDeserializer{}
	optionalAnnotationsAnnotations = &builtinAnnotationDeserializer{classAnnotationsInMetadata: true}
)

func (d *builtinAnnotationDeserializer) loadClassAnnotations(c *proto.Class, n *names) ([]sema.AnnotationValue, error) {
	if d.classAnnotationsInMetadata && len(c.Annotation) > 0 {
		return loadAnnotationsFromMetadata(c.Annotation, n)
	}
	return loadAnnotationsFromMetadata(c.BuiltinsClassAnnotation, n)
}
func (d *builtinAnnotationDeserializer) loadTypeAliasAnnotations(a *proto.TypeAlias, n *names) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(a.Annotation, n)
}
func (d *builtinAnnotationDeserializer) loadFunctionAnnotations(f *proto.Function, n *names, _ *metadata.TypeTable) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(f.BuiltinsFunctionAnnotation, n)
}
func (d *builtinAnnotationDeserializer) loadPropertyAnnotations(p *proto.Property, _ *proto.Class, n *names, _ *metadata.TypeTable) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(p.BuiltinsPropertyAnnotation, n)
}

// propertyBackingFieldAnnotation = null.
func (d *builtinAnnotationDeserializer) loadPropertyBackingFieldAnnotations(*proto.Property, *names, *metadata.TypeTable) ([]sema.AnnotationValue, error) {
	return nil, nil
}

// propertyDelegatedFieldAnnotation = null.
func (d *builtinAnnotationDeserializer) loadPropertyDelegatedFieldAnnotations(*proto.Property, *names, *metadata.TypeTable) ([]sema.AnnotationValue, error) {
	return nil, nil
}
func (d *builtinAnnotationDeserializer) loadPropertyGetterAnnotations(p *proto.Property, n *names, _ *metadata.TypeTable, _ int32) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(p.BuiltinsPropertyGetterAnnotation, n)
}
func (d *builtinAnnotationDeserializer) loadPropertySetterAnnotations(p *proto.Property, n *names, _ *metadata.TypeTable, _ int32) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(p.BuiltinsPropertySetterAnnotation, n)
}
func (d *builtinAnnotationDeserializer) loadConstructorAnnotations(c *proto.Constructor, n *names, _ *metadata.TypeTable) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(c.BuiltinsConstructorAnnotation, n)
}
func (d *builtinAnnotationDeserializer) loadValueParameterAnnotations(_ callableProto, parameter *proto.ValueParameter, _ *proto.Class, n *names,
	_ *metadata.TypeTable, _ callableKind, _ int) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(parameter.BuiltinsParameterAnnotation, n)
}
func (d *builtinAnnotationDeserializer) loadEnumEntryAnnotations(_ sema.ClassId, entry *proto.EnumEntry, n *names) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(entry.BuiltinsEnumEntryAnnotation, n)
}

// function/propertyExtensionReceiverAnnotation = null.
func (d *builtinAnnotationDeserializer) loadExtensionReceiverParameterAnnotations(callableProto, *names, *metadata.TypeTable, callableKind) ([]sema.AnnotationValue, error) {
	return nil, nil
}
func (d *builtinAnnotationDeserializer) loadAnnotationPropertyDefaultValue(*proto.Property, bool, *names, *metadata.TypeTable) (*sema.ConstValue, error) {
	return nil, nil
}
func (d *builtinAnnotationDeserializer) loadTypeAnnotations(t *proto.Type, n *names) ([]sema.AnnotationValue, error) {
	return loadAnnotationsFromMetadata(t.BuiltinsTypeAnnotation, n)
}

// FirBuiltinAnnotationDeserializer.loadTypeParameterAnnotations = emptyList().
func (d *builtinAnnotationDeserializer) loadTypeParameterAnnotations(*proto.TypeParameter, *names) ([]sema.AnnotationValue, error) {
	return nil, nil
}
func (d *builtinAnnotationDeserializer) inheritableMemberAnnotations() *binaryClassAnnotations {
	return nil
}
