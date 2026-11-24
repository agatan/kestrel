//! Overload conflict resolution: a port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/
//! resolve/calls/overloads/{ConeCallConflictResolver, ConeCompositeConflictResolver,
//! ConeEquivalentCallConflictResolver, ConeIntegerOperatorConflictResolver,
//! ConeOverloadConflictResolver}.kt, compiler/fir/fir-jvm/.../JvmPlatformOverloadsConflictResolver.kt
//! and compiler/resolution.common/.../resolve/calls/results/FlatSignature.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! Not ported yet: eager lambda analysis (`EagerLambdaAnalysis` is not enabled by stable language
//! versions) and `FirOverloadByLambdaReturnTypeResolver` (`@OverloadResolutionByLambdaReturnType`).
//! `JvmTypeSpecificityComparator` is a port of compiler/resolution.common.jvm/src/org/jetbrains/
//! kotlin/resolve/jvm/JvmTypeSpecificityComparator.kt (same project and license).

use std::rc::Rc;

use smallvec::SmallVec;

use ktrs_sema::hir::Visibility;
use ktrs_sema::name::ClassId;
use ktrs_sema::standard::{standard_class_ids, FunctionTypeKind};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, Origin};
use ktrs_sema::typesystem::substitution::{substitutor_by_map, ConeSubstitutor};
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::LanguageFeature;
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId};

use crate::inference::components::new_type_parameter_based_type_variable;
use crate::inference::model::position::ConstraintPosition;
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::member_scopes::{self, OverriddenKind, ProcessorAction};

use super::call_info::CallSite;
use super::candidate::{Candidate, CandidateRef, CandidateSymbol, OriginScope, ParamRef};
use super::symbol_utils as su;
use super::ResolutionHost;

pub mod by_lambda_return_type;

/// `ConeCompositeConflictResolver(Equivalent, JvmPlatform, IntegerOperator, Overload)`
/// `.chooseMaximallySpecificCandidates(candidates)`.
pub fn choose_maximally_specific_candidates(host: &dyn ResolutionHost, candidates: Vec<CandidateRef>) -> Vec<CandidateRef> {
    if candidates.len() <= 1 {
        return candidates;
    }
    let mut current = filter_out_equivalent_calls(host, candidates);
    if current.len() > 1 {
        current = jvm_platform_overloads(host, current);
    }
    if current.len() > 1 {
        // `ConeIntegerOperatorConflictResolver`
        if let Some(w) = current.iter().find(|c| c.symbol().callable().is_some_and(super::integer_operators::is_wrapped_integer_operator)) {
            current = vec![w.clone()];
        }
    }
    if current.len() > 1 {
        current = overload_choose(host, current);
    }
    current
}

fn contains(set: &[CandidateRef], c: &CandidateRef) -> bool {
    set.iter().any(|x| Rc::ptr_eq(x, c))
}

// ----------------------------------------------------------------------------- equivalent calls

/// `symbol.fir.moduleData.session.kind == FirSession.Kind.Source`.
fn is_from_source(c: &Candidate) -> bool {
    match c.symbol() {
        CandidateSymbol::Callable(s) => is_in_source_module(s),
        _ => false,
    }
}

/// Whether the module data of `s` is a source session's. Copies made by a scope (substitution and
/// intersection overrides, synthetic properties, ...) get the use-site session's module data
/// (`moduleData = session.nullableModuleData ?: baseX.moduleData`, FirFakeOverrideGenerator), and
/// every session of ours is a source session; field copies keep the base field's.
fn is_in_source_module(s: CallableSymbol) -> bool {
    match s.data().origin {
        Origin::Source { .. } | Origin::Local { .. } | Origin::JavaSource { .. } | Origin::Plugin { .. } => true,
        Origin::Synthetic { .. } if s.kind() == CallableKind::Field => s.data().original.is_none_or(is_in_source_module),
        Origin::Synthetic { .. } => true,
        Origin::Library { .. } | Origin::Java { .. } | Origin::BuiltIns => false,
    }
}

