//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/javaAnnotationsMapping.kt and the
//! constant conversion of JavaUtils.kt (`createConstantIfAny`, `createConstantOrError`) from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; annotations are converted to
//! resolved `AnnotationValue`s directly (FIR builds lazily resolved annotation calls).
//!
//! `java.lang.annotation.Target`/`Retention`/`Documented` and `java.lang.Deprecated` become their
//! Kotlin counterparts with mapped arguments; `@Target` of Java and Kotlin on the same Java
//! annotation class are merged.

use smallvec::SmallVec;

use ktrs_java::model::{JavaAnnotation, JavaAnnotationArgument, JavaAnnotationArgumentValue, JavaConstant, JavaType, PrimitiveType};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{AnnotationValue, ConstValue};

use super::facade::JavaFacade;
use super::type_conversion::{ConversionMode, JavaTypeConverter, TypeParameterStack};

struct Ids {
    java_target: ClassId,
    java_retention: ClassId,
    java_documented: ClassId,
    java_deprecated: ClassId,
    target: ClassId,
    retention: ClassId,
    must_be_documented: ClassId,
    deprecated: ClassId,
    annotation_target: ClassId,
    annotation_retention: ClassId,
}

fn ids() -> &'static Ids {
    use std::sync::LazyLock;
    static IDS: LazyLock<Ids> = LazyLock::new(|| Ids {
        java_target: ClassId::from_string("java/lang/annotation/Target"),
        java_retention: ClassId::from_string("java/lang/annotation/Retention"),
        java_documented: ClassId::from_string("java/lang/annotation/Documented"),
        java_deprecated: ClassId::from_string("java/lang/Deprecated"),
        target: ClassId::from_string("kotlin/annotation/Target"),
        retention: ClassId::from_string("kotlin/annotation/Retention"),
        must_be_documented: ClassId::from_string("kotlin/annotation/MustBeDocumented"),
        deprecated: ClassId::from_string("kotlin/Deprecated"),
        annotation_target: ClassId::from_string("kotlin/annotation/AnnotationTarget"),
        annotation_retention: ClassId::from_string("kotlin/annotation/AnnotationRetention"),
    });
    &IDS
}

/// The lookup tag of a converted Java annotation (`buildFirAnnotation`).
pub fn mapped_annotation_class_id(id: ClassId) -> ClassId {
    let i = ids();
    if id == i.java_target {
        i.target
    } else if id == i.java_retention {
        i.retention
    } else if id == i.java_documented {
        i.must_be_documented
    } else if id == i.java_deprecated {
        i.deprecated
    } else {
        id
    }
}

/// `JAVA_TARGETS_TO_KOTLIN`.
fn java_target_to_kotlin(entry: &str) -> &'static [&'static str] {
    match entry {
        "TYPE" => &["CLASS", "FILE"],
        "ANNOTATION_TYPE" => &["ANNOTATION_CLASS"],
        "TYPE_PARAMETER" => &["TYPE_PARAMETER"],
        "FIELD" => &["FIELD"],
        "LOCAL_VARIABLE" => &["LOCAL_VARIABLE"],
        "PARAMETER" => &["VALUE_PARAMETER"],
        "CONSTRUCTOR" => &["CONSTRUCTOR"],
        "METHOD" => &["FUNCTION", "PROPERTY_GETTER", "PROPERTY_SETTER"],
        "TYPE_USE" => &["TYPE"],
        _ => &[],
    }
}

/// `AnnotationTarget` declaration order (the `EnumSet` iteration order upstream).
const ANNOTATION_TARGET_ORDER: &[&str] = &[
    "CLASS",
    "ANNOTATION_CLASS",
    "TYPE_PARAMETER",
    "PROPERTY",
    "FIELD",
    "LOCAL_VARIABLE",
    "VALUE_PARAMETER",
    "CONSTRUCTOR",
    "FUNCTION",
    "PROPERTY_GETTER",
    "PROPERTY_SETTER",
    "TYPE",
    "EXPRESSION",
    "FILE",
    "TYPEALIAS",
];

/// `JAVA_DEFAULT_TARGET_SET` (`KotlinTarget.DEFAULT_TARGET_SET - PROPERTY`).
const JAVA_DEFAULT_TARGET_SET: &[&str] = &[
    "CLASS",
    "FIELD",
    "LOCAL_VARIABLE",
    "VALUE_PARAMETER",
    "CONSTRUCTOR",
    "FUNCTION",
    "PROPERTY_GETTER",
    "PROPERTY_SETTER",
];

