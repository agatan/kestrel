//! Port of core/compiler.common.jvm/src/org/jetbrains/kotlin/load/java/
//! AbstractAnnotationTypeQualifierResolver.kt and compiler/fir/fir-jvm/src/org/jetbrains/kotlin/
//! fir/java/enhancement/FirAnnotationTypeQualifierResolver.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Annotations are resolved `AnnotationValue`s; type-use annotations of cone types are known by
//! class id only (no arguments), which loses nothing the resolver reads: the only argument it
//! inspects on a nullability annotation is `javax.annotation.Nonnull.when`, a declaration
//! annotation. The resolved-nickname cache of upstream is not kept (a lookup per use).

use ktrs_sema::name::{ClassId, FqName};
use ktrs_sema::symbols::{AnnotationValue, ConstValue};

use super::super::annotation_names::jvm_annotation_names;
use super::qualifiers::{
    built_in_type_qualifier_default, is_jspecify_or_chromium_default, AnnotationQualifierApplicabilityType, ApplicabilitySet, JavaDefaultQualifiers,
    JavaTypeQualifiersByElementType, MutabilityQualifier, MutabilityQualifierWithMigrationStatus, NullabilityQualifier,
    NullabilityQualifierWithMigrationStatus, WithMigrationStatus,
};
use super::state::{JavaTypeEnhancementState, ReportLevel};
use crate::java::session::JavaSession;

/// `FirAnnotationTypeQualifierResolver` of a session.
pub struct TypeQualifierResolver<'a> {
    pub session: &'a dyn JavaSession,
}

fn fq(a: &AnnotationValue) -> FqName {
    a.class_id.as_fq_name()
}

