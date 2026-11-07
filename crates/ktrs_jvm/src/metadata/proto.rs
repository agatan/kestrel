//! Port of core/metadata/src/metadata.proto, core/metadata.jvm/src/jvm_metadata.proto and
//! core/metadata/src/builtins.proto from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Messages are plain structs. Optional scalars are `Option` so presence is observable (Kotlin
//! often checks `hasX()`); accessors without the `Option` return the `.proto` default. Extension
//! fields are flattened into the extended message with a `jvm_` / `builtins_` prefix; the JVM
//! (100..104) and built-ins (150..153) ranges do not overlap, so both are always decoded.

use super::protobuf::{Message, ProtoReader, FIXED32, FIXED64, LEN, VARINT};
use crate::error::Result;

macro_rules! proto_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $value:expr),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant = $value),*
        }

        impl $name {
            pub fn from_i32(v: i32) -> Option<Self> {
                match v {
                    $($value => Some(Self::$variant),)*
                    _ => None,
                }
            }

            #[allow(dead_code)] // used only by the enums that are packed into flags
            pub(crate) const VALUE_COUNT: usize = [$($value),*].len();
        }
    };
}

/// Reads an enum field; values unknown to this schema leave the field unset (proto2 semantics).
fn read_enum<E>(
    r: &mut ProtoReader<'_>,
    from: fn(i32) -> Option<E>,
    slot: &mut Option<E>,
) -> Result<()> {
    if let Some(v) = from(r.int32()?) {
        *slot = Some(v);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// metadata.proto
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StringTable {
    pub string: Vec<String>,
}

impl Message for StringTable {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, LEN) => m.string.push(r.string()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QualifiedNameTable {
    pub qualified_name: Vec<QualifiedName>,
}

impl Message for QualifiedNameTable {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, LEN) => m.qualified_name.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

proto_enum!(QualifiedNameKind { Class = 0, Package = 1, Local = 2 });

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QualifiedName {
    pub parent_qualified_name: Option<i32>,
    pub short_name: i32,
    pub kind: Option<QualifiedNameKind>,
}

impl QualifiedName {
    pub fn parent_qualified_name(&self) -> i32 {
        self.parent_qualified_name.unwrap_or(-1)
    }
    pub fn kind(&self) -> QualifiedNameKind {
        self.kind.unwrap_or(QualifiedNameKind::Package)
    }
}

impl Message for QualifiedName {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let mut has_short_name = false;
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.parent_qualified_name = Some(r.int32()?),
                (2, VARINT) => {
                    m.short_name = r.int32()?;
                    has_short_name = true;
                }
                (3, VARINT) => read_enum(r, QualifiedNameKind::from_i32, &mut m.kind)?,
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_short_name, "QualifiedName.short_name")?;
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Annotation {
    pub id: i32,
    pub argument: Vec<AnnotationArgument>,
}

impl Message for Annotation {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let mut has_id = false;
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => {
                    m.id = r.int32()?;
                    has_id = true;
                }
                (2, LEN) => m.argument.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_id, "Annotation.id")?;
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnnotationArgument {
    pub name_id: i32,
    pub value: AnnotationValue,
}

impl Message for AnnotationArgument {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let (mut has_name, mut has_value) = (false, false);
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => {
                    m.name_id = r.int32()?;
                    has_name = true;
                }
                (2, LEN) => {
                    m.value = r.message()?;
                    has_value = true;
                }
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_name, "Annotation.Argument.name_id")?;
        r.require(has_value, "Annotation.Argument.value")?;
        Ok(m)
    }
}

proto_enum!(AnnotationValueType {
    Byte = 0,
    Char = 1,
    Short = 2,
    Int = 3,
    Long = 4,
    Float = 5,
    Double = 6,
    Boolean = 7,
    String = 8,
    Class = 9,
    Enum = 10,
    Annotation = 11,
    Array = 12,
});

/// `Annotation.Argument.Value`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnnotationValue {
    pub type_: Option<AnnotationValueType>,
    pub int_value: Option<i64>,
    pub float_value: Option<f32>,
    pub double_value: Option<f64>,
    pub string_value: Option<i32>,
    pub class_id: Option<i32>,
    pub enum_value_id: Option<i32>,
    pub annotation: Option<Box<Annotation>>,
    pub array_element: Vec<AnnotationValue>,
    pub array_dimension_count: Option<i32>,
    /// isUnsigned
    pub flags: Option<i32>,
}

impl AnnotationValue {
    pub fn array_dimension_count(&self) -> i32 {
        self.array_dimension_count.unwrap_or(0)
    }
    pub fn flags(&self) -> i32 {
        self.flags.unwrap_or(0)
    }
}

