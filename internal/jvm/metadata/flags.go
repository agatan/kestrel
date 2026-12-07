package metadata

// Port of core/metadata/src/org/jetbrains/kotlin/metadata/deserialization/Flags.java and
// core/metadata.jvm/.../JvmFlags.kt of kotlinc 2.4.21 (Kotlin project, Apache License 2.0) via
// crates/kestrel_jvm/src/metadata/flags.rs. The fields have the Java names, offsets and widths;
// 2.4.21 has no IS_RICH_ERROR class flag (the Rust port reads one, R4). Enum fields report ok
// false for bit patterns that name no entry, as EnumLiteFlagField.get returns null.

import "github.com/agatan/kestrel/internal/jvm/metadata/proto"

// FlagField is Flags.FlagField: bits [Offset, Offset+Width) of a flags int.
type FlagField struct{ Offset, Width uint8 }

func firstField(width uint8) FlagField            { return FlagField{0, width} }
func after(prev FlagField, width uint8) FlagField { return FlagField{prev.Offset + prev.Width, width} }

// enumWidth is EnumLiteFlagField.bitWidth for an enum of count entries.
func enumWidth(count int) uint8 {
	w := uint8(1)
	for (1 << w) < count {
		w++
	}
	return w
}

// Value is the field's bits as a number.
func (f FlagField) Value(flags int32) int32 { return (flags >> f.Offset) & (1<<f.Width - 1) }

// Get is BooleanFlagField.get.
func (f FlagField) Get(flags int32) bool { return flags&(1<<f.Offset) != 0 }

// Raw is the field's bits of flags, in place.
func (f FlagField) Raw(flags int32) int32 { return flags & ((1<<f.Width - 1) << f.Offset) }

var (
	visibilityWidth        = enumWidth(6) // ProtoBuf.Visibility
	modalityWidth          = enumWidth(4)
	classKindWidth         = enumWidth(7)
	memberKindWidth        = enumWidth(4)
	returnValueStatusWidth = enumWidth(3)
)

// Types.
var (
	SuspendType           = firstField(1)
	DefinitelyNotNullType = after(SuspendType, 1)
)

// Common.
var (
	HasAnnotations = firstField(1)
	VisibilityFlag = after(HasAnnotations, visibilityWidth)
	ModalityFlag   = after(VisibilityFlag, modalityWidth)
)

// Class.
var (
	ClassKindFlag   = after(ModalityFlag, classKindWidth)
	IsInner         = after(ClassKindFlag, 1)
	IsData          = after(IsInner, 1)
	IsExternalClass = after(IsData, 1)
	IsExpectClass   = after(IsExternalClass, 1)
	IsValueClass    = after(IsExpectClass, 1)
	IsFunInterface  = after(IsValueClass, 1)
	HasEnumEntries  = after(IsFunInterface, 1)
)

// Constructors.
var (
	IsSecondary                              = after(VisibilityFlag, 1)
	IsConstructorWithNonStableParameterNames = after(IsSecondary, 1)
	ReturnValueStatusCtor                    = after(IsConstructorWithNonStableParameterNames, returnValueStatusWidth)
)

// Callables.
var MemberKindFlag = after(ModalityFlag, memberKindWidth)

// Functions.
var (
	IsOperator                            = after(MemberKindFlag, 1)
	IsInfix                               = after(IsOperator, 1)
	IsInline                              = after(IsInfix, 1)
	IsTailrec                             = after(IsInline, 1)
	IsExternalFunction                    = after(IsTailrec, 1)
	IsSuspend                             = after(IsExternalFunction, 1)
	IsExpectFunction                      = after(IsSuspend, 1)
	IsFunctionWithNonStableParameterNames = after(IsExpectFunction, 1)
	ReturnValueStatusFunction             = after(IsFunctionWithNonStableParameterNames, returnValueStatusWidth)
	IsStaticFunction                      = after(ReturnValueStatusFunction, 1)
)

