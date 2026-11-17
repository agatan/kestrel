//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/scopes/jvm/{JvmMappedScope.kt,
//! FirJvmPlatformDeclarationFilter.kt} and compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/
//! resolve/scopes/JvmMappedScopes.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! [`wrap_scope_with_jvm_mapped`] decorates the declared member scope of a built-in class mapped
//! to a JDK class (`kotlin.String` ↔ `java.lang.String`, `kotlin.collections.List` ↔
//! `java.util.List`, ...) with the JDK members Kotlin code may call (`chars()`, `stream()`, ...),
//! hiding the ones listed in `JvmBuiltInsSignatures`. Hidden members keep their status in
//! [`hidden_everywhere_beside_super_calls_status`].

use std::sync::LazyLock;

use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_sema::hir::{Modality, Visibility};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::standard::{standard_class_ids, FunctionTypeKind};
use ktrs_sema::symbols::{CallableData, CallableKind, CallableSymbol, ClassSymbol, Signature, Status};
use ktrs_sema::types::{TypeId, TypeParamId};
use ktrs_sema::typesystem::substitution::substitutor_by_map;
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};

use super::class_map::java_to_kotlin_class_map;
use super::jvm_signatures::{
    compute_jvm_descriptor, signature, BUILTIN_SPECIAL_GETTER_FQ_NAMES, JVM_BUILT_INS_SIGNATURES, JVM_SIGNATURES_FOR_RENAMED_BUILT_INS,
};
use super::scopes::java_use_site_member_scope;
use super::synthetic::property_names_candidates_by_accessor_name;
use crate::member_scopes::concurrent::leak;
use crate::member_scopes::session::ScopeSession;
use crate::member_scopes::subst::ScopeSubstitutor;
use crate::member_scopes::{
    any_overridden_of, containing_class_lookup_tag, default_type, is_from_supertypes, ClassifierSymbol, ContainingNamesAwareScope, FirScope, NameSet,
    NamesAwareRef, OverriddenKind, ProcessorAction, ScopeRef, TypeScope,
};

/// `JvmMappedScope.JDKMemberStatus` / `HiddenEverywhereBesideSuperCallsStatus` of mapped members.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JdkMemberStatus {
    Hidden,
    Visible,
    Drop,
    HiddenInDeclaringClassOnly,
    /// `HIDDEN_FAKE`: `List.getFirst`/`getLast` on JDKs before 21 (KT-65440).
    HiddenFake,
}

static STATUS: LazyLock<RwLock<FxHashMap<CallableSymbol, JdkMemberStatus>>> = LazyLock::new(Default::default);
/// `FirMappedSymbolStorage`: (Kotlin class, JDK member) → mapped copy.
static MAPPED: LazyLock<RwLock<FxHashMap<(usize, CallableSymbol), CallableSymbol>>> = LazyLock::new(Default::default);
static HIDDEN_FAKES: LazyLock<RwLock<FxHashMap<(usize, ClassSymbol, Name), CallableSymbol>>> = LazyLock::new(Default::default);

/// `hiddenEverywhereBesideSuperCallsStatus` of a member created by a JVM-mapped scope (`None`
/// for visible members and other symbols).
pub fn hidden_everywhere_beside_super_calls_status(s: CallableSymbol) -> Option<JdkMemberStatus> {
    STATUS.read().get(&s).copied().filter(|s| *s != JdkMemberStatus::Visible)
}

/// `CallToPotentiallyHiddenSymbolResult`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallToPotentiallyHiddenSymbolResult {
    Hidden,
    Visible,
    VisibleWithDeprecation,
}

/// `hiddenStatusOfCall`: whether a call of `s` (`is_call_to_override`: `s` is overridden by the
/// called symbol) is hidden, visible, or visible with the deprecation of KT-65440
/// (`List.getFirst` and other JDK members Kotlin hides in their declaring class).
pub fn hidden_status_of_call(s: CallableSymbol, is_super_call: bool, is_call_to_override: bool) -> CallToPotentiallyHiddenSymbolResult {
    use CallToPotentiallyHiddenSymbolResult as R;
    // `isHiddenToOvercomeSignatureClash` (fake overrides copy the attribute of their original).
    if super::special::is_hidden_to_overcome_signature_clash(crate::member_scopes::unwrap_fake_overrides(s)) {
        return R::Hidden;
    }
    let Some(status) = hidden_everywhere_beside_super_calls_status(crate::member_scopes::original_or_self(s)) else { return R::Visible };
    match status {
        JdkMemberStatus::Hidden if is_super_call => R::Visible,
        JdkMemberStatus::Hidden => R::Hidden,
        JdkMemberStatus::HiddenInDeclaringClassOnly if is_super_call || is_call_to_override => R::VisibleWithDeprecation,
        JdkMemberStatus::HiddenInDeclaringClassOnly => R::Hidden,
        JdkMemberStatus::HiddenFake if is_call_to_override => R::VisibleWithDeprecation,
        JdkMemberStatus::HiddenFake => R::Hidden,
        JdkMemberStatus::Visible | JdkMemberStatus::Drop => R::Visible,
    }
}

