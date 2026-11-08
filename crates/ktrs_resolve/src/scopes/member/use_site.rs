//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/impl/
//! {AbstractFirUseSiteMemberScope, FirClassUseSiteMemberScope}.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! The Kotlin class use-site scope. `JavaClassUseSiteMemberScope` (fir-jvm) overrides several
//! hooks of the abstract scope and is ported with the Java facade.

use smallvec::SmallVec;

use ktrs_sema::name::Name;
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol};

use super::concurrent::{leak, leak_slice, ScopeMap};
use super::intersection::{ResultOfIntersection, TypeIntersectionScopeContext};
use super::override_checker::{similar_functions_or_both_properties, OverrideChecker};
use super::session::ScopeSession;
use super::subst::ScopeSubstitutor;
use super::{
    default_type, is_static_raw, ClassifierSymbol, ContainingNamesAwareScope, FirScope, MemberWithBaseScope, NameSet, NamesAwareRef, OverriddenKind,
    ProcessorAction, ScopeRef, TypeScope,
};

type Results = &'static [&'static ResultOfIntersection];

/// Per-name members of the scope (`functions[name]`/`properties[name]`) with the direct
/// overridden results of the declared ones (`directOverriddenFunctions/Properties`).
struct MembersEntry {
    members: &'static [CallableSymbol],
    direct_overridden: &'static [(CallableSymbol, Results)],
}

/// `propertiesFromSupertypes[name]` + `fieldsFromSupertypes[name]`.
struct PropertiesFromSupertypes {
    properties: Results,
    fields: &'static [CallableSymbol],
}

/// `FirClassUseSiteMemberScope`.
pub struct ClassUseSiteMemberScope {
    pub class: ClassSymbol,
    ss: &'static ScopeSession,
    override_checker: &'static dyn OverrideChecker,
    super_type_scopes: &'static [ScopeRef],
    declared_member_scope: NamesAwareRef,
    supertype_scope_context: &'static TypeIntersectionScopeContext,
    callable_names: NameSet,
    classifier_names: NameSet,
    functions: ScopeMap<Name, &'static MembersEntry>,
    properties: ScopeMap<Name, &'static MembersEntry>,
    functions_from_supertypes: ScopeMap<Name, Results>,
    properties_from_supertypes: ScopeMap<Name, &'static PropertiesFromSupertypes>,
}

impl ClassUseSiteMemberScope {
    pub fn new(ss: &'static ScopeSession, class: ClassSymbol, super_type_scopes: Vec<ScopeRef>, declared_member_scope: NamesAwareRef) -> &'static ClassUseSiteMemberScope {
        let super_type_scopes = leak_slice(super_type_scopes);
        // The checker matching supertype intersections: platform rules first
        // (`FirIntersectionScopeOverrideChecker`), as `session.firOverrideChecker` is standard.
        let supertype_scope_context = TypeIntersectionScopeContext::new(ss, &ss.intersection_override_checker, super_type_scopes, default_type(class), true);
        let mut callable_names: NameSet = declared_member_scope.callable_names().clone();
        let mut classifier_names: NameSet = declared_member_scope.classifier_names().clone();
        for s in super_type_scopes {
            callable_names.extend(s.callable_names().iter().copied());
            classifier_names.extend(s.classifier_names().iter().copied());
        }
        leak(ClassUseSiteMemberScope {
            class,
            ss,
            override_checker: &ss.override_checker,
            super_type_scopes,
            declared_member_scope,
            supertype_scope_context,
            callable_names,
            classifier_names,
            functions: ScopeMap::new(),
            properties: ScopeMap::new(),
            functions_from_supertypes: ScopeMap::new(),
            properties_from_supertypes: ScopeMap::new(),
        })
    }

    pub fn super_type_scopes(&self) -> &'static [ScopeRef] {
        self.super_type_scopes
    }

