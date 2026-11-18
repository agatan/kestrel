//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/{FirOverrideChecker,
//! FirIntersectionScopeOverrideChecker, PlatformSpecificOverridabilityRules}.kt,
//! .../scopes/impl/{FirAbstractOverrideChecker, FirStandardOverrideChecker, FirOverrideUtils,
//! AbstractFirOverrideScope}.kt and the subsumption helpers of .../declarations/
//! declarationUtils.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Java override rules plug in through [`PlatformSpecificOverridabilityRules`]
//! (`ScopeEnv::platform_overridability_rules`), exactly where upstream consults
//! `session.platformSpecificOverridabilityRules`.

use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use ktrs_sema::hir::{Modality, Visibility};
use ktrs_sema::name::{known, ClassId};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol, Signature};
use ktrs_sema::typesystem::AbstractTypeChecker;
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId};

use super::fake_override::copy_extras;
use super::subst::ScopeSubstitutor;
use super::visibility::{compare, is_private};
use super::{
    get_direct_overridden_members_with_base_scope, is_intersection_override, process_all_overridden, type_context, unwrap_substitution_overrides,
    MemberWithBaseScope, OverriddenKind, ProcessorAction, ScopeEnv, ScopeLanguageFeature,
};

/// `FirOverrideChecker`.
pub trait OverrideChecker: Send + Sync {
    fn is_overridden_function(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol) -> bool;

    /// NB: in Java the candidate can be a function which overrides an accessor.
    fn is_overridden_property(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol) -> bool;

    fn choose_intersection_visibility(&self, overrides: &[CallableSymbol], dispatch_class: Option<ClassSymbol>) -> Visibility;
}

/// `PlatformSpecificOverridabilityRules`: `None` means "use the standard rules".
pub trait PlatformSpecificOverridabilityRules: Send + Sync {
    fn is_overridden_function(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol) -> Option<bool>;
    fn is_overridden_property(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol) -> Option<bool>;
    fn choose_intersection_visibility(&self, overrides: &[CallableSymbol], dispatch_class: Option<ClassSymbol>) -> Option<Visibility>;
}

/// The resolved signature (TYPES phase) of a callable.
pub fn signature(s: CallableSymbol) -> &'static Signature {
    match s.data().signature.get() {
        Some(sig) => sig,
        None => panic!("signature of {:?} ({:?}) is not resolved", s.data().id, s.kind()),
    }
}

/// `buildSubstitutorForOverridesCheck`: maps the candidate's type parameters to the base's.
/// `None` when the numbers of type parameters differ.
pub fn build_substitutor_for_overrides_check(override_candidate: CallableSymbol, base_declaration: CallableSymbol) -> Option<ScopeSubstitutor> {
    let candidate_tps = &override_candidate.data().type_parameters;
    let base_tps = &base_declaration.data().type_parameters;
    if candidate_tps.len() != base_tps.len() {
        return None;
    }
    if base_tps.is_empty() {
        return Some(ScopeSubstitutor::EMPTY);
    }
    let map: SmallVec<[(TypeParamId, TypeId); 4]> =
        candidate_tps.iter().zip(base_tps.iter()).map(|(c, b)| (*c, TypeId::type_parameter(*b, false))).collect();
    Some(ScopeSubstitutor::by_map(map, false))
}

/// `FirStandardOverrideChecker`.
pub struct StandardOverrideChecker {
    env: &'static dyn ScopeEnv,
}

impl StandardOverrideChecker {
    pub fn new(env: &'static dyn ScopeEnv) -> StandardOverrideChecker {
        StandardOverrideChecker { env }
    }

    fn is_equal_cone_types(&self, candidate_type: TypeId, base_type: TypeId, substitutor: &ScopeSubstitutor) -> bool {
        let ctx = type_context(self.env);
        let substituted_candidate_type = substitutor.substitute_or_self(ctx, candidate_type);
        let substituted_base_type = substitutor.substitute_or_self(ctx, base_type);
        let dnn_equal_to_flexible = ScopeLanguageFeature::AllowDnnTypeOverridingFlexibleType.is_enabled(self.env.language_version());
        AbstractTypeChecker::equal_types_ctx(ctx, substituted_candidate_type, substituted_base_type, false, dnn_equal_to_flexible)
    }

