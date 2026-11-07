//! Port of core/metadata/src/org/jetbrains/kotlin/metadata/deserialization/Flags.java and
//! core/metadata.jvm/src/org/jetbrains/kotlin/metadata/jvm/deserialization/JvmFlags.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! The `FlagField` constants mirror the Java ones (same names, offsets and widths); the typed
//! wrappers (`ClassFlags`, ...) group the fields that apply to each declaration kind. Enum fields
//! return `None` for bit patterns that name no enum entry, as `EnumLiteFlagField.get` returns null.

use super::proto::{ClassKind, MemberKind, Modality, ReturnValueStatus, Visibility};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagField {
    pub offset: u32,
    pub bit_width: u32,
}

impl FlagField {
    const fn first(bit_width: u32) -> FlagField {
        FlagField {
            offset: 0,
            bit_width,
        }
    }

    const fn after(previous: FlagField, bit_width: u32) -> FlagField {
        FlagField {
            offset: previous.offset + previous.bit_width,
            bit_width,
        }
    }

    /// Bits needed for an enum with `count` entries (`EnumLiteFlagField.bitWidth`).
    const fn enum_width(count: usize) -> u32 {
        let max = (count - 1) as u32;
        if max == 0 {
            1
        } else {
            32 - max.leading_zeros()
        }
    }

    pub const fn value(self, flags: i32) -> i32 {
        let mask = (1i32 << self.bit_width) - 1;
        (flags >> self.offset) & mask
    }

    pub const fn get(self, flags: i32) -> bool {
        flags & (1 << self.offset) != 0
    }

    /// This field's bits of `flags`, in place.
    pub const fn raw(self, flags: i32) -> i32 {
        flags & (((1i32 << self.bit_width) - 1) << self.offset)
    }

    pub const fn to_flags(self, value: i32) -> i32 {
        value << self.offset
    }
}

const VISIBILITY_WIDTH: u32 = FlagField::enum_width(Visibility::VALUE_COUNT);
const MODALITY_WIDTH: u32 = FlagField::enum_width(Modality::VALUE_COUNT);
const CLASS_KIND_WIDTH: u32 = FlagField::enum_width(ClassKind::VALUE_COUNT);
const MEMBER_KIND_WIDTH: u32 = FlagField::enum_width(MemberKind::VALUE_COUNT);
const RETURN_VALUE_STATUS_WIDTH: u32 = FlagField::enum_width(ReturnValueStatus::VALUE_COUNT);

// Types
pub const SUSPEND_TYPE: FlagField = FlagField::first(1);
pub const DEFINITELY_NOT_NULL_TYPE: FlagField = FlagField::after(SUSPEND_TYPE, 1);

// Common
pub const HAS_ANNOTATIONS: FlagField = FlagField::first(1);
pub const VISIBILITY: FlagField = FlagField::after(HAS_ANNOTATIONS, VISIBILITY_WIDTH);
pub const MODALITY: FlagField = FlagField::after(VISIBILITY, MODALITY_WIDTH);

// Class
pub const CLASS_KIND: FlagField = FlagField::after(MODALITY, CLASS_KIND_WIDTH);
pub const IS_INNER: FlagField = FlagField::after(CLASS_KIND, 1);
pub const IS_DATA: FlagField = FlagField::after(IS_INNER, 1);
pub const IS_EXTERNAL_CLASS: FlagField = FlagField::after(IS_DATA, 1);
pub const IS_EXPECT_CLASS: FlagField = FlagField::after(IS_EXTERNAL_CLASS, 1);
pub const IS_VALUE_CLASS: FlagField = FlagField::after(IS_EXPECT_CLASS, 1);
pub const IS_FUN_INTERFACE: FlagField = FlagField::after(IS_VALUE_CLASS, 1);
pub const HAS_ENUM_ENTRIES: FlagField = FlagField::after(IS_FUN_INTERFACE, 1);
pub const IS_RICH_ERROR: FlagField = FlagField::after(HAS_ENUM_ENTRIES, 1);

