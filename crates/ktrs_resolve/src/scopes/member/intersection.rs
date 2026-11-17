//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/impl/
//! {FirTypeIntersectionScopeContext, FirTypeIntersectionScope}.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.

use std::sync::OnceLock;

use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use ktrs_sema::hir::{Modality, Visibility};
use ktrs_sema::name::{CallableId, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassSymbol, SyntheticKind};
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeConstructor};
use ktrs_sema::types::{TypeId, TypeKind};

use super::concurrent::{leak, leak_slice, ScopeMap};
use super::copy_type::{intersect_return_types, try_calculate_return_type_for_status, DeferredReturnType};
use super::fake_override::{create_copy_for_field, create_copy_for_function, create_copy_for_property, CopySpec};
use super::override_checker::{
    build_substitutor_for_overrides_check, filter_out_overridden, flatten_intersections_recursively, get_non_subsumed_non_phantom_overridden_symbols,
    non_subsumed, similar_functions_or_both_properties, OverrideChecker,
};
use super::session::ScopeSession;
use super::subst::ScopeSubstitutor;
use super::visibility::{compare, is_visible_for_overriding};
use super::{
    class_is_expect, containing_class_lookup_tag, is_from_supertypes, is_function, is_variable, original_for_substitution_override,
    process_direct_overridden_with_base_scope, regular_class_symbol, scope_addr, status, type_context, unwrap_substitution_overrides,
    ClassifierSymbol, ContainingNamesAwareScope, FirScope, MemberWithBaseScope, ModuleKey, NameSet, OverriddenKind, ProcessorAction, ScopeEnv,
    ScopeRef, TypeScope,
};

/// `FirTypeIntersectionScopeContext.ResultOfIntersection`.
pub enum ResultOfIntersection {
    SingleMember { chosen_symbol: CallableSymbol, overridden_members: &'static [MemberWithBaseScope], scope_of_chosen_symbol: ScopeRef },
    NonTrivial {
        context: &'static TypeIntersectionScopeContext,
        most_specific: &'static [MemberWithBaseScope],
        overridden_members: &'static [MemberWithBaseScope],
        contains_multiple_non_subsumed: bool,
        /// `chosenSymbol by lazy`: the intersection override (from the session storage).
        chosen: OnceLock<CallableSymbol>,
    },
}

impl ResultOfIntersection {
    pub fn overridden_members(&self) -> &'static [MemberWithBaseScope] {
        match self {
            ResultOfIntersection::SingleMember { overridden_members, .. } | ResultOfIntersection::NonTrivial { overridden_members, .. } => overridden_members,
        }
    }

    pub fn chosen_symbol(&self) -> CallableSymbol {
        match self {
            ResultOfIntersection::SingleMember { chosen_symbol, .. } => *chosen_symbol,
            ResultOfIntersection::NonTrivial { context, most_specific, overridden_members, contains_multiple_non_subsumed, chosen } => *chosen.get_or_init(|| {
                context.intersection_override(most_specific, overridden_members, *contains_multiple_non_subsumed).member
            }),
        }
    }

    /// `isIntersectionOverride()`.
    pub fn is_intersection_override(&self) -> bool {
        matches!(self, ResultOfIntersection::NonTrivial { .. })
    }
}

/// `FirTypeIntersectionScopeContext`.
pub struct TypeIntersectionScopeContext {
    pub ss: &'static ScopeSession,
    override_checker: &'static dyn OverrideChecker,
    pub scopes: &'static [ScopeRef],
    dispatch_receiver_type: TypeId,
    for_class_use_site_scope: bool,
    dispatch_class_symbol: Option<ClassSymbol>,
    is_receiver_class_expect: bool,
}

pub type MembersByScope = Vec<(ScopeRef, SmallVec<[CallableSymbol; 2]>)>;

