//! Port of core/compiler.common.jvm/src/org/jetbrains/kotlin/load/java/{JvmAnnotationNames.kt,
//! JvmAnnotationNames.java} (the names the Java facade and enhancement consult) from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.

use std::sync::LazyLock;

use rustc_hash::FxHashSet;

use ktrs_sema::name::FqName;

/// The annotation names, interned once.
pub struct JvmAnnotationNames {
    // JetBrains / Kotlin
    pub jetbrains_not_null: FqName,
    pub jetbrains_nullable: FqName,
    pub jetbrains_mutable: FqName,
    pub jetbrains_read_only: FqName,
    pub jetbrains_unmodifiable: FqName,
    pub jetbrains_unmodifiable_view: FqName,
    pub read_only: FqName,
    pub mutable: FqName,
    pub purely_implements: FqName,
    pub enhanced_nullability: FqName,
    pub enhanced_mutability: FqName,
    pub under_migration: FqName,
    // java.lang.annotation
    pub target: FqName,
    pub retention: FqName,
    pub deprecated: FqName,
    pub documented: FqName,
    pub repeatable: FqName,
    // JSpecify
    pub jspecify_old_nullable: FqName,
    pub jspecify_old_null_marked: FqName,
    pub jspecify_old_nullness_unspecified: FqName,
    pub jspecify_non_null: FqName,
    pub jspecify_nullable: FqName,
    pub jspecify_null_marked: FqName,
    pub jspecify_nullness_unspecified: FqName,
    pub jspecify_null_unmarked: FqName,
    // Chromium
    pub chromium_non_null: FqName,
    pub chromium_nullable: FqName,
    pub chromium_null_marked: FqName,
    pub chromium_null_unmarked: FqName,
    // JSR-305
    pub javax_type_qualifier: FqName,
    pub javax_type_qualifier_nickname: FqName,
    pub javax_type_qualifier_default: FqName,
    pub javax_nonnull: FqName,
    pub javax_nullable: FqName,
    pub javax_check_for_null: FqName,
    pub javax_parameters_are_nonnull_by_default: FqName,
    pub javax_parameters_are_nullable_by_default: FqName,
    /// `BUILT_IN_TYPE_QUALIFIER_ANNOTATIONS`.
    pub built_in_type_qualifier_annotations: [FqName; 2],
    /// `NOT_NULL_ANNOTATIONS` (`javax.annotation.Nonnull` is handled separately).
    pub not_null_annotations: FxHashSet<FqName>,
    /// `NULLABLE_ANNOTATIONS`.
    pub nullable_annotations: FxHashSet<FqName>,
    /// `FORCE_FLEXIBILITY_ANNOTATIONS`.
    pub force_flexibility_annotations: FxHashSet<FqName>,
    /// `READ_ONLY_ANNOTATIONS`.
    pub read_only_annotations: FxHashSet<FqName>,
    /// `MUTABLE_ANNOTATIONS`.
    pub mutable_annotations: FxHashSet<FqName>,
    // packages (JavaNullabilityAnnotationSettings.kt)
    pub jspecify_old_annotations_package: FqName,
    pub jspecify_annotations_package: FqName,
}

fn fq(s: &str) -> FqName {
    FqName::parse(s)
}

