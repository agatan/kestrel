//! Source annotation routing for JVM headers; retains explicit use-site targets.
use crate::body::BodyPhase;
use ktrs_jvm::classfile::writer::MethodWriter;
use ktrs_jvm::classfile::{access, Annotation, Annotations, ElementValue};
use ktrs_sema::hir::{AnnotationUseSiteTarget as Target, DeclKind, ExprKind};
use ktrs_sema::symbols::{
    AnnotationValue, CallableSymbol, ConstValue, Origin, SessionId, ValueParam,
};

pub(super) fn annotations(
    phase: &'static BodyPhase,
    session: SessionId,
    values: &[AnnotationValue],
) -> Result<Annotations<'static>, String> {
    let mut result = Annotations::default();
    for value in values {
        let retention = retention(phase, session, value)?;
        if retention == "SOURCE" {
            continue;
        }
        let annotation = annotation(phase, session, value)?;
        if retention == "BINARY" || retention == "CLASS" {
            result.invisible.push(annotation);
        } else {
            result.visible.push(annotation);
        }
    }
    Ok(result)
}
fn java_meta_annotation(value: &AnnotationValue) -> Result<Option<Annotation<'static>>, String> {
    let (name, elements) = match value.class_id.as_string().as_str() {
        "kotlin/annotation/Retention" => {
            let Some((_, ConstValue::Enum(_, policy))) = value.arguments.first() else {
                return Err("Kotlin @Retention requires a policy".into());
            };
            let policy = match policy.as_str() {
                "BINARY" => "CLASS",
                "SOURCE" => "SOURCE",
                "RUNTIME" => "RUNTIME",
                _ => return Err("unknown Kotlin annotation retention".into()),
            };
            (
                "Retention",
                vec![(
                    "value".into(),
                    ElementValue::Enum {
                        type_descriptor: "Ljava/lang/annotation/RetentionPolicy;".into(),
                        const_name: policy.into(),
                    },
                )],
            )
        }
        "kotlin/annotation/MustBeDocumented" => ("Documented", Vec::new()),
        "kotlin/annotation/Target" => {
            let mut targets = Vec::new();
            for (_, arg) in &value.arguments {
                let values = match arg {
                    ConstValue::Array(values) => values.as_slice(),
                    value => std::slice::from_ref(value),
                };
                for value in values {
                    let ConstValue::Enum(_, target) = value else {
                        return Err("Kotlin @Target requires annotation targets".into());
                    };
                    let target = match target.as_str() {
                        "CLASS" => "TYPE",
                        "ANNOTATION_CLASS" => "ANNOTATION_TYPE",
                        "TYPE_PARAMETER" => "TYPE_PARAMETER",
                        "FIELD" => "FIELD",
                        "LOCAL_VARIABLE" => "LOCAL_VARIABLE",
                        "VALUE_PARAMETER" => "PARAMETER",
                        "CONSTRUCTOR" => "CONSTRUCTOR",
                        "FUNCTION" | "PROPERTY_GETTER" | "PROPERTY_SETTER" => "METHOD",
                        "TYPE" => "TYPE_USE",
                        "PROPERTY" | "EXPRESSION" | "FILE" => continue,
                        _ => return Err("unknown Kotlin annotation target".into()),
                    };
                    if !targets.contains(&target) {
                        targets.push(target);
                    }
                }
            }
            // An EnumSet: ElementType declaration order.
            const ORDER: [&str; 10] = [
                "TYPE", "FIELD", "METHOD", "PARAMETER", "CONSTRUCTOR", "LOCAL_VARIABLE",
                "ANNOTATION_TYPE", "PACKAGE", "TYPE_PARAMETER", "TYPE_USE",
            ];
            targets.sort_by_key(|t| ORDER.iter().position(|o| o == t));
            (
                "Target",
                vec![(
                    "value".into(),
                    ElementValue::Array(
                        targets
                            .into_iter()
                            .map(|target| ElementValue::Enum {
                                type_descriptor: "Ljava/lang/annotation/ElementType;".into(),
                                const_name: target.into(),
                            })
                            .collect(),
                    ),
                )],
            )
        }
        _ => return Ok(None),
    };
    Ok(Some(Annotation {
        type_descriptor: format!("Ljava/lang/annotation/{name};").into(),
        elements,
    }))
}
/// Kotlin meta-annotations get their Java equivalents after the declared annotations, in
/// the order Documented, Retention, Target (AdditionalClassAnnotationLowering). Annotation
/// classes default to runtime retention in Kotlin, while Java defaults to CLASS.
pub(super) fn annotation_class_annotations(
    phase: &'static BodyPhase,
    session: SessionId,
    values: &[AnnotationValue],
) -> Result<Annotations<'static>, String> {
    let mut result = annotations(phase, session, values)?;
    let mut java = Vec::new();
    for value in values {
        if let Some(annotation) = java_meta_annotation(value)? {
            java.push(annotation);
        }
    }
    let rank = |a: &Annotation<'static>| match a.type_descriptor.as_ref() {
        "Ljava/lang/annotation/Documented;" => 0,
        "Ljava/lang/annotation/Retention;" => 1,
        _ => 2,
    };
    java.sort_by_key(rank);
    let has_retention = java.iter().any(|a| rank(a) == 1);
    let insert_at = java.iter().take_while(|a| rank(a) == 0).count();
    if !has_retention {
        java.insert(insert_at, Annotation {
            type_descriptor: "Ljava/lang/annotation/Retention;".into(),
            elements: vec![(
                "value".into(),
                ElementValue::Enum {
                    type_descriptor: "Ljava/lang/annotation/RetentionPolicy;".into(),
                    const_name: "RUNTIME".into(),
                },
            )],
        });
    }
    result.visible.extend(java);
    Ok(result)
}
/// `nonSourceAnnotations`: the annotations kept in class files and (since 2.4,
/// AnnotationsInMetadata) in Kotlin metadata.
pub(super) fn retained(
    phase: &'static BodyPhase,
    session: SessionId,
    values: &[AnnotationValue],
) -> Result<Vec<AnnotationValue>, String> {
    let mut out = Vec::new();
    for value in values {
        if retention(phase, session, value)? != "SOURCE" {
            out.push(value.clone());
        }
    }
    Ok(out)
}
fn retention(
    phase: &'static BodyPhase,
    session: SessionId,
    value: &AnnotationValue,
) -> Result<String, String> {
    let class = phase
        .r
        .class_like(session, value.class_id)
        .ok_or_else(|| format!("annotation class is unresolved: {}", value.class_id))?;
    let own = class
        .data()
        .annotations
        .get()
        .map(|v| v.as_ref())
        .unwrap_or(&[]);
    for annotation in own {
        if matches!(
            annotation.class_id.as_string().as_str(),
            "kotlin/annotation/Retention" | "java/lang/annotation/Retention"
        ) {
            return match annotation.arguments.first().map(|(_, value)| value) {
                Some(ConstValue::Enum(_, name)) => Ok(name.as_str().into()),
                _ => Err(format!(
                    "annotation retention could not be evaluated: {}",
                    value.class_id
                )),
            };
        }
    }
    // Java's default retention is CLASS; Kotlin's is RUNTIME.
    Ok(if matches!(
        class.data().origin,
        Origin::Java { .. } | Origin::JavaSource { .. }
    ) {
        "CLASS"
    } else {
        "RUNTIME"
    }
    .into())
}
/// A class-file annotation; vararg parameters without arguments are written as empty arrays.
fn annotation(phase: &'static BodyPhase, session: SessionId, value: &AnnotationValue) -> Result<Annotation<'static>, String> {
    let mut elements: Vec<(std::borrow::Cow<'static, str>, ElementValue<'static>)> = value
        .arguments
        .iter()
        .map(|(name, value)| Ok((name.as_str().to_owned().into(), element(phase, session, value)?)))
        .collect::<Result<_, String>>()?;
    let parameters = phase
        .r
        .class_like(session, value.class_id)
        .and_then(crate::java::facade::class_members)
        .and_then(|m| m.constructors.first().copied())
        .and_then(|ctor| ctor.data().signature.get())
        .map(|sig| sig.value_parameters.to_vec())
        .unwrap_or_default();
    for parameter in parameters {
        if parameter.vararg_element.is_some() && !value.arguments.iter().any(|(n, _)| *n == parameter.name) {
            elements.push((parameter.name.as_str().to_owned().into(), ElementValue::Array(Vec::new())));
        }
    }
    Ok(Annotation { type_descriptor: format!("L{};", super::internal(value.class_id)).into(), elements })
}
fn element(phase: &'static BodyPhase, session: SessionId, value: &ConstValue) -> Result<ElementValue<'static>, String> {
    Ok(match value {
        ConstValue::Bool(v) => ElementValue::Boolean(*v),
        ConstValue::Byte(v) => ElementValue::Byte(*v),
        ConstValue::Short(v) => ElementValue::Short(*v),
        ConstValue::Char(v) => ElementValue::Char(*v),
        ConstValue::Int(v) => ElementValue::Int(*v),
        ConstValue::Long(v) => ElementValue::Long(*v),
        ConstValue::Float(v) => ElementValue::Float(*v),
        ConstValue::Double(v) => ElementValue::Double(*v),
        ConstValue::String(v) => ElementValue::String(v.to_string().into()),
        ConstValue::Enum(class, name) => ElementValue::Enum {
            type_descriptor: format!("L{};", super::internal(*class)).into(),
            const_name: name.as_str().to_owned().into(),
        },
        ConstValue::Class(ty) => ElementValue::Class(super::descriptor(*ty, false, false)?.into()),
        ConstValue::Array(values) => {
            ElementValue::Array(values.iter().map(|v| element(phase, session, v)).collect::<Result<_, _>>()?)
        }
        ConstValue::Annotation(value) => ElementValue::Annotation(annotation(phase, session, value)?),
        _ => return Err("unsupported JVM annotation constant".into()),
    })
}
pub(super) fn merge(target: &mut Annotations<'static>, source: Annotations<'static>) {
    target.visible.extend(source.visible);
    target.invisible.extend(source.invisible);
    target.visible_type.extend(source.visible_type);
    target.invisible_type.extend(source.invisible_type);
}
fn raw_annotations(
    phase: &'static BodyPhase,
    symbol: CallableSymbol,
) -> Result<Vec<(Option<Target>, AnnotationValue)>, String> {
    let Origin::Source { decl, .. } = symbol.data().origin else {
        return Ok(Vec::new());
    };
    raw_decl_annotations(phase, symbol, decl)
}
/// Annotations written on `decl` (e.g. a backing field), evaluated in `symbol`'s scope.
fn raw_decl_annotations(
    phase: &'static BodyPhase,
    symbol: CallableSymbol,
    decl: ktrs_sema::hir::DeclId,
) -> Result<Vec<(Option<Target>, AnnotationValue)>, String> {
    let Origin::Source { file, .. } = symbol.data().origin else {
        return Ok(Vec::new());
    };
    let hir = phase.r.hir_file(file);
    hir.decl(decl)
        .annotations
        .iter()
        .map(|&expr| {
            let ExprKind::AnnotationCall {
                use_site_target, ..
            } = &hir.expr(expr).kind
            else {
                return Err("invalid declaration annotation expression".into());
            };
            let value = crate::phases::annotations::header_annotation_value(phase.r, symbol, expr)
                .ok_or_else(|| {
                    format!("annotation arguments are unresolved on {}", symbol.name())
                })?;
            Ok((*use_site_target, value))
        })
        .collect()
}
/// Adds user parameter annotations, marker flags and @Throws exceptions. Existing nullability
/// annotations are retained, with receiver/context parameters accounted for by the caller's table.
pub(super) fn apply_callable(
    phase: &'static BodyPhase,
    session: SessionId,
    symbol: CallableSymbol,
    method: &mut MethodWriter,
    params: &[ValueParam],
) -> Result<(), String> {
    let values = symbol
        .data()
        .annotations
        .get()
        .map(|a| a.as_ref())
        .unwrap_or(&[]);
    for value in values {
        match value.class_id.as_string().as_str() {
            "kotlin/Deprecated" => method.deprecated = true,
            "kotlin/jvm/JvmSynthetic" => method.access_flags |= access::SYNTHETIC,
            "kotlin/jvm/Synchronized" | "kotlin/concurrent/Synchronized" => method.access_flags |= access::SYNCHRONIZED,
            "kotlin/jvm/Strictfp" => method.access_flags |= access::STRICT,
            "kotlin/jvm/Throws" | "kotlin/Throws" => {
                for (_, value) in &value.arguments {
                    let values = match value {
                        ConstValue::Array(values) => values.as_slice(),
                        value => std::slice::from_ref(value),
                    };
                    for value in values {
                        let ConstValue::Class(ty) = value else {
                            return Err("@Throws requires class literals".into());
                        };
                        let mut class = ty.class_id().ok_or("@Throws argument has no class")?;
                        // `kotlin.IllegalStateException` etc. are typealiases of Java classes.
                        if let Some(expansion) = phase
                            .r
                            .class_like(session, class)
                            .and_then(|c| c.data().alias_expansion.get().copied())
                        {
                            class = expansion.class_id().ok_or("@Throws typealias does not expand to a class")?;
                        }
                        method.exceptions.push(super::mapped(class));
                    }
                }
            }
            _ => {}
        }
    }
    let signature = symbol
        .data()
        .signature
        .get()
        .ok_or("callable signature missing during annotation emission")?;
    let prefix = signature.context_parameters.len() + usize::from(signature.receiver.is_some());
    let total = prefix
        + params.len()
        + usize::from(
            symbol
                .data()
                .status
                .get()
                .is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::SUSPEND)),
        );
    method.parameter_annotations.resize(total, Vec::new());
    method
        .invisible_parameter_annotations
        .resize(total, Vec::new());
    for (index, param) in params.iter().enumerate() {
        let Some(parameter) = param.symbol else {
            continue;
        };
        let values = parameter_annotations(phase, session, parameter)?;
        let annotations = annotations(phase, session, &values)?;
        method.parameter_annotations[prefix + index].extend(annotations.visible);
        method.invisible_parameter_annotations[prefix + index].extend(annotations.invisible);
    }
    Ok(())
}
/// The annotations a value parameter keeps; a constructor `val`/`var` parameter keeps those
/// whose (explicit or default) target is the parameter.
pub(super) fn parameter_annotations(
    phase: &'static BodyPhase,
    session: SessionId,
    parameter: CallableSymbol,
) -> Result<Vec<AnnotationValue>, String> {
    let constructor_property = match parameter.data().origin {
        Origin::Source { file, decl, .. } => {
            matches!(&phase.r.hir_file(file).decl(decl).kind,DeclKind::ValueParameter(p) if p.val_or_var.is_some())
        }
        _ => false,
    };
    let mut values = Vec::new();
    for (target, value) in raw_annotations(phase, parameter)? {
        let accept = match target {
            Some(Target::ConstructorParameter | Target::All | Target::SetterParameter) => true,
            None if constructor_property => {
                let targets = annotation_targets(phase, session, &value)?;
                targets.is_empty()
                    || targets
                        .iter()
                        .any(|s| s == "VALUE_PARAMETER" || s == "PARAMETER")
            }
            None => true,
            _ => false,
        };
        if accept {
            values.push(value);
        }
    }
    Ok(values)
}
/// A property's source annotations by the JVM element they end up on.
#[derive(Default)]
pub(super) struct PropertyAnnotations {
    pub field: Vec<AnnotationValue>,
    pub getter: Vec<AnnotationValue>,
    pub setter: Vec<AnnotationValue>,
    pub property: Vec<AnnotationValue>,
    pub setter_parameter: Vec<AnnotationValue>,
    pub receiver: Vec<AnnotationValue>,
}
/// Resolves explicit targets before they are erased by semantic AnnotationValue publication.
pub(super) fn property_annotations(
    phase: &'static BodyPhase,
    session: SessionId,
    symbol: CallableSymbol,
) -> Result<PropertyAnnotations, String> {
    let mut out = PropertyAnnotations::default();
    // The raw FIR builder moves `@field:` annotations onto the backing field declaration.
    let mut raw = raw_annotations(phase, symbol)?;
    if let Origin::Source { file, decl, .. } = symbol.data().origin {
        if let DeclKind::Property(p) = &phase.r.hir_file(file).decl(decl).kind {
            if let Some(field) = p.backing_field {
                raw.extend(raw_decl_annotations(phase, symbol, field)?.into_iter().map(|(_, v)| (Some(Target::Field), v)));
            }
            // ... and `@setparam:` ones onto the setter's parameter.
            if let Some(setter) = p.setter {
                if let DeclKind::PropertyAccessor(a) = &phase.r.hir_file(file).decl(setter).kind {
                    for &parameter in &a.value_parameters {
                        raw.extend(
                            raw_decl_annotations(phase, symbol, parameter)?
                                .into_iter()
                                .map(|(_, v)| (Some(Target::SetterParameter), v)),
                        );
                    }
                }
            }
        }
    }
    for (target, value) in raw {
        let target = match target {
            Some(target) => target,
            None => {
                let targets = annotation_targets(phase, session, &value)?;
                let constructor_property = match symbol.data().origin {
                    Origin::Source { file, decl, .. } => {
                        matches!(&phase.r.hir_file(file).decl(decl).kind,DeclKind::Property(p) if p.from_parameter.is_some())
                    }
                    _ => false,
                };
                if constructor_property
                    && (targets.is_empty()
                        || targets
                            .iter()
                            .any(|s| s == "VALUE_PARAMETER" || s == "PARAMETER"))
                {
                    Target::ConstructorParameter
                } else {
                    default_property_target(phase, session, &value)?
                }
            }
        };
        match target {
            Target::Field => out.field.push(value),
            Target::Property => out.property.push(value),
            Target::PropertyGetter => out.getter.push(value),
            Target::PropertySetter => out.setter.push(value),
            Target::SetterParameter => out.setter_parameter.push(value),
            Target::Receiver => out.receiver.push(value),
            Target::ConstructorParameter => {}
            Target::All | Target::PropertyDelegateField | Target::File => {
                return Err(format!(
                    "unsupported JVM property annotation target: {target:?}"
                ))
            }
        }
    }
    if let Some(accessors) = symbol.data().accessors.get() {
        // Explicit accessor declaration annotations; targeted property annotations were handled above.
        for (accessor, output) in [
            (accessors.getter, &mut out.getter),
            (accessors.setter, &mut out.setter),
        ] {
            if let Some(accessor) = accessor {
                output.extend(raw_annotations(phase, accessor)?.into_iter().map(|(_, value)| value));
            }
        }
    }
    Ok(out)
}
fn default_property_target(
    phase: &'static BodyPhase,
    session: SessionId,
    value: &AnnotationValue,
) -> Result<Target, String> {
    let targets = annotation_targets(phase, session, value)?;
    if targets.is_empty() || targets.iter().any(|s| s == "PROPERTY") {
        Ok(Target::Property)
    } else if targets.iter().any(|s| s == "FIELD") {
        Ok(Target::Field)
    } else {
        Err(format!(
            "annotation has no supported default property target: {}",
            value.class_id
        ))
    }
}
fn annotation_targets(
    phase: &'static BodyPhase,
    session: SessionId,
    value: &AnnotationValue,
) -> Result<Vec<String>, String> {
    let class = phase
        .r
        .class_like(session, value.class_id)
        .ok_or("annotation class missing")?;
    let mut targets = Vec::new();
    for target in class
        .data()
        .annotations
        .get()
        .map(|a| a.as_ref())
        .unwrap_or(&[])
    {
        if matches!(
            target.class_id.as_string().as_str(),
            "kotlin/annotation/Target" | "java/lang/annotation/Target"
        ) {
            for (_, value) in &target.arguments {
                let values = match value {
                    ConstValue::Array(values) => values.as_slice(),
                    value => std::slice::from_ref(value),
                };
                for value in values {
                    if let ConstValue::Enum(_, name) = value {
                        targets.push(name.as_str().to_owned());
                    }
                }
            }
        }
    }
    Ok(targets)
}

/// Resolves an annotation constructor parameter's default without running executable bodies.
/// Header mode writes it only to metadata (`annotationParameterDefaultValue`), not as a JVM
/// AnnotationDefault attribute.
pub(super) fn annotation_default(
    phase: &'static BodyPhase,
    parameter: CallableSymbol,
) -> Result<Option<ConstValue>, String> {
    let Origin::Source { file, decl, .. } = parameter.data().origin else {
        return Ok(None);
    };
    let hir = phase.r.hir_file(file);
    let DeclKind::ValueParameter(value) = &hir.decl(decl).kind else {
        return Ok(None);
    };
    let Some(code) = value.default_value else {
        return Ok(None);
    };
    let ty = *parameter
        .data()
        .return_type
        .get()
        .ok_or("annotation parameter type missing")?;
    let value = crate::phases::annotations::header_constant_value(phase.r, parameter, code, ty)
        .ok_or("annotation default could not be evaluated")?;
    Ok(Some(value))
}