/// `ConeEquivalentCallConflictResolver.filterOutEquivalentCalls`.
fn filter_out_equivalent_calls(host: &dyn ResolutionHost, candidates: Vec<CandidateRef>) -> Vec<CandidateRef> {
    let mut from_source_first = candidates;
    from_source_first.sort_by_key(|c| !is_from_source(c));
    let mut result: Vec<CandidateRef> = Vec::new();
    'outer: for me in from_source_first {
        if let Some(ms) = me.symbol().callable().filter(|s| member_scopes::containing_class_lookup_tag(*s).is_none()) {
            let mut i = 0;
            while i < result.len() {
                let other = &result[i];
                if let Some(os) = other.symbol().callable().filter(|s| member_scopes::containing_class_lookup_tag(*s).is_none()) {
                    let equivalent = are_equivalent_top_level_callables(host, ms, os, || mapped_arguments_order_representation(&me) == mapped_arguments_order_representation(other));
                    if equivalent {
                        let other_expect = su::has_flag(os, ktrs_sema::symbols::status_flags::EXPECT);
                        let me_expect = su::has_flag(ms, ktrs_sema::symbols::status_flags::EXPECT);
                        if other_expect && !me_expect {
                            result.remove(i);
                            continue;
                        } else {
                            continue 'outer;
                        }
                    }
                }
                i += 1;
            }
        }
        result.push(me);
    }
    result
}

/// `mappedArgumentsOrderRepresentation`.
fn mapped_arguments_order_representation(c: &Candidate) -> Option<Vec<usize>> {
    let s = c.symbol().callable()?;
    if !matches!(s.kind(), CallableKind::Function | CallableKind::Constructor) {
        return None;
    }
    if !c.argument_mapping_initialized() {
        return None;
    }
    let sig = su::signature(s);
    let n = sig.value_parameters.len();
    let mapping = c.argument_mapping();
    let mut result = vec![n; mapping.len() + 1];
    for (i, (_, p)) in mapping.iter().enumerate() {
        result[i + 1] = match p {
            ParamRef::Value(v) => *v as usize,
            ParamRef::Context(v) => n + *v as usize,
        };
    }
    Some(result)
}

/// `areEquivalentTopLevelCallables`.
fn are_equivalent_top_level_callables(host: &dyn ResolutionHost, first: CallableSymbol, second: CallableSymbol, argument_mapping_is_equal: impl FnOnce() -> bool) -> bool {
    if first.data().id != second.data().id {
        return false;
    }
    let m1 = member_scopes::ModuleKey::of(first.data().origin);
    let m2 = member_scopes::ModuleKey::of(second.data().origin);
    if m1 == m2 {
        // `areRedeclarationsEquivalent` is false for source modules.
        if matches!(m1, member_scopes::ModuleKey::Session(_)) {
            return false;
        }
    }
    let is_var = |s: CallableSymbol| !matches!(s.kind(), CallableKind::Function | CallableKind::Constructor);
    if is_var(first) != is_var(second) {
        return false;
    }
    if !argument_mapping_is_equal() {
        return false;
    }
    let checker = &host.session().scope_session.override_checker;
    match (first.kind(), second.kind()) {
        (CallableKind::Property, CallableKind::Property) => checker.is_overridden_property_full(first, second, true) && checker.is_overridden_property_full(second, first, true),
        (CallableKind::Function, CallableKind::Function) => checker.is_overridden_function_full(first, second, true) && checker.is_overridden_function_full(second, first, true),
        _ => false,
    }
}

// ----------------------------------------------------------------------------- JVM

