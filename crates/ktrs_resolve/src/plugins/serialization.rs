//! kotlinx.serialization: the K2 frontend declaration generation.
//!
//! Port of plugins/kotlinx-serialization/kotlinx-serialization.k2/src/org/jetbrains/kotlinx/
//! serialization/compiler/fir/{SerializationFirResolveExtension, FirSerializationPredicates,
//! SerializationFirUtils}.kt and of the names of plugins/kotlinx-serialization/
//! kotlinx-serialization.common/src/org/jetbrains/kotlinx/serialization/compiler/resolve/
//! NamingConventions.kt, services/DependencySerializationInfoProvider.kt
//! (`useGeneratedEnumSerializer`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust; JVM platform only.
//!
//! Generated declarations:
//!
//! - a `Companion` object (`private constructor()`) for classes that should have generated
//!   methods in the companion and have none;
//! - `serializer(typeSerial0: KSerializer<T0>, ...): KSerializer<C<T0, ...>>` (and the internal
//!   `generatedSerializer` with `@KeepGeneratedSerializer`) in the companion of a serializable
//!   class and in serializable objects;
//! - the `$serializer` nested object (a class with the type parameters of a generic class),
//!   `@Deprecated(HIDDEN)`, implementing `GeneratedSerializer<C<...>>`, with copies of
//!   `serialize`, `deserialize`, `childSerializers`, `typeParametersSerializers`, the
//!   `descriptor` property and its constructors.
//!
//! On the JVM, `companionNeedsSerializerFactory` is false, so `SerializerFactory` supertypes and
//! vararg `serializer` overloads are never generated (`SerializationFirSupertypesExtension`
//! only adds `KSerializer<T>` to `@Serializer(forClass = T::class)` declarations there).
//!
//! Not emulated: external serializers (`@Serializer(forClass = ...)`: the `KSerializer`
//! supertype and their generated `descriptor`/`serialize`/`deserialize`, which need the
//! resolved supertypes of a source class), local serializable classes, the frontend checkers
//! (`FirSerializationCheckersComponent`, ported with the other checkers).

use std::sync::OnceLock;

use smallvec::SmallVec;

use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::name::{known, ClassId, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, Origin, Signature};
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::substitution::{ConeSubstitutor, ConeSubstitutorByMap};
use ktrs_sema::typesystem::TypeContext;

use super::builders::{self, ClassSpec, FunctionSpec};
use super::predicates::{self, DeclarationPredicate};
use super::{keys, DeclarationGenerationExtension, PluginContext};

// ----------------------------------------------------------------------------- names

/// `SerializationPackages` / `SerializationAnnotations` / `SerialEntityNames`.
pub mod names {
    use ktrs_sema::name::{ClassId, FqName, Name};

    pub fn package() -> FqName {
        FqName::parse("kotlinx.serialization")
    }
    pub fn internal_package() -> FqName {
        FqName::parse("kotlinx.serialization.internal")
    }
    fn public(name: &str) -> ClassId {
        ClassId::top_level(package(), Name::identifier(name))
    }
    pub fn serializable() -> ClassId {
        public("Serializable")
    }
    pub fn serializer_annotation() -> ClassId {
        public("Serializer")
    }
    pub fn keep_generated_serializer() -> ClassId {
        public("KeepGeneratedSerializer")
    }
    pub fn meta_serializable() -> ClassId {
        public("MetaSerializable")
    }
    pub fn kserializer() -> ClassId {
        public("KSerializer")
    }
    pub fn generated_serializer() -> ClassId {
        ClassId::top_level(internal_package(), Name::identifier("GeneratedSerializer"))
    }
    /// `SERIALIZER_CLASS_NAME`.
    pub fn serializer_class() -> Name {
        Name::identifier("$serializer")
    }
    /// `SERIALIZER_PROVIDER_NAME`.
    pub fn serializer_provider() -> Name {
        Name::identifier("serializer")
    }
    /// `GENERATED_SERIALIZER_PROVIDER_NAME`.
    pub fn generated_serializer_provider() -> Name {
        Name::identifier("generatedSerializer")
    }
    pub fn save() -> Name {
        Name::identifier("serialize")
    }
    pub fn load() -> Name {
        Name::identifier("deserialize")
    }
    pub fn serial_desc_field() -> Name {
        Name::identifier("descriptor")
    }
    pub fn child_serializers_getter() -> Name {
        Name::identifier("childSerializers")
    }
    pub fn type_params_serializers_getter() -> Name {
        Name::identifier("typeParametersSerializers")
    }
    pub fn enum_serializer_factory() -> Name {
        Name::identifier("createSimpleEnumSerializer")
    }
    pub fn annotated_enum_serializer_factory() -> Name {
        Name::identifier("createAnnotatedEnumSerializer")
    }
    /// `typeArgPrefix`.
    pub const TYPE_ARG_PREFIX: &str = "typeSerial";
}

