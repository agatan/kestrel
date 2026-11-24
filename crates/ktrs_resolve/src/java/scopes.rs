//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/{JavaScopeProvider.kt,
//! scopes/JavaClassMembersEnhancementScope.kt, scopes/JavaClassUseSiteMemberScope.kt,
//! scopes/JavaOverrideChecker.kt, scopes/JavaOverridabilityRules.kt,
//! scopes/JavaClassStaticUseSiteScope.kt, scopes/JavaClassStaticEnhancementScope.kt} from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Entry points (`JavaScopeProvider`): [`java_use_site_member_scope`] and
//! [`java_static_callable_member_scope`]; scopes are cached per scope session.
//!
//! The function part of `JavaClassUseSiteMemberScope` (`collectFunctions`, `processSpecialFunctions`,
//! `isVisibleInCurrentClass`) is in [`super::special`].
//!
//! Suspend views of Java methods taking a trailing `Continuation` (`replaceWithWrapperSymbolIfNeeded`)
//! are built in [`super::special`].

use std::sync::LazyLock;

use parking_lot::RwLock;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassMembers, ClassSymbol, Origin};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::type_utils::is_raw_flexible;
use ktrs_sema::typesystem::{TypeContext, TypeEnv};

use super::class_map::java_to_kotlin_class_map;
use super::enhancement::signature::{enhanced_intersection_override, enhanced_member_info, EnhancedSymbolsStorage};
use super::facade::{ensure_members, java_class_info, java_member_info};
use super::session::{JavaLanguageSettings, JavaSession};
use crate::member_scopes::concurrent::{leak, leak_slice, ScopeMap, ShardedMap};
use crate::member_scopes::intersection::{ResultOfIntersection, TypeIntersectionScopeContext};
use crate::member_scopes::override_checker::{
    choose_intersection_visibility_or_null, is_abstract_according_to_raw_status, OverrideChecker, PlatformSpecificOverridabilityRules,
    StandardOverrideChecker,
};
use crate::member_scopes::session::ScopeSession;
use crate::member_scopes::subst::ScopeSubstitutor;
use crate::member_scopes::{
    default_type, is_static_raw, process_all_overridden_in_scopes, raw_status, unwrap_fake_overrides, ClassifierSymbol, ContainingNamesAwareScope,
    FirScope, NameSet, NamesAwareRef, OverriddenKind, ProcessorAction, ScopeEnv, ScopeRef, TypeScope,
};

// ----------------------------------------------------------------------------- per-session context

/// The use-site session as a [`JavaSession`] (for enhancement in the use-site session).
pub struct ScopeEnvJavaSession {
    pub env: &'static dyn ScopeEnv,
    pub settings: JavaLanguageSettings,
}

impl JavaSession for ScopeEnvJavaSession {
    fn class_annotations(
        &self,
        id: ClassId,
    ) -> Option<&'static [ktrs_sema::symbols::AnnotationValue]> {
        // Use-site enhancement runs on published declarations. Class defaults are always
        // computed in their owning Java facade's session, via its annotations-only providers.
        self.env
            .class_symbol(id)
            .map(|c| c.data().annotations.get().map_or(&[][..], |a| &a[..]))
    }

    fn class_symbol(&self, id: ClassId) -> Option<ClassSymbol> {
        self.env.class_symbol(id)
    }
    fn type_env(&self) -> &dyn TypeEnv {
        self.env
    }
    fn settings(&self) -> &JavaLanguageSettings {
        &self.settings
    }
}

/// Java scope caches of one scope session (`JAVA_USE_SITE`, `JAVA_ENHANCEMENT`,
/// `JAVA_ENHANCEMENT_FOR_STATIC` scope keys, `FirEnhancedSymbolsStorage`).
pub struct JavaScopeContext {
    pub ss: &'static ScopeSession,
    pub storage: EnhancedSymbolsStorage,
    use_site: ShardedMap<ClassSymbol, ScopeRef>,
    statics: ShardedMap<ClassSymbol, Option<NamesAwareRef>>,
}

static CONTEXTS: LazyLock<RwLock<FxHashMap<usize, &'static JavaScopeContext>>> = LazyLock::new(Default::default);

/// The Java scope context of a scope session.
pub fn java_scope_context(ss: &'static ScopeSession) -> &'static JavaScopeContext {
    let key = ss as *const ScopeSession as usize;
    if let Some(c) = CONTEXTS.read().get(&key) {
        return c;
    }
    let session: &'static ScopeEnvJavaSession = leak(ScopeEnvJavaSession {
        env: ss.env,
        settings: JavaLanguageSettings::new(ss.env.language_version()),
    });
    let c = leak(JavaScopeContext {
        ss,
        storage: EnhancedSymbolsStorage::new(session),
        use_site: ShardedMap::new(),
        statics: ShardedMap::new(),
    });
    CONTEXTS.write().entry(key).or_insert(c)
}

fn members(class: ClassSymbol) -> &'static ClassMembers {
    ensure_members(class);
    class
        .data()
        .members
        .get()
        .unwrap_or_else(|| panic!("members of Java class {:?} were not built", class.class_id()))
}

/// `JavaScopeProvider.getUseSiteMemberScope`: the enhancement scope over the Java use-site scope.
///
/// The scope is also registered as the scope session's use-site scope of the class
/// (`ScopeSession::unsubstituted_scope`), so that substitution and supertype scopes built by the
/// member scopes use it. Supertypes of Java classes are registered before their scopes are
/// built; a Kotlin class extending a Java class needs its Java supertypes registered (or the
/// Java dispatch in `FirKotlinScopeProvider`'s place, `member_scopes::provider`) before its
/// use-site scope is built.
pub fn java_use_site_member_scope(ss: &'static ScopeSession, class: ClassSymbol) -> ScopeRef {
    let cx = java_scope_context(ss);
    let scope = cx.use_site.get_or_insert_with(class, || {
        let use_site = JavaClassUseSiteMemberScope::new(cx, class);
        let enhancement: &'static JavaClassMembersEnhancementScope = leak(JavaClassMembersEnhancementScope {
            cx,
            owner: class,
            use_site,
            enhanced_to_original: RwLock::new(FxHashMap::default()),
        });
        if class.data().like == ClassLikeKind::Class(ClassKind::AnnotationClass) {
            let names: FxHashSet<Name> = members(class)
                .callables
                .iter()
                .filter(|(_, v)| v.iter().any(|s| s.kind() == CallableKind::Function))
                .map(|(n, _)| *n)
                .collect();
            return leak(JavaAnnotationSyntheticPropertiesScope {
                owner: class,
                delegate: enhancement,
                names,
            }) as ScopeRef;
        }
        enhancement
    });
    ss.use_site.insert_if_absent(class, scope)
}

