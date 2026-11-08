//! Port of `compiler/frontend.common.jvm/src/org/jetbrains/kotlin/load/java/structure/impl/classFiles/`
//! (`BinaryJavaClass.kt`, `Methods.kt`, `Annotations.kt`, `Other.kt`, `commonMixins.kt`,
//! `BinaryJavaClassReader.kt`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust;
//! reads [`ktrs_jvm::ClassFile`] instead of driving an ASM `ClassVisitor`, so ASM's visiting order
//! and pseudo access flags are reproduced explicitly.

pub(crate) mod context;
pub(crate) mod signature;

use std::sync::Arc;

use ktrs_jvm::classfile::{
    access, Annotation, Annotations, Constant, ElementValue, FieldInfo, MethodInfo, TypeAnnotation,
    TypeAnnotationTarget, TypePathStep,
};
use ktrs_jvm::ClassFile;
use ktrs_sema::name::{ClassId, Name};

use self::context::{top_level_class_id, ResolutionContext};
use self::signature::{
    parse_class_signature, parse_field_type, parse_method_signature, RawTypeParameter,
};
use crate::env::{is_valid_identifier, ClassShape, Env};
use crate::error::{Error, Result};
use crate::model::*;

/// ASM pseudo access flags (`Opcodes.ACC_RECORD`, `Opcodes.ACC_DEPRECATED`), set from attributes.
const ACC_RECORD: u32 = 0x10000;
const ACC_DEPRECATED: u32 = 0x20000;

/// Access flags as ASM reports them: the attribute-derived pseudo flags merged in.
fn asm_access(flags: u16, synthetic_attribute: bool, deprecated: bool) -> u32 {
    let mut a = flags as u32;
    if synthetic_attribute {
        a |= access::SYNTHETIC as u32;
    }
    if deprecated {
        a |= ACC_DEPRECATED;
    }
    a
}

fn is_set(access: u32, flag: u16) -> bool {
    access & flag as u32 != 0
}

/// `BinaryJavaModifierListOwner`.
fn modifiers(access: u32) -> JavaModifiers {
    let is_static = is_set(access, access::STATIC);
    let visibility = if is_set(access, access::PRIVATE) {
        JavaVisibility::Private
    } else if is_set(access, access::PROTECTED) {
        if is_static {
            JavaVisibility::ProtectedStatic
        } else {
            JavaVisibility::ProtectedAndPackage
        }
    } else if is_set(access, access::PUBLIC) {
        JavaVisibility::Public
    } else {
        JavaVisibility::Package
    };
    JavaModifiers {
        visibility,
        is_abstract: is_set(access, access::ABSTRACT),
        is_static,
        is_final: is_set(access, access::FINAL),
    }
}

/// Everything about a binary class that does not require resolving other classes: what nested
/// classes and type construction elsewhere need (the class's resolution context, its shape).
#[derive(Debug)]
pub(crate) struct BinaryClassHeader {
    pub class_id: ClassId,
    pub internal_name: Box<str>,
    /// Class access as ASM reports it, or-ed with the outer class's `InnerClasses` flags.
    pub access: u32,
    /// The context before this class's own `InnerClasses` entries are added (class-level
    /// annotations map enum class names eagerly in this state).
    pub context_before_inner_classes: ResolutionContext,
    pub context: ResolutionContext,
    /// `ownInnerClassNameToAccess`, in attribute order.
    pub own_inner_classes: Vec<(Name, u32)>,
    pub shape: Arc<ClassShape>,
    /// Superclass and interfaces mapped to class ids (`directSupertypeClassIds`, no resolution).
    pub direct_supertype_ids: Vec<ClassId>,
}

impl BinaryClassHeader {
    pub fn own_inner_class_access(&self, name: Name) -> Option<u32> {
        self.own_inner_classes
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, a)| *a)
    }
}

/// `isNotTopLevelClass`.
pub(crate) fn is_not_top_level_class(class: &ClassFile<'_>) -> bool {
    class.inner_classes.iter().any(|ic| {
        ic.inner_class == class.this_class
            && match (&ic.inner_name, &ic.outer_class) {
                (None, _) => true,
                (Some(inner), Some(outer)) => *ic.inner_class == format!("{outer}${inner}"),
                (Some(_), None) => false,
            }
    })
}

