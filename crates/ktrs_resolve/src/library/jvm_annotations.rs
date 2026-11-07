//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/deserialization/
//! {JvmBinaryAnnotationDeserializer.kt, AnnotationsLoader.kt}, the member-signature helpers of
//! core/metadata.jvm (`JvmProtoBufUtil.getJvm*Signature`) and core/deserialization.common.jvm
//! (`MemberSignature`, `getPropertySignature`) from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; the class file is visited once into owned maps ([`BinaryClassAnnotations`])
//! instead of re-reading it with ASM visitors.

use std::sync::Arc;

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_jvm::classfile::signature::parse_method_descriptor;
use ktrs_jvm::classfile::{Annotation, ClassFile, Constant, ElementValue};
use ktrs_jvm::metadata::flags::{self, ClassFlags, JvmClassFlags};
use ktrs_jvm::metadata::proto::{self, ClassKind as ProtoClassKind};
use ktrs_jvm::metadata::TypeTable;
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{AnnotationValue, ConstValue};
use ktrs_sema::types::{Args, TypeId};

use super::annotations::{
    load_annotations_from_metadata, load_annotations_from_metadata_guarded, AnnotationDeserializer,
    Annotations, CallableKind, CallableProto,
};
use super::consts::FieldConstant;
use super::context::{fail, DResult, Names};
use super::jvm_names::{
    is_special_annotation, map_class, InnerClassesInfo, DELEGATED_PROPERTY_NAME_SUFFIX,
    REPEATABLE_ANNOTATION_CONTAINER_NAME,
};

/// Everything FIR reads from a Kotlin class file besides `@Metadata`: class and member
/// annotations by `MemberSignature`, annotation method default values, `@Throws` from
/// `Exceptions` attributes (`loadMemberAnnotations` + `loadMemberThrowsAnnotations` +
/// `loadClassAnnotations`), and field initializers for `FirJvmConstDeserializer`.
#[derive(Debug, Default)]
pub(crate) struct BinaryClassAnnotations {
    pub(crate) class_annotations: Annotations,
    pub(crate) member: FxHashMap<Box<str>, Annotations>,
    pub(crate) annotation_defaults: FxHashMap<Box<str>, ConstValue>,
    pub(crate) throws: FxHashMap<Box<str>, AnnotationValue>,
    pub(crate) field_constants: Arc<FxHashMap<Name, (Box<str>, FieldConstant)>>,
}

/// Answers `SpecialJvmAnnotations.isAnnotatedWithContainerMetaAnnotation` for the class file of
/// a class id (looked up next to the class being read).
pub(crate) type ContainerCheck<'a> = &'a dyn Fn(ClassId) -> DResult<bool>;

const THROWS: &str = "kotlin/jvm/Throws";

