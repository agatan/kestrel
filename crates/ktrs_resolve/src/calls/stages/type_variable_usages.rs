//! `CollectTypeVariableUsagesInfo`: a port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/
//! resolve/calls/stages/CollectTypeVariableUsagesInfo.kt from the Kotlin project (Copyright
//! 2010-2024 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Marks the fresh type variables of a candidate that occur in invariant or contravariant
//! positions of its result (`recordInfoAboutTypeVariableUsagesAsInvariantOrContravariantParameter`).
//! `simplifyLowerConstraint` reads the mark: `Foo <: T?` gives `Foo!! <: T` for an unmarked `T`,
//! but `Foo <: T` (with a fork, 2.1+) for a marked one, so `Bar(t)` with `class Bar<T>(t: T?)`
//! and `t: T` is a `Bar<T>`, not a `Bar<T & Any>`.

use std::sync::atomic::Ordering;

use ktrs_sema::symbols::CallableKind;
use ktrs_sema::typesystem::context::TypeConstructor;
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId, TypeVarId, TypeVarKind, Variance};

use crate::inference::model::constraint::ConstraintKind;
use crate::inference::model::system::NewConstraintSystemImpl;

use super::super::candidate::{Candidate, CandidateSymbol, StageResult};
use super::super::ResolutionHost;
use super::candidate_type_parameters;

/// `CollectTypeVariableUsagesInfo.check(candidate)`.
pub(super) fn collect_type_variable_usages_info(host: &mut dyn ResolutionHost, candidate: &Candidate) -> StageResult {
    let CandidateSymbol::Callable(symbol) = candidate.symbol() else { return Ok(()) };
    let fresh: Vec<TypeVarId> = candidate.fresh_variables().clone();
    if fresh.is_empty() {
        return Ok(());
    }
    if symbol.kind() == CallableKind::Constructor {
        // `isContainedInInvariantOrContravariantPositionsAmongTypeParameters`: the constructor's
        // type parameters are those of the constructed class (or type alias).
        let type_parameters = candidate_type_parameters(host, candidate);
        for v in fresh {
            let Some(p) = type_parameter_based(v) else { continue };
            if type_parameters.iter().any(|tp| tp.variance() != Variance::Out && *tp == p) {
                record(v);
            }
        }
    } else {
        let return_type = host.return_type(symbol);
        let view = View { host: &*host, system: &candidate.system_ref() };
        let marked: Vec<TypeVarId> = fresh
            .into_iter()
            .filter(|v| type_parameter_based(*v).is_some() && view.is_contained_in_invariant_or_contravariant_positions_with_dependencies(*v, return_type))
            .collect();
        drop(view);
        for v in marked {
            record(v);
        }
    }
    Ok(())
}

/// `recordInfoAboutTypeVariableUsagesAsInvariantOrContravariantParameter()`.
fn record(v: TypeVarId) {
    v.data().contained_in_invariant_or_contravariant_positions.store(true, Ordering::Relaxed);
}

/// The type parameter of a `ConeTypeParameterBasedTypeVariable`.
fn type_parameter_based(v: TypeVarId) -> Option<TypeParamId> {
    match v.data().kind {
        TypeVarKind::TypeParameterBased => v.data().original_type_parameter,
        _ => None,
    }
}

struct View<'a> {
    host: &'a dyn ResolutionHost,
    system: &'a NewConstraintSystemImpl<'static>,
}