/// `enumArguments`: the enum entry names of all arguments (resolved argument mappings never
/// hold named-argument expressions, so `onlyValue` has no effect in K2).
pub fn enum_arguments(a: &AnnotationValue) -> Vec<&'static str> {
    fn collect(v: &ConstValue, out: &mut Vec<&'static str>) {
        match v {
            ConstValue::Enum(_, n) => out.push(n.as_str()),
            ConstValue::Array(items) => items.iter().for_each(|i| collect(i, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for (_, v) in &a.arguments {
        collect(v, &mut out);
    }
    out
}

/// A type-use annotation known by class id.
pub fn annotation_of(id: ClassId) -> AnnotationValue {
    AnnotationValue {
        class_id: id,
        arguments: Default::default(),
    }
}

impl<'a> TypeQualifierResolver<'a> {
    pub fn new(session: &'a dyn JavaSession) -> Self {
        TypeQualifierResolver { session }
    }

    fn state(&self) -> &JavaTypeEnhancementState {
        &self.session.settings().enhancement_state
    }

    /// `metaAnnotations`: the annotations of the annotation class.
    fn meta_annotations(&self, a: &AnnotationValue) -> &'static [AnnotationValue] {
        match self.session.class_symbol(a.class_id).and_then(|c| c.data().annotations.get()) {
            Some(list) => list,
            None => &[],
        }
    }

    fn find_meta(&self, a: &AnnotationValue, fq_name: FqName) -> Option<&'static AnnotationValue> {
        self.meta_annotations(a).iter().find(|m| fq(m) == fq_name)
    }

    fn has_meta(&self, a: &AnnotationValue, fq_name: FqName) -> bool {
        self.find_meta(a, fq_name).is_some()
    }

    /// `resolveTypeQualifierAnnotation`.
    pub fn resolve_type_qualifier_annotation(&self, a: &AnnotationValue) -> Option<AnnotationValue> {
        let names = jvm_annotation_names();
        if self.state().jsr305.is_disabled() {
            return None;
        }
        if names.built_in_type_qualifier_annotations.contains(&fq(a)) || self.has_meta(a, names.javax_type_qualifier) {
            return Some(a.clone());
        }
        if !self.has_meta(a, names.javax_type_qualifier_nickname) {
            return None;
        }
        self.meta_annotations(a).iter().find_map(|m| self.resolve_type_qualifier_annotation(m))
    }

    /// `resolveQualifierBuiltInDefaultAnnotation`.
    fn resolve_qualifier_built_in_default_annotation(&self, a: &AnnotationValue, is_for_warning_only: bool) -> Option<JavaDefaultQualifiers> {
        if self.state().disabled_default_annotations() {
            return None;
        }
        let mut q = built_in_type_qualifier_default(&fq(a).as_string())?;
        let state = self.resolve_default_annotation_state(a);
        if state == ReportLevel::Ignore {
            return None;
        }
        q.nullability_qualifier.is_for_warning_only = is_for_warning_only || state.is_warning();
        Some(q)
    }

    fn resolve_default_annotation_state(&self, a: &AnnotationValue) -> ReportLevel {
        let name = fq(a);
        if is_jspecify_or_chromium_default(&name.as_string()) {
            return self.state().report_level_for_annotation(name);
        }
        self.resolve_jsr305_annotation_state(a)
    }

    /// `resolveTypeQualifierDefaultAnnotation`.
    fn resolve_type_qualifier_default_annotation(&self, a: &AnnotationValue) -> Option<(AnnotationValue, ApplicabilitySet)> {
        let names = jvm_annotation_names();
        if self.state().jsr305.is_disabled() {
            return None;
        }
        let type_qualifier_default = self.find_meta(a, names.javax_type_qualifier_default)?;
        let type_qualifier = self
            .meta_annotations(a)
            .iter()
            .find(|m| self.resolve_type_qualifier_annotation(m).is_some())?;
        let mut applicability = ApplicabilitySet::default();
        for e in enum_arguments(type_qualifier_default) {
            if let Some(t) = AnnotationQualifierApplicabilityType::by_java_target(e) {
                applicability.insert(t);
            }
        }
        Some((type_qualifier.clone(), applicability.all_if_type_use()))
    }

    /// `isTypeUseAnnotation`: `@Target(TYPE)` (Java's `TYPE_USE` is mapped to Kotlin's `TYPE`).
    pub fn is_type_use_annotation(&self, a: &AnnotationValue) -> bool {
        let target = FqName::parse("kotlin.annotation.Target");
        match self.find_meta(a, target) {
            Some(t) => enum_arguments(t).contains(&"TYPE"),
            None => false,
        }
    }

    /// `shouldPropagateNullability`.
    pub fn should_propagate_nullability(&self, a: &AnnotationValue) -> bool {
        let n = jvm_annotation_names();
        let name = fq(a);
        !(name == n.jspecify_non_null || name == n.jspecify_nullable || name == n.chromium_non_null || name == n.chromium_nullable)
    }

    /// `isAnnotationApplicableFromContainer`.
    pub fn is_annotation_applicable_from_container(&self, a: &AnnotationValue) -> bool {
        self.should_propagate_nullability(a)
    }

    fn resolve_jsr305_annotation_state(&self, a: &AnnotationValue) -> ReportLevel {
        self.resolve_jsr305_custom_state(a).unwrap_or(self.state().jsr305.global_level)
    }

    fn resolve_jsr305_custom_state(&self, a: &AnnotationValue) -> Option<ReportLevel> {
        let state = self.state();
        if let Some(l) = state.jsr305.user_defined_level_for_specific_annotation.get(&fq(a)) {
            return Some(*l);
        }
        let under_migration = self.find_meta(a, jvm_annotation_names().under_migration)?;
        let enum_value = *enum_arguments(under_migration).first()?;
        if let Some(l) = state.jsr305.migration_level {
            return Some(l);
        }
        match enum_value {
            "STRICT" => Some(ReportLevel::Strict),
            "WARN" => Some(ReportLevel::Warn),
            "IGNORE" => Some(ReportLevel::Ignore),
            _ => None,
        }
    }

    fn extract_nullability_one(&self, a: &AnnotationValue, force_warning: bool) -> Option<NullabilityQualifierWithMigrationStatus> {
        if let Some(k) = self.known_nullability(a, force_warning) {
            return Some(k);
        }
        let type_qualifier = self.resolve_type_qualifier_annotation(a)?;
        let jsr305_state = self.resolve_jsr305_annotation_state(a);
        if jsr305_state.is_ignore() {
            return None;
        }
        let mut k = self.known_nullability(&type_qualifier, false)?;
        k.is_for_warning_only = jsr305_state.is_warning();
        Some(k)
    }

    /// `extractNullability(annotations)` (`forceWarning` is only true for IDE external
    /// annotations, which ktrs does not load).
    pub fn extract_nullability(&self, annotations: &[AnnotationValue]) -> Option<NullabilityQualifierWithMigrationStatus> {
        extract_qualifier(annotations, |a| self.extract_nullability_one(a, false))
    }

    fn extract_mutability_one(&self, a: &AnnotationValue) -> Option<MutabilityQualifierWithMigrationStatus> {
        let n = jvm_annotation_names();
        let name = fq(a);
        let qualifier = if n.read_only_annotations.contains(&name) {
            MutabilityQualifier::ReadOnly
        } else if n.mutable_annotations.contains(&name) {
            MutabilityQualifier::Mutable
        } else {
            return None;
        };
        let level = self.state().report_level_for_annotation(name);
        if level.is_ignore() {
            return None;
        }
        Some(WithMigrationStatus {
            qualifier,
            is_for_warning_only: level.is_warning(),
        })
    }

    pub fn extract_mutability(&self, annotations: &[AnnotationValue]) -> Option<MutabilityQualifierWithMigrationStatus> {
        extract_qualifier(annotations, |a| self.extract_mutability_one(a))
    }

    fn extract_default_qualifiers_one(&self, a: &AnnotationValue, is_for_warning_only: bool) -> Option<JavaDefaultQualifiers> {
        if let Some(q) = self.resolve_qualifier_built_in_default_annotation(a, is_for_warning_only) {
            return Some(q);
        }
        let (type_qualifier, applicability) = self.resolve_type_qualifier_default_annotation(a)?;
        let jsr305_state = self
            .resolve_jsr305_custom_state(a)
            .unwrap_or_else(|| self.resolve_jsr305_annotation_state(&type_qualifier));
        if jsr305_state.is_ignore() {
            return None;
        }
        let mut nullability = self.extract_nullability_one(&type_qualifier, false)?;
        nullability.is_for_warning_only = is_for_warning_only || jsr305_state.is_warning();
        Some(JavaDefaultQualifiers::new(nullability, applicability))
    }

    /// `extractAndMergeDefaultQualifiers`.
    pub fn extract_and_merge_default_qualifiers(
        &self,
        old: Option<JavaTypeQualifiersByElementType>,
        annotations: &[AnnotationValue],
        is_for_warning_only: bool,
    ) -> Option<JavaTypeQualifiersByElementType> {
        if self.state().disabled_default_annotations() {
            return old;
        }
        let extracted: Vec<JavaDefaultQualifiers> = annotations
            .iter()
            .filter_map(|a| self.extract_default_qualifiers_one(a, is_for_warning_only))
            .collect();
        if extracted.is_empty() {
            return old;
        }
        // `None`: not considered; `Some(None)`: inconsistent.
        let mut new: [Option<Option<JavaDefaultQualifiers>>; 6] = [None; 6];
        for q in &extracted {
            for t in q.qualifier_applicability_types.iter() {
                let slot = &mut new[t as usize];
                *slot = match *slot {
                    None => Some(Some(*q)),
                    Some(None) => Some(None),
                    Some(Some(pre)) => {
                        let (p, e) = (pre.nullability_qualifier, q.nullability_qualifier);
                        Some(if e == p || (e.is_for_warning_only && !p.is_for_warning_only) {
                            Some(pre)
                        } else if !e.is_for_warning_only && p.is_for_warning_only {
                            Some(*q)
                        } else {
                            None
                        })
                    }
                };
            }
        }
        let mut by_type = old.unwrap_or_default();
        let mut was_update = false;
        for (i, slot) in new.iter().enumerate() {
            if let Some(Some(q)) = slot {
                by_type.default_qualifiers[i] = Some(*q);
                was_update = true;
            }
        }
        if was_update {
            Some(by_type)
        } else {
            old
        }
    }

    /// `knownNullability`.
    fn known_nullability(&self, a: &AnnotationValue, force_warning: bool) -> Option<NullabilityQualifierWithMigrationStatus> {
        let n = jvm_annotation_names();
        let name = fq(a);
        let report_level = self.state().report_level_for_annotation(name);
        if report_level.is_ignore() {
            return None;
        }
        let nullability = if n.not_null_annotations.contains(&name) {
            NullabilityQualifier::NotNull
        } else if n.nullable_annotations.contains(&name) {
            NullabilityQualifier::Nullable
        } else if n.force_flexibility_annotations.contains(&name) {
            NullabilityQualifier::ForceFlexibility
        } else if name == n.javax_nonnull {
            match enum_arguments(a).first().copied() {
                Some("ALWAYS") | None => NullabilityQualifier::NotNull,
                Some("MAYBE") | Some("NEVER") => NullabilityQualifier::Nullable,
                Some("UNKNOWN") => NullabilityQualifier::ForceFlexibility,
                Some(_) => return None,
            }
        } else {
            return None;
        };
        Some(WithMigrationStatus {
            qualifier: nullability,
            is_for_warning_only: report_level.is_warning() || force_warning,
        })
    }
}

/// `extractQualifier`: errors win over warnings; conflicting qualifiers of the same severity
/// cancel out.
fn extract_qualifier<T: Copy + PartialEq>(
    annotations: &[AnnotationValue],
    mut extract: impl FnMut(&AnnotationValue) -> Option<WithMigrationStatus<T>>,
) -> Option<WithMigrationStatus<T>> {
    let mut found: Option<WithMigrationStatus<T>> = None;
    for a in annotations {
        let extracted = extract(a);
        found = match (found, extracted) {
            (None, e) => e,
            (Some(f), None) => Some(f),
            (Some(f), Some(e)) if e == f => Some(f),
            (Some(f), Some(e)) if e.is_for_warning_only && !f.is_for_warning_only => Some(f),
            (Some(f), Some(e)) if !e.is_for_warning_only && f.is_for_warning_only => Some(e),
            _ => return None,
        };
    }
    found
}