    fn intern_results(results: Vec<ResultOfIntersection>) -> Results {
        leak_slice(results.into_iter().map(|r| leak(r) as &'static ResultOfIntersection).collect())
    }

    /// `getFunctionsFromSupertypesByName`.
    fn functions_from_supertypes_by_name(&self, name: Name) -> Results {
        self.functions_from_supertypes
            .get_or_insert_with(name, || Self::intern_results(self.supertype_scope_context.collect_intersection_results_for_callables(name, OverriddenKind::Function)))
    }

    /// `getPropertiesAndFieldsFromSupertypesByName`.
    fn properties_and_fields_from_supertypes_by_name(&self, name: Name) -> &'static PropertiesFromSupertypes {
        self.properties_from_supertypes.get_or_insert_with(name, || {
            let mut fields: Vec<CallableSymbol> = Vec::new();
            let mut grouped = self.supertype_scope_context.collect_members_grouped_by_scope(name, OverriddenKind::Property);
            // Only properties take part in intersections; fields are collected aside.
            for (_, members) in grouped.iter_mut() {
                members.retain(|s| match s.kind() {
                    // `is FirPropertySymbol` (synthetic overrides from Java supertypes included).
                    CallableKind::Property | CallableKind::SyntheticProperty => true,
                    CallableKind::Field => {
                        fields.push(*s);
                        false
                    }
                    _ => false,
                });
            }
            grouped.retain(|(_, m)| !m.is_empty());
            let properties = Self::intern_results(self.supertype_scope_context.convert_grouped_callables_to_intersection_results(grouped));
            leak(PropertiesFromSupertypes { properties, fields: leak_slice(fields) })
        })
    }

    /// `FirCallableSymbol.getOverridden(overrideCandidates)` (receiver: a supertype member).
    fn get_overridden(&self, base: CallableSymbol, override_candidates: &[CallableSymbol]) -> Option<CallableSymbol> {
        override_candidates.iter().copied().find(|c| similar_functions_or_both_properties(self.override_checker, *c, base))
    }

    /// `collectNonOverriddenDeclarations`.
    fn collect_non_overridden_declarations(&self, result: &'static ResultOfIntersection, explicitly_declared: &[CallableSymbol], destination: &mut Vec<CallableSymbol>) {
        match result {
            ResultOfIntersection::SingleMember { chosen_symbol, .. } => {
                // `isInvisible()` is always false for Kotlin classes (`isVisibleInCurrentClass`).
                if self.get_overridden(*chosen_symbol, explicitly_declared).is_none() {
                    destination.push(*chosen_symbol);
                }
            }
            ResultOfIntersection::NonTrivial { overridden_members, .. } => {
                // Some of the intersected symbols can be overridden and some not.
                let (visible_not_overridden, overridden_or_invisible): (Vec<MemberWithBaseScope>, Vec<MemberWithBaseScope>) =
                    overridden_members.iter().partition(|m| self.get_overridden(m.member, explicitly_declared).is_none());
                if overridden_or_invisible.is_empty() {
                    // Case 1: no intersected symbol is overridden.
                    destination.push(result.chosen_symbol());
                } else if !visible_not_overridden.is_empty() {
                    // Case 2: some are; a new intersection of the non-overridden ones.
                    let grouped = visible_not_overridden.iter().map(|m| (m.base_scope, SmallVec::from_elem(m.member, 1))).collect();
                    for r in self.supertype_scope_context.convert_grouped_callables_to_intersection_results(grouped) {
                        destination.push(leak(r).chosen_symbol());
                    }
                }
                // Case 3: all are overridden.
            }
        }
    }

    /// `collectDirectOverriddenForDeclared`.
    fn collect_direct_overridden_for_declared(
        &self,
        result: &'static ResultOfIntersection,
        declared: CallableSymbol,
        out: &mut Vec<&'static ResultOfIntersection>,
        is_overridden: &dyn Fn(CallableSymbol, CallableSymbol) -> bool,
    ) {
        match result {
            ResultOfIntersection::SingleMember { chosen_symbol, .. } => {
                if is_overridden(declared, *chosen_symbol) {
                    out.push(result);
                }
            }
            ResultOfIntersection::NonTrivial { overridden_members, .. } => {
                let (overridden, non_overridden): (Vec<MemberWithBaseScope>, Vec<MemberWithBaseScope>) =
                    overridden_members.iter().partition(|m| is_overridden(declared, m.member));
                if non_overridden.is_empty() {
                    out.push(result);
                } else if !overridden.is_empty() {
                    let grouped = overridden.iter().map(|m| (m.base_scope, SmallVec::from_elem(m.member, 1))).collect();
                    for r in self.supertype_scope_context.convert_grouped_callables_to_intersection_results(grouped) {
                        out.push(leak(r));
                    }
                }
            }
        }
    }

    /// `collectFunctions`: declared functions, then non-overridden ones from supertypes.
    fn collect_functions(&self, name: Name) -> MembersEntry {
        let mut destination: Vec<CallableSymbol> = Vec::new();
        let mut direct_overridden: Vec<(CallableSymbol, Results)> = Vec::new();
        let env = self.ss.env;
        let from_supertypes = self.functions_from_supertypes_by_name(name);
        // `collectDeclaredFunctions`.
        self.declared_member_scope.process_functions_by_name(name, &mut |symbol| {
            if is_static_raw(env, symbol) {
                return;
            }
            let mut out: Vec<&'static ResultOfIntersection> = Vec::new();
            for r in from_supertypes {
                self.collect_direct_overridden_for_declared(r, symbol, &mut out, &|declared, base| self.override_checker.is_overridden_function(declared, base));
            }
            direct_overridden.push((symbol, leak_slice(out)));
            destination.push(symbol);
        });
        let explicitly_declared = destination.clone();
        for r in from_supertypes {
            self.collect_non_overridden_declarations(r, &explicitly_declared, &mut destination);
        }
        MembersEntry { members: leak_slice(destination), direct_overridden: leak_slice(direct_overridden) }
    }

    /// `collectProperties`.
    fn collect_properties(&self, name: Name) -> MembersEntry {
        let mut destination: Vec<CallableSymbol> = Vec::new();
        let mut explicitly_declared: Vec<CallableSymbol> = Vec::new();
        let mut direct_overridden: Vec<(CallableSymbol, Results)> = Vec::new();
        let env = self.ss.env;
        let from_supertypes = self.properties_and_fields_from_supertypes_by_name(name);
        self.declared_member_scope.process_properties_by_name(name, &mut |symbol| {
            if is_static_raw(env, symbol) {
                return;
            }
            if symbol.kind() == CallableKind::Property {
                let mut out: Vec<&'static ResultOfIntersection> = Vec::new();
                for r in from_supertypes.properties {
                    self.collect_direct_overridden_for_declared(r, symbol, &mut out, &|declared, base| self.override_checker.is_overridden_property(declared, base));
                }
                direct_overridden.push((symbol, leak_slice(out)));
            }
            explicitly_declared.push(symbol);
            destination.push(symbol);
        });
        for r in from_supertypes.properties {
            self.collect_non_overridden_declarations(r, &explicitly_declared, &mut destination);
        }
        destination.extend(from_supertypes.fields.iter().copied());
        MembersEntry { members: leak_slice(destination), direct_overridden: leak_slice(direct_overridden) }
    }

    fn members(&self, name: Name, kind: OverriddenKind) -> &'static MembersEntry {
        match kind {
            OverriddenKind::Function => self.functions.get_or_insert_with(name, || leak(self.collect_functions(name))),
            OverriddenKind::Property => self.properties.get_or_insert_with(name, || leak(self.collect_properties(name))),
        }
    }