/// `FirClass.isThereLoopInSupertypes`: a supertype cycle reachable from the class (erroneous
/// Java sources can declare `A extends B`, `B extends A`).
fn is_there_loop_in_supertypes(ss: &ScopeSession, class: ClassSymbol) -> bool {
    fn dfs(ss: &ScopeSession, c: ClassSymbol, visited: &mut FxHashSet<ClassSymbol>, in_process: &mut Vec<ClassSymbol>) -> bool {
        if visited.contains(&c) {
            return false;
        }
        if in_process.contains(&c) {
            return true;
        }
        in_process.push(c);
        let supertypes: Vec<ClassSymbol> = c.data().supertypes.get().map_or(Vec::new(), |s| {
            s.iter().filter_map(|t| t.class_id().and_then(|id| ss.env.class_symbol(id))).collect()
        });
        for s in supertypes {
            if dfs(ss, s, visited, in_process) {
                return true;
            }
        }
        in_process.pop();
        visited.insert(c);
        false
    }
    dfs(ss, class, &mut FxHashSet::default(), &mut Vec::new())
}

/// Registers the Java use-site scopes of every Java class among `types` and their supertypes
/// (also behind Kotlin classes, e.g. `java.io.Serializable` of `kotlin.Enum`), so that the member
/// scopes find them in the scope session.
pub fn register_java_supertypes(ss: &'static ScopeSession, types: &[TypeId]) {
    let mut stack: Vec<ClassSymbol> = types.iter().filter_map(|t| t.class_id().and_then(|id| ss.env.class_symbol(id))).collect();
    let mut seen: FxHashSet<ClassSymbol> = FxHashSet::default();
    while let Some(c) = stack.pop() {
        if !seen.insert(c) {
            continue;
        }
        if c.data().origin.is_java() {
            java_use_site_member_scope(ss, c);
            continue;
        }
        if let Some(st) = c.data().supertypes.get() {
            stack.extend(st.iter().filter_map(|t| t.class_id().and_then(|id| ss.env.class_symbol(id))));
        }
    }
}

// ----------------------------------------------------------------------------- override checker

/// `JavaOverrideChecker`. Types of Java members are already converted, so
/// `toConeKotlinTypeProbablyFlexible` is the identity here.
pub struct JavaOverrideChecker {
    env: &'static dyn ScopeEnv,
    base_scopes: Option<&'static [ScopeRef]>,
    consider_return_type_kinds: bool,
}

impl JavaOverrideChecker {
    pub fn new(env: &'static dyn ScopeEnv, base_scopes: Option<&'static [ScopeRef]>, consider_return_type_kinds: bool) -> Self {
        JavaOverrideChecker {
            env,
            base_scopes,
            consider_return_type_kinds,
        }
    }

