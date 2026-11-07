//! Port of compiler/fir/fir-deserialization/src/org/jetbrains/kotlin/fir/deserialization/
//! FirConstDeserializer.kt and compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/
//! deserialization/FirJvmConstDeserializer.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; constants are `ConstValue`s.

use std::sync::Arc;

use rustc_hash::FxHashMap;

use ktrs_jvm::metadata::flags;
use ktrs_jvm::metadata::proto::{self, AnnotationValueType};
use ktrs_sema::name::Name;
use ktrs_sema::symbols::ConstValue;

use super::context::{fail, DResult, Names};

/// `FirConstDeserializer.loadConstant`.
pub(crate) trait ConstDeserializer: Sync {
    fn load_constant(
        &self,
        p: &proto::Property,
        name: Name,
        names: &Names,
        is_unsigned: bool,
    ) -> DResult<Option<ConstValue>>;
}

/// `FirConstDeserializer(BuiltInSerializerProtocol)`: the value is the `compileTimeValue`
/// extension of the property.
pub(crate) struct BuiltinConstDeserializer;

impl ConstDeserializer for BuiltinConstDeserializer {
    fn load_constant(
        &self,
        p: &proto::Property,
        _: Name,
        names: &Names,
        is_unsigned: bool,
    ) -> DResult<Option<ConstValue>> {
        if !flags::HAS_CONSTANT.get(p.flags()) {
            return Ok(None);
        }
        let Some(value) = &p.builtins_compile_time_value else {
            return Ok(None);
        };
        let int = value.int_value.unwrap_or(0);
        let kind = value.type_.unwrap_or(AnnotationValueType::Byte);
        // `buildFirConstant(protoValue, null, value.type.name, ...)`.
        Ok(match kind {
            AnnotationValueType::Byte => {
                Some(signed_or_unsigned(Raw::Byte(int as i8), is_unsigned))
            }
            AnnotationValueType::Short => {
                Some(signed_or_unsigned(Raw::Short(int as i16), is_unsigned))
            }
            AnnotationValueType::Int => Some(signed_or_unsigned(Raw::Int(int as i32), is_unsigned)),
            AnnotationValueType::Long => Some(signed_or_unsigned(Raw::Long(int), is_unsigned)),
            AnnotationValueType::Char => Some(ConstValue::Char(int as i32 as u16)),
            AnnotationValueType::Float => Some(ConstValue::Float(value.float_value.unwrap_or(0.0))),
            AnnotationValueType::Double => {
                Some(ConstValue::Double(value.double_value.unwrap_or(0.0)))
            }
            AnnotationValueType::Boolean => Some(ConstValue::Bool(int as i32 != 0)),
            AnnotationValueType::String => Some(ConstValue::String(
                names.string(value.string_value.unwrap_or(0))?.into(),
            )),
            _ => None,
        })
    }
}

/// A field `ConstantValue` attribute (what ASM hands to `visitField` as `initializer`).
#[derive(Debug, Clone)]
pub(crate) enum FieldConstant {
    Int(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    String(Box<str>),
}

/// `FirJvmConstDeserializer`: constants are read from the `ConstantValue` of the field named like
/// the property in the binary class (the facade for multifile parts, the outer class for companion
/// objects).
pub(crate) struct JvmConstDeserializer {
    /// Field name -> (descriptor, initializer).
    pub(crate) fields: Arc<FxHashMap<Name, (Box<str>, FieldConstant)>>,
}

impl ConstDeserializer for JvmConstDeserializer {
    fn load_constant(
        &self,
        p: &proto::Property,
        name: Name,
        _: &Names,
        is_unsigned: bool,
    ) -> DResult<Option<ConstValue>> {
        if !flags::HAS_CONSTANT.get(p.flags()) {
            return Ok(None);
        }
        let Some((desc, value)) = self.fields.get(&name) else {
            return Ok(None);
        };
        build_constant_from_field(desc, value, is_unsigned)
    }
}

enum Raw {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
}

fn signed_or_unsigned(raw: Raw, is_unsigned: bool) -> ConstValue {
    match (raw, is_unsigned) {
        (Raw::Byte(v), false) => ConstValue::Byte(v),
        (Raw::Byte(v), true) => ConstValue::UByte(v as u8),
        (Raw::Short(v), false) => ConstValue::Short(v),
        (Raw::Short(v), true) => ConstValue::UShort(v as u16),
        (Raw::Int(v), false) => ConstValue::Int(v),
        (Raw::Int(v), true) => ConstValue::UInt(v as u32),
        (Raw::Long(v), false) => ConstValue::Long(v),
        (Raw::Long(v), true) => ConstValue::ULong(v as u64),
    }
}

/// `buildFirConstant(null, sourceValue, desc, ...)`. A descriptor/initializer mismatch is a
/// `ClassCastException` upstream.
fn build_constant_from_field(
    desc: &str,
    value: &FieldConstant,
    is_unsigned: bool,
) -> DResult<Option<ConstValue>> {
    let mismatch = || {
        fail(format!(
            "constant {value:?} does not match field descriptor {desc}"
        ))
    };
    let int = |v: &FieldConstant| match v {
        FieldConstant::Int(i) => Some(*i as i64),
        FieldConstant::Long(l) => Some(*l),
        _ => None,
    };
    Ok(Some(match desc {
        "B" => match int(value) {
            Some(i) => signed_or_unsigned(Raw::Byte(i as i8), is_unsigned),
            None => return mismatch(),
        },
        "S" => match int(value) {
            Some(i) => signed_or_unsigned(Raw::Short(i as i16), is_unsigned),
            None => return mismatch(),
        },
        "I" => match value {
            FieldConstant::Int(i) => signed_or_unsigned(Raw::Int(*i), is_unsigned),
            _ => return mismatch(),
        },
        "J" => match value {
            FieldConstant::Long(l) => signed_or_unsigned(Raw::Long(*l), is_unsigned),
            _ => return mismatch(),
        },
        "C" => match int(value) {
            Some(i) => ConstValue::Char(i as i32 as u16),
            None => return mismatch(),
        },
        "F" => match value {
            FieldConstant::Float(f) => ConstValue::Float(*f),
            _ => return mismatch(),
        },
        "D" => match value {
            FieldConstant::Double(d) => ConstValue::Double(*d),
            _ => return mismatch(),
        },
        "Z" => match value {
            FieldConstant::Int(i) => ConstValue::Bool(*i != 0),
            _ => return mismatch(),
        },
        "Ljava/lang/String;" => match value {
            FieldConstant::String(s) => ConstValue::String(s.clone()),
            _ => return mismatch(),
        },
        _ => return Ok(None),
    }))
}
