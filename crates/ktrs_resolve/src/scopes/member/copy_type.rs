//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/
//! CallableCopyTypeCalculator.kt, the deferred return types of FirClassSubstitutionScope.kt
//! (`DeferredReturnTypeOfSubstitution`) and FirTypeIntersectionScopeContext.kt
//! (`DeferredReturnTypeOfIntersection`, `intersectReturnTypes`), and
//! `ReturnTypeCalculatorForFullBodyResolve.Status` from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! A callable copy whose base has an implicit (not yet computed) return type is created with an
//! unset `return_type` and a [`DeferredReturnType`] (upstream: `FirImplicitTypeRef` plus the
//! `deferredCallableCopyReturnType` attribute). The first calculation sets `return_type` (and
//! the accessor types of properties); concurrent calculations compute the same type and the
//! first publication wins.

use smallvec::SmallVec;

use ktrs_sema::symbols::{CallableSymbol, Signature, ValueParam};
use ktrs_sema::types::{ErrorKind, TypeId};

use super::fake_override::copy_extras;
use super::override_checker::build_substitutor_for_overrides_check;
use super::subst::ScopeSubstitutor;
use super::{type_context, ScopeEnv};

/// `DeferredCallableCopyReturnType`.
#[derive(Clone, Debug)]
pub enum DeferredReturnType {
    /// `DeferredReturnTypeOfSubstitution(substitutor, baseSymbol)`.
    Substitution { substitutor: ScopeSubstitutor, base: CallableSymbol },
    /// `DeferredReturnTypeOfIntersection(mostSpecific)`.
    Intersection { most_specific: Box<[CallableSymbol]> },
}

impl DeferredReturnType {
    /// `computeReturnType(calc)`.
    fn compute(&self, env: &dyn ScopeEnv, calc: CallableCopyTypeCalculator) -> Option<TypeId> {
        match self {
            DeferredReturnType::Substitution { substitutor, base } => {
                let base_return_type = calc.compute_return_type(env, *base)?;
                Some(substitutor.substitute_or_self(type_context(env), base_return_type))
            }
            DeferredReturnType::Intersection { most_specific } => intersect_return_types(env, most_specific, |s| calc.compute_return_type(env, s)),
        }
    }
}

/// `intersectReturnTypes(overrides, session, getReturnType)`: remaps type parameters to the
/// first declaration's and intersects:
/// `(fun <A, B> foo(): B) & (fun <C, D> foo(): D?) -> (fun <A, B> foo(): B & B?)`.
pub fn intersect_return_types(env: &dyn ScopeEnv, overrides: &[CallableSymbol], mut get_return_type: impl FnMut(CallableSymbol) -> Option<TypeId>) -> Option<TypeId> {
    let key = *overrides.first()?;
    let ctx = type_context(env);
    let mut substituted: SmallVec<[TypeId; 4]> = SmallVec::new();
    for &it in overrides {
        let Some(return_type) = get_return_type(it) else { continue };
        if it == key {
            substituted.push(return_type);
            continue;
        }
        let Some(substitutor) = build_substitutor_for_overrides_check(it, key) else { continue };
        substituted.push(substitutor.substitute_or_self(ctx, return_type));
    }
    if substituted.is_empty() {
        None
    } else {
        Some(ctx.intersect_types(&substituted))
    }
}

/// `CallableCopyTypeCalculator`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CallableCopyTypeCalculator {
    /// Returns the return type as is (`None` while implicit).
    DoNothing,
    /// Runs deferred computations and forces implicit type resolution of overridden
    /// declarations.
    CalculateDeferredForceLazyResolution,
    /// Runs deferred computations but never forces implicit type resolution (safe during
    /// STATUS).
    CalculateDeferredWhenPossible,
}

impl CallableCopyTypeCalculator {
    /// `computeReturnTypeOrNull(declaration)`.
    pub fn compute_return_type(self, env: &dyn ScopeEnv, symbol: CallableSymbol) -> Option<TypeId> {
        let data = symbol.data();
        if let Some(t) = data.return_type.get() {
            return Some(*t);
        }
        match self {
            CallableCopyTypeCalculator::DoNothing => None,
            CallableCopyTypeCalculator::CalculateDeferredForceLazyResolution | CallableCopyTypeCalculator::CalculateDeferredWhenPossible => {
                let Some(deferred) = copy_extras(symbol).and_then(|e| e.deferred_return_type.as_ref()) else {
                    return match self {
                        CallableCopyTypeCalculator::CalculateDeferredForceLazyResolution => env.resolve_implicit_return_type(symbol),
                        _ => None,
                    };
                };
                let return_type = deferred.compute(env, self)?;
                Some(publish_return_type(symbol, return_type))
            }
        }
    }
}

/// Sets the computed return type of a copy and of its accessors (`replaceReturnTypeRef` of the
/// property, getter and setter parameter). Returns the published type: another thread may
/// have computed (the same) type first.
fn publish_return_type(symbol: CallableSymbol, return_type: TypeId) -> TypeId {
    let data = symbol.data();
    let published = *data.return_type.get_or_init(|| return_type);
    if let Some(accessors) = data.accessors.get() {
        if let Some(getter) = accessors.getter {
            getter.data().return_type.get_or_init(|| published);
        }
        if let Some(setter) = accessors.setter {
            init_setter_signature(setter, published);
        }
    }
    published
}

/// The setter of a property copy gets its signature (`value: T`) once the property type is
/// known.
pub(crate) fn init_setter_signature(setter: CallableSymbol, property_type: TypeId) {
    let data = setter.data();
    data.signature.get_or_init(|| {
        let original = data.original.and_then(|o| o.data().signature.get());
        let name = original.and_then(|s| s.value_parameters.first().map(|p| p.name)).unwrap_or(ktrs_sema::name::known::VALUE);
        Signature {
            receiver: None,
            context_parameters: SmallVec::new(),
            value_parameters: smallvec::smallvec![ValueParam {
                name,
                ty: property_type,
                vararg_element: None,
                has_default: false,
                is_crossinline: false,
                is_noinline: false,
                symbol: None,
            }],
        }
    });
}

/// `canHaveDeferredReturnTypeCalculation`.
pub fn can_have_deferred_return_type_calculation(symbol: CallableSymbol) -> bool {
    super::is_from_supertypes(symbol) || super::is_delegated(symbol)
}

/// `ReturnTypeCalculatorForFullBodyResolve.Status.tryCalculateReturnTypeOrNull`: the resolved
/// return type, a deferred copy type when computable, or an error type for implicit types
/// (never forces implicit type resolution).
pub fn try_calculate_return_type_for_status(env: &dyn ScopeEnv, symbol: CallableSymbol) -> Option<TypeId> {
    if let Some(t) = symbol.data().return_type.get() {
        return Some(*t);
    }
    if can_have_deferred_return_type_calculation(symbol) {
        return CallableCopyTypeCalculator::CalculateDeferredWhenPossible.compute_return_type(env, symbol);
    }
    Some(TypeId::error(ErrorKind::RecursionInImplicitTypes))
}