/// Converts the annotations of a Java declaration (`convertAnnotationsToFir` with
/// `isDeprecatedInJavaDoc`).
pub fn convert_annotations(facade: &JavaFacade, annotations: &[JavaAnnotation], is_deprecated_in_javadoc: bool) -> Vec<AnnotationValue> {
    let i = ids();
    let mut result: Vec<AnnotationValue> = Vec::with_capacity(annotations.len() + 1);
    let mut is_deprecated = false;
    let mut java_target: Option<usize> = None;
    let mut kotlin_target: Option<usize> = None;
    for a in annotations {
        let Some(class_id) = a.class_id else {
            // Unresolved annotation class: FIR keeps an error-typed annotation that no consumer
            // of resolved annotations can match.
            continue;
        };
        if class_id == i.java_deprecated {
            is_deprecated = true;
        }
        let converted = convert_annotation(facade, a, class_id);
        if converted.class_id == i.target {
            if class_id == i.target {
                kotlin_target.get_or_insert(result.len());
            } else {
                java_target.get_or_insert(result.len());
            }
        }
        result.push(converted);
    }
    if !is_deprecated && is_deprecated_in_javadoc {
        result.push(deprecated_in_java());
    }
    let Some(kotlin_index) = kotlin_target else { return result };
    // `mergeTargetAnnotations`.
    let java_targets: Vec<ConstValue> = match java_target {
        Some(j) => target_arguments(&result[j]),
        None => JAVA_DEFAULT_TARGET_SET
            .iter()
            .map(|t| ConstValue::Enum(i.annotation_target, Name::new(t)))
            .collect(),
    };
    let kotlin_targets = target_arguments(&result[kotlin_index]);
    let mut merged = result
        .iter()
        .enumerate()
        .filter(|(k, _)| Some(*k) != java_target && *k != kotlin_index)
        .map(|(_, a)| a.clone())
        .collect::<Vec<_>>();
    let mut all = java_targets;
    all.extend(kotlin_targets);
    merged.push(AnnotationValue {
        class_id: i.target,
        arguments: smallvec::smallvec![(Name::new("allowedTargets"), ConstValue::Array(all))],
    });
    merged
}

fn target_arguments(a: &AnnotationValue) -> Vec<ConstValue> {
    match a.arguments.iter().find(|(n, _)| n.as_str() == "allowedTargets") {
        Some((_, ConstValue::Array(items))) => items.clone(),
        Some((_, v)) => vec![v.clone()],
        None => Vec::new(),
    }
}

/// `DeprecatedInJavaDocAnnotation.toFirAnnotation`.
fn deprecated_in_java() -> AnnotationValue {
    AnnotationValue {
        class_id: ids().deprecated,
        arguments: smallvec::smallvec![(Name::new("message"), ConstValue::String("Deprecated in Java".into()))],
    }
}

/// `JavaAnnotation.toFirAnnotation` for a resolved annotation.
pub fn convert_annotation(facade: &JavaFacade, a: &JavaAnnotation, class_id: ClassId) -> AnnotationValue {
    let i = ids();
    let mapped = mapped_annotation_class_id(class_id);
    let mut arguments: SmallVec<[(Name, ConstValue); 2]> = SmallVec::new();
    if class_id == i.java_documented {
        // No arguments.
    } else if class_id == i.java_deprecated {
        arguments.push((Name::new("message"), ConstValue::String("Deprecated in Java".into())));
    } else if class_id == i.java_target {
        let targets = match a.arguments.first().map(|arg| &arg.value) {
            Some(JavaAnnotationArgumentValue::Array(items)) => map_java_target_arguments(items.iter()),
            Some(v @ JavaAnnotationArgumentValue::EnumValue { .. }) => map_java_target_arguments(std::iter::once(&JavaAnnotationArgument {
                name: None,
                value: v.clone(),
            })),
            _ => None,
        };
        if let Some(t) = targets {
            arguments.push((Name::new("allowedTargets"), t));
        }
    } else if class_id == i.java_retention {
        let retention = match a.arguments.first().map(|arg| &arg.value) {
            Some(JavaAnnotationArgumentValue::EnumValue { entry_name: Some(n), .. }) => match n.as_str() {
                "RUNTIME" => Some("RUNTIME"),
                "CLASS" => Some("BINARY"),
                "SOURCE" => Some("SOURCE"),
                _ => None,
            },
            _ => None,
        };
        if let Some(r) = retention {
            arguments.push((Name::new("value"), ConstValue::Enum(i.annotation_retention, Name::new(r))));
        }
    } else {
        // `fillAnnotationArgumentMapping`: expected types from the annotation class's methods.
        let parameter_types = facade.model_class(class_id).filter(|c| c.is_annotation_type);
        for arg in &a.arguments {
            let name = arg.name.unwrap_or_else(|| Name::new("value"));
            let expected = parameter_types
                .as_ref()
                .and_then(|c| c.methods.iter().find(|m| m.name == name))
                .map(|m| &m.return_type);
            if let Some(v) = convert_argument(facade, &arg.value, expected) {
                arguments.push((name, v));
            }
        }
    }
    AnnotationValue { class_id: mapped, arguments }
}