impl TypeIntersectionScopeContext {
    pub fn new(
        ss: &'static ScopeSession,
        override_checker: &'static dyn OverrideChecker,
        scopes: &'static [ScopeRef],
        dispatch_receiver_type: TypeId,
        for_class_use_site_scope: bool,
    ) -> &'static TypeIntersectionScopeContext {
        let dispatch_class_symbol = match dispatch_receiver_type.lower_bound_if_flexible().kind() {
            TypeKind::Class { class, .. } => regular_class_symbol(ss.env, *class),
            _ => None,
        };
        let is_receiver_class_expect = dispatch_class_symbol.is_some_and(|c| class_is_expect(ss.env, c));
        leak(TypeIntersectionScopeContext {
            ss,
            override_checker,
            scopes,
            dispatch_receiver_type,
            for_class_use_site_scope,
            dispatch_class_symbol,
            is_receiver_class_expect,
        })
    }

    fn env(&self) -> &'static dyn ScopeEnv {
        self.ss.env
    }

    /// `processClassifiersByNameWithSubstitution` (`collectClassifiers`): the first scope that
    /// has a classifier wins per symbol.
    pub fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        let mut accepted: FxHashSet<ClassifierSymbol> = FxHashSet::default();
        let mut result: Vec<(ClassifierSymbol, ScopeSubstitutor)> = Vec::new();
        for scope in self.scopes {
            let mut pending: SmallVec<[ClassifierSymbol; 1]> = SmallVec::new();
            scope.process_classifiers_by_name_with_substitution(name, &mut |symbol, substitutor| {
                if !accepted.contains(&symbol) {
                    pending.push(symbol);
                    result.push((symbol, substitutor.clone()));
                }
            });
            accepted.extend(pending);
        }
        for (s, subst) in &result {
            processor(*s, subst);
        }
    }

    /// `collectMembersGroupedByScope`.
    pub fn collect_members_grouped_by_scope(&self, name: Name, kind: OverriddenKind) -> MembersByScope {
        self.scopes
            .iter()
            .filter_map(|scope| {
                let mut result_for_scope: SmallVec<[CallableSymbol; 2]> = SmallVec::new();
                let mut add = |s: CallableSymbol| {
                    if s.kind() != CallableKind::Constructor {
                        result_for_scope.push(s);
                    }
                };
                match kind {
                    OverriddenKind::Function => scope.process_functions_by_name(name, &mut add),
                    OverriddenKind::Property => scope.process_properties_by_name(name, &mut add),
                }
                (!result_for_scope.is_empty()).then_some((*scope, result_for_scope))
            })
            .collect()
    }

    /// `collectIntersectionResultsForCallables` (functions or all variables).
    pub fn collect_intersection_results_for_callables(&'static self, name: Name, kind: OverriddenKind) -> Vec<ResultOfIntersection> {
        self.convert_grouped_callables_to_intersection_results(self.collect_members_grouped_by_scope(name, kind))
    }

    /// `convertGroupedCallablesToIntersectionResults`.
    pub fn convert_grouped_callables_to_intersection_results(&'static self, members_by_scope: MembersByScope) -> Vec<ResultOfIntersection> {
        if members_by_scope.is_empty() {
            return Vec::new();
        }
        if members_by_scope.len() == 1 {
            let (scope, members) = &members_by_scope[0];
            return members
                .iter()
                .map(|m| ResultOfIntersection::SingleMember {
                    chosen_symbol: *m,
                    overridden_members: leak_slice(vec![MemberWithBaseScope { member: *m, base_scope: *scope }]),
                    scope_of_chosen_symbol: *scope,
                })
                .collect();
        }

        let mut all_members_with_scope: Vec<MemberWithBaseScope> = Vec::new();
        let mut seen: FxHashSet<CallableSymbol> = FxHashSet::default();
        for (scope, members) in &members_by_scope {
            for m in members {
                if seen.insert(*m) {
                    all_members_with_scope.push(MemberWithBaseScope { member: *m, base_scope: *scope });
                }
            }
        }

        let mut result: Vec<ResultOfIntersection> = Vec::new();
        while all_members_with_scope.len() > 1 {
            let overrider = max_by_visibility(&all_members_with_scope);
            let group_with_invisible = extract_both_ways_overridable(overrider, &mut all_members_with_scope, self.override_checker);
            let visible: Vec<MemberWithBaseScope> = group_with_invisible.iter().filter(|m| self.is_visible(**m)).copied().collect();
            let group = if visible.is_empty() { group_with_invisible } else { visible };
            // Since this can be called during STATUS phase, the return types come from
            // `ReturnTypeCalculatorForFullBodyResolve.Status`.
            let most_specific = self.select_most_specific_members(&group);
            let non_trivial = if self.for_class_use_site_scope {
                // A non-trivial intersection override when the base methods come from different
                // scopes, even if one of them is more specific than the others (needed for
                // MANY_{IMPL,INTERFACES}_MEMBER_NOT_IMPLEMENTED).
                group.len() > 1 && group.iter().map(|m| unwrap_substitution_overrides(m.member)).collect::<FxHashSet<_>>().len() > 1
            } else {
                // A non-trivial intersection override when return types should be intersected.
                most_specific.len() > 1
            };
            if non_trivial {
                let contains_multiple_non_subsumed = if self.for_class_use_site_scope {
                    get_non_subsumed_non_phantom_overridden_symbols(&group).len() > 1
                } else {
                    get_non_subsumed_non_phantom_overridden_symbols(&most_specific).len() > 1
                };
                result.push(ResultOfIntersection::NonTrivial {
                    context: self,
                    most_specific: leak_slice(most_specific),
                    overridden_members: leak_slice(group),
                    contains_multiple_non_subsumed,
                    chosen: OnceLock::new(),
                });
            } else {
                let first = most_specific[0];
                result.push(ResultOfIntersection::SingleMember {
                    chosen_symbol: first.member,
                    overridden_members: leak_slice(group),
                    scope_of_chosen_symbol: first.base_scope,
                });
            }
        }

        if let Some(single) = all_members_with_scope.first().copied() {
            result.push(ResultOfIntersection::SingleMember {
                chosen_symbol: single.member,
                overridden_members: leak_slice(all_members_with_scope),
                scope_of_chosen_symbol: single.base_scope,
            });
        }
        result
    }

    /// `selectMostSpecificMembers`.
    fn select_most_specific_members(&self, overridables: &[MemberWithBaseScope]) -> Vec<MemberWithBaseScope> {
        assert!(!overridables.is_empty(), "Should have at least one overridable symbol");
        if overridables.len() == 1 {
            return overridables.to_vec();
        }
        let mut maximums: Vec<(MemberWithBaseScope, Option<TypeId>)> = Vec::with_capacity(2);
        for candidate in overridables {
            let with_return_type = (*candidate, try_calculate_return_type_for_status(self.env(), candidate.member));
            // 1. Remove those members that are less specific than the current one;
            // 2. Add this member if none of the existing ones are more or equally specific.
            let mut skip = false;
            let mut to_remove: SmallVec<[bool; 4]> = SmallVec::new();
            for m in &maximums {
                let r = match self.compare_to(m, &with_return_type) {
                    None => false,
                    Some(c) => {
                        if c >= 0 {
                            skip = true;
                        }
                        c < 0
                    }
                };
                to_remove.push(r);
            }
            let mut i = 0;
            maximums.retain(|_| {
                let keep = !to_remove[i];
                i += 1;
                keep
            });
            if !skip {
                maximums.push(with_return_type);
            }
        }
        maximums.into_iter().map(|(m, _)| m).collect()
    }

    /// `MemberWithBaseScopeAndReturnType.compareTo`.
    fn compare_to(&self, a: &(MemberWithBaseScope, Option<TypeId>), b: &(MemberWithBaseScope, Option<TypeId>)) -> Option<i32> {
        fn merge(prefer_a: bool, prefer_b: bool, previous: i32) -> Option<i32> {
            if prefer_a == prefer_b {
                Some(previous)
            } else if prefer_a && previous >= 0 {
                Some(1)
            } else if prefer_b && previous <= 0 {
                Some(-1)
            } else {
                None
            }
        }
        let env = self.env();
        let ctx = type_context(env);
        let (a_sym, b_sym) = (a.0.member, b.0.member);
        let (a_status, b_status) = (status(a_sym), status(b_sym));
        let by_visibility = compare(a_status.visibility, b_status.visibility).unwrap_or(0);

        let substitutor = build_substitutor_for_overrides_check(a_sym, b_sym)?;
        let a_return_type = substitutor.substitute_or_self(ctx, a.1?);
        let b_return_type = b.1?;

        // `dnnTypesEqualToFlexible = false`: see the upstream comment.
        let mut state = ctx.new_type_checker_state(false, false);
        let a_subtypes_b = AbstractTypeChecker::is_subtype_of(&mut state, a_return_type, b_return_type);
        let b_subtypes_a = AbstractTypeChecker::is_subtype_of(&mut state, b_return_type, a_return_type);
        let mut result = if a_subtypes_b && b_subtypes_a {
            // One of them may be flexible: the inflexible one is more specific.
            merge(!a_return_type.is_flexible(), !b_return_type.is_flexible(), by_visibility)?
        } else if a_subtypes_b && by_visibility >= 0 {
            1
        } else if b_subtypes_a && by_visibility <= 0 {
            -1
        } else {
            // Unorderable by types, or visibility disagrees.
            return None;
        };

        if is_function(a_sym) {
            assert!(is_function(b_sym), "b is {:?}", b_sym.kind());
            // `StrictEquals` (equality bound types) is not enabled by default.
        } else if is_variable(a_sym) {
            assert!(is_variable(b_sym), "b is {:?}", b_sym.kind());
            // At least one of `subtypes` is true here; vars are more specific than vals, so a
            // var and a strictly more specific type are unorderable.
            let a_var = a_status.has(sf::IS_VAR);
            let b_var = b_status.has(sf::IS_VAR);
            if a_var && !a_subtypes_b {
                return None;
            }
            if b_var && !b_subtypes_a {
                return None;
            }
            let has_explicit_backing_field = |s: CallableSymbol| s.kind() == CallableKind::Property && super::explicit_backing_field_of(env, s).is_some();
            let by_explicit_backing_field = merge(has_explicit_backing_field(a_sym), has_explicit_backing_field(b_sym), result)?;
            result = merge(a_var, b_var, by_explicit_backing_field)?;
        } else {
            panic!("Unexpected callable: {:?}", a_sym.kind());
        }

        if result != 0 {
            return Some(result);
        }

        if unwrap_substitution_overrides(a_sym) == unwrap_substitution_overrides(b_sym) {
            let a_tag = self.containing_class_lookup_tag_of_base(a_sym);
            let b_tag = self.containing_class_lookup_tag_of_base(b_sym);
            if a_tag == b_tag {
                return Some(0);
            }
            if let (Some(a_tag), Some(b_tag)) = (a_tag, b_tag) {
                return Some(if AbstractTypeChecker::is_subtype_of_class(ctx, TypeConstructor::Class(a_tag), TypeConstructor::Class(b_tag)) { 1 } else { -1 });
            }
        }
        Some(0)
    }

    /// `containingClassLookupTagOfBase`: for a substitution override created for this very
    /// dispatch receiver, the class of its original.
    fn containing_class_lookup_tag_of_base(&self, s: CallableSymbol) -> Option<ktrs_sema::name::ClassId> {
        let tag = containing_class_lookup_tag(s);
        let receiver_tag = self.dispatch_receiver_type.lower_bound_if_flexible().class_id();
        match original_for_substitution_override(s) {
            Some(original) if tag.is_some() && tag == receiver_tag => containing_class_lookup_tag(original),
            _ => tag,
        }
    }

    /// `isVisible()`: package-private and private members can be hidden.
    fn is_visible(&self, m: MemberWithBaseScope) -> bool {
        let Some(dispatch_class) = self.dispatch_class_symbol else { return true };
        let id = dispatch_class.class_id();
        is_visible_for_overriding(self.env(), ModuleKey::of(dispatch_class.data().origin), id.package(), m.member)
    }

    /// `getIntersectionOverrideIfComputed`.
    pub fn get_intersection_override_if_computed(&self, symbol: CallableSymbol) -> Option<MemberWithBaseScope> {
        self.ss.intersection_overrides.get(&(self.dispatch_receiver_type, symbol))
    }

    /// `FirIntersectionOverrideStorage.getOrCompute(dispatchReceiverType, keySymbol, result)`.
    fn intersection_override(&self, most_specific: &[MemberWithBaseScope], overridden: &[MemberWithBaseScope], contains_multiple_non_subsumed: bool) -> MemberWithBaseScope {
        let key = (self.dispatch_receiver_type, most_specific[0].member);
        self.ss
            .intersection_overrides
            .get_or_insert_with(key, || self.create_intersection_override(most_specific, overridden, contains_multiple_non_subsumed))
    }

    /// `createIntersectionOverride`.
    fn create_intersection_override(&self, most_specific: &[MemberWithBaseScope], extracted_overrides: &[MemberWithBaseScope], contains_multiple_non_subsumed: bool) -> MemberWithBaseScope {
        let flattened: Vec<MemberWithBaseScope> = extracted_overrides.iter().flat_map(|m| flatten_intersections_recursively(*m)).collect();
        let new_modality = self.choose_intersection_override_modality(&non_subsumed(&flattened));
        let non_subsumed_non_phantom: Vec<CallableSymbol> = get_non_subsumed_non_phantom_overridden_symbols(extracted_overrides).into_iter().map(|m| m.member).collect();
        let new_visibility = self.override_checker.choose_intersection_visibility(&non_subsumed_non_phantom, self.dispatch_class_symbol);
        let most_specific_symbols: Vec<CallableSymbol> = most_specific.iter().map(|m| m.member).collect();
        let extracted_symbols: Box<[CallableSymbol]> = extracted_overrides.iter().map(|m| m.member).collect();
        let key = most_specific[0];
        let member = match key.member.kind() {
            CallableKind::Function => self.create_intersection_override_function(&most_specific_symbols, extracted_symbols, new_modality, new_visibility, contains_multiple_non_subsumed),
            CallableKind::Property | CallableKind::SyntheticProperty => self.create_intersection_override_variable(
                &most_specific_symbols,
                extracted_symbols,
                Some(&non_subsumed_non_phantom),
                new_modality,
                new_visibility,
                contains_multiple_non_subsumed,
            ),
            CallableKind::Field => {
                if self.for_class_use_site_scope {
                    panic!("Can not create intersection override in class scope for field {:?}", key.member.data().id);
                }
                self.create_intersection_override_variable(&most_specific_symbols, extracted_symbols, None, new_modality, new_visibility, contains_multiple_non_subsumed)
            }
            k => panic!("Unsupported symbol type for creating intersection overrides: {k:?}"),
        };
        MemberWithBaseScope { member, base_scope: key.base_scope }
    }

    /// `chooseIntersectionOverrideModality` (`None` = the default modality of the copy).
    fn choose_intersection_override_modality(&self, extracted_overridden: &[MemberWithBaseScope]) -> Option<Modality> {
        let mut has_open = false;
        let mut has_abstract = false;
        for m in extracted_overridden {
            match status(m.member).modality {
                Modality::Final => return Some(Modality::Final),
                // Members should not be sealed (WRONG_MODIFIER_TARGET); keep the default.
                Modality::Sealed => return None,
                Modality::Open => has_open = true,
                Modality::Abstract => has_abstract = true,
            }
        }
        if has_abstract && !has_open {
            return Some(Modality::Abstract);
        }
        if !has_abstract && has_open {
            return Some(Modality::Open);
        }
        // Upstream calls `extractedOverridden.first()`; an empty list (all members subsumed by each
        // other, possible in erroneous hierarchies) keeps the default modality instead of failing.
        let Some(first) = extracted_overridden.first() else { return None };
        let kind = OverriddenKind::of(first.member).unwrap_or_else(|| panic!("Unexpected callable kind: {:?}", first.member.kind()));
        let real_overridden: Vec<MemberWithBaseScope> = extracted_overridden.iter().flat_map(|m| real_overridden(m.member, m.base_scope, kind)).collect();
        let filtered = filter_out_overridden(&real_overridden, kind);
        // `minOf { modality }` with the enum order FINAL < SEALED < OPEN < ABSTRACT.
        filtered.iter().map(|m| status(m.member).modality).min_by_key(|m| modality_order(*m))
    }

    fn callable_id_for(&self, key: CallableSymbol) -> CallableId {
        let class = self
            .dispatch_receiver_type
            .lower_bound_if_flexible()
            .class_id()
            .or_else(|| containing_class_lookup_tag(key))
            .unwrap_or_else(|| panic!("intersection override of {:?} without a containing class", key.data().id));
        CallableId::member(class, key.name())
    }

    fn deferred_return_type_calculation_or_null(&self, most_specific: &[CallableSymbol]) -> Option<DeferredReturnType> {
        most_specific
            .iter()
            .any(|s| s.data().return_type.get().is_none())
            .then(|| DeferredReturnType::Intersection { most_specific: most_specific.into() })
    }

    fn intersect_return_types(&self, overrides: &[CallableSymbol]) -> Option<TypeId> {
        intersect_return_types(self.env(), overrides, |s| s.data().return_type.get().copied())
    }

    fn base_spec(&self, key: CallableSymbol, intersections: Box<[CallableSymbol]>, new_modality: Option<Modality>, new_visibility: Visibility, contains_multiple_non_subsumed: bool) -> CopySpec {
        let mut spec = CopySpec::new(SyntheticKind::IntersectionOverride, self.callable_id_for(key), key);
        spec.dispatch_receiver_type = Some(self.dispatch_receiver_type);
        spec.is_expect = self.is_receiver_class_expect || status(key).has(sf::EXPECT);
        spec.new_modality = new_modality;
        spec.new_visibility = Some(new_visibility);
        spec.intersections = intersections;
        spec.contains_multiple_non_subsumed = contains_multiple_non_subsumed;
        spec
    }

    /// `createIntersectionOverrideFunction`.
    fn create_intersection_override_function(
        &self,
        most_specific: &[CallableSymbol],
        overrides: Box<[CallableSymbol]>,
        new_modality: Option<Modality>,
        new_visibility: Visibility,
        contains_multiple_non_subsumed: bool,
    ) -> CallableSymbol {
        let key = most_specific[0];
        let mut spec = self.base_spec(key, overrides, new_modality, new_visibility, contains_multiple_non_subsumed);
        let deferred = self.deferred_return_type_calculation_or_null(most_specific);
        if !self.for_class_use_site_scope && deferred.is_none() {
            spec.new_return_type = self.intersect_return_types(most_specific);
        }
        spec.deferred_return_type = deferred;
        create_copy_for_function(self.env(), key, &spec)
    }

    /// `createIntersectionOverrideProperty` / `createIntersectionOverrideField`
    /// (`createIntersectionOverrideVariable`).
    fn create_intersection_override_variable(
        &self,
        most_specific: &[CallableSymbol],
        overrides: Box<[CallableSymbol]>,
        non_subsumed_non_phantom_overrides: Option<&[CallableSymbol]>,
        new_modality: Option<Modality>,
        new_visibility: Visibility,
        contains_multiple_non_subsumed: bool,
    ) -> CallableSymbol {
        // Picking a `var` avoids `VAR_OVERRIDDEN_BY_VAL` reported for intersection overrides.
        let key = most_specific
            .iter()
            .copied()
            .find(|s| s.kind() == CallableKind::Property && status(*s).has(sf::IS_VAR))
            .unwrap_or(most_specific[0]);
        let mut spec = self.base_spec(key, overrides, new_modality, new_visibility, contains_multiple_non_subsumed);
        let deferred = self.deferred_return_type_calculation_or_null(most_specific);
        if !self.for_class_use_site_scope && !most_specific.iter().any(|s| status(*s).has(sf::IS_VAR)) && deferred.is_none() {
            spec.new_return_type = self.intersect_return_types(most_specific);
        }
        spec.deferred_return_type = deferred;
        match non_subsumed_non_phantom_overrides {
            Some(non_subsumed) => {
                // Only setters' visibilities are calculated: getters have their property's.
                let setters: Vec<CallableSymbol> = non_subsumed
                    .iter()
                    .filter(|s| s.kind() == CallableKind::Property)
                    .filter_map(|s| unwrap_substitution_overrides(*s).data().accessors.get().and_then(|a| a.setter))
                    .collect();
                spec.new_setter_visibility = Some(self.override_checker.choose_intersection_visibility(&setters, self.dispatch_class_symbol));
                // Picking a property with an explicit backing field preserves the field-related
                // smart casts (`baseBackingField`, `explicitBackingFieldNewReturnType`).
                let backing_field = most_specific.iter().find_map(|s| super::explicit_backing_field_of(self.env(), *s));
                spec.base_backing_field = backing_field;
                spec.explicit_backing_field_return_type = backing_field.and_then(|f| f.data().return_type.get().copied());
                create_copy_for_property(self.env(), key, &spec)
            }
            None => {
                spec.mark_as_override = false;
                create_copy_for_field(self.env(), key, &spec)
            }
        }
    }
}

