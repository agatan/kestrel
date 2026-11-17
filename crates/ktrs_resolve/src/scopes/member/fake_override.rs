//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/impl/
//! FirFakeOverrideGenerator.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Callable copies (substitution overrides, intersection overrides, delegated members) are new
//! symbols with `Origin::Synthetic` of the use-site session, `original` pointing to the copied
//! declaration, an explicit `dispatch_receiver_type`, a status copied from the base (whose
//! status must be resolved), and a substituted signature. Data FIR keeps in declaration
//! attributes that has no field in `CallableData` lives in [`CopyExtras`].
//!
//! Deviations: value parameters of copies get no symbols; annotations are copied only when the
//! base's annotations are already resolved (consumers fall back to `original`); explicit
//! backing fields (an experimental feature) are not copied.

use std::sync::LazyLock;

use smallvec::SmallVec;

use ktrs_sema::hir::{Modality, Visibility};
use ktrs_sema::name::{CallableId, ClassId, Name};
use ktrs_sema::symbols::{
    status_flags as sf, CallableData, CallableKind, CallableSymbol, Origin, PropertyAccessors, Signature, Status, SyntheticKind, TypeParamData,
    TypeParamOwner, ValueParam,
};
use ktrs_sema::types::{TypeId, TypeParamId};

use super::concurrent::{leak, ShardedMap};
use super::copy_type::{init_setter_signature, DeferredReturnType};
use super::override_checker::signature;
use super::subst::ScopeSubstitutor;
use super::{type_context, ScopeEnv};

/// `DelegatedWrapperData`.
#[derive(Clone, Copy, Debug)]
pub struct DelegatedWrapperData {
    /// The member of the delegate's type (`wrapped`).
    pub wrapped: CallableSymbol,
    pub containing_class: ClassId,
    /// Index of the delegated supertype in the class header (the delegate field
    /// `$$delegate_<index>`).
    pub delegate_field_index: u32,
}

/// Declaration attributes of callable copies without a `CallableData` field.
#[derive(Debug, Default)]
pub struct CopyExtras {
    /// `deferredCallableCopyReturnType`.
    pub deferred_return_type: Option<DeferredReturnType>,
    /// `FirIntersectionCallableSymbol.containsMultipleNonSubsumed`.
    pub contains_multiple_non_subsumed: bool,
    /// `delegatedWrapperData`.
    pub delegated: Option<DelegatedWrapperData>,
}

static COPY_EXTRAS: LazyLock<ShardedMap<CallableSymbol, &'static CopyExtras>> = LazyLock::new(ShardedMap::new);

/// Extras of a callable copy (`None` for declarations and trivial copies).
pub fn copy_extras(symbol: CallableSymbol) -> Option<&'static CopyExtras> {
    COPY_EXTRAS.get(&symbol)
}

/// A replacement type of a value parameter of a copy (`newParameterTypes` entry).
#[derive(Clone, Copy, Debug)]
pub struct NewParameterType {
    pub ty: TypeId,
    pub vararg_element: Option<TypeId>,
}

/// Arguments of `createCopyForFir*` (`null` = keep the base's).
#[derive(Clone, Debug)]
pub struct CopySpec {
    pub kind: SyntheticKind,
    pub id: CallableId,
    /// `newDispatchReceiverType`.
    pub dispatch_receiver_type: Option<TypeId>,
    pub is_expect: bool,
    pub new_modality: Option<Modality>,
    pub new_visibility: Option<Visibility>,
    pub new_setter_visibility: Option<Visibility>,
    pub mark_as_override: bool,
    pub new_receiver_type: Option<TypeId>,
    pub new_context_parameter_types: Option<Vec<Option<TypeId>>>,
    pub new_parameter_types: Option<Vec<Option<NewParameterType>>>,
    pub new_return_type: Option<TypeId>,
    /// `newTypeParameters` (the substituted copies, created by
    /// [`create_new_type_parameters_and_substitutor`]).
    pub new_type_parameters: Option<Box<[TypeParamId]>>,
    pub deferred_return_type: Option<DeferredReturnType>,
    /// `originalForSubstitutionOverride` / `originalForIntersectionOverride` / the delegated
    /// member.
    pub original: CallableSymbol,
    pub intersections: Box<[CallableSymbol]>,
    pub contains_multiple_non_subsumed: bool,
    pub delegated: Option<DelegatedWrapperData>,
    pub copy_default_values: bool,
    /// `explicitBackingFieldNewReturnType` / `explicitBackingFieldCopySubstitutionForTypeUpdater`
    /// (`null` = the base field's type).
    pub explicit_backing_field_return_type: Option<TypeId>,
    pub explicit_backing_field_deferred_return_type: Option<DeferredReturnType>,
    /// `baseBackingField` (`null` = the base property's explicit backing field).
    pub base_backing_field: Option<CallableSymbol>,
}