    fn ctx(&self) -> TypeContext<'_> {
        TypeContext::new(self.env)
    }

    fn subst(&self, s: &ScopeSubstitutor, t: TypeId) -> TypeId {
        s.substitute_or_self(self.ctx(), t)
    }

    /// `isEqualTypes(candidateType, baseType, substitutor)`.
    fn is_equal_types(&self, candidate: TypeId, base: TypeId, substitutor: &ScopeSubstitutor) -> bool {
        if is_raw_flexible(candidate) {
            return super::jvm_signatures::jvm_descriptor_representation(self.env, candidate)
                == super::jvm_signatures::jvm_descriptor_representation(self.env, base);
        }
        if let TypeKind::Flexible { lower, .. } = candidate.kind() {
            return self.is_equal_types(*lower, base, substitutor);
        }
        if let TypeKind::Flexible { lower, .. } = base.kind() {
            return self.is_equal_types(candidate, *lower, substitutor);
        }
        let ctx = self.ctx();
        if let (TypeKind::Class { .. }, TypeKind::Class { .. }) = (candidate.kind(), base.kind()) {
            let map = java_to_kotlin_class_map();
            let id = |t: TypeId| {
                let c = ctx.fully_expanded_type(t).class_id().expect("class type");
                map.read_only_to_mutable(c).unwrap_or(c)
            };
            let (c, b) = (id(candidate), id(base));
            if c != b {
                return false;
            }
            if c == standard_class_ids().array {
                let (ca, ba) = (candidate.type_arguments(), base.type_arguments());
                return match (ca.first().and_then(|p| p.type_or_none()), ba.first().and_then(|p| p.type_or_none())) {
                    (Some(x), Some(y)) => self.is_equal_types(x, y, substitutor),
                    (None, None) => ca.first() == Some(&Projection::Star) && ba.first() == Some(&Projection::Star),
                    _ => false,
                };
            }
            return true;
        }
        let a = self.subst(substitutor, candidate);
        let b = self.subst(substitutor, base);
        ctx.are_equal_type_constructors(ctx.type_constructor(a), ctx.type_constructor(b))
    }

    fn is_equal_types_full(
        &self,
        candidate: TypeId,
        base: TypeId,
        substitutor: &ScopeSubstitutor,
        force_box_candidate: bool,
        force_box_base: bool,
        dont_compare_primitivity: bool,
    ) -> bool {
        let c_prim = !force_box_candidate && self.is_primitive_in_java(candidate, false);
        let b_prim = !force_box_base && self.is_primitive_in_java(base, false);
        (dont_compare_primitivity || c_prim == b_prim) && self.is_equal_types(candidate, base, substitutor)
    }

    /// `ConeKotlinType.isPrimitiveInJava`.
    fn is_primitive_in_java(&self, t: TypeId, is_return_type: bool) -> bool {
        let ctx = self.ctx();
        if ctx.is_nullable_type(t) || ktrs_sema::typesystem::type_utils::has_enhanced_nullability(t) {
            return false;
        }
        let lower = t.lower_bound_if_flexible();
        let is_void = is_return_type && lower.class_id() == Some(standard_class_ids().unit);
        let is_primitive = lower.class_id().is_some_and(|c| standard_class_ids().primitive_types.contains(&c));
        is_primitive || is_void
    }

    /// `doesReturnTypesHaveSameKind`.
    pub(super) fn does_return_types_have_same_kind(&self, candidate: CallableSymbol, base: CallableSymbol) -> bool {
        let (Some(ct), Some(bt)) = (candidate.data().return_type.get().copied(), base.data().return_type.get().copied()) else {
            return true;
        };
        let c_prim = self.has_primitive_return_type_in_jvm(candidate, ct);
        if c_prim != self.has_primitive_return_type_in_jvm(base, bt) {
            return false;
        }
        if !c_prim {
            return true;
        }
        ct.lower_bound_if_flexible().class_id() == bt.lower_bound_if_flexible().class_id()
    }

    fn has_primitive_return_type_in_jvm(&self, f: CallableSymbol, t: TypeId) -> bool {
        if !self.is_primitive_in_java(t, true) {
            return false;
        }
        let mut found_non_primitive = false;
        if let Some(scopes) = self.base_scopes {
            process_all_overridden_in_scopes(scopes, OverriddenKind::Function, f, &mut |o| match o.data().return_type.get() {
                Some(rt) if !self.is_primitive_in_java(*rt, true) => {
                    found_non_primitive = true;
                    ProcessorAction::Stop
                }
                _ => ProcessorAction::Next,
            });
        }
        !found_non_primitive
    }

    /// `buildTypeParametersSubstitutorIfCompatible`: erases type parameters to their first bound.
    fn build_type_parameters_substitutor(&self, candidate: CallableSymbol, base: CallableSymbol) -> ScopeSubstitutor {
        if !is_type_parameter_dependent_callable(candidate) && !is_type_parameter_dependent_callable(base) {
            return ScopeSubstitutor::EMPTY;
        }
        let mut params: Vec<TypeParamId> = Vec::new();
        extract_type_parameters(candidate, &mut params);
        extract_type_parameters(base, &mut params);
        let map: SmallVec<[(TypeParamId, TypeId); 4]> = params
            .iter()
            .map(|p| (*p, find_first_bound_for_erasure(self.env, *p, &mut FxHashSet::default())))
            .collect();
        ScopeSubstitutor::by_map(map, false)
    }

    fn value_parameter_types(s: CallableSymbol) -> Vec<TypeId> {
        let Some(sig) = s.data().signature.get() else { return Vec::new() };
        sig.context_parameters
            .iter()
            .map(|p| p.ty)
            .chain(sig.receiver)
            .chain(sig.value_parameters.iter().map(|p| p.ty))
            .collect()
    }

    /// `hasSameValueParameterTypes` (`this` is a Java method: no receiver).
    fn has_same_value_parameter_types(&self, candidate: CallableSymbol, base: CallableSymbol) -> bool {
        let other = Self::value_parameter_types(base);
        let own: Vec<TypeId> = candidate
            .data()
            .signature
            .get()
            .map_or(Vec::new(), |s| s.value_parameters.iter().map(|p| p.ty).collect());
        if own.len() != other.len() {
            return false;
        }
        let substitutor = self.build_type_parameters_substitutor(candidate, base);
        let box_own = self.force_single_value_parameter_boxing(candidate);
        let box_other = self.force_single_value_parameter_boxing(base);
        let other_unwrapped = Self::value_parameter_types(unwrap_fake_overrides(base));
        let own_unwrapped = Self::value_parameter_types(unwrap_fake_overrides(candidate));
        (0..own.len()).all(|i| {
            let dont_compare = other_unwrapped.get(i).is_some_and(|t| is_type_parameter_dependent(*t))
                && own_unwrapped.get(i).is_some_and(|t| is_type_parameter_dependent(*t));
            self.is_equal_types_full(own[i], other[i], &substitutor, box_own, box_other, dont_compare)
        })
    }

    /// `forceSingleValueParameterBoxing`: `remove(E)` of a `MutableCollection<Int>` implementation.
    fn force_single_value_parameter_boxing(&self, f: CallableSymbol) -> bool {
        if f.name().as_str() != "remove" {
            return false;
        }
        let Some(sig) = f.data().signature.get() else { return false };
        if sig.receiver.is_some() || !sig.context_parameters.is_empty() || sig.value_parameters.len() != 1 {
            return false;
        }
        let t = self.ctx().fully_expanded_type(sig.value_parameters[0].ty).lower_bound_if_flexible();
        if t.class_id() != Some(standard_class_ids().int) {
            return false;
        }
        let mut overrides = false;
        if let Some(scopes) = self.base_scopes {
            let mutable_collection = standard_class_ids().mutable_collection;
            process_all_overridden_in_scopes(scopes, OverriddenKind::Function, f, &mut |o| {
                if crate::member_scopes::containing_class_lookup_tag(o) == Some(mutable_collection) {
                    overrides = true;
                    ProcessorAction::Stop
                } else {
                    ProcessorAction::Next
                }
            });
        }
        overrides
    }
}

impl OverrideChecker for JavaOverrideChecker {
    fn is_overridden_function(&self, candidate: CallableSymbol, base: CallableSymbol) -> bool {
        if is_static_raw(self.env, candidate) != is_static_raw(self.env, base) {
            return false;
        }
        if raw_status(self.env, base).visibility == Some(Visibility::Private) {
            return false;
        }
        if !self.has_same_value_parameter_types(candidate, base) {
            return false;
        }
        if matches!(candidate.data().origin, Origin::JavaSource { .. }) && matches!(base.data().origin, Origin::Source { .. }) {
            return true;
        }
        !self.consider_return_type_kinds || self.does_return_types_have_same_kind(candidate, base)
    }

    fn is_overridden_property(&self, candidate: CallableSymbol, base: CallableSymbol) -> bool {
        let st = raw_status(self.env, base);
        if st.modality == Some(ktrs_sema::hir::Modality::Final) || st.visibility == Some(Visibility::Private) {
            return false;
        }
        let receiver = base.data().signature.get().and_then(|s| s.receiver);
        let c_sig = candidate.data().signature.get();
        match candidate.kind() {
            CallableKind::Function => match receiver {
                None => c_sig.is_some_and(|s| s.value_parameters.is_empty()),
                Some(r) => match c_sig {
                    Some(s) if s.value_parameters.len() == 1 => {
                        self.is_equal_types_full(r, s.value_parameters[0].ty, &ScopeSubstitutor::EMPTY, false, false, false)
                    }
                    _ => false,
                },
            },
            CallableKind::Property => {
                let override_receiver = c_sig.and_then(|s| s.receiver);
                match (receiver, override_receiver) {
                    (None, o) => o.is_none(),
                    (Some(_), None) => false,
                    (Some(r), Some(o)) => self.is_equal_types_full(r, o, &ScopeSubstitutor::EMPTY, false, false, false),
                }
            }
            _ => false,
        }
    }