impl BinaryClassAnnotations {
    pub(crate) fn read(
        class: &ClassFile<'_>,
        is_container: ContainerCheck,
    ) -> DResult<BinaryClassAnnotations> {
        let inner = InnerClassesInfo::new(&class.inner_classes);
        let loader = Loader {
            inner: &inner,
            is_container,
        };
        let mut out = BinaryClassAnnotations::default();
        for a in class.annotations.all() {
            loader.load_annotation_if_not_special(a, &mut out.class_annotations)?;
        }
        let mut constants = FxHashMap::default();
        for field in &class.fields {
            let sig = field_signature(&field.name, &field.descriptor);
            let mut result = Vec::new();
            for a in field.annotations.all() {
                loader.load_annotation_if_not_special(a, &mut result)?;
            }
            if !result.is_empty() {
                out.member.insert(sig.into(), result);
            }
            if let Some(c) = &field.constant_value {
                let value = match c {
                    Constant::Integer(i) => FieldConstant::Int(*i),
                    Constant::Float(f) => FieldConstant::Float(*f),
                    Constant::Long(l) => FieldConstant::Long(*l),
                    Constant::Double(d) => FieldConstant::Double(*d),
                    Constant::String(s) => FieldConstant::String(s.as_ref().into()),
                };
                constants.insert(
                    Name::new(&field.name),
                    (field.descriptor.as_ref().into(), value),
                );
            }
        }
        out.field_constants = Arc::new(constants);
        for method in &class.methods {
            let sig = format!("{}{}", method.name, method.descriptor);
            if !method.exceptions.is_empty() {
                let exceptions = method
                    .exceptions
                    .iter()
                    .map(|e| class_literal(inner.resolve_name_by_internal_name(e)))
                    .collect();
                out.throws.insert(
                    sig.as_str().into(),
                    AnnotationValue {
                        class_id: ClassId::from_string(THROWS),
                        arguments: SmallVec::from_iter([(
                            Name::new("exceptionClasses"),
                            ConstValue::Array(exceptions),
                        )]),
                    },
                );
            }
            if let Some(default) = &method.annotation_default {
                // `loadAnnotationMethodDefaultValue` (visitNullNames = true).
                if let Some(v) = loader.element(default)? {
                    out.annotation_defaults.insert(sig.as_str().into(), v);
                }
            }
            let mut result = Vec::new();
            for a in method.annotations.all() {
                loader.load_annotation_if_not_special(a, &mut result)?;
            }
            if !result.is_empty() {
                out.member.insert(sig.as_str().into(), result);
            }
            let has_parameter_annotations = method.visible_parameter_annotations.is_some()
                || method.invisible_parameter_annotations.is_some();
            if has_parameter_annotations {
                let parameter_count = parse_method_descriptor(&method.descriptor)?
                    .parameters
                    .len();
                for list in [
                    &method.visible_parameter_annotations,
                    &method.invisible_parameter_annotations,
                ]
                .into_iter()
                .flatten()
                {
                    // ASM: `parameter + methodParamCount - annotableParameterCount`.
                    let shift = parameter_count.checked_sub(list.len()).ok_or_else(|| {
                        super::context::DeserializeError(format!(
                            "{} parameter annotation lists for {} parameters in {}",
                            list.len(),
                            parameter_count,
                            sig
                        ))
                    })?;
                    for (i, annotations) in list.iter().enumerate() {
                        let param_sig: Box<str> = format!("{sig}@{}", i + shift).into();
                        let result = out.member.entry(param_sig).or_default();
                        for a in annotations {
                            loader.load_annotation_if_not_special(a, result)?;
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    fn member(&self, sig: &str) -> &[AnnotationValue] {
        self.member.get(sig).map_or(&[], |v| &v[..])
    }
}

fn class_literal(class_id: ClassId) -> ConstValue {
    ConstValue::Class(TypeId::class(class_id, Args::new(), false))
}

/// `AnnotationsLoader`.
struct Loader<'a> {
    inner: &'a InnerClassesInfo,
    is_container: ContainerCheck<'a>,
}

impl Loader<'_> {
    fn desc_class_id(&self, desc: &str) -> DResult<ClassId> {
        match self.inner.resolve_name_by_desc(desc) {
            Some(c) => Ok(c),
            None => fail(format!("Not a JVM descriptor: {desc}")),
        }
    }

    /// `loadAnnotationIfNotSpecial`.
    fn load_annotation_if_not_special(
        &self,
        a: &Annotation<'_>,
        result: &mut Annotations,
    ) -> DResult<()> {
        let class_id = self.desc_class_id(&a.type_descriptor)?;
        if is_special_annotation(class_id) {
            return Ok(());
        }
        self.load_annotation(class_id, a, result)
    }

    /// `isImplicitRepeatableContainer`.
    fn is_implicit_repeatable_container(&self, class_id: ClassId) -> DResult<bool> {
        if class_id.outer().is_none()
            || class_id.short_name().as_str() != REPEATABLE_ANNOTATION_CONTAINER_NAME
        {
            return Ok(false);
        }
        (self.is_container)(class_id)
    }

    /// `loadAnnotation`.
    fn load_annotation(
        &self,
        class_id: ClassId,
        a: &Annotation<'_>,
        result: &mut Annotations,
    ) -> DResult<()> {
        let implicit_container = self.is_implicit_repeatable_container(class_id)?;
        let mut arguments: SmallVec<[(Name, ConstValue); 2]> = SmallVec::new();
        for (name, value) in &a.elements {
            let name = Name::new(name);
            let Some(value) = self.element(value)? else {
                continue;
            };
            if implicit_container && name.as_str() == "value" {
                if let ConstValue::Array(items) = value {
                    for item in items {
                        if let ConstValue::Annotation(a) = item {
                            result.push(*a);
                        }
                    }
                }
            } else {
                match arguments.iter_mut().find(|(n, _)| *n == name) {
                    Some(slot) => slot.1 = value,
                    None => arguments.push((name, value)),
                }
            }
        }
        if self.is_repeatable_with_implicit_container(class_id, &arguments)? || implicit_container {
            return Ok(());
        }
        result.push(AnnotationValue {
            class_id,
            arguments,
        });
        Ok(())
    }

    /// `isRepeatableWithImplicitContainer`.
    fn is_repeatable_with_implicit_container(
        &self,
        class_id: ClassId,
        arguments: &[(Name, ConstValue)],
    ) -> DResult<bool> {
        if class_id != ClassId::from_string("java/lang/annotation/Repeatable") {
            return Ok(false);
        }
        let Some((_, ConstValue::Class(t))) = arguments.iter().find(|(n, _)| n.as_str() == "value")
        else {
            return Ok(false);
        };
        let Some(container) = t.class_id() else {
            return Ok(false);
        };
        self.is_implicit_repeatable_container(container)
    }

    /// One annotation argument (`AnnotationsLoaderVisitorImpl`); `None` when FIR drops it (class
    /// literals of local classes).
    fn element(&self, v: &ElementValue<'_>) -> DResult<Option<ConstValue>> {
        Ok(Some(match v {
            ElementValue::Byte(b) => ConstValue::Byte(*b),
            ElementValue::Char(c) => ConstValue::Char(*c),
            ElementValue::Double(d) => ConstValue::Double(*d),
            ElementValue::Float(f) => ConstValue::Float(*f),
            ElementValue::Int(i) => ConstValue::Int(*i),
            ElementValue::Long(l) => ConstValue::Long(*l),
            ElementValue::Short(s) => ConstValue::Short(*s),
            ElementValue::Boolean(b) => ConstValue::Bool(*b),
            ElementValue::String(s) => ConstValue::String(s.as_ref().into()),
            ElementValue::Enum {
                type_descriptor,
                const_name,
            } => ConstValue::Enum(self.desc_class_id(type_descriptor)?, Name::new(const_name)),
            ElementValue::Class(desc) => {
                let Some(class_id) = self.inner.resolve_kotlin_name_by_type(desc) else {
                    return fail(format!("unsupported class literal descriptor {desc}"));
                };
                if class_id.is_local() {
                    return Ok(None);
                }
                class_literal(class_id)
            }
            ElementValue::Annotation(a) => {
                // Nested annotations are loaded with `loadAnnotation` (special ones included) and
                // must produce exactly one annotation (`list.single()`).
                let class_id = self.desc_class_id(&a.type_descriptor)?;
                let mut list = Vec::new();
                self.load_annotation(class_id, a, &mut list)?;
                if list.len() != 1 {
                    return fail(format!(
                        "nested annotation {class_id} produced {} annotations",
                        list.len()
                    ));
                }
                ConstValue::Annotation(Box::new(list.pop().expect("one annotation")))
            }
            ElementValue::Array(items) => {
                let mut elements = Vec::with_capacity(items.len());
                for item in items {
                    if let Some(e) = self.element(item)? {
                        elements.push(e);
                    }
                }
                ConstValue::Array(elements)
            }
        }))
    }
}

/// `MemberSignature.fromFieldNameAndDesc`.
fn field_signature(name: &str, desc: &str) -> String {
    format!("{name}#{desc}")
}

/// `JvmProtoBufUtil.mapTypeDefault`.
fn map_type_default(t: &proto::Type, names: &Names) -> DResult<Option<String>> {
    match t.class_name {
        Some(c) => Ok(Some(map_class(&names.qualified_class_name(c)?))),
        None => Ok(None),
    }
}

fn method_signature_from(sig: &proto::JvmMethodSignature, names: &Names) -> DResult<String> {
    Ok(format!(
        "{}{}",
        names.string(sig.name.unwrap_or(0))?,
        names.string(sig.desc.unwrap_or(0))?
    ))
}

/// `JvmProtoBufUtil.getJvmMethodSignature`.
fn jvm_method_signature(
    f: &proto::Function,
    names: &Names,
    table: &TypeTable,
) -> DResult<Option<String>> {
    let sig = f.jvm_method_signature.as_ref();
    let name = names.string(sig.and_then(|s| s.name).unwrap_or(f.name))?;
    let desc = match sig.and_then(|s| s.desc) {
        Some(d) => names.string(d)?.into_owned(),
        None => {
            let mut desc = String::from("(");
            let receiver = table.function_receiver_type(f)?;
            for t in receiver.into_iter().map(Ok).chain(
                f.value_parameter
                    .iter()
                    .map(|p| table.value_parameter_type(p)),
            ) {
                match map_type_default(t?, names)? {
                    Some(d) => desc.push_str(&d),
                    None => return Ok(None),
                }
            }
            desc.push(')');
            match map_type_default(table.function_return_type(f)?, names)? {
                Some(d) => desc.push_str(&d),
                None => return Ok(None),
            }
            desc
        }
    };
    Ok(Some(format!("{name}{desc}")))
}

/// `JvmProtoBufUtil.getJvmConstructorSignature`.
fn jvm_constructor_signature(
    c: &proto::Constructor,
    names: &Names,
    table: &TypeTable,
) -> DResult<Option<String>> {
    let sig = c.jvm_constructor_signature.as_ref();
    let name = match sig.and_then(|s| s.name) {
        Some(n) => names.string(n)?.into_owned(),
        None => "<init>".to_string(),
    };
    let desc = match sig.and_then(|s| s.desc) {
        Some(d) => names.string(d)?.into_owned(),
        None => {
            let mut desc = String::from("(");
            for p in &c.value_parameter {
                match map_type_default(table.value_parameter_type(p)?, names)? {
                    Some(d) => desc.push_str(&d),
                    None => return Ok(None),
                }
            }
            desc.push_str(")V");
            desc
        }
    };
    Ok(Some(format!("{name}{desc}")))
}

/// `getPropertySignature(field = true, requireHasFieldFlagForField)` via
/// `JvmProtoBufUtil.getJvmFieldSignature`.
fn property_field_signature(
    p: &proto::Property,
    names: &Names,
    table: &TypeTable,
    require_has_field: bool,
) -> DResult<Option<String>> {
    let Some(sig) = &p.jvm_property_signature else {
        return Ok(None);
    };
    let field = sig.field.as_ref();
    if field.is_none() && require_has_field {
        return Ok(None);
    }
    let name = names.string(field.and_then(|f| f.name).unwrap_or(p.name))?;
    let desc = match field.and_then(|f| f.desc) {
        Some(d) => names.string(d)?.into_owned(),
        None => match map_type_default(table.property_return_type(p)?, names)? {
            Some(d) => d,
            None => return Ok(None),
        },
    };
    Ok(Some(field_signature(&name, &desc)))
}

/// `getPropertySignature(synthetic = true)`: the `$annotations` method.
fn property_synthetic_signature(p: &proto::Property, names: &Names) -> DResult<Option<String>> {
    match p
        .jvm_property_signature
        .as_ref()
        .and_then(|s| s.synthetic_method.as_ref())
    {
        Some(m) => method_signature_from(m, names).map(Some),
        None => Ok(None),
    }
}

/// `getCallableSignature`.
fn callable_signature(
    callable: CallableProto,
    names: &Names,
    table: &TypeTable,
    kind: CallableKind,
) -> DResult<Option<String>> {
    match callable {
        CallableProto::Constructor(c) => jvm_constructor_signature(c, names, table),
        CallableProto::Function(f) => jvm_method_signature(f, names, table),
        CallableProto::Property(p) => {
            let Some(sig) = &p.jvm_property_signature else {
                return Ok(None);
            };
            match kind {
                CallableKind::PropertyGetter => sig
                    .getter
                    .as_ref()
                    .map(|m| method_signature_from(m, names))
                    .transpose(),
                CallableKind::PropertySetter => sig
                    .setter
                    .as_ref()
                    .map(|m| method_signature_from(m, names))
                    .transpose(),
                CallableKind::Others => Ok(None),
            }
        }
    }
}

fn no_annotations_in_bytecode(flags: i32) -> bool {
    !flags::HAS_ANNOTATIONS.get(flags)
}

/// `JvmBinaryAnnotationDeserializer`.
pub(crate) struct JvmBinaryAnnotationDeserializer {
    pub(crate) info: Arc<BinaryClassAnnotations>,
    /// `inheritAnnotationInfo`: a companion object sees its outer class's member annotations,
    /// which win over its own (`putAll`).
    pub(crate) inherited: Option<Arc<BinaryClassAnnotations>>,
    /// `annotationInfoForDefaultImpls` (read for interfaces only).
    pub(crate) default_impls: Option<Arc<BinaryClassAnnotations>>,
    /// `LanguageFeature.AnnotationsInMetadata`.
    pub(crate) annotations_in_metadata: bool,
}

impl JvmBinaryAnnotationDeserializer {
    fn guarded(
        &self,
        annotations: &[proto::Annotation],
        names: &Names,
    ) -> DResult<Option<Annotations>> {
        load_annotations_from_metadata_guarded(self.annotations_in_metadata, annotations, names)
    }

    /// `findJvmBinaryClassAndLoadMemberAnnotations`.
    fn find(&self, sig: &str, search_in_default_impls: bool) -> Annotations {
        if search_in_default_impls {
            return self
                .default_impls
                .as_ref()
                .map_or(Vec::new(), |d| d.member(sig).to_vec());
        }
        if let Some(inherited) = &self.inherited {
            if let Some(a) = inherited.member.get(sig) {
                return a.clone();
            }
        }
        self.info.member(sig).to_vec()
    }

    /// `loadAnnotationsWithThrows`.
    fn load_annotations_with_throws(
        &self,
        protos: &[proto::Annotation],
        names: &Names,
        flags: i32,
        sig: Option<String>,
    ) -> DResult<Annotations> {
        let mut annotations = match self.guarded(protos, names)? {
            Some(a) => a,
            None if no_annotations_in_bytecode(flags) => Vec::new(),
            None => match &sig {
                Some(s) => self.find(s, false),
                None => Vec::new(),
            },
        };
        if let Some(throws) = sig.as_deref().and_then(|s| self.info.throws.get(s)) {
            annotations.push(throws.clone());
        }
        Ok(annotations)
    }

    /// `computeJvmParameterIndexShift`.
    fn jvm_parameter_index_shift(
        class: Option<&proto::Class>,
        callable: CallableProto,
    ) -> DResult<usize> {
        Ok(match callable {
            CallableProto::Function(f) => {
                usize::from(f.receiver_type.is_some() || f.receiver_type_id.is_some())
            }
            CallableProto::Property(p) => {
                usize::from(p.receiver_type.is_some() || p.receiver_type_id.is_some())
            }
            CallableProto::Constructor(_) => {
                let Some(class) = class else {
                    return fail("Constructor call without information about enclosing Class");
                };
                let flags = ClassFlags(class.flags());
                match flags.kind() {
                    Some(ProtoClassKind::EnumClass) => 2,
                    _ if flags.is_inner() => 1,
                    _ => 0,
                }
            }
        })
    }
}

impl AnnotationDeserializer for JvmBinaryAnnotationDeserializer {
    fn load_class_annotations(&self, class: &proto::Class, names: &Names) -> DResult<Annotations> {
        if let Some(a) = self.guarded(&class.annotation, names)? {
            return Ok(a);
        }
        // HAS_ANNOTATIONS is wrong for old-syntax inline classes (`@JvmInline` added by the
        // backend), so the shortcut is disabled for value classes.
        if !flags::IS_VALUE_CLASS.get(class.flags()) && no_annotations_in_bytecode(class.flags()) {
            return Ok(Vec::new());
        }
        Ok(self.info.class_annotations.clone())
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
        table: &TypeTable,
    ) -> DResult<Annotations> {
        let sig = callable_signature(
            CallableProto::Function(f),
            names,
            table,
            CallableKind::Others,
        )?;
        self.load_annotations_with_throws(&f.annotation, names, f.flags(), sig)
    }

    fn load_property_annotations(
        &self,
        p: &proto::Property,
        containing_class: Option<&proto::Class>,
        names: &Names,
        _: &TypeTable,
    ) -> DResult<Annotations> {
        if let Some(a) = self.guarded(&p.annotation, names)? {
            return Ok(a);
        }
        if no_annotations_in_bytecode(p.flags()) {
            return Ok(Vec::new());
        }
        let Some(sig) = property_synthetic_signature(p, names)? else {
            return Ok(Vec::new());
        };
        let class_is_interface = containing_class
            .is_some_and(|c| ClassFlags(c.flags()).kind() == Some(ProtoClassKind::Interface));
        let all_compatibility_mode = containing_class
            .and_then(|c| c.jvm_class_flags)
            .is_none_or(|f| JvmClassFlags(f).is_compiled_in_compatibility_mode());
        Ok(self.find(&sig, class_is_interface && all_compatibility_mode))
    }

    fn load_property_backing_field_annotations(
        &self,
        p: &proto::Property,
        names: &Names,
        table: &TypeTable,
    ) -> DResult<Annotations> {
        let Some(sig) = property_field_signature(p, names, table, true)? else {
            return Ok(Vec::new());
        };
        if sig.contains(DELEGATED_PROPERTY_NAME_SUFFIX) {
            return Ok(Vec::new());
        }
        if let Some(a) = self.guarded(&p.backing_field_annotation, names)? {
            return Ok(a);
        }
        if no_annotations_in_bytecode(p.flags()) {
            return Ok(Vec::new());
        }
        Ok(self.find(&sig, false))
    }

    fn load_property_delegated_field_annotations(
        &self,
        p: &proto::Property,
        names: &Names,
        table: &TypeTable,
    ) -> DResult<Annotations> {
        let Some(sig) = property_field_signature(p, names, table, true)? else {
            return Ok(Vec::new());
        };
        if !sig.contains(DELEGATED_PROPERTY_NAME_SUFFIX) {
            return Ok(Vec::new());
        }
        if let Some(a) = self.guarded(&p.delegate_field_annotation, names)? {
            return Ok(a);
        }
        if no_annotations_in_bytecode(p.flags()) {
            return Ok(Vec::new());
        }
        Ok(self.find(&sig, false))
    }

    fn load_property_getter_annotations(
        &self,
        p: &proto::Property,
        names: &Names,
        table: &TypeTable,
        getter_flags: i32,
    ) -> DResult<Annotations> {
        let sig = callable_signature(
            CallableProto::Property(p),
            names,
            table,
            CallableKind::PropertyGetter,
        )?;
        self.load_annotations_with_throws(&p.getter_annotation, names, getter_flags, sig)
    }

    fn load_property_setter_annotations(
        &self,
        p: &proto::Property,
        names: &Names,
        table: &TypeTable,
        setter_flags: i32,
    ) -> DResult<Annotations> {
        let sig = callable_signature(
            CallableProto::Property(p),
            names,
            table,
            CallableKind::PropertySetter,
        )?;
        self.load_annotations_with_throws(&p.setter_annotation, names, setter_flags, sig)
    }

    fn load_constructor_annotations(
        &self,
        c: &proto::Constructor,
        names: &Names,
        table: &TypeTable,
    ) -> DResult<Annotations> {
        let sig = callable_signature(
            CallableProto::Constructor(c),
            names,
            table,
            CallableKind::Others,
        )?;
        self.load_annotations_with_throws(&c.annotation, names, c.flags(), sig)
    }

    fn load_value_parameter_annotations(
        &self,
        callable: CallableProto,
        parameter: &proto::ValueParameter,
        class: Option<&proto::Class>,
        names: &Names,
        table: &TypeTable,
        kind: CallableKind,
        parameter_index: usize,
    ) -> DResult<Annotations> {
        if let Some(a) = self.guarded(&parameter.annotation, names)? {
            return Ok(a);
        }
        if no_annotations_in_bytecode(parameter.flags()) {
            return Ok(Vec::new());
        }
        let Some(method) = callable_signature(callable, names, table, kind)? else {
            return Ok(Vec::new());
        };
        let index = parameter_index + Self::jvm_parameter_index_shift(class, callable)?;
        Ok(self.find(&format!("{method}@{index}"), false))
    }

    fn load_enum_entry_annotations(
        &self,
        class_id: ClassId,
        entry: &proto::EnumEntry,
        names: &Names,
    ) -> DResult<Annotations> {
        if let Some(a) = self.guarded(&entry.annotation, names)? {
            return Ok(a);
        }
        let name = names.string(entry.name.unwrap_or(0))?;
        Ok(self.find(
            &field_signature(&name, &map_class(&class_id.as_string())),
            false,
        ))
    }

    fn load_extension_receiver_parameter_annotations(
        &self,
        callable: CallableProto,
        names: &Names,
        table: &TypeTable,
        kind: CallableKind,
    ) -> DResult<Annotations> {
        let from_metadata = match callable {
            CallableProto::Function(f) => self.guarded(&f.extension_receiver_annotation, names)?,
            CallableProto::Property(p) => self.guarded(&p.extension_receiver_annotation, names)?,
            CallableProto::Constructor(_) => None,
        };
        if let Some(a) = from_metadata {
            return Ok(a);
        }
        let Some(method) = callable_signature(callable, names, table, kind)? else {
            return Ok(Vec::new());
        };
        Ok(self.find(&format!("{method}@0"), false))
    }

    fn load_annotation_property_default_value(
        &self,
        p: &proto::Property,
        expected_unsigned: bool,
        names: &Names,
        table: &TypeTable,
    ) -> DResult<Option<ConstValue>> {
        let Some(sig) = callable_signature(
            CallableProto::Property(p),
            names,
            table,
            CallableKind::PropertyGetter,
        )?
        else {
            return Ok(None);
        };
        let Some(value) = self.info.annotation_defaults.get(sig.as_str()) else {
            return Ok(None);
        };
        // `createConstantIfAny(unsigned = true)` for signed literals of unsigned properties.
        Ok(Some(match (expected_unsigned, value) {
            (true, ConstValue::Byte(v)) => ConstValue::UByte(*v as u8),
            (true, ConstValue::Short(v)) => ConstValue::UShort(*v as u16),
            (true, ConstValue::Int(v)) => ConstValue::UInt(*v as u32),
            (true, ConstValue::Long(v)) => ConstValue::ULong(*v as u64),
            _ => value.clone(),
        }))
    }

    fn load_type_annotations(&self, t: &proto::Type, names: &Names) -> DResult<Annotations> {
        load_annotations_from_metadata(&t.annotation, names)
    }

    fn load_type_parameter_annotations(
        &self,
        tp: &proto::TypeParameter,
        names: &Names,
    ) -> DResult<Annotations> {
        load_annotations_from_metadata(&tp.annotation, names)
    }

    fn inheritable_member_annotations(&self) -> Option<Arc<BinaryClassAnnotations>> {
        Some(self.info.clone())
    }
}