/// `createDeprecatedHiddenAnnotation` message.
const DEPRECATED_HIDDEN_MESSAGE: &str = "This synthesized declaration should not be used directly";

// ----------------------------------------------------------------------------- predicates

/// `FirSerializationPredicates`.
pub mod serialization_predicates {
    use super::*;

    /// `serializerFor`: `@Serializer(forClass = ...)`.
    pub fn serializer_for() -> DeclarationPredicate {
        DeclarationPredicate::annotated(&[names::serializer_annotation().as_fq_name()])
    }
    pub fn has_meta_annotation() -> DeclarationPredicate {
        DeclarationPredicate::meta_annotated(&[names::meta_serializable().as_fq_name()], false)
    }
    pub fn annotated_with_serializable_or_meta() -> DeclarationPredicate {
        DeclarationPredicate::annotated(&[names::serializable().as_fq_name()]).or(has_meta_annotation())
    }
    pub fn annotated_with_keep_serializer() -> DeclarationPredicate {
        DeclarationPredicate::annotated(&[names::keep_generated_serializer().as_fq_name()])
    }
}

use serialization_predicates as preds;

// ----------------------------------------------------------------------------- class utils

/// The `SerializationFirUtils` queries on class symbols, for one use-site session.
#[derive(Clone, Copy)]
pub struct SerializationClassQueries<'a> {
    pub cx: PluginContext<'a>,
}