/// `mapJavaTargetArguments`: `None` when an element is not an enum entry.
fn map_java_target_arguments<'x>(targets: impl Iterator<Item = &'x JavaAnnotationArgument>) -> Option<ConstValue> {
    let mut set: Vec<&str> = Vec::new();
    for t in targets {
        let JavaAnnotationArgumentValue::EnumValue { entry_name, .. } = &t.value else {
            return None;
        };
        let Some(n) = entry_name else { continue };
        for k in java_target_to_kotlin(n.as_str()) {
            if !set.contains(k) {
                set.push(k);
            }
        }
    }
    let target = ids().annotation_target;
    Some(ConstValue::Array(
        ANNOTATION_TARGET_ORDER
            .iter()
            .filter(|t| set.contains(t))
            .map(|t| ConstValue::Enum(target, Name::new(t)))
            .collect(),
    ))
}

/// `JavaAnnotationArgument.toFirExpression`. `None` for arguments FIR turns into error
/// expressions (unknown values, enum entries without a class).
fn convert_argument(facade: &JavaFacade, value: &JavaAnnotationArgumentValue, expected: Option<&JavaType>) -> Option<ConstValue> {
    let expected_is_array = matches!(expected, Some(JavaType::Array(_)));
    let element_expected = match expected {
        Some(JavaType::Array(a)) => Some(&*a.component_type),
        other => other,
    };
    let converted = match value {
        JavaAnnotationArgumentValue::Literal(None) => ConstValue::Null,
        JavaAnnotationArgumentValue::Literal(Some(c)) => constant_with_expected_type(c, element_expected),
        JavaAnnotationArgumentValue::Array(items) => ConstValue::Array(
            items
                .iter()
                .filter_map(|i| convert_argument(facade, &i.value, element_expected))
                .collect(),
        ),
        JavaAnnotationArgumentValue::EnumValue { enum_class_id, entry_name } => {
            let class = enum_class_id.or_else(|| match element_expected {
                Some(JavaType::Classifier(c)) => match c.classifier {
                    ktrs_java::model::JavaClassifier::Class(id) => Some(id),
                    _ => None,
                },
                _ => None,
            })?;
            ConstValue::Enum(class, entry_name.unwrap_or_else(|| Name::new("<no name provided>")))
        }
        JavaAnnotationArgumentValue::ClassObject(t) => {
            let stack = TypeParameterStack::default();
            ConstValue::Class(JavaTypeConverter::new(facade, &stack).to_resolved_type(t, ConversionMode::Default))
        }
        JavaAnnotationArgumentValue::Annotation(a) => {
            let class_id = a.class_id?;
            ConstValue::Annotation(Box::new(convert_annotation(facade, a, class_id)))
        }
        JavaAnnotationArgumentValue::Unknown => return None,
    };
    if expected_is_array && !matches!(converted, ConstValue::Array(_)) {
        return Some(ConstValue::Array(vec![converted]));
    }
    Some(converted)
}

/// `createConstantOrError(expectedConeType)`: Java annotation literals of integral parameters
/// are `int`s in sources; the expected type narrows or widens them.
fn constant_with_expected_type(c: &JavaConstant, expected: Option<&JavaType>) -> ConstValue {
    if let (JavaConstant::Int(v), Some(JavaType::Primitive(p))) = (c, expected) {
        match p.ty {
            Some(PrimitiveType::Byte) => return ConstValue::Byte(*v as i8),
            Some(PrimitiveType::Short) => return ConstValue::Short(*v as i16),
            Some(PrimitiveType::Long) => return ConstValue::Long(*v as i64),
            _ => {}
        }
    }
    constant(c)
}

/// `createConstantIfAny` for a Java constant value.
pub fn constant(c: &JavaConstant) -> ConstValue {
    match c {
        JavaConstant::Boolean(b) => ConstValue::Bool(*b),
        JavaConstant::Char(c) => ConstValue::Char(*c),
        JavaConstant::Byte(v) => ConstValue::Byte(*v),
        JavaConstant::Short(v) => ConstValue::Short(*v),
        JavaConstant::Int(v) => ConstValue::Int(*v),
        JavaConstant::Long(v) => ConstValue::Long(*v),
        JavaConstant::Float(v) => ConstValue::Float(*v),
        JavaConstant::Double(v) => ConstValue::Double(*v),
        JavaConstant::String(s) => ConstValue::String(s.clone()),
    }
}

/// `JavaClass.hasMetadataAnnotation()`: `@kotlin.Metadata` with a `k` argument.
pub fn has_metadata_annotation(annotations: &[JavaAnnotation]) -> bool {
    let metadata = ClassId::from_string("kotlin/Metadata");
    annotations
        .iter()
        .any(|a| a.class_id == Some(metadata) && a.arguments.iter().any(|arg| arg.name.is_some_and(|n| n.as_str() == "k")))
}