    fn choose_intersection_visibility(&self, overrides: &[CallableSymbol], dispatch_class: Option<ClassSymbol>) -> Visibility {
        // Java may inherit several implementations as long as one comes from a class.
        if dispatch_class.is_some_and(|c| c.data().origin.is_java()) {
            let from_class = overrides.iter().find(|o| {
                !is_abstract_according_to_raw_status(**o)
                    && crate::member_scopes::containing_class_lookup_tag(**o)
                        .and_then(|c| self.env.class_symbol(c))
                        .is_some_and(|c| c.data().like == ClassLikeKind::Class(ClassKind::Class))
            });
            if let Some(o) = from_class {
                if let Some(v) = raw_status(self.env, *o).visibility {
                    return v;
                }
            }
        }
        choose_intersection_visibility_or_null(overrides).unwrap_or(Visibility::Unknown)
    }
}

fn is_type_parameter_dependent(t: TypeId) -> bool {
    match t.kind() {
        TypeKind::Flexible { lower, .. } => is_type_parameter_dependent(*lower),
        TypeKind::DefinitelyNotNull { original } => is_type_parameter_dependent(*original),
        TypeKind::TypeParameter { .. } => true,
        TypeKind::Class { args, .. } => args.iter().any(|a| a.type_or_none().is_some_and(is_type_parameter_dependent)),
        _ => false,
    }
}

fn is_type_parameter_dependent_callable(s: CallableSymbol) -> bool {
    let d = s.data();
    !d.type_parameters.is_empty()
        || d.return_type.get().is_some_and(|t| is_type_parameter_dependent(*t))
        || d.signature.get().is_some_and(|sig| {
            sig.receiver.is_some_and(is_type_parameter_dependent)
                || (d.kind == CallableKind::Function && sig.value_parameters.iter().any(|p| is_type_parameter_dependent(p.ty)))
        })
}

fn extract_from_type(t: TypeId, out: &mut Vec<TypeParamId>) {
    match t.kind() {
        TypeKind::Flexible { lower, .. } => extract_from_type(*lower, out),
        TypeKind::DefinitelyNotNull { original } => extract_from_type(*original, out),
        TypeKind::TypeParameter { param, .. } if !out.contains(param) => out.push(*param),
        TypeKind::Class { args, .. } => args.iter().filter_map(|a| a.type_or_none()).for_each(|a| extract_from_type(a, out)),
        TypeKind::Intersection { types, .. } => types.iter().for_each(|a| extract_from_type(*a, out)),
        _ => {}
    }
}

fn extract_type_parameters(s: CallableSymbol, out: &mut Vec<TypeParamId>) {
    let d = s.data();
    for p in d.type_parameters.iter() {
        if !out.contains(p) {
            out.push(*p);
        }
    }
    if let Some(t) = d.return_type.get() {
        extract_from_type(*t, out);
    }
    if let Some(sig) = d.signature.get() {
        if let Some(r) = sig.receiver {
            extract_from_type(r, out);
        }
        if d.kind == CallableKind::Function {
            sig.value_parameters.iter().for_each(|p| extract_from_type(p.ty, out));
        }
    }
}

/// `findFirstBoundForErasure`.
fn find_first_bound_for_erasure(env: &dyn ScopeEnv, p: TypeParamId, visited: &mut FxHashSet<TypeParamId>) -> TypeId {
    let already = !visited.insert(p);
    let bounds = env.type_parameter_bounds(p);
    let Some(first) = bounds.first().copied() else {
        panic!("type parameter {} has no bound", p.name().as_str())
    };
    match ktrs_sema::typesystem::type_utils::unwrap_lower_bound(first).kind() {
        TypeKind::TypeParameter { param, .. } if !already => find_first_bound_for_erasure(env, *param, visited),
        _ => first,
    }
}

/// `JavaOverridabilityRules` (`FirSession.platformSpecificOverridabilityRules` on the JVM).
pub struct JavaOverridabilityRules {
    java: JavaOverrideChecker,
    standard: StandardOverrideChecker,
}

impl JavaOverridabilityRules {
    pub fn new(env: &'static dyn ScopeEnv) -> JavaOverridabilityRules {
        JavaOverridabilityRules {
            java: JavaOverrideChecker::new(env, None, false),
            standard: StandardOverrideChecker::new(env),
        }
    }

    /// `isOriginallyFromJava`: the unwrapped declaration is an enhanced Java member (every Java
    /// member seen in a scope is one upstream, `FirDeclarationOrigin.Enhancement`; here the
    /// members of JDK classes reached through mapped Kotlin classes have the Java origin only).
    fn is_originally_from_java(s: CallableSymbol) -> bool {
        let unwrapped = unwrap_fake_overrides(s);
        enhanced_member_info(unwrapped).is_some() || unwrapped.data().origin.is_java()
    }
}

impl PlatformSpecificOverridabilityRules for JavaOverridabilityRules {
    fn is_overridden_function(&self, candidate: CallableSymbol, base: CallableSymbol) -> Option<bool> {
        if !(Self::is_originally_from_java(candidate) || Self::is_originally_from_java(base)) {
            return None;
        }
        Some(self.java.is_overridden_function(candidate, base) && self.standard.is_overridden_function(candidate, base))
    }

    fn is_overridden_property(&self, candidate: CallableSymbol, base: CallableSymbol) -> Option<bool> {
        if !(Self::is_originally_from_java(candidate) || Self::is_originally_from_java(base)) {
            return None;
        }
        Some(self.java.is_overridden_property(candidate, base))
    }

    fn choose_intersection_visibility(&self, overrides: &[CallableSymbol], dispatch_class: Option<ClassSymbol>) -> Option<Visibility> {
        Some(self.java.choose_intersection_visibility(overrides, dispatch_class))
    }
}

// ----------------------------------------------------------------------------- use-site scope

pub(super) type Results = &'static [&'static ResultOfIntersection];

pub(super) struct MembersEntry {
    pub(super) members: &'static [CallableSymbol],
    pub(super) direct_overridden: &'static [(CallableSymbol, Results)],
    /// `functionsFromSupertypes[name]` / `propertiesFromSupertypes[name]`.
    pub(super) from_supertypes: Results,
}

/// The scope `findGetterOverride` / `findSetterOverride` read the accessor candidates from.
#[derive(Clone, Copy)]
pub(super) enum AccessorScope {
    /// `declaredMemberScope`.
    Declared,
    /// One of `superTypeScopes`.
    Super(ScopeRef),
    /// The use-site scope itself (`this@JavaClassUseSiteMemberScope`).
    UseSite,
}

/// `JavaClassUseSiteMemberScope` (fast path only, see the module docs).
pub struct JavaClassUseSiteMemberScope {
    pub class: ClassSymbol,
    pub(super) cx: &'static JavaScopeContext,
    pub(super) override_checker: &'static JavaOverrideChecker,
    super_type_scopes: &'static [ScopeRef],
    pub(super) context: &'static TypeIntersectionScopeContext,
    members: &'static ClassMembers,
    callable_names: NameSet,
    classifier_names: NameSet,
    functions: ScopeMap<Name, &'static MembersEntry>,
    properties: ScopeMap<Name, &'static MembersEntry>,
}