impl CopySpec {
    pub fn new(kind: SyntheticKind, id: CallableId, original: CallableSymbol) -> CopySpec {
        CopySpec {
            kind,
            id,
            dispatch_receiver_type: None,
            is_expect: original.data().status.get().is_some_and(|s| s.has(sf::EXPECT)),
            new_modality: None,
            new_visibility: None,
            new_setter_visibility: None,
            mark_as_override: true,
            new_receiver_type: None,
            new_context_parameter_types: None,
            new_parameter_types: None,
            new_return_type: None,
            new_type_parameters: None,
            deferred_return_type: None,
            original,
            intersections: Box::new([]),
            contains_multiple_non_subsumed: false,
            delegated: None,
            copy_default_values: false,
            explicit_backing_field_return_type: None,
            explicit_backing_field_deferred_return_type: None,
            base_backing_field: None,
        }
    }
}

/// `checkStatusIsResolved`.
fn resolved_status(member: CallableSymbol) -> Status {
    match member.data().status.get() {
        Some(s) => *s,
        None => panic!(
            "Status should be resolved for a declaration to create its fake override, otherwise the status of the fake override will never be resolved. The status was unresolved for {:?}",
            member.data().id
        ),
    }
}

/// `FirDeclarationStatus.copy(visibility, modality, isExpect, isOverride)`.
fn copy_status(base: Status, visibility: Option<Visibility>, modality: Option<Modality>, is_expect: bool, is_override: Option<bool>) -> Status {
    let mut flags = base.flags & !sf::EXPECT;
    if is_expect {
        flags |= sf::EXPECT;
    }
    if let Some(o) = is_override {
        flags = if o { flags | sf::OVERRIDE } else { flags & !sf::OVERRIDE };
    }
    Status { visibility: visibility.unwrap_or(base.visibility), modality: modality.unwrap_or(base.modality), flags }
}

fn copy_value_param(p: &ValueParam, new: Option<NewParameterType>, copy_default_values: bool) -> ValueParam {
    ValueParam {
        name: p.name,
        ty: new.map(|n| n.ty).unwrap_or(p.ty),
        vararg_element: match new {
            Some(n) => n.vararg_element,
            None => p.vararg_element,
        },
        has_default: p.has_default && copy_default_values,
        is_crossinline: p.is_crossinline,
        is_noinline: p.is_noinline,
        symbol: None,
    }
}

/// Allocates a copy and its extras. `type_parameters` get the new symbol as owner when they
/// are fresh copies.
fn alloc_copy(env: &dyn ScopeEnv, kind: CallableKind, spec: &CopySpec, status: Status, type_parameters: Box<[TypeParamId]>, owns_type_parameters: bool) -> CallableSymbol {
    let mut data = CallableData::new(kind, spec.id, Origin::Synthetic { session: env.session_id(), kind: spec.kind });
    // The dispatch receiver of an inner class's constructor is the outer instance; its class
    // stays the constructed one.
    data.dispatch_class = if kind == CallableKind::Constructor { spec.id.class } else { spec.dispatch_receiver_type.and_then(|t| t.class_id()).or(spec.id.class) };
    data.dispatch_receiver_type = spec.dispatch_receiver_type;
    data.type_parameters = type_parameters;
    data.original = Some(spec.original);
    data.intersections = spec.intersections.clone().into();
    data.status.set(status).expect("fresh symbol");
    if let Some(a) = spec.original.data().annotations.get() {
        data.annotations.set(a.clone()).expect("fresh symbol");
    }
    let symbol = CallableSymbol::alloc(data);
    if owns_type_parameters {
        for tp in symbol.data().type_parameters.iter() {
            tp.data().owner.set(TypeParamOwner::Callable(symbol)).expect("type parameter copy owned twice");
        }
    }
    symbol
}