/// The header part of `BinaryJavaClass.visit` / `visitInnerClass`. `outer` is the outer class's
/// header and the access flags its `InnerClasses` attribute gives this class.
pub(crate) fn read_header(
    class: &ClassFile<'_>,
    class_id: ClassId,
    outer: Option<(&BinaryClassHeader, u32)>,
) -> Result<BinaryClassHeader> {
    let mut access = asm_access(
        class.access_flags,
        class.synthetic_attribute,
        class.deprecated,
    );
    if class.record_components.is_some() {
        access |= ACC_RECORD;
    }
    let mut context = match outer {
        Some((o, inner_access)) => {
            access |= inner_access;
            o.context.clone()
        }
        None => ResolutionContext::default(),
    };
    let type_parameter_names: Vec<Name> = match &class.signature {
        Some(sig) => parse_class_signature(sig)?
            .type_parameters
            .iter()
            .map(|tp| Name::new(&tp.name))
            .collect(),
        None => Vec::new(),
    };
    for &name in &type_parameter_names {
        context.add_type_parameter(
            name.as_str(),
            JavaTypeParameterRef {
                owner: TypeParameterOwner::Class(class_id),
                name,
            },
        );
    }
    let context_before_inner_classes = context.clone();
    let mut own_inner_classes = Vec::new();
    for ic in &class.inner_classes {
        if is_set(ic.access_flags as u32, access::SYNTHETIC) {
            continue;
        }
        let (Some(inner_name), Some(outer_name)) = (&ic.inner_name, &ic.outer_class) else {
            continue;
        };
        // Entries where full name != outer + $ + inner are treated as top level (e.g. Groovy's
        // `$Trait$FieldHelper`).
        if *ic.inner_class == format!("{outer_name}${inner_name}") {
            context.add_inner_class(&ic.inner_class, outer_name, inner_name);
            if *outer_name == class.this_class {
                let short = context
                    .map_internal_name_to_class_id(&ic.inner_class)
                    .short_name();
                own_inner_classes.push((short, ic.access_flags as u32));
            }
        }
    }
    let mut direct_supertype_ids = Vec::new();
    if let Some(s) = &class.super_class {
        direct_supertype_ids.push(context.map_internal_name_to_class_id(s));
    }
    for i in &class.interfaces {
        direct_supertype_ids.push(context.map_internal_name_to_class_id(i));
    }
    let m = modifiers(access);
    let shape = Arc::new(ClassShape {
        type_parameters: type_parameter_names,
        is_static: m.is_static,
        is_interface: is_set(access, access::INTERFACE),
        visibility: m.visibility,
    });
    Ok(BinaryClassHeader {
        class_id,
        internal_name: class.this_class.as_ref().into(),
        access,
        context_before_inner_classes,
        context,
        own_inner_classes,
        shape,
        direct_supertype_ids,
    })
}

struct Builder<'e> {
    env: &'e dyn Env,
    class_id: ClassId,
}