/// `JvmPlatformOverloadsConflictResolver`: Java fields vs Kotlin properties of the same name.
fn jvm_platform_overloads(host: &dyn ResolutionHost, candidates: Vec<CandidateRef>) -> Vec<CandidateRef> {
    let strictly_derived_from = |this: ClassId, other: ClassId| -> bool {
        if this == other {
            return false;
        }
        let ctx = host.session().ctx;
        let a = TypeId::class(this, smallvec::smallvec![], false);
        let b = TypeId::class(other, smallvec::smallvec![], false);
        ktrs_sema::typesystem::checker::AbstractTypeChecker::is_subtype_of_class(ctx, ctx.type_constructor(a), ctx.type_constructor(b))
    };
    let mut result = Vec::new();
    for me in &candidates {
        let keep = match me.symbol().callable() {
            Some(p) if p.kind() == CallableKind::Property => {
                let Some(pc) = member_scopes::containing_class_lookup_tag(member_scopes::unwrap_substitution_overrides(p)) else {
                    result.push(me.clone());
                    continue;
                };
                !candidates.iter().any(|o| match o.symbol().callable() {
                    Some(f) if f.kind() == CallableKind::Field => {
                        member_scopes::containing_class_lookup_tag(member_scopes::unwrap_fake_overrides(f)).is_some_and(|fc| !strictly_derived_from(pc, fc))
                    }
                    _ => false,
                })
            }
            Some(f) if f.kind() == CallableKind::Field => {
                let Some(fc) = member_scopes::containing_class_lookup_tag(member_scopes::unwrap_fake_overrides(f)) else {
                    result.push(me.clone());
                    continue;
                };
                !candidates.iter().any(|o| match o.symbol().callable() {
                    Some(p) if p.kind() == CallableKind::Property => {
                        member_scopes::containing_class_lookup_tag(member_scopes::unwrap_substitution_overrides(p)).is_some_and(|pc| strictly_derived_from(pc, fc))
                    }
                    _ => false,
                })
            }
            _ => true,
        };
        if keep {
            result.push(me.clone());
        }
    }
    result
}

// ----------------------------------------------------------------------------- overloads

#[derive(Clone, Copy, Debug)]
struct DiscriminationFlags {
    low_priority_sams: bool,
    adaptations_in_postponed_atoms: bool,
    generics: bool,
    sams: bool,
    suspend_conversions: bool,
    by_unwrapped_smart_cast_origin: bool,
    unit_coercion_in_lambdas: bool,
}

/// `ConeOverloadConflictResolver.chooseMaximallySpecificCandidates(candidates)`.
fn overload_choose(host: &dyn ResolutionHost, candidates: Vec<CandidateRef>) -> Vec<CandidateRef> {
    let discriminate_generics = !matches!(candidates[0].call_info.call_site, CallSite::CallableReference { .. });
    choose_with_generics(host, candidates, discriminate_generics)
}

fn choose_with_generics(host: &dyn ResolutionHost, candidates: Vec<CandidateRef>, discriminate_generics: bool) -> Vec<CandidateRef> {
    if candidates.len() == 1 {
        return candidates;
    }
    let first = &candidates[0];
    let fixed = if first.is_successful() && first.call_info.candidate_for_common_invoke_receiver.is_some() {
        choose_candidates_with_most_specific_invoke_receiver(host, candidates)
    } else {
        candidates
    };
    let filtered = filter_overrides(fixed);
    let no_compatibility_mode = host.session().supports(LanguageFeature::DisableCompatibilityModeForNewInference);
    let flags = DiscriminationFlags {
        low_priority_sams: no_compatibility_mode,
        adaptations_in_postponed_atoms: no_compatibility_mode,
        generics: discriminate_generics,
        sams: true,
        suspend_conversions: true,
        by_unwrapped_smart_cast_origin: true,
        unit_coercion_in_lambdas: host.session().supports(LanguageFeature::EagerLambdaAnalysis),
    };
    choose_by_flags(host, filtered, flags)
}

