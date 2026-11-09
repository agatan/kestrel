//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/substitution/
//! ConeRawScopeSubstitutor.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! The member scope of a raw type (`A` for a Java `class A<T>`) erases every type of its members:
//! type parameters to their erased upper bounds and generic class types to raw types
//! (`List<Map<String, T>>` becomes `(Mutable)List<Any?>..List<*>?`).

use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::typesystem::substitution::{AbstractConeSubstitutor, ConeSubstitutor};
use ktrs_sema::typesystem::type_utils::{is_raw_flexible, new_raw, replace_arguments_with_star_projections, replace_projection_type, with_arguments};
use ktrs_sema::typesystem::TypeContext;
use ktrs_sema::types::{Projection, TypeId, TypeKind};

use super::type_conversion::projections_for_raw_type_with_nullabilities;

/// `ConeRawScopeSubstitutor`.
pub struct ConeRawScopeSubstitutor;

impl AbstractConeSubstitutor for ConeRawScopeSubstitutor {
    fn substitute_type(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        match t.kind() {
            TypeKind::TypeParameter { param, nullable } => {
                let erased = projections_for_raw_type_with_nullabilities(ctx, &[*param], |_| *nullable)[0];
                Some(self.substitute_or_self(ctx, erased))
            }
            TypeKind::Class { .. } if !t.type_arguments().is_empty() => {
                let args = t.type_arguments();
                if t.class_id() == Some(standard_class_ids().array) {
                    let argument = args[0];
                    let erased = match argument.type_or_none() {
                        Some(a) => replace_projection_type(argument, self.substitute_or_self(ctx, a)),
                        None => Projection::Star,
                    };
                    return Some(with_arguments(t, &[erased]));
                }
                let class = ctx.fully_expanded_type(t).class_id()?;
                let params = ctx.env.class_type_parameters(class);
                let erased = projections_for_raw_type_with_nullabilities(ctx, params, |i| args.get(i).and_then(|a| a.type_or_none()).is_some_and(|a| a.is_marked_nullable()));
                let erased: Vec<Projection> = erased.into_iter().map(Projection::Invariant).collect();
                Some(new_raw(with_arguments(t, &erased), replace_arguments_with_star_projections(t)))
            }
            TypeKind::Flexible { lower, upper } => {
                let (lower, upper) = (*lower, *upper);
                let substituted_lower = self.substitute_or_null(ctx, lower);
                let substituted_upper = self.substitute_or_null(ctx, upper);
                if substituted_lower.is_none() && substituted_upper.is_none() {
                    return None;
                }
                let new_lower = substituted_lower.map(|l| l.lower_bound_if_flexible()).unwrap_or(lower);
                let new_upper = substituted_upper.map(|u| u.upper_bound_if_flexible()).unwrap_or(upper);
                if substituted_lower.is_some_and(is_raw_flexible) || substituted_upper.is_some_and(is_raw_flexible) {
                    return Some(new_raw(new_lower, new_upper));
                }
                Some(TypeId::flexible(new_lower, new_upper))
            }
            _ => None,
        }
    }
}

