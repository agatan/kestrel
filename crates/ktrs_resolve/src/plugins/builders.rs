//! Builders of plugin-generated declarations.
//!
//! Port of compiler/fir/plugin.api/src/org/jetbrains/kotlin/fir/plugin/
//! {DeclarationBuildingContext, ClassBuildingContext, SimpleFunctionBuildingContext,
//! PropertyBuildingContext, ConstructorBuildingContext, FunctionCopyUtils}.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust; declarations become symbols with all phase
//! data filled at creation (`resolvePhase = BODY_RESOLVE`), except `members` of classes, which
//! the generation phase publishes once the owner generator produced them.

use std::sync::OnceLock;

use smallvec::SmallVec;

use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::name::{known, CallableId, ClassId, Name};
use ktrs_sema::symbols::{
    status_flags as sf, AnnotationValue, CallableData, CallableKind, CallableSymbol, ClassData, ClassLikeKind, ClassSymbol, Origin, PropertyAccessors,
    SessionId, Signature, Status, TypeParamData, TypeParamOwner, ValueParam,
};
use ktrs_sema::types::{Args, Projection, TypeId, TypeParamId, Variance};
use ktrs_sema::typesystem::type_utils::standard_types;

use super::PluginContext;

/// `GeneratedDeclarationKey.origin` of a session's plugin.
pub fn origin(session: SessionId, key: u16) -> Origin {
    Origin::Plugin { session, plugin: key }
}

/// `owner.defaultType()`: the class type with its own type parameters as arguments.
pub fn default_type(class: ClassSymbol) -> TypeId {
    let args: Args = class.data().type_parameters.iter().map(|p| Projection::Invariant(TypeId::type_parameter(*p, false))).collect();
    TypeId::class(class.class_id(), args, false)
}

/// `ClassId.constructClassLikeType(typeArguments)`.
pub fn class_type(class_id: ClassId, arguments: &[TypeId]) -> TypeId {
    TypeId::class(class_id, arguments.iter().map(|t| Projection::Invariant(*t)).collect::<Args>(), false)
}

/// `generateTypeParameter` + `initTypeParameterBounds` without bounds (`kotlin.Any?`).
fn type_parameters(names: &[Name]) -> Vec<TypeParamId> {
    names
        .iter()
        .map(|n| {
            let p = TypeParamId::alloc(TypeParamData {
                name: *n,
                variance: Variance::Invariant,
                is_reified: false,
                owner: OnceLock::new(),
                bounds: OnceLock::new(),
                annotations: OnceLock::new(),
            });
            p.data().bounds.set(Box::new([standard_types().nullable_any])).expect("fresh type parameter");
            p.data().annotations.set(Box::new([])).expect("fresh type parameter");
            p
        })
        .collect()
}

/// `generateStatus()` of a declaration with `owner`: `isExpect` follows the owner.
fn status(cx: PluginContext<'_>, owner: Option<ClassSymbol>, visibility: Visibility, modality: Modality, flags: u32) -> Status {
    let expect = owner.is_some_and(|o| cx.r.class_status(o).has(sf::EXPECT));
    Status { visibility, modality, flags: flags | if expect { sf::EXPECT } else { 0 } }
}

/// A nested class (`createNestedClass` / `createCompanionObject`): no members yet.
pub struct ClassSpec {
    pub name: Name,
    pub kind: ClassKind,
    pub visibility: Visibility,
    pub modality: Modality,
    /// Status flags (e.g. `COMPANION`).
    pub flags: u32,
    /// Names of the class's own type parameters.
    pub type_parameters: Vec<Name>,
    pub annotations: Vec<AnnotationValue>,
}