impl View<'_> {
    /// `NewConstraintSystemImpl.isContainedInInvariantOrContravariantPositions(session,
    /// variableTypeConstructor, baseType, wasOutVariance)`.
    fn is_contained_in_invariant_or_contravariant_positions(&self, variable: TypeVarId, base_type: TypeId, was_out_variance: bool) -> bool {
        let TypeKind::Class { class, args, .. } = base_type.kind() else { return false };
        let Some(dependent_type_parameter) = self.type_parameter_by_variable(variable) else { return false };
        let session = self.host.session();
        let Some(declaration) = session.resolver.class_like(session.session, *class) else { return false };
        let declared_type_parameters = &declaration.data().type_parameters;
        if declared_type_parameters.len() < args.len() {
            return false;
        }
        let ctx = session.ctx;
        for (index, argument) in args.iter().enumerate() {
            let Some(argument_type) = argument.type_or_none() else { continue };
            if argument_type.is_marked_nullable() {
                continue;
            }
            let current_effective_variance = declared_type_parameters[index].variance() == Variance::Out || matches!(argument, Projection::Out(_));
            let effective_variance_from_top_level = was_out_variance && current_effective_variance;
            let argument_type_constructor = ctx.type_constructor(argument_type);
            if (argument_type_constructor == TypeConstructor::TypeParameter(dependent_type_parameter) || argument_type_constructor == TypeConstructor::TypeVariable(variable))
                && !effective_variance_from_top_level
            {
                return true;
            }
            if self.is_contained_in_invariant_or_contravariant_positions(variable, argument_type, effective_variance_from_top_level) {
                return true;
            }
        }
        false
    }

    /// `isContainedInInvariantOrContravariantPositionsWithDependencies(session, variable, candidateSymbol)`.
    fn is_contained_in_invariant_or_contravariant_positions_with_dependencies(&self, variable: TypeVarId, return_type: TypeId) -> bool {
        if self.is_contained_in_invariant_or_contravariant_positions(variable, return_type, true) {
            return true;
        }
        if self.depending_on_type_parameter(variable).into_iter().any(|v| self.is_contained_in_invariant_or_contravariant_positions(v, return_type, true)) {
            return true;
        }
        let dependent_type_parameters = self.dependent_type_parameters(variable, &[]);
        if dependent_type_parameters.iter().any(|(v, _)| self.is_contained_in_invariant_or_contravariant_positions(*v, return_type, true)) {
            return true;
        }
        if !self.is_contained_in_invariant_or_contravariant_positions_among_upper_bound(variable, &dependent_type_parameters) {
            return false;
        }
        let ctx = self.host.session().ctx;
        dependent_type_parameters.iter().any(|(v, _)| {
            let Some(p) = self.type_parameter_by_variable(*v) else { return false };
            tu::contains(return_type, &mut |t| ctx.type_constructor(t) == TypeConstructor::TypeParameter(p) && !ctx.is_marked_nullable(t))
        })
    }

    /// `getDependentTypeParameters(variable, dependentTypeParametersSeen)`: the not fixed
    /// variables with a declared upper bound on `variable`, with the bound that mentions it.
    fn dependent_type_parameters(&self, variable: TypeVarId, seen: &[(TypeVarId, Option<TypeId>)]) -> Vec<(TypeVarId, Option<TypeId>)> {
        let ctx = self.host.session().ctx;
        let mut dependent = Vec::new();
        for (type_constructor, constraints) in self.system.not_fixed_type_variables() {
            let upper_bounds: Vec<TypeId> = constraints
                .constraints_snapshot()
                .iter()
                .filter(|c| c.position.initial_constraint.position.is_declared_upper_bound() && c.kind == ConstraintKind::Upper)
                .map(|c| c.type_)
                .collect();
            for bound in &upper_bounds {
                let entry = if ctx.type_constructor(*bound) != TypeConstructor::TypeVariable(variable) {
                    let suitable_upper_bound =
                        upper_bounds.iter().copied().find(|u| tu::contains(*u, &mut |t| ctx.type_constructor(t) == TypeConstructor::TypeVariable(variable)));
                    suitable_upper_bound.map(|u| (*type_constructor, Some(u)))
                } else {
                    Some((*type_constructor, None))
                };
                if let Some(entry) = entry {
                    if !seen.contains(&entry) && entry.0 != variable {
                        dependent.push(entry);
                    }
                }
            }
        }
        let mut result = dependent.clone();
        for (type_constructor, _) in &dependent {
            if *type_constructor != variable {
                let mut seen_now = dependent.clone();
                seen_now.extend_from_slice(seen);
                result.extend(self.dependent_type_parameters(*type_constructor, &seen_now));
            }
        }
        result
    }

    /// `isContainedInInvariantOrContravariantPositionsAmongUpperBound(session, checkingType,
    /// dependentTypeParameters)`.
    fn is_contained_in_invariant_or_contravariant_positions_among_upper_bound(&self, checking_type: TypeVarId, dependent_type_parameters: &[(TypeVarId, Option<TypeId>)]) -> bool {
        let mut current = checking_type;
        dependent_type_parameters.iter().any(|(type_constructor, upper_bound)| {
            let is_contained_or_no_upper_bound = match upper_bound {
                None => true,
                Some(u) => self.is_contained_in_invariant_or_contravariant_positions(current, *u, true),
            };
            current = *type_constructor;
            is_contained_or_no_upper_bound
        })
    }

    /// `getTypeParameterByVariable(typeConstructor)`.
    fn type_parameter_by_variable(&self, variable: TypeVarId) -> Option<TypeParamId> {
        if !self.system.all_type_variables().contains(&variable) {
            return None;
        }
        type_parameter_based(variable)
    }

    /// `getDependingOnTypeParameter(variable)`: the variables `variable` has a declared upper
    /// bound on.
    fn depending_on_type_parameter(&self, variable: TypeVarId) -> Vec<TypeVarId> {
        let ctx = self.host.session().ctx;
        let Some(constraints) = self.system.not_fixed_type_variables().get(&variable) else { return Vec::new() };
        constraints
            .constraints_snapshot()
            .iter()
            .filter(|c| c.position.initial_constraint.position.is_declared_upper_bound() && c.kind == ConstraintKind::Upper)
            .filter_map(|c| match ctx.type_constructor(c.type_) {
                TypeConstructor::TypeVariable(v) => Some(v),
                _ => None,
            })
            .collect()
    }
}