fn choose_candidates_with_most_specific_invoke_receiver(host: &dyn ResolutionHost, candidates: Vec<CandidateRef>) -> Vec<CandidateRef> {
    let mut receivers: Vec<CandidateRef> = Vec::new();
    for c in &candidates {
        let r = c.call_info.candidate_for_common_invoke_receiver.clone().unwrap_or_else(|| panic!("If one candidate within a group is property+invoke, other should be the same, but {c:?} found"));
        if !contains(&receivers, &r) {
            receivers.push(r);
        }
    }
    let best = choose_with_generics(host, receivers, false);
    let [best] = best.as_slice() else { return candidates };
    candidates.into_iter().filter(|c| c.call_info.candidate_for_common_invoke_receiver.as_ref().is_some_and(|r| Rc::ptr_eq(r, best))).collect()
}

/// `filterOverrides`.
fn filter_overrides(candidates: Vec<CandidateRef>) -> Vec<CandidateRef> {
    if candidates.len() <= 1 {
        return candidates;
    }
    let mut result: Vec<CandidateRef> = Vec::new();
    'outer: for me in candidates {
        let mut i = 0;
        while i < result.len() {
            if overrides(&me, &result[i]) {
                result.remove(i);
                continue;
            } else if overrides(&result[i], &me) {
                continue 'outer;
            }
            i += 1;
        }
        result.push(me);
    }
    assert!(!result.is_empty(), "All candidates filtered out");
    result
}

/// `Candidate.overrides(other)`.
fn overrides(me: &Candidate, other: &Candidate) -> bool {
    let (Some(s), Some(o)) = (me.symbol().callable(), other.symbol().callable()) else { return false };
    let other_original = member_scopes::unwrap_substitution_overrides(o);
    if member_scopes::unwrap_substitution_overrides(s) == other_original {
        return true;
    }
    let Some(OriginScope::Type(scope)) = me.origin_scope else { return false };
    let kind = match s.kind() {
        CallableKind::Function => OverriddenKind::Function,
        CallableKind::Property => OverriddenKind::Property,
        _ => return false,
    };
    let mut found = false;
    member_scopes::process_all_overridden(scope, kind, s, &mut |x| {
        if member_scopes::unwrap_substitution_overrides(x) == other_original {
            found = true;
            ProcessorAction::Stop
        } else {
            ProcessorAction::Next
        }
    });
    found
}

fn filter_by_flag(host: &dyn ResolutionHost, candidates: &[CandidateRef], filter: impl Fn(&Candidate) -> bool, new_flags: DiscriminationFlags) -> Option<Vec<CandidateRef>> {
    let filtered: Vec<CandidateRef> = candidates.iter().filter(|c| filter(c)).cloned().collect();
    match filtered.len() {
        1 => Some(filtered),
        n if n == 0 || n == candidates.len() => None,
        _ => Some(choose_by_flags(host, filtered, new_flags)),
    }
}

fn uses_sam_conversion_or_sam_constructor(c: &Candidate) -> bool {
    c.uses_sam_conversion() || matches!(c.symbol().callable().map(|s| s.data().origin), Some(Origin::Synthetic { kind: ktrs_sema::symbols::SyntheticKind::SamConstructor, .. }))
}

