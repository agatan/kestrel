//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/impl/
//! FirDelegatedMemberScope.kt and compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/scopes/jvm/
//! FirJvmDelegatedMembersFilter.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust.
//!
//! Members implemented by delegation (`class C : I by d`). A delegate field is identified by
//! the index of its supertype in the class header (`ClassDecl::delegate_fields`); its type is
//! the resolved supertype at that index. Delegated copies are created once per name (upstream
//! creates them on every call; the use-site scope calls once per name).

use rustc_hash::FxHashSet;

use ktrs_sema::hir::{Modality, Visibility};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol, SyntheticKind};
use ktrs_sema::types::TypeId;

use super::concurrent::{leak, leak_slice, ScopeMap, ShardedMap};
use super::copy_type::CallableCopyTypeCalculator;
use super::fake_override::{create_copy_for_function, create_copy_for_property, CopySpec, DelegatedWrapperData};
use super::override_checker::{is_method_of_any, OverrideChecker};
use super::session::ScopeSession;
use super::subst::ScopeSubstitutor;
use super::{
    default_type, raw_status, status, unwrap_fake_overrides, ClassifierSymbol, ContainingNamesAwareScope, FirScope, NameSet, NamesAwareRef, ScopeRef,
};

/// A delegate field: `$$delegate_<index>` of type `delegated_type`.
#[derive(Clone, Copy, Debug)]
pub struct DelegateField {
    pub index: u32,
    pub delegated_type: TypeId,
}

/// `FirDelegatedMemberScope`.
pub struct DelegatedMemberScope {
    ss: &'static ScopeSession,
    containing_class: ClassSymbol,
    declared_member_scope: NamesAwareRef,
    delegate_fields: &'static [DelegateField],
    dispatch_receiver_type: TypeId,
    callable_names: NameSet,
    classifier_names: NameSet,
    functions: ScopeMap<Name, &'static [CallableSymbol]>,
    properties: ScopeMap<Name, &'static [CallableSymbol]>,
}

impl DelegatedMemberScope {
    pub fn new(ss: &'static ScopeSession, containing_class: ClassSymbol, declared_member_scope: NamesAwareRef, delegate_fields: Vec<DelegateField>) -> &'static DelegatedMemberScope {
        let delegate_fields = leak_slice(delegate_fields);
        let mut callable_names = declared_member_scope.callable_names().clone();
        let mut classifier_names = declared_member_scope.classifier_names().clone();
        for f in delegate_fields {
            if let Some(scope) = Self::build_scope(ss, f) {
                callable_names.extend(scope.callable_names().iter().copied());
                classifier_names.extend(scope.classifier_names().iter().copied());
            }
        }
        leak(DelegatedMemberScope {
            ss,
            containing_class,
            declared_member_scope,
            delegate_fields,
            dispatch_receiver_type: default_type(containing_class),
            callable_names,
            classifier_names,
            functions: ScopeMap::new(),
            properties: ScopeMap::new(),
        })
    }

    fn build_scope(ss: &'static ScopeSession, field: &DelegateField) -> Option<ScopeRef> {
        ss.type_scope(field.delegated_type, CallableCopyTypeCalculator::CalculateDeferredWhenPossible)
    }

    fn checker(&self) -> &dyn OverrideChecker {
        &self.ss.override_checker
    }

    fn spec(&self, original: CallableSymbol, field: &DelegateField) -> CopySpec {
        let class_id: ClassId = self.containing_class.class_id();
        let mut spec = CopySpec::new(SyntheticKind::Delegated, ktrs_sema::name::CallableId::member(class_id, original.name()), original);
        spec.dispatch_receiver_type = Some(self.dispatch_receiver_type);
        spec.new_modality = Some(Modality::Open);
        spec.delegated = Some(DelegatedWrapperData { wrapped: original, containing_class: class_id, delegate_field_index: field.index });
        spec
    }

    /// `collectFunctionsFromSpecificField`.
    fn collect_functions_from_specific_field(&self, field: &DelegateField, name: Name, declared: &[CallableSymbol], result: &mut Vec<CallableSymbol>, seen_signatures: &mut FxHashSet<CallableSymbol>) {
        let Some(scope) = Self::build_scope(self.ss, field) else { return };
        let env = self.ss.env;
        scope.process_functions_by_name(name, &mut |original| {
            let st = status(original);
            // KT-6014: abstract members of `Any` redeclared in an interface still need delegation.
            if is_method_of_any(env, original) && st.modality != Modality::Abstract {
                return;
            }
            if st.modality == Modality::Final || st.visibility == Visibility::Private {
                return;
            }
            if should_not_generate_delegated_member(original) {
                return;
            }
            if declared.iter().any(|d| self.checker().is_overridden_function(*d, original)) {
                return;
            }
            if let Some(existing) = result.iter().copied().find(|it| self.checker().is_overridden_function(*it, original)) {
                // `multipleDelegatesWithTheSameSignature = true`.
                seen_signatures.insert(existing);
                return;
            }
            result.push(create_copy_for_function(env, original, &self.spec(original, field)));
        });
    }

    /// `collectPropertiesFromSpecificField`.
    fn collect_properties_from_specific_field(&self, field: &DelegateField, name: Name, declared: &[CallableSymbol], result: &mut Vec<CallableSymbol>, seen_signatures: &mut FxHashSet<CallableSymbol>) {
        let Some(scope) = Self::build_scope(self.ss, field) else { return };
        let env = self.ss.env;
        scope.process_properties_by_name(name, &mut |original| {
            if original.kind() != CallableKind::Property {
                return;
            }
            // Final modality and private visibility never require status resolution: the raw
            // status is enough (there is a potential status -> status dependency here).
            let raw = raw_status(env, original);
            if raw.modality == Some(Modality::Final) || raw.visibility == Some(Visibility::Private) {
                return;
            }
            if should_not_generate_delegated_member(original) {
                return;
            }
            if declared.iter().any(|d| d.kind() == CallableKind::Property && self.checker().is_overridden_property(*d, original)) {
                return;
            }
            if let Some(existing) = result.iter().copied().find(|it| self.checker().is_overridden_property(*it, original)) {
                seen_signatures.insert(existing);
                return;
            }
            result.push(create_copy_for_property(env, original, &self.spec(original, field)));
        });
    }

    fn delegated_functions(&self, name: Name) -> &'static [CallableSymbol] {
        self.functions.get_or_insert_with(name, || {
            let mut declared = Vec::new();
            self.declared_member_scope.process_functions_by_name(name, &mut |s| declared.push(s));
            let mut result = Vec::new();
            let mut multiple = FxHashSet::default();
            for f in self.delegate_fields {
                self.collect_functions_from_specific_field(f, name, &declared, &mut result, &mut multiple);
            }
            record_multiple_delegates(multiple);
            leak_slice(result)
        })
    }