// Constructors
pub const IS_SECONDARY: FlagField = FlagField::after(VISIBILITY, 1);
pub const IS_CONSTRUCTOR_WITH_NON_STABLE_PARAMETER_NAMES: FlagField =
    FlagField::after(IS_SECONDARY, 1);
pub const RETURN_VALUE_STATUS_CTOR: FlagField = FlagField::after(
    IS_CONSTRUCTOR_WITH_NON_STABLE_PARAMETER_NAMES,
    RETURN_VALUE_STATUS_WIDTH,
);

// Callables
pub const MEMBER_KIND: FlagField = FlagField::after(MODALITY, MEMBER_KIND_WIDTH);

// Functions
pub const IS_OPERATOR: FlagField = FlagField::after(MEMBER_KIND, 1);
pub const IS_INFIX: FlagField = FlagField::after(IS_OPERATOR, 1);
pub const IS_INLINE: FlagField = FlagField::after(IS_INFIX, 1);
pub const IS_TAILREC: FlagField = FlagField::after(IS_INLINE, 1);
pub const IS_EXTERNAL_FUNCTION: FlagField = FlagField::after(IS_TAILREC, 1);
pub const IS_SUSPEND: FlagField = FlagField::after(IS_EXTERNAL_FUNCTION, 1);
pub const IS_EXPECT_FUNCTION: FlagField = FlagField::after(IS_SUSPEND, 1);
pub const IS_FUNCTION_WITH_NON_STABLE_PARAMETER_NAMES: FlagField =
    FlagField::after(IS_EXPECT_FUNCTION, 1);
pub const RETURN_VALUE_STATUS_FUNCTION: FlagField = FlagField::after(
    IS_FUNCTION_WITH_NON_STABLE_PARAMETER_NAMES,
    RETURN_VALUE_STATUS_WIDTH,
);
pub const IS_STATIC_FUNCTION: FlagField = FlagField::after(RETURN_VALUE_STATUS_FUNCTION, 1);

// Properties
pub const IS_VAR: FlagField = FlagField::after(MEMBER_KIND, 1);
pub const HAS_GETTER: FlagField = FlagField::after(IS_VAR, 1);
pub const HAS_SETTER: FlagField = FlagField::after(HAS_GETTER, 1);
pub const IS_CONST: FlagField = FlagField::after(HAS_SETTER, 1);
pub const IS_LATEINIT: FlagField = FlagField::after(IS_CONST, 1);
pub const HAS_CONSTANT: FlagField = FlagField::after(IS_LATEINIT, 1);
pub const IS_EXTERNAL_PROPERTY: FlagField = FlagField::after(HAS_CONSTANT, 1);
pub const IS_DELEGATED: FlagField = FlagField::after(IS_EXTERNAL_PROPERTY, 1);
pub const IS_EXPECT_PROPERTY: FlagField = FlagField::after(IS_DELEGATED, 1);
pub const RETURN_VALUE_STATUS_PROPERTY: FlagField =
    FlagField::after(IS_EXPECT_PROPERTY, RETURN_VALUE_STATUS_WIDTH);
pub const IS_STATIC_PROPERTY: FlagField = FlagField::after(RETURN_VALUE_STATUS_PROPERTY, 1);

// Parameters
pub const DECLARES_DEFAULT_VALUE: FlagField = FlagField::after(HAS_ANNOTATIONS, 1);
pub const IS_CROSSINLINE: FlagField = FlagField::after(DECLARES_DEFAULT_VALUE, 1);
pub const IS_NOINLINE: FlagField = FlagField::after(IS_CROSSINLINE, 1);

// Accessors
pub const IS_NOT_DEFAULT: FlagField = FlagField::after(MODALITY, 1);
pub const IS_EXTERNAL_ACCESSOR: FlagField = FlagField::after(IS_NOT_DEFAULT, 1);
pub const IS_INLINE_ACCESSOR: FlagField = FlagField::after(IS_EXTERNAL_ACCESSOR, 1);