// Properties.
var (
	IsVar                     = after(MemberKindFlag, 1)
	HasGetter                 = after(IsVar, 1)
	HasSetter                 = after(HasGetter, 1)
	IsConst                   = after(HasSetter, 1)
	IsLateinit                = after(IsConst, 1)
	HasConstant               = after(IsLateinit, 1)
	IsExternalProperty        = after(HasConstant, 1)
	IsDelegated               = after(IsExternalProperty, 1)
	IsExpectProperty          = after(IsDelegated, 1)
	ReturnValueStatusProperty = after(IsExpectProperty, returnValueStatusWidth)
	IsStaticProperty          = after(ReturnValueStatusProperty, 1)
)

// Parameters.
var (
	DeclaresDefaultValue = after(HasAnnotations, 1)
	IsCrossinline        = after(DeclaresDefaultValue, 1)
	IsNoinline           = after(IsCrossinline, 1)
)

// Accessors.
var (
	IsNotDefault       = after(ModalityFlag, 1)
	IsExternalAccessor = after(IsNotDefault, 1)
	IsInlineAccessor   = after(IsExternalAccessor, 1)
)

// Contract expressions.
var (
	IsNegated            = firstField(1)
	IsNullCheckPredicate = after(IsNegated, 1)
)

// Annotation argument values.
var IsUnsigned = firstField(1)

// JvmFlags.
var (
	IsMovedFromInterfaceCompanion = firstField(1)
	IsCompiledInJvmDefaultMode    = firstField(1)
	IsCompiledInCompatibilityMode = after(IsCompiledInJvmDefaultMode, 1)
)

func enumField[E ~int32](f FlagField, flags int32, count int32) (E, bool) {
	v := f.Value(flags)
	return E(v), v < count
}

// VisibilityOf is VISIBILITY.get.
func VisibilityOf(flags int32) (proto.Visibility, bool) {
	return enumField[proto.Visibility](VisibilityFlag, flags, 6)
}

// ModalityOf is MODALITY.get.
func ModalityOf(flags int32) (proto.Modality, bool) {
	return enumField[proto.Modality](ModalityFlag, flags, 4)
}

// ClassKindOf is CLASS_KIND.get.
func ClassKindOf(flags int32) (proto.ClassKind, bool) {
	return enumField[proto.ClassKind](ClassKindFlag, flags, 7)
}

// MemberKindOf is MEMBER_KIND.get.
func MemberKindOf(flags int32) (proto.MemberKind, bool) {
	return enumField[proto.MemberKind](MemberKindFlag, flags, 4)
}

// ReturnValueStatusOf reads a RETURN_VALUE_STATUS_* field.
func ReturnValueStatusOf(f FlagField, flags int32) (proto.ReturnValueStatus, bool) {
	return enumField[proto.ReturnValueStatus](f, flags, 3)
}

// LoadOldFlags is MemberDeserializer.loadOldFlags: the pre-1.1 layout of function and property
// flags (two bits less before the member kind).
func LoadOldFlags(oldFlags int32) int32 {
	lowSixBits := oldFlags & 0x3f
	rest := (oldFlags >> 8) << 6
	return lowSixBits + rest
}

// FunctionFlags are `flags` if present, else the converted `old_flags` (loadFunction).
func FunctionFlags(f *proto.Function) int32 {
	if f.Flags.Set {
		return f.Flags.V
	}
	return LoadOldFlags(f.OldFlagsOrDefault())
}

// PropertyFlags are `flags` if present, else the converted `old_flags` (loadProperty).
func PropertyFlags(p *proto.Property) int32 {
	if p.Flags.Set {
		return p.Flags.V
	}
	return LoadOldFlags(p.OldFlagsOrDefault())
}

// DefaultAccessorFlags are the accessor flags when getter_flags / setter_flags are absent:
// annotations, visibility and modality of the property (Flags.getAccessorFlags(.., false,
// false, false)).
func DefaultAccessorFlags(p *proto.Property) int32 {
	f := PropertyFlags(p)
	return HasAnnotations.Raw(f) | VisibilityFlag.Raw(f) | ModalityFlag.Raw(f)
}
