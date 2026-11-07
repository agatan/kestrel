//! Port of core/compiler.common.jvm/src/org/jetbrains/kotlin/load/java/typeEnhancement/
//! AbstractSignatureParts.kt and `EnhancementSignatureParts` of compiler/fir/fir-jvm/src/org/
//! jetbrains/kotlin/fir/java/enhancement/SignatureEnhancement.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! Types enhanced for warnings (`EnhancedTypeForWarningAttribute`) are not attributes of cone
//! types in ktrs (see `signature`), so `enhancedForWarnings` of overridden types and bounds is
//! not consulted: warning-level qualifiers of supertypes do not propagate to overrides.

use rustc_hash::FxHashMap;

use ktrs_sema::symbols::{AnnotationValue, TypeParamOwner};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::type_utils::attributes;
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};

use super::qualifier_resolver::{annotation_of, TypeQualifierResolver};
use super::qualifiers::{
    AnnotationQualifierApplicabilityType as A, JavaDefaultQualifiers, JavaTypeQualifiers, JavaTypeQualifiersByElementType, MutabilityQualifier,
    NullabilityQualifier, NullabilityQualifierWithMigrationStatus, WithMigrationStatus,
};
use crate::java::class_map::java_to_kotlin_class_map;
use crate::java::session::JavaAwareEnv;

/// `TypeEnhancementInfo`: predefined qualifiers by type component index.
#[derive(Clone, Debug, Default)]
pub struct TypeEnhancementInfo {
    pub map: FxHashMap<usize, JavaTypeQualifiers>,
}

impl TypeEnhancementInfo {
    /// `copyForWarnings`.
    pub fn copy_for_warnings(&self) -> TypeEnhancementInfo {
        TypeEnhancementInfo {
            map: self
                .map
                .iter()
                .map(|(k, v)| {
                    let mut v = *v;
                    v.is_nullability_qualifier_for_warning = true;
                    v.is_mutability_qualifier_for_warning = true;
                    (*k, v)
                })
                .collect(),
        }
    }
}

/// `IndexedJavaTypeQualifiers`.
pub struct IndexedQualifiers<'p> {
    computed: Vec<JavaTypeQualifiers>,
    predefined: Option<&'p TypeEnhancementInfo>,
}

impl IndexedQualifiers<'_> {
    pub fn get(&self, index: usize) -> JavaTypeQualifiers {
        if let Some(p) = self.predefined.and_then(|p| p.map.get(&index)) {
            return *p;
        }
        self.computed.get(index).copied().unwrap_or(JavaTypeQualifiers::NONE)
    }
}

/// `TypeAndDefaultQualifiers`.
#[derive(Clone)]
struct TypeAndDefaultQualifiers {
    ty: Option<TypeId>,
    default_qualifiers: Option<JavaTypeQualifiersByElementType>,
    type_parameter_for_argument: Option<TypeParamId>,
}

/// `EnhancementSignatureParts`.
pub struct SignatureParts<'a> {
    pub env: JavaAwareEnv<'a>,
    pub resolver: &'a TypeQualifierResolver<'a>,
    /// `typeContainer?.annotations` (unfiltered).
    pub container_annotations: &'a [AnnotationValue],
    pub is_covariant: bool,
    pub force_only_head_type_constructor: bool,
    pub container_applicability_type: A,
    pub container_default_type_qualifiers: Option<JavaTypeQualifiersByElementType>,
    /// `typeContainer is FirValueParameter && typeContainer.isVararg`.
    pub container_is_vararg_parameter: bool,
}

/// `type.annotations` (`typeAnnotations`): the type-use annotations, by class id.
pub fn type_annotations(t: TypeId) -> Vec<AnnotationValue> {
    attributes(t).annotations.iter().map(|c| annotation_of(*c)).collect()
}

