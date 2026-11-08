//! Port of `FirMemberDeserializer` (compiler/fir/fir-deserialization/src/org/jetbrains/kotlin/fir/
//! deserialization/FirMemberDeserializer.kt) and the generated enum members of
//! compiler/fir/tree/src/org/jetbrains/kotlin/fir/EnumClassUtils.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust; declarations become `CallableSymbol`s with all
//! phase data filled at creation; KDoc is not loaded; contracts are kept in a side table
//! (`extras::contract`).

use std::sync::Arc;

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_jvm::metadata::flags::{
    self, AccessorFlags, ConstructorFlags, FunctionFlags, PropertyFlags, TypeAliasFlags,
    ValueParameterFlags,
};
use ktrs_jvm::metadata::proto::{
    self, ClassKind as ProtoClassKind, Modality as ProtoModality,
    ReturnValueStatus as ProtoReturnValueStatus, Visibility as ProtoVisibility,
};
use ktrs_sema::hir::{Modality, Visibility};
use ktrs_sema::name::{known, CallableId, ClassId, FqName, Name};
use ktrs_sema::symbols::{
    status_flags as sf, AnnotationValue, CallableData, CallableKind as SymbolKind, CallableSymbol,
    ClassData, ClassLikeKind, ClassSymbol, ConstValue, PropertyAccessors, Signature, Status,
    TypeParamOwner, ValueParam,
};
use ktrs_sema::types::{Args, Projection, TypeId, TypeParamId};

use super::annotations::{CallableKind, CallableProto};
use super::context::{fail, Context, DResult};
use super::contracts::ContractOwner;
use super::extras::{self, CallableExtras, ContainerSource, ReturnValueStatus};

/// `ProtoEnumFlags.visibility`.
pub(crate) fn visibility(v: Option<ProtoVisibility>) -> Visibility {
    match v {
        Some(ProtoVisibility::Internal) => Visibility::Internal,
        Some(ProtoVisibility::Private) => Visibility::Private,
        Some(ProtoVisibility::PrivateToThis) => Visibility::PrivateToThis,
        Some(ProtoVisibility::Protected) => Visibility::Protected,
        Some(ProtoVisibility::Public) => Visibility::Public,
        Some(ProtoVisibility::Local) => Visibility::Local,
        None => Visibility::Private,
    }
}

/// `ProtoEnumFlags.modality`.
pub(crate) fn modality(m: Option<ProtoModality>) -> Modality {
    match m {
        Some(ProtoModality::Final) | None => Modality::Final,
        Some(ProtoModality::Open) => Modality::Open,
        Some(ProtoModality::Abstract) => Modality::Abstract,
        Some(ProtoModality::Sealed) => Modality::Sealed,
    }
}

fn return_value_status(s: Option<ProtoReturnValueStatus>) -> ReturnValueStatus {
    match s {
        Some(ProtoReturnValueStatus::MustUse) => ReturnValueStatus::MustUse,
        Some(ProtoReturnValueStatus::ExplicitlyIgnorable) => ReturnValueStatus::ExplicitlyIgnorable,
        Some(ProtoReturnValueStatus::Unspecified) | None => ReturnValueStatus::Unspecified,
    }
}

fn flag(cond: bool, f: u32) -> u32 {
    if cond {
        f
    } else {
        0
    }
}

pub(crate) fn status(visibility: Visibility, modality: Modality, flags: u32) -> Status {
    Status {
        visibility,
        modality,
        flags,
    }
}

fn kotlin(name: &str) -> ClassId {
    ClassId::top_level(FqName::ROOT.child(known::KOTLIN), Name::new(name))
}

pub(crate) fn unit_type() -> TypeId {
    TypeId::class(kotlin("Unit"), Args::new(), false)
}

/// `isUnsignedTypeOrNullableUnsignedType`.
fn is_unsigned_type(t: TypeId) -> bool {
    t.class_id().is_some_and(|c| {
        c.package() == FqName::ROOT.child(known::KOTLIN)
            && matches!(
                c.relative().as_string().as_str(),
                "UByte" | "UShort" | "UInt" | "ULong"
            )
    })
}

