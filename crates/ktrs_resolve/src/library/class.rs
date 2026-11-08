//! Port of `deserializeClassToSymbol` and its helpers (compiler/fir/fir-deserialization/src/org/
//! jetbrains/kotlin/fir/deserialization/ClassDeserialization.kt), `FirJvmDeserializationExtension.
//! configureDeserializedClass` and the enum member generators of compiler/fir/tree/src/org/
//! jetbrains/kotlin/fir/EnumClassUtils.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; nested classes are deserialized before the outer symbol is allocated so that the
//! symbol is complete (incl. `companion`) when it is published.

use std::sync::Arc;

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_jvm::metadata::flags::ClassFlags;
use ktrs_jvm::metadata::proto::{self, ClassKind as ProtoClassKind, Modality as ProtoModality};
use ktrs_jvm::metadata::TypeTable;
use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::name::{known, CallableId, ClassId, FqName, Name};
use ktrs_sema::symbols::{
    status_flags as sf, CallableKind as SymbolKind, CallableSymbol, ClassData, ClassLikeKind,
    ClassMembers, ClassSymbol, PropertyAccessors, Signature, TypeParamOwner, ValueParam,
};
use ktrs_sema::types::{Args, Projection, TypeId, TypeKind, TypeParamId};

use super::annotations::AnnotationDeserializer;
use super::consts::ConstDeserializer;
use super::context::{fail, Context, DResult, Env, Names};
use super::extras::{self, ClassExtras, ContainerSource, ValueClassRepresentation};
use super::jvm_names::is_serializable_in_java;
use super::members::{self, status, AnnotationPropertyDefaults, CallableBuild, ClassInfo};
use super::types::FlexibleTypeFactory;

/// Loads nested classifiers while their outer class is deserialized
/// (`deserializeNestedClass` / registration of nested type aliases).
pub(crate) trait NestedLoader {
    /// `deserializeNestedClass(classId, context)`; `None` when there is no such Kotlin class.
    fn nested_class(&self, class_id: ClassId, parent: &Context) -> DResult<Option<ClassSymbol>>;
    /// Records a nested type alias deserialized with its outer class.
    fn register_nested_type_alias(&self, class_id: ClassId, symbol: ClassSymbol);
}

/// Inputs of `deserializeClassToSymbol` that vary between class files and built-ins.
pub(crate) struct ClassSource<'a> {
    pub(crate) class_id: ClassId,
    pub(crate) proto: &'a proto::Class,
    pub(crate) names: &'a Names<'a>,
    pub(crate) annotations: &'a dyn AnnotationDeserializer,
    /// `platformConstDeserializer` (`FirJvmConstDeserializer` of this class file) or the protocol
    /// deserializer for built-ins (`is_platform_const == false`).
    pub(crate) consts: &'a dyn ConstDeserializer,
    pub(crate) is_platform_const: bool,
    pub(crate) flexible: FlexibleTypeFactory,
    pub(crate) container: Option<Arc<ContainerSource>>,
    /// `FirDeserializationExtension.isMaybeFullValueClass(containerSource)`.
    pub(crate) maybe_full_value_class: bool,
}

pub(crate) fn class_kind(kind: Option<ProtoClassKind>) -> ClassKind {
    match kind {
        Some(ProtoClassKind::Class) | None => ClassKind::Class,
        Some(ProtoClassKind::Interface) => ClassKind::Interface,
        Some(ProtoClassKind::EnumClass) => ClassKind::EnumClass,
        Some(ProtoClassKind::EnumEntry) => ClassKind::EnumEntry,
        Some(ProtoClassKind::AnnotationClass) => ClassKind::AnnotationClass,
        Some(ProtoClassKind::Object) | Some(ProtoClassKind::CompanionObject) => ClassKind::Object,
    }
}

fn kotlin(name: &str) -> ClassId {
    ClassId::top_level(FqName::ROOT.child(known::KOTLIN), Name::new(name))
}