    /// `processDirectOverriddenMembersWithBaseScopeImpl` (requires prewarm).
    fn process_direct_overridden(&self, symbol: CallableSymbol, kind: OverriddenKind, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        let name = symbol.name();
        let entry = match kind {
            OverriddenKind::Function => self.functions.get(&name),
            OverriddenKind::Property => self.properties.get(&name),
        };
        let direct = entry.and_then(|e| e.direct_overridden.iter().find(|(s, _)| *s == symbol)).map(|(_, r)| *r);
        let results: SmallVec<[&'static ResultOfIntersection; 2]> = match direct {
            Some(results) => results.iter().copied().collect(),
            None => {
                let from_supertypes = match kind {
                    OverriddenKind::Function => self.functions_from_supertypes.get(&name),
                    OverriddenKind::Property => self.properties_from_supertypes.get(&name).map(|p| p.properties),
                };
                match from_supertypes.and_then(|rs| rs.iter().copied().find(|r| r.chosen_symbol() == symbol)) {
                    Some(r) => smallvec::smallvec![r],
                    None => return ProcessorAction::None,
                }
            }
        };
        for r in results {
            for m in r.overridden_members() {
                if processor(m.member, m.base_scope).stop() {
                    return ProcessorAction::Stop;
                }
            }
        }
        ProcessorAction::None
    }
}