/// Everything a deserialized callable carries; allocated in one go so the symbol is complete
/// before anyone can see it.
pub(crate) struct CallableBuild {
    pub(crate) kind: SymbolKind,
    pub(crate) id: CallableId,
    pub(crate) type_parameters: Box<[TypeParamId]>,
    /// Whether `type_parameters` are owned by this callable (constructors reuse the class's).
    pub(crate) owns_type_parameters: bool,
    pub(crate) status: Status,
    pub(crate) signature: Signature,
    pub(crate) return_type: TypeId,
    pub(crate) annotations: Vec<AnnotationValue>,
    pub(crate) accessors: Option<PropertyAccessors>,
    pub(crate) constant: Option<ConstValue>,
    pub(crate) extras: Option<CallableExtras>,
}

impl CallableBuild {
    fn new(kind: SymbolKind, id: CallableId, status: Status, return_type: TypeId) -> CallableBuild {
        CallableBuild {
            kind,
            id,
            type_parameters: Box::new([]),
            owns_type_parameters: true,
            status,
            signature: Signature::default(),
            return_type,
            annotations: Vec::new(),
            accessors: None,
            constant: None,
            extras: None,
        }
    }

    pub(crate) fn alloc(self, ctx: &Context) -> CallableSymbol {
        let mut data = CallableData::new(self.kind, self.id, ctx.env.origin);
        if self.kind == SymbolKind::ValueParameter {
            data.dispatch_class = None;
        }
        data.type_parameters = self.type_parameters;
        let sym = CallableSymbol::alloc(data);
        let d = sym.data();
        if self.owns_type_parameters {
            for p in d.type_parameters.iter() {
                p.data()
                    .owner
                    .set(TypeParamOwner::Callable(sym))
                    .expect("fresh type parameter");
            }
        }
        d.status.set(self.status).expect("fresh symbol");
        d.signature.set(self.signature).expect("fresh symbol");
        d.return_type.set(self.return_type).expect("fresh symbol");
        d.annotations
            .set(self.annotations.into())
            .expect("fresh symbol");
        if let Some(a) = self.accessors {
            d.accessors.set(a).expect("fresh symbol");
        }
        d.constant.set(self.constant.map(Box::new)).expect("fresh symbol");
        if let Some(e) = self.extras {
            extras::set_callable_extras(sym, e);
        }
        sym
    }
}

/// Annotation class property name -> default value (`loadAnnotationPropertyDefaultValue`), used
/// as the default of the matching constructor parameter for libraries compiled before 2.2.
pub(crate) type AnnotationPropertyDefaults = FxHashMap<Name, ConstValue>;

/// Class-level facts the member deserializer needs (upstream reads them from the class builder).
pub(crate) struct ClassInfo<'p> {
    pub(crate) proto: &'p proto::Class,
    pub(crate) class_id: ClassId,
    /// All type parameters of the class (own, then captured outer ones for inner classes).
    pub(crate) type_parameters: &'p [TypeParamId],
    pub(crate) own_type_parameters: &'p [TypeParamId],
    pub(crate) is_inner: bool,
    pub(crate) is_annotation_class: bool,
}

fn has_receiver_f(f: &proto::Function) -> bool {
    f.receiver_type.is_some() || f.receiver_type_id.is_some()
}
fn has_receiver_p(p: &proto::Property) -> bool {
    p.receiver_type.is_some() || p.receiver_type_id.is_some()
}
fn has_companion_receiver_f(f: &proto::Function) -> bool {
    f.companion_extension_receiver_type.is_some()
        || f.companion_extension_receiver_type_id.is_some()
}
fn has_companion_receiver_p(p: &proto::Property) -> bool {
    p.companion_extension_receiver_type.is_some()
        || p.companion_extension_receiver_type_id.is_some()
}

