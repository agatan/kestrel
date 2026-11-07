//! Port of core/compiler.common.jvm/src/org/jetbrains/kotlin/load/java/typeEnhancement/
//! {typeQualifiers.kt, typeEnhancementUtils.kt, WithMigrationStatus.kt, TypeComponentPosition.kt}
//! and core/compiler.common.jvm/src/org/jetbrains/kotlin/load/java/{JavaDefaultQualifiers.kt,
//! JavaTypeQualifiersByElementType.kt, AnnotationQualifierApplicabilityType.kt} from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.

use smallvec::SmallVec;

/// `NullabilityQualifier` (declaration order matters: `T! < T? < T`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum NullabilityQualifier {
    ForceFlexibility,
    Nullable,
    NotNull,
}

/// `MutabilityQualifier`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MutabilityQualifier {
    ReadOnly,
    Mutable,
}

/// `WithMigrationStatus<T>`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct WithMigrationStatus<T> {
    pub qualifier: T,
    pub is_for_warning_only: bool,
}

pub type NullabilityQualifierWithMigrationStatus = WithMigrationStatus<NullabilityQualifier>;
pub type MutabilityQualifierWithMigrationStatus = WithMigrationStatus<MutabilityQualifier>;

impl<T> WithMigrationStatus<T> {
    pub fn new(qualifier: T) -> Self {
        WithMigrationStatus {
            qualifier,
            is_for_warning_only: false,
        }
    }
}

/// `JavaTypeQualifiers`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct JavaTypeQualifiers {
    pub nullability: Option<NullabilityQualifier>,
    pub mutability: Option<MutabilityQualifier>,
    pub definitely_not_null: bool,
    pub is_nullability_qualifier_for_warning: bool,
    pub is_mutability_qualifier_for_warning: bool,
}

impl JavaTypeQualifiers {
    pub const NONE: JavaTypeQualifiers = JavaTypeQualifiers {
        nullability: None,
        mutability: None,
        definitely_not_null: false,
        is_nullability_qualifier_for_warning: false,
        is_mutability_qualifier_for_warning: false,
    };

    pub const fn new(nullability: Option<NullabilityQualifier>, mutability: Option<MutabilityQualifier>, definitely_not_null: bool) -> Self {
        JavaTypeQualifiers {
            nullability,
            mutability,
            definitely_not_null,
            is_nullability_qualifier_for_warning: false,
            is_mutability_qualifier_for_warning: false,
        }
    }

    fn nullability_for_errors(&self) -> Option<NullabilityQualifier> {
        if self.is_nullability_qualifier_for_warning {
            None
        } else {
            self.nullability
        }
    }

    fn mutability_for_errors(&self) -> Option<MutabilityQualifier> {
        if self.is_mutability_qualifier_for_warning {
            None
        } else {
            self.mutability
        }
    }

    fn is_definitely_not_null_and_same_severity(&self, is_for_warning: bool) -> bool {
        self.is_nullability_qualifier_for_warning == is_for_warning && self.definitely_not_null
    }

    /// `computeQualifiersForOverride`.
    pub fn compute_qualifiers_for_override(
        &self,
        super_qualifiers: &[JavaTypeQualifiers],
        is_covariant: bool,
        is_for_vararg_parameter: bool,
        ignore_declaration_nullability_annotations: bool,
    ) -> JavaTypeQualifiers {
        let new_nullability_for_errors = select_nullability(
            collect(super_qualifiers.iter().filter_map(|q| q.nullability_for_errors())),
            self.nullability_for_errors(),
            is_covariant,
        );
        let new_nullability = new_nullability_for_errors.or_else(|| {
            select_nullability(
                collect(super_qualifiers.iter().filter_map(|q| q.nullability)),
                self.nullability,
                is_covariant,
            )
        });
        let real_nullability = new_nullability
            .filter(|n| !(ignore_declaration_nullability_annotations || (is_for_vararg_parameter && *n == NullabilityQualifier::Nullable)));
        let is_nullability_for_warning = real_nullability.is_some() && new_nullability_for_errors.is_none();
        let definitely_not_null = real_nullability == Some(NullabilityQualifier::NotNull)
            && (self.is_definitely_not_null_and_same_severity(is_nullability_for_warning)
                || super_qualifiers
                    .iter()
                    .any(|q| q.is_definitely_not_null_and_same_severity(is_nullability_for_warning)));

        let new_mutability_for_errors = select(
            &collect(super_qualifiers.iter().filter_map(|q| q.mutability_for_errors())),
            MutabilityQualifier::Mutable,
            MutabilityQualifier::ReadOnly,
            self.mutability_for_errors(),
            is_covariant,
        );
        let new_mutability = new_mutability_for_errors.or_else(|| {
            select(
                &collect(super_qualifiers.iter().filter_map(|q| q.mutability)),
                MutabilityQualifier::Mutable,
                MutabilityQualifier::ReadOnly,
                self.mutability,
                is_covariant,
            )
        });
        let is_mutability_for_warning = new_mutability.is_some() && new_mutability_for_errors.is_none();
        JavaTypeQualifiers {
            nullability: real_nullability,
            mutability: new_mutability,
            definitely_not_null,
            is_nullability_qualifier_for_warning: is_nullability_for_warning,
            is_mutability_qualifier_for_warning: is_mutability_for_warning,
        }
    }
}