    /// `isEqualTypes(candidateTypeRef, baseTypeRef, substitutor)`.
    pub fn is_equal_types(&self, candidate_type: TypeId, base_type: TypeId, substitutor: &ScopeSubstitutor) -> bool {
        if let (TypeKind::Error { kind: a, .. }, TypeKind::Error { kind: b, .. }) = (candidate_type.kind(), base_type.kind()) {
            // `maybeEqualErrorTypes`: unresolved user types with the same qualifier.
            return match (&**a, &**b) {
                (ktrs_sema::types::ErrorKind::UnresolvedType(x), ktrs_sema::types::ErrorKind::UnresolvedType(y)) => x == y,
                _ => false,
            };
        }
        self.is_equal_cone_types(candidate_type, base_type, substitutor)
    }

    /// `isEqualBound`.
    fn is_equal_bound(&self, override_bound: TypeId, base_bound: TypeId, override_tp: TypeParamId, base_tp: TypeParamId, substitutor: &ScopeSubstitutor) -> bool {
        let ctx = type_context(self.env);
        let substituted_override_type = substitutor.substitute_or_self(ctx, override_bound);
        let substituted_base_type = substitutor.substitute_or_self(ctx, base_bound);
        if AbstractTypeChecker::equal_types_ctx(ctx, substituted_override_type, substituted_base_type, false, false) {
            return true;
        }
        override_tp.bounds().iter().any(|b| self.is_equal_cone_types(*b, substituted_base_type, substitutor))
            && base_tp.bounds().iter().any(|b| self.is_equal_cone_types(*b, substituted_override_type, substitutor))
    }

    /// `isCompatibleTypeParameters`.
    fn is_compatible_type_parameters(&self, override_candidate: TypeParamId, base_declaration: TypeParamId, substitutor: &ScopeSubstitutor) -> bool {
        if override_candidate == base_declaration {
            return true;
        }
        let (a, b) = (override_candidate.bounds(), base_declaration.bounds());
        if a.len() != b.len() {
            return false;
        }
        a.iter().zip(b.iter()).all(|(x, y)| self.is_equal_bound(*x, *y, override_candidate, base_declaration, substitutor))
    }

    /// `buildTypeParametersSubstitutorIfCompatible`.
    pub fn build_type_parameters_substitutor_if_compatible(
        &self,
        override_candidate: CallableSymbol,
        base_declaration: CallableSymbol,
        check_reifiedness_is_same: bool,
    ) -> Option<ScopeSubstitutor> {
        let substitutor = build_substitutor_for_overrides_check(override_candidate, base_declaration)?;
        let candidate_tps = &override_candidate.data().type_parameters;
        let base_tps = &base_declaration.data().type_parameters;
        if !candidate_tps.is_empty()
            && candidate_tps.iter().zip(base_tps.iter()).any(|(o, b)| {
                !self.is_compatible_type_parameters(*o, *b, &substitutor) || (check_reifiedness_is_same && o.data().is_reified != b.data().is_reified)
            })
        {
            return None;
        }
        Some(substitutor)
    }

    fn is_equal_receiver_types(&self, candidate: Option<TypeId>, base: Option<TypeId>, substitutor: &ScopeSubstitutor) -> bool {
        match (candidate, base) {
            (Some(c), Some(b)) => self.is_equal_types(c, b, substitutor),
            (c, b) => c.is_none() && b.is_none(),
        }
    }

    /// `isOverriddenFunction(overrideCandidate, baseDeclaration, ignoreVisibility)`.
    pub fn is_overridden_function_full(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol, ignore_visibility: bool) -> bool {
        let (cs, bs) = (signature(override_candidate), signature(base_declaration));
        if cs.value_parameters.len() != bs.value_parameters.len() {
            return false;
        }
        // `isHiddenToOvercomeSignatureClash` (a renamed `charAt` copy next to a declared `get`; fake
        // overrides copy the attribute of their original).
        if crate::java::special::is_hidden_to_overcome_signature_clash(super::unwrap_fake_overrides(base_declaration)) {
            return false;
        }
        let Some(substitutor) = self.build_type_parameters_substitutor_if_compatible(override_candidate, base_declaration, false) else {
            return false;
        };
        if !self.common_callable_checks(override_candidate, base_declaration, &substitutor, ignore_visibility) {
            return false;
        }
        cs.value_parameters.iter().zip(bs.value_parameters.iter()).all(|(m, s)| self.is_equal_types(m.ty, s.ty, &substitutor))
    }

