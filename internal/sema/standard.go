package sema

// StandardClassIds and the builtin FunctionTypeKinds (port of crates/kestrel_sema/src/standard.rs;
// core/names .../StandardClassIds.kt and core/compiler.common .../FunctionTypeKind.kt of the
// Kotlin project, Apache License 2.0).

import (
	"strconv"
	"strings"
)

// StandardClassIds is StandardClassIds; field names are the upstream property names.
type StandardClassIds struct {
	BaseKotlinPackage, BaseReflectPackage, BaseCollectionsPackage, BaseSequencesPackage FqName
	BaseRangesPackage, BaseJvmPackage, BaseAnnotationPackage, BaseInternalPackage       FqName
	BaseCoroutinesPackage, BaseEnumsPackage                                             FqName

	Nothing, Unit, Any, NonError, RichError, Enum, Annotation, Array ClassId
	Boolean, Char, Byte, Short, Int, Long, Float, Double             ClassId
	UByte, UShort, UInt, ULong                                       ClassId
	CharSequence, String, Throwable, Cloneable                       ClassId

	KProperty, KMutableProperty, KProperty0, KMutableProperty0, KProperty1, KMutableProperty1 ClassId
	KProperty2, KMutableProperty2, KFunction, KClass, KCallable, KType                        ClassId

	Sequence, Comparable, Number, Function, SuspendFunction ClassId

	PrimitiveTypes     [8]ClassId
	SignedIntegerTypes [4]ClassId
	UnsignedTypes      [4]ClassId
	// PrimitiveArrayTypeByElementType maps an element type to XArray.
	PrimitiveArrayTypeByElementType map[ClassId]ClassId
	UnsignedArrayTypeByElementType  map[ClassId]ClassId

	Continuation, CoroutineContext ClassId

	Iterator, Iterable, Collection, List, ListIterator, Set, Map, AbstractMap      ClassId
	MutableIterator, CharIterator, MutableIterable, MutableCollection, MutableList ClassId
	MutableListIterator, MutableSet, MutableMap, MapEntry, MutableMapEntry         ClassId
	Result, IntRange, LongRange, CharRange, AnnotationRetention, AnnotationTarget  ClassId
	DeprecationLevel, EnumEntries                                                  ClassId

	Annotations StandardAnnotationClassIds
	Collections StandardCollections
}

// StandardAnnotationClassIds is StandardClassIds.Annotations (the subset used).
type StandardAnnotationClassIds struct {
	Suppress, PublishedApi, SinceKotlin, ExtensionFunctionType, ContextFunctionTypeParams ClassId
	Deprecated, DeprecatedSinceKotlin, DslMarker, LowPriorityInOverloadResolution         ClassId
	HidesMembers, Retention, Target, Repeatable, MustBeDocumented, Volatile               ClassId
	EnhancedNullability, NoInfer, Exact, OnlyInputTypes, UnsafeVariance, InlineOnly       ClassId
	JvmStatic, JvmName, JvmInline, RestrictsSuspension, WasExperimental, ParameterName    ClassId
}

// StandardCollections is StandardClassIds.Collections.
type StandardCollections struct {
	BaseCollectionToMutableEquivalent map[ClassId]ClassId
	MutableCollectionToBaseCollection map[ClassId]ClassId
}

var standardClassIds = newStandardClassIds()

// StandardClassIDs is the process-wide StandardClassIds table.
func StandardClassIDs() *StandardClassIds { return standardClassIds }