/// `wrapScopeWithJvmMapped`.
pub fn wrap_scope_with_jvm_mapped(
    ss: &'static ScopeSession,
    class: ClassSymbol,
    declared: NamesAwareRef,
    filter_out_jvm_platform_declarations: bool,
) -> NamesAwareRef {
    let class_id = class.class_id();
    let Some(java_class_id) = java_to_kotlin_class_map().map_kotlin_to_java(class_id.as_fq_name()) else {
        return declared;
    };
    let Some(java_class) = ss
        .env
        .class_symbol(java_class_id)
        .filter(|c| matches!(c.data().like, ktrs_sema::symbols::ClassLikeKind::Class(_)))
    else {
        return declared;
    };
    if FunctionTypeKind::of_class_id(class_id).is_some() || class_id == standard_class_ids().any {
        return declared;
    }
    let java_scope = if java_class.data().origin.is_java() {
        java_use_site_member_scope(ss, java_class)
    } else {
        ss.unsubstituted_scope(java_class)
    };
    JvmMappedScope::build(ss, class, java_class, declared, java_scope, filter_out_jvm_platform_declarations)
}

/// `JvmMappedScope`.
pub struct JvmMappedScope {
    ss: &'static ScopeSession,
    kotlin_class: ClassSymbol,
    java_class: ClassSymbol,
    declared: NamesAwareRef,
    java_scope: ScopeRef,
    filter_out_jvm_platform_declarations: bool,
    substitution: SmallVec<[(TypeParamId, TypeId); 4]>,
    is_mutable_container: bool,
    is_list: bool,
    is_final: bool,
    all_java_mapped_super_class_ids: Vec<ClassId>,
    callable_names: NameSet,
}

impl JvmMappedScope {
    fn build(
        ss: &'static ScopeSession,
        kotlin_class: ClassSymbol,
        java_class: ClassSymbol,
        declared: NamesAwareRef,
        java_scope: ScopeRef,
        filter_out_jvm_platform_declarations: bool,
    ) -> NamesAwareRef {
        let map = java_to_kotlin_class_map();
        let substitution = java_class
            .data()
            .type_parameters
            .iter()
            .zip(kotlin_class.data().type_parameters.iter())
            .map(|(f, t)| (*f, TypeId::type_parameter(*t, false)))
            .collect();
        let is_final = kotlin_class.data().status.get().is_some_and(|s| s.modality == Modality::Final);
        let is_mutable_container = map.is_mutable(kotlin_class.class_id().as_fq_name());
        let is_list = kotlin_class.class_id() == standard_class_ids().list;
        // `lookupSuperTypes(deep = true)` of the Java class, mapped back to Java names.
        let mut all = vec![java_class.class_id()];
        let mut stack = vec![java_class];
        let mut seen = vec![java_class];
        while let Some(c) = stack.pop() {
            for t in c.data().supertypes.get().map_or(&[][..], |s| &s[..]) {
                let Some(id) = t.class_id() else { continue };
                let mapped = map.map_kotlin_to_java(id.as_fq_name()).unwrap_or(id);
                if !all.contains(&mapped) {
                    all.push(mapped);
                }
                if let Some(sc) = ss.env.class_symbol(id) {
                    if !seen.contains(&sc) {
                        seen.push(sc);
                        stack.push(sc);
                    }
                }
            }
        }
        let mut callable_names: NameSet = declared.callable_names().clone();
        if is_final {
            let prefix = java_class.class_id().as_string();
            let sigs = &*JVM_BUILT_INS_SIGNATURES;
            for s in &sigs.visible_method_signatures_list {
                if sigs.mutable_method_signatures.contains(s) == is_mutable_container && s.starts_with(&prefix) {
                    let rest = &s[prefix.len() + 1..];
                    callable_names.insert(Name::new(&rest[..rest.find('(').expect("descriptor")]));
                }
            }
        } else {
            callable_names.extend(java_scope.callable_names().iter().copied());
        }
        if is_list {
            callable_names.insert(Name::new("getFirst"));
            callable_names.insert(Name::new("getLast"));
        }
        leak(JvmMappedScope {
            ss,
            kotlin_class,
            java_class,
            declared,
            java_scope,
            filter_out_jvm_platform_declarations,
            substitution,
            is_mutable_container,
            is_list,
            is_final,
            all_java_mapped_super_class_ids: all,
            callable_names,
        })
    }