impl FirScope for ClassUseSiteMemberScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        // Important optimization: avoid creating cache keys for names that are definitely absent.
        if !self.callable_names.contains(&name) {
            return;
        }
        for s in self.members(name, OverriddenKind::Function).members {
            processor(*s);
        }
    }

    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if !self.callable_names.contains(&name) {
            return;
        }
        for s in self.members(name, OverriddenKind::Property).members {
            processor(*s);
        }
    }

    /// Names without declared members are only inherited: their members are the chosen
    /// symbols of the (cached) supertype results, and their cache entries would hold nothing
    /// else (no direct overridden of declared members), so they are not cached here.
    fn process_callables_by_name_once(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if !self.callable_names.contains(&name) {
            return;
        }
        let cached = self.functions.get(&name).is_some() || self.properties.get(&name).is_some();
        // Asked by processing, not by name sets: synthesized members (value/data class
        // `equals`, ...) are not in the declared scope's names.
        let mut declared = false;
        if !cached {
            self.declared_member_scope.process_functions_by_name(name, &mut |_| declared = true);
            self.declared_member_scope.process_properties_by_name(name, &mut |_| declared = true);
        }
        if cached || declared {
            self.process_functions_by_name(name, processor);
            self.process_properties_by_name(name, processor);
            return;
        }
        // `collectFunctions` / `collectProperties` without declared members: every supertype
        // result is non-overridden (`collectNonOverriddenDeclarations`, case 1).
        for r in self.functions_from_supertypes_by_name(name) {
            processor(r.chosen_symbol());
        }
        let p = self.properties_and_fields_from_supertypes_by_name(name);
        for r in p.properties {
            processor(r.chosen_symbol());
        }
        for f in p.fields {
            processor(*f);
        }
    }

    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        if !self.classifier_names.contains(&name) {
            return;
        }
        let mut shadowed = false;
        self.declared_member_scope.process_classifiers_by_name_with_substitution(name, &mut |c, s| {
            shadowed = true;
            processor(c, s);
        });
        if !shadowed {
            self.supertype_scope_context.process_classifiers_by_name_with_substitution(name, processor);
        }
    }

    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared_member_scope.process_declared_constructors(processor);
    }
}

impl ContainingNamesAwareScope for ClassUseSiteMemberScope {
    fn callable_names(&self) -> &NameSet {
        &self.callable_names
    }
    fn classifier_names(&self) -> &NameSet {
        &self.classifier_names
    }
}

impl TypeScope for ClassUseSiteMemberScope {
    fn process_direct_overridden_functions_with_base_scope(&self, function: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        self.process_direct_overridden(function, OverriddenKind::Function, processor)
    }
    fn process_direct_overridden_properties_with_base_scope(&self, property: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        self.process_direct_overridden(property, OverriddenKind::Property, processor)
    }
    fn describe(&self) -> String {
        format!("Use site scope of {}", super::fir_class_id_string(self.class.class_id()))
    }
}