    fn delegated_properties(&self, name: Name) -> &'static [CallableSymbol] {
        self.properties.get_or_insert_with(name, || {
            let mut declared = Vec::new();
            self.declared_member_scope.process_properties_by_name(name, &mut |s| declared.push(s));
            let mut result = Vec::new();
            let mut multiple = FxHashSet::default();
            for f in self.delegate_fields {
                self.collect_properties_from_specific_field(f, name, &declared, &mut result, &mut multiple);
            }
            record_multiple_delegates(multiple);
            leak_slice(result)
        })
    }
}

static MULTIPLE_DELEGATES: std::sync::LazyLock<ShardedMap<CallableSymbol, ()>> = std::sync::LazyLock::new(ShardedMap::new);

fn record_multiple_delegates(symbols: FxHashSet<CallableSymbol>) {
    for s in symbols {
        MULTIPLE_DELEGATES.insert_if_absent(s, ());
    }
}

/// `multipleDelegatesWithTheSameSignature` of a delegated member.
pub fn multiple_delegates_with_the_same_signature(s: CallableSymbol) -> bool {
    MULTIPLE_DELEGATES.get(&s).is_some()
}

/// `FirJvmDelegatedMembersFilter.shouldNotGenerateDelegatedMember` (KT-18324: no delegation to
/// Java default methods).
fn should_not_generate_delegated_member(member_from_super_interface: CallableSymbol) -> bool {
    let original = unwrap_fake_overrides(member_from_super_interface);
    let d = original.data();
    let modality = d.status.get().map(|s| s.modality);
    let has_annotation = |id: ClassId| d.annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id == id));
    let jvm_default = ClassId::top_level(FqName::parse("kotlin.jvm"), Name::identifier("JvmDefault"));
    let platform_dependent = ClassId::top_level(FqName::parse("kotlin.internal"), Name::identifier("PlatformDependent"));
    (d.origin.is_java() && modality != Some(Modality::Abstract))
        || has_annotation(jvm_default)
        || (modality != Some(Modality::Abstract) && has_annotation(platform_dependent))
}

impl FirScope for DelegatedMemberScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared_member_scope.process_functions_by_name(name, processor);
        for s in self.delegated_functions(name) {
            processor(*s);
        }
    }

    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared_member_scope.process_properties_by_name(name, processor);
        for s in self.delegated_properties(name) {
            processor(*s);
        }
    }

    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        self.declared_member_scope.process_classifiers_by_name_with_substitution(name, processor);
    }

    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared_member_scope.process_declared_constructors(processor);
    }
}

impl ContainingNamesAwareScope for DelegatedMemberScope {
    fn callable_names(&self) -> &NameSet {
        &self.callable_names
    }
    fn classifier_names(&self) -> &NameSet {
        &self.classifier_names
    }
}