impl<'a> SignatureParts<'a> {
    fn ctx(&self) -> TypeContext<'_> {
        TypeContext::new(&self.env)
    }

    /// `containerAnnotations`: filtered by `isAnnotationApplicableFromContainer`.
    fn container_annotations(&self) -> Vec<AnnotationValue> {
        self.container_annotations
            .iter()
            .filter(|a| self.resolver.is_annotation_applicable_from_container(a))
            .cloned()
            .collect()
    }

    /// `KotlinTypeMarker.nullabilityQualifier`.
    fn nullability_qualifier(&self, t: TypeId) -> Option<NullabilityQualifier> {
        if t.lower_bound_if_flexible().is_marked_nullable() {
            Some(NullabilityQualifier::Nullable)
        } else if !t.upper_bound_if_flexible().is_marked_nullable() {
            Some(NullabilityQualifier::NotNull)
        } else {
            None
        }
    }

    /// `KotlinTypeMarker.mutabilityQualifier`.
    fn mutability_qualifier(&self, t: TypeId) -> Option<MutabilityQualifier> {
        let map = java_to_kotlin_class_map();
        let fq_of = |x: TypeId| match x.kind() {
            TypeKind::Class { class, .. } => Some(class.as_fq_name()),
            _ => None,
        };
        if fq_of(t.lower_bound_if_flexible()).is_some_and(|f| map.is_read_only(f)) {
            Some(MutabilityQualifier::ReadOnly)
        } else if fq_of(t.upper_bound_if_flexible()).is_some_and(|f| map.is_mutable(f)) {
            Some(MutabilityQualifier::Mutable)
        } else {
            None
        }
    }

    /// `extractQualifiers` (of an overridden type component); `for_warnings` is its
    /// `enhancedForWarnings`, known for the top-level component of enhanced Java members.
    fn extract_qualifiers(&self, t: TypeId, for_warnings: Option<TypeId>) -> JavaTypeQualifiers {
        let nullability_for_errors = self.nullability_qualifier(t);
        let nullability = nullability_for_errors.or_else(|| for_warnings.and_then(|w| self.nullability_qualifier(w)));
        let mutability_for_errors = self.mutability_qualifier(t);
        let mutability = mutability_for_errors.or_else(|| for_warnings.and_then(|w| self.mutability_qualifier(w)));
        JavaTypeQualifiers {
            nullability,
            mutability,
            definitely_not_null: self.ctx().is_definitely_not_null_type(t),
            is_nullability_qualifier_for_warning: nullability != nullability_for_errors,
            is_mutability_qualifier_for_warning: mutability != mutability_for_errors,
        }
    }

    /// `typeConstructor().getTypeParameterClassifier()`.
    fn type_parameter_use(t: TypeId) -> Option<TypeParamId> {
        match t.lower_bound_if_flexible().kind() {
            TypeKind::TypeParameter { param, .. } => Some(*param),
            TypeKind::DefinitelyNotNull { original } => match original.kind() {
                TypeKind::TypeParameter { param, .. } => Some(*param),
                _ => None,
            },
            _ => None,
        }
    }

    fn is_array_or_primitive_array(t: TypeId) -> bool {
        match t.lower_bound_if_flexible().kind() {
            TypeKind::Class { class, .. } => {
                let ids = ktrs_sema::standard::standard_class_ids();
                *class == ids.array || ids.primitive_array_type_by_element_type.values().any(|a| a == class)
            }
            _ => false,
        }
    }

    fn extract_qualifiers_from_annotations(&self, t: &TypeAndDefaultQualifiers, default: Option<JavaDefaultQualifiers>) -> JavaTypeQualifiers {
        let ctx = self.ctx();
        if t.ty.is_none() {
            if let Some(p) = t.type_parameter_for_argument {
                if p.variance() == ktrs_sema::types::Variance::In {
                    // `?` cannot become `? extends X` against `C<in T>`.
                    return JavaTypeQualifiers::NONE;
                }
            }
        }
        let is_head = t.type_parameter_for_argument.is_none();
        let type_annotations_list = t.ty.map(type_annotations).unwrap_or_default();
        let type_parameter_use = t.ty.and_then(Self::type_parameter_use);
        let type_parameter_bounds = self.container_applicability_type == A::TypeParameterBounds;
        let composed: Vec<AnnotationValue> = if !is_head {
            type_annotations_list
        } else if !type_parameter_bounds && t.ty.is_some_and(Self::is_array_or_primitive_array) {
            // `enableImprovementsInStrictMode`: TYPE_USE container annotations are not applied twice.
            let mut c: Vec<AnnotationValue> = self
                .container_annotations()
                .into_iter()
                .filter(|a| !self.resolver.is_type_use_annotation(a))
                .collect();
            c.extend(type_annotations_list);
            c
        } else {
            let mut c = self.container_annotations();
            c.extend(type_annotations_list);
            c
        };
        let annotations_mutability = self.resolver.extract_mutability(&composed);
        let annotations_nullability = self.resolver.extract_nullability(&composed);
        if let Some(n) = annotations_nullability {
            return JavaTypeQualifiers {
                nullability: Some(n.qualifier),
                mutability: annotations_mutability.map(|m| m.qualifier),
                definitely_not_null: n.qualifier == NullabilityQualifier::NotNull && type_parameter_use.is_some(),
                is_nullability_qualifier_for_warning: n.is_for_warning_only,
                is_mutability_qualifier_for_warning: annotations_mutability.is_some_and(|m| m.is_for_warning_only),
            };
        }
        let referenced_parameter_bounds_nullability = type_parameter_use.and_then(|p| self.bounds_nullability(ctx, p));
        let default_nullability = get_default_nullability(referenced_parameter_bounds_nullability, default);
        let definitely_not_null = referenced_parameter_bounds_nullability.is_some_and(|b| b.qualifier == NullabilityQualifier::NotNull)
            || (type_parameter_use.is_some() && default.is_some_and(|d| d.definitely_not_null));
        let substituted_parameter_bounds_nullability = t.type_parameter_for_argument.and_then(|p| self.bounds_nullability(ctx, p)).map(|b| {
            if b.qualifier == NullabilityQualifier::Nullable {
                WithMigrationStatus {
                    qualifier: NullabilityQualifier::ForceFlexibility,
                    ..b
                }
            } else {
                b
            }
        });
        let result = most_specific(substituted_parameter_bounds_nullability, default_nullability);
        JavaTypeQualifiers {
            nullability: result.map(|r| r.qualifier),
            mutability: annotations_mutability.map(|m| m.qualifier),
            definitely_not_null,
            is_nullability_qualifier_for_warning: result.is_some_and(|r| r.is_for_warning_only),
            is_mutability_qualifier_for_warning: annotations_mutability.is_some_and(|m| m.is_for_warning_only),
        }
    }

    fn extract_default_qualifier(&self, t: &TypeAndDefaultQualifiers) -> Option<JavaDefaultQualifiers> {
        let is_head = t.type_parameter_for_argument.is_none();
        let applicability = if is_head || self.container_applicability_type == A::TypeParameterBounds {
            self.container_applicability_type
        } else {
            A::TypeUse
        };
        t.default_qualifiers.and_then(|d| d.get(applicability))
    }

    /// `TypeParameterMarker.boundsNullability`.
    fn bounds_nullability(&self, ctx: TypeContext<'_>, p: TypeParamId) -> Option<NullabilityQualifierWithMigrationStatus> {
        let from_java = match p.data().owner.get() {
            Some(TypeParamOwner::Class(c)) => c.data().origin.is_java(),
            Some(TypeParamOwner::Callable(c)) => c.data().origin.is_java(),
            _ => false,
        };
        if !from_java {
            return None;
        }
        let bounds = ctx.get_upper_bounds(p);
        if bounds.iter().all(|b| b.is_error()) {
            return None;
        }
        let have_nullability_qualifier: Vec<TypeId> = bounds.iter().copied().filter(|b| self.nullability_qualifier(*b).is_some()).collect();
        if have_nullability_qualifier.is_empty() {
            return None;
        }
        if !have_nullability_qualifier.iter().any(|b| self.should_propagate_bound_nullness(*b)) {
            return Some(WithMigrationStatus::new(NullabilityQualifier::ForceFlexibility));
        }
        let qualifier = if bounds.iter().all(|b| ctx.is_nullable_type(*b)) {
            NullabilityQualifier::Nullable
        } else {
            NullabilityQualifier::NotNull
        };
        Some(WithMigrationStatus::new(qualifier))
    }

    /// `shouldPropagateBoundNullness`.
    fn should_propagate_bound_nullness(&self, t: TypeId) -> bool {
        type_annotations(t).iter().all(|a| self.resolver.should_propagate_nullability(a))
    }

    /// `computeIndexedQualifiers`.
    pub fn compute_indexed_qualifiers<'p>(
        &self,
        t: TypeId,
        overrides: &[TypeId],
        overrides_for_warnings: &[Option<TypeId>],
        predefined: Option<&'p TypeEnhancementInfo>,
        ignore_declaration_nullability_annotations: bool,
    ) -> IndexedQualifiers<'p> {
        let indexed_this = self.to_indexed(t);
        let indexed_from_supertypes: Vec<Vec<TypeAndDefaultQualifiers>> = overrides.iter().map(|o| self.to_indexed(*o)).collect();
        let ctx = self.ctx();
        let covariantly_overridden_with_different_constructor =
            self.is_covariant && overrides.iter().any(|o| !AbstractTypeChecker::equal_types_ctx(ctx, t, *o, false, false));
        let size = if self.force_only_head_type_constructor { 1 } else { indexed_this.len() };
        let computed = (0..size)
            .map(|index| {
                let entry = &indexed_this[index];
                let default = self.extract_default_qualifier(entry);
                if index > 0 && covariantly_overridden_with_different_constructor {
                    return if default.is_some_and(|d| d.prefer_qualifier_over_supertype) {
                        self.extract_qualifiers_from_annotations(entry, default)
                    } else {
                        JavaTypeQualifiers::NONE
                    };
                }
                let qualifiers = self.extract_qualifiers_from_annotations(entry, default);
                let super_qualifiers: Vec<JavaTypeQualifiers> = indexed_from_supertypes
                    .iter()
                    .enumerate()
                    .filter_map(|(k, s)| {
                        let w = if index == 0 {
                            overrides_for_warnings.get(k).copied().flatten()
                        } else {
                            None
                        };
                        s.get(index).and_then(|e| e.ty).map(|ty| self.extract_qualifiers(ty, w))
                    })
                    .collect();
                qualifiers.compute_qualifiers_for_override(
                    &super_qualifiers,
                    index == 0 && self.is_covariant,
                    index == 0 && self.container_is_vararg_parameter,
                    ignore_declaration_nullability_annotations,
                )
            })
            .collect();
        IndexedQualifiers { computed, predefined }
    }

    /// `toIndexed`: a pre-order walk over the type and its arguments.
    fn to_indexed(&self, t: TypeId) -> Vec<TypeAndDefaultQualifiers> {
        let mut result = Vec::with_capacity(1);
        let root = TypeAndDefaultQualifiers {
            ty: Some(t),
            default_qualifiers: self.resolver.extract_and_merge_default_qualifiers(
                self.container_default_type_qualifiers,
                &type_annotations(t),
                false,
            ),
            type_parameter_for_argument: None,
        };
        self.flatten(root, &mut result);
        result
    }

    fn flatten(&self, node: TypeAndDefaultQualifiers, result: &mut Vec<TypeAndDefaultQualifiers>) {
        let children = node.ty.map(|ty| self.children(ty, node.default_qualifiers));
        result.push(node);
        for c in children.into_iter().flatten() {
            self.flatten(c, result);
        }
    }

    fn children(&self, ty: TypeId, parent_defaults: Option<JavaTypeQualifiersByElementType>) -> Vec<TypeAndDefaultQualifiers> {
        let lower = ty.lower_bound_if_flexible();
        let params: &[TypeParamId] = match lower.kind() {
            TypeKind::Class { class, .. } => ktrs_sema::typesystem::TypeEnv::class_type_parameters(&self.env, *class),
            _ => &[],
        };
        let args = ty.type_arguments();
        params
            .iter()
            .enumerate()
            .map(|(i, p)| match args.get(i).copied().and_then(Projection::type_or_none) {
                None => TypeAndDefaultQualifiers {
                    ty: None,
                    default_qualifiers: parent_defaults,
                    type_parameter_for_argument: Some(*p),
                },
                Some(arg) => TypeAndDefaultQualifiers {
                    ty: Some(arg),
                    default_qualifiers: self
                        .resolver
                        .extract_and_merge_default_qualifiers(parent_defaults, &type_annotations(arg), false),
                    type_parameter_for_argument: Some(*p),
                },
            })
            .collect()
    }
}