const ARRAY_CLASSES: [&str; 9] = [
    "Array",
    "ByteArray",
    "CharArray",
    "ShortArray",
    "IntArray",
    "LongArray",
    "FloatArray",
    "DoubleArray",
    "BooleanArray",
];

#[derive(Default)]
struct MembersBuilder {
    members: ClassMembers,
}

impl MembersBuilder {
    fn add_callable(&mut self, s: CallableSymbol) {
        self.members.callables.entry(s.name()).or_default().push(s);
    }
}

/// `deserializeClassToSymbol`.
pub(crate) fn deserialize_class(
    env: &Env,
    src: &ClassSource,
    parent: Option<&Context>,
    nested: &dyn NestedLoader,
) -> DResult<ClassSymbol> {
    let class_id = src.class_id;
    let class_proto = src.proto;
    let flags = class_proto.flags();
    let cf = ClassFlags(flags);
    let kind = cf.kind();
    let class_modality = members::modality(cf.modality());
    let class_visibility = members::visibility(cf.visibility());
    let is_companion = kind == Some(ProtoClassKind::CompanionObject);
    let is_inner = cf.is_inner();
    let is_value = cf.is_value();
    let is_inline = is_value
        && (!src.maybe_full_value_class
            || class_proto.inline_class_underlying_property_name.is_some());
    let is_expect = cf.is_expect();
    let status_flags = flag(is_expect, sf::EXPECT)
        | flag(is_companion, sf::COMPANION)
        | flag(is_inner, sf::INNER)
        | flag(cf.is_data(), sf::DATA)
        | flag(is_value, sf::VALUE_CLASS)
        | flag(is_inline, sf::INLINE)
        | flag(cf.is_external(), sf::EXTERNAL)
        | flag(cf.is_fun_interface(), sf::FUN_INTERFACE)
        | flag(cf.has_enum_entries(), sf::HAS_ENUM_ENTRIES);
    let class_status = status(class_visibility, class_modality, status_flags);
    let table = TypeTable::new(class_proto.type_table.as_ref());
    let relative = class_id.relative();
    let context = match parent {
        Some(p) => {
            let consts: &dyn ConstDeserializer = if is_companion || !src.is_platform_const {
                p.consts
            } else {
                src.consts
            };
            p.child(
                &class_proto.type_parameter,
                src.names,
                &table,
                Some(relative),
                src.annotations,
                consts,
                is_inner,
            )?
        }
        None => Context::root(
            env,
            src.names,
            &table,
            src.annotations,
            src.flexible,
            src.consts,
            class_id.package(),
            Some(relative),
            &class_proto.type_parameter,
        )?,
    };
    let own_type_parameters: Vec<TypeParamId> = context.types.own_type_parameters().collect();
    let mut type_parameters = own_type_parameters.clone();
    if is_inner {
        if let Some(p) = parent {
            type_parameters.extend(p.all_type_parameters());
        }
    }

    let mut supertypes: Vec<TypeId> = Vec::new();
    for t in table.class_supertypes(class_proto)? {
        supertypes.push(context.types.type_(t)?);
    }

    let is_annotation_class = kind == Some(ProtoClassKind::AnnotationClass);
    let info = ClassInfo {
        proto: class_proto,
        class_id,
        type_parameters: &type_parameters,
        own_type_parameters: &own_type_parameters,
        is_inner,
        is_annotation_class,
    };
    let mut mb = MembersBuilder::default();
    for f in &class_proto.function {
        let s = context.load_function(f, Some(class_proto), None)?;
        mb.add_callable(s);
    }
    // `propertiesInOrder`: the serialization plugin's property order extension is not decoded,
    // so properties keep their metadata order.
    let mut annotation_defaults = AnnotationPropertyDefaults::default();
    let mut properties = Vec::new();
    for p in &class_proto.property {
        let (s, default) = context.load_property(p, Some(class_proto), None)?;
        if let Some(d) = default {
            annotation_defaults.insert(s.name(), d);
        }
        properties.push(s);
        mb.add_callable(s);
    }
    for c in &class_proto.constructor {
        let s = context.load_constructor(c, &info, &annotation_defaults)?;
        mb.members.constructors.push(s);
    }
    let mut companion = None;
    for &n in &class_proto.nested_class_name {
        let name = Name::new(&src.names.string(n)?);
        let nested_id = class_id.nested(name);
        if let Some(s) = nested.nested_class(nested_id, &context)? {
            mb.members.classifiers.insert(name, nested_id);
            if companion.is_none()
                && s.data()
                    .status
                    .get()
                    .is_some_and(|st| st.has(sf::COMPANION))
            {
                companion = Some(name);
            }
        }
    }
    for a in &class_proto.type_alias {
        let name = src.names.name(a.name)?;
        let alias_id = class_id.nested(name);
        let s = context.load_type_alias(a, alias_id)?;
        nested.register_nested_type_alias(alias_id, s);
        mb.members.classifiers.insert(name, alias_id);
    }
    let class_type = TypeId::class(class_id, Args::new(), false);
    for e in &class_proto.enum_entry {
        let name = src.names.name(e.name.unwrap_or(0))?;
        let mut b = CallableBuild::new_public(
            SymbolKind::EnumEntry,
            CallableId::member(class_id, name),
            class_type,
            sf::STATIC,
        );
        b.annotations =
            context
                .annotations
                .load_enum_entry_annotations(class_id, e, context.names)?;
        let s = b.alloc(&context);
        mb.members.enum_entries.push(s);
        mb.add_callable(s);
    }
    if class_kind(kind) == ClassKind::EnumClass {
        generate_enum_members(&context, class_id, &mut mb);
    }
    if class_id.package() == FqName::ROOT.child(known::KOTLIN)
        && !class_id.is_nested()
        && ARRAY_CLASSES.contains(&class_id.short_name().as_str())
    {
        // `addCloneForArrayIfNeeded` (kotlin.Cloneable always exists on the JVM).
        supertypes.push(TypeId::class(kotlin("Cloneable"), Args::new(), false));
        let args: Args = if class_id.short_name().as_str() == "Array" {
            match own_type_parameters.first() {
                Some(t) => {
                    SmallVec::from_iter([Projection::Invariant(TypeId::type_parameter(*t, false))])
                }
                None => return fail("kotlin.Array without a type parameter"),
            }
        } else {
            Args::new()
        };
        let b = CallableBuild::new_public(
            SymbolKind::Function,
            CallableId::member(class_id, known::CLONE),
            TypeId::class(class_id, args, false),
            sf::OVERRIDE,
        );
        let s = b.alloc(&context);
        mb.add_callable(s);
    }
    // `FirJvmDeserializationExtension.configureDeserializedClass` -> `addSerializableIfNeeded`.
    if !is_expect && is_serializable_in_java(class_id) {
        supertypes.push(TypeId::class(
            ktrs_sema::class_id!("java/io/Serializable"),
            Args::new(),
            false,
        ));
    }
    let context_receivers = table
        .class_context_receiver_types(class_proto)?
        .iter()
        .map(|t| context.types.type_(t))
        .collect::<DResult<Box<[TypeId]>>>()?;
    let sealed_inheritors = if class_modality == Modality::Sealed {
        let mut v = Vec::new();
        for &i in &class_proto.sealed_subclass_fq_name {
            v.push(ClassId::from_string(&src.names.qualified_class_name(i)?));
        }
        Some(v.into_boxed_slice())
    } else {
        None
    };
    let value_class = if is_value {
        Some(load_value_class_representation(
            &context,
            class_proto,
            is_inline,
            &table,
            &mb.members,
            &properties,
        )?)
    } else {
        None
    };
    let annotations = context
        .annotations
        .load_class_annotations(class_proto, context.names)?;
    let module_name = class_proto
        .jvm_class_module_name
        .map(|i| src.names.string(i))
        .transpose()?
        .map(|s| s.as_ref().into());

    let mut data = ClassData::new(class_id, env.origin, ClassLikeKind::Class(class_kind(kind)));
    data.type_parameters = type_parameters.into();
    data.companion = companion;
    let sym = ClassSymbol::alloc(data);
    let d = sym.data();
    for t in &own_type_parameters {
        t.data()
            .owner
            .set(TypeParamOwner::Class(sym))
            .expect("fresh type parameter");
    }
    d.status.set(class_status).expect("fresh symbol");
    d.supertypes.set(supertypes.into()).expect("fresh symbol");
    d.members.set(mb.members).ok().expect("fresh symbol");
    d.annotations.set(annotations.into()).expect("fresh symbol");
    if let Some(s) = sealed_inheritors {
        d.sealed_inheritors.set(s).expect("fresh symbol");
    }
    extras::set_class_extras(
        sym,
        ClassExtras {
            container: src.container.clone(),
            module_name,
            value_class,
            context_receivers,
            is_new_place_for_body_generation: class_proto.jvm_class_flags.is_some_and(|f| {
                ktrs_jvm::metadata::flags::JvmClassFlags(f).is_compiled_in_jvm_default_mode()
            }),
            is_rich_error: cf.is_rich_error(),
        },
    );
    Ok(sym)
}