/// `BinaryJavaClass`: builds the whole model of one class file.
pub(crate) fn build_class(
    env: &dyn Env,
    class: &ClassFile<'_>,
    header: &BinaryClassHeader,
    origin: JavaClassOrigin,
    has_outer_class: bool,
) -> Result<JavaClass> {
    let b = Builder {
        env,
        class_id: header.class_id,
    };
    let ctx = &header.context;
    let access = header.access;
    let class_modifiers = modifiers(access);
    let is_enum = is_set(access, access::ENUM);
    let is_interface = is_set(access, access::INTERFACE);

    // visit(): type parameters and supertypes.
    let (raw_type_parameters, mut supertypes) = match &class.signature {
        Some(sig) => {
            let s = parse_class_signature(sig)?;
            let supertypes = s
                .supertypes
                .iter()
                .map(|t| ctx.resolve_classifier_type(env, t))
                .collect::<Result<Vec<_>>>()?;
            (s.type_parameters, supertypes)
        }
        None => {
            let mut supertypes = Vec::new();
            if let Some(s) = &class.super_class {
                supertypes.push(ctx.plain_classifier_type(env, s)?);
            }
            for i in &class.interfaces {
                supertypes.push(ctx.plain_classifier_type(env, i)?);
            }
            (Vec::new(), supertypes)
        }
    };
    let mut type_parameters = b.type_parameters(ctx, &raw_type_parameters)?;

    // visitAnnotation / visitTypeAnnotation (before visitInnerClass: enum names map eagerly in the
    // context without this class's own InnerClasses entries).
    let annotations = b.annotations(
        &class.annotations,
        ctx,
        &header.context_before_inner_classes,
    )?;
    for (ta, _visible) in type_annotations(&class.annotations) {
        let annotation = b.annotation(
            &ta.annotation,
            ctx,
            &header.context_before_inner_classes,
            true,
        )?;
        match ta.target {
            TypeAnnotationTarget::Supertype { index } => {
                let base = if index == 0xFFFF {
                    supertypes.first_mut()
                } else {
                    supertypes.get_mut(1 + index as usize)
                };
                let base = base.ok_or_else(|| {
                    b.inconsistent(format!("type annotation on missing supertype {index}"))
                })?;
                b.add_at_path(TypeRefMut::Classifier(base), &ta.type_path, annotation)?;
            }
            TypeAnnotationTarget::TypeParameter {
                target_type: 0x00,
                index,
            } => {
                let tp = type_parameters.get_mut(index as usize).ok_or_else(|| {
                    b.inconsistent(format!("type annotation on missing type parameter {index}"))
                })?;
                tp.annotations.push(annotation);
            }
            TypeAnnotationTarget::TypeParameterBound {
                target_type: 0x11,
                type_parameter,
                bound,
            } => {
                let base = b.type_parameter_bound(
                    &mut type_parameters,
                    &raw_type_parameters,
                    type_parameter,
                    bound,
                )?;
                b.add_at_path(TypeRefMut::Classifier(base), &ta.type_path, annotation)?;
            }
            _ => {}
        }
    }

    let permitted_types = class
        .permitted_subclasses
        .iter()
        .map(|p| ctx.plain_classifier_type(env, p))
        .collect::<Result<Vec<_>>>()?;

    let mut record_components = Vec::new();
    for rc in class.record_components.iter().flatten() {
        let ty = ctx.resolve(
            env,
            &parse_field_type(rc.signature.as_deref().unwrap_or(&rc.descriptor))?,
        )?;
        // `AnnotationsCollectorRecordComponentVisitor` accepts type annotations only with the
        // METHOD_FORMAL_PARAMETER sort, which javac never emits for record components.
        let mut ty = ty;
        for (ta, _) in type_annotations(&rc.annotations) {
            if let TypeAnnotationTarget::FormalParameter { .. } = ta.target {
                let annotation = b.annotation(&ta.annotation, ctx, ctx, true)?;
                b.add_at_path(TypeRefMut::Type(&mut ty), &ta.type_path, annotation)?;
            }
        }
        record_components.push(JavaRecordComponent {
            name: Name::new(&rc.name),
            modifiers: modifiers(0),
            annotations: b.annotations(&rc.annotations, ctx, ctx)?.into(),
            ty,
            // TODO upstream: "Read isVararg properly".
            is_vararg: false,
            source: None,
        });
    }

    let mut fields = Vec::new();
    for f in &class.fields {
        if let Some(field) = b.field(ctx, f)? {
            fields.push(field);
        }
    }

    let mut methods = Vec::new();
    let mut constructors = Vec::new();
    let class_info = ContainingClassInfo {
        is_enum,
        is_inner: has_outer_class && !class_modifiers.is_static,
    };
    for m in &class.methods {
        let method_access = asm_access(m.access_flags, m.synthetic_attribute, m.deprecated);
        if is_set(method_access, access::SYNTHETIC)
            || is_set(method_access, access::BRIDGE)
            || m.name == "<clinit>"
        {
            continue;
        }
        // Skip semi-synthetic enum methods.
        if is_enum
            && ((m.name == "values" && m.descriptor.starts_with("()"))
                || (m.name == "valueOf" && m.descriptor.starts_with("(Ljava/lang/String;)")))
        {
            continue;
        }
        if m.name == "<init>" {
            let owner = TypeParameterOwner::Constructor {
                class: header.class_id,
                index: constructors.len() as u32,
            };
            let parts = b.method_parts(ctx, m, method_access, owner, &class_info, true)?;
            constructors.push(JavaConstructor {
                modifiers: modifiers(method_access),
                annotations: parts.annotations.into(),
                is_deprecated_in_javadoc: is_set_u32(method_access, ACC_DEPRECATED),
                type_parameters: parts.type_parameters.into(),
                value_parameters: parts.value_parameters.into(),
                source: None,
            });
        } else {
            let owner = TypeParameterOwner::Method {
                class: header.class_id,
                index: methods.len() as u32,
            };
            let parts = b.method_parts(ctx, m, method_access, owner, &class_info, false)?;
            methods.push(JavaMethod {
                name: Name::new(&m.name),
                modifiers: modifiers(method_access),
                is_native: is_set(method_access, access::NATIVE),
                annotations: parts.annotations.into(),
                is_deprecated_in_javadoc: is_set_u32(method_access, ACC_DEPRECATED),
                type_parameters: parts.type_parameters.into(),
                value_parameters: parts.value_parameters.into(),
                return_type: parts.return_type,
                annotation_parameter_default_value: parts.annotation_default,
                source: None,
            });
        }
    }

    // `ACC_SUPER` is `ACC_IDENTITY` (JEP 401) only in a preview class file of a Valhalla-capable
    // JVM target; any other class is an identity class.
    let uses_value_classes_preview =
        class.minor_version == 0xFFFF && class.major_version >= VALHALLA_MIN_MAJOR;
    let is_value = uses_value_classes_preview
        && !is_interface
        && !is_set(access, access::MODULE)
        && !is_set(access, access::SUPER);

    Ok(JavaClass {
        class_id: header.class_id,
        origin,
        modifiers: class_modifiers,
        annotations: annotations.into(),
        is_deprecated_in_javadoc: is_set_u32(access, ACC_DEPRECATED),
        type_parameters: type_parameters.into(),
        supertypes: std::mem::take(&mut supertypes).into(),
        inner_class_names: header.own_inner_classes.iter().map(|(n, _)| *n).collect(),
        is_interface,
        is_annotation_type: is_set(access, access::ANNOTATION),
        is_enum,
        is_record: is_set_u32(access, ACC_RECORD),
        is_value,
        is_sealed: !permitted_types.is_empty(),
        permitted_types: permitted_types.into(),
        methods: methods.into(),
        fields: fields.into(),
        constructors: constructors.into(),
        record_components: record_components.into(),
        has_default_constructor: false,
    })
}