    /// `isOverriddenProperty(overrideCandidate, baseDeclaration, ignoreVisibility)`.
    pub fn is_overridden_property_full(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol, ignore_visibility: bool) -> bool {
        // `overrideCandidate !is FirProperty`; `FirSyntheticProperty` is one.
        if !matches!(override_candidate.kind(), CallableKind::Property | CallableKind::SyntheticProperty) {
            return false;
        }
        let Some(substitutor) = self.build_type_parameters_substitutor_if_compatible(override_candidate, base_declaration, false) else {
            return false;
        };
        self.common_callable_checks(override_candidate, base_declaration, &substitutor, ignore_visibility)
    }

    /// `commonCallableChecks`.
    fn common_callable_checks(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol, substitutor: &ScopeSubstitutor, ignore_visibility: bool) -> bool {
        if !ignore_visibility && is_private(super::status(base_declaration).visibility) {
            return false;
        }
        let (cs, bs) = (signature(override_candidate), signature(base_declaration));
        if cs.context_parameters.len() != bs.context_parameters.len() {
            return false;
        }
        self.is_equal_receiver_types(cs.receiver, bs.receiver, substitutor)
            && cs.context_parameters.iter().zip(bs.context_parameters.iter()).all(|(m, s)| self.is_equal_types(m.ty, s.ty, substitutor))
    }
}

impl OverrideChecker for StandardOverrideChecker {
    fn is_overridden_function(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol) -> bool {
        self.is_overridden_function_full(override_candidate, base_declaration, false)
    }

    fn is_overridden_property(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol) -> bool {
        self.is_overridden_property_full(override_candidate, base_declaration, false)
    }

    fn choose_intersection_visibility(&self, overrides: &[CallableSymbol], _dispatch_class: Option<ClassSymbol>) -> Visibility {
        choose_intersection_visibility_or_null(overrides).unwrap_or(Visibility::Unknown)
    }
}

/// `FirIntersectionScopeOverrideChecker`: the standard rules, except where platform rules
/// decide.
pub struct IntersectionScopeOverrideChecker {
    env: &'static dyn ScopeEnv,
    standard: StandardOverrideChecker,
    /// `JavaOverridabilityRules`, the platform rules of JVM sessions, used when the environment
    /// registers none.
    jvm_rules: crate::java::scopes::JavaOverridabilityRules,
}

impl IntersectionScopeOverrideChecker {
    pub fn new(env: &'static dyn ScopeEnv) -> IntersectionScopeOverrideChecker {
        IntersectionScopeOverrideChecker { env, standard: StandardOverrideChecker::new(env), jvm_rules: crate::java::scopes::JavaOverridabilityRules::new(env) }
    }

    fn platform_rules(&self) -> &dyn PlatformSpecificOverridabilityRules {
        self.env.platform_overridability_rules().unwrap_or(&self.jvm_rules)
    }
}

impl OverrideChecker for IntersectionScopeOverrideChecker {
    fn is_overridden_function(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol) -> bool {
        if let Some(r) = self.platform_rules().is_overridden_function(override_candidate, base_declaration) {
            return r;
        }
        self.standard.is_overridden_function(override_candidate, base_declaration)
    }

    fn is_overridden_property(&self, override_candidate: CallableSymbol, base_declaration: CallableSymbol) -> bool {
        if let Some(r) = self.platform_rules().is_overridden_property(override_candidate, base_declaration) {
            return r;
        }
        self.standard.is_overridden_property(override_candidate, base_declaration)
    }

    fn choose_intersection_visibility(&self, overrides: &[CallableSymbol], dispatch_class: Option<ClassSymbol>) -> Visibility {
        if let Some(r) = self.platform_rules().choose_intersection_visibility(overrides, dispatch_class) {
            return r;
        }
        self.standard.choose_intersection_visibility(overrides, dispatch_class)
    }
}

/// `FirOverrideChecker.similarFunctionsOrBothProperties`.
pub fn similar_functions_or_both_properties(checker: &dyn OverrideChecker, override_candidate: CallableSymbol, base_declaration: CallableSymbol) -> bool {
    // (`FirDeclarationOrigin.DynamicScope` candidates do not exist on the JVM.)
    // `FirSyntheticProperty` is a `FirProperty`.
    let is_property = |k| matches!(k, CallableKind::Property | CallableKind::SyntheticProperty);
    match override_candidate.kind() {
        CallableKind::Function => match base_declaration.kind() {
            CallableKind::Function => checker.is_overridden_function(override_candidate, base_declaration),
            k if is_property(k) => checker.is_overridden_property(override_candidate, base_declaration),
            _ => false,
        },
        CallableKind::Constructor => false,
        k if is_property(k) => is_property(base_declaration.kind()) && checker.is_overridden_property(override_candidate, base_declaration),
        CallableKind::Field => base_declaration.kind() == CallableKind::Field,
        k => panic!("Unknown fir callable type {k:?} ({:?} vs {:?})", override_candidate.data().id, base_declaration.data().id),
    }
}