impl SerializationClassQueries<'_> {
    fn class_kind(&self, s: ClassSymbol) -> Option<ClassKind> {
        match s.data().like {
            ClassLikeKind::Class(k) => Some(k),
            _ => None,
        }
    }

    /// `rawStatus.modality` (`null` when not declared).
    fn raw_modality(&self, s: ClassSymbol) -> Option<Modality> {
        match self.cx.r.source_class_decl(s) {
            Some((f, d)) => crate::member_scopes::modality_of_modifiers(f.decl(d).modifiers),
            None => Some(self.cx.r.class_status(s).modality),
        }
    }

    /// `serializableAnnotation(needArguments = false)`.
    fn serializable_annotation(&self, s: ClassSymbol) -> Option<predicates::CompilerRequiredAnnotation> {
        predicates::compiler_required_annotation(self.cx.r, s, names::serializable())
    }

    pub fn has_serializable_annotation(&self, s: ClassSymbol) -> bool {
        self.serializable_annotation(s).is_some()
    }

    pub fn has_meta_serializable_annotation(&self, s: ClassSymbol) -> bool {
        predicates::matches(self.cx.r, self.cx.session, &preds::has_meta_annotation(), s)
    }

    pub fn has_serializable_or_meta_annotation(&self, s: ClassSymbol) -> bool {
        self.has_serializable_annotation(s) || self.has_meta_serializable_annotation(s)
    }

    fn has_serializable_annotation_without_args(&self, s: ClassSymbol) -> bool {
        self.serializable_annotation(s).is_some_and(|a| !a.has_arguments)
    }

    fn has_serializable_annotation_with_args(&self, s: ClassSymbol) -> bool {
        self.serializable_annotation(s).is_some_and(|a| a.has_arguments)
    }

    pub fn has_serializable_or_meta_annotation_without_args(&self, s: ClassSymbol) -> bool {
        self.has_serializable_annotation_without_args(s) || (!self.has_serializable_annotation(s) && self.has_meta_serializable_annotation(s))
    }

    pub fn is_internally_serializable_object(&self, s: ClassSymbol) -> bool {
        self.class_kind(s) == Some(ClassKind::Object) && self.has_serializable_or_meta_annotation_without_args(s)
    }

    pub fn is_serializable_object(&self, s: ClassSymbol) -> bool {
        self.class_kind(s) == Some(ClassKind::Object) && self.has_serializable_or_meta_annotation(s)
    }

    pub fn is_sealed_serializable_interface(&self, s: ClassSymbol) -> bool {
        self.class_kind(s) == Some(ClassKind::Interface) && self.raw_modality(s) == Some(Modality::Sealed) && self.has_serializable_or_meta_annotation(s)
    }

    pub fn is_serializable_interface_with_custom(&self, s: ClassSymbol) -> bool {
        self.class_kind(s) == Some(ClassKind::Interface) && self.has_serializable_annotation_with_args(s)
    }

    pub fn should_have_generated_methods_in_companion(&self, s: ClassSymbol) -> bool {
        self.is_serializable_object(s)
            || self.is_serializable_enum(s)
            || (self.class_kind(s) == Some(ClassKind::Class) && self.has_serializable_or_meta_annotation(s))
            || self.is_sealed_serializable_interface(s)
            || self.is_serializable_interface_with_custom(s)
    }

    pub fn is_internal_serializable(&self, s: ClassSymbol) -> bool {
        self.class_kind(s) == Some(ClassKind::Class) && self.has_serializable_or_meta_annotation_without_args(s)
    }

    /// `keepGeneratedSerializer`.
    pub fn keep_generated_serializer(&self, s: ClassSymbol) -> bool {
        predicates::compiler_required_annotation(self.cx.r, s, names::keep_generated_serializer()).is_some()
    }

    pub fn is_serializable_enum(&self, s: ClassSymbol) -> bool {
        self.class_kind(s) == Some(ClassKind::EnumClass) && self.has_serializable_or_meta_annotation(s)
    }

    fn is_final_or_open(&self, s: ClassSymbol) -> bool {
        matches!(self.raw_modality(s), None | Some(Modality::Final) | Some(Modality::Open))
    }

    fn is_enum_with_legacy_generated_serializer(&self, s: ClassSymbol, use_generated_enum_serializer: bool) -> bool {
        self.class_kind(s) == Some(ClassKind::EnumClass) && use_generated_enum_serializer && self.has_serializable_or_meta_annotation_without_args(s)
    }

    pub fn should_have_generated_serializer(&self, s: ClassSymbol, use_generated_enum_serializer: bool) -> bool {
        (self.is_internal_serializable(s) && self.is_final_or_open(s))
            || self.is_enum_with_legacy_generated_serializer(s, use_generated_enum_serializer)
            || (self.keep_generated_serializer(s) && !matches!(self.class_kind(s), Some(ClassKind::EnumClass | ClassKind::Object)))
    }

    /// `isExternalSerializer`.
    pub fn is_external_serializer(&self, s: ClassSymbol) -> bool {
        predicates::matches(self.cx.r, self.cx.session, &preds::serializer_for(), s)
    }
}

// ----------------------------------------------------------------------------- extension

/// `SerializationFirResolveExtension`.
#[derive(Default)]
pub struct SerializationFirResolveExtension {
    /// `DependencySerializationInfoProvider.useGeneratedEnumSerializer`.
    use_generated_enum_serializer: OnceLock<bool>,
}

impl SerializationFirResolveExtension {
    /// The runtime lacks the enum serializer factories (`createSimpleEnumSerializer`,
    /// `createAnnotatedEnumSerializer`): enums get a generated `$serializer`.
    fn use_generated_enum_serializer(&self, cx: PluginContext<'_>) -> bool {
        *self.use_generated_enum_serializer.get_or_init(|| {
            let has = |name: Name| {
                let mut out = crate::providers::Callables::new();
                cx.r.top_level_callables(cx.session, names::internal_package(), name, &mut out);
                out.iter().any(|c| c.kind() == CallableKind::Function)
            };
            !has(names::enum_serializer_factory()) || !has(names::annotated_enum_serializer_factory())
        })
    }

    fn is_serializer(&self, owner: ClassSymbol) -> bool {
        owner.class_id().short_name() == names::serializer_class()
    }

    /// `getFromSupertype(callableId, owner) { it.getFunctions(name) / getProperties(name) }`.
    fn from_supertype(&self, cx: PluginContext<'_>, owner: ClassSymbol, name: Name, function: bool) -> Option<SupertypeMember> {
        let supertypes = owner.data().supertypes.get().unwrap_or_else(|| panic!("supertypes of generated class {:?}", owner.class_id()));
        let mut targets = Vec::new();
        for t in supertypes.iter() {
            targets.extend(members_of_supertype(cx, *t, name, function));
        }
        // `targets.singleOrNull()`.
        (targets.len() == 1).then(|| targets.pop().expect("one target"))
    }

