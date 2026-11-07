//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/enhancement/javaTypeUtils.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Upstream returns one type whose warning-level enhancements are carried by
//! `EnhancedTypeForWarningAttribute`. ktrs has no such type attribute: [`enhance`] computes the
//! type with error-level qualifiers only, and with `for_warnings = true` the type that the
//! attribute would hold (`enhancedTypeForWarningOrSelf`), with warning-level qualifiers applied
//! as well. Callers keep the latter when it differs (see `signature::EnhancementWarnings`).

use ktrs_sema::name::ClassId;
use ktrs_sema::types::{attr_flags, Args, Attrs, Projection, TypeId, TypeKind};
use ktrs_sema::typesystem::type_utils::{
    attributes, flexible_bounds, has_enhanced_nullability, is_raw_flexible, is_trivial_flexible, new_flexible, new_raw, standard_types,
};
use ktrs_sema::typesystem::{TypeContext, TypeEnv};

use super::qualifiers::{MutabilityQualifier, NullabilityQualifier, TypeComponentPosition};
use super::signature_parts::IndexedQualifiers;
use crate::java::class_map::java_to_kotlin_class_map;
use crate::java::session::JavaAwareEnv;

/// `ConeKotlinType.enhance(session, qualifiers)`: `None` when nothing changes.
pub fn enhance(env: JavaAwareEnv<'_>, t: TypeId, qualifiers: &IndexedQualifiers<'_>, for_warnings: bool) -> Option<TypeId> {
    let mut sizes = Vec::new();
    compute_subtree_sizes(t, &mut sizes);
    Enhancer {
        env,
        qualifiers,
        sizes,
        for_warnings,
    }
    .enhance_cone(t, 0)
}

/// The type `EnhancedTypeForWarningAttribute` would hold for the top-level component of `t`
/// (`enhancedTypeForWarningOrSelf` of the enhanced lower bound for flexible types), when
/// warning-level qualifiers change it; `None` otherwise.
pub fn enhanced_type_for_warning(env: JavaAwareEnv<'_>, t: TypeId, qualifiers: &IndexedQualifiers<'_>) -> Option<TypeId> {
    let mut sizes = Vec::new();
    compute_subtree_sizes(t, &mut sizes);
    let strict = Enhancer {
        env,
        qualifiers,
        sizes: sizes.clone(),
        for_warnings: false,
    };
    let warn = Enhancer {
        env,
        qualifiers,
        sizes,
        for_warnings: true,
    };
    match t.kind() {
        TypeKind::Flexible { lower, .. } => {
            let s = strict
                .enhance_inflexible(*lower, TypeComponentPosition::FlexibleLower, 0, None, false)
                .unwrap_or(*lower);
            let w = warn
                .enhance_inflexible(*lower, TypeComponentPosition::FlexibleLower, 0, None, false)
                .unwrap_or(*lower);
            (s != w).then_some(w)
        }
        _ => {
            let s = strict.enhance_cone(t, 0).unwrap_or(t);
            let w = warn.enhance_cone(t, 0).unwrap_or(t);
            (s != w).then_some(w)
        }
    }
}

/// `computeSubtreeSizes`: the size of each type component's subtree in a pre-order walk.
fn compute_subtree_sizes(t: TypeId, result: &mut Vec<usize>) -> usize {
    let index = result.len();
    result.push(0);
    let mut size = 1;
    for a in t.type_arguments() {
        size += match a.type_or_none() {
            Some(x) => compute_subtree_sizes(x, result),
            None => {
                result.push(1);
                1
            }
        };
    }
    result[index] = size;
    size
}

struct Enhancer<'a, 'q> {
    env: JavaAwareEnv<'a>,
    qualifiers: &'q IndexedQualifiers<'q>,
    sizes: Vec<usize>,
    for_warnings: bool,
}