/// `ClassBuildingContext.build()` for a nested class of `owner`; `supertypes` receives the new
/// class's type parameters (`superType { typeParameters -> ... }`); no supertype means `Any`.
pub fn create_nested_class(cx: PluginContext<'_>, owner: ClassSymbol, key: u16, spec: ClassSpec, supertypes: impl FnOnce(&[TypeParamId]) -> Vec<TypeId>) -> ClassSymbol {
    let class_id = owner.class_id().nested(spec.name);
    let mut data = ClassData::new(class_id, origin(cx.session, key), ClassLikeKind::Class(spec.kind));
    let params = type_parameters(&spec.type_parameters);
    data.type_parameters = params.clone().into_boxed_slice();
    let sym = ClassSymbol::alloc(data);
    for p in &params {
        p.data().owner.set(TypeParamOwner::Class(sym)).expect("fresh type parameter");
    }
    let d = sym.data();
    d.status.set(status(cx, Some(owner), spec.visibility, spec.modality, spec.flags)).expect("fresh class");
    let mut st = supertypes(&params);
    if st.is_empty() {
        st.push(standard_types().any);
    }
    d.supertypes.set(st.into_boxed_slice()).expect("fresh class");
    d.annotations.set(spec.annotations.into_boxed_slice()).expect("fresh class");
    d.sealed_inheritors.set(Box::new([])).expect("fresh class");
    sym
}

fn value_parameter(owner_id: CallableId, origin: Origin, name: Name, ty: TypeId) -> ValueParam {
    let mut data = CallableData::new(CallableKind::ValueParameter, CallableId { name, ..owner_id }, origin);
    data.dispatch_class = None;
    let sym = CallableSymbol::alloc(data);
    let d = sym.data();
    d.status.set(Status { visibility: Visibility::Local, modality: Modality::Final, flags: 0 }).expect("fresh symbol");
    d.return_type.set(ty).expect("fresh symbol");
    d.annotations.set(Box::new([])).expect("fresh symbol");
    ValueParam { name, ty, vararg_element: None, has_default: false, is_crossinline: false, is_noinline: false, symbol: Some(sym) }
}

/// Fills the phase data of a fresh callable.
fn publish(sym: CallableSymbol, st: Status, signature: Signature, return_type: TypeId, annotations: Vec<AnnotationValue>) {
    let d = sym.data();
    d.status.set(st).expect("fresh symbol");
    d.signature.set(signature).expect("fresh symbol");
    d.return_type.set(return_type).expect("fresh symbol");
    d.annotations.set(annotations.into_boxed_slice()).expect("fresh symbol");
    d.constant.set(None).expect("fresh symbol");
}

/// A member function (`createMemberFunction`).
pub struct FunctionSpec<'a> {
    pub name: Name,
    pub visibility: Visibility,
    pub modality: Modality,
    pub type_parameters: Vec<Name>,
    /// Value parameters from the function's type parameters.
    pub value_parameters: &'a dyn Fn(&[TypeParamId]) -> Vec<(Name, TypeId)>,
    pub return_type: &'a dyn Fn(&[TypeParamId]) -> TypeId,
}

/// `SimpleFunctionBuildingContext.build()` for a member of `owner`.
pub fn create_member_function(cx: PluginContext<'_>, owner: ClassSymbol, key: u16, spec: FunctionSpec<'_>) -> CallableSymbol {
    let id = CallableId::member(owner.class_id(), spec.name);
    let origin = origin(cx.session, key);
    let params = type_parameters(&spec.type_parameters);
    let mut data = CallableData::new(CallableKind::Function, id, origin);
    data.type_parameters = params.clone().into_boxed_slice();
    let sym = CallableSymbol::alloc(data);
    for p in &params {
        p.data().owner.set(TypeParamOwner::Callable(sym)).expect("fresh type parameter");
    }
    let value_parameters = (spec.value_parameters)(&params).into_iter().map(|(n, t)| value_parameter(id, origin, n, t)).collect();
    let st = status(cx, Some(owner), spec.visibility, spec.modality, sf::HAS_STABLE_PARAMETER_NAMES);
    publish(sym, st, Signature { receiver: None, context_parameters: SmallVec::new(), value_parameters }, (spec.return_type)(&params), Vec::new());
    sym
}

