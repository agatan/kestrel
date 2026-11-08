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
        // Kotlin meta-annotations also have JVM equivalents for Java/KSP consumers.
        if let Some(java) = java_meta_annotation(value)? {
            if !result
                .visible
                .iter()
                .any(|a| a.type_descriptor == java.type_descriptor)
            {
                result.visible.push(java);
            }
        }
        let annotation = annotation(value)?;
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
/// Annotation classes default to runtime retention in Kotlin, while Java defaults to CLASS.
pub(super) fn annotation_class_annotations(
    phase: &'static BodyPhase,
    session: SessionId,
    values: &[AnnotationValue],
) -> Result<Annotations<'static>, String> {
    let mut result = annotations(phase, session, values)?;
    if !result
        .visible
        .iter()
        .any(|a| a.type_descriptor == "Ljava/lang/annotation/Retention;")
    {
        result.visible.push(Annotation {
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
    Ok(result)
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
fn annotation(value: &AnnotationValue) -> Result<Annotation<'static>, String> {
    Ok(Annotation {
        type_descriptor: format!("L{};", super::internal(value.class_id)).into(),
        elements: value
            .arguments
            .iter()
            .map(|(name, value)| Ok((name.as_str().to_owned().into(), element(value)?)))
            .collect::<Result<_, String>>()?,
    })
}
fn element(value: &ConstValue) -> Result<ElementValue<'static>, String> {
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
            ElementValue::Array(values.iter().map(element).collect::<Result<_, _>>()?)
        }
        ConstValue::Annotation(value) => ElementValue::Annotation(annotation(value)?),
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
    let Origin::Source { file, decl, .. } = symbol.data().origin else {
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
                        let class = ty.class_id().ok_or("@Throws argument has no class")?;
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
        let raw = raw_annotations(phase, parameter)?;
        let constructor_property = match parameter.data().origin {
            Origin::Source { file, decl, .. } => {
                matches!(&phase.r.hir_file(file).decl(decl).kind,DeclKind::ValueParameter(p) if p.val_or_var.is_some())
            }
            _ => false,
        };
        let mut values = Vec::new();
        for (target, value) in raw {
            let accept = match target {
                Some(Target::ConstructorParameter | Target::All) => true,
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
        let annotations = annotations(phase, session, &values)?;
        method.parameter_annotations[prefix + index].extend(annotations.visible);
        method.invisible_parameter_annotations[prefix + index].extend(annotations.invisible);
    }
    Ok(())
}
#[derive(Default)]
pub(super) struct PropertyAnnotations {
    pub field: Annotations<'static>,
    pub getter: Annotations<'static>,
    pub setter: Annotations<'static>,
    pub property: Annotations<'static>,
    pub setter_parameter: Annotations<'static>,
    pub receiver: Annotations<'static>,
}
/// Resolves explicit targets before they are erased by semantic AnnotationValue publication.
pub(super) fn property_annotations(
    phase: &'static BodyPhase,
    session: SessionId,
    symbol: CallableSymbol,
) -> Result<PropertyAnnotations, String> {
    let mut out = PropertyAnnotations::default();
    for (target, value) in raw_annotations(phase, symbol)? {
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
        let annotation = annotations(phase, session, &[value])?;
        match target {
            Target::Field => merge(&mut out.field, annotation),
            Target::Property => merge(&mut out.property, annotation),
            Target::PropertyGetter => merge(&mut out.getter, annotation),
            Target::PropertySetter => merge(&mut out.setter, annotation),
            Target::SetterParameter => merge(&mut out.setter_parameter, annotation),
            Target::Receiver => merge(&mut out.receiver, annotation),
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
                let own = raw_annotations(phase, accessor)?
                    .into_iter()
                    .map(|(_, value)| value)
                    .collect::<Vec<_>>();
                merge(output, annotations(phase, session, &own)?);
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
pub(super) fn annotation_default(
    phase: &'static BodyPhase,
    parameter: CallableSymbol,
) -> Result<Option<ElementValue<'static>>, String> {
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
    Ok(Some(element(&value)?))
}