fn choose_by_flags(host: &dyn ResolutionHost, candidates: Vec<CandidateRef>, flags: DiscriminationFlags) -> Vec<CandidateRef> {
    if flags.low_priority_sams {
        let f = DiscriminationFlags { low_priority_sams: false, ..flags };
        if let Some(r) = filter_by_flag(host, &candidates, |c| !super::stages::argument_checking::should_have_low_priority_due_to_sam(host, c), f) {
            return r;
        }
    }
    if flags.adaptations_in_postponed_atoms {
        let f = DiscriminationFlags { adaptations_in_postponed_atoms: false, ..flags };
        if let Some(r) = filter_by_flag(host, &candidates, |c| !has_postponed_atom_with_adaptation(c), f) {
            return r;
        }
    }
    if flags.unit_coercion_in_lambdas {
        let f = DiscriminationFlags { unit_coercion_in_lambdas: false, ..flags };
        if let Some(r) = filter_by_flag(host, &candidates, |c| !c.uses_coercion_to_unit_in_lambda.get(), f) {
            return r;
        }
    }
    if let Some(c) = find_maximally_specific_call(host, &candidates, false, false) {
        return vec![c];
    }
    if flags.generics {
        if let Some(c) = find_maximally_specific_call(host, &candidates, true, false) {
            return vec![c];
        }
    }
    if flags.sams {
        let f = DiscriminationFlags { sams: false, ..flags };
        if let Some(r) = filter_by_flag(host, &candidates, |c| !uses_sam_conversion_or_sam_constructor(c), f) {
            return r;
        }
    }
    if flags.suspend_conversions {
        let f = DiscriminationFlags { suspend_conversions: false, ..flags };
        if let Some(r) = filter_by_flag(host, &candidates, |c| !c.uses_function_kind_conversion(), f) {
            return r;
        }
    }
    if flags.by_unwrapped_smart_cast_origin {
        let f = DiscriminationFlags { by_unwrapped_smart_cast_origin: false, ..flags };
        if let Some(r) = filter_by_flag(host, &candidates, |c| !c.is_from_original_type_in_presence_of_smart_cast, f) {
            return r;
        }
    }
    if candidates.iter().any(|c| uses_sam_conversion_or_sam_constructor(c)) {
        if let Some(c) = find_maximally_specific_call(host, &candidates, false, true) {
            return vec![c];
        }
    }
    candidates
}

fn has_postponed_atom_with_adaptation(c: &Candidate) -> bool {
    c.postponed_atoms.borrow().iter().any(|a| {
        a.as_callable_reference().is_some_and(|r| {
            // `FirNamedReferenceWithCandidate`, a `FirErrorReferenceWithCandidate` included.
            matches!(&*r.resulting_reference.borrow(), Some(super::call_resolver::NamedReference::WithCandidate(rc) | super::call_resolver::NamedReference::Error { candidate: rc, .. }) if rc.callable_reference_adaptation.borrow().is_some())
        })
    })
}

/// `FlatSignature<Candidate>`.
struct FlatSignature {
    origin: CandidateRef,
    type_parameters: &'static [TypeParamId],
    has_extension_receiver: bool,
    has_varargs: bool,
    num_defaults: usize,
    is_expect: bool,
    /// (`resultType`, `originalTypeIfWasConverted`).
    value_parameter_types: Vec<(Option<TypeId>, Option<TypeId>)>,
}

impl FlatSignature {
    fn is_generic(&self) -> bool {
        !self.type_parameters.is_empty()
    }
}

fn find_maximally_specific_call(host: &dyn ResolutionHost, candidates: &[CandidateRef], discriminate_generics: bool, use_original_sam_types: bool) -> Option<CandidateRef> {
    if candidates.len() <= 1 {
        return candidates.first().cloned();
    }
    let signatures: Vec<FlatSignature> = candidates.iter().map(|c| create_flat_signature(host, c)).collect();
    let best: Vec<&FlatSignature> = signatures
        .iter()
        .enumerate()
        .filter(|(i, s)| signatures.iter().enumerate().all(|(j, o)| *i == j || compare_calls_by_used_arguments(host, s, o, discriminate_generics, use_original_sam_types)))
        .map(|(_, s)| s)
        .collect();
    exact_max_with(&best).map(|s| s.origin.clone())
}

fn exact_max_with<'a>(list: &[&'a FlatSignature]) -> Option<&'a FlatSignature> {
    let mut result: Option<&FlatSignature> = None;
    for c in list {
        if result.is_none_or(|r| check_expect_and_equally_or_more_specific_shape(c, r)) {
            result = Some(c);
        }
    }
    let r = result?;
    if list.iter().any(|c| !std::ptr::eq(*c, r) && check_expect_and_equally_or_more_specific_shape(c, r)) {
        return None;
    }
    Some(r)
}