/// Order of `Modality` entries upstream (`FINAL, SEALED, OPEN, ABSTRACT`).
pub fn modality_order(m: Modality) -> u8 {
    match m {
        Modality::Final => 0,
        Modality::Sealed => 1,
        Modality::Open => 2,
        Modality::Abstract => 3,
    }
}

/// `realOverridden` / `collectRealOverridden`: the non-fake overridden declarations.
fn real_overridden(symbol: CallableSymbol, scope: ScopeRef, kind: OverriddenKind) -> Vec<MemberWithBaseScope> {
    let mut result: Vec<MemberWithBaseScope> = Vec::new();
    let mut visited: FxHashSet<(usize, CallableSymbol)> = FxHashSet::default();
    collect_real_overridden(symbol, scope, &mut result, &mut visited, kind);
    result
}

fn collect_real_overridden(
    symbol: CallableSymbol,
    scope: ScopeRef,
    result: &mut Vec<MemberWithBaseScope>,
    visited: &mut FxHashSet<(usize, CallableSymbol)>,
    kind: OverriddenKind,
) {
    if !visited.insert((scope_addr(scope), symbol)) {
        return;
    }
    if !is_from_supertypes(symbol) {
        let m = MemberWithBaseScope { member: symbol, base_scope: scope };
        if !result.contains(&m) {
            result.push(m);
        }
        return;
    }
    process_direct_overridden_with_base_scope(scope, kind, symbol, &mut |overridden, base_scope| {
        collect_real_overridden(overridden, base_scope, result, visited, kind);
        ProcessorAction::Next
    });
}