impl JavaClassUseSiteMemberScope {
    fn new(cx: &'static JavaScopeContext, class: ClassSymbol) -> &'static JavaClassUseSiteMemberScope {
        let ss = cx.ss;
        let members = members(class);
        let super_types = if is_there_loop_in_supertypes(ss, class) {
            vec![ss.env.class_symbol(standard_class_ids().any).map_or_else(
                || TypeId::class(standard_class_ids().any, ktrs_sema::types::Args::new(), false),
                default_type,
            )]
        } else {
            ss.lookup_super_types(class, true)
        };
        register_java_supertypes(ss, &super_types);
        let scopes: Vec<ScopeRef> = super_types.into_iter().filter_map(|t| ss.scope_for_supertype(t, class)).collect();
        let super_type_scopes = leak_slice(scopes);
        let override_checker = leak(JavaOverrideChecker::new(ss.env, Some(super_type_scopes), true));
        // `overrideCheckerForIntersection = null`: the members of the supertypes are grouped by the
        // class's own `JavaOverrideChecker` (erased signatures), so `Dictionary.get(Object)` and
        // `Map.get(K)` are one group in `Hashtable`.
        let context = TypeIntersectionScopeContext::new(ss, override_checker, super_type_scopes, default_type(class), true);
        let mut callable_names: NameSet = members.callables.keys().copied().collect();
        let mut classifier_names: NameSet = members.classifiers.keys().copied().collect();
        for s in super_type_scopes {
            callable_names.extend(s.callable_names().iter().copied());
            classifier_names.extend(s.classifier_names().iter().copied());
        }
        leak(JavaClassUseSiteMemberScope {
            class,
            cx,
            override_checker,
            super_type_scopes,
            context,
            members,
            callable_names,
            classifier_names,
            functions: ScopeMap::new(),
            properties: ScopeMap::new(),
        })
    }

    pub(super) fn declared(&self, name: Name) -> &'static [CallableSymbol] {
        self.members.callables.get(&name).map_or(&[], |v| &v[..])
    }