    fn key(&self) -> usize {
        self as *const JvmMappedScope as usize
    }

    fn descriptor(&self, f: CallableSymbol) -> String {
        compute_jvm_descriptor(self.ss.env, f)
    }

    /// `FirJvmPlatformDeclarationFilter.isFunctionAvailable`.
    fn is_function_available(&self, f: CallableSymbol) -> bool {
        let platform_dependent = ktrs_sema::class_id!("kotlin/internal/PlatformDependent");
        let is_platform_dependent = f
            .data()
            .annotations
            .get()
            .is_some_and(|a| a.iter().any(|a| a.class_id == platform_dependent));
        if !is_platform_dependent {
            return true;
        }
        let d = self.descriptor(f);
        let mut found = false;
        self.java_scope
            .process_functions_by_name(f.name(), &mut |j| found |= self.descriptor(j) == d);
        found
    }

    /// `getJdkMethodStatus`.
    fn jdk_method_status(&self, descriptor: &str) -> JdkMemberStatus {
        let sigs = &*JVM_BUILT_INS_SIGNATURES;
        for c in &self.all_java_mapped_super_class_ids {
            let s = signature(*c, descriptor);
            if sigs.hidden_method_signatures.contains(&s) {
                return JdkMemberStatus::Hidden;
            }
            if sigs.visible_method_signatures.contains(&s) {
                return JdkMemberStatus::Visible;
            }
            if sigs.drop_list_method_signatures.contains(&s) {
                return JdkMemberStatus::Drop;
            }
        }
        JdkMemberStatus::HiddenInDeclaringClassOnly
    }

    fn is_declared_in_mapped_java_class(&self, s: CallableSymbol) -> bool {
        !is_from_supertypes(s) && containing_class_lookup_tag(s) == Some(self.java_class.class_id())
    }

    /// `isOverrideOfKotlinBuiltinPropertyGetter`.
    fn is_override_of_kotlin_builtin_property_getter(&self, s: CallableSymbol) -> bool {
        let no_params = s.data().signature.get().is_none_or(|sig| sig.value_parameters.is_empty());
        if !no_params {
            return false;
        }
        if BUILTIN_SPECIAL_GETTER_FQ_NAMES.contains(&self.java_class.class_id().as_fq_name().child(s.name())) {
            return true;
        }
        property_names_candidates_by_accessor_name(s.name()).into_iter().any(|n| {
            if !self.declared.callable_names().contains(&n) {
                return false;
            }
            let mut any = false;
            self.declared.process_properties_by_name(n, &mut |_| any = true);
            any
        })
    }

    /// `isMutabilityViolation`.
    fn is_mutability_violation(&self, s: CallableSymbol, descriptor: &str) -> bool {
        let sig = signature(self.java_class.class_id(), descriptor);
        if JVM_BUILT_INS_SIGNATURES.mutable_method_signatures.contains(&sig) != self.is_mutable_container {
            return true;
        }
        any_overridden_of(self.java_scope, OverriddenKind::Function, s, |o| {
            !is_from_supertypes(o) && containing_class_lookup_tag(o).is_some_and(|c| java_to_kotlin_class_map().is_mutable(c.as_fq_name()))
        })
    }