fn register_extras(symbol: CallableSymbol, deferred: Option<DeferredReturnType>, spec: &CopySpec) {
    if deferred.is_none() && !spec.contains_multiple_non_subsumed && spec.delegated.is_none() {
        return;
    }
    COPY_EXTRAS.insert_if_absent(
        symbol,
        leak(CopyExtras { deferred_return_type: deferred, contains_multiple_non_subsumed: spec.contains_multiple_non_subsumed, delegated: spec.delegated }),
    );
}

/// Signature/return-type part of `configureAnnotationsTypeParametersAndSignature`: decides the
/// type parameters and the final replacement types.
struct ConfiguredSignature {
    type_parameters: Box<[TypeParamId]>,
    owns_type_parameters: bool,
    receiver: Option<TypeId>,
    context_parameter_types: Option<Vec<Option<TypeId>>>,
    parameter_types: Option<Vec<Option<NewParameterType>>>,
    return_type: Option<TypeId>,
    deferred: Option<DeferredReturnType>,
}

fn configure_type_parameters_and_signature(env: &dyn ScopeEnv, base: CallableSymbol, spec: &CopySpec) -> ConfiguredSignature {
    let base_data = base.data();
    let base_sig = signature(base);
    let base_tps = &base_data.type_parameters;
    if !base_tps.is_empty() && spec.new_type_parameters.is_none() {
        // Copy the type parameters even without a substitution (each declaration owns its own).
        let (copied, substitutor) = create_new_type_parameters_and_substitutor(env, base_tps, &ScopeSubstitutor::EMPTY, spec.kind, true);
        let copied = copied.expect("forced type parameter recreation");
        let ctx = type_context(env);
        let parameter_types = base_sig
            .value_parameters
            .iter()
            .map(|p| {
                substitutor.substitute_or_null(ctx, p.ty).map(|ty| NewParameterType {
                    ty,
                    vararg_element: p.vararg_element.map(|e| substitutor.substitute_or_self(ctx, e)),
                })
            })
            .collect();
        // `substituteReceiverAndReturnType`.
        let receiver = spec
            .new_receiver_type
            .and_then(|t| substitutor.substitute_or_null(ctx, t))
            .or_else(|| base_sig.receiver.and_then(|t| substitutor.substitute_or_null(ctx, t)));
        let context_parameter_types = match &spec.new_context_parameter_types {
            Some(types) => types.iter().map(|t| t.and_then(|t| substitutor.substitute_or_null(ctx, t))).collect(),
            None => base_sig.context_parameters.iter().map(|p| substitutor.substitute_or_null(ctx, p.ty)).collect(),
        };
        let (return_type, deferred) = match spec.new_return_type {
            Some(t) => (substitutor.substitute_or_null(ctx, t), None),
            None => match base_data.return_type.get() {
                Some(t) => (substitutor.substitute_or_null(ctx, *t), None),
                None => (None, Some(DeferredReturnType::Substitution { substitutor: substitutor.clone(), base })),
            },
        };
        return ConfiguredSignature {
            type_parameters: copied,
            owns_type_parameters: true,
            receiver,
            context_parameter_types: Some(context_parameter_types),
            parameter_types: Some(parameter_types),
            return_type,
            deferred,
        };
    }
    let (type_parameters, owns) = match &spec.new_type_parameters {
        Some(tps) => (tps.clone(), tps.as_ref() != base_tps.as_ref()),
        None => (Box::new([]) as Box<[TypeParamId]>, false),
    };
    ConfiguredSignature {
        type_parameters,
        owns_type_parameters: owns,
        receiver: spec.new_receiver_type,
        context_parameter_types: spec.new_context_parameter_types.clone(),
        parameter_types: spec.new_parameter_types.clone(),
        return_type: spec.new_return_type,
        deferred: spec.deferred_return_type.clone(),
    }
}