    pub(super) fn intern(results: Vec<ResultOfIntersection>) -> Results {
        leak_slice(results.into_iter().map(|r| leak(r) as &'static ResultOfIntersection).collect())
    }

    /// `collectDirectOverriddenForDeclared` + `collectNonOverriddenDeclarations` for one kind.
    fn collect(&self, name: Name, kind: OverriddenKind) -> MembersEntry {
        if kind == OverriddenKind::Function {
            return self.collect_functions(name);
        }
        let mut destination: Vec<CallableSymbol> = Vec::new();
        let mut direct: Vec<(CallableSymbol, Results)> = Vec::new();
        let all_from_supertypes: Results = Self::intern(self.context.collect_intersection_results_for_callables(name, kind));
        let (fields_from_supertypes, from_supertypes): (Vec<&'static ResultOfIntersection>, Vec<&'static ResultOfIntersection>) =
            if kind == OverriddenKind::Property {
                all_from_supertypes.iter().partition(
                    |r| matches!(r, ResultOfIntersection::SingleMember { chosen_symbol, .. } if chosen_symbol.kind() == CallableKind::Field),
                )
            } else {
                (Vec::new(), all_from_supertypes.to_vec())
            };
        let declared: Vec<CallableSymbol> = self
            .declared(name)
            .iter()
            .copied()
            .filter(|s| match kind {
                OverriddenKind::Function => s.kind() == CallableKind::Function,
                OverriddenKind::Property => matches!(s.kind(), CallableKind::Field | CallableKind::Property),
            })
            .collect();
        destination.extend(declared.iter().copied());
        match kind {
            OverriddenKind::Function => unreachable!("functions are collected by `collect_functions`"),
            OverriddenKind::Property => {
                // `collectProperties`: a field from a Java superclass (unless shadowed), then the
                // properties from supertypes, overridden by synthetic properties of getters.
                if let Some(f) = fields_from_supertypes.first() {
                    let field = f.chosen_symbol();
                    if !declared.iter().any(|d| d.name() == field.name()) {
                        destination.push(field);
                    }
                }
                for r in &from_supertypes {
                    let chosen = r.chosen_symbol();
                    let override_in_class = self.synthetic_property_from_override(r);
                    let s = override_in_class.unwrap_or(chosen);
                    direct.push((s, leak_slice(vec![*r])));
                    destination.push(s);
                }
            }
        }
        MembersEntry {
            members: leak_slice(destination),
            direct_overridden: leak_slice(direct),
            from_supertypes: all_from_supertypes,
        }
    }

    /// `syntheticPropertyFromOverride`: a Kotlin property implemented by a Java getter (and
    /// setter) in this class or another supertype becomes a synthetic property of the class.
    fn synthetic_property_from_override(&self, r: &'static ResultOfIntersection) -> Option<CallableSymbol> {
        r.overridden_members().iter().find_map(|m| {
            let p = m.member;
            if !matches!(p.kind(), CallableKind::Property | CallableKind::SyntheticProperty) || raw_status(self.cx.ss.env, p).visibility == Some(Visibility::Private) {
                return None;
            }
            self.create_override_property(p, None).or_else(|| {
                self.super_type_scopes.iter().filter(|scope| !std::ptr::eq(**scope, m.base_scope)).find_map(|scope| self.create_override_property(p, Some(*scope)))
            })
        })
    }

    fn can_use_special_getters(&self) -> bool {
        fn has_kotlin_super(scope: &JavaClassUseSiteMemberScope, class: ClassSymbol, visited: &mut FxHashSet<ClassSymbol>) -> bool {
            if !visited.insert(class) {
                return false;
            }
            let data = class.data();
            if data.origin.is_java() {
                return data.supertypes.get().is_some_and(|types| types.iter().filter_map(|t| t.class_id().and_then(|id| scope.cx.ss.env.class_symbol(id))).any(|c| has_kotlin_super(scope, c, visited)));
            }
            !matches!(data.like, ClassLikeKind::Class(ClassKind::Interface))
                && data.origin != Origin::BuiltIns
                && !(class.class_id().package().starts_with(FqName::parse("kotlin")) && java_to_kotlin_class_map().is_mapped_kotlin_class(class.class_id()))
        }
        !has_kotlin_super(self, self.class, &mut FxHashSet::default())
    }

    /// `FirPropertySymbol.findGetterOverride(scope)`.
    pub(super) fn find_getter_override(&self, property: CallableSymbol, scope: AccessorScope) -> Option<CallableSymbol> {
        let getter_name = if self.can_use_special_getters() {
            self.builtin_special_property_getter_name(property).map(|name| name.as_str().to_owned())
        } else {
            None
        }.unwrap_or_else(|| getter_name(property.name()));
        self.find_accessor_override(property, &getter_name, 0, scope)
    }

    /// `FirPropertySymbol.findSetterOverride(scope)`.
    pub(super) fn find_setter_override(&self, property: CallableSymbol, scope: AccessorScope) -> Option<CallableSymbol> {
        self.find_accessor_override(property, &setter_name(property.name()), 1, scope)
    }

    fn create_override_property(&self, property: CallableSymbol, scope: Option<ScopeRef>) -> Option<CallableSymbol> {
        let accessor_scope = scope.map_or(AccessorScope::Declared, AccessorScope::Super);
        let getter = self.find_getter_override(property, accessor_scope)?;
        let setter = if property.data().status.get().is_some_and(|s| s.has(sf::IS_VAR)) {
            let setter = self.find_setter_override(property, accessor_scope)?;
            if crate::member_scopes::status(setter).modality != crate::member_scopes::status(getter).modality {
                return None;
            }
            Some(setter)
        } else {
            None
        };
        let modality = scope.map(|_| {
            let rank = |m| match m { Modality::Final => 0, Modality::Sealed => 1, Modality::Open => 2, Modality::Abstract => 3 };
            let property_modality = crate::member_scopes::status(property).modality;
            let getter_modality = crate::member_scopes::status(getter).modality;
            if rank(property_modality) < rank(getter_modality) { property_modality } else { getter_modality }
        });
        Some(super::synthetic::java_overridden_synthetic_property(self.class, property.name(), getter, setter, modality))
    }

    /// `findGetterOverride` (`extra_params == 0`) / `findSetterOverride` (`extra_params == 1`): the
    /// receiver and the context parameters of the property are leading value parameters of the
    /// Java accessor (`checkValueParameters`, compared by their JVM descriptors).
    fn find_accessor_override(&self, property: CallableSymbol, name: &str, extra_params: usize, scope: AccessorScope) -> Option<CallableSymbol> {
        let env = self.cx.ss.env;
        let sig = property.data().signature.get()?;
        let receivers: Vec<TypeId> = sig.context_parameters.iter().map(|p| p.ty).chain(sig.receiver).collect();
        let property_type = property.data().return_type.get().copied();
        let ctx = TypeContext::new(env);
        let mut candidates = Vec::new();
        match scope {
            AccessorScope::Super(scope) => scope.process_functions_by_name(Name::new(name), &mut |c| candidates.push(c)),
            AccessorScope::Declared => candidates.extend_from_slice(self.declared(Name::new(name))),
            AccessorScope::UseSite => candidates.extend_from_slice(self.entry(Name::new(name), OverriddenKind::Function).members),
        }
        candidates.into_iter().find(|c| {
            let Some(csig) = c.data().signature.get() else { return false };
            if c.kind() != CallableKind::Function || csig.value_parameters.len() != receivers.len() + extra_params {
                return false;
            }
            let representation = |t: TypeId| super::jvm_signatures::jvm_descriptor_representation(env, t);
            if receivers.iter().zip(&csig.value_parameters).any(|(r, p)| representation(*r) != representation(p.ty)) {
                return false;
            }
            // `isAcceptableAsAccessorOverride`: no accessors with type parameters from Kotlin (KT-59038).
            if !(c.data().origin.is_java() || java_member_info(*c).is_some() || enhanced_member_info(*c).is_some() || c.data().type_parameters.is_empty()) {
                return false;
            }
            let rt = *c.data().return_type.get().expect("Java member return type");
            match (extra_params, property_type) {
                (0, None) => true,
                (0, Some(pt)) => ktrs_sema::typesystem::AbstractTypeChecker::is_subtype_of_ctx(ctx, rt, pt, false),
                (_, Some(pt)) => {
                    rt.lower_bound_if_flexible().class_id() == Some(standard_class_ids().unit)
                        && ktrs_sema::typesystem::AbstractTypeChecker::equal_types_ctx(ctx, csig.value_parameters[receivers.len()].ty, pt, false, false)
                }
                _ => false,
            }
        })
    }

    pub(super) fn entry(&self, name: Name, kind: OverriddenKind) -> &'static MembersEntry {
        match kind {
            OverriddenKind::Function => self.functions.get_or_insert_with(name, || leak(self.collect(name, kind))),
            OverriddenKind::Property => self.properties.get_or_insert_with(name, || leak(self.collect(name, kind))),
        }
    }

    fn process_direct_overridden(
        &self,
        symbol: CallableSymbol,
        kind: OverriddenKind,
        processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    ) -> ProcessorAction {
        let entry = match kind {
            OverriddenKind::Function => self.functions.get(&symbol.name()),
            OverriddenKind::Property => self.properties.get(&symbol.name()),
        };
        let Some(entry) = entry else { return ProcessorAction::None };
        // Declared members (and synthetic property overrides) know their direct overridden;
        // members inherited from supertypes are the chosen symbols of intersection results.
        let results: SmallVec<[&'static ResultOfIntersection; 2]> = match entry.direct_overridden.iter().find(|(s, _)| *s == symbol) {
            Some((_, r)) => r.iter().copied().collect(),
            None => match entry.from_supertypes.iter().copied().find(|r| r.chosen_symbol() == symbol) {
                Some(r) => smallvec::smallvec![r],
                None => return ProcessorAction::None,
            },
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

    /// `getDirectOverriddenMembers` (requires prewarm).
    fn direct_overridden_members(&self, symbol: CallableSymbol, kind: OverriddenKind) -> Vec<CallableSymbol> {
        let mut out = Vec::new();
        self.process_direct_overridden(symbol, kind, &mut |s, _| {
            if !out.contains(&s) {
                out.push(s);
            }
            ProcessorAction::Next
        });
        out
    }

    pub fn super_type_scopes(&self) -> &'static [ScopeRef] {
        self.super_type_scopes
    }
}

/// `JvmAbi.getterName`.
pub fn getter_name(property: Name) -> String {
    let s = property.as_str();
    if s.starts_with("is") && s.len() > 2 && !s[2..].starts_with(|c: char| c.is_ascii_lowercase()) {
        s.to_string()
    } else {
        format!("get{}", capitalize_ascii(s))
    }
}

/// `JvmAbi.setterName`.
pub fn setter_name(property: Name) -> String {
    let s = property.as_str();
    if s.starts_with("is") && s.len() > 2 && !s[2..].starts_with(|c: char| c.is_ascii_lowercase()) {
        format!("set{}", &s[2..])
    } else {
        format!("set{}", capitalize_ascii(s))
    }
}

fn capitalize_ascii(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

impl FirScope for JavaClassUseSiteMemberScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if !self.callable_names.contains(&name) {
            return;
        }
        self.entry(name, OverriddenKind::Function).members.iter().for_each(|s| processor(*s));
    }
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if !self.callable_names.contains(&name) {
            return;
        }
        self.entry(name, OverriddenKind::Property).members.iter().for_each(|s| processor(*s));
    }
    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        if !self.classifier_names.contains(&name) {
            return;
        }
        if let Some(id) = self.members.classifiers.get(&name) {
            if let Some(c) = self.cx.ss.env.class_symbol(*id) {
                processor(ClassifierSymbol::Class(c), &ScopeSubstitutor::EMPTY);
                return;
            }
        }
        self.context.process_classifiers_by_name_with_substitution(name, processor);
    }
    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.members.constructors.iter().for_each(|c| processor(*c));
    }
}

