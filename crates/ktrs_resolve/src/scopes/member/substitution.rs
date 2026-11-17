//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/impl/
//! FirClassSubstitutionScope.kt (with its `FirSubstitutionOverrideStorage`) from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! Substitution overrides are cached per scope (= per substitution scope key, as upstream's
//! storage is keyed by the scope key) and per original symbol.

use ktrs_sema::hir::Visibility;
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, SyntheticKind};
use ktrs_sema::types::TypeId;

use super::concurrent::{leak, ScopeMap};
use super::copy_type::DeferredReturnType;
use super::fake_override::{
    callable_id_for_substitution_override, create_copy_for_constructor, create_copy_for_field, create_copy_for_function, create_copy_for_property,
    create_new_type_parameters_and_substitutor, CopySpec, NewParameterType,
};
use super::override_checker::signature;
use super::session::ScopeSession;
use super::subst::ScopeSubstitutor;
use super::{
    containing_class_lookup_tag, dispatch_receiver_type, original_for_substitution_override, process_direct_overridden_with_base_scope, status, type_context,
    ClassifierSymbol, ContainingNamesAwareScope, FirScope, NameSet, OverriddenKind, ProcessorAction, ScopeRef, TypeScope,
};

/// `FirClassSubstitutionScope`.
pub struct ClassSubstitutionScope {
    ss: &'static ScopeSession,
    use_site_member_scope: ScopeRef,
    pub substitutor: ScopeSubstitutor,
    dispatch_receiver_type_for_substituted_members: TypeId,
    skip_private_members: bool,
    make_expect: bool,
    derived_class: ClassId,
    origin: SyntheticKind,
    new_owner_class_id: ClassId,
    /// `SubstitutionOverrideCache.overridesForFunctions/Variables/Constructors`.
    overrides: ScopeMap<CallableSymbol, CallableSymbol>,
}