/// `configureAnnotationsAndSignature`: the final signature and return type of a copy.
fn build_signature(base: CallableSymbol, c: &ConfiguredSignature, copy_default_values: bool, with_value_parameters: bool) -> (Signature, Option<TypeId>, Option<DeferredReturnType>) {
    let base_sig = signature(base);
    let deferred = c.deferred.clone().or_else(|| {
        base.data().return_type.get().is_none().then(|| DeferredReturnType::Substitution { substitutor: ScopeSubstitutor::EMPTY, base })
    });
    let return_type = if deferred.is_some() { None } else { Some(c.return_type.unwrap_or_else(|| *base.data().return_type.get().expect("checked above"))) };
    let value_parameters = if with_value_parameters {
        base_sig
            .value_parameters
            .iter()
            .enumerate()
            .map(|(i, p)| copy_value_param(p, c.parameter_types.as_ref().and_then(|t| t[i]), copy_default_values))
            .collect()
    } else {
        SmallVec::new()
    };
    let context_parameters = base_sig
        .context_parameters
        .iter()
        .enumerate()
        .map(|(i, p)| copy_value_param(p, c.context_parameter_types.as_ref().and_then(|t| t[i]).map(|ty| NewParameterType { ty, vararg_element: None }), false))
        .collect();
    let receiver = base_sig.receiver.map(|r| c.receiver.unwrap_or(r));
    (Signature { receiver, context_parameters, value_parameters }, return_type, deferred)
}

/// `createCopyForFirFunction`.
pub fn create_copy_for_function(env: &dyn ScopeEnv, base: CallableSymbol, spec: &CopySpec) -> CallableSymbol {
    let base_status = resolved_status(base);
    let configured = configure_type_parameters_and_signature(env, base, spec);
    let (sig, return_type, deferred) = build_signature(base, &configured, spec.copy_default_values, true);
    let status = copy_status(base_status, spec.new_visibility, spec.new_modality, spec.is_expect, Some(spec.mark_as_override || base_status.has(sf::OVERRIDE)));
    let symbol = alloc_copy(env, CallableKind::Function, spec, status, configured.type_parameters, configured.owns_type_parameters);
    finish(symbol, sig, return_type);
    register_extras(symbol, deferred, spec);
    symbol
}

/// `createCopyForFirConstructor` (default values are copied: constructors override nothing).
pub fn create_copy_for_constructor(env: &dyn ScopeEnv, base: CallableSymbol, spec: &CopySpec) -> CallableSymbol {
    let base_status = resolved_status(base);
    let configured = configure_type_parameters_and_signature(env, base, spec);
    let (sig, return_type, deferred) = build_signature(base, &configured, true, true);
    let status = copy_status(base_status, None, None, spec.is_expect, None);
    let symbol = alloc_copy(env, CallableKind::Constructor, spec, status, configured.type_parameters, configured.owns_type_parameters);
    finish(symbol, sig, return_type);
    register_extras(symbol, deferred, spec);
    symbol
}