/// `maxByVisibility`.
fn max_by_visibility(members: &[MemberWithBaseScope]) -> MemberWithBaseScope {
    let mut member = members[0];
    for candidate in &members[1..] {
        if let Some(r) = compare(status(member.member).visibility, status(candidate.member).visibility) {
            if r < 0 {
                member = *candidate;
            }
        }
    }
    member
}

/// `extractBothWaysOverridable`: removes the overrider and every member it is similar to from
/// `members`.
fn extract_both_ways_overridable(overrider: MemberWithBaseScope, members: &mut Vec<MemberWithBaseScope>, checker: &dyn OverrideChecker) -> Vec<MemberWithBaseScope> {
    let mut result = vec![overrider];
    members.retain(|next| {
        if *next == overrider {
            return false;
        }
        if similar_functions_or_both_properties(checker, overrider.member, next.member) {
            result.push(*next);
            return false;
        }
        true
    });
    result
}

// ----------------------------------------------------------------------------- the scope

/// Per-name results of an intersection scope.
struct IntersectionNameEntry {
    results: &'static [ResultOfIntersection],
}

/// `FirTypeIntersectionScope`.
pub struct TypeIntersectionScope {
    context: &'static TypeIntersectionScopeContext,
    callable_names: NameSet,
    classifier_names: NameSet,
    functions: ScopeMap<Name, &'static IntersectionNameEntry>,
    properties: ScopeMap<Name, &'static IntersectionNameEntry>,
}

