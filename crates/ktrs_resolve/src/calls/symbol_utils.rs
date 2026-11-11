//! Symbol queries used throughout call resolution (`FirCallableSymbol` accessors of the FIR tree:
//! `typeParameterSymbols`, `resolvedReceiverType`, `isStatic`, `hasAnnotation`, ...), plus the
//! `HIDDEN` part of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/declarations/
//! deprecationUtils.kt (`getDeprecation(...)?.deprecationLevel == HIDDEN`) from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, AnnotationValue, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, ConstValue, Signature, Status};
use ktrs_sema::typesystem::LanguageVersion;
use ktrs_sema::types::{TypeId, TypeParamId};

use crate::member_scopes;

static EMPTY_SIGNATURE: std::sync::LazyLock<Signature> = std::sync::LazyLock::new(Signature::default);

/// `fir.typeParameters` of a callable: constructors use the type parameters declared by the
/// constructed class (`constructorTypeParametersFromConstructedClass`:
/// `FirConstructedClassTypeParameterRef`s), which the symbol does not repeat. The
/// `FirOuterClassTypeParameterRef`s an inner or local class captures are not type parameters of
/// its constructors: they stay the outer declaration's type parameters, substituted by the scope
/// the constructor is found in (`scopeForConstructors(substitutor)`). Own type parameters come
/// first in a class's list.
pub fn type_parameters(s: CallableSymbol, class_of: impl Fn(ClassId) -> Option<ClassSymbol>) -> &'static [TypeParamId] {
    let d = s.data();
    let is_type_alias_constructor = matches!(d.origin, ktrs_sema::symbols::Origin::Synthetic { kind: ktrs_sema::symbols::SyntheticKind::TypeAliasConstructor, .. });
    if d.kind == CallableKind::Constructor && d.type_parameters.is_empty() && !is_type_alias_constructor {
        if let Some(c) = d.dispatch_class.and_then(&class_of) {
            let all: &'static [TypeParamId] = &c.data().type_parameters;
            let own = all.iter().take_while(|p| crate::session::is_own_type_parameter(**p, c)).count();
            return &all[..own];
        }
    }
    &d.type_parameters
}

/// The signature of a callable (empty for symbols without one, e.g. local variables).
pub fn signature(s: CallableSymbol) -> &'static Signature {
    s.data().signature.get().unwrap_or(&EMPTY_SIGNATURE)
}

/// `resolvedReceiverType` / `receiverParameter?.typeRef`.
pub fn receiver_type(s: CallableSymbol) -> Option<TypeId> {
    s.data().signature.get().and_then(|sig| sig.receiver)
}

/// Resolved status (callables reach resolution after STATUS).
pub fn status(s: CallableSymbol) -> Status {
    member_scopes::status(s)
}

/// Status when resolved, otherwise `None` (local declarations not processed yet).
pub fn status_opt(s: CallableSymbol) -> Option<Status> {
    s.data().status.get().copied()
}

pub fn is_static(s: CallableSymbol) -> bool {
    status_opt(s).is_some_and(|st| st.has(sf::STATIC))
}

pub fn has_flag(s: CallableSymbol, flag: u32) -> bool {
    status_opt(s).is_some_and(|st| st.has(flag))
}

pub fn visibility(s: CallableSymbol) -> Visibility {
    status_opt(s).map_or(Visibility::Public, |st| st.visibility)
}

pub fn modality(s: CallableSymbol) -> Option<Modality> {
    status_opt(s).map(|st| st.modality)
}

/// Annotations of a callable (resolved annotations; empty when not yet known).
pub fn annotations(s: CallableSymbol) -> &'static [AnnotationValue] {
    s.data().annotations.get().map_or(&[], |a| &a[..])
}

pub fn class_annotations(c: ClassSymbol) -> &'static [AnnotationValue] {
    c.data().annotations.get().map_or(&[], |a| &a[..])
}

/// `hasAnnotation(classId)`.
pub fn has_annotation(s: CallableSymbol, class_id: ClassId) -> bool {
    annotations(s).iter().any(|a| a.class_id == class_id)
}