    /// `createMappedFunction` (`FirFakeOverrideGenerator.createCopyForFirFunction`).
    fn mapped_function(&self, s: CallableSymbol, status: JdkMemberStatus) -> CallableSymbol {
        let key = (self.key(), s);
        if let Some(m) = MAPPED.read().get(&key) {
            return *m;
        }
        let ctx = TypeContext::new(self.ss.env);
        let substitutor = substitutor_by_map(self.substitution.clone(), false);
        let subst = |t: TypeId| substitutor.substitute_or_self(ctx, t);
        let d = s.data();
        let mut data = CallableData::new(
            d.kind,
            ktrs_sema::name::CallableId::member(self.kotlin_class.class_id(), s.name()),
            d.origin,
        );
        data.type_parameters = d.type_parameters.clone();
        data.dispatch_receiver_type = (d.kind != CallableKind::Constructor).then(|| default_type(self.kotlin_class));
        data.original = Some(s);
        let n = CallableSymbol::alloc(data);
        let nd = n.data();
        let sig = d.signature.get().expect("JDK member signature");
        let mut new_sig: Signature = sig.clone();
        for p in new_sig.value_parameters.iter_mut() {
            p.ty = subst(p.ty);
            p.vararg_element = p.vararg_element.map(subst);
        }
        nd.status.set(*d.status.get().expect("status")).expect("fresh");
        nd.signature.set(new_sig).expect("fresh");
        nd.return_type.set(subst(*d.return_type.get().expect("return type"))).expect("fresh");
        nd.annotations.set(d.annotations.get().cloned().unwrap_or_default()).expect("fresh");
        nd.constant.set(None).expect("fresh");
        STATUS.write().insert(n, status);
        *MAPPED.write().entry(key).or_insert(n)
    }

    /// `createHiddenFakeFunction`.
    fn hidden_fake_function(&self, name: Name) -> CallableSymbol {
        let key = (self.key(), self.kotlin_class, name);
        if let Some(f) = HIDDEN_FAKES.read().get(&key) {
            return *f;
        }
        let mut data = CallableData::new(
            CallableKind::Function,
            ktrs_sema::name::CallableId::member(self.kotlin_class.class_id(), name),
            self.kotlin_class.data().origin,
        );
        data.dispatch_receiver_type = Some(default_type(self.kotlin_class));
        let f = CallableSymbol::alloc(data);
        let d = f.data();
        let rt = match self.kotlin_class.data().type_parameters.first() {
            Some(p) => TypeId::type_parameter(*p, false),
            None => TypeId::error(ktrs_sema::types::ErrorKind::Other("No type parameter found".into())),
        };
        d.status
            .set(Status {
                visibility: Visibility::Public,
                modality: Modality::Open,
                flags: 0,
            })
            .expect("fresh");
        d.signature.set(Signature::default()).expect("fresh");
        d.return_type.set(rt).expect("fresh");
        d.annotations.set(Box::new([])).expect("fresh");
        d.constant.set(None).expect("fresh");
        STATUS.write().insert(f, JdkMemberStatus::HiddenFake);
        *HIDDEN_FAKES.write().entry(key).or_insert(f)
    }

    fn mapped_constructor(&self, s: CallableSymbol) -> CallableSymbol {
        self.mapped_function(s, JdkMemberStatus::Visible)
    }
}