fn check_expect_and_equally_or_more_specific_shape(call1: &FlatSignature, call2: &FlatSignature) -> bool {
    let _ = call1.is_expect;
    if call1.has_varargs && !call2.has_varargs {
        return false;
    }
    if !call1.has_varargs && call2.has_varargs {
        return true;
    }
    call1.num_defaults <= call2.num_defaults
}

fn compare_calls_by_used_arguments(host: &dyn ResolutionHost, call1: &FlatSignature, call2: &FlatSignature, discriminate_generics: bool, use_original_sam_types: bool) -> bool {
    if discriminate_generics {
        let g1 = call1.is_generic();
        let g2 = call2.is_generic();
        if !g1 && g2 {
            return true;
        }
        if g1 {
            return false;
        }
    }
    let mut cs = host.session().inference.create_constraint_system();
    is_signature_equally_or_more_specific(host, &mut cs, call1, call2, use_original_sam_types)
}

/// `SimpleConstraintSystem.isSignatureEquallyOrMoreSpecific` with
/// `SpecificityComparisonWithNumerics` and `JvmTypeSpecificityComparator`.
fn is_signature_equally_or_more_specific(host: &dyn ResolutionHost, cs: &mut NewConstraintSystemImpl<'static>, specific: &FlatSignature, general: &FlatSignature, use_original_sam_types: bool) -> bool {
    if specific.has_extension_receiver != general.has_extension_receiver {
        return false;
    }
    if specific.value_parameter_types.len() != general.value_parameter_types.len() {
        return false;
    }
    let ctx = host.session().ctx;
    // `registerTypeVariables(general.typeParameters)` (`ConeSimpleConstraintSystemImpl`).
    let mut map: SmallVec<[(TypeParamId, TypeId); 4]> = SmallVec::new();
    for p in general.type_parameters {
        let v = new_type_parameter_based_type_variable(*p);
        cs.register_variable(v);
        map.push((*p, TypeId::of(TypeKind::TypeVariable { var: v, nullable: false })));
    }
    let substitutor: Box<dyn ConeSubstitutor> = substitutor_by_map(map.clone(), false);
    for (p, v) in &map {
        for bound in ctx.get_upper_bounds(*p) {
            cs.add_subtype_constraint(*v, substitutor.substitute_or_self(ctx, *bound), ConstraintPosition::SimpleConstraintSystem);
        }
    }
    type Select<'s> = &'s dyn Fn(&(Option<TypeId>, Option<TypeId>)) -> Option<TypeId>;
    let mut check = |select: Select<'_>| -> bool {
        for (s, g) in specific.value_parameter_types.iter().zip(&general.value_parameter_types) {
            let (Some(st), Some(gt)) = (select(s), select(g)) else { continue };
            if is_less_specific(host, cs, general.type_parameters, &*substitutor, st, gt) {
                return false;
            }
        }
        true
    };
    if !check(&|t| t.0) {
        return false;
    }
    if use_original_sam_types && !check(&|t| t.1) {
        return false;
    }
    true
}

/// `FlatSignatureComparisonState.isLessSpecific`.
fn is_less_specific(host: &dyn ResolutionHost, cs: &mut NewConstraintSystemImpl<'static>, type_parameters: &[TypeParamId], substitutor: &dyn ConeSubstitutor, specific: TypeId, general: TypeId) -> bool {
    let ctx = host.session().ctx;
    if is_definitely_less_specific(host, specific, general) {
        return true;
    }
    let depends = !type_parameters.is_empty() && ctx.contains(general, &mut |t| matches!(t.kind(), TypeKind::TypeParameter { param, .. } if type_parameters.contains(param)));
    if !depends {
        // `AbstractTypeChecker.isSubtypeOf(cs.context, specificType, generalType)`: error types
        // and stub types are equal to anything (the stub types are the not fixed variables of a
        // candidate inside a PCLA lambda, `prepareType`).
        let is_subtype = ktrs_sema::typesystem::checker::AbstractTypeChecker::is_subtype_of_ctx(ctx, specific, general, true);
        if !is_subtype && !is_non_subtype_equally_or_more_specific(host, specific, general) {
            return true;
        }
    } else {
        let substituted = substitutor.substitute_or_self(ctx, general);
        let prepared = ktrs_sema::typesystem::checker::AbstractTypeChecker::prepare_type(ctx, specific);
        let captured = ctx.capture_from_expression(prepared).unwrap_or(prepared);
        cs.add_subtype_constraint(captured, substituted, ConstraintPosition::SimpleConstraintSystem);
        if cs.has_contradiction() {
            return true;
        }
    }
    false
}

