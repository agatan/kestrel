//! Port of core/compiler.common.jvm/src/org/jetbrains/kotlin/load/java/{JavaTypeEnhancementState.kt,
//! Jsr305Settings.kt, ReportLevel.kt, JavaNullabilityAnnotationsStatus.kt,
//! JavaNullabilityAnnotationSettings.kt} from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! `-Xjsr305=...`, `-Xnullability-annotations=...` and `-Xjspecify-annotations=...` are the
//! configuration points (parsed by `JavaTypeEnhancementStateParser` upstream); the defaults
//! depend on the language version.

use rustc_hash::FxHashMap;

use ktrs_sema::name::FqName;
use ktrs_sema::typesystem::LanguageVersion;

/// `ReportLevel`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ReportLevel {
    Ignore,
    Warn,
    Strict,
}

impl ReportLevel {
    pub fn is_warning(self) -> bool {
        self == ReportLevel::Warn
    }
    pub fn is_ignore(self) -> bool {
        self == ReportLevel::Ignore
    }
    /// `findByDescription`.
    pub fn find_by_description(description: &str) -> Option<ReportLevel> {
        match description {
            "ignore" => Some(ReportLevel::Ignore),
            "warn" => Some(ReportLevel::Warn),
            "strict" => Some(ReportLevel::Strict),
            _ => None,
        }
    }
}

/// `Jsr305Settings`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Jsr305Settings {
    pub global_level: ReportLevel,
    pub migration_level: Option<ReportLevel>,
    pub user_defined_level_for_specific_annotation: FxHashMap<FqName, ReportLevel>,
}

impl Jsr305Settings {
    /// `isDisabled`.
    pub fn is_disabled(&self) -> bool {
        self.global_level == ReportLevel::Ignore
            && self.migration_level == Some(ReportLevel::Ignore)
            && self.user_defined_level_for_specific_annotation.is_empty()
    }
}

/// `JavaNullabilityAnnotationsStatus`.
#[derive(Clone, Copy, Debug)]
struct JavaNullabilityAnnotationsStatus {
    report_level_before: ReportLevel,
    since_version: Option<LanguageVersion>,
    report_level_after: ReportLevel,
}

impl JavaNullabilityAnnotationsStatus {
    /// `JavaNullabilityAnnotationsStatus.DEFAULT` (`STRICT` since 1.0).
    const DEFAULT: JavaNullabilityAnnotationsStatus = JavaNullabilityAnnotationsStatus {
        report_level_before: ReportLevel::Strict,
        since_version: Some(LanguageVersion { major: 1, minor: 0 }),
        report_level_after: ReportLevel::Strict,
    };

    const fn changing(before: ReportLevel, since: Option<(u8, u8)>, after: ReportLevel) -> JavaNullabilityAnnotationsStatus {
        JavaNullabilityAnnotationsStatus {
            report_level_before: before,
            since_version: match since {
                Some((major, minor)) => Some(LanguageVersion { major, minor }),
                None => None,
            },
            report_level_after: after,
        }
    }

    fn level(self, version: LanguageVersion) -> ReportLevel {
        match self.since_version {
            Some(since) if since <= version => self.report_level_after,
            _ => self.report_level_before,
        }
    }
}

/// `NULLABILITY_ANNOTATION_SETTINGS` (package or annotation fq name -> status).
fn nullability_annotation_settings() -> &'static FxHashMap<FqName, JavaNullabilityAnnotationsStatus> {
    use std::sync::LazyLock;
    use JavaNullabilityAnnotationsStatus as S;
    use ReportLevel::{Strict, Warn};
    static SETTINGS: LazyLock<FxHashMap<FqName, JavaNullabilityAnnotationsStatus>> = LazyLock::new(|| {
        let warn_then_strict = |since| S::changing(Warn, Some(since), Strict);
        [
            ("org.jetbrains.annotations", S::DEFAULT),
            ("kotlin.annotations.jvm", S::DEFAULT),
            ("androidx.annotation", S::DEFAULT),
            ("android.support.annotation", S::DEFAULT),
            ("android.annotation", S::DEFAULT),
            ("com.android.annotations", S::DEFAULT),
            ("org.eclipse.jdt.annotation", S::DEFAULT),
            ("org.checkerframework.checker.nullness.qual", S::DEFAULT),
            ("org.checkerframework.checker.nullness.compatqual", S::DEFAULT),
            ("javax.annotation", S::DEFAULT),
            ("edu.umd.cs.findbugs.annotations", S::DEFAULT),
            ("io.reactivex.annotations", S::DEFAULT),
            ("androidx.annotation.RecentlyNullable", S::changing(Warn, None, Warn)),
            ("androidx.annotation.RecentlyNonNull", S::changing(Warn, None, Warn)),
            ("lombok", S::DEFAULT),
            ("org.jspecify.nullness", warn_then_strict((2, 1))),
            ("org.jspecify.annotations", warn_then_strict((2, 1))),
            ("io.reactivex.rxjava3.annotations", warn_then_strict((1, 8))),
            ("jakarta.annotation", warn_then_strict((2, 4))),
            ("org.jetbrains.annotations.Unmodifiable", warn_then_strict((2, 5))),
            ("org.jetbrains.annotations.UnmodifiableView", warn_then_strict((2, 5))),
            ("io.vertx.codegen.annotations", warn_then_strict((2, 5))),
            ("org.chromium.build.annotations", warn_then_strict((2, 7))),
        ]
        .into_iter()
        .map(|(n, s)| (FqName::parse(n), s))
        .collect()
    });
    &SETTINGS
}