impl TypeIntersectionScope {
    /// `prepareIntersectionScope`.
    pub fn prepare(ss: &'static ScopeSession, override_checker: &'static dyn OverrideChecker, scopes: Vec<ScopeRef>, dispatch_receiver_type: TypeId) -> ScopeRef {
        match scopes.len() {
            0 => super::empty_type_scope(),
            1 => scopes[0],
            _ => {
                let scopes = leak_slice(scopes);
                let context = TypeIntersectionScopeContext::new(ss, override_checker, scopes, dispatch_receiver_type, false);
                let callable_names = scopes.iter().flat_map(|s| s.callable_names().iter().copied()).collect();
                let classifier_names = scopes.iter().flat_map(|s| s.classifier_names().iter().copied()).collect();
                leak(TypeIntersectionScope { context, callable_names, classifier_names, functions: ScopeMap::new(), properties: ScopeMap::new() })
            }
        }
    }

    fn entry(&self, name: Name, kind: OverriddenKind) -> &'static IntersectionNameEntry {
        let map = match kind {
            OverriddenKind::Function => &self.functions,
            OverriddenKind::Property => &self.properties,
        };
        map.get_or_insert_with(name, || leak(IntersectionNameEntry { results: leak_slice(self.context.collect_intersection_results_for_callables(name, kind)) }))
    }

    /// `getDirectOverriddenSymbols`: results recorded for the symbol, plus those of its
    /// intersection override when computed.
    fn direct_overridden_symbols(&self, symbol: CallableSymbol, kind: OverriddenKind) -> SmallVec<[MemberWithBaseScope; 4]> {
        let mut out: SmallVec<[MemberWithBaseScope; 4]> = SmallVec::new();
        let functions_or_properties = match kind {
            OverriddenKind::Function => &self.functions,
            OverriddenKind::Property => &self.properties,
        };
        let lookup = |s: CallableSymbol, out: &mut SmallVec<[MemberWithBaseScope; 4]>| {
            if let Some(entry) = functions_or_properties.get(&s.name()) {
                for r in entry.results {
                    if r.chosen_symbol() == s {
                        out.extend(r.overridden_members().iter().copied());
                    }
                }
            }
        };
        lookup(symbol, &mut out);
        if let Some(io) = self.context.get_intersection_override_if_computed(symbol) {
            lookup(io.member, &mut out);
        }
        out
    }

    fn process_direct_overridden(&self, symbol: CallableSymbol, kind: OverriddenKind, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        for m in self.direct_overridden_symbols(symbol, kind) {
            if m.member == symbol {
                if process_direct_overridden_with_base_scope(m.base_scope, kind, symbol, processor).stop() {
                    return ProcessorAction::Stop;
                }
            } else if processor(m.member, m.base_scope).stop() {
                return ProcessorAction::Stop;
            }
        }
        ProcessorAction::Next
    }
}