fn flag(cond: bool, f: u32) -> u32 {
    if cond {
        f
    } else {
        0
    }
}

/// `generateValuesFunction`, `generateValueOfFunction`, `generateEntriesGetter`.
fn generate_enum_members(ctx: &Context, class_id: ClassId, mb: &mut MembersBuilder) {
    let enum_type = TypeId::class(class_id, Args::new(), false);
    let values = CallableBuild::new_public(
        SymbolKind::Function,
        CallableId::member(class_id, known::VALUES),
        TypeId::class(
            kotlin("Array"),
            SmallVec::from_iter([Projection::Invariant(enum_type)]),
            false,
        ),
        sf::STATIC,
    )
    .alloc(ctx);
    mb.add_callable(values);

    let string = TypeId::class(kotlin("String"), Args::new(), false);
    let param = CallableBuild::new_public(
        SymbolKind::ValueParameter,
        CallableId::member(class_id, known::VALUE),
        string,
        0,
    )
    .alloc(ctx);
    let mut value_of = CallableBuild::new_public(
        SymbolKind::Function,
        CallableId::member(class_id, known::VALUE_OF),
        enum_type,
        sf::STATIC,
    );
    value_of.signature = Signature {
        receiver: None,
        context_parameters: SmallVec::new(),
        value_parameters: SmallVec::from_iter([ValueParam {
            name: known::VALUE,
            ty: string,
            vararg_element: None,
            has_default: false,
            is_crossinline: false,
            is_noinline: false,
            symbol: Some(param),
        }]),
    };
    let value_of = value_of.alloc(ctx);
    mb.add_callable(value_of);

    let entries_type = TypeId::class(
        ClassId::top_level(FqName::parse("kotlin.enums"), Name::new("EnumEntries")),
        SmallVec::from_iter([Projection::Invariant(enum_type)]),
        false,
    );
    let entries_id = CallableId::member(class_id, known::ENTRIES);
    let getter = CallableBuild::new_public(
        SymbolKind::Function,
        CallableId {
            name: Name::new("<get-entries>"),
            ..entries_id
        },
        entries_type,
        sf::STATIC,
    )
    .alloc(ctx);
    let mut entries =
        CallableBuild::new_public(SymbolKind::Property, entries_id, entries_type, sf::STATIC);
    entries.accessors = Some(PropertyAccessors {
        getter: Some(getter),
        setter: None,
        backing_field: None,
    });
    let entries = entries.alloc(ctx);
    mb.add_callable(entries);
}