func newStandardClassIds() *StandardClassIds {
	kotlin := ParseFqName("kotlin")
	reflect := ParseFqName("kotlin.reflect")
	collections := ParseFqName("kotlin.collections")
	sequences := ParseFqName("kotlin.sequences")
	ranges := ParseFqName("kotlin.ranges")
	jvm := ParseFqName("kotlin.jvm")
	jvmInternal := ParseFqName("kotlin.jvm.internal")
	annotation := ParseFqName("kotlin.annotation")
	internal := ParseFqName("kotlin.internal")
	coroutines := ParseFqName("kotlin.coroutines")
	enums := ParseFqName("kotlin.enums")
	concurrent := ParseFqName("kotlin.concurrent")
	id := func(pkg FqName, name string) ClassId { return TopLevelClassId(pkg, Identifier(name)) }
	base := func(name string) ClassId { return id(kotlin, name) }

	s := &StandardClassIds{
		BaseKotlinPackage: kotlin, BaseReflectPackage: reflect, BaseCollectionsPackage: collections,
		BaseSequencesPackage: sequences, BaseRangesPackage: ranges, BaseJvmPackage: jvm,
		BaseAnnotationPackage: annotation, BaseInternalPackage: internal, BaseCoroutinesPackage: coroutines,
		BaseEnumsPackage: enums,
	}
	s.Nothing, s.Unit, s.Any, s.NonError, s.RichError = base("Nothing"), base("Unit"), base("Any"), base("NonError"), base("RichError")
	s.Enum, s.Annotation, s.Array = base("Enum"), base("Annotation"), base("Array")
	s.Boolean, s.Char, s.Byte, s.Short = base("Boolean"), base("Char"), base("Byte"), base("Short")
	s.Int, s.Long, s.Float, s.Double = base("Int"), base("Long"), base("Float"), base("Double")
	s.UByte, s.UShort, s.UInt, s.ULong = base("UByte"), base("UShort"), base("UInt"), base("ULong")
	s.CharSequence, s.String, s.Throwable, s.Cloneable = base("CharSequence"), base("String"), base("Throwable"), base("Cloneable")
	s.KProperty, s.KMutableProperty = id(reflect, "KProperty"), id(reflect, "KMutableProperty")
	s.KProperty0, s.KMutableProperty0 = id(reflect, "KProperty0"), id(reflect, "KMutableProperty0")
	s.KProperty1, s.KMutableProperty1 = id(reflect, "KProperty1"), id(reflect, "KMutableProperty1")
	s.KProperty2, s.KMutableProperty2 = id(reflect, "KProperty2"), id(reflect, "KMutableProperty2")
	s.KFunction, s.KClass, s.KCallable, s.KType = id(reflect, "KFunction"), id(reflect, "KClass"), id(reflect, "KCallable"), id(reflect, "KType")
	s.Sequence, s.Comparable, s.Number, s.Function = id(sequences, "Sequence"), base("Comparable"), base("Number"), base("Function")
	s.SuspendFunction = id(coroutines, "SuspendFunction")
	s.PrimitiveTypes = [8]ClassId{s.Boolean, s.Char, s.Byte, s.Short, s.Int, s.Long, s.Float, s.Double}
	s.SignedIntegerTypes = [4]ClassId{s.Byte, s.Short, s.Int, s.Long}
	s.UnsignedTypes = [4]ClassId{s.UByte, s.UShort, s.UInt, s.ULong}
	arrayOf := func(e ClassId) ClassId { return id(kotlin, e.ShortName().String()+"Array") }
	s.PrimitiveArrayTypeByElementType = map[ClassId]ClassId{}
	for _, e := range s.PrimitiveTypes {
		s.PrimitiveArrayTypeByElementType[e] = arrayOf(e)
	}
	s.UnsignedArrayTypeByElementType = map[ClassId]ClassId{}
	for _, e := range s.UnsignedTypes {
		s.UnsignedArrayTypeByElementType[e] = arrayOf(e)
	}
	s.Continuation, s.CoroutineContext = id(coroutines, "Continuation"), id(coroutines, "CoroutineContext")

	s.Iterable, s.Iterator, s.ListIterator = id(collections, "Iterable"), id(collections, "Iterator"), id(collections, "ListIterator")
	s.List, s.Collection, s.Set, s.Map = id(collections, "List"), id(collections, "Collection"), id(collections, "Set"), id(collections, "Map")
	s.MapEntry = s.Map.Nested(Identifier("Entry"))
	s.MutableIterable, s.MutableIterator = id(collections, "MutableIterable"), id(collections, "MutableIterator")
	s.MutableListIterator, s.MutableList = id(collections, "MutableListIterator"), id(collections, "MutableList")
	s.MutableCollection, s.MutableSet, s.MutableMap = id(collections, "MutableCollection"), id(collections, "MutableSet"), id(collections, "MutableMap")
	s.MutableMapEntry = s.MutableMap.Nested(Identifier("MutableEntry"))
	s.AbstractMap, s.CharIterator = id(collections, "AbstractMap"), id(collections, "CharIterator")
	s.Result, s.IntRange, s.LongRange, s.CharRange = base("Result"), id(ranges, "IntRange"), id(ranges, "LongRange"), id(ranges, "CharRange")
	s.AnnotationRetention, s.AnnotationTarget = id(annotation, "AnnotationRetention"), id(annotation, "AnnotationTarget")
	s.DeprecationLevel, s.EnumEntries = base("DeprecationLevel"), id(enums, "EnumEntries")

	s.Annotations = StandardAnnotationClassIds{
		Suppress: base("Suppress"), PublishedApi: base("PublishedApi"), SinceKotlin: base("SinceKotlin"),
		ExtensionFunctionType: base("ExtensionFunctionType"), ContextFunctionTypeParams: base("ContextFunctionTypeParams"),
		Deprecated: base("Deprecated"), DeprecatedSinceKotlin: base("DeprecatedSinceKotlin"), DslMarker: base("DslMarker"),
		LowPriorityInOverloadResolution: id(internal, "LowPriorityInOverloadResolution"), HidesMembers: id(internal, "HidesMembers"),
		Retention: id(annotation, "Retention"), Target: id(annotation, "Target"), Repeatable: id(annotation, "Repeatable"),
		MustBeDocumented: id(annotation, "MustBeDocumented"), Volatile: id(concurrent, "Volatile"),
		EnhancedNullability: id(jvmInternal, "EnhancedNullability"), NoInfer: id(internal, "NoInfer"), Exact: id(internal, "Exact"),
		OnlyInputTypes: id(internal, "OnlyInputTypes"), UnsafeVariance: base("UnsafeVariance"), InlineOnly: id(internal, "InlineOnly"),
		JvmStatic: id(jvm, "JvmStatic"), JvmName: id(jvm, "JvmName"), JvmInline: id(jvm, "JvmInline"),
		RestrictsSuspension: id(coroutines, "RestrictsSuspension"), WasExperimental: base("WasExperimental"),
		ParameterName: base("ParameterName"),
	}
	pairs := [][2]ClassId{
		{s.Iterable, s.MutableIterable}, {s.Iterator, s.MutableIterator}, {s.ListIterator, s.MutableListIterator},
		{s.List, s.MutableList}, {s.Collection, s.MutableCollection}, {s.Set, s.MutableSet}, {s.Map, s.MutableMap},
		{s.MapEntry, s.MutableMapEntry},
	}
	s.Collections = StandardCollections{map[ClassId]ClassId{}, map[ClassId]ClassId{}}
	for _, p := range pairs {
		s.Collections.BaseCollectionToMutableEquivalent[p[0]] = p[1]
		s.Collections.MutableCollectionToBaseCollection[p[1]] = p[0]
	}
	return s
}