/// `JvmTypeSpecificityComparator.isDefinitelyLessSpecific`: of the Java overloads `foo(int)` and
/// `foo(Integer)` a call `foo(1)` takes the primitive one; without it the two are equally
/// specific (`Int` and `Int!` are subtypes of each other) and the call is ambiguous.
fn is_definitely_less_specific(host: &dyn ResolutionHost, specific: TypeId, general: TypeId) -> bool {
    let ctx = host.session().ctx;
    // `isDefinitelyLessSpecificForFlexibleSpecific`: `specific` is a flexible primitive (a
    // wrapper in Java) and `general` a not-nullable primitive: `Int!` vs `Int` or `Byte`.
    if specific.is_flexible() && !general.is_flexible() && tu::is_primitive(general) && tu::is_primitive(specific.lower_bound_if_flexible()) {
        return true;
    }
    if !host.session().supports(LanguageFeature::OverloadResolutionSpecificityForEnhancedJvmPrimitiveWrappers) {
        return false;
    }
    // `isDefinitelyLessSpecificForSameEnhancedNotNullable`: `general` is `int` and `specific`
    // the same class not mapped to the primitive (nullable, flexible or `@NotNull Integer`).
    // `isPrimitiveInJava`: a rigid, not nullable primitive type without enhanced nullability.
    let is_primitive_in_java = |t: TypeId| !t.is_flexible() && !ctx.is_nullable_type(t) && !ctx.has_enhanced_nullability(t) && tu::is_primitive(t);
    is_primitive_in_java(general) && ctx.are_equal_type_constructors(ctx.type_constructor(specific), ctx.type_constructor(general)) && !is_primitive_in_java(specific)
}

/// `SpecificityComparisonWithNumerics.isNonSubtypeEquallyOrMoreSpecific`.
fn is_non_subtype_equally_or_more_specific(host: &dyn ResolutionHost, specific: TypeId, general: TypeId) -> bool {
    let Some(s) = tu::class_id(specific.lower_bound_if_flexible()) else { return false };
    let Some(g) = tu::class_id(general.upper_bound_if_flexible()) else { return false };
    let ids = standard_class_ids();
    let is_unsigned = |c: ClassId| ids.is_unsigned_type(c);
    let correct_signed = host.session().supports(LanguageFeature::CorrectSpecificityCheckForSignedAndUnsigned);
    let is_signed_integer = |c: ClassId| if correct_signed { c == ids.int || c == ids.long || c == ids.short || c == ids.byte } else { !is_unsigned(c) };
    if is_signed_integer(s) && is_unsigned(g) {
        return true;
    }
    if s == ids.int {
        return g == ids.long || g == ids.short || g == ids.byte;
    } else if s == ids.short && g == ids.byte {
        return true;
    }
    if s == ids.uint {
        return g == ids.ulong || g == ids.ushort || g == ids.ubyte;
    } else if s == ids.ushort && g == ids.ubyte {
        return true;
    }
    if s == ids.double && g == ids.float {
        return true;
    }
    if host.session().supports(LanguageFeature::DiscriminateSuspendInOverloadResolution)
        && FunctionTypeKind::of_class_id(s) == Some(FunctionTypeKind::Function)
        && FunctionTypeKind::of_class_id(g) == Some(FunctionTypeKind::SuspendFunction)
    {
        return true;
    }
    false
}