// Contracts expressions
pub const IS_NEGATED: FlagField = FlagField::first(1);
pub const IS_NULL_CHECK_PREDICATE: FlagField = FlagField::after(IS_NEGATED, 1);

// Annotations
pub const IS_UNSIGNED: FlagField = FlagField::first(1);

// JvmFlags
pub const IS_MOVED_FROM_INTERFACE_COMPANION: FlagField = FlagField::first(1);
pub const IS_COMPILED_IN_JVM_DEFAULT_MODE: FlagField = FlagField::first(1);
pub const IS_COMPILED_IN_COMPATIBILITY_MODE: FlagField =
    FlagField::after(IS_COMPILED_IN_JVM_DEFAULT_MODE, 1);

macro_rules! typed_flags {
    ($(#[$meta:meta])* $name:ident { $($accessor:ident : $field:ident $(as $enum:ident)?),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name(pub i32);

        impl $name {
            $(typed_flags!(@accessor $accessor $field $($enum)?);)*
        }
    };
    (@accessor $accessor:ident $field:ident) => {
        pub fn $accessor(self) -> bool {
            $field.get(self.0)
        }
    };
    (@accessor $accessor:ident $field:ident $enum:ident) => {
        pub fn $accessor(self) -> Option<$enum> {
            $enum::from_i32($field.value(self.0))
        }
    };
}

typed_flags!(
    /// `Class.flags`.
    ClassFlags {
        has_annotations: HAS_ANNOTATIONS,
        visibility: VISIBILITY as Visibility,
        modality: MODALITY as Modality,
        kind: CLASS_KIND as ClassKind,
        is_inner: IS_INNER,
        is_data: IS_DATA,
        is_external: IS_EXTERNAL_CLASS,
        is_expect: IS_EXPECT_CLASS,
        is_value: IS_VALUE_CLASS,
        is_fun_interface: IS_FUN_INTERFACE,
        has_enum_entries: HAS_ENUM_ENTRIES,
        is_rich_error: IS_RICH_ERROR,
    }
);

typed_flags!(
    /// `Constructor.flags`.
    ConstructorFlags {
        has_annotations: HAS_ANNOTATIONS,
        visibility: VISIBILITY as Visibility,
        is_secondary: IS_SECONDARY,
        has_non_stable_parameter_names: IS_CONSTRUCTOR_WITH_NON_STABLE_PARAMETER_NAMES,
        return_value_status: RETURN_VALUE_STATUS_CTOR as ReturnValueStatus,
    }
);

typed_flags!(
    /// `Function.flags` (use `Function::effective_flags`).
    FunctionFlags {
        has_annotations: HAS_ANNOTATIONS,
        visibility: VISIBILITY as Visibility,
        modality: MODALITY as Modality,
        member_kind: MEMBER_KIND as MemberKind,
        is_operator: IS_OPERATOR,
        is_infix: IS_INFIX,
        is_inline: IS_INLINE,
        is_tailrec: IS_TAILREC,
        is_external: IS_EXTERNAL_FUNCTION,
        is_suspend: IS_SUSPEND,
        is_expect: IS_EXPECT_FUNCTION,
        has_non_stable_parameter_names: IS_FUNCTION_WITH_NON_STABLE_PARAMETER_NAMES,
        return_value_status: RETURN_VALUE_STATUS_FUNCTION as ReturnValueStatus,
        is_static: IS_STATIC_FUNCTION,
    }
);

typed_flags!(
    /// `Property.flags` (use `Property::effective_flags`).
    PropertyFlags {
        has_annotations: HAS_ANNOTATIONS,
        visibility: VISIBILITY as Visibility,
        modality: MODALITY as Modality,
        member_kind: MEMBER_KIND as MemberKind,
        is_var: IS_VAR,
        has_getter: HAS_GETTER,
        has_setter: HAS_SETTER,
        is_const: IS_CONST,
        is_lateinit: IS_LATEINIT,
        has_constant: HAS_CONSTANT,
        is_external: IS_EXTERNAL_PROPERTY,
        is_delegated: IS_DELEGATED,
        is_expect: IS_EXPECT_PROPERTY,
        return_value_status: RETURN_VALUE_STATUS_PROPERTY as ReturnValueStatus,
        is_static: IS_STATIC_PROPERTY,
    }
);

typed_flags!(
    /// `Property.getter_flags` / `setter_flags`.
    AccessorFlags {
        has_annotations: HAS_ANNOTATIONS,
        visibility: VISIBILITY as Visibility,
        modality: MODALITY as Modality,
        is_not_default: IS_NOT_DEFAULT,
        is_external: IS_EXTERNAL_ACCESSOR,
        is_inline: IS_INLINE_ACCESSOR,
    }
);

typed_flags!(
    /// `ValueParameter.flags`.
    ValueParameterFlags {
        has_annotations: HAS_ANNOTATIONS,
        declares_default_value: DECLARES_DEFAULT_VALUE,
        is_crossinline: IS_CROSSINLINE,
        is_noinline: IS_NOINLINE,
    }
);

typed_flags!(
    /// `TypeAlias.flags`.
    TypeAliasFlags {
        has_annotations: HAS_ANNOTATIONS,
        visibility: VISIBILITY as Visibility,
    }
);

typed_flags!(
    /// `Type.flags`.
    TypeFlags {
        is_suspend: SUSPEND_TYPE,
        is_definitely_not_null: DEFINITELY_NOT_NULL_TYPE,
    }
);

typed_flags!(
    /// `Expression.flags`.
    ExpressionFlags {
        is_negated: IS_NEGATED,
        is_null_check_predicate: IS_NULL_CHECK_PREDICATE,
    }
);

typed_flags!(
    /// `Annotation.Argument.Value.flags`.
    AnnotationValueFlags { is_unsigned: IS_UNSIGNED }
);

typed_flags!(
    /// jvm extension `Property.flags`.
    JvmPropertyFlags {
        is_moved_from_interface_companion: IS_MOVED_FROM_INTERFACE_COMPANION,
    }
);

typed_flags!(
    /// jvm extension `Class.jvm_class_flags`.
    JvmClassFlags {
        is_compiled_in_jvm_default_mode: IS_COMPILED_IN_JVM_DEFAULT_MODE,
        is_compiled_in_compatibility_mode: IS_COMPILED_IN_COMPATIBILITY_MODE,
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_flags_java() {
        assert_eq!((VISIBILITY.offset, VISIBILITY.bit_width), (1, 3));
        assert_eq!((MODALITY.offset, MODALITY.bit_width), (4, 2));
        assert_eq!((CLASS_KIND.offset, CLASS_KIND.bit_width), (6, 3));
        assert_eq!(IS_RICH_ERROR.offset, 16);
        assert_eq!(
            (
                RETURN_VALUE_STATUS_CTOR.offset,
                RETURN_VALUE_STATUS_CTOR.bit_width
            ),
            (6, 2)
        );
        assert_eq!((MEMBER_KIND.offset, MEMBER_KIND.bit_width), (6, 2));
        assert_eq!(IS_STATIC_FUNCTION.offset, 18);
        assert_eq!(HAS_GETTER.offset, 9);
        assert_eq!(IS_STATIC_PROPERTY.offset, 19);
        assert_eq!(IS_INLINE_ACCESSOR.offset, 8);
        assert_eq!(IS_NOINLINE.offset, 3);
    }

    #[test]
    fn defaults_decode_as_documented() {
        let c = ClassFlags(6);
        assert_eq!(c.visibility(), Some(Visibility::Public));
        assert_eq!(c.modality(), Some(Modality::Final));
        assert_eq!(c.kind(), Some(ClassKind::Class));
        let p = PropertyFlags(518);
        assert_eq!(p.visibility(), Some(Visibility::Public));
        assert!(p.has_getter());
        assert!(!p.is_var());
        // Visibility 7 names no entry.
        assert_eq!(ClassFlags(0b1110).visibility(), None);
    }
}
