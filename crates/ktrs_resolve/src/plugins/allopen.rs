//! all-open (and the kotlin-spring/jpa/quarkus/micronaut presets): makes classes annotated with
//! one of the configured annotations, and their members, `open` by default.
//!
//! Port of plugins/allopen/allopen.k2/src/org/jetbrains/kotlin/allopen/fir/
//! {FirAllOpenStatusTransformer, FirAllOpenExtensionRegistrar}.kt,
//! plugins/allopen/allopen.common/src/org/jetbrains/kotlin/allopen/AllOpenPluginNames.kt and
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/extensions/utils/
//! AbstractSimpleClassPredicateMatchingService.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use ktrs_sema::hir::{ClassKind, Modality};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{status_flags as sf, ClassLikeKind, ClassSymbol, SessionId};

use super::predicates::{self, DeclarationPredicate};
use super::{DeclarationStatus, PluginContext, StatusTarget, StatusTransformerExtension};
use crate::member_scopes::concurrent::ShardedMap;
use crate::session::Resolver;

/// `AllOpenPluginNames.SUPPORTED_PRESETS` (unknown presets add nothing).
pub fn preset(name: &str) -> &'static [&'static str] {
    match name {
        "spring" => &[
            "org.springframework.stereotype.Component",
            "org.springframework.transaction.annotation.Transactional",
            "org.springframework.scheduling.annotation.Async",
            "org.springframework.cache.annotation.Cacheable",
            "org.springframework.boot.test.context.SpringBootTest",
            "org.springframework.validation.annotation.Validated",
        ],
        "quarkus" => &["javax.enterprise.context.ApplicationScoped", "javax.enterprise.context.RequestScoped"],
        "micronaut" => &["io.micronaut.aop.Around", "io.micronaut.aop.Introduction", "io.micronaut.aop.InterceptorBinding", "io.micronaut.aop.InterceptorBindingDefinitions"],
        "jpa" => &[
            "javax.persistence.Entity",
            "javax.persistence.Embeddable",
            "javax.persistence.MappedSuperclass",
            "jakarta.persistence.Entity",
            "jakarta.persistence.Embeddable",
            "jakarta.persistence.MappedSuperclass",
        ],
        _ => &[],
    }
}

/// `AbstractSimpleClassPredicateMatchingService`: whether a class or one of its superclasses
/// matches the predicate, cached per class.
pub struct SimpleClassPredicateMatcher {
    pub predicate: DeclarationPredicate,
    cache: ShardedMap<ClassSymbol, bool>,
}

impl SimpleClassPredicateMatcher {
    pub fn new(predicate: DeclarationPredicate) -> SimpleClassPredicateMatcher {
        SimpleClassPredicateMatcher { predicate, cache: ShardedMap::new() }
    }

    /// `isAnnotated(symbol)`; needs the resolved supertypes (STATUS phase and later).
    pub fn is_annotated(&self, r: &Resolver, session: SessionId, symbol: ClassSymbol) -> bool {
        if let Some(v) = self.cache.get(&symbol) {
            return v;
        }
        // A class reaches itself through its supertypes only in erroneous cyclic hierarchies.
        if !VISITING.with(|v| v.borrow_mut().insert(symbol)) {
            return false;
        }
        let v = predicates::matches(r, session, &self.predicate, symbol)
            || r.supertypes(symbol).iter().any(|t| {
                // `toRegularClassSymbol`: type aliases are not followed.
                t.class_id()
                    .and_then(|c| r.class_like(session, c))
                    .is_some_and(|s| matches!(s.data().like, ClassLikeKind::Class(_)) && self.is_annotated(r, session, s))
            });
        VISITING.with(|v| v.borrow_mut().remove(&symbol));
        self.cache.insert_if_absent(symbol, v)
    }
}

thread_local! {
    /// Classes whose `isAnnotated` is being computed on this thread.
    static VISITING: std::cell::RefCell<rustc_hash::FxHashSet<ClassSymbol>> = std::cell::RefCell::new(rustc_hash::FxHashSet::default());
}