/// `toSet()` preserving first occurrences.
fn collect<T: PartialEq + Copy>(items: impl Iterator<Item = T>) -> SmallVec<[T; 4]> {
    let mut out = SmallVec::new();
    for i in items {
        if !out.contains(&i) {
            out.push(i);
        }
    }
    out
}

/// `Set<T>.select(low, high, own, isCovariant)`.
fn select<T: PartialEq + Copy>(set: &[T], low: T, high: T, own: Option<T>, is_covariant: bool) -> Option<T> {
    if is_covariant {
        let supertype_qualifier = if set.contains(&low) {
            Some(low)
        } else if set.contains(&high) {
            Some(high)
        } else {
            None
        };
        return if supertype_qualifier == Some(low) && own == Some(high) {
            None
        } else {
            own.or(supertype_qualifier)
        };
    }
    // Invariant: the qualifier everybody agrees upon, if there is exactly one.
    let mut effective: SmallVec<[T; 4]> = set.iter().copied().collect();
    if let Some(o) = own {
        if !effective.contains(&o) {
            effective.push(o);
        }
    }
    if effective.len() == 1 {
        Some(effective[0])
    } else {
        None
    }
}

fn select_nullability(
    set: SmallVec<[NullabilityQualifier; 4]>,
    own: Option<NullabilityQualifier>,
    is_covariant: bool,
) -> Option<NullabilityQualifier> {
    if own == Some(NullabilityQualifier::ForceFlexibility) {
        return Some(NullabilityQualifier::ForceFlexibility);
    }
    select(&set, NullabilityQualifier::NotNull, NullabilityQualifier::Nullable, own, is_covariant)
}

/// `TypeComponentPosition`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TypeComponentPosition {
    FlexibleLower,
    FlexibleUpper,
    Inflexible,
}

impl TypeComponentPosition {
    pub fn should_enhance(self) -> bool {
        self != TypeComponentPosition::Inflexible
    }
}

/// `AnnotationQualifierApplicabilityType`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum AnnotationQualifierApplicabilityType {
    MethodReturnType = 0,
    ValueParameter = 1,
    Field = 2,
    TypeUse = 3,
    TypeParameterBounds = 4,
    TypeParameter = 5,
}

impl AnnotationQualifierApplicabilityType {
    pub const ALL: [AnnotationQualifierApplicabilityType; 6] = [
        Self::MethodReturnType,
        Self::ValueParameter,
        Self::Field,
        Self::TypeUse,
        Self::TypeParameterBounds,
        Self::TypeParameter,
    ];

    /// `JAVA_APPLICABILITY_TYPES[javaTarget]` (the first type with a given Java target).
    pub fn by_java_target(target: &str) -> Option<AnnotationQualifierApplicabilityType> {
        Some(match target {
            "METHOD" => Self::MethodReturnType,
            "PARAMETER" => Self::ValueParameter,
            "FIELD" => Self::Field,
            "TYPE_USE" => Self::TypeUse,
            "TYPE_PARAMETER" => Self::TypeParameter,
            _ => return None,
        })
    }

    pub fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// A set of applicability types.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ApplicabilitySet(pub u8);

impl ApplicabilitySet {
    pub fn of(types: &[AnnotationQualifierApplicabilityType]) -> Self {
        ApplicabilitySet(types.iter().fold(0, |a, t| a | t.bit()))
    }
    pub fn contains(self, t: AnnotationQualifierApplicabilityType) -> bool {
        self.0 & t.bit() != 0
    }
    pub fn insert(&mut self, t: AnnotationQualifierApplicabilityType) {
        self.0 |= t.bit();
    }
    pub fn iter(self) -> impl Iterator<Item = AnnotationQualifierApplicabilityType> {
        AnnotationQualifierApplicabilityType::ALL.into_iter().filter(move |t| self.contains(*t))
    }
    /// `allIfTypeUse`: JSR-305 `TYPE_USE` defaults apply to everything but type parameter bounds.
    pub fn all_if_type_use(self) -> Self {
        use AnnotationQualifierApplicabilityType as A;
        if self.contains(A::TypeUse) {
            let mut all = ApplicabilitySet::of(&A::ALL);
            all.0 &= !A::TypeParameterBounds.bit();
            ApplicabilitySet(all.0 | self.0)
        } else {
            self
        }
    }
}

/// `JavaDefaultQualifiers`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct JavaDefaultQualifiers {
    pub nullability_qualifier: NullabilityQualifierWithMigrationStatus,
    pub qualifier_applicability_types: ApplicabilitySet,
    pub definitely_not_null: bool,
    pub prefer_qualifier_over_bound: bool,
    pub prefer_qualifier_over_supertype: bool,
}