    /// `generateSerializerGetterInCompanion`.
    fn generate_serializer_getter_in_companion(&self, cx: PluginContext<'_>, owner: ClassSymbol, serializable_class: ClassSymbol, name: Name, is_public: bool) -> CallableSymbol {
        let class_params: Vec<Name> = own_type_parameters(serializable_class).iter().map(|p| p.name()).collect();
        let kserializer = names::kserializer();
        let serializable_id = serializable_class.class_id();
        let value_parameters = |tps: &[TypeParamId]| -> Vec<(Name, TypeId)> {
            tps.iter()
                .enumerate()
                .map(|(i, p)| (Name::identifier(&format!("{}{i}", names::TYPE_ARG_PREFIX)), builders::class_type(kserializer, &[TypeId::type_parameter(*p, false)])))
                .collect()
        };
        let return_type = |tps: &[TypeParamId]| -> TypeId {
            let args: Vec<TypeId> = tps.iter().map(|p| TypeId::type_parameter(*p, false)).collect();
            builders::class_type(kserializer, &[builders::class_type(serializable_id, &args)])
        };
        builders::create_member_function(
            cx,
            owner,
            keys::SERIALIZATION,
            FunctionSpec {
                name,
                visibility: if is_public { Visibility::Public } else { Visibility::Internal },
                modality: Modality::Final,
                type_parameters: class_params,
                value_parameters: &value_parameters,
                return_type: &return_type,
            },
        )
    }

    /// `generateSerializerImplClass`.
    fn generate_serializer_impl_class(&self, cx: PluginContext<'_>, owner: ClassSymbol) -> ClassSymbol {
        let owner_params = own_type_parameters(owner);
        let kind = if owner_params.is_empty() { ClassKind::Object } else { ClassKind::Class };
        let owner_id = owner.class_id();
        builders::create_nested_class(
            cx,
            owner,
            keys::SERIALIZATION,
            ClassSpec {
                name: names::serializer_class(),
                kind,
                visibility: Visibility::Public,
                modality: Modality::Final,
                flags: 0,
                type_parameters: owner_params.iter().map(|p| p.name()).collect(),
                // `markAsDeprecatedHidden`.
                annotations: vec![builders::deprecated_hidden(DEPRECATED_HIDDEN_MESSAGE)],
            },
            |tps| {
                let args: Vec<TypeId> = tps.iter().map(|p| TypeId::type_parameter(*p, false)).collect();
                vec![builders::class_type(names::generated_serializer(), &[builders::class_type(owner_id, &args)])]
            },
        )
    }

    /// `generateCompanionDeclaration` (`createCompanionObject`; no `SerializerFactory` supertype
    /// on the JVM).
    fn generate_companion_declaration(&self, cx: PluginContext<'_>, owner: ClassSymbol) -> Option<ClassSymbol> {
        if owner.data().companion_name().is_some() {
            return None;
        }
        Some(builders::create_nested_class(
            cx,
            owner,
            keys::SERIALIZATION,
            ClassSpec {
                name: known::DEFAULT_NAME_FOR_COMPANION_OBJECT,
                kind: ClassKind::Object,
                visibility: Visibility::Public,
                modality: Modality::Final,
                flags: sf::COMPANION,
                type_parameters: Vec::new(),
                annotations: Vec::new(),
            },
            |_| Vec::new(),
        ))
    }
}

/// The class's own type parameters (`typeParameterSymbols` without outer ones of inner classes).
fn own_type_parameters(class: ClassSymbol) -> Vec<TypeParamId> {
    class.data().type_parameters.iter().copied().filter(|p| crate::session::is_own_type_parameter(*p, class)).collect()
}

/// A member found in a supertype's scope, with its signature substituted.
struct SupertypeMember {
    symbol: CallableSymbol,
    signature: Signature,
    return_type: TypeId,
}