impl Context<'_> {
    fn callable_id(&self, name: Name) -> CallableId {
        match self.class_id() {
            Some(c) => CallableId::member(c, name),
            None => CallableId::top_level(self.package, name),
        }
    }

    /// `loadTypeAlias`.
    pub(crate) fn load_type_alias(
        &self,
        p: &proto::TypeAlias,
        class_id: ClassId,
    ) -> DResult<ClassSymbol> {
        let flags = p.flags();
        let local = self.child_for_callable(&p.type_parameter)?;
        let visibility = visibility(TypeAliasFlags(flags).visibility());
        let annotations = self
            .annotations
            .load_type_alias_annotations(p, local.names)?;
        let expanded = local.types.type_(self.table.type_alias_expanded_type(p)?)?;
        let mut data = ClassData::new(class_id, self.env.origin, ClassLikeKind::TypeAlias);
        data.type_parameters = local.types.own_type_parameters().collect();
        let sym = ClassSymbol::alloc(data);
        let d = sym.data();
        for t in d.type_parameters.iter() {
            t.data()
                .owner
                .set(TypeParamOwner::TypeAlias(sym))
                .expect("fresh type parameter");
        }
        d.status
            .set(status(
                visibility,
                Modality::Final,
                flag(flags::IS_EXPECT_CLASS.get(flags), sf::EXPECT),
            ))
            .expect("fresh symbol");
        d.alias_expansion.set(expanded).expect("fresh symbol");
        d.annotations.set(annotations.into()).expect("fresh symbol");
        Ok(sym)
    }

    /// `loadFunction`.
    pub(crate) fn load_function(
        &self,
        p: &proto::Function,
        class: Option<&proto::Class>,
        container: Option<&Arc<ContainerSource>>,
    ) -> DResult<CallableSymbol> {
        let flags = p.effective_flags();
        let f = FunctionFlags(flags);
        let receiver_annotations = if has_receiver_f(p) {
            self.annotations
                .load_extension_receiver_parameter_annotations(
                    CallableProto::Function(p),
                    self.names,
                    self.table,
                    CallableKind::Others,
                )?
        } else {
            Vec::new()
        };
        let name = self.names.name(p.name)?;
        let local = self.child_for_callable(&p.type_parameter)?;
        let is_static = f.is_static() || has_companion_receiver_f(p);
        let return_type = local.types.type_(local.table.function_return_type(p)?)?;
        let receiver = match local.table.function_receiver_type(p)? {
            Some(t) => Some(t),
            None => local.table.function_companion_extension_receiver_type(p)?,
        };
        let receiver = receiver.map(|t| local.types.type_(t)).transpose()?;
        let st = status(
            visibility(f.visibility()),
            modality(f.modality()),
            flag(f.is_expect(), sf::EXPECT)
                | flag(f.is_operator(), sf::OPERATOR)
                | flag(f.is_infix(), sf::INFIX)
                | flag(f.is_inline(), sf::INLINE)
                | flag(f.is_tailrec(), sf::TAILREC)
                | flag(f.is_external(), sf::EXTERNAL)
                | flag(f.is_suspend(), sf::SUSPEND)
                | flag(is_static, sf::STATIC)
                | flag(
                    !f.has_non_stable_parameter_names(),
                    sf::HAS_STABLE_PARAMETER_NAMES,
                ),
        );
        let value_parameters = local.value_parameters(
            &p.value_parameter,
            CallableProto::Function(p),
            CallableKind::Others,
            class,
            false,
            None,
        )?;
        let annotations =
            self.annotations
                .load_function_annotations(p, local.names, local.table)?;
        let context_parameters = local.context_parameters(
            &p.context_parameter,
            &self.table.function_context_receiver_types(p)?,
            CallableProto::Function(p),
            CallableKind::Others,
            class,
        )?;
        let mut b = CallableBuild::new(
            SymbolKind::Function,
            self.callable_id(name),
            st,
            return_type,
        );
        b.type_parameters = local.types.own_type_parameters().collect();
        b.signature = Signature {
            receiver,
            context_parameters,
            value_parameters,
        };
        b.annotations = annotations;
        b.extras = Some(CallableExtras {
            container: container.cloned(),
            receiver_annotations: receiver_annotations.into(),
            return_value_status: return_value_status(f.return_value_status()),
            has_backing_field: None,
            is_from_annotation_class: false,
            is_primary_constructor: false,
        });
        let contract = match &p.contract {
            Some(c) => local.load_contract(c, &ContractOwner::of(&b.signature, None))?,
            None => None,
        };
        let sym = b.alloc(self);
        if let Some(c) = contract {
            extras::set_contract(sym, c);
        }
        Ok(sym)
    }

    /// `loadProperty`. Returns the symbol and, for annotation class properties, the default value
    /// read from the annotation method (upstream's `initializer`).
    pub(crate) fn load_property(
        &self,
        p: &proto::Property,
        class: Option<&proto::Class>,
        container: Option<&Arc<ContainerSource>>,
    ) -> DResult<(CallableSymbol, Option<ConstValue>)> {
        let flags = p.effective_flags();
        let pf = PropertyFlags(flags);
        let name = self.names.name(p.name)?;
        let local = self.child_for_callable(&p.type_parameter)?;
        // `Flags.getAccessorFlags(HAS_ANNOTATIONS, VISIBILITY, MODALITY, false, false, false)`.
        let default_accessor_flags = p.default_accessor_flags();
        let return_type = local.types.type_(self.table.property_return_type(p)?)?;
        let has_getter = pf.has_getter();
        let receiver_annotations = if has_getter && has_receiver_p(p) {
            self.annotations
                .load_extension_receiver_parameter_annotations(
                    CallableProto::Property(p),
                    local.names,
                    local.table,
                    CallableKind::PropertyGetter,
                )?
        } else {
            Vec::new()
        };
        let property_modality = modality(pf.modality());
        let is_var = pf.is_var();
        let is_from_annotation = class.is_some_and(|c| {
            flags::CLASS_KIND.value(c.flags()) == ProtoClassKind::AnnotationClass as i32
        });
        let receiver = match self.table.property_receiver_type(p)? {
            Some(t) => Some(t),
            None => self.table.property_companion_extension_receiver_type(p)?,
        };
        let receiver = receiver.map(|t| local.types.type_(t)).transpose()?;
        let is_static = pf.is_static() || has_companion_receiver_p(p);
        let property_visibility = visibility(pf.visibility());
        let raw_flags = PropertyFlags(p.flags());
        let st = status(
            property_visibility,
            property_modality,
            flag(pf.is_expect(), sf::EXPECT)
                | flag(pf.is_const(), sf::CONST)
                | flag(pf.is_lateinit(), sf::LATEINIT)
                | flag(pf.is_external(), sf::EXTERNAL)
                | flag(is_static, sf::STATIC)
                | flag(is_var, sf::IS_VAR)
                | flag(raw_flags.is_delegated(), sf::DELEGATED),
        );
        // `isLoadingOfAnnotationsOnAnnotationPropertiesEnabled` is false with the JVM
        // deserialization extension (JvmLoadAnnotationsOnAnnotationProperties is off by default).
        let annotations = if !is_from_annotation {
            self.annotations
                .load_property_annotations(p, class, local.names, local.table)?
        } else {
            Vec::new()
        };
        let mut backing_field_annotations = self
            .annotations
            .load_property_backing_field_annotations(p, local.names, local.table)?;
        backing_field_annotations.extend(
            self.annotations.load_property_delegated_field_annotations(
                p,
                local.names,
                local.table,
            )?,
        );

        let id = self.callable_id(name);
        let accessor_static = raw_flags.is_static() || has_companion_receiver_p(p);
        let mut backing = CallableBuild::new(SymbolKind::Field, id, st, return_type);
        backing.annotations = backing_field_annotations;
        let backing_field = backing.alloc(self);
        let getter = if has_getter {
            let getter_flags = p.getter_flags.unwrap_or(default_accessor_flags);
            let af = AccessorFlags(getter_flags);
            let st = if af.is_not_default() {
                status(
                    visibility(af.visibility()),
                    modality(af.modality()),
                    flag(af.is_inline(), sf::INLINE)
                        | flag(af.is_external(), sf::EXTERNAL)
                        | flag(accessor_static, sf::STATIC),
                )
            } else {
                status(
                    visibility(af.visibility()),
                    property_modality,
                    flag(accessor_static, sf::STATIC),
                )
            };
            let mut g = CallableBuild::new(
                SymbolKind::Function,
                CallableId {
                    name: Name::new(&format!("<get-{name}>")),
                    ..id
                },
                st,
                return_type,
            );
            g.annotations = self.annotations.load_property_getter_annotations(
                p,
                local.names,
                local.table,
                getter_flags,
            )?;
            Some(g.alloc(self))
        } else {
            None
        };
        let setter = if pf.has_setter() {
            let setter_flags = p.setter_flags.unwrap_or(default_accessor_flags);
            let af = AccessorFlags(setter_flags);
            let setter_id = CallableId {
                name: Name::new(&format!("<set-{name}>")),
                ..id
            };
            let (st, parameters) = if af.is_not_default() {
                let st = status(
                    visibility(af.visibility()),
                    modality(af.modality()),
                    flag(af.is_inline(), sf::INLINE)
                        | flag(af.is_external(), sf::EXTERNAL)
                        | flag(accessor_static, sf::STATIC),
                );
                let Some(vp) = &p.setter_value_parameter else {
                    return fail(format!(
                        "property {name} has a non-default setter without a value parameter"
                    ));
                };
                let params = local.value_parameters(
                    std::slice::from_ref(vp),
                    CallableProto::Property(p),
                    CallableKind::PropertySetter,
                    class,
                    false,
                    None,
                )?;
                (st, params)
            } else {
                let st = status(
                    visibility(af.visibility()),
                    property_modality,
                    flag(accessor_static, sf::STATIC),
                );
                let param = CallableBuild::new(
                    SymbolKind::ValueParameter,
                    CallableId {
                        name: known::SET_VALUE_PARAMETER,
                        ..setter_id
                    },
                    status(Visibility::Local, Modality::Final, 0),
                    return_type,
                )
                .alloc(self);
                let params = SmallVec::from_iter([ValueParam {
                    name: known::SET_VALUE_PARAMETER,
                    ty: return_type,
                    vararg_element: None,
                    has_default: false,
                    is_crossinline: false,
                    is_noinline: false,
                    symbol: Some(param),
                }]);
                (st, params)
            };
            let mut s = CallableBuild::new(SymbolKind::Function, setter_id, st, unit_type());
            s.signature.value_parameters = parameters;
            s.annotations = self.annotations.load_property_setter_annotations(
                p,
                local.names,
                local.table,
                setter_flags,
            )?;
            Some(s.alloc(self))
        } else {
            None
        };
        let unsigned = is_unsigned_type(return_type);
        let (constant, annotation_default) = if raw_flags.has_constant() {
            (
                self.consts.load_constant(p, name, self.names, unsigned)?,
                None,
            )
        } else if is_from_annotation {
            (
                None,
                self.annotations.load_annotation_property_default_value(
                    p,
                    unsigned,
                    local.names,
                    local.table,
                )?,
            )
        } else {
            (None, None)
        };
        let context_parameters = local.context_parameters(
            &p.context_parameter,
            &self.table.property_context_receiver_types(p)?,
            CallableProto::Property(p),
            CallableKind::PropertyGetter,
            class,
        )?;
        let mut b = CallableBuild::new(SymbolKind::Property, id, st, return_type);
        b.type_parameters = local.types.own_type_parameters().collect();
        b.signature = Signature {
            receiver,
            context_parameters,
            value_parameters: SmallVec::new(),
        };
        b.annotations = annotations;
        for (accessor, contract) in [(getter, &p.getter_contract), (setter, &p.setter_contract)] {
            let (Some(accessor), Some(contract)) = (accessor, contract) else { continue };
            let owner = ContractOwner::of(&b.signature, accessor.data().signature.get());
            if let Some(c) = local.load_contract(contract, &owner)? {
                extras::set_contract(accessor, c);
            }
        }
        b.accessors = Some(PropertyAccessors {
            getter,
            setter,
            backing_field: Some(backing_field),
        });
        b.constant = constant;
        b.extras = Some(CallableExtras {
            container: container.cloned(),
            receiver_annotations: receiver_annotations.into(),
            return_value_status: return_value_status(pf.return_value_status()),
            // `FirJvmDeserializationExtension.loadHasBackingFieldFlag`.
            has_backing_field: p.jvm_property_signature.as_ref().map(|s| s.field.is_some()),
            is_from_annotation_class: is_from_annotation,
            is_primary_constructor: false,
        });
        Ok((b.alloc(self), annotation_default))
    }

    /// `loadContextParametersTo`.
    fn context_parameters(
        &self,
        context_parameters: &[proto::ValueParameter],
        legacy_context_receiver_types: &[&proto::Type],
        callable: CallableProto,
        kind: CallableKind,
        class: Option<&proto::Class>,
    ) -> DResult<SmallVec<[ValueParam; 0]>> {
        if !context_parameters.is_empty() {
            let params =
                self.value_parameters(context_parameters, callable, kind, class, false, None)?;
            return Ok(params.into_iter().collect());
        }
        legacy_context_receiver_types
            .iter()
            .map(|t| self.legacy_context_receiver(t))
            .collect()
    }

    /// `loadLegacyContextReceiver`.
    pub(crate) fn legacy_context_receiver(&self, t: &proto::Type) -> DResult<ValueParam> {
        let ty = self.types.type_(t)?;
        let name = known::UNDERSCORE_FOR_UNUSED_VAR;
        let sym = CallableBuild::new(
            SymbolKind::ValueParameter,
            self.callable_id(name),
            status(Visibility::Local, Modality::Final, 0),
            ty,
        )
        .alloc(self);
        Ok(ValueParam {
            name,
            ty,
            vararg_element: None,
            has_default: false,
            is_crossinline: false,
            is_noinline: false,
            symbol: Some(sym),
        })
    }

    /// `addValueParametersTo`. `add_default_value` forces stub defaults (enum constructors);
    /// `annotation_defaults` is set for constructors of annotation classes.
    pub(crate) fn value_parameters(
        &self,
        parameters: &[proto::ValueParameter],
        callable: CallableProto,
        kind: CallableKind,
        class: Option<&proto::Class>,
        add_default_value: bool,
        annotation_defaults: Option<&AnnotationPropertyDefaults>,
    ) -> DResult<SmallVec<[ValueParam; 2]>> {
        let mut out = SmallVec::new();
        for (index, vp) in parameters.iter().enumerate() {
            let vf = ValueParameterFlags(vp.flags());
            let name = self.names.name(vp.name)?;
            let ty = self.types.type_(self.table.value_parameter_type(vp)?)?;
            // `loadDefaultValue`: the value is only known for annotation parameters.
            let has_default = add_default_value || vf.declares_default_value();
            let default_value = if !has_default {
                None
            } else if let Some(v) = &vp.annotation_parameter_default_value {
                Some(super::annotations::to_const_value(v, self.names)?)
            } else {
                annotation_defaults.and_then(|d| d.get(&name).cloned())
            };
            let vararg_element = self
                .table
                .vararg_element_type(vp)?
                .map(|t| self.types.type_(t))
                .transpose()?;
            let annotations = self.annotations.load_value_parameter_annotations(
                callable, vp, class, self.names, self.table, kind, index,
            )?;
            let mut b = CallableBuild::new(
                SymbolKind::ValueParameter,
                self.callable_id(name),
                status(Visibility::Local, Modality::Final, 0),
                ty,
            );
            b.annotations = annotations;
            b.constant = default_value;
            let sym = b.alloc(self);
            out.push(ValueParam {
                name,
                ty,
                vararg_element,
                has_default,
                is_crossinline: vf.is_crossinline(),
                is_noinline: vf.is_noinline(),
                symbol: Some(sym),
            });
        }
        Ok(out)
    }

    /// `loadConstructor`.
    pub(crate) fn load_constructor(
        &self,
        p: &proto::Constructor,
        class: &ClassInfo,
        annotation_defaults: &AnnotationPropertyDefaults,
    ) -> DResult<CallableSymbol> {
        let cf = ConstructorFlags(p.flags());
        let Some(relative) = self.relative_class_name else {
            return fail("constructor outside of a class");
        };
        let id = CallableId::member(class.class_id, relative.short_name());
        let local = self.child_for_callable(&[])?;
        let is_primary = !cf.is_secondary();
        let class_type = TypeId::class(
            class.class_id,
            class
                .type_parameters
                .iter()
                .map(|t| Projection::Invariant(TypeId::type_parameter(*t, false)))
                .collect::<Args>(),
            false,
        );
        let st = status(
            visibility(cf.visibility()),
            Modality::Final,
            flag(flags::IS_EXPECT_CLASS.get(class.proto.flags()), sf::EXPECT)
                | flag(
                    !cf.has_non_stable_parameter_names(),
                    sf::HAS_STABLE_PARAMETER_NAMES,
                )
                | flag(class.is_inner, sf::INNER),
        );
        let value_parameters = local.value_parameters(
            &p.value_parameter,
            CallableProto::Constructor(p),
            CallableKind::Others,
            Some(class.proto),
            class.class_id == kotlin("Enum"),
            class.is_annotation_class.then_some(annotation_defaults),
        )?;
        let annotations =
            self.annotations
                .load_constructor_annotations(p, local.names, local.table)?;
        let context_parameters = self
            .table
            .class_context_receiver_types(class.proto)?
            .iter()
            .map(|t| self.legacy_context_receiver(t))
            .collect::<DResult<_>>()?;
        let mut b = CallableBuild::new(SymbolKind::Constructor, id, st, class_type);
        b.type_parameters = class.own_type_parameters.into();
        b.owns_type_parameters = false;
        b.signature = Signature {
            receiver: None,
            context_parameters,
            value_parameters,
        };
        b.annotations = annotations;
        b.extras = Some(CallableExtras {
            container: None,
            receiver_annotations: Box::new([]),
            return_value_status: return_value_status(cf.return_value_status()),
            has_backing_field: None,
            is_from_annotation_class: false,
            is_primary_constructor: is_primary,
        });
        Ok(b.alloc(self))
    }
}