func (s *StandardClassIds) FunctionN(n int) ClassId { return FunctionKind.NumberedClassId(n) }
func (s *StandardClassIds) SuspendFunctionN(n int) ClassId {
	return SuspendFunctionKind.NumberedClassId(n)
}
func (s *StandardClassIds) KFunctionN(n int) ClassId { return KFunctionKind.NumberedClassId(n) }
func (s *StandardClassIds) KSuspendFunctionN(n int) ClassId {
	return KSuspendFunctionKind.NumberedClassId(n)
}

func (s *StandardClassIds) IsPrimitiveType(id ClassId) bool {
	for _, p := range s.PrimitiveTypes {
		if p == id {
			return true
		}
	}
	return false
}

func (s *StandardClassIds) IsUnsignedType(id ClassId) bool {
	for _, p := range s.UnsignedTypes {
		if p == id {
			return true
		}
	}
	return false
}

// IsPrimitiveNumberType is PRIMITIVE_NUMBER_CLASS_IDS: Double, Float, Long, Int, Short, Byte.
func (s *StandardClassIds) IsPrimitiveNumberType(id ClassId) bool {
	return id == s.Double || id == s.Float || id == s.Long || id == s.Int || id == s.Short || id == s.Byte
}

// IsPrimitiveUnsignedNumberType is PRIMITIVE_UNSIGNED_NUMBER_CLASS_IDS.
func (s *StandardClassIds) IsPrimitiveUnsignedNumberType(id ClassId) bool {
	return s.IsUnsignedType(id)
}