impl Message for AnnotationValue {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => read_enum(r, AnnotationValueType::from_i32, &mut m.type_)?,
                (2, VARINT) => m.int_value = Some(r.sint64()?),
                (3, FIXED32) => m.float_value = Some(r.float()?),
                (4, FIXED64) => m.double_value = Some(r.double()?),
                (5, VARINT) => m.string_value = Some(r.int32()?),
                (6, VARINT) => m.class_id = Some(r.int32()?),
                (7, VARINT) => m.enum_value_id = Some(r.int32()?),
                (8, LEN) => m.annotation = Some(Box::new(r.message()?)),
                (9, LEN) => m.array_element.push(r.message()?),
                (10, VARINT) => m.flags = Some(r.int32()?),
                (11, VARINT) => m.array_dimension_count = Some(r.int32()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Type {
    pub argument: Vec<TypeArgument>,
    pub nullable: Option<bool>,
    pub flexible_type_capabilities_id: Option<i32>,
    pub flexible_upper_bound: Option<Box<Type>>,
    pub flexible_upper_bound_id: Option<i32>,
    pub class_name: Option<i32>,
    pub type_parameter: Option<i32>,
    pub type_parameter_name: Option<i32>,
    pub type_alias_name: Option<i32>,
    pub outer_type: Option<Box<Type>>,
    pub outer_type_id: Option<i32>,
    pub abbreviated_type: Option<Box<Type>>,
    pub abbreviated_type_id: Option<i32>,
    pub rich_error: Vec<Type>,
    pub rich_error_id: Vec<i32>,
    pub union_type_annotation: Vec<Annotation>,
    /// suspend, definitelyNonNull
    pub flags: Option<i32>,
    pub annotation: Vec<Annotation>,
    /// jvm_metadata.proto `is_raw` (101).
    pub jvm_is_raw: Option<bool>,
    /// builtins.proto `type_annotation` (150).
    pub builtins_type_annotation: Vec<Annotation>,
}

impl Type {
    pub fn nullable(&self) -> bool {
        self.nullable.unwrap_or(false)
    }
    pub fn flags(&self) -> i32 {
        self.flags.unwrap_or(0)
    }
}

impl Message for Type {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.flags = Some(r.int32()?),
                (2, LEN) => m.argument.push(r.message()?),
                (3, VARINT) => m.nullable = Some(r.bool()?),
                (4, VARINT) => m.flexible_type_capabilities_id = Some(r.int32()?),
                (5, LEN) => m.flexible_upper_bound = Some(Box::new(r.message()?)),
                (6, VARINT) => m.class_name = Some(r.int32()?),
                (7, VARINT) => m.type_parameter = Some(r.int32()?),
                (8, VARINT) => m.flexible_upper_bound_id = Some(r.int32()?),
                (9, VARINT) => m.type_parameter_name = Some(r.int32()?),
                (10, LEN) => m.outer_type = Some(Box::new(r.message()?)),
                (11, VARINT) => m.outer_type_id = Some(r.int32()?),
                (12, VARINT) => m.type_alias_name = Some(r.int32()?),
                (13, LEN) => m.abbreviated_type = Some(Box::new(r.message()?)),
                (14, VARINT) => m.abbreviated_type_id = Some(r.int32()?),
                (15, LEN) => m.rich_error.push(r.message()?),
                (16, VARINT | LEN) => r.repeated_int32(wt, &mut m.rich_error_id)?,
                (17, LEN) => m.union_type_annotation.push(r.message()?),
                (100, LEN) => m.annotation.push(r.message()?),
                (101, VARINT) => m.jvm_is_raw = Some(r.bool()?),
                (150, LEN) => m.builtins_type_annotation.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

proto_enum!(Projection { In = 0, Out = 1, Inv = 2, Star = 3 });

/// `Type.Argument`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeArgument {
    pub projection: Option<Projection>,
    pub type_: Option<Box<Type>>,
    pub type_id: Option<i32>,
}

impl TypeArgument {
    pub fn projection(&self) -> Projection {
        self.projection.unwrap_or(Projection::Inv)
    }
}

impl Message for TypeArgument {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => read_enum(r, Projection::from_i32, &mut m.projection)?,
                (2, LEN) => m.type_ = Some(Box::new(r.message()?)),
                (3, VARINT) => m.type_id = Some(r.int32()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

proto_enum!(Variance { In = 0, Out = 1, Inv = 2 });

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeParameter {
    pub id: i32,
    pub name: i32,
    pub reified: Option<bool>,
    pub variance: Option<Variance>,
    pub upper_bound: Vec<Type>,
    pub upper_bound_id: Vec<i32>,
    pub annotation: Vec<Annotation>,
    /// builtins.proto `type_parameter_annotation` (150).
    pub builtins_type_parameter_annotation: Vec<Annotation>,
}

impl TypeParameter {
    pub fn reified(&self) -> bool {
        self.reified.unwrap_or(false)
    }
    pub fn variance(&self) -> Variance {
        self.variance.unwrap_or(Variance::Inv)
    }
}

impl Message for TypeParameter {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let (mut has_id, mut has_name) = (false, false);
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => {
                    m.id = r.int32()?;
                    has_id = true;
                }
                (2, VARINT) => {
                    m.name = r.int32()?;
                    has_name = true;
                }
                (3, VARINT) => m.reified = Some(r.bool()?),
                (4, VARINT) => read_enum(r, Variance::from_i32, &mut m.variance)?,
                (5, LEN) => m.upper_bound.push(r.message()?),
                (6, VARINT | LEN) => r.repeated_int32(wt, &mut m.upper_bound_id)?,
                (100, LEN) => m.annotation.push(r.message()?),
                (150, LEN) => m.builtins_type_parameter_annotation.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_id, "TypeParameter.id")?;
        r.require(has_name, "TypeParameter.name")?;
        Ok(m)
    }
}

proto_enum!(ClassKind {
    Class = 0,
    Interface = 1,
    EnumClass = 2,
    EnumEntry = 3,
    AnnotationClass = 4,
    Object = 5,
    CompanionObject = 6,
});

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Class {
    /// See [`super::flags::ClassFlags`].
    pub flags: Option<i32>,
    pub fq_name: i32,
    pub companion_object_name: Option<i32>,
    pub type_parameter: Vec<TypeParameter>,
    pub supertype: Vec<Type>,
    pub supertype_id: Vec<i32>,
    pub nested_class_name: Vec<i32>,
    pub context_receiver_type: Vec<Type>,
    pub context_receiver_type_id: Vec<i32>,
    pub constructor: Vec<Constructor>,
    pub function: Vec<Function>,
    pub property: Vec<Property>,
    pub type_alias: Vec<TypeAlias>,
    pub enum_entry: Vec<EnumEntry>,
    pub sealed_subclass_fq_name: Vec<i32>,
    pub inline_class_underlying_property_name: Option<i32>,
    pub inline_class_underlying_type: Option<Type>,
    pub inline_class_underlying_type_id: Option<i32>,
    pub annotation: Vec<Annotation>,
    pub type_table: Option<TypeTable>,
    pub version_requirement: Vec<i32>,
    pub version_requirement_table: Option<VersionRequirementTable>,
    pub compiler_plugin_data: Vec<CompilerPluginData>,
    /// jvm `class_module_name` (101); absent means `"main"`.
    pub jvm_class_module_name: Option<i32>,
    /// jvm `class_local_variable` (102).
    pub jvm_class_local_variable: Vec<Property>,
    /// jvm `anonymous_object_origin_name` (103).
    pub jvm_anonymous_object_origin_name: Option<i32>,
    /// jvm `jvm_class_flags` (104), see [`super::flags::JvmClassFlags`].
    pub jvm_class_flags: Option<i32>,
    /// builtins `class_annotation` (150).
    pub builtins_class_annotation: Vec<Annotation>,
}

impl Class {
    pub fn flags(&self) -> i32 {
        self.flags.unwrap_or(6)
    }
    pub fn jvm_class_flags(&self) -> i32 {
        self.jvm_class_flags.unwrap_or(0)
    }
}

impl Message for Class {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let mut has_fq_name = false;
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.flags = Some(r.int32()?),
                (2, VARINT | LEN) => r.repeated_int32(wt, &mut m.supertype_id)?,
                (3, VARINT) => {
                    m.fq_name = r.int32()?;
                    has_fq_name = true;
                }
                (4, VARINT) => m.companion_object_name = Some(r.int32()?),
                (5, LEN) => m.type_parameter.push(r.message()?),
                (6, LEN) => m.supertype.push(r.message()?),
                (7, VARINT | LEN) => r.repeated_int32(wt, &mut m.nested_class_name)?,
                (8, LEN) => m.constructor.push(r.message()?),
                (9, LEN) => m.function.push(r.message()?),
                (10, LEN) => m.property.push(r.message()?),
                (11, LEN) => m.type_alias.push(r.message()?),
                (13, LEN) => m.enum_entry.push(r.message()?),
                (16, VARINT | LEN) => r.repeated_int32(wt, &mut m.sealed_subclass_fq_name)?,
                (17, VARINT) => m.inline_class_underlying_property_name = Some(r.int32()?),
                (18, LEN) => m.inline_class_underlying_type = Some(r.message()?),
                (19, VARINT) => m.inline_class_underlying_type_id = Some(r.int32()?),
                (20, LEN) => m.context_receiver_type.push(r.message()?),
                (21, VARINT | LEN) => r.repeated_int32(wt, &mut m.context_receiver_type_id)?,
                (25, LEN) => m.annotation.push(r.message()?),
                (30, LEN) => m.type_table = Some(r.message()?),
                (31, VARINT | LEN) => r.repeated_int32(wt, &mut m.version_requirement)?,
                (32, LEN) => m.version_requirement_table = Some(r.message()?),
                (33, LEN) => m.compiler_plugin_data.push(r.message()?),
                (101, VARINT) => m.jvm_class_module_name = Some(r.int32()?),
                (102, LEN) => m.jvm_class_local_variable.push(r.message()?),
                (103, VARINT) => m.jvm_anonymous_object_origin_name = Some(r.int32()?),
                (104, VARINT) => m.jvm_class_flags = Some(r.int32()?),
                (150, LEN) => m.builtins_class_annotation.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_fq_name, "Class.fq_name")?;
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Package {
    pub function: Vec<Function>,
    pub property: Vec<Property>,
    pub type_alias: Vec<TypeAlias>,
    pub type_table: Option<TypeTable>,
    pub version_requirement_table: Option<VersionRequirementTable>,
    /// jvm `package_module_name` (101).
    pub jvm_package_module_name: Option<i32>,
    /// jvm `package_local_variable` (102).
    pub jvm_package_local_variable: Vec<Property>,
    /// builtins `package_fq_name` (151).
    pub builtins_package_fq_name: Option<i32>,
}

impl Message for Package {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (3, LEN) => m.function.push(r.message()?),
                (4, LEN) => m.property.push(r.message()?),
                (5, LEN) => m.type_alias.push(r.message()?),
                (30, LEN) => m.type_table = Some(r.message()?),
                (32, LEN) => m.version_requirement_table = Some(r.message()?),
                (101, VARINT) => m.jvm_package_module_name = Some(r.int32()?),
                (102, LEN) => m.jvm_package_local_variable.push(r.message()?),
                (151, VARINT) => m.builtins_package_fq_name = Some(r.int32()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeTable {
    pub type_: Vec<Type>,
    pub first_nullable: Option<i32>,
}

impl TypeTable {
    pub fn first_nullable(&self) -> i32 {
        self.first_nullable.unwrap_or(-1)
    }
}

impl Message for TypeTable {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, LEN) => m.type_.push(r.message()?),
                (2, VARINT) => m.first_nullable = Some(r.int32()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Constructor {
    /// See [`super::flags::ConstructorFlags`].
    pub flags: Option<i32>,
    pub value_parameter: Vec<ValueParameter>,
    pub version_requirement: Vec<i32>,
    pub compiler_plugin_data: Vec<CompilerPluginData>,
    pub annotation: Vec<Annotation>,
    /// jvm `constructor_signature` (100).
    pub jvm_constructor_signature: Option<JvmMethodSignature>,
    /// builtins `constructor_annotation` (150).
    pub builtins_constructor_annotation: Vec<Annotation>,
}

impl Constructor {
    pub fn flags(&self) -> i32 {
        self.flags.unwrap_or(6)
    }
}

impl Message for Constructor {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.flags = Some(r.int32()?),
                (2, LEN) => m.value_parameter.push(r.message()?),
                (3, LEN) => m.annotation.push(r.message()?),
                (31, VARINT | LEN) => r.repeated_int32(wt, &mut m.version_requirement)?,
                (32, LEN) => m.compiler_plugin_data.push(r.message()?),
                (100, LEN) => m.jvm_constructor_signature = Some(r.message()?),
                (150, LEN) => m.builtins_constructor_annotation.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

/// Converts pre-1.1 `old_flags` to the current layout (`MemberDeserializer.loadOldFlags`).
fn load_old_flags(old_flags: i32) -> i32 {
    let low_six_bits = old_flags & 0x3f;
    let rest = (old_flags >> 8) << 6;
    low_six_bits + rest
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Function {
    /// See [`super::flags::FunctionFlags`]; prefer [`Function::effective_flags`].
    pub flags: Option<i32>,
    pub old_flags: Option<i32>,
    pub name: i32,
    pub return_type: Option<Type>,
    pub return_type_id: Option<i32>,
    pub type_parameter: Vec<TypeParameter>,
    pub receiver_type: Option<Type>,
    pub receiver_type_id: Option<i32>,
    pub companion_extension_receiver_type: Option<Type>,
    pub companion_extension_receiver_type_id: Option<i32>,
    pub context_receiver_type: Vec<Type>,
    pub context_receiver_type_id: Vec<i32>,
    pub context_parameter: Vec<ValueParameter>,
    pub value_parameter: Vec<ValueParameter>,
    pub type_table: Option<TypeTable>,
    pub version_requirement: Vec<i32>,
    pub contract: Option<Contract>,
    pub compiler_plugin_data: Vec<CompilerPluginData>,
    pub annotation: Vec<Annotation>,
    pub extension_receiver_annotation: Vec<Annotation>,
    /// jvm `method_signature` (100).
    pub jvm_method_signature: Option<JvmMethodSignature>,
    /// jvm `lambda_class_origin_name` (101).
    pub jvm_lambda_class_origin_name: Option<i32>,
    /// builtins `function_annotation` (150).
    pub builtins_function_annotation: Vec<Annotation>,
}

impl Function {
    pub fn flags(&self) -> i32 {
        self.flags.unwrap_or(6)
    }
    pub fn old_flags(&self) -> i32 {
        self.old_flags.unwrap_or(6)
    }
    /// `flags` if present, else converted `old_flags` (`MemberDeserializer.loadFunction`).
    pub fn effective_flags(&self) -> i32 {
        self.flags
            .unwrap_or_else(|| load_old_flags(self.old_flags()))
    }
}

impl Message for Function {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let mut has_name = false;
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.old_flags = Some(r.int32()?),
                (2, VARINT) => {
                    m.name = r.int32()?;
                    has_name = true;
                }
                (3, LEN) => m.return_type = Some(r.message()?),
                (4, LEN) => m.type_parameter.push(r.message()?),
                (5, LEN) => m.receiver_type = Some(r.message()?),
                (6, LEN) => m.value_parameter.push(r.message()?),
                (7, VARINT) => m.return_type_id = Some(r.int32()?),
                (8, VARINT) => m.receiver_type_id = Some(r.int32()?),
                (9, VARINT) => m.flags = Some(r.int32()?),
                (10, LEN) => m.context_receiver_type.push(r.message()?),
                (11, VARINT | LEN) => r.repeated_int32(wt, &mut m.context_receiver_type_id)?,
                (12, LEN) => m.annotation.push(r.message()?),
                (13, LEN) => m.context_parameter.push(r.message()?),
                (14, LEN) => m.companion_extension_receiver_type = Some(r.message()?),
                (15, VARINT) => m.companion_extension_receiver_type_id = Some(r.int32()?),
                (30, LEN) => m.type_table = Some(r.message()?),
                (31, VARINT | LEN) => r.repeated_int32(wt, &mut m.version_requirement)?,
                (32, LEN) => m.contract = Some(r.message()?),
                (33, LEN) => m.compiler_plugin_data.push(r.message()?),
                (34, LEN) => m.extension_receiver_annotation.push(r.message()?),
                (100, LEN) => m.jvm_method_signature = Some(r.message()?),
                (101, VARINT) => m.jvm_lambda_class_origin_name = Some(r.int32()?),
                (150, LEN) => m.builtins_function_annotation.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_name, "Function.name")?;
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Property {
    /// See [`super::flags::PropertyFlags`]; prefer [`Property::effective_flags`].
    pub flags: Option<i32>,
    pub old_flags: Option<i32>,
    pub name: i32,
    pub return_type: Option<Type>,
    pub return_type_id: Option<i32>,
    pub type_parameter: Vec<TypeParameter>,
    pub receiver_type: Option<Type>,
    pub receiver_type_id: Option<i32>,
    pub companion_extension_receiver_type: Option<Type>,
    pub companion_extension_receiver_type_id: Option<i32>,
    pub context_receiver_type: Vec<Type>,
    pub context_receiver_type_id: Vec<i32>,
    pub context_parameter: Vec<ValueParameter>,
    pub setter_value_parameter: Option<ValueParameter>,
    /// See [`super::flags::AccessorFlags`]; prefer [`Property::effective_getter_flags`].
    pub getter_flags: Option<i32>,
    pub setter_flags: Option<i32>,
    pub version_requirement: Vec<i32>,
    pub compiler_plugin_data: Vec<CompilerPluginData>,
    pub annotation: Vec<Annotation>,
    pub getter_annotation: Vec<Annotation>,
    pub setter_annotation: Vec<Annotation>,
    pub extension_receiver_annotation: Vec<Annotation>,
    pub backing_field_annotation: Vec<Annotation>,
    pub delegate_field_annotation: Vec<Annotation>,
    pub getter_contract: Option<Contract>,
    pub setter_contract: Option<Contract>,
    /// jvm `property_signature` (100).
    pub jvm_property_signature: Option<JvmPropertySignature>,
    /// jvm `flags` (101), see [`super::flags::JvmPropertyFlags`].
    pub jvm_flags: Option<i32>,
    /// builtins `property_annotation` (150).
    pub builtins_property_annotation: Vec<Annotation>,
    /// builtins `compile_time_value` (151).
    pub builtins_compile_time_value: Option<AnnotationValue>,
    /// builtins `property_getter_annotation` (152).
    pub builtins_property_getter_annotation: Vec<Annotation>,
    /// builtins `property_setter_annotation` (153).
    pub builtins_property_setter_annotation: Vec<Annotation>,
}

impl Property {
    pub fn flags(&self) -> i32 {
        self.flags.unwrap_or(518)
    }
    pub fn old_flags(&self) -> i32 {
        self.old_flags.unwrap_or(2054)
    }
    pub fn jvm_flags(&self) -> i32 {
        self.jvm_flags.unwrap_or(0)
    }
    /// `flags` if present, else converted `old_flags` (`MemberDeserializer.loadProperty`).
    pub fn effective_flags(&self) -> i32 {
        self.flags
            .unwrap_or_else(|| load_old_flags(self.old_flags()))
    }
    /// Accessor flags when `getter_flags`/`setter_flags` are absent: annotations, visibility and
    /// modality copied from the property, everything else false (see metadata.proto).
    pub fn default_accessor_flags(&self) -> i32 {
        use super::flags::{HAS_ANNOTATIONS, MODALITY, VISIBILITY};
        let flags = self.effective_flags();
        HAS_ANNOTATIONS.raw(flags) | VISIBILITY.raw(flags) | MODALITY.raw(flags)
    }
    pub fn effective_getter_flags(&self) -> i32 {
        self.getter_flags
            .unwrap_or_else(|| self.default_accessor_flags())
    }
    pub fn effective_setter_flags(&self) -> i32 {
        self.setter_flags
            .unwrap_or_else(|| self.default_accessor_flags())
    }
}

impl Message for Property {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let mut has_name = false;
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.old_flags = Some(r.int32()?),
                (2, VARINT) => {
                    m.name = r.int32()?;
                    has_name = true;
                }
                (3, LEN) => m.return_type = Some(r.message()?),
                (4, LEN) => m.type_parameter.push(r.message()?),
                (5, LEN) => m.receiver_type = Some(r.message()?),
                (6, LEN) => m.setter_value_parameter = Some(r.message()?),
                (7, VARINT) => m.getter_flags = Some(r.int32()?),
                (8, VARINT) => m.setter_flags = Some(r.int32()?),
                (9, VARINT) => m.return_type_id = Some(r.int32()?),
                (10, VARINT) => m.receiver_type_id = Some(r.int32()?),
                (11, VARINT) => m.flags = Some(r.int32()?),
                (12, LEN) => m.context_receiver_type.push(r.message()?),
                (13, VARINT | LEN) => r.repeated_int32(wt, &mut m.context_receiver_type_id)?,
                (14, LEN) => m.annotation.push(r.message()?),
                (15, LEN) => m.getter_annotation.push(r.message()?),
                (16, LEN) => m.setter_annotation.push(r.message()?),
                (17, LEN) => m.context_parameter.push(r.message()?),
                (18, LEN) => m.companion_extension_receiver_type = Some(r.message()?),
                (19, VARINT) => m.companion_extension_receiver_type_id = Some(r.int32()?),
                (31, VARINT | LEN) => r.repeated_int32(wt, &mut m.version_requirement)?,
                (32, LEN) => m.compiler_plugin_data.push(r.message()?),
                (33, LEN) => m.extension_receiver_annotation.push(r.message()?),
                (34, LEN) => m.backing_field_annotation.push(r.message()?),
                (35, LEN) => m.delegate_field_annotation.push(r.message()?),
                (40, LEN) => m.getter_contract = Some(r.message()?),
                (41, LEN) => m.setter_contract = Some(r.message()?),
                (100, LEN) => m.jvm_property_signature = Some(r.message()?),
                (101, VARINT) => m.jvm_flags = Some(r.int32()?),
                (150, LEN) => m.builtins_property_annotation.push(r.message()?),
                (151, LEN) => m.builtins_compile_time_value = Some(r.message()?),
                (152, LEN) => m.builtins_property_getter_annotation.push(r.message()?),
                (153, LEN) => m.builtins_property_setter_annotation.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_name, "Property.name")?;
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ValueParameter {
    /// See [`super::flags::ValueParameterFlags`].
    pub flags: Option<i32>,
    pub name: i32,
    pub type_: Option<Type>,
    pub type_id: Option<i32>,
    pub vararg_element_type: Option<Type>,
    pub vararg_element_type_id: Option<i32>,
    pub annotation: Vec<Annotation>,
    pub annotation_parameter_default_value: Option<AnnotationValue>,
    pub equality_bound_type: Option<Type>,
    pub equality_bound_type_id: Option<i32>,
    /// builtins `parameter_annotation` (150).
    pub builtins_parameter_annotation: Vec<Annotation>,
}

impl ValueParameter {
    pub fn flags(&self) -> i32 {
        self.flags.unwrap_or(0)
    }
}

impl Message for ValueParameter {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let mut has_name = false;
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.flags = Some(r.int32()?),
                (2, VARINT) => {
                    m.name = r.int32()?;
                    has_name = true;
                }
                (3, LEN) => m.type_ = Some(r.message()?),
                (4, LEN) => m.vararg_element_type = Some(r.message()?),
                (5, VARINT) => m.type_id = Some(r.int32()?),
                (6, VARINT) => m.vararg_element_type_id = Some(r.int32()?),
                (7, LEN) => m.annotation.push(r.message()?),
                (8, LEN) => m.annotation_parameter_default_value = Some(r.message()?),
                (9, LEN) => m.equality_bound_type = Some(r.message()?),
                (10, VARINT) => m.equality_bound_type_id = Some(r.int32()?),
                (150, LEN) => m.builtins_parameter_annotation.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_name, "ValueParameter.name")?;
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeAlias {
    /// See [`super::flags::TypeAliasFlags`].
    pub flags: Option<i32>,
    pub name: i32,
    pub type_parameter: Vec<TypeParameter>,
    pub underlying_type: Option<Type>,
    pub underlying_type_id: Option<i32>,
    pub expanded_type: Option<Type>,
    pub expanded_type_id: Option<i32>,
    pub annotation: Vec<Annotation>,
    pub version_requirement: Vec<i32>,
    pub compiler_plugin_data: Vec<CompilerPluginData>,
}

impl TypeAlias {
    pub fn flags(&self) -> i32 {
        self.flags.unwrap_or(6)
    }
}

impl Message for TypeAlias {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let mut has_name = false;
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.flags = Some(r.int32()?),
                (2, VARINT) => {
                    m.name = r.int32()?;
                    has_name = true;
                }
                (3, LEN) => m.type_parameter.push(r.message()?),
                (4, LEN) => m.underlying_type = Some(r.message()?),
                (5, VARINT) => m.underlying_type_id = Some(r.int32()?),
                (6, LEN) => m.expanded_type = Some(r.message()?),
                (7, VARINT) => m.expanded_type_id = Some(r.int32()?),
                (8, LEN) => m.annotation.push(r.message()?),
                (31, VARINT | LEN) => r.repeated_int32(wt, &mut m.version_requirement)?,
                (32, LEN) => m.compiler_plugin_data.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_name, "TypeAlias.name")?;
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnumEntry {
    pub name: Option<i32>,
    pub annotation: Vec<Annotation>,
    /// builtins `enum_entry_annotation` (150).
    pub builtins_enum_entry_annotation: Vec<Annotation>,
}

impl Message for EnumEntry {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.name = Some(r.int32()?),
                (2, LEN) => m.annotation.push(r.message()?),
                (150, LEN) => m.builtins_enum_entry_annotation.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

proto_enum!(Modality { Final = 0, Open = 1, Abstract = 2, Sealed = 3 });
proto_enum!(Visibility {
    Internal = 0,
    Private = 1,
    Protected = 2,
    Public = 3,
    PrivateToThis = 4,
    Local = 5,
});
proto_enum!(MemberKind {
    Declaration = 0,
    FakeOverride = 1,
    Delegation = 2,
    Synthesized = 3,
});
proto_enum!(ReturnValueStatus {
    Unspecified = 0,
    MustUse = 1,
    ExplicitlyIgnorable = 2,
});

proto_enum!(VersionRequirementLevel { Warning = 0, Error = 1, Hidden = 2 });
proto_enum!(VersionKind {
    LanguageVersion = 0,
    CompilerVersion = 1,
    ApiVersion = 2,
});

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VersionRequirement {
    pub version: Option<i32>,
    pub version_full: Option<i32>,
    pub level: Option<VersionRequirementLevel>,
    pub error_code: Option<i32>,
    pub message: Option<i32>,
    pub version_kind: Option<VersionKind>,
}

impl VersionRequirement {
    pub fn level(&self) -> VersionRequirementLevel {
        self.level.unwrap_or(VersionRequirementLevel::Error)
    }
    pub fn version_kind(&self) -> VersionKind {
        self.version_kind.unwrap_or(VersionKind::LanguageVersion)
    }
}

impl Message for VersionRequirement {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.version = Some(r.int32()?),
                (2, VARINT) => m.version_full = Some(r.int32()?),
                (3, VARINT) => read_enum(r, VersionRequirementLevel::from_i32, &mut m.level)?,
                (4, VARINT) => m.error_code = Some(r.int32()?),
                (5, VARINT) => m.message = Some(r.int32()?),
                (6, VARINT) => read_enum(r, VersionKind::from_i32, &mut m.version_kind)?,
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VersionRequirementTable {
    pub requirement: Vec<VersionRequirement>,
}

impl Message for VersionRequirementTable {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, LEN) => m.requirement.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackageFragment {
    pub strings: Option<StringTable>,
    pub qualified_names: Option<QualifiedNameTable>,
    pub package: Option<Package>,
    pub class: Vec<Class>,
    pub file_annotation: Vec<Annotation>,
}

impl Message for PackageFragment {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, LEN) => m.strings = Some(r.message()?),
                (2, LEN) => m.qualified_names = Some(r.message()?),
                (3, LEN) => m.package = Some(r.message()?),
                (4, LEN) => m.class.push(r.message()?),
                (5, LEN) => m.file_annotation.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contract {
    pub effect: Vec<Effect>,
}

impl Message for Contract {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, LEN) => m.effect.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

proto_enum!(EffectType {
    ReturnsConstant = 0,
    Calls = 1,
    ReturnsNotNull = 2,
    ReturnsResultOf = 3,
    ReturnsParameter = 4,
});
proto_enum!(InvocationKind {
    AtMostOnce = 0,
    ExactlyOnce = 1,
    AtLeastOnce = 2,
});
proto_enum!(EffectConditionKind {
    ConclusionCondition = 0,
    ReturnsCondition = 1,
    HoldsinCondition = 2,
});

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effect {
    pub effect_type: Option<EffectType>,
    pub effect_constructor_argument: Vec<Expression>,
    pub conclusion_of_conditional_effect: Option<Expression>,
    pub kind: Option<InvocationKind>,
    pub condition_kind: Option<EffectConditionKind>,
}

impl Effect {
    pub fn condition_kind(&self) -> EffectConditionKind {
        self.condition_kind
            .unwrap_or(EffectConditionKind::ConclusionCondition)
    }
}

impl Message for Effect {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => read_enum(r, EffectType::from_i32, &mut m.effect_type)?,
                (2, LEN) => m.effect_constructor_argument.push(r.message()?),
                (3, LEN) => m.conclusion_of_conditional_effect = Some(r.message()?),
                (4, VARINT) => read_enum(r, InvocationKind::from_i32, &mut m.kind)?,
                (5, VARINT) => read_enum(r, EffectConditionKind::from_i32, &mut m.condition_kind)?,
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

proto_enum!(ExpressionConstantValue { True = 0, False = 1, Null = 2 });

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Expression {
    /// See [`super::flags::ExpressionFlags`].
    pub flags: Option<i32>,
    pub value_parameter_reference: Option<i32>,
    pub constant_value: Option<ExpressionConstantValue>,
    pub is_instance_type: Option<Type>,
    pub is_instance_type_id: Option<i32>,
    pub and_argument: Vec<Expression>,
    pub or_argument: Vec<Expression>,
}

impl Expression {
    pub fn flags(&self) -> i32 {
        self.flags.unwrap_or(0)
    }
}

impl Message for Expression {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.flags = Some(r.int32()?),
                (2, VARINT) => m.value_parameter_reference = Some(r.int32()?),
                (3, VARINT) => {
                    read_enum(r, ExpressionConstantValue::from_i32, &mut m.constant_value)?
                }
                (4, LEN) => m.is_instance_type = Some(r.message()?),
                (5, VARINT) => m.is_instance_type_id = Some(r.int32()?),
                (6, LEN) => m.and_argument.push(r.message()?),
                (7, LEN) => m.or_argument.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompilerPluginData {
    pub plugin_id: i32,
    pub data: Vec<u8>,
}

impl Message for CompilerPluginData {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let (mut has_id, mut has_data) = (false, false);
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => {
                    m.plugin_id = r.int32()?;
                    has_id = true;
                }
                (2, LEN) => {
                    m.data = r.bytes()?.to_vec();
                    has_data = true;
                }
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_id, "CompilerPluginData.plugin_id")?;
        r.require(has_data, "CompilerPluginData.data")?;
        Ok(m)
    }
}

// ---------------------------------------------------------------------------------------------
// jvm_metadata.proto
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StringTableTypes {
    pub record: Vec<StringTableRecord>,
    /// Indices of strings which are names of local classes or anonymous objects.
    pub local_name: Vec<i32>,
}

impl Message for StringTableTypes {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, LEN) => m.record.push(r.message()?),
                (5, VARINT | LEN) => r.repeated_int32(wt, &mut m.local_name)?,
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

proto_enum!(StringTableOperation {
    None = 0,
    InternalToClassId = 1,
    DescToClassId = 2,
});

/// `StringTableTypes.Record`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StringTableRecord {
    pub range: Option<i32>,
    pub predefined_index: Option<i32>,
    pub string: Option<String>,
    pub operation: Option<StringTableOperation>,
    pub substring_index: Vec<i32>,
    pub replace_char: Vec<i32>,
}

impl StringTableRecord {
    pub fn range(&self) -> i32 {
        self.range.unwrap_or(1)
    }
    pub fn operation(&self) -> StringTableOperation {
        self.operation.unwrap_or(StringTableOperation::None)
    }
}

impl Message for StringTableRecord {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.range = Some(r.int32()?),
                (2, VARINT) => m.predefined_index = Some(r.int32()?),
                (3, VARINT) => read_enum(r, StringTableOperation::from_i32, &mut m.operation)?,
                (4, VARINT | LEN) => r.repeated_int32(wt, &mut m.substring_index)?,
                (5, VARINT | LEN) => r.repeated_int32(wt, &mut m.replace_char)?,
                (6, LEN) => m.string = Some(r.string()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JvmMethodSignature {
    pub name: Option<i32>,
    /// JVM descriptor, e.g. `(Ljava/util/List;)[Ljava/lang/Object;`.
    pub desc: Option<i32>,
}

impl Message for JvmMethodSignature {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.name = Some(r.int32()?),
                (2, VARINT) => m.desc = Some(r.int32()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JvmFieldSignature {
    pub name: Option<i32>,
    pub desc: Option<i32>,
}

impl Message for JvmFieldSignature {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, VARINT) => m.name = Some(r.int32()?),
                (2, VARINT) => m.desc = Some(r.int32()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct JvmPropertySignature {
    pub field: Option<JvmFieldSignature>,
    /// Annotations on properties are written on a synthetic method with this signature.
    pub synthetic_method: Option<JvmMethodSignature>,
    pub getter: Option<JvmMethodSignature>,
    pub setter: Option<JvmMethodSignature>,
    pub delegate_method: Option<JvmMethodSignature>,
}

impl Message for JvmPropertySignature {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, LEN) => m.field = Some(r.message()?),
                (2, LEN) => m.synthetic_method = Some(r.message()?),
                (3, LEN) => m.getter = Some(r.message()?),
                (4, LEN) => m.setter = Some(r.message()?),
                (5, LEN) => m.delegate_method = Some(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_proto() {
        assert_eq!(Class::default().flags(), 6);
        assert_eq!(Constructor::default().flags(), 6);
        assert_eq!(Function::default().flags(), 6);
        assert_eq!(Function::default().old_flags(), 6);
        assert_eq!(Property::default().flags(), 518);
        assert_eq!(Property::default().old_flags(), 2054);
        assert_eq!(TypeAlias::default().flags(), 6);
        assert_eq!(ValueParameter::default().flags(), 0);
        assert_eq!(TypeParameter::default().variance(), Variance::Inv);
        assert_eq!(TypeArgument::default().projection(), Projection::Inv);
        assert_eq!(QualifiedName::default().parent_qualified_name(), -1);
        assert_eq!(QualifiedName::default().kind(), QualifiedNameKind::Package);
        assert_eq!(TypeTable::default().first_nullable(), -1);
        assert_eq!(
            VersionRequirement::default().level(),
            VersionRequirementLevel::Error
        );
        assert_eq!(StringTableRecord::default().range(), 1);
        assert_eq!(
            StringTableRecord::default().operation(),
            StringTableOperation::None
        );
    }

    #[test]
    fn old_flags_conversion() {
        // Property old_flags default 2054 converts to the new default 518.
        assert_eq!(load_old_flags(2054), 518);
        assert_eq!(load_old_flags(6), 6);
    }

    #[test]
    fn decodes_and_validates_required() {
        // Function { name = 5 (field 2), flags = 70 (field 9), value_parameter { name = 1 } (field 6) }
        let bytes = [0x10, 0x05, 0x48, 0x46, 0x32, 0x02, 0x10, 0x01];
        let f = Function::parse_from(&bytes).unwrap();
        assert_eq!(f.name, 5);
        assert_eq!(f.flags(), 70);
        assert_eq!(f.value_parameter[0].name, 1);
        // Missing required name.
        assert!(Function::parse_from(&[0x48, 0x46]).is_err());
        // Unknown enum value leaves the field unset; wrong wire type is skipped.
        let tp = TypeParameter::parse_from(&[0x08, 0x00, 0x10, 0x01, 0x20, 0x09, 0x1D, 0, 0, 0, 0])
            .unwrap();
        assert_eq!(tp.variance, None);
        assert_eq!(tp.reified, None);
    }

    #[test]
    fn deep_nesting_is_rejected() {
        // Type { outer_type { outer_type { ... } } } 200 levels deep.
        let mut bytes: Vec<u8> = Vec::new();
        for _ in 0..200 {
            let mut outer = vec![0x52];
            let mut len = bytes.len();
            loop {
                let b = (len & 0x7F) as u8;
                len >>= 7;
                if len == 0 {
                    outer.push(b);
                    break;
                }
                outer.push(b | 0x80);
            }
            outer.extend_from_slice(&bytes);
            bytes = outer;
        }
        assert!(Type::parse_from(&bytes).is_err());
    }
}