/// `createCopyForFirProperty` (with copies of the accessors, `buildCopyIfNeeded`: always
/// needed for substitution/intersection overrides and delegated members).
pub fn create_copy_for_property(env: &dyn ScopeEnv, base: CallableSymbol, spec: &CopySpec) -> CallableSymbol {
    let base_status = resolved_status(base);
    let configured = configure_type_parameters_and_signature(env, base, spec);
    let (sig, return_type, deferred) = build_signature(base, &configured, false, false);
    let status = copy_status(base_status, spec.new_visibility, spec.new_modality, spec.is_expect, Some(true));
    let symbol = alloc_copy(env, CallableKind::Property, spec, status, configured.type_parameters, configured.owns_type_parameters);
    finish(symbol, sig, return_type);
    let base_accessors = base.data().accessors.get().copied().unwrap_or_default();
    let accessor = |base_accessor: CallableSymbol, visibility: Option<Visibility>| -> CallableSymbol {
        let accessor_status = resolved_status(base_accessor);
        let mut accessor_spec = spec.clone();
        accessor_spec.id = CallableId { name: base_accessor.name(), ..spec.id };
        accessor_spec.original = base_accessor;
        accessor_spec.intersections = Box::new([]);
        let st = copy_status(accessor_status, visibility.or(Some(accessor_status.visibility)), spec.new_modality, spec.is_expect, Some(true));
        alloc_copy(env, CallableKind::PropertyAccessor, &accessor_spec, st, Box::new([]), false)
    };
    let getter = base_accessors.getter.map(|g| {
        let g = accessor(g, spec.new_visibility);
        g.data().signature.set(Signature::default()).expect("fresh symbol");
        if let Some(t) = return_type {
            g.data().return_type.set(t).expect("fresh symbol");
        }
        g
    });
    let setter = base_accessors.setter.map(|s| {
        let s = accessor(s, spec.new_setter_visibility);
        s.data().return_type.set(*s.data().original.and_then(|o| o.data().return_type.get()).unwrap_or(&ktrs_sema::typesystem::type_utils::standard_types().unit)).expect("fresh symbol");
        if let Some(t) = return_type {
            init_setter_signature(s, t);
        }
        s
    });
    // `backingField = (baseBackingField ?: baseProperty.getExplicitBackingField())?.let { ... }`:
    // the field's own status and no receiver (`updateReceiver = false`).
    let backing_field = spec.base_backing_field.or_else(|| super::explicit_backing_field_of(env, base)).map(|field| copy_backing_field(env, field, spec));
    symbol.data().accessors.set(PropertyAccessors { getter, setter, backing_field }).expect("fresh symbol");
    register_extras(symbol, deferred, spec);
    symbol
}

/// The `buildBackingField { ... }` of `createCopyForFirProperty`: a copy of an explicit backing
/// field with the field's own status, no receiver (`updateReceiver = false`) and the type
/// `explicitBackingFieldNewReturnType` (or its deferred substitution, or the base field's).
fn copy_backing_field(env: &dyn ScopeEnv, field: CallableSymbol, spec: &CopySpec) -> CallableSymbol {
    let mut field_spec = spec.clone();
    field_spec.id = CallableId { name: field.name(), ..spec.id };
    field_spec.original = field;
    field_spec.intersections = Box::new([]);
    field_spec.contains_multiple_non_subsumed = false;
    field_spec.delegated = None;
    let symbol = alloc_copy(env, CallableKind::Field, &field_spec, resolved_status(field), Box::new([]), false);
    symbol.data().signature.set(Signature::default()).expect("fresh symbol");
    let (return_type, deferred) = match (spec.explicit_backing_field_return_type, &spec.explicit_backing_field_deferred_return_type) {
        (Some(t), _) => (Some(t), None),
        (None, Some(d)) => (None, Some(d.clone())),
        (None, None) => match field.data().return_type.get() {
            Some(t) => (Some(*t), None),
            None => (None, Some(DeferredReturnType::Substitution { substitutor: ScopeSubstitutor::EMPTY, base: field })),
        },
    };
    if let Some(t) = return_type {
        symbol.data().return_type.set(t).expect("fresh symbol");
    }
    register_extras(symbol, deferred, &field_spec);
    symbol
}

/// `createCopyForFirField` / `createSubstitutionOverrideField`.
pub fn create_copy_for_field(env: &dyn ScopeEnv, base: CallableSymbol, spec: &CopySpec) -> CallableSymbol {
    let base_status = resolved_status(base);
    let configured = configure_type_parameters_and_signature(env, base, spec);
    let (sig, return_type, deferred) = build_signature(base, &configured, false, false);
    let status = copy_status(base_status, spec.new_visibility, spec.new_modality, spec.is_expect, None);
    let symbol = alloc_copy(env, CallableKind::Field, spec, status, Box::new([]), false);
    finish(symbol, sig, return_type);
    register_extras(symbol, deferred, spec);
    symbol
}