/// `getDefaultNullability`.
fn get_default_nullability(
    referenced_parameter_bounds_nullability: Option<NullabilityQualifierWithMigrationStatus>,
    default: Option<JavaDefaultQualifiers>,
) -> Option<NullabilityQualifierWithMigrationStatus> {
    let default_nullability = default.map(|d| d.nullability_qualifier);
    if let Some(d) = default {
        if d.prefer_qualifier_over_bound {
            return Some(d.nullability_qualifier);
        }
    }
    referenced_parameter_bounds_nullability
        .filter(|b| b.qualifier == NullabilityQualifier::NotNull)
        .or(default_nullability)
}

/// `mostSpecific`.
fn most_specific(
    a: Option<NullabilityQualifierWithMigrationStatus>,
    b: Option<NullabilityQualifierWithMigrationStatus>,
) -> Option<NullabilityQualifierWithMigrationStatus> {
    let (Some(a), Some(bb)) = (a, b) else { return a.or(b) };
    if a.is_for_warning_only && !bb.is_for_warning_only {
        return b;
    }
    if !a.is_for_warning_only && bb.is_for_warning_only {
        return Some(a);
    }
    if a.qualifier < bb.qualifier {
        return b;
    }
    if a.qualifier > bb.qualifier {
        return Some(a);
    }
    b
}
