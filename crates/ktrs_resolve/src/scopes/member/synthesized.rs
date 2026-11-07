//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/impl/
//! FirClassAnySynthesizedMemberScope.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.
//!
//! Data and value classes get `equals`/`hashCode`/`toString` stubs unless they declare them or
//! inherit a final one from their superclass.

use ktrs_sema::hir::{Modality, Visibility};
use ktrs_sema::name::{known, CallableId, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableData, CallableKind, CallableSymbol, ClassSymbol, Origin, Signature, Status, SyntheticKind, ValueParam};
use ktrs_sema::typesystem::type_utils::standard_types;

use super::concurrent::leak;
use super::override_checker::{is_equals, is_hash_code, is_to_string};
use super::session::ScopeSession;
use super::subst::ScopeSubstitutor;
use super::{default_type, raw_status, ClassifierSymbol, ContainingNamesAwareScope, FirScope, NameSet, NamesAwareRef, ScopeRef};

/// `FirClassAnySynthesizedMemberScope`.
pub struct ClassAnySynthesizedMemberScope {
    ss: &'static ScopeSession,
    declared_member_scope: NamesAwareRef,
    class: ClassSymbol,
    origin_for_functions: SyntheticKind,
    super_klass_scope: Option<ScopeRef>,
}

impl ClassAnySynthesizedMemberScope {
    pub fn new(ss: &'static ScopeSession, declared_member_scope: NamesAwareRef, class: ClassSymbol, origin_for_functions: SyntheticKind) -> &'static ClassAnySynthesizedMemberScope {
        // `lookupSuperTypes(klass, lookupInterfaces = false, deep = false).firstOrNull()`.
        let super_klass_scope = ss.lookup_super_types(class, false).first().and_then(|t| ss.scope_for_supertype(*t, class));
        leak(ClassAnySynthesizedMemberScope { ss, declared_member_scope, class, origin_for_functions, super_klass_scope })
    }

    fn matches_some_any_member(&self, s: CallableSymbol, name: Name) -> bool {
        let env = self.ss.env;
        match name {
            known::HASH_CODE => is_hash_code(env, s),
            known::TO_STRING => is_to_string(env, s),
            _ => is_equals(env, s),
        }
    }

    /// `generateSyntheticFunctionByName` (cached in the session: `FirSynthesizedStorage`).
    fn synthesized_function(&self, name: Name) -> CallableSymbol {
        self.ss.synthesized.get_or_insert_with((self.class, name), || {
            let types = standard_types();
            let mut data = CallableData::new(
                CallableKind::Function,
                CallableId::member(self.class.class_id(), name),
                Origin::Synthetic { session: self.ss.env.session_id(), kind: self.origin_for_functions },
            );
            data.dispatch_receiver_type = Some(default_type(self.class));
            // kotlin.Any is compiled in FULL mode, so overrides of Any functions are must-use.
            let mut flags = sf::RETURN_VALUE_MUST_USE;
            let (value_parameters, return_type) = match name {
                known::EQUALS => {
                    flags |= sf::OPERATOR;
                    let other = ValueParam {
                        name: Name::identifier("other"),
                        ty: types.nullable_any,
                        vararg_element: None,
                        has_default: false,
                        is_crossinline: false,
                        is_noinline: false,
                        symbol: None,
                    };
                    (smallvec::smallvec![other], types.boolean)
                }
                known::HASH_CODE => (smallvec::SmallVec::new(), types.int),
                known::TO_STRING => (smallvec::SmallVec::new(), types.string),
                n => panic!("no synthesized Any member {n:?}"),
            };
            data.status.set(Status { visibility: Visibility::Public, modality: Modality::Open, flags }).expect("fresh symbol");
            data.signature.set(Signature { receiver: None, context_parameters: smallvec::SmallVec::new(), value_parameters }).expect("fresh symbol");
            data.return_type.set(return_type).expect("fresh symbol");
            CallableSymbol::alloc(data)
        })
    }
}

impl FirScope for ClassAnySynthesizedMemberScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if !matches!(name, known::HASH_CODE | known::EQUALS | known::TO_STRING) {
            self.declared_member_scope.process_functions_by_name(name, processor);
            return;
        }
        let mut synthesized_function_is_needed = true;
        self.declared_member_scope.process_functions_by_name(name, &mut |from_declared_scope| {
            if self.matches_some_any_member(from_declared_scope, name) {
                synthesized_function_is_needed = false;
            }
            processor(from_declared_scope);
        });
        if !synthesized_function_is_needed {
            return;
        }
        if let Some(super_scope) = self.super_klass_scope {
            let env = self.ss.env;
            super_scope.process_functions_by_name(name, &mut |from_super_type| {
                if synthesized_function_is_needed && raw_status(env, from_super_type).modality == Some(Modality::Final) && self.matches_some_any_member(from_super_type, name) {
                    synthesized_function_is_needed = false;
                }
            });
        }
        if !synthesized_function_is_needed {
            return;
        }
        processor(self.synthesized_function(name));
    }

    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared_member_scope.process_properties_by_name(name, processor);
    }

    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        self.declared_member_scope.process_classifiers_by_name_with_substitution(name, processor);
    }

    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared_member_scope.process_declared_constructors(processor);
    }
}

impl ContainingNamesAwareScope for ClassAnySynthesizedMemberScope {
    fn callable_names(&self) -> &NameSet {
        self.declared_member_scope.callable_names()
    }
    fn classifier_names(&self) -> &NameSet {
        self.declared_member_scope.classifier_names()
    }
}