/// `isAbstractAccordingToRawStatus` (statuses of overridden members are resolved by then).
pub fn is_abstract_according_to_raw_status(s: CallableSymbol) -> bool {
    super::status(s).modality == Modality::Abstract
}

/// `chooseIntersectionVisibilityOrNull`.
pub fn choose_intersection_visibility_or_null(non_subsumed_overrides: &[CallableSymbol]) -> Option<Visibility> {
    let clone = known::CLONE;
    let cloneable = standard_class_ids().cloneable;
    let non_abstract: SmallVec<[CallableSymbol; 4]> = non_subsumed_overrides
        .iter()
        .copied()
        // Kotlin's Cloneable interface contains phantom `protected open fun clone()`.
        .filter(|s| !(is_abstract_according_to_raw_status(*s) || (s.data().id.name == clone && s.data().id.class == Some(cloneable))))
        .collect();
    if non_abstract.is_empty() {
        return find_max_visibility_or_null(non_subsumed_overrides);
    }
    let mut visibilities: SmallVec<[Visibility; 2]> = SmallVec::new();
    for s in &non_abstract {
        let v = super::status(*s).visibility;
        if !visibilities.contains(&v) {
            visibilities.push(v);
        }
    }
    if visibilities.len() == 1 {
        Some(visibilities[0])
    } else {
        None
    }
}

/// `findMaxVisibilityOrNull`.
pub fn find_max_visibility_or_null(extracted_overrides: &[CallableSymbol]) -> Option<Visibility> {
    let mut max_visibility = Visibility::Private;
    for s in extracted_overrides {
        let visibility = super::status(*s).visibility;
        let c = compare(visibility, max_visibility)?;
        if c > 0 {
            max_visibility = visibility;
        }
    }
    Some(max_visibility)
}

/// Whether `f` overrides `g_member` (`overrides`).
pub fn overrides(f: MemberWithBaseScope, kind: OverriddenKind, g_member: CallableSymbol) -> bool {
    let mut result = false;
    process_all_overridden(f.base_scope, kind, f.member, &mut |overridden| {
        if overridden == g_member {
            result = true;
            ProcessorAction::Stop
        } else {
            ProcessorAction::Next
        }
    });
    result
}

/// `filterOutOverridden`.
pub fn filter_out_overridden(extracted_overridden: &[MemberWithBaseScope], kind: OverriddenKind) -> Vec<MemberWithBaseScope> {
    extracted_overridden
        .iter()
        .enumerate()
        .filter(|(i, o1)| !extracted_overridden.iter().enumerate().any(|(j, o2)| *i != j && overrides(*o2, kind, o1.member)))
        .map(|(_, o)| *o)
        .collect()
}

/// `nonSubsumed()`: members not overridden by another member of the collection.
pub fn non_subsumed(members: &[MemberWithBaseScope]) -> Vec<MemberWithBaseScope> {
    let mut base_members: FxHashSet<CallableSymbol> = FxHashSet::default();
    for m in members {
        let unwrapped = unwrap_substitution_overrides(m.member);
        if let Some(kind) = OverriddenKind::of(m.member) {
            process_all_overridden(m.base_scope, kind, m.member, &mut |it| {
                let symbol = unwrap_substitution_overrides(it);
                if symbol != unwrapped {
                    base_members.insert(symbol);
                }
                ProcessorAction::Next
            });
        }
    }
    members.iter().filter(|m| !base_members.contains(&unwrap_substitution_overrides(m.member))).copied().collect()
}

/// `flattenIntersectionsRecursively()`.
pub fn flatten_intersections_recursively(m: MemberWithBaseScope) -> Vec<MemberWithBaseScope> {
    if !is_intersection_override(unwrap_substitution_overrides(m.member)) {
        return vec![m];
    }
    get_direct_overridden_members_with_base_scope(m.base_scope, m.member).into_iter().flat_map(flatten_intersections_recursively).collect()
}

