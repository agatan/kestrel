//! Port of compiler/fir/fir-deserialization/src/org/jetbrains/kotlin/fir/deserialization/
//! {AnnotationDeserializer.kt, AnnotationDeserializationUtil.kt, AnnotationDeserializerWithProtocol.kt,
//! FirBuiltinAnnotationDeserializer.kt} from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; annotations are produced as `AnnotationValue`/`ConstValue` (the use-site target is
//! implied by the symbol that carries them: property, getter, setter, backing field).

use smallvec::SmallVec;

use ktrs_jvm::metadata::flags::AnnotationValueFlags;
use ktrs_jvm::metadata::proto::{self, AnnotationValueType};
use ktrs_jvm::metadata::TypeTable;
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{AnnotationValue, ConstValue};
use ktrs_sema::types::TypeId;

use super::context::{DResult, Names};

/// `AnnotationDeserializer.CallableKind`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CallableKind {
    PropertyGetter,
    PropertySetter,
    Others,
}

/// The `MessageLite callableProto` argument of upstream.
#[derive(Clone, Copy)]
pub(crate) enum CallableProto<'p> {
    Function(&'p proto::Function),
    Property(&'p proto::Property),
    Constructor(&'p proto::Constructor),
}

pub(crate) type Annotations = Vec<AnnotationValue>;

/// `AnnotationDeserializer`.
pub(crate) trait AnnotationDeserializer: Sync {
    fn load_class_annotations(&self, class: &proto::Class, names: &Names) -> DResult<Annotations>;
    fn load_type_alias_annotations(
        &self,
        alias: &proto::TypeAlias,
        names: &Names,
    ) -> DResult<Annotations>;
    fn load_function_annotations(
        &self,
        f: &proto::Function,
        names: &Names,
        table: &TypeTable,
    ) -> DResult<Annotations>;
    fn load_property_annotations(
        &self,
        p: &proto::Property,
        containing_class: Option<&proto::Class>,
        names: &Names,
        table: &TypeTable,
    ) -> DResult<Annotations>;
    fn load_property_backing_field_annotations(
        &self,
        p: &proto::Property,
        names: &Names,
        table: &TypeTable,
    ) -> DResult<Annotations>;
    fn load_property_delegated_field_annotations(
        &self,
        p: &proto::Property,
        names: &Names,
        table: &TypeTable,
    ) -> DResult<Annotations>;
    fn load_property_getter_annotations(
        &self,
        p: &proto::Property,
        names: &Names,
        table: &TypeTable,
        getter_flags: i32,
    ) -> DResult<Annotations>;
    fn load_property_setter_annotations(
        &self,
        p: &proto::Property,
        names: &Names,
        table: &TypeTable,
        setter_flags: i32,
    ) -> DResult<Annotations>;
    fn load_constructor_annotations(
        &self,
        c: &proto::Constructor,
        names: &Names,
        table: &TypeTable,
    ) -> DResult<Annotations>;
    #[allow(clippy::too_many_arguments)]
    fn load_value_parameter_annotations(
        &self,
        callable: CallableProto,
        parameter: &proto::ValueParameter,
        class: Option<&proto::Class>,
        names: &Names,
        table: &TypeTable,
        kind: CallableKind,
        parameter_index: usize,
    ) -> DResult<Annotations>;
    fn load_enum_entry_annotations(
        &self,
        class_id: ClassId,
        entry: &proto::EnumEntry,
        names: &Names,
    ) -> DResult<Annotations>;
    fn load_extension_receiver_parameter_annotations(
        &self,
        callable: CallableProto,
        names: &Names,
        table: &TypeTable,
        kind: CallableKind,
    ) -> DResult<Annotations>;
    /// `loadAnnotationPropertyDefaultValue`; `expected_unsigned` is
    /// `expectedPropertyType.coneType.isUnsignedType`.
    fn load_annotation_property_default_value(
        &self,
        p: &proto::Property,
        expected_unsigned: bool,
        names: &Names,
        table: &TypeTable,
    ) -> DResult<Option<ConstValue>>;
    fn load_type_annotations(&self, t: &proto::Type, names: &Names) -> DResult<Annotations>;
    fn load_type_parameter_annotations(
        &self,
        tp: &proto::TypeParameter,
        names: &Names,
    ) -> DResult<Annotations>;

    /// The member annotations a companion object's deserializer inherits from its outer class
    /// (`inheritAnnotationInfo`); only the JVM binary deserializer has any.
    fn inheritable_member_annotations(
        &self,
    ) -> Option<std::sync::Arc<super::jvm_annotations::BinaryClassAnnotations>> {
        None
    }
}

/// `loadAnnotationsFromMetadata`.
pub(crate) fn load_annotations_from_metadata(
    annotations: &[proto::Annotation],
    names: &Names,
) -> DResult<Annotations> {
    annotations
        .iter()
        .map(|a| deserialize_annotation(a, names))
        .collect()
}

/// `loadAnnotationsFromMetadataGuarded`: `None` when the feature is off or the list is empty
/// (the caller then falls back to the class file).
pub(crate) fn load_annotations_from_metadata_guarded(
    enabled: bool,
    annotations: &[proto::Annotation],
    names: &Names,
) -> DResult<Option<Annotations>> {
    if !enabled || annotations.is_empty() {
        return Ok(None);
    }
    load_annotations_from_metadata(annotations, names).map(Some)
}

/// `deserializeAnnotation`.
pub(crate) fn deserialize_annotation(
    a: &proto::Annotation,
    names: &Names,
) -> DResult<AnnotationValue> {
    let class_id = names.class_id(a.id)?;
    let mut arguments: SmallVec<[(ktrs_sema::name::Name, ConstValue); 2]> = SmallVec::new();
    for arg in &a.argument {
        let name = names.name(arg.name_id)?;
        let value = to_const_value(&arg.value, names)?;
        // `toMap(mapping)`: a repeated name keeps its position and takes the last value.
        match arguments.iter_mut().find(|(n, _)| *n == name) {
            Some(slot) => slot.1 = value,
            None => arguments.push((name, value)),
        }
    }
    Ok(AnnotationValue {
        class_id,
        arguments,
    })
}

/// `ProtoBuf.Annotation.Argument.Value.toFirExpression`. Absent fields read as their proto
/// defaults (an absent `type` is `BYTE`).
pub(crate) fn to_const_value(v: &proto::AnnotationValue, names: &Names) -> DResult<ConstValue> {
    let unsigned = AnnotationValueFlags(v.flags()).is_unsigned();
    let int = v.int_value.unwrap_or(0);
    Ok(match v.type_.unwrap_or(AnnotationValueType::Byte) {
        AnnotationValueType::Byte => {
            if unsigned {
                ConstValue::UByte(int as i8 as u8)
            } else {
                ConstValue::Byte(int as i8)
            }
        }
        AnnotationValueType::Short => {
            if unsigned {
                ConstValue::UShort(int as i16 as u16)
            } else {
                ConstValue::Short(int as i16)
            }
        }
        AnnotationValueType::Int => {
            if unsigned {
                ConstValue::UInt(int as i32 as u32)
            } else {
                ConstValue::Int(int as i32)
            }
        }
        AnnotationValueType::Long => {
            if unsigned {
                ConstValue::ULong(int as u64)
            } else {
                ConstValue::Long(int)
            }
        }
        AnnotationValueType::Char => ConstValue::Char(int as i32 as u16),
        AnnotationValueType::Float => ConstValue::Float(v.float_value.unwrap_or(0.0)),
        AnnotationValueType::Double => ConstValue::Double(v.double_value.unwrap_or(0.0)),
        AnnotationValueType::Boolean => ConstValue::Bool(int != 0),
        AnnotationValueType::String => {
            ConstValue::String(names.string(v.string_value.unwrap_or(0))?.into())
        }
        AnnotationValueType::Annotation => match &v.annotation {
            Some(a) => ConstValue::Annotation(Box::new(deserialize_annotation(a, names)?)),
            // `this.annotation` of an unset message field is the default instance (id 0).
            None => ConstValue::Annotation(Box::new(deserialize_annotation(
                &proto::Annotation::default(),
                names,
            )?)),
        },
        AnnotationValueType::Class => {
            let class_id = names.class_id(v.class_id.unwrap_or(0))?;
            ConstValue::Class(TypeId::class(
                class_id,
                ktrs_sema::types::Args::new(),
                false,
            ))
        }
        AnnotationValueType::Enum => ConstValue::Enum(
            names.class_id(v.class_id.unwrap_or(0))?,
            names.name(v.enum_value_id.unwrap_or(0))?,
        ),
        AnnotationValueType::Array => ConstValue::Array(
            v.array_element
                .iter()
                .map(|e| to_const_value(e, names))
                .collect::<DResult<_>>()?,
        ),
    })
}

/// `FirBuiltinAnnotationDeserializer` (`AnnotationDeserializerWithProtocol` over
/// `BuiltInSerializerProtocol`): annotations come from the `.kotlin_builtins` protocol extensions.
pub(crate) struct BuiltinAnnotationDeserializer {
    /// The `annotationDeserializer` of `OptionalAnnotationClassesProvider`: since 2.2 the
    /// annotations of an optional annotation class are in `ProtoBuf.Class.annotation`, before in
    /// the `BuiltInsProtoBuf.classAnnotation` extension, so both places are read.
    class_annotations_in_metadata: bool,
}

impl BuiltinAnnotationDeserializer {
    pub(crate) const BUILTINS: BuiltinAnnotationDeserializer = BuiltinAnnotationDeserializer { class_annotations_in_metadata: false };
    pub(crate) const OPTIONAL_ANNOTATION_CLASSES: BuiltinAnnotationDeserializer = BuiltinAnnotationDeserializer { class_annotations_in_metadata: true };
}

impl AnnotationDeserializer for BuiltinAnnotationDeserializer {
    fn load_class_annotations(&self, class: &proto::Class, names: &Names) -> DResult<Annotations> {
        if self.class_annotations_in_metadata && !class.annotation.is_empty() {
            return load_annotations_from_metadata(&class.annotation, names);
        }
        load_annotations_from_metadata(&class.builtins_class_annotation, names)
    }
    fn load_type_alias_annotations(
        &self,
        alias: &proto::TypeAlias,
        names: &Names,
    ) -> DResult<Annotations> {
        load_annotations_from_metadata(&alias.annotation, names)
    }
    fn load_function_annotations(
        &self,
        f: &proto::Function,
        names: &Names,
        _: &TypeTable,
    ) -> DResult<Annotations> {
        load_annotations_from_metadata(&f.builtins_function_annotation, names)
    }
    fn load_property_annotations(
        &self,
        p: &proto::Property,
        _: Option<&proto::Class>,
        names: &Names,
        _: &TypeTable,
    ) -> DResult<Annotations> {
        load_annotations_from_metadata(&p.builtins_property_annotation, names)
    }
    fn load_property_backing_field_annotations(
        &self,
        _: &proto::Property,
        _: &Names,
        _: &TypeTable,
    ) -> DResult<Annotations> {
        Ok(Vec::new()) // propertyBackingFieldAnnotation = null
    }
    fn load_property_delegated_field_annotations(
        &self,
        _: &proto::Property,
        _: &Names,
        _: &TypeTable,
    ) -> DResult<Annotations> {
        Ok(Vec::new()) // propertyDelegatedFieldAnnotation = null
    }
    fn load_property_getter_annotations(
        &self,
        p: &proto::Property,
        names: &Names,
        _: &TypeTable,
        _: i32,
    ) -> DResult<Annotations> {
        load_annotations_from_metadata(&p.builtins_property_getter_annotation, names)
    }
    fn load_property_setter_annotations(
        &self,
        p: &proto::Property,
        names: &Names,
        _: &TypeTable,
        _: i32,
    ) -> DResult<Annotations> {
        load_annotations_from_metadata(&p.builtins_property_setter_annotation, names)
    }
    fn load_constructor_annotations(
        &self,
        c: &proto::Constructor,
        names: &Names,
        _: &TypeTable,
    ) -> DResult<Annotations> {
        load_annotations_from_metadata(&c.builtins_constructor_annotation, names)
    }
    fn load_value_parameter_annotations(
        &self,
        _: CallableProto,
        parameter: &proto::ValueParameter,
        _: Option<&proto::Class>,
        names: &Names,
        _: &TypeTable,
        _: CallableKind,
        _: usize,
    ) -> DResult<Annotations> {
        load_annotations_from_metadata(&parameter.builtins_parameter_annotation, names)
    }
    fn load_enum_entry_annotations(
        &self,
        _: ClassId,
        entry: &proto::EnumEntry,
        names: &Names,
    ) -> DResult<Annotations> {
        load_annotations_from_metadata(&entry.builtins_enum_entry_annotation, names)
    }
    fn load_extension_receiver_parameter_annotations(
        &self,
        _: CallableProto,
        _: &Names,
        _: &TypeTable,
        _: CallableKind,
    ) -> DResult<Annotations> {
        Ok(Vec::new()) // function/propertyExtensionReceiverAnnotation = null
    }
    fn load_annotation_property_default_value(
        &self,
        _: &proto::Property,
        _: bool,
        _: &Names,
        _: &TypeTable,
    ) -> DResult<Option<ConstValue>> {
        Ok(None)
    }
    fn load_type_annotations(&self, t: &proto::Type, names: &Names) -> DResult<Annotations> {
        load_annotations_from_metadata(&t.builtins_type_annotation, names)
    }
    fn load_type_parameter_annotations(
        &self,
        _: &proto::TypeParameter,
        _: &Names,
    ) -> DResult<Annotations> {
        Ok(Vec::new())
    }
}