impl ContainingNamesAwareScope for JavaClassUseSiteMemberScope {
    fn callable_names(&self) -> &NameSet {
        &self.callable_names
    }
    fn classifier_names(&self) -> &NameSet {
        &self.classifier_names
    }
}

impl TypeScope for JavaClassUseSiteMemberScope {
    fn process_direct_overridden_functions_with_base_scope(
        &self,
        f: CallableSymbol,
        p: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    ) -> ProcessorAction {
        self.process_direct_overridden(f, OverriddenKind::Function, p)
    }
    fn process_direct_overridden_properties_with_base_scope(
        &self,
        f: CallableSymbol,
        p: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    ) -> ProcessorAction {
        self.process_direct_overridden(f, OverriddenKind::Property, p)
    }
    fn describe(&self) -> String {
        format!(
            "Java use site scope of {}",
            crate::member_scopes::fir_class_id_string(self.class.class_id())
        )
    }
}

// ----------------------------------------------------------------------------- enhancement scope

/// `JavaClassMembersEnhancementScope`.
pub struct JavaClassMembersEnhancementScope {
    cx: &'static JavaScopeContext,
    owner: ClassSymbol,
    pub use_site: &'static JavaClassUseSiteMemberScope,
    enhanced_to_original: RwLock<FxHashMap<CallableSymbol, CallableSymbol>>,
}

impl JavaClassMembersEnhancementScope {
    fn enhance(&self, original: CallableSymbol, kind: Option<OverriddenKind>) -> CallableSymbol {
        let own = java_member_info(original).is_some_and(|i| i.class == self.owner);
        let enhanced = if own {
            let overridden = match kind {
                Some(k) => self.use_site.direct_overridden_members(original, k),
                None => Vec::new(),
            };
            self.cx.storage.enhanced(original, &overridden)
        } else if let Some(accessors) = self.own_synthetic_property_accessors(original) {
            // `FirSyntheticProperty`: its Java accessors are enhanced against the properties it overrides.
            let overridden = self.use_site.direct_overridden_members(original, OverriddenKind::Property);
            let getter = accessors.getter.expect("synthetic property getter");
            let enhanced_getter = self.cx.storage.enhanced(getter, &overridden);
            let enhanced_setter = accessors.setter.map(|s| self.cx.storage.enhanced(s, &overridden));
            if enhanced_getter == getter && enhanced_setter == accessors.setter {
                return original;
            }
            super::synthetic::java_overridden_synthetic_property_with_accessors(original, enhanced_getter, enhanced_setter)
        } else if kind == Some(OverriddenKind::Function) && self.is_enhanceable_intersection(original) {
            let overridden = self.use_site.direct_overridden_members(original, OverriddenKind::Function);
            enhanced_intersection_override(&self.cx.storage, original, &overridden)
        } else {
            return original;
        };
        if enhanced != original {
            self.enhanced_to_original.write().insert(enhanced, original);
        }
        enhanced
    }

    /// The accessors of a `FirJavaOverriddenSyntheticPropertySymbol` of this class.
    fn own_synthetic_property_accessors(&self, s: CallableSymbol) -> Option<ktrs_sema::symbols::PropertyAccessors> {
        if s.kind() != CallableKind::SyntheticProperty || s.data().id.class != Some(self.owner.class_id()) {
            return None;
        }
        super::synthetic::synthetic_property_accessors(s)
    }

    /// `isEnhanceableIntersection`: an intersection override of this class (not an inherited
    /// one) whose key is an enhanced Java member.
    fn is_enhanceable_intersection(&self, s: CallableSymbol) -> bool {
        crate::member_scopes::is_intersection_override(s)
            && s.data().dispatch_receiver_type.and_then(|t| t.class_id()) == Some(self.owner.class_id())
            && enhanced_member_info(unwrap_fake_overrides(s)).is_some()
    }

    fn original(&self, s: CallableSymbol) -> CallableSymbol {
        self.enhanced_to_original.read().get(&s).copied().unwrap_or(s)
    }
}

impl FirScope for JavaClassMembersEnhancementScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.use_site
            .process_functions_by_name(name, &mut |o| processor(self.enhance(o, Some(OverriddenKind::Function))));
    }
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.use_site.process_properties_by_name(name, &mut |o| processor(self.enhance(o, None)));
    }
    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        self.use_site.process_classifiers_by_name_with_substitution(name, processor);
    }
    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.use_site.process_declared_constructors(&mut |o| processor(self.enhance(o, None)));
    }
}

impl ContainingNamesAwareScope for JavaClassMembersEnhancementScope {
    fn callable_names(&self) -> &NameSet {
        self.use_site.callable_names()
    }
    fn classifier_names(&self) -> &NameSet {
        self.use_site.classifier_names()
    }
}

impl TypeScope for JavaClassMembersEnhancementScope {
    fn process_direct_overridden_functions_with_base_scope(
        &self,
        f: CallableSymbol,
        p: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    ) -> ProcessorAction {
        self.use_site.process_direct_overridden(self.original(f), OverriddenKind::Function, p)
    }
    fn process_direct_overridden_properties_with_base_scope(
        &self,
        f: CallableSymbol,
        p: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    ) -> ProcessorAction {
        self.use_site.process_direct_overridden(self.original(f), OverriddenKind::Property, p)
    }
    fn describe(&self) -> String {
        format!(
            "Java enhancement scope for {}",
            crate::member_scopes::fir_class_id_string(self.owner.class_id())
        )
    }
}

// ----------------------------------------------------------------------------- annotations