impl FirScope for JvmMappedScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        let mut declared: Vec<CallableSymbol> = Vec::new();
        self.declared.process_functions_by_name(name, &mut |s| {
            if !self.filter_out_jvm_platform_declarations || self.is_function_available(s) {
                declared.push(s);
                processor(s);
            }
        });
        let mut declared_signatures: Option<Vec<String>> = None;
        let mut needs_hidden_fake = self.is_list && matches!(name.as_str(), "getFirst" | "getLast");
        let mut jdk: Vec<CallableSymbol> = Vec::new();
        self.java_scope.process_functions_by_name(name, &mut |s| jdk.push(s));
        for s in jdk {
            let public_api = s.data().status.get().is_some_and(|st| {
                matches!(
                    st.visibility,
                    Visibility::Public | Visibility::Protected | Visibility::ProtectedAndPackage
                )
            });
            if !self.is_declared_in_mapped_java_class(s) || !public_api {
                continue;
            }
            let descriptor = self.descriptor(s);
            let sigs = declared_signatures.get_or_insert_with(|| {
                let mut v: Vec<String> = declared.iter().map(|d| self.descriptor(*d)).collect();
                if let Some(mutable) = java_to_kotlin_class_map().read_only_to_mutable(self.kotlin_class.class_id()) {
                    if let Some(m) = self.ss.env.class_symbol(mutable) {
                        self.ss
                            .declared_member_scope(m)
                            .process_functions_by_name(name, &mut |f| v.push(self.descriptor(f)));
                    }
                }
                v
            });
            if sigs.contains(&descriptor) {
                continue;
            }
            if JVM_SIGNATURES_FOR_RENAMED_BUILT_INS.contains(&signature(self.java_class.class_id(), &descriptor))
                || self.is_override_of_kotlin_builtin_property_getter(s)
            {
                continue;
            }
            // Overrides of members declared in built-ins (`contains(Object)` loaded as
            // `contains(E)`) are not additional JDK members.
            if any_overridden_of(self.java_scope, OverriddenKind::Function, s, |o| {
                matches!(
                    o.data().origin,
                    ktrs_sema::symbols::Origin::BuiltIns | ktrs_sema::symbols::Origin::Library { .. }
                )
            }) {
                continue;
            }
            if self.is_mutability_violation(s, &descriptor) {
                continue;
            }
            let status = self.jdk_method_status(&descriptor);
            if status == JdkMemberStatus::Drop {
                continue;
            }
            if matches!(status, JdkMemberStatus::Hidden | JdkMemberStatus::HiddenInDeclaringClassOnly) && self.is_final {
                continue;
            }
            let mapped = self.mapped_function(s, status);
            if needs_hidden_fake
                && self
                    .all_java_mapped_super_class_ids
                    .iter()
                    .any(|c| JVM_BUILT_INS_SIGNATURES.deprecated_list_methods.contains(&signature(*c, &descriptor)))
            {
                needs_hidden_fake = false;
            }
            processor(mapped);
        }
        if needs_hidden_fake {
            processor(self.hidden_fake_function(name));
        }
    }

    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared.process_properties_by_name(name, processor);
    }

    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        let mut kotlin_ctors: Vec<CallableSymbol> = Vec::new();
        self.declared.process_declared_constructors(&mut |c| kotlin_ctors.push(c));
        let ctx = TypeContext::new(self.ss.env);
        let mut java_ctors = Vec::new();
        self.java_scope.process_declared_constructors(&mut |c| java_ctors.push(c));
        for j in java_ctors {
            let jd = j.data();
            let public_api = jd.status.get().is_some_and(|st| {
                matches!(
                    st.visibility,
                    Visibility::Public | Visibility::Protected | Visibility::ProtectedAndPackage
                )
            });
            let deprecated = jd
                .annotations
                .get()
                .is_some_and(|a| a.iter().any(|a| a.class_id == standard_class_ids().annotations.deprecated));
            if !public_api || deprecated {
                continue;
            }
            if !JVM_BUILT_INS_SIGNATURES
                .visible_constructor_signatures
                .contains(&signature(self.java_class.class_id(), &self.descriptor(j)))
            {
                continue;
            }
            let params = &jd.signature.get().expect("signature").value_parameters;
            if params.len() == 1 && params[0].ty.lower_bound_if_flexible().class_id() == Some(self.kotlin_class.class_id()) {
                continue;
            }
            let shadowed = kotlin_ctors.iter().any(|k| {
                let kp = &k.data().signature.get().expect("signature").value_parameters;
                kp.len() == params.len()
                    && kp
                        .iter()
                        .zip(params.iter())
                        .all(|(a, b)| AbstractTypeChecker::equal_types_ctx(ctx, a.ty, b.ty, false, false))
            });
            if shadowed {
                continue;
            }
            processor(self.mapped_constructor(j));
        }
        kotlin_ctors.into_iter().for_each(processor);
    }

    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        self.declared.process_classifiers_by_name_with_substitution(name, processor);
    }
}

impl ContainingNamesAwareScope for JvmMappedScope {
    fn callable_names(&self) -> &NameSet {
        &self.callable_names
    }
    fn classifier_names(&self) -> &NameSet {
        self.declared.classifier_names()
    }
}

impl TypeScope for JvmMappedScope {
    fn process_direct_overridden_functions_with_base_scope(
        &self,
        _: CallableSymbol,
        _: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    ) -> ProcessorAction {
        ProcessorAction::None
    }
    fn process_direct_overridden_properties_with_base_scope(
        &self,
        _: CallableSymbol,
        _: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    ) -> ProcessorAction {
        ProcessorAction::None
    }
    fn describe(&self) -> String {
        format!(
            "JVM mapped scope for {}",
            crate::member_scopes::fir_class_id_string(self.kotlin_class.class_id())
        )
    }
}