/// The members named `name` of the use-site scope of `supertype` (non-deep `lookupSuperTypes`
/// result): the supertype hierarchy is walked breadth-first with the substitution of the type
/// arguments, and the members of the nearest level that declares the name are the (non
/// overridden) results. Sufficient for the `KSerializer` hierarchy the generated serializers
/// implement.
fn members_of_supertype(cx: PluginContext<'_>, supertype: TypeId, name: Name, function: bool) -> Vec<SupertypeMember> {
    let env = cx.r.env(cx.session);
    let ctx = TypeContext::new(&env);
    let mut level: Vec<TypeId> = vec![supertype];
    let mut visited: Vec<ClassId> = Vec::new();
    while !level.is_empty() {
        let mut found = Vec::new();
        let mut next = Vec::new();
        for t in &level {
            let TypeKind::Class { class, .. } = t.kind() else { continue };
            if visited.contains(class) {
                continue;
            }
            visited.push(*class);
            let Some(sym) = cx.r.class_like(cx.session, *class) else { continue };
            crate::java::facade::ensure_members(sym);
            let substitution: SmallVec<[(TypeParamId, TypeId); 4]> = sym
                .data()
                .type_parameters
                .iter()
                .copied()
                .zip(t.type_arguments().iter().map(|a| a.type_or_none().unwrap_or(ktrs_sema::typesystem::type_utils::standard_types().nullable_any)))
                .collect();
            let subst = ConeSubstitutorByMap::create(substitution, false);
            let apply = |x: TypeId| subst.as_ref().and_then(|s| s.substitute_or_null(ctx, x)).unwrap_or(x);
            if let Some(members) = sym.data().members.get() {
                for &m in members.callables.get(&name).map(|v| &v[..]).unwrap_or(&[]) {
                    let is_function = m.kind() == CallableKind::Function;
                    let is_property = m.kind() == CallableKind::Property;
                    if (function && !is_function) || (!function && !is_property) {
                        continue;
                    }
                    let d = m.data();
                    let sig = d.signature.get().cloned().unwrap_or_default();
                    let map_params = |ps: &[ktrs_sema::symbols::ValueParam]| -> Vec<ktrs_sema::symbols::ValueParam> {
                        ps.iter().map(|p| ktrs_sema::symbols::ValueParam { ty: apply(p.ty), vararg_element: p.vararg_element.map(apply), ..p.clone() }).collect()
                    };
                    let signature = Signature {
                        receiver: sig.receiver.map(apply),
                        context_parameters: map_params(&sig.context_parameters).into_iter().collect(),
                        value_parameters: map_params(&sig.value_parameters).into_iter().collect(),
                    };
                    let return_type = apply(*d.return_type.get().unwrap_or_else(|| panic!("return type of {:?}", d.id)));
                    found.push(SupertypeMember { symbol: m, signature, return_type });
                }
            }
            for st in cx.r.supertypes(sym) {
                next.push(apply(*st));
            }
        }
        if !found.is_empty() {
            return found;
        }
        level = next;
    }
    Vec::new()
}

impl DeclarationGenerationExtension for SerializationFirResolveExtension {
    fn register_predicates(&self, out: &mut Vec<DeclarationPredicate>) {
        out.push(preds::annotated_with_serializable_or_meta());
        out.push(preds::has_meta_annotation());
        out.push(preds::annotated_with_keep_serializer());
        // Registered by `SerializationFirSupertypesExtension` upstream.
        out.push(preds::serializer_for());
    }

    fn nested_classifiers_names(&self, cx: PluginContext<'_>, class: ClassSymbol) -> Vec<Name> {
        if class.data().origin.is_java() {
            return Vec::new();
        }
        let q = SerializationClassQueries { cx };
        let mut result = Vec::new();
        if q.should_have_generated_methods_in_companion(class) && !q.is_serializable_object(class) {
            result.push(known::DEFAULT_NAME_FOR_COMPANION_OBJECT);
        }
        if q.should_have_generated_serializer(class, self.use_generated_enum_serializer(cx)) && !q.is_internally_serializable_object(class) {
            result.push(names::serializer_class());
        }
        result
    }

    fn generate_nested_class_like_declaration(&self, cx: PluginContext<'_>, owner: ClassSymbol, name: Name) -> Option<ClassSymbol> {
        if !predicates::matches(cx.r, cx.session, &preds::annotated_with_serializable_or_meta(), owner) {
            return None;
        }
        if name == known::DEFAULT_NAME_FOR_COMPANION_OBJECT {
            self.generate_companion_declaration(cx, owner)
        } else if name == names::serializer_class() {
            Some(self.generate_serializer_impl_class(cx, owner))
        } else {
            panic!("Can't generate class {:?}", owner.class_id().nested(name))
        }
    }

