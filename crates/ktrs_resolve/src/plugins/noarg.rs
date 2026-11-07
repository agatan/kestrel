//! no-arg (and the kotlin-jpa preset).
//!
//! Port of plugins/noarg/noarg.k2/src/org/jetbrains/kotlin/noarg/fir/
//! NoArgAnnotationNameProvider.kt (`FirNoArgPredicateMatcher`) and
//! plugins/noarg/noarg.common/src/org/jetbrains/kotlin/noarg/NoArgPluginNames.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! Upstream K2 also generates, in the frontend (`FirNoArgConstructorGenerator`), a zero-argument
//! constructor for annotated classes, annotated `@Deprecated(level = HIDDEN)` (and
//! `@java.lang.Deprecated`) so that it stays invisible to Kotlin code and callable from Java
//! only (KT-80633). A hidden constructor cannot be resolved by Kotlin calls, so it has no effect
//! on what ktrs checks (Kotlin sources) and is not generated. The no-arg checkers
//! (`NOARG_ON_INNER_CLASS`, ...) belong to the checkers and can use [`predicate`] through a
//! [`SimpleClassPredicateMatcher`](super::allopen::SimpleClassPredicateMatcher).

use ktrs_sema::name::FqName;

use super::predicates::DeclarationPredicate;

/// `NoArgPluginNames.SUPPORTED_PRESETS` (unknown presets add nothing).
pub fn preset(name: &str) -> &'static [&'static str] {
    match name {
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

/// `FirNoArgPredicateMatcher.predicate`: `annotated(annotations) or metaAnnotated(annotations,
/// includeItself = true)`.
pub fn predicate(annotations: &[FqName]) -> DeclarationPredicate {
    DeclarationPredicate::annotated(annotations).or(DeclarationPredicate::meta_annotated(annotations, true))
}