impl ClassSubstitutionScope {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ss: &'static ScopeSession,
        use_site_member_scope: ScopeRef,
        substitutor: ScopeSubstitutor,
        dispatch_receiver_type_for_substituted_members: TypeId,
        skip_private_members: bool,
        make_expect: bool,
        derived_class: ClassId,
        origin: SyntheticKind,
    ) -> &'static ClassSubstitutionScope {
        let new_owner_class_id = dispatch_receiver_type_for_substituted_members
            .class_id()
            .unwrap_or_else(|| panic!("substitution scope for a non-class type {:?}", dispatch_receiver_type_for_substituted_members));
        leak(ClassSubstitutionScope {
            ss,
            use_site_member_scope,
            substitutor,
            dispatch_receiver_type_for_substituted_members,
            skip_private_members,
            make_expect,
            derived_class,
            origin,
            new_owner_class_id,
            overrides: ScopeMap::new(),
        })
    }

    fn override_of(&self, original: CallableSymbol) -> CallableSymbol {
        self.overrides.get_or_insert_with(original, || match original.kind() {
            CallableKind::Function => self.create_substitution_override_function(original),
            CallableKind::Constructor => self.create_substitution_override_constructor(original),
            // `FirSyntheticProperty` is a `FirProperty`.
            CallableKind::Property | CallableKind::SyntheticProperty => self.create_substitution_override_property(original),
            CallableKind::Field => self.create_substitution_override_field(original),
            k => panic!("symbol {k:?} {:?} is not overridable", original.data().id),
        })
    }

    /// `substituteDispatchReceiverType` (no DNN types here).
    fn substitute_dispatch_receiver_type(&self, t: TypeId, substitutor: &ScopeSubstitutor) -> Option<TypeId> {
        substitutor.substitute_or_null(type_context(self.ss.env), t).map(|t| t.lower_bound_if_flexible())
    }

    /// `createSubstitutedData`.
    fn create_substituted_data(&self, member: CallableSymbol) -> SubstitutedData {
        let env = self.ss.env;
        let ctx = type_context(env);
        let member_owner_class = if member.kind() == CallableKind::Constructor {
            member.data().return_type.get().and_then(|t| t.class_id())
        } else {
            containing_class_lookup_tag(member)
        };
        // `member.typeParameters`: a constructor has those its class declares.
        let type_parameters = crate::calls::symbol_utils::type_parameters(member, |c| env.class_symbol(c));
        let (new_type_parameters, substitutor) = create_new_type_parameters_and_substitutor(
            env,
            type_parameters,
            &self.substitutor,
            self.origin,
            self.dispatch_receiver_type_for_substituted_members.class_id() != member_owner_class,
        );
        let sig = signature(member);
        let new_receiver_type = sig.receiver.and_then(|r| substitutor.substitute_or_null(ctx, r));
        let new_dispatch_receiver_type = self.substitute_dispatch_receiver_type(self.dispatch_receiver_type_for_substituted_members, &substitutor);
        let (new_return_type, deferred) = match member.data().return_type.get() {
            Some(t) => (substitutor.substitute_or_null(ctx, *t), None),
            None => (None, Some(DeferredReturnType::Substitution { substitutor: substitutor.clone(), base: member })),
        };
        let new_parameter_types: Vec<Option<NewParameterType>> = sig
            .value_parameters
            .iter()
            .map(|p| {
                substitutor.substitute_or_null(ctx, p.ty).map(|ty| NewParameterType { ty, vararg_element: p.vararg_element.map(|e| substitutor.substitute_or_self(ctx, e)) })
            })
            .collect();
        let new_context_parameter_types: Vec<Option<TypeId>> = sig.context_parameters.iter().map(|p| substitutor.substitute_or_null(ctx, p.ty)).collect();
        let (explicit_backing_field_return_type, explicit_backing_field_deferred) = match super::explicit_backing_field_of(env, member) {
            Some(field) => match field.data().return_type.get() {
                Some(t) => (substitutor.substitute_or_null(ctx, *t), None),
                None => (None, Some(DeferredReturnType::Substitution { substitutor: substitutor.clone(), base: field })),
            },
            None => (None, None),
        };
        SubstitutedData {
            new_type_parameters,
            new_dispatch_receiver_type,
            new_receiver_type,
            new_return_type,
            deferred,
            new_parameter_types,
            new_context_parameter_types,
            explicit_backing_field_return_type,
            explicit_backing_field_deferred,
        }
    }

    fn is_unchanged(&self, data: &SubstitutedData) -> bool {
        data.new_receiver_type.is_none()
            && data.new_return_type.is_none()
            && data.new_parameter_types.iter().all(Option::is_none)
            && data.new_type_parameters.is_none()
            && data.deferred.is_none()
            && data.new_context_parameter_types.iter().all(Option::is_none)
            && data.explicit_backing_field_return_type.is_none()
            && data.explicit_backing_field_deferred.is_none()
    }

    fn spec(&self, original: CallableSymbol, data: SubstitutedData, id_class: Option<ClassId>, with_types: bool) -> CopySpec {
        let mut spec = CopySpec::new(self.origin, callable_id_for_substitution_override(original, id_class), original);
        spec.dispatch_receiver_type = Some(data.new_dispatch_receiver_type.unwrap_or(self.dispatch_receiver_type_for_substituted_members));
        spec.is_expect = self.make_expect;
        if with_types {
            spec.new_receiver_type = data.new_receiver_type;
            spec.new_context_parameter_types = Some(data.new_context_parameter_types);
            spec.new_parameter_types = Some(data.new_parameter_types);
            spec.new_return_type = data.new_return_type;
            spec.new_type_parameters = Some(data.new_type_parameters.unwrap_or_else(|| original.data().type_parameters.clone()));
            spec.deferred_return_type = data.deferred;
            spec.explicit_backing_field_return_type = data.explicit_backing_field_return_type;
            spec.explicit_backing_field_deferred_return_type = data.explicit_backing_field_deferred;
        }
        spec
    }

    fn skip(&self, member: CallableSymbol) -> bool {
        self.skip_private_members && status(member).visibility == Visibility::Private
    }

    /// `createSubstitutionOverrideFunction`.
    fn create_substitution_override_function(&self, original: CallableSymbol) -> CallableSymbol {
        if self.substitutor.is_empty() || self.skip(original) {
            return original;
        }
        let env = self.ss.env;
        let data = self.create_substituted_data(original);
        if self.is_unchanged(&data) {
            let receiver_changes = dispatch_receiver_type(env, original).and_then(|t| self.substitute_dispatch_receiver_type(t, &self.substitutor)).is_some();
            if receiver_changes {
                return create_copy_for_function(env, original, &self.spec(original, data, Some(self.new_owner_class_id), false));
            }
            return original;
        }
        create_copy_for_function(env, original, &self.spec(original, data, Some(self.new_owner_class_id), true))
    }

    /// `createSubstitutionOverrideProperty`.
    fn create_substitution_override_property(&self, original: CallableSymbol) -> CallableSymbol {
        if self.substitutor.is_empty() || self.skip(original) {
            return original;
        }
        let env = self.ss.env;
        let data = self.create_substituted_data(original);
        // Properties have no value parameters.
        if self.is_unchanged(&data) {
            let receiver_changes = dispatch_receiver_type(env, original).and_then(|t| self.substitute_dispatch_receiver_type(t, &self.substitutor)).is_some();
            if receiver_changes {
                return create_copy_for_property(env, original, &self.spec(original, data, Some(self.new_owner_class_id), false));
            }
            return original;
        }
        create_copy_for_property(env, original, &self.spec(original, data, Some(self.new_owner_class_id), true))
    }

    /// `createSubstitutionOverrideConstructor`.
    fn create_substitution_override_constructor(&self, original: CallableSymbol) -> CallableSymbol {
        if self.substitutor.is_empty() {
            return original;
        }
        let env = self.ss.env;
        let mut data = self.create_substituted_data(original);
        if data.new_return_type.is_none() && data.new_parameter_types.iter().all(Option::is_none) && data.new_type_parameters.is_none() && data.new_context_parameter_types.iter().all(Option::is_none) {
            return original;
        }
        // An inner class' constructor: its dispatch receiver is substituted like every other
        // type, instead of using `dispatchReceiverTypeForSubstitutedMembers`.
        let new_dispatch_receiver_type = original.data().dispatch_receiver_type.and_then(|t| self.substitute_dispatch_receiver_type(t, &self.substitutor));
        // Constructors' return types are expected to be non-flexible (i.e., non raw).
        data.new_return_type = data.new_return_type.map(|t| t.lower_bound_if_flexible());
        let mut spec = self.spec(original, data, None, true);
        spec.dispatch_receiver_type = new_dispatch_receiver_type;
        spec.copy_default_values = true;
        create_copy_for_constructor(env, original, &spec)
    }

    /// `createSubstitutionOverrideField`.
    fn create_substitution_override_field(&self, original: CallableSymbol) -> CallableSymbol {
        if self.substitutor.is_empty() || self.skip(original) {
            return original;
        }
        let Some(return_type) = original.data().return_type.get() else { return original };
        let Some(new_return_type) = self.substitutor.substitute_or_null(type_context(self.ss.env), *return_type) else { return original };
        let mut spec = CopySpec::new(self.origin, callable_id_for_substitution_override(original, Some(self.derived_class)), original);
        spec.dispatch_receiver_type = Some(self.dispatch_receiver_type_for_substituted_members);
        spec.new_return_type = Some(new_return_type);
        spec.mark_as_override = false;
        create_copy_for_field(self.ss.env, original, &spec)
    }

    /// `processDirectOverriddenWithBaseScope`.
    fn process_direct_overridden(&self, symbol: CallableSymbol, kind: OverriddenKind, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        match original_for_substitution_override(symbol) {
            Some(original) if self.overrides.get(&original).is_some() => {
                if processor(original, self.use_site_member_scope).stop() {
                    ProcessorAction::Stop
                } else {
                    ProcessorAction::None
                }
            }
            _ => process_direct_overridden_with_base_scope(self.use_site_member_scope, kind, symbol, processor),
        }
    }
}

