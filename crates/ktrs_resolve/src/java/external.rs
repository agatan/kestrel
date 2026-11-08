//! Kotlin classes as Java sources see them: [`ktrs_java::ExternalClassProvider`] over Kotlin
//! symbols (the role of light classes for java-direct's `JavaModelSessionAccess`, and of
//! `JavaToKotlinClassMap.mapKotlinToJava` for supertypes, from the Kotlin project, Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! The source session plugs in how to find a Kotlin source class and its (possibly provisional)
//! status and supertypes; queries that need data not computed yet answer "unknown" (`None`), as
//! java-direct does for classes it cannot resolve.

use ktrs_java::model::{JavaClassifier, JavaClassifierType, JavaConstant, JavaType, JavaVisibility, JavaWildcardType};
use ktrs_java::{ClassShape, ExternalClassProvider};
use ktrs_sema::hir::{ClassKind, Visibility};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{status_flags as sf, AnnotationValue, ClassLikeKind, ClassSymbol, ConstValue, Status};
use ktrs_sema::types::{Projection, TypeId, TypeKind};

use super::class_map::java_to_kotlin_class_map;

/// What the source session provides about its Kotlin classes.
pub trait KotlinClassSource: Send + Sync {
    /// A class-like declared in Kotlin sources visible to the module's Java sources.
    fn kotlin_class(&self, id: ClassId) -> Option<ClassSymbol>;
    /// The resolved status, or the provisional one before STATUS.
    fn status(&self, class: ClassSymbol) -> Status;
    /// Supertypes after SUPERTYPES, `None` when not resolved yet.
    fn supertypes(&self, class: ClassSymbol) -> Option<&'static [TypeId]>;
}

/// [`ExternalClassProvider`] over Kotlin source classes.
pub struct KotlinClassesForJava<S: KotlinClassSource> {
    pub source: S,
}

fn java_visibility(v: Visibility) -> JavaVisibility {
    match v {
        // Kotlin `internal` and `protected` are public / protected in bytecode.
        Visibility::Public | Visibility::Internal | Visibility::Unknown => JavaVisibility::Public,
        Visibility::Protected | Visibility::ProtectedAndPackage => JavaVisibility::ProtectedAndPackage,
        Visibility::Private | Visibility::PrivateToThis => JavaVisibility::Private,
        Visibility::PackagePrivate => JavaVisibility::Package,
        Visibility::Local => JavaVisibility::Local,
    }
}

/// A Kotlin type as a Java type argument / supertype (`mapKotlinToJava`, boxed primitives).
fn to_java_type(t: TypeId) -> Option<JavaType> {
    let t = t.lower_bound_if_flexible();
    match t.kind() {
        TypeKind::Class { class, args, .. } => {
            let java = java_to_kotlin_class_map().map_kotlin_to_java(class.as_fq_name()).unwrap_or(*class);
            let mut ct = JavaClassifierType::new(JavaClassifier::Class(java));
            for a in args {
                ct.type_arguments.push(match a {
                    Projection::Star => JavaType::Wildcard(JavaWildcardType {
                        bound: None,
                        is_extends: true,
                        annotations: Vec::new().into(),
                    }),
                    Projection::Out(x) => JavaType::Wildcard(JavaWildcardType {
                        bound: Some(Box::new(to_java_type(*x)?)),
                        is_extends: true,
                        annotations: Vec::new().into(),
                    }),
                    Projection::In(x) => JavaType::Wildcard(JavaWildcardType {
                        bound: Some(Box::new(to_java_type(*x)?)),
                        is_extends: false,
                        annotations: Vec::new().into(),
                    }),
                    Projection::Invariant(x) | Projection::Conflicting(x) => to_java_type(*x)?,
                });
            }
            Some(JavaType::Classifier(ct))
        }
        _ => None,
    }
}

fn constant(v: &ConstValue) -> Option<JavaConstant> {
    Some(match v {
        ConstValue::Bool(b) => JavaConstant::Boolean(*b),
        ConstValue::Char(c) => JavaConstant::Char(*c),
        ConstValue::Byte(x) => JavaConstant::Byte(*x),
        ConstValue::Short(x) => JavaConstant::Short(*x),
        ConstValue::Int(x) => JavaConstant::Int(*x),
        ConstValue::Long(x) => JavaConstant::Long(*x),
        ConstValue::Float(x) => JavaConstant::Float(*x),
        ConstValue::Double(x) => JavaConstant::Double(*x),
        ConstValue::String(s) => JavaConstant::String(s.clone()),
        ConstValue::UByte(x) => JavaConstant::Byte(*x as i8),
        ConstValue::UShort(x) => JavaConstant::Short(*x as i16),
        ConstValue::UInt(x) => JavaConstant::Int(*x as i32),
        ConstValue::ULong(x) => JavaConstant::Long(*x as i64),
        _ => return None,
    })
}

fn has_type_target(annotations: &[AnnotationValue]) -> bool {
    let target = ktrs_sema::class_id!("kotlin/annotation/Target");
    fn is_type(v: &ConstValue) -> bool {
        match v {
            ConstValue::Enum(_, n) => n.as_str() == "TYPE",
            ConstValue::Array(items) => items.iter().any(is_type),
            _ => false,
        }
    }
    annotations
        .iter()
        .any(|a| a.class_id == target && a.arguments.iter().any(|(_, v)| is_type(v)))
}

impl<S: KotlinClassSource> ExternalClassProvider for KotlinClassesForJava<S> {
    fn class_exists(&self, id: ClassId) -> bool {
        self.source.kotlin_class(id).is_some()
    }

    fn class_shape(&self, id: ClassId) -> Option<ClassShape> {
        let c = self.source.kotlin_class(id)?;
        let status = self.source.status(c);
        let d = c.data();
        let own: Vec<Name> = d
            .type_parameters
            .iter()
            .filter(|p| matches!(p.data().owner.get(), Some(ktrs_sema::symbols::TypeParamOwner::Class(o)) if *o == c))
            .map(|p| p.name())
            .collect();
        Some(ClassShape {
            type_parameters: own,
            is_static: !status.has(sf::INNER),
            is_interface: matches!(d.like, ClassLikeKind::Class(ClassKind::Interface | ClassKind::AnnotationClass)),
            visibility: java_visibility(status.visibility),
        })
    }

    fn supertypes(&self, id: ClassId) -> Option<Vec<JavaClassifierType>> {
        let c = self.source.kotlin_class(id)?;
        let supertypes = self.source.supertypes(c)?;
        supertypes
            .iter()
            .map(|t| match to_java_type(*t)? {
                JavaType::Classifier(ct) => Some(ct),
                _ => None,
            })
            .collect()
    }

    fn is_type_use_annotation(&self, id: ClassId) -> bool {
        self.source
            .kotlin_class(id)
            .and_then(|c| c.data().annotations.get())
            .is_some_and(|a| has_type_target(a))
    }

    fn constant_value(&self, id: ClassId, name: Name) -> Option<JavaConstant> {
        let c = self.source.kotlin_class(id)?;
        let find = |c: ClassSymbol| {
            c.data()
                .members
                .get()?
                .callables
                .get(&name)?
                .iter()
                .find_map(|s| s.data().constant.get().cloned().flatten())
                .and_then(|v| constant(&v))
        };
        find(c).or_else(|| {
            let companion = c.data().companion?;
            find(self.source.kotlin_class(id.nested(companion))?)
        })
    }
}