/// First class file major version of a JVM target where `isJvmTargetValhallaCompatible` holds
/// for preview class files (JDK 28).
const VALHALLA_MIN_MAJOR: u16 = 72;

fn is_set_u32(access: u32, flag: u32) -> bool {
    access & flag != 0
}

/// Visible then invisible type annotations, as ASM visits them.
fn type_annotations<'a, 'b>(
    a: &'b Annotations<'a>,
) -> impl Iterator<Item = (&'b TypeAnnotation<'a>, bool)> {
    a.visible_type
        .iter()
        .map(|t| (t, true))
        .chain(a.invisible_type.iter().map(|t| (t, false)))
}

struct ContainingClassInfo {
    is_enum: bool,
    /// `containingClass.outerClass != null && !containingClass.isStatic`.
    is_inner: bool,
}

struct MethodParts {
    annotations: Vec<JavaAnnotation>,
    type_parameters: Vec<JavaTypeParameter>,
    value_parameters: Vec<JavaValueParameter>,
    return_type: JavaType,
    annotation_default: Option<JavaAnnotationArgument>,
}

enum TypeRefMut<'a> {
    Type(&'a mut JavaType),
    Classifier(&'a mut JavaClassifierType),
}

impl Builder<'_> {
    fn inconsistent(&self, reason: String) -> Error {
        Error::InconsistentClassFile {
            class: self.class_id.as_string(),
            reason,
        }
    }

    /// `parseTypeParametersDeclaration` results resolved in `ctx` (which already has them).
    fn type_parameters(
        &self,
        ctx: &ResolutionContext,
        raw: &[RawTypeParameter],
    ) -> Result<Vec<JavaTypeParameter>> {
        raw.iter()
            .map(|tp| {
                Ok(JavaTypeParameter {
                    name: Name::new(&tp.name),
                    upper_bounds: tp
                        .bounds
                        .iter()
                        .map(|t| ctx.resolve_classifier_type(self.env, t))
                        .collect::<Result<_>>()?,
                    annotations: Vec::new().into(),
                })
            })
            .collect()
    }

    /// `BinaryJavaAnnotation.computeTypeParameterBound`.
    fn type_parameter_bound<'t>(
        &self,
        type_parameters: &'t mut [JavaTypeParameter],
        raw: &[RawTypeParameter],
        type_parameter: u8,
        bound: u8,
    ) -> Result<&'t mut JavaClassifierType> {
        let index = type_parameter as usize;
        let implicit = raw
            .get(index)
            .is_some_and(|tp| tp.has_implicit_object_class_bound);
        let bound_index = if implicit {
            (bound as usize).checked_sub(1)
        } else {
            Some(bound as usize)
        };
        type_parameters
            .get_mut(index)
            .and_then(|tp| bound_index.and_then(|i| tp.upper_bounds.get_mut(i)))
            .ok_or_else(|| {
                self.inconsistent(format!(
                    "type annotation on missing bound {bound} of type parameter {index}"
                ))
            })
    }

    /// `BinaryJavaAnnotation.computeTargetType` + adding the annotation. Nested-type steps are
    /// skipped (upstream TODO); a missing type argument or wildcard bound drops the annotation.
    fn add_at_path(
        &self,
        base: TypeRefMut<'_>,
        path: &[TypePathStep],
        annotation: JavaAnnotation,
    ) -> Result<()> {
        let mut current = base;
        for step in path {
            current = match (step, current) {
                (TypePathStep::Nested, c) => c,
                (TypePathStep::TypeArgument(i), TypeRefMut::Classifier(c))
                | (TypePathStep::TypeArgument(i), TypeRefMut::Type(JavaType::Classifier(c))) => {
                    match c.type_arguments.get_mut(*i as usize) {
                        Some(t) => TypeRefMut::Type(t),
                        None => return Ok(()),
                    }
                }
                (TypePathStep::WildcardBound, TypeRefMut::Type(JavaType::Wildcard(w))) => {
                    match &mut w.bound {
                        Some(b) => TypeRefMut::Type(b),
                        None => return Ok(()),
                    }
                }
                (TypePathStep::Array, TypeRefMut::Type(JavaType::Array(a))) => {
                    TypeRefMut::Type(&mut a.component_type)
                }
                (step, _) => {
                    return Err(self.inconsistent(format!(
                        "type path step {step:?} does not fit the annotated type"
                    )))
                }
            };
        }
        match current {
            TypeRefMut::Type(t) => t.annotations_mut().push(annotation),
            TypeRefMut::Classifier(c) => c.annotations.push(annotation),
        }
        Ok(())
    }

    /// Declaration annotations: visible then invisible.
    fn annotations(
        &self,
        a: &Annotations<'_>,
        lazy: &ResolutionContext,
        eager: &ResolutionContext,
    ) -> Result<Vec<JavaAnnotation>> {
        a.visible
            .iter()
            .chain(&a.invisible)
            .map(|an| self.annotation(an, lazy, eager, false))
            .collect()
    }

    /// `BinaryJavaAnnotation`. `lazy` resolves what upstream resolves on demand (after the class
    /// was read), `eager` maps enum class names as `visitEnum` does at visiting time.
    fn annotation(
        &self,
        a: &Annotation<'_>,
        lazy: &ResolutionContext,
        eager: &ResolutionContext,
        is_freshly_supported_type_use: bool,
    ) -> Result<JavaAnnotation> {
        let internal_name = descriptor_internal_name(&a.type_descriptor);
        let class_id = match lazy.resolve_by_internal_name(self.env, internal_name)? {
            JavaClassifier::Class(id) => id,
            JavaClassifier::Unresolved(fq) => top_level_class_id(&fq.as_string()),
            JavaClassifier::TypeParameter(_) => {
                unreachable!("internal names never resolve to type parameters")
            }
        };
        let arguments = a
            .elements
            .iter()
            .map(|(name, value)| self.argument(argument_name(name), value, lazy, eager))
            .collect::<Result<_>>()?;
        Ok(JavaAnnotation {
            class_id: Some(class_id),
            arguments,
            is_freshly_supported_type_use,
        })
    }

    /// `BinaryJavaAnnotationVisitor`.
    fn argument(
        &self,
        name: Option<Name>,
        value: &ElementValue<'_>,
        lazy: &ResolutionContext,
        eager: &ResolutionContext,
    ) -> Result<JavaAnnotationArgument> {
        let literal = |c| JavaAnnotationArgumentValue::Literal(Some(c));
        let value = match value {
            ElementValue::Byte(v) => literal(JavaConstant::Byte(*v)),
            ElementValue::Char(v) => literal(JavaConstant::Char(*v)),
            ElementValue::Double(v) => literal(JavaConstant::Double(*v)),
            ElementValue::Float(v) => literal(JavaConstant::Float(*v)),
            ElementValue::Int(v) => literal(JavaConstant::Int(*v)),
            ElementValue::Long(v) => literal(JavaConstant::Long(*v)),
            ElementValue::Short(v) => literal(JavaConstant::Short(*v)),
            ElementValue::Boolean(v) => literal(JavaConstant::Boolean(*v)),
            ElementValue::String(v) => literal(JavaConstant::String(v.as_ref().into())),
            ElementValue::Enum {
                type_descriptor,
                const_name,
            } => {
                // A nested enum of an unrelated class keeps its `$` without InnerClasses
                // information; resolving it could recurse into this very class, so the simple
                // `$` heuristic is used instead (see upstream `visitEnum`).
                let internal_name = descriptor_internal_name(type_descriptor);
                let mut enum_class_id = eager.map_internal_name_to_class_id(internal_name);
                if enum_class_id.as_string().contains('$') {
                    if let Some(h) =
                        context::convert_nested_class_internal_name_with_simple_heuristic(
                            internal_name,
                        )
                    {
                        enum_class_id = h;
                    }
                }
                JavaAnnotationArgumentValue::EnumValue {
                    enum_class_id: Some(enum_class_id),
                    entry_name: Some(Name::new(const_name)),
                }
            }
            ElementValue::Class(descriptor) => JavaAnnotationArgumentValue::ClassObject(
                lazy.resolve(self.env, &parse_field_type(descriptor)?)?,
            ),
            ElementValue::Annotation(a) => JavaAnnotationArgumentValue::Annotation(Box::new(
                self.annotation(a, lazy, eager, false)?,
            )),
            ElementValue::Array(values) => JavaAnnotationArgumentValue::Array(
                values
                    .iter()
                    .map(|v| self.argument(None, v, lazy, eager))
                    .collect::<Result<_>>()?,
            ),
        };
        Ok(JavaAnnotationArgument { name, value })
    }

    /// `visitField` + `AnnotationsCollectorFieldVisitor`.
    fn field(&self, ctx: &ResolutionContext, f: &FieldInfo<'_>) -> Result<Option<JavaField>> {
        let field_access = asm_access(f.access_flags, f.synthetic_attribute, f.deprecated);
        if is_set(field_access, access::SYNTHETIC) {
            return Ok(None);
        }
        let mut ty = ctx.resolve(
            self.env,
            &parse_field_type(f.signature.as_deref().unwrap_or(&f.descriptor))?,
        )?;
        let initializer_value = f.constant_value.as_ref().map(|v| process_value(v, &ty));
        let annotations = self.annotations(&f.annotations, ctx, ctx)?;
        for (ta, _) in type_annotations(&f.annotations) {
            if let TypeAnnotationTarget::Empty { target_type: 0x13 } = ta.target {
                let annotation = self.annotation(&ta.annotation, ctx, ctx, true)?;
                self.add_at_path(TypeRefMut::Type(&mut ty), &ta.type_path, annotation)?;
            }
        }
        Ok(Some(JavaField {
            name: Name::new(&f.name),
            modifiers: modifiers(field_access),
            annotations: annotations.into(),
            is_deprecated_in_javadoc: is_set_u32(field_access, ACC_DEPRECATED),
            is_enum_entry: is_set(field_access, access::ENUM),
            ty,
            has_constant_not_null_initializer: initializer_value.is_some(),
            // Only constant initializers are encoded in class files.
            has_initializer: initializer_value.is_some(),
            initializer_value,
            source: None,
        }))
    }

    /// `BinaryJavaMethodBase.create` + `AnnotationsAndParameterCollectorMethodVisitor`.
    fn method_parts(
        &self,
        parent_context: &ResolutionContext,
        m: &MethodInfo<'_>,
        method_access: u32,
        owner: TypeParameterOwner,
        class_info: &ContainingClassInfo,
        is_constructor: bool,
    ) -> Result<MethodParts> {
        let env = self.env;
        let is_varargs = is_set(method_access, access::VARARGS);
        let is_inner_class_constructor = is_constructor && class_info.is_inner;
        let is_enum_constructor = class_info.is_enum && is_constructor;
        let param_ignore_count = if is_enum_constructor {
            2
        } else if is_inner_class_constructor {
            1
        } else {
            0
        };

        let descriptor = parse_method_signature(&m.descriptor)?;
        let parameters_count_in_method_desc = descriptor.parameters.len();
        let descriptor_parameter_count =
            parameters_count_in_method_desc.saturating_sub(param_ignore_count);

        // JVM specs allow disagreements between signature and descriptor (KT-38325): the
        // signature is used unless it has fewer parameters than the descriptor.
        let from_signature = match &m.signature {
            Some(sig) => {
                let parsed = parse_method_signature(sig)?;
                (parsed.parameters.len() >= descriptor_parameter_count).then_some(parsed)
            }
            None => None,
        };
        let (type_parameters, mut parameter_types, mut return_type, raw_type_parameters) =
            match from_signature {
                Some(sig) => {
                    let mut method_context = parent_context.clone();
                    for tp in &sig.type_parameters {
                        let name = Name::new(&tp.name);
                        method_context
                            .add_type_parameter(&tp.name, JavaTypeParameterRef { owner, name });
                    }
                    let type_parameters =
                        self.type_parameters(&method_context, &sig.type_parameters)?;
                    let parameter_types = sig
                        .parameters
                        .iter()
                        .map(|t| method_context.resolve(env, t))
                        .collect::<Result<Vec<_>>>()?;
                    let return_type = method_context.resolve(env, &sig.return_type)?;
                    (
                        type_parameters,
                        parameter_types,
                        return_type,
                        sig.type_parameters,
                    )
                }
                None => {
                    let parameter_types = descriptor.parameters
                        [param_ignore_count.min(descriptor.parameters.len())..]
                        .iter()
                        .map(|t| parent_context.resolve(env, t))
                        .collect::<Result<Vec<_>>>()?;
                    let return_type = parent_context.resolve(env, &descriptor.return_type)?;
                    (Vec::new(), parameter_types, return_type, Vec::new())
                }
            };
        let mut type_parameters = type_parameters;

        let param_count = parameter_types.len();
        let mut names: Vec<Option<Name>> = vec![None; param_count];
        let mut param_annotations: Vec<Vec<JavaAnnotation>> = vec![Vec::new(); param_count];

        // visitParameter (MethodParameters).
        if let Some(params) = &m.parameters {
            for (parameter_index, p) in params.iter().enumerate() {
                let Some(name) = &p.name else { continue };
                let Some(index) = parameter_index.checked_sub(param_ignore_count) else {
                    continue;
                };
                let slot = names.get_mut(index).ok_or_else(|| {
                    self.inconsistent(format!(
                        "no parameter with index {parameter_index}-{param_ignore_count} (name={name}) in method {}",
                        m.name
                    ))
                })?;
                *slot = Some(Name::new(name));
            }
        }

        let annotations = self.annotations(&m.annotations, parent_context, parent_context)?;

        // visitTypeAnnotation.
        for (ta, _) in type_annotations(&m.annotations) {
            let has_path = !ta.type_path.is_empty();
            match ta.target {
                TypeAnnotationTarget::Empty { target_type: 0x14 } => {
                    if is_constructor {
                        continue;
                    }
                    let annotation =
                        self.annotation(&ta.annotation, parent_context, parent_context, has_path)?;
                    self.add_at_path(
                        TypeRefMut::Type(&mut return_type),
                        &ta.type_path,
                        annotation,
                    )?;
                }
                TypeAnnotationTarget::TypeParameter {
                    target_type: 0x01,
                    index,
                } => {
                    let annotation =
                        self.annotation(&ta.annotation, parent_context, parent_context, true)?;
                    let tp = type_parameters.get_mut(index as usize).ok_or_else(|| {
                        self.inconsistent(format!(
                            "type annotation on missing type parameter {index} of {}",
                            m.name
                        ))
                    })?;
                    tp.annotations.push(annotation);
                }
                TypeAnnotationTarget::FormalParameter { index } => {
                    let annotation =
                        self.annotation(&ta.annotation, parent_context, parent_context, has_path)?;
                    let ty = parameter_types.get_mut(index as usize).ok_or_else(|| {
                        self.inconsistent(format!(
                            "type annotation on missing parameter {index} of {}",
                            m.name
                        ))
                    })?;
                    self.add_at_path(TypeRefMut::Type(ty), &ta.type_path, annotation)?;
                }
                TypeAnnotationTarget::TypeParameterBound {
                    target_type: 0x12,
                    type_parameter,
                    bound,
                } => {
                    let annotation =
                        self.annotation(&ta.annotation, parent_context, parent_context, true)?;
                    let base = self.type_parameter_bound(
                        &mut type_parameters,
                        &raw_type_parameters,
                        type_parameter,
                        bound,
                    )?;
                    self.add_at_path(TypeRefMut::Classifier(base), &ta.type_path, annotation)?;
                }
                _ => {}
            }
        }

        // visitParameterAnnotation: the attribute's numbering may omit leading synthetic or
        // mandated parameters; align its end with the descriptor's.
        for list in [
            &m.visible_parameter_annotations,
            &m.invisible_parameter_annotations,
        ] {
            let Some(list) = list else { continue };
            let annotable_parameter_count = list.len();
            for (parameter, annotations_of_parameter) in list.iter().enumerate() {
                let absolute = (parameter + parameters_count_in_method_desc) as isize
                    - annotable_parameter_count as isize;
                let index = absolute - param_ignore_count as isize;
                if index < 0 {
                    continue;
                }
                for an in annotations_of_parameter {
                    let annotation = self.annotation(an, parent_context, parent_context, false)?;
                    param_annotations
                        .get_mut(index as usize)
                        .ok_or_else(|| {
                            self.inconsistent(format!(
                                "parameter annotation on missing parameter {index} of {}",
                                m.name
                            ))
                        })?
                        .push(annotation);
                }
            }
        }

        let annotation_default = match (&m.annotation_default, is_constructor) {
            (Some(v), false) => Some(self.argument(None, v, parent_context, parent_context)?),
            _ => None,
        };

        let value_parameters = parameter_types
            .drain(..)
            .zip(names)
            .zip(param_annotations)
            .enumerate()
            .map(|(i, ((ty, name), annotations))| JavaValueParameter {
                name,
                annotations: annotations.into(),
                ty,
                is_vararg: is_varargs && i == param_count - 1,
                is_from_source: false,
                source: None,
            })
            .collect();

        Ok(MethodParts {
            annotations,
            type_parameters,
            value_parameters,
            return_type,
            annotation_default,
        })
    }
}