struct SubstitutedData {
    new_type_parameters: Option<Box<[ktrs_sema::types::TypeParamId]>>,
    new_dispatch_receiver_type: Option<TypeId>,
    new_receiver_type: Option<TypeId>,
    new_return_type: Option<TypeId>,
    deferred: Option<DeferredReturnType>,
    new_parameter_types: Vec<Option<NewParameterType>>,
    new_context_parameter_types: Vec<Option<TypeId>>,
    /// `explicitBackingFieldReturnTypeData`: the substituted type of an explicit backing field,
    /// or its deferred substitution.
    explicit_backing_field_return_type: Option<TypeId>,
    explicit_backing_field_deferred: Option<DeferredReturnType>,
}

impl FirScope for ClassSubstitutionScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.use_site_member_scope.process_functions_by_name(name, &mut |original| processor(self.override_of(original)));
    }

    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.use_site_member_scope.process_properties_by_name(name, &mut |original| {
            let symbol = match original.kind() {
                CallableKind::Property | CallableKind::SyntheticProperty | CallableKind::Field => self.override_of(original),
                _ => original,
            };
            processor(symbol)
        });
    }

    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.use_site_member_scope.process_declared_constructors(&mut |original| processor(self.override_of(original)));
    }

    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        self.use_site_member_scope.process_classifiers_by_name_with_substitution(name, &mut |symbol, substitutor| {
            processor(symbol, &substitutor.chain(&self.substitutor));
        });
    }
}

impl ContainingNamesAwareScope for ClassSubstitutionScope {
    fn callable_names(&self) -> &NameSet {
        self.use_site_member_scope.callable_names()
    }
    fn classifier_names(&self) -> &NameSet {
        self.use_site_member_scope.classifier_names()
    }
}

impl TypeScope for ClassSubstitutionScope {
    fn process_direct_overridden_functions_with_base_scope(&self, function: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        self.process_direct_overridden(function, OverriddenKind::Function, processor)
    }
    fn process_direct_overridden_properties_with_base_scope(&self, property: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        self.process_direct_overridden(property, OverriddenKind::Property, processor)
    }
    fn describe(&self) -> String {
        format!("Substitution scope for [{}] for type {}", self.use_site_member_scope.describe(), crate::library::render::render_type(self.dispatch_receiver_type_for_substituted_members))
    }
}