fn finish(symbol: CallableSymbol, sig: Signature, return_type: Option<TypeId>) {
    let d = symbol.data();
    d.signature.set(sig).expect("fresh symbol");
    if let Some(t) = return_type {
        d.return_type.set(t).expect("fresh symbol");
    }
}

/// `createSymbolForSubstitutionOverride`: the copy's callable id (in the derived class when
/// given).
pub fn callable_id_for_substitution_override(base: CallableSymbol, derived_class_id: Option<ClassId>) -> CallableId {
    let id = base.data().id;
    match derived_class_id {
        Some(c) => CallableId::member(c, id.name),
        None => id,
    }
}

/// `createNewTypeParametersAndSubstitutor`: copies `original` type parameters (with
/// substituted bounds) and returns the substitutor for all other types: own type parameters
/// first, then `substitutor` (so that a bound `B : A` substituted with `{A -> B}` does not refer
/// to itself, KT-70389). Returns `(None, substitutor)` when nothing changed and recreation is
/// not forced.
///
/// The type parameters of a constructor's class (`FirConstructedClassTypeParameterRef`s, here:
/// type parameters owned by a class) are substituted last: own type parameters, then
/// `substitutor` (the outer types' arguments), then the constructed class's own type parameters
/// (`<U : T> constructor(u: U): Outer<T>.Inner<U>` with `{T -> Int}` becomes
/// `<U_ : Int> constructor(u: U_): Outer<Int>.Inner<U_>`).
pub fn create_new_type_parameters_and_substitutor(
    env: &dyn ScopeEnv,
    original: &[TypeParamId],
    substitutor: &ScopeSubstitutor,
    _origin: SyntheticKind,
    force_type_parameters_recreation: bool,
) -> (Option<Box<[TypeParamId]>>, ScopeSubstitutor) {
    if original.is_empty() {
        return (None, substitutor.clone());
    }
    let new_type_parameters: Vec<TypeParamId> = original
        .iter()
        .map(|tp| {
            let d = tp.data();
            let copy = TypeParamId::alloc(TypeParamData {
                name: d.name,
                variance: d.variance,
                is_reified: d.is_reified,
                owner: Default::default(),
                bounds: Default::default(),
                annotations: Default::default(),
            });
            if let Some(a) = d.annotations.get() {
                copy.data().annotations.set(a.clone()).expect("fresh type parameter");
            }
            copy
        })
        .collect();
    let is_constructed_class_type_parameter = |p: &TypeParamId| matches!(p.data().owner.get(), Some(TypeParamOwner::Class(_)));
    let pairs = |constructed_class: bool| -> SmallVec<[(TypeParamId, TypeId); 4]> {
        original.iter().zip(new_type_parameters.iter()).filter(|(o, _)| is_constructed_class_type_parameter(o) == constructed_class).map(|(o, n)| (*o, TypeId::type_parameter(*n, false))).collect()
    };
    let chained = ScopeSubstitutor::by_map(pairs(false), false).chain(substitutor).chain(&ScopeSubstitutor::by_map(pairs(true), false));
    let ctx = type_context(env);
    let mut were_changes_in_type_parameters = force_type_parameters_recreation;
    for (new_tp, original_tp) in new_type_parameters.iter().zip(original.iter()) {
        let bounds: Box<[TypeId]> = original_tp
            .bounds()
            .iter()
            .map(|b| match chained.substitute_or_null(ctx, *b) {
                Some(s) => {
                    were_changes_in_type_parameters = true;
                    s
                }
                None => *b,
            })
            .collect();
        new_tp.data().bounds.set(bounds).expect("fresh type parameter");
    }
    if !were_changes_in_type_parameters {
        return (None, substitutor.clone());
    }
    (Some(new_type_parameters.into_boxed_slice()), chained)
}

/// Name of a property accessor symbol (`<get-x>` / `<set-x>`).
pub fn accessor_name(property: Name, setter: bool) -> Name {
    Name::new(&format!("<{}-{}>", if setter { "set" } else { "get" }, property.as_str()))
}