/// `Type.getType(desc).internalName` for an object descriptor.
fn descriptor_internal_name(descriptor: &str) -> &str {
    descriptor
        .strip_prefix('L')
        .and_then(|d| d.strip_suffix(';'))
        .unwrap_or(descriptor)
}

/// `PlainJavaAnnotationArgument.name`: invalid identifiers become `null`.
fn argument_name(name: &str) -> Option<Name> {
    is_valid_identifier(name).then(|| Name::new(name))
}

/// `BinaryJavaClass.processValue`: int-like constants come as `Int`; only `boolean` and `char`
/// fields get their own representation (`byte`/`short` constants stay `Int`).
fn process_value(value: &Constant<'_>, field_type: &JavaType) -> JavaConstant {
    match value {
        Constant::Integer(v) => match field_type {
            JavaType::Primitive(JavaPrimitiveType {
                ty: Some(PrimitiveType::Boolean),
                ..
            }) => match v {
                0 => JavaConstant::Boolean(false),
                1 => JavaConstant::Boolean(true),
                _ => JavaConstant::Int(*v),
            },
            JavaType::Primitive(JavaPrimitiveType {
                ty: Some(PrimitiveType::Char),
                ..
            }) => JavaConstant::Char(*v as u16),
            _ => JavaConstant::Int(*v),
        },
        Constant::Float(v) => JavaConstant::Float(*v),
        Constant::Long(v) => JavaConstant::Long(*v),
        Constant::Double(v) => JavaConstant::Double(*v),
        Constant::String(s) => JavaConstant::String(s.as_ref().into()),
    }
}