fn prepare_type(host: &dyn ResolutionHost, candidate: &Candidate, t: TypeId) -> TypeId {
    let ctx = host.session().ctx;
    let expanded = ctx.fully_expanded_type(t);
    if !candidate.used_outer_cs() {
        return expanded;
    }
    candidate.system_ref().build_not_fixed_variables_to_stub_types_substitutor().substitute_or_self(ctx, expanded)
}

/// `createFlatSignature(call)`.
fn create_flat_signature(host: &dyn ResolutionHost, call: &CandidateRef) -> FlatSignature {
    let empty = |call: &CandidateRef| FlatSignature {
        origin: call.clone(),
        type_parameters: &[],
        has_extension_receiver: false,
        has_varargs: false,
        num_defaults: 0,
        is_expect: false,
        value_parameter_types: Vec::new(),
    };
    match call.symbol() {
        CandidateSymbol::Callable(s) => {
            let sig = su::signature(s);
            let is_function = matches!(s.kind(), CallableKind::Function | CallableKind::Constructor);
            if !is_function && !matches!(s.kind(), CallableKind::Property | CallableKind::Field | CallableKind::EnumEntry | CallableKind::LocalVariable | CallableKind::ValueParameter | CallableKind::SyntheticProperty) {
                return empty(call);
            }
            let type_parameters = super::stages::candidate_type_parameters(host, call);
            FlatSignature {
                origin: call.clone(),
                type_parameters,
                has_extension_receiver: s.kind() != CallableKind::Constructor && sig.receiver.is_some(),
                has_varargs: is_function && sig.value_parameters.iter().any(|p| p.vararg_element.is_some()),
                num_defaults: if is_function { call.num_defaults.get() } else { 0 },
                is_expect: su::has_flag(s, ktrs_sema::symbols::status_flags::EXPECT),
                value_parameter_types: compute_signature_types(host, call, s),
            }
        }
        CandidateSymbol::Class(c) => FlatSignature {
            origin: call.clone(),
            type_parameters: &c.data().type_parameters,
            has_extension_receiver: false,
            has_varargs: false,
            num_defaults: 0,
            is_expect: false,
            value_parameter_types: Vec::new(),
        },
        _ => empty(call),
    }
}

/// `computeSignatureTypes(call, called)`.
fn compute_signature_types(host: &dyn ResolutionHost, call: &Candidate, called: CallableSymbol) -> Vec<(Option<TypeId>, Option<TypeId>)> {
    let mut result = Vec::new();
    let sig = su::signature(called);
    if called.kind() != CallableKind::Constructor {
        if let Some(r) = sig.receiver {
            result.push((Some(prepare_type(host, call, r)), None));
        }
    }
    if let Some(t) = call.resulting_type_for_callable_reference.get() {
        let args = t.type_arguments();
        for a in &args[..args.len().saturating_sub(1)] {
            let ty = a.type_or_none().unwrap_or(tu::standard_types().nullable_any);
            let ty = ktrs_sema::typesystem::substitution::remove_type_variable_types_to_type_parameters(host.session().ctx, prepare_type(host, call, ty));
            result.push((Some(ty), None));
        }
    } else if call.argument_mapping_initialized() {
        let sams = call.sam_conversion_infos_of_arguments.borrow().clone();
        for (argument, parameter) in call.argument_mapping().iter() {
            let p = parameter.get(sig);
            let is_wrapped = argument.wrapper.is_some();
            let t = match (p.vararg_element, is_wrapped) {
                (Some(e), false) => e,
                _ => p.ty,
            };
            let argument_type = prepare_type(host, call, t);
            let sam = argument.expr.expr().and_then(|e| sams.iter().find(|(x, _)| *x == e).map(|(_, i)| i.function_type));
            match sam {
                None => result.push((Some(argument_type), None)),
                Some(f) => result.push((Some(f), Some(argument_type))),
            }
        }
    }
    result
}

/// Visibility helper used by equivalent calls (`isPrivateInDifferentFiles`).
pub fn is_private(s: CallableSymbol) -> bool {
    su::visibility(s) == Visibility::Private
}