/// `PropertyBuildingContext.build()` for a `val` member of `owner` with a default getter and a
/// backing field (`createMemberProperty(owner, key, name, returnType)`).
pub fn create_member_property(cx: PluginContext<'_>, owner: ClassSymbol, key: u16, name: Name, ty: TypeId) -> CallableSymbol {
    let id = CallableId::member(owner.class_id(), name);
    let origin = origin(cx.session, key);
    let st = status(cx, Some(owner), Visibility::Public, Modality::Final, 0);
    let property = CallableSymbol::alloc(CallableData::new(CallableKind::Property, id, origin));
    publish(property, st, Signature::default(), ty, Vec::new());
    // `FirDefaultPropertyGetter` with the property's visibility and modality.
    let getter = CallableSymbol::alloc(CallableData::new(CallableKind::PropertyAccessor, CallableId { name: Name::new(&format!("<get-{name}>")), ..id }, origin));
    publish(getter, Status { flags: 0, ..st }, Signature::default(), ty, Vec::new());
    // `FirDefaultPropertyBackingField` with the property's status.
    let backing_field = CallableSymbol::alloc(CallableData::new(CallableKind::Field, id, origin));
    publish(backing_field, st, Signature::default(), ty, Vec::new());
    property.data().accessors.set(PropertyAccessors { getter: Some(getter), setter: None, backing_field: Some(backing_field) }).expect("fresh symbol");
    property
}

/// `ConstructorBuildingContext.build()` (`createConstructor`): the constructor of `owner` with
/// the class's type parameters and its default type as return type.
pub fn create_constructor(cx: PluginContext<'_>, owner: ClassSymbol, key: u16, visibility: Visibility, value_parameters: Vec<(Name, TypeId)>) -> CallableSymbol {
    let id = CallableId::member(owner.class_id(), known::INIT);
    let origin = origin(cx.session, key);
    let mut data = CallableData::new(CallableKind::Constructor, id, origin);
    // `buildConstructedClassTypeParameterRef` for each type parameter of the owner.
    data.type_parameters = owner.data().type_parameters.clone();
    let sym = CallableSymbol::alloc(data);
    let value_parameters = value_parameters.into_iter().map(|(n, t)| value_parameter(id, origin, n, t)).collect();
    let st = status(cx, Some(owner), visibility, Modality::Final, sf::HAS_STABLE_PARAMETER_NAMES);
    publish(sym, st, Signature { receiver: None, context_parameters: SmallVec::new(), value_parameters }, default_type(owner), Vec::new());
    sym
}

/// `copyFirFunctionWithResolvePhase(original, CallableId(owner, name), key)` with the status
/// changed by `status`. `original` is taken with its (substituted) signature as is; it must not
/// have own type parameters (the copied members of the emulated plugins have none).
pub fn copy_function(cx: PluginContext<'_>, original: CallableSymbol, owner: ClassSymbol, key: u16, signature: Signature, return_type: TypeId, status: impl FnOnce(Status) -> Status) -> CallableSymbol {
    let o = original.data();
    assert!(o.type_parameters.is_empty(), "copy of a generic function {:?}", o.id);
    let id = CallableId::member(owner.class_id(), o.id.name);
    let origin = origin(cx.session, key);
    let sym = CallableSymbol::alloc(CallableData::new(CallableKind::Function, id, origin));
    let copy_params = |ps: &[ValueParam]| -> Vec<ValueParam> {
        ps.iter()
            .map(|p| {
                let mut c = value_parameter(id, origin, p.name, p.ty);
                c.vararg_element = p.vararg_element;
                c.has_default = p.has_default;
                c.is_crossinline = p.is_crossinline;
                c.is_noinline = p.is_noinline;
                c
            })
            .collect()
    };
    let signature = Signature {
        receiver: signature.receiver,
        context_parameters: copy_params(&signature.context_parameters).into_iter().collect(),
        value_parameters: copy_params(&signature.value_parameters).into_iter().collect(),
    };
    let st = status(*o.status.get().expect("original function has a status"));
    let annotations = o.annotations.get().map(|a| a.to_vec()).unwrap_or_default();
    publish(sym, st, signature, return_type, annotations);
    sym
}

/// `createDeprecatedHiddenAnnotation`: `@Deprecated("...", level = DeprecationLevel.HIDDEN)`.
pub fn deprecated_hidden(message: &str) -> AnnotationValue {
    let ids = ktrs_sema::standard::standard_class_ids();
    AnnotationValue {
        class_id: ids.annotations.deprecated,
        arguments: smallvec::smallvec![
            (Name::identifier("message"), ktrs_sema::symbols::ConstValue::String(message.into())),
            (Name::identifier("level"), ktrs_sema::symbols::ConstValue::Enum(ids.deprecation_level, Name::identifier("HIDDEN"))),
        ],
    }
}