/// `annotated(annotations) or metaAnnotated(annotations, includeItself = true)`.
fn predicate(annotations: &[FqName]) -> DeclarationPredicate {
    DeclarationPredicate::annotated(annotations).or(DeclarationPredicate::meta_annotated(annotations, true))
}

/// `FirAllOpenStatusTransformer` with its `FirAllOpenPredicateMatcher`.
pub struct FirAllOpenStatusTransformer {
    matcher: SimpleClassPredicateMatcher,
}

impl FirAllOpenStatusTransformer {
    pub fn new(annotations: Vec<FqName>) -> FirAllOpenStatusTransformer {
        FirAllOpenStatusTransformer { matcher: SimpleClassPredicateMatcher::new(predicate(&annotations)) }
    }

    /// `session.allOpenPredicateMatcher.isAnnotated(symbol)`.
    pub fn is_annotated(&self, cx: PluginContext<'_>, symbol: ClassSymbol) -> bool {
        self.matcher.is_annotated(cx.r, cx.session, symbol)
    }
}

fn jvm_record() -> ClassId {
    ClassId::top_level(FqName::parse("kotlin.jvm"), Name::identifier("JvmRecord"))
}

impl StatusTransformerExtension for FirAllOpenStatusTransformer {
    fn register_predicates(&self, out: &mut Vec<DeclarationPredicate>) {
        out.push(self.matcher.predicate.clone());
    }

    fn need_transform_status(&self, cx: PluginContext<'_>, declaration: StatusTarget) -> bool {
        // `isJavaOrEnhancement` declarations never reach the STATUS phase here.
        match declaration {
            StatusTarget::RegularClass(class) => {
                cx.r.class_kind(class) == Some(ClassKind::Class)
                    && !raw_has(cx, class, Flag::Value)
                    && self.is_annotated(cx, class)
                    // `hasAnnotationSafe(JVM_RECORD_ANNOTATION_CLASS_ID)`: a compiler-required annotation.
                    && predicates::compiler_required_annotation(cx.r, class, jvm_record()).is_none()
            }
            StatusTarget::TypeAlias(_) => false,
            StatusTarget::Callable { containing_class, is_static, .. } => {
                let Some(parent) = containing_class else { return false };
                if !matches!(parent.data().like, ClassLikeKind::Class(_)) || parent.class_id().is_local() || is_static {
                    return false;
                }
                // `rawStatus.let { (it.isInline || it.isValue) && it.modality != ABSTRACT && it.modality != SEALED }`.
                let raw_modality = raw_modality(cx, parent);
                if raw_has(cx, parent, Flag::Value) && raw_modality != Some(Modality::Abstract) && raw_modality != Some(Modality::Sealed) {
                    return false;
                }
                cx.r.class_kind(parent) == Some(ClassKind::Class) && self.is_annotated(cx, parent)
            }
        }
    }

    fn transform_status(&self, status: DeclarationStatus, declaration: StatusTarget) -> DeclarationStatus {
        let explicit_modality = match declaration {
            StatusTarget::Callable { accessor_property_modality: Some(property), .. } => property,
            _ => status.modality,
        };
        match explicit_modality {
            None => DeclarationStatus { modality: Some(Modality::Open), default_modality: Some(Modality::Open) },
            Some(_) => DeclarationStatus { default_modality: Some(Modality::Open), ..status },
        }
    }
}

enum Flag {
    /// `isValue` / `isInline` of the raw status (`value class` / `inline class`).
    Value,
}

/// A raw (declared) status flag of a class: declared modifiers of sources, the status otherwise.
fn raw_has(cx: PluginContext<'_>, class: ClassSymbol, flag: Flag) -> bool {
    let st = cx.r.class_status(class);
    match flag {
        Flag::Value => st.has(sf::VALUE_CLASS) || st.has(sf::INLINE),
    }
}

/// `rawStatus.modality` of a class (`None` when not declared).
fn raw_modality(cx: PluginContext<'_>, class: ClassSymbol) -> Option<Modality> {
    match cx.r.source_class_decl(class) {
        Some((f, d)) => crate::member_scopes::modality_of_modifiers(f.decl(d).modifiers),
        None => Some(cx.r.class_status(class).modality),
    }
}