impl JavaDefaultQualifiers {
    pub fn new(nullability_qualifier: NullabilityQualifierWithMigrationStatus, applicability: ApplicabilitySet) -> Self {
        JavaDefaultQualifiers {
            nullability_qualifier,
            qualifier_applicability_types: applicability,
            definitely_not_null: nullability_qualifier.qualifier == NullabilityQualifier::NotNull,
            prefer_qualifier_over_bound: false,
            prefer_qualifier_over_supertype: false,
        }
    }
}

/// `APPLICABILITY_OF_JSPECIFY_DEFAULTS`.
fn jspecify_applicability() -> ApplicabilitySet {
    use AnnotationQualifierApplicabilityType as A;
    ApplicabilitySet::of(&[A::Field, A::MethodReturnType, A::ValueParameter, A::TypeParameterBounds, A::TypeUse])
}

/// `BUILT_IN_TYPE_QUALIFIER_DEFAULT_ANNOTATIONS` (JSpecify, Chromium and `javax` defaults).
pub fn built_in_type_qualifier_default(fq_name: &str) -> Option<JavaDefaultQualifiers> {
    let marked = || JavaDefaultQualifiers {
        nullability_qualifier: WithMigrationStatus::new(NullabilityQualifier::NotNull),
        qualifier_applicability_types: jspecify_applicability(),
        definitely_not_null: false,
        prefer_qualifier_over_bound: true,
        prefer_qualifier_over_supertype: true,
    };
    let unmarked = || JavaDefaultQualifiers {
        nullability_qualifier: WithMigrationStatus::new(NullabilityQualifier::ForceFlexibility),
        qualifier_applicability_types: jspecify_applicability(),
        definitely_not_null: false,
        prefer_qualifier_over_bound: true,
        prefer_qualifier_over_supertype: true,
    };
    let javax = |q| {
        JavaDefaultQualifiers::new(
            WithMigrationStatus::new(q),
            ApplicabilitySet::of(&[AnnotationQualifierApplicabilityType::ValueParameter]),
        )
    };
    Some(match fq_name {
        "org.jspecify.nullness.NullMarked" | "org.jspecify.annotations.NullMarked" | "org.chromium.build.annotations.NullMarked" => marked(),
        "org.jspecify.annotations.NullUnmarked" | "org.chromium.build.annotations.NullUnmarked" => unmarked(),
        "javax.annotation.ParametersAreNonnullByDefault" => javax(NullabilityQualifier::NotNull),
        "javax.annotation.ParametersAreNullableByDefault" => javax(NullabilityQualifier::Nullable),
        _ => return None,
    })
}

/// Whether `fq_name` is a JSpecify or Chromium default annotation (`JSPECIFY_DEFAULT_ANNOTATIONS`,
/// `CHROMIUM_DEFAULT_ANNOTATIONS`).
pub fn is_jspecify_or_chromium_default(fq_name: &str) -> bool {
    matches!(
        fq_name,
        "org.jspecify.nullness.NullMarked"
            | "org.jspecify.annotations.NullMarked"
            | "org.jspecify.annotations.NullUnmarked"
            | "org.chromium.build.annotations.NullMarked"
            | "org.chromium.build.annotations.NullUnmarked"
    )
}

/// `JavaTypeQualifiersByElementType`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct JavaTypeQualifiersByElementType {
    pub default_qualifiers: [Option<JavaDefaultQualifiers>; 6],
}

impl JavaTypeQualifiersByElementType {
    pub fn get(&self, t: AnnotationQualifierApplicabilityType) -> Option<JavaDefaultQualifiers> {
        self.default_qualifiers[t as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use NullabilityQualifier::*;

    #[test]
    fn override_selection() {
        let own = JavaTypeQualifiers::new(None, None, false);
        let nn = JavaTypeQualifiers::new(Some(NotNull), None, false);
        let n = JavaTypeQualifiers::new(Some(Nullable), None, false);
        // Covariant (return types): the supertype's not-null wins over an unannotated override.
        assert_eq!(own.compute_qualifiers_for_override(&[nn], true, false, false).nullability, Some(NotNull));
        // A nullable override of a not-null return type is dropped.
        assert_eq!(n.compute_qualifiers_for_override(&[nn], true, false, false).nullability, None);
        // Invariant (parameters): conflicting qualifiers are discarded.
        assert_eq!(nn.compute_qualifiers_for_override(&[n], false, false, false).nullability, None);
        assert_eq!(own.compute_qualifiers_for_override(&[n], false, false, false).nullability, Some(Nullable));
        // Nullable varargs are not enhanced.
        assert_eq!(n.compute_qualifiers_for_override(&[], false, true, false).nullability, None);
    }
}