/// `flattenPhantomIntersectionsRecursively()`.
pub fn flatten_phantom_intersections_recursively(m: MemberWithBaseScope) -> Vec<MemberWithBaseScope> {
    let symbol = unwrap_substitution_overrides(m.member);
    if !is_intersection_override(symbol) || contains_multiple_non_subsumed(symbol) {
        return vec![m];
    }
    get_direct_overridden_members_with_base_scope(m.base_scope, m.member).into_iter().flat_map(flatten_phantom_intersections_recursively).collect()
}

/// `FirIntersectionCallableSymbol.containsMultipleNonSubsumed`.
pub fn contains_multiple_non_subsumed(intersection_override: CallableSymbol) -> bool {
    copy_extras(intersection_override).is_some_and(|e| e.contains_multiple_non_subsumed)
}

/// `getNonSubsumedNonPhantomOverriddenSymbols()`.
pub fn get_non_subsumed_non_phantom_overridden_symbols(members: &[MemberWithBaseScope]) -> Vec<MemberWithBaseScope> {
    // It's crucial that we only unwrap phantom intersection overrides.
    let flattened: Vec<MemberWithBaseScope> = members.iter().flat_map(|m| flatten_phantom_intersections_recursively(*m)).collect();
    let mut seen: FxHashSet<CallableSymbol> = FxHashSet::default();
    non_subsumed(&flattened).into_iter().filter(|m| seen.insert(unwrap_substitution_overrides(m.member))).collect()
}

/// `isTrivialIntersection()`: one non-subsumed member among the *direct* overridden members. An
/// intersection override of a supertype is not unwrapped here: when it subsumes the other members
/// (a Java class that inherits a class method and an interface default), the intersection is trivial.
pub fn is_trivial_intersection(m: MemberWithBaseScope) -> bool {
    let direct = get_direct_overridden_members_with_base_scope(m.base_scope, m.member);
    let distinct: FxHashSet<CallableSymbol> = non_subsumed(&direct).iter().map(|o| unwrap_substitution_overrides(o.member)).collect();
    distinct.len() == 1
}

/// `getNonSubsumedOverriddenSymbols()` of a member with its scope.
pub fn get_non_subsumed_overridden_symbols(m: MemberWithBaseScope) -> Vec<CallableSymbol> {
    let mut seen: FxHashSet<CallableSymbol> = FxHashSet::default();
    non_subsumed(&flatten_intersections_recursively(m))
        .into_iter()
        .filter(|m| seen.insert(unwrap_substitution_overrides(m.member)))
        .map(|m| m.member)
        .collect()
}

/// `isMethodOfAny` (methodsOfAnyUtils.kt): `equals(Any?)`, `hashCode()` or `toString()` member.
pub fn is_method_of_any(env: &dyn ScopeEnv, s: CallableSymbol) -> bool {
    is_to_string(env, s) || is_hash_code(env, s) || is_equals(env, s)
}

fn is_member_without_receivers(env: &dyn ScopeEnv, s: CallableSymbol) -> Option<&'static Signature> {
    if s.kind() != CallableKind::Function {
        return None;
    }
    let sig = signature(s);
    if !sig.context_parameters.is_empty() || sig.receiver.is_some() || super::dispatch_receiver_type(env, s).is_none() {
        return None;
    }
    Some(sig)
}

/// `isEquals(session)`.
pub fn is_equals(env: &dyn ScopeEnv, s: CallableSymbol) -> bool {
    if s.name() != known::EQUALS {
        return false;
    }
    let Some(sig) = is_member_without_receivers(env, s) else { return false };
    let [p] = &sig.value_parameters[..] else { return false };
    let t = type_context(env).fully_expanded_type(p.ty);
    let any: ClassId = standard_class_ids().any;
    matches!(t.kind(), TypeKind::Class { class, nullable: true, .. } if *class == any)
}

/// `isHashCode()`.
pub fn is_hash_code(env: &dyn ScopeEnv, s: CallableSymbol) -> bool {
    s.name() == known::HASH_CODE && is_member_without_receivers(env, s).is_some_and(|sig| sig.value_parameters.is_empty())
}

/// `isToString()`.
pub fn is_to_string(env: &dyn ScopeEnv, s: CallableSymbol) -> bool {
    s.name() == known::TO_STRING && is_member_without_receivers(env, s).is_some_and(|sig| sig.value_parameters.is_empty())
}