impl Enhancer<'_, '_> {
    fn ctx(&self) -> TypeContext<'_> {
        TypeContext::new(&self.env)
    }

    /// `enhanceConeKotlinType`.
    fn enhance_cone(&self, t: TypeId, index: usize) -> Option<TypeId> {
        if let Some((lower, upper)) = flexible_bounds(t) {
            if !matches!(t.kind(), TypeKind::Flexible { .. }) {
                return None;
            }
            let lower_result = self.enhance_inflexible(lower, TypeComponentPosition::FlexibleLower, index, None, false);
            let precomputed: Option<Args> = if is_trivial_flexible(t) {
                lower_result.map(|l| l.type_arguments().iter().copied().collect())
            } else {
                None
            };
            let upper_result = self.enhance_inflexible(upper, TypeComponentPosition::FlexibleUpper, index, precomputed.as_ref(), false);
            if lower_result.is_none() && upper_result.is_none() {
                return None;
            }
            let (l, u) = (lower_result.unwrap_or(lower), upper_result.unwrap_or(upper));
            if is_raw_flexible(t) {
                return Some(new_raw(l, u));
            }
            let result = self.ctx().cone_flexible_or_simple_type(l, u, is_trivial_flexible(t));
            // `withEnhancedNullabilityAttributeIfRigid`.
            return Some(if flexible_bounds(result).is_some() {
                result
            } else {
                add_flag(result, attr_flags::ENHANCED_NULLABILITY)
            });
        }
        match t.kind() {
            TypeKind::Intersection { .. } => None,
            _ => self.enhance_inflexible(t, TypeComponentPosition::Inflexible, index, None, false),
        }
    }

    /// `ConeRigidType.enhanceInflexibleType`.
    fn enhance_inflexible(
        &self,
        t: TypeId,
        position: TypeComponentPosition,
        index: usize,
        precomputed: Option<&Args>,
        is_from_definitely_not_null_type: bool,
    ) -> Option<TypeId> {
        if let TypeKind::DefinitelyNotNull { original } = t.kind() {
            return self.enhance_inflexible(*original, position, index, precomputed, true);
        }
        let should_enhance = position.should_enhance();
        let is_lookup_tag_based = matches!(t.kind(), TypeKind::Class { .. } | TypeKind::TypeParameter { .. });
        if (!should_enhance && t.type_arguments().is_empty()) || !is_lookup_tag_based {
            return None;
        }
        let q = self.qualifiers.get(index);
        // Warning-level qualifiers only apply to the type kept for warnings; the actual type
        // keeps its head and gets its arguments enhanced (`this.withArguments(enhanced...)`).
        let apply_nullability = !q.is_nullability_qualifier_for_warning || self.for_warnings;
        let apply_mutability = !q.is_mutability_qualifier_for_warning || self.for_warnings;
        let tag = class_of(t);
        let enhanced_tag = if apply_mutability {
            enhance_mutability(tag, q.mutability, position)
        } else {
            tag
        };
        let nullability_from_qualifiers = if should_enhance && apply_nullability { q.nullability } else { None };
        let definitely_not_null = apply_nullability && q.definitely_not_null;
        self.enhance_lookup_tag_based(
            t,
            index,
            is_from_definitely_not_null_type,
            definitely_not_null,
            nullability_from_qualifiers,
            enhanced_tag,
            precomputed,
        )
    }

    /// `ConeLookupTagBasedType.enhanceInflexibleType`.
    #[allow(clippy::too_many_arguments)]
    fn enhance_lookup_tag_based(
        &self,
        t: TypeId,
        index: usize,
        is_from_definitely_not_null_type: bool,
        is_definitely_not_null: bool,
        nullability_from_qualifiers: Option<NullabilityQualifier>,
        enhanced_tag: Option<ClassId>,
        precomputed: Option<&Args>,
    ) -> Option<TypeId> {
        let is_marked_nullable = t.is_marked_nullable();
        let enhanced_is_nullable = match nullability_from_qualifiers {
            Some(NullabilityQualifier::Nullable) => true,
            Some(NullabilityQualifier::NotNull) => false,
            _ => is_marked_nullable,
        };
        let args = t.type_arguments();
        let merged: Args = match precomputed {
            Some(p) => p.clone(),
            None => {
                let mut global = index + 1;
                let mut out = Args::new();
                for (local, arg) in args.iter().enumerate() {
                    let current = global;
                    global += self.sizes[current];
                    if arg.type_or_none().is_none() && self.qualifiers.get(current).nullability == Some(NullabilityQualifier::ForceFlexibility) {
                        if let Some(class) = class_of(t) {
                            let params = self.env.class_type_parameters(class);
                            if !params.is_empty() {
                                out.push(self.forced_flexible_out_projection_instead_of_star(params, local));
                                continue;
                            }
                        }
                    }
                    let enhanced = arg.type_or_none().and_then(|a| self.enhance_cone(a, current)).map(|e| match arg {
                        Projection::In(_) => Projection::In(e),
                        Projection::Out(_) => Projection::Out(e),
                        Projection::Star => Projection::Star,
                        Projection::Invariant(_) | Projection::Conflicting(_) => Projection::Invariant(e),
                    });
                    out.push(enhanced.unwrap_or(*arg));
                }
                out
            }
        };
        let should_add_attribute = nullability_from_qualifiers == Some(NullabilityQualifier::NotNull) && !has_enhanced_nullability(t);
        if enhanced_tag == class_of(t) && enhanced_is_nullable == is_marked_nullable && !should_add_attribute && merged[..] == args[..] {
            return None;
        }
        let attrs: Attrs = if should_add_attribute {
            let mut a = t.attrs().clone();
            a.flags |= attr_flags::ENHANCED_NULLABILITY;
            a
        } else {
            t.attrs().clone()
        };
        let enhanced_type = match (t.kind(), enhanced_tag) {
            (TypeKind::Class { .. }, Some(c)) => TypeId::class_with_attrs(c, merged, enhanced_is_nullable, attrs),
            (TypeKind::TypeParameter { param, .. }, _) => TypeId::type_parameter(*param, enhanced_is_nullable).with_attrs(attrs),
            _ => unreachable!("lookup-tag based type"),
        };
        if is_definitely_not_null || (is_from_definitely_not_null_type && nullability_from_qualifiers.is_none()) {
            Some(self.ctx().create_definitely_not_null(enhanced_type, false).unwrap_or(enhanced_type))
        } else {
            Some(enhanced_type)
        }
    }

    /// `createForcedFlexibleOutProjectionInsteadOfStar`.
    fn forced_flexible_out_projection_instead_of_star(&self, params: &[ktrs_sema::types::TypeParamId], arg_index: usize) -> Projection {
        let ctx = self.ctx();
        let Some(p) = params.get(arg_index) else { return Projection::Star };
        let bounds = ctx.get_upper_bounds(*p);
        let refers_to_params = bounds.iter().any(|b| {
            ktrs_sema::typesystem::type_utils::contains(
                *b,
                &mut |x| matches!(x.kind(), TypeKind::TypeParameter { param, .. } if params.contains(param)),
            )
        });
        let st = standard_types();
        if refers_to_params || bounds.is_empty() {
            return Projection::Out(new_flexible(st.any, st.nullable_any));
        }
        let first = bounds[0];
        Projection::Out(new_flexible(
            ctx.with_nullability(first.lower_bound_if_flexible(), false),
            ctx.with_nullability(first.upper_bound_if_flexible(), true),
        ))
    }
}

fn class_of(t: TypeId) -> Option<ClassId> {
    match t.kind() {
        TypeKind::Class { class, .. } => Some(*class),
        _ => None,
    }
}

fn add_flag(t: TypeId, flag: u16) -> TypeId {
    let mut a = attributes(t).into_owned();
    a.flags |= flag;
    ktrs_sema::typesystem::type_utils::with_attributes(t, a)
}

/// `enhanceMutability` (type parameters have no tag to change: `None`).
fn enhance_mutability(tag: Option<ClassId>, mutability: Option<MutabilityQualifier>, position: TypeComponentPosition) -> Option<ClassId> {
    let tag = tag?;
    if !position.should_enhance() {
        return Some(tag);
    }
    let map = java_to_kotlin_class_map();
    let replaced = match mutability {
        Some(MutabilityQualifier::ReadOnly) if position == TypeComponentPosition::FlexibleLower => map.mutable_to_read_only(tag),
        Some(MutabilityQualifier::Mutable) if position == TypeComponentPosition::FlexibleUpper => map.read_only_to_mutable(tag),
        _ => None,
    };
    Some(replaced.unwrap_or(tag))
}