/// `JavaAnnotationSyntheticPropertiesScope`: the methods of a Java annotation class are its
/// properties (`annotation.value`).
pub struct JavaAnnotationSyntheticPropertiesScope {
    owner: ClassSymbol,
    delegate: &'static JavaClassMembersEnhancementScope,
    names: FxHashSet<Name>,
}

impl FirScope for JavaAnnotationSyntheticPropertiesScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if self.names.contains(&name) {
            return;
        }
        self.delegate.process_functions_by_name(name, processor);
    }
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if !self.names.contains(&name) {
            return;
        }
        self.delegate.process_functions_by_name(name, &mut |f| {
            processor(super::synthetic::java_annotation_synthetic_property(self.owner, f))
        });
    }
    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        self.delegate.process_classifiers_by_name_with_substitution(name, processor);
    }
    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.delegate.process_declared_constructors(processor);
    }
}

impl ContainingNamesAwareScope for JavaAnnotationSyntheticPropertiesScope {
    fn callable_names(&self) -> &NameSet {
        self.delegate.callable_names()
    }
    fn classifier_names(&self) -> &NameSet {
        self.delegate.classifier_names()
    }
}

impl TypeScope for JavaAnnotationSyntheticPropertiesScope {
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
            "Java annotation synthetic properties scope for {}",
            crate::member_scopes::fir_class_id_string(self.owner.class_id())
        )
    }
}

// ----------------------------------------------------------------------------- static scope

/// `JavaClassStaticEnhancementScope` over `JavaClassStaticUseSiteScope`.
pub struct JavaClassStaticScope {
    cx: &'static JavaScopeContext,
    class: ClassSymbol,
    members: &'static ClassMembers,
    super_class_scope: Option<NamesAwareRef>,
    super_types_scopes: Vec<NamesAwareRef>,
    override_checker: JavaOverrideChecker,
    callable_names: NameSet,
    classifier_names: NameSet,
}

/// `JavaScopeProvider.getStaticCallableMemberScope`.
pub fn java_static_callable_member_scope(ss: &'static ScopeSession, class: ClassSymbol) -> Option<NamesAwareRef> {
    static_scope(java_scope_context(ss), class, &mut Vec::new())
}

fn static_scope(cx: &'static JavaScopeContext, class: ClassSymbol, visited: &mut Vec<ClassSymbol>) -> Option<NamesAwareRef> {
    java_class_info(class)?;
    if visited.contains(&class) {
        return None;
    }
    if let Some(s) = cx.statics.get(&class) {
        return s;
    }
    visited.push(class);
    let env = cx.ss.env;
    let supertypes = |c: ClassSymbol| -> Vec<ClassSymbol> {
        c.data().supertypes.get().map_or(Vec::new(), |s| {
            s.iter().filter_map(|t| t.class_id().and_then(|id| env.class_symbol(id))).collect()
        })
    };
    // `findJavaSuperClass`.
    let mut super_class = None;
    let mut current = class;
    loop {
        let next = supertypes(current)
            .into_iter()
            .find(|c| c.class_id() != standard_class_ids().any && c.data().like == ClassLikeKind::Class(ClassKind::Class));
        match next {
            Some(n) if n.data().origin.is_java() => {
                super_class = Some(n);
                break;
            }
            Some(n) => current = n,
            None => break,
        }
    }
    let super_class_scope = super_class.and_then(|c| static_scope(cx, c, visited));
    // `findClosestJavaSuperTypes`.
    let mut closest: Vec<ClassSymbol> = Vec::new();
    let mut stack: Vec<ClassSymbol> = supertypes(class);
    let mut seen: Vec<ClassSymbol> = Vec::new();
    while let Some(c) = stack.pop() {
        if seen.contains(&c) {
            continue;
        }
        seen.push(c);
        if c.data().origin.is_java() {
            closest.push(c);
        } else {
            stack.extend(supertypes(c));
        }
    }
    let super_types_scopes: Vec<NamesAwareRef> = closest.into_iter().filter_map(|c| static_scope(cx, c, visited)).collect();
    visited.pop();
    let members = members(class);
    let mut callable_names: NameSet = members.static_callables.keys().copied().collect();
    let mut classifier_names: NameSet = members.classifiers.keys().copied().collect();
    for s in &super_types_scopes {
        callable_names.extend(s.callable_names().iter().copied());
        classifier_names.extend(s.classifier_names().iter().copied());
    }
    let scope: NamesAwareRef = leak(JavaClassStaticScope {
        cx,
        class,
        members,
        super_class_scope,
        super_types_scopes,
        override_checker: JavaOverrideChecker::new(env, None, false),
        callable_names,
        classifier_names,
    });
    Some(cx.statics.insert_if_absent(class, Some(scope)).unwrap_or(scope))
}

impl JavaClassStaticScope {
    fn declared_static(&self, name: Name) -> &'static [CallableSymbol] {
        self.members.static_callables.get(&name).map_or(&[], |v| &v[..])
    }
    fn enhance(&self, s: CallableSymbol) -> CallableSymbol {
        if java_member_info(s).is_some_and(|i| i.class == self.class) {
            self.cx.storage.enhanced(s, &[])
        } else {
            s
        }
    }
}

impl FirScope for JavaClassStaticScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        let mut super_class: Vec<CallableSymbol> = Vec::new();
        if let Some(s) = self.super_class_scope {
            s.process_functions_by_name(name, &mut |f| super_class.push(f));
        }
        let mut result: Vec<CallableSymbol> = Vec::new();
        for &f in self.declared_static(name) {
            if f.kind() != CallableKind::Function {
                continue;
            }
            result.push(f);
            super_class.retain(|b| !self.override_checker.is_overridden_function(f, *b));
        }
        for f in result {
            processor(self.enhance(f));
        }
        super_class.into_iter().for_each(processor);
    }
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        let declared: Vec<CallableSymbol> = self
            .declared_static(name)
            .iter()
            .copied()
            .filter(|s| matches!(s.kind(), CallableKind::Field | CallableKind::EnumEntry | CallableKind::Property))
            .collect();
        if !declared.is_empty() {
            declared.into_iter().for_each(|s| processor(self.enhance(s)));
            return;
        }
        for s in &self.super_types_scopes {
            s.process_properties_by_name(name, processor);
        }
    }
}

impl ContainingNamesAwareScope for JavaClassStaticScope {
    fn callable_names(&self) -> &NameSet {
        &self.callable_names
    }
    fn classifier_names(&self) -> &NameSet {
        &self.classifier_names
    }
    fn has_definitely_no_static_members(&self) -> bool {
        false
    }
}