impl FirScope for TypeIntersectionScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        // Important optimization: avoid creating cache keys for names that are definitely absent.
        if !self.callable_names.contains(&name) {
            return;
        }
        for r in self.entry(name, OverriddenKind::Function).results {
            processor(r.chosen_symbol());
        }
    }

    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if !self.callable_names.contains(&name) {
            return;
        }
        for r in self.entry(name, OverriddenKind::Property).results {
            processor(r.chosen_symbol());
        }
    }

    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        if !self.classifier_names.contains(&name) {
            return;
        }
        self.context.process_classifiers_by_name_with_substitution(name, processor);
    }
}

impl ContainingNamesAwareScope for TypeIntersectionScope {
    fn callable_names(&self) -> &NameSet {
        &self.callable_names
    }
    fn classifier_names(&self) -> &NameSet {
        &self.classifier_names
    }
}

impl TypeScope for TypeIntersectionScope {
    fn process_direct_overridden_functions_with_base_scope(&self, function: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        self.process_direct_overridden(function, OverriddenKind::Function, processor)
    }
    fn process_direct_overridden_properties_with_base_scope(&self, property: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        self.process_direct_overridden(property, OverriddenKind::Property, processor)
    }
    fn describe(&self) -> String {
        format!("Intersection of [{}]", self.context.scopes.iter().map(|s| s.describe()).collect::<Vec<_>>().join(", "))
    }
}