/// `findValueForMostSpecificFqname`: the value of the longest prefix of `fq_name` in `map`.
fn find_value_for_most_specific_fq_name<T: Copy>(fq_name: FqName, map: &FxHashMap<FqName, T>) -> Option<T> {
    let mut current = Some(fq_name);
    while let Some(c) = current {
        if let Some(v) = map.get(&c) {
            return Some(*v);
        }
        if c.is_root() {
            return None;
        }
        current = c.parent();
    }
    None
}

/// `JavaTypeEnhancementState`.
#[derive(Clone, Debug)]
pub struct JavaTypeEnhancementState {
    pub jsr305: Jsr305Settings,
    /// `-Xnullability-annotations=@<fq name>:<level>` (and `-Xjspecify-annotations`).
    pub configured_report_levels: FxHashMap<FqName, ReportLevel>,
    /// The `KotlinVersion` the defaults are computed for (`languageVersionSettings.toKotlinVersion()`).
    pub kotlin_version: LanguageVersion,
}

impl JavaTypeEnhancementState {
    /// `JavaTypeEnhancementState.getDefault(kotlinVersion)`.
    pub fn default_for(kotlin_version: LanguageVersion) -> JavaTypeEnhancementState {
        JavaTypeEnhancementState {
            jsr305: default_jsr305_settings(),
            configured_report_levels: FxHashMap::default(),
            kotlin_version,
        }
    }

    /// `getReportLevelForAnnotation`.
    pub fn report_level_for_annotation(&self, annotation: FqName) -> ReportLevel {
        if let Some(l) = find_value_for_most_specific_fq_name(annotation, &self.configured_report_levels) {
            return l;
        }
        match find_value_for_most_specific_fq_name(annotation, nullability_annotation_settings()) {
            Some(status) => status.level(self.kotlin_version),
            None => ReportLevel::Ignore,
        }
    }

    /// `disabledDefaultAnnotations`.
    pub fn disabled_default_annotations(&self) -> bool {
        self.jsr305.is_disabled()
            || self.report_level_for_annotation(super::super::annotation_names::jvm_annotation_names().jspecify_annotations_package)
                == ReportLevel::Ignore
    }
}

/// `getDefaultJsr305Settings`: JSR-305 defaults to `WARN` with no migration level in every version.
fn default_jsr305_settings() -> Jsr305Settings {
    // `JSR_305_DEFAULT_SETTINGS = (WARN, sinceVersion = null)`.
    let global_level = ReportLevel::Warn;
    Jsr305Settings {
        global_level,
        migration_level: default_migration_jsr305_report_level_for_given_global(global_level),
        user_defined_level_for_specific_annotation: FxHashMap::default(),
    }
}

/// `getDefaultMigrationJsr305ReportLevelForGivenGlobal`.
pub fn default_migration_jsr305_report_level_for_given_global(global: ReportLevel) -> Option<ReportLevel> {
    if global == ReportLevel::Warn {
        None
    } else {
        Some(global)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let s = JavaTypeEnhancementState::default_for(LanguageVersion::KOTLIN_2_3);
        let level = |n: &str| s.report_level_for_annotation(FqName::parse(n));
        assert_eq!(level("org.jetbrains.annotations.NotNull"), ReportLevel::Strict);
        assert_eq!(level("org.jspecify.annotations.Nullable"), ReportLevel::Strict);
        assert_eq!(level("jakarta.annotation.Nullable"), ReportLevel::Warn);
        assert_eq!(level("androidx.annotation.RecentlyNullable"), ReportLevel::Warn);
        assert_eq!(level("androidx.annotation.Nullable"), ReportLevel::Strict);
        assert_eq!(level("org.jetbrains.annotations.Unmodifiable"), ReportLevel::Warn);
        assert_eq!(level("com.example.Nullable"), ReportLevel::Ignore);
        assert!(!s.disabled_default_annotations());
        assert!(!s.jsr305.is_disabled());
        let s25 = JavaTypeEnhancementState::default_for(LanguageVersion::KOTLIN_2_5);
        assert_eq!(
            s25.report_level_for_annotation(FqName::parse("jakarta.annotation.Nonnull")),
            ReportLevel::Strict
        );
    }
}