    fn callable_names_for_class(&self, cx: PluginContext<'_>, class: ClassSymbol) -> Vec<Name> {
        let q = SerializationClassQueries { cx };
        let mut result = Vec::new();
        let is_external_serializer = q.is_external_serializer(class);
        if cx.r.is_companion(class) && !is_external_serializer {
            result.push(names::serializer_provider());
            let containing = cx.r.containing_class(cx.session, class);
            if containing.is_some_and(|c| q.keep_generated_serializer(c)) {
                result.push(names::generated_serializer_provider());
            }
            if matches!(class.data().origin, Origin::Plugin { plugin: keys::SERIALIZATION, .. }) {
                result.push(known::INIT);
            }
        } else if class.class_id().short_name() == names::serializer_class() {
            result.extend([known::INIT, names::save(), names::load(), names::serial_desc_field()]);
            let supertypes = class.data().supertypes.get().map(|s| &s[..]).unwrap_or(&[]);
            if supertypes.iter().any(|t| t.class_id() == Some(names::generated_serializer())) {
                result.push(names::child_serializers_getter());
                if !class.data().type_parameters.is_empty() {
                    result.push(names::type_params_serializers_getter());
                }
            }
        } else if is_external_serializer {
            // External serializers are not emulated (see the module documentation).
        } else if q.is_serializable_object(class) {
            result.push(names::serializer_provider());
            if q.keep_generated_serializer(class) {
                result.push(names::generated_serializer_provider());
            }
        }
        result
    }

    fn generate_functions(&self, cx: PluginContext<'_>, owner: ClassSymbol, name: Name) -> Vec<CallableSymbol> {
        let q = SerializationClassQueries { cx };
        if name == names::serializer_provider() || name == names::generated_serializer_provider() {
            let serializable_class = if q.is_serializable_object(owner) {
                // Using self has priority over the outer class (see
                // COMPANION_OBJECT_IS_SERIALIZABLE_INSIDE_SERIALIZABLE_CLASS).
                Some(owner)
            } else if cx.r.is_companion(owner) {
                let Some(containing) = cx.r.containing_class(cx.session, owner) else { return Vec::new() };
                q.should_have_generated_methods_in_companion(containing).then_some(containing)
            } else {
                None
            };
            let Some(serializable_class) = serializable_class else { return Vec::new() };
            // `serializableGetterFromFactory` needs `companionNeedsSerializerFactory`, false on the JVM.
            return vec![self.generate_serializer_getter_in_companion(cx, owner, serializable_class, name, name == names::serializer_provider())];
        }
        if !self.is_serializer(owner) {
            return Vec::new();
        }
        if ![names::save(), names::load(), names::child_serializers_getter(), names::type_params_serializers_getter()].contains(&name) {
            return Vec::new();
        }
        let Some(target) = self.from_supertype(cx, owner, name, true) else { return Vec::new() };
        let copy = builders::copy_function(cx, target.symbol, owner, keys::SERIALIZATION, target.signature, target.return_type, |st| ktrs_sema::symbols::Status {
            modality: Modality::Final,
            ..st
        });
        vec![copy]
    }

    fn generate_properties(&self, cx: PluginContext<'_>, owner: ClassSymbol, name: Name) -> Vec<CallableSymbol> {
        if !self.is_serializer(owner) || name != names::serial_desc_field() {
            return Vec::new();
        }
        let Some(target) = self.from_supertype(cx, owner, name, false) else { return Vec::new() };
        vec![builders::create_member_property(cx, owner, keys::SERIALIZATION, name, target.return_type)]
    }

    fn generate_constructors(&self, cx: PluginContext<'_>, owner: ClassSymbol) -> Vec<CallableSymbol> {
        // `createDefaultPrivateConstructor`.
        let mut result = vec![builders::create_constructor(cx, owner, keys::SERIALIZATION, Visibility::Private, Vec::new())];
        let params = own_type_parameters(owner);
        if owner.class_id().short_name() == names::serializer_class() && !params.is_empty() {
            let kserializer = names::kserializer();
            let value_parameters = params
                .iter()
                .enumerate()
                .map(|(i, p)| (Name::identifier(&format!("{}{i}", names::TYPE_ARG_PREFIX)), builders::class_type(kserializer, &[TypeId::type_parameter(*p, false)])))
                .collect();
            result.push(builders::create_constructor(cx, owner, keys::SERIALIZATION, Visibility::Public, value_parameters));
        }
        result
    }
}