static NAMES: LazyLock<JvmAnnotationNames> = LazyLock::new(|| {
    let jetbrains_not_null = fq("org.jetbrains.annotations.NotNull");
    let jetbrains_nullable = fq("org.jetbrains.annotations.Nullable");
    let jetbrains_mutable = fq("org.jetbrains.annotations.Mutable");
    let jetbrains_read_only = fq("org.jetbrains.annotations.ReadOnly");
    let jetbrains_unmodifiable = fq("org.jetbrains.annotations.Unmodifiable");
    let jetbrains_unmodifiable_view = fq("org.jetbrains.annotations.UnmodifiableView");
    let read_only = fq("kotlin.annotations.jvm.ReadOnly");
    let mutable = fq("kotlin.annotations.jvm.Mutable");
    let jspecify_old_nullable = fq("org.jspecify.nullness.Nullable");
    let jspecify_non_null = fq("org.jspecify.annotations.NonNull");
    let jspecify_nullable = fq("org.jspecify.annotations.Nullable");
    let chromium_non_null = fq("org.chromium.build.annotations.NonNull");
    let chromium_nullable = fq("org.chromium.build.annotations.Nullable");
    let javax_nonnull = fq("javax.annotation.Nonnull");
    let javax_nullable = fq("javax.annotation.Nullable");
    let javax_check_for_null = fq("javax.annotation.CheckForNull");
    let jspecify_old_nullness_unspecified = fq("org.jspecify.nullness.NullnessUnspecified");
    let jspecify_nullness_unspecified = fq("org.jspecify.annotations.NullnessUnspecified");

    let not_null_annotations: FxHashSet<FqName> = [
        jetbrains_not_null,
        jspecify_non_null,
        fq("android.annotation.NonNull"),
        fq("androidx.annotation.NonNull"),
        fq("androidx.annotation.RecentlyNonNull"),
        fq("android.support.annotation.NonNull"),
        fq("com.android.annotations.NonNull"),
        fq("org.checkerframework.checker.nullness.compatqual.NonNullDecl"),
        fq("org.checkerframework.checker.nullness.qual.NonNull"),
        fq("edu.umd.cs.findbugs.annotations.NonNull"),
        fq("io.reactivex.annotations.NonNull"),
        fq("io.reactivex.rxjava3.annotations.NonNull"),
        fq("org.eclipse.jdt.annotation.NonNull"),
        fq("lombok.NonNull"),
        fq("jakarta.annotation.Nonnull"),
        chromium_non_null,
    ]
    .into_iter()
    .collect();
    let nullable_annotations: FxHashSet<FqName> = [
        jetbrains_nullable,
        jspecify_old_nullable,
        jspecify_nullable,
        javax_nullable,
        javax_check_for_null,
        fq("android.annotation.Nullable"),
        fq("androidx.annotation.Nullable"),
        fq("androidx.annotation.RecentlyNullable"),
        fq("android.support.annotation.Nullable"),
        fq("com.android.annotations.Nullable"),
        fq("org.checkerframework.checker.nullness.compatqual.NullableDecl"),
        fq("org.checkerframework.checker.nullness.qual.Nullable"),
        fq("edu.umd.cs.findbugs.annotations.Nullable"),
        fq("edu.umd.cs.findbugs.annotations.PossiblyNull"),
        fq("edu.umd.cs.findbugs.annotations.CheckForNull"),
        fq("io.reactivex.annotations.Nullable"),
        fq("io.reactivex.rxjava3.annotations.Nullable"),
        fq("org.eclipse.jdt.annotation.Nullable"),
        fq("jakarta.annotation.Nullable"),
        fq("io.vertx.codegen.annotations.Nullable"),
        chromium_nullable,
    ]
    .into_iter()
    .collect();

    JvmAnnotationNames {
        jetbrains_not_null,
        jetbrains_nullable,
        jetbrains_mutable,
        jetbrains_read_only,
        jetbrains_unmodifiable,
        jetbrains_unmodifiable_view,
        read_only,
        mutable,
        purely_implements: fq("kotlin.jvm.PurelyImplements"),
        enhanced_nullability: fq("kotlin.jvm.internal.EnhancedNullability"),
        enhanced_mutability: fq("kotlin.jvm.internal.EnhancedMutability"),
        under_migration: fq("kotlin.annotations.jvm.UnderMigration"),
        target: fq("java.lang.annotation.Target"),
        retention: fq("java.lang.annotation.Retention"),
        deprecated: fq("java.lang.Deprecated"),
        documented: fq("java.lang.annotation.Documented"),
        repeatable: fq("java.lang.annotation.Repeatable"),
        jspecify_old_nullable,
        jspecify_old_null_marked: fq("org.jspecify.nullness.NullMarked"),
        jspecify_old_nullness_unspecified,
        jspecify_non_null,
        jspecify_nullable,
        jspecify_null_marked: fq("org.jspecify.annotations.NullMarked"),
        jspecify_nullness_unspecified,
        jspecify_null_unmarked: fq("org.jspecify.annotations.NullUnmarked"),
        chromium_non_null,
        chromium_nullable,
        chromium_null_marked: fq("org.chromium.build.annotations.NullMarked"),
        chromium_null_unmarked: fq("org.chromium.build.annotations.NullUnmarked"),
        javax_type_qualifier: fq("javax.annotation.meta.TypeQualifier"),
        javax_type_qualifier_nickname: fq("javax.annotation.meta.TypeQualifierNickname"),
        javax_type_qualifier_default: fq("javax.annotation.meta.TypeQualifierDefault"),
        javax_nonnull,
        javax_nullable,
        javax_check_for_null,
        javax_parameters_are_nonnull_by_default: fq("javax.annotation.ParametersAreNonnullByDefault"),
        javax_parameters_are_nullable_by_default: fq("javax.annotation.ParametersAreNullableByDefault"),
        built_in_type_qualifier_annotations: [javax_nonnull, javax_check_for_null],
        not_null_annotations,
        nullable_annotations,
        force_flexibility_annotations: [jspecify_old_nullness_unspecified, jspecify_nullness_unspecified].into_iter().collect(),
        read_only_annotations: [jetbrains_read_only, read_only, jetbrains_unmodifiable, jetbrains_unmodifiable_view]
            .into_iter()
            .collect(),
        mutable_annotations: [jetbrains_mutable, mutable].into_iter().collect(),
        jspecify_old_annotations_package: fq("org.jspecify.nullness"),
        jspecify_annotations_package: fq("org.jspecify.annotations"),
    }
});

pub fn jvm_annotation_names() -> &'static JvmAnnotationNames {
    &NAMES
}