/// `hasLowPriorityAnnotation(annotations)`.
pub fn has_low_priority_annotation(s: CallableSymbol) -> bool {
    has_annotation(s, standard_class_ids().annotations.low_priority_in_overload_resolution)
}

/// `isCompanionExtension` (companion extensions are not supported: language feature disabled).
pub fn is_companion_extension(_s: CallableSymbol) -> bool {
    false
}

fn deprecation_level_is_hidden(a: &AnnotationValue) -> bool {
    let ids = standard_class_ids();
    a.arguments.iter().any(|(n, v)| n.as_str() == "level" && matches!(v, ConstValue::Enum(c, e) if *c == ids.deprecation_level && e.as_str() == "HIDDEN"))
}

fn parse_version(s: &str) -> Option<LanguageVersion> {
    let mut it = s.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next()?.parse().ok()?;
    Some(LanguageVersion { major, minor })
}

/// `getDeprecation(...)?.deprecationLevel == HIDDEN` over resolved annotations: `@Deprecated(level =
/// HIDDEN)` or `@DeprecatedSinceKotlin(hiddenSince = v)` with `v <= apiVersion`.
pub fn is_deprecated_hidden_annotations(annotations: &[AnnotationValue], api_version: LanguageVersion) -> bool {
    let ids = standard_class_ids();
    let mut hidden = false;
    for a in annotations {
        if a.class_id == ids.annotations.deprecated && deprecation_level_is_hidden(a) {
            hidden = true;
        }
    }
    for a in annotations {
        if a.class_id == ids.annotations.deprecated_since_kotlin {
            for (n, v) in &a.arguments {
                if n.as_str() == "hiddenSince" {
                    if let ConstValue::String(s) = v {
                        if parse_version(s).is_some_and(|v| v <= api_version) {
                            hidden = true;
                        }
                    }
                }
            }
        }
    }
    hidden
}

pub fn is_deprecated_hidden(s: CallableSymbol, api_version: LanguageVersion) -> bool {
    is_deprecated_hidden_annotations(annotations(s), api_version)
}

pub fn is_class_deprecated_hidden(c: ClassSymbol, api_version: LanguageVersion) -> bool {
    is_deprecated_hidden_annotations(class_annotations(c), api_version)
}

/// `classKind` of a class-like symbol.
pub fn class_kind(c: ClassSymbol) -> Option<ClassKind> {
    match c.data().like {
        ClassLikeKind::Class(k) => Some(k),
        _ => None,
    }
}

/// `classKind.isSingleton` (objects and enum entries).
pub fn is_singleton(c: ClassSymbol) -> bool {
    matches!(class_kind(c), Some(ClassKind::Object | ClassKind::EnumEntry))
}

/// `isInner` of a class.
pub fn is_inner_class(c: ClassSymbol) -> bool {
    c.data().status.get().is_some_and(|st| st.has(sf::INNER))
}

/// `isInner` of a constructor (the constructed class is inner).
pub fn is_inner_constructor(s: CallableSymbol, class_of: impl Fn(ClassId) -> Option<ClassSymbol>) -> bool {
    s.data().dispatch_class.and_then(class_of).is_some_and(is_inner_class)
}

/// `isOperator`.
pub fn is_operator(s: CallableSymbol) -> bool {
    has_flag(s, sf::OPERATOR)
}

/// `isInfix`.
pub fn is_infix(s: CallableSymbol) -> bool {
    has_flag(s, sf::INFIX)
}

/// `isJavaOrEnhancement`.
pub fn is_java_or_enhancement(s: CallableSymbol) -> bool {
    member_scopes::original_or_self(s).data().origin.is_java()
}

/// `symbol.isLocal`.
pub fn is_local(s: CallableSymbol) -> bool {
    matches!(s.data().origin, ktrs_sema::symbols::Origin::Local { .. }) || matches!(s.kind(), CallableKind::LocalVariable | CallableKind::ValueParameter | CallableKind::AnonymousFunction)
}