// FunctionTypeKind is a builtin FunctionTypeKind (plugin kinds are not modeled yet).
type FunctionTypeKind uint8

const (
	FunctionKind FunctionTypeKind = iota
	SuspendFunctionKind
	KFunctionKind
	KSuspendFunctionKind
)

const DefaultMaxArity = 254

func (k FunctionTypeKind) PackageFqName() FqName {
	ids := standardClassIds
	switch k {
	case FunctionKind:
		return ids.BaseKotlinPackage
	case SuspendFunctionKind:
		return ids.BaseCoroutinesPackage
	}
	return ids.BaseReflectPackage
}

func (k FunctionTypeKind) ClassNamePrefix() string {
	return [...]string{"Function", "SuspendFunction", "KFunction", "KSuspendFunction"}[k]
}

func (k FunctionTypeKind) IsReflectType() bool {
	return k == KFunctionKind || k == KSuspendFunctionKind
}
func (k FunctionTypeKind) IsInlineable() bool { return !k.IsReflectType() }

func (k FunctionTypeKind) MaxArity() int {
	if k == FunctionKind || k == KFunctionKind {
		return DefaultMaxArity
	}
	return DefaultMaxArity - 1
}

func (k FunctionTypeKind) NonReflectKind() FunctionTypeKind {
	switch k {
	case KFunctionKind:
		return FunctionKind
	case KSuspendFunctionKind:
		return SuspendFunctionKind
	}
	return k
}

func (k FunctionTypeKind) ReflectKind() FunctionTypeKind {
	switch k {
	case FunctionKind:
		return KFunctionKind
	case SuspendFunctionKind:
		return KSuspendFunctionKind
	}
	return k
}

func (k FunctionTypeKind) NumberedClassName(arity int) Name {
	return Identifier(k.ClassNamePrefix() + strconv.Itoa(arity))
}

func (k FunctionTypeKind) NumberedClassId(arity int) ClassId {
	return TopLevelClassId(k.PackageFqName(), k.NumberedClassName(arity))
}

// FunctionTypeKindOf is ClassId.functionTypeKind restricted to the builtin kinds: the kind's
// package and a short name `<prefix><digits>`.
func FunctionTypeKindOf(c ClassId) (FunctionTypeKind, bool) {
	ids := standardClassIds
	pkg, name := c.Package(), c.ShortName().String()
	var candidates []FunctionTypeKind
	switch pkg {
	case ids.BaseKotlinPackage:
		candidates = []FunctionTypeKind{FunctionKind}
	case ids.BaseCoroutinesPackage:
		candidates = []FunctionTypeKind{SuspendFunctionKind}
	case ids.BaseReflectPackage:
		candidates = []FunctionTypeKind{KFunctionKind, KSuspendFunctionKind}
	default:
		return 0, false
	}
	for _, k := range candidates {
		if arity, ok := strings.CutPrefix(name, k.ClassNamePrefix()); ok && arity != "" && strings.Trim(arity, "0123456789") == "" {
			return k, true
		}
	}
	return 0, false
}