/// `loadValueClassRepresentation`.
fn load_value_class_representation(
    ctx: &Context,
    class_proto: &proto::Class,
    is_inline: bool,
    table: &TypeTable,
    members: &ClassMembers,
    properties: &[CallableSymbol],
) -> DResult<ValueClassRepresentation> {
    let primary = {
        let mut primaries = members
            .constructors
            .iter()
            .filter(|c| extras::callable_extras(**c).is_some_and(|e| e.is_primary_constructor));
        match (primaries.next(), primaries.next()) {
            (Some(p), None) => Some(*p),
            _ => None,
        }
    };
    let parameters = |c: CallableSymbol| -> Vec<(Name, TypeId)> {
        c.data().signature.get().map_or(Vec::new(), |s| {
            s.value_parameters.iter().map(|p| (p.name, p.ty)).collect()
        })
    };
    if !is_inline {
        let m = ClassFlags(class_proto.flags()).modality();
        let fields = if matches!(
            m,
            Some(ProtoModality::Abstract) | Some(ProtoModality::Sealed)
        ) {
            None
        } else {
            Some(
                primary
                    .map(parameters)
                    .unwrap_or_default()
                    .into_boxed_slice(),
            )
        };
        return Ok(ValueClassRepresentation::Full { fields });
    }
    let class_name = ctx.names.qualified_class_name(class_proto.fq_name)?;
    let is_rigid = |t: TypeId| {
        !matches!(
            t.kind(),
            TypeKind::Flexible { .. } | TypeKind::Dynamic { .. }
        )
    };
    if let Some(n) = class_proto.inline_class_underlying_property_name {
        let property_name = ctx.names.name(n)?;
        let from_metadata = table
            .inline_class_underlying_type(class_proto)?
            .map(|t| ctx.types.rigid_type(t))
            .transpose()?;
        let underlying_type = match from_metadata {
            Some(t) => Some(t),
            None => {
                let mut candidates = properties.iter().filter(|p| {
                    let d = p.data();
                    let sig = d.signature.get();
                    p.name() == property_name
                        && sig.is_some_and(|s| {
                            s.receiver.is_none() && s.context_parameters.is_empty()
                        })
                        && !d.status.get().is_some_and(|s| s.has(sf::STATIC))
                });
                match (candidates.next(), candidates.next()) {
                    (Some(p), None) => p.data().return_type.get().copied().filter(|t| is_rigid(*t)),
                    _ => None,
                }
            }
        };
        let Some(underlying_type) = underlying_type else {
            return fail(format!("cannot determine underlying type for value class {class_name} with property {property_name}"));
        };
        return Ok(ValueClassRepresentation::Inline {
            underlying_property_name: property_name,
            underlying_type,
        });
    }
    // Versions before 1.5 did not write inlineClassUnderlyingPropertyName.
    let single = primary
        .map(parameters)
        .filter(|p| p.len() == 1)
        .and_then(|mut p| p.pop());
    match single {
        Some((name, t)) if is_rigid(t) => Ok(ValueClassRepresentation::Inline {
            underlying_property_name: name,
            underlying_type: t,
        }),
        _ => fail(format!(
            "cannot determine underlying property for value class {class_name}"
        )),
    }
}

impl CallableBuild {
    /// A public final member (generated enum members, enum entries, `clone`).
    pub(crate) fn new_public(
        kind: SymbolKind,
        id: CallableId,
        return_type: TypeId,
        flags: u32,
    ) -> CallableBuild {
        CallableBuild {
            kind,
            id,
            type_parameters: Box::new([]),
            owns_type_parameters: true,
            status: status(Visibility::Public, Modality::Final, flags),
            signature: Signature::default(),
            return_type,
            annotations: Vec::new(),
            accessors: None,
            constant: None,
            extras: None,
        }
    }
}

/// Nested classifiers collected while an outer class is deserialized.
#[derive(Default)]
pub(crate) struct NestedRegistry {
    pub(crate) map: parking_lot::Mutex<FxHashMap<ClassId, ClassSymbol>>,
}

impl NestedRegistry {
    pub(crate) fn insert(&self, id: ClassId, s: ClassSymbol) {
        self.map.lock().insert(id, s);
    }
}
