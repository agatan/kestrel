//! Member scopes: a port of compiler/fir/tree/src/org/jetbrains/kotlin/fir/scopes/{FirScope,
//! FirContainingNamesAwareScope, FirTypeScope}.kt and the member scopes of
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/** of the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! # Module map (upstream → module)
//!
//! - FirScope.kt, FirContainingNamesAwareScope.kt, FirTypeScope.kt → this module
//!   ([`FirScope`], [`ContainingNamesAwareScope`], [`TypeScope`], [`ProcessorAction`],
//!   `processOverridden*`/`getDirectOverridden*` helpers)
//! - ScopeSession.kt, `FirIntersectionOverrideStorage`, `FirSubstitutionOverrideStorage`,
//!   `FirSynthesizedStorage`, `FirDeclaredMemberScopeProvider` caches → [`session`]
//! - ConeSubstitutor chains used as scope keys → [`subst`]
//! - FirClassDeclaredMemberScope.kt, FirNestedClassifierScope.kt, FirStaticScope.kt,
//!   FirOnlyCallablesScope.kt → [`declared`]
//! - FirOverrideChecker.kt, FirAbstractOverrideChecker.kt, FirStandardOverrideChecker.kt,
//!   FirIntersectionScopeOverrideChecker.kt, PlatformSpecificOverridabilityRules.kt,
//!   FirOverrideUtils.kt, AbstractFirOverrideScope.kt (`similarFunctionsOrBothProperties`),
//!   declarationUtils.kt (`nonSubsumed` & co.), methodsOfAnyUtils.kt → [`override_checker`]
//! - descriptors/Visibilities.kt, JavaVisibilities.kt (`compare`, `normalize`),
//!   FirVisibilityChecker.isVisibleForOverriding → [`visibility`]
//! - FirFakeOverrideGenerator.kt → [`fake_override`]
//! - CallableCopyTypeCalculator.kt, ReturnTypeCalculatorForFullBodyResolve.Status → [`copy_type`]
//! - FirTypeIntersectionScopeContext.kt, FirTypeIntersectionScope.kt → [`intersection`]
//! - AbstractFirUseSiteMemberScope.kt, FirClassUseSiteMemberScope.kt → [`use_site`]
//! - FirClassSubstitutionScope.kt → [`substitution`]
//! - FirDelegatedMemberScope.kt → [`delegated`]
//! - FirClassAnySynthesizedMemberScope.kt → [`synthesized`]
//! - FirKotlinScopeProvider.kt, resolve/ScopeUtils.kt (`scope(...)`),
//!   FirScopeWithCallableCopyReturnTypeUpdater.kt, SupertypeUtils.kt (`lookupSuperTypes`
//!   non-deep, `createSubstitutionForScope`) → [`provider`]
//!
//! Classifier/importing scopes of header resolution are in the parent module.
//!
//! # Representation
//!
//! Scopes are immutable after construction except for their per-name caches, live for the whole
//! process (`&'static`, see [`concurrent::leak`]) and are cached per use-site session in a
//! [`session::ScopeSession`]. Identity matters as in FIR: a base scope is identified by its
//! address, and every fake override is created once per (scope key, original) and reused.
//! Upstream's "prewarm" contract holds: `process_direct_overridden_*` of a scope only knows
//! about members whose name was processed through that scope before.

pub mod concurrent;
pub mod copy_type;
pub mod declared;
pub mod delegated;
pub mod fake_override;
pub mod intersection;
pub mod override_checker;
pub mod provider;
pub mod resolver_env;
pub mod session;
pub mod subst;
pub mod substitution;
pub mod synthesized;
pub mod unstable_smartcast;
pub mod use_site;
pub mod visibility;

#[cfg(test)]
mod tests;

use rustc_hash::FxHashSet;

use ktrs_sema::hir::{Decl, FileId, HirFile, Modality, Modifiers, Visibility};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, Origin, SessionId, Status, SyntheticKind};
use ktrs_sema::typesystem::{LanguageVersion, TypeContext, TypeEnv};
use ktrs_sema::types::{TypeId, TypeParamId};

pub use session::ScopeSession;
pub use subst::ScopeSubstitutor;

// ----------------------------------------------------------------------------- environment

/// The use-site session as seen by member scopes (`FirSession` + its components).
/// Implemented by the resolve session; tests implement it over plain providers.
pub trait ScopeEnv: TypeEnv + Send + Sync {
    /// `useSiteSession` (fake overrides created by scopes of this session belong to it).
    fn session_id(&self) -> SessionId;

    /// `ConeClassLikeLookupTag.toSymbol(session)`.
    fn class_symbol(&self, id: ClassId) -> Option<ClassSymbol>;

    /// Raw HIR of a source file (declared modifiers = raw FIR status; bodies for STATUS).
    fn hir_file(&self, session: SessionId, file: FileId) -> Option<&HirFile>;

    /// `languageVersionSettings.languageVersion`.
    fn language_version(&self) -> LanguageVersion;

    /// `FirSession.platformSpecificOverridabilityRules` (the JVM registers Java rules).
    fn platform_overridability_rules(&self) -> Option<&dyn override_checker::PlatformSpecificOverridabilityRules> {
        None
    }

    /// `moduleVisibilityChecker.isInFriendModule`: whether `internal` declarations of `other`
    /// are visible from this session's module.
    fn is_friend_module(&self, _other: ModuleKey) -> bool {
        false
    }

    /// `FirStatusResolver.applyExtensionTransformers`: the raw status of a source declaration
    /// after this session's compiler plugin status transformers.
    fn transform_status(&self, _declaration: crate::plugins::StatusTarget, status: crate::plugins::DeclarationStatus) -> crate::plugins::DeclarationStatus {
        status
    }

    /// `symbol.resolvedReturnTypeRef` of a declaration with an implicit return type: forces the
    /// implicit type computation (IMPLICIT_TYPES_BODY_RESOLVE). `None` while unsupported.
    /// The body phase of this session, once created.
    fn body_phase(&self) -> Option<&'static crate::body::BodyPhase> {
        None
    }
    fn resolve_implicit_return_type(&self, _symbol: CallableSymbol) -> Option<TypeId> {
        None
    }
}

/// `FirModuleData` identity: declarations of the same module see each other's `internal`s.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ModuleKey {
    Session(SessionId),
    /// A classpath root (jar/directory) of Kotlin or Java binaries.
    Library(u32),
    BuiltIns,
}

impl ModuleKey {
    pub fn of(origin: Origin) -> ModuleKey {
        match origin {
            Origin::Library { root } | Origin::Java { root } => ModuleKey::Library(root),
            Origin::BuiltIns => ModuleKey::BuiltIns,
            o => ModuleKey::Session(o.session().expect("origin with a session")),
        }
    }
}

#[inline]
pub fn type_context(env: &dyn ScopeEnv) -> TypeContext<'_> {
    TypeContext::new(env)
}

/// `LanguageFeature`s that member scopes branch on and that the type system does not list.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ScopeLanguageFeature {
    /// `FirStandardOverrideChecker.isEqualTypes` (`dnnTypesEqualToFlexible`).
    AllowDnnTypeOverridingFlexibleType,
}

impl ScopeLanguageFeature {
    pub fn is_enabled(self, version: LanguageVersion) -> bool {
        match self {
            ScopeLanguageFeature::AllowDnnTypeOverridingFlexibleType => version >= LanguageVersion::KOTLIN_2_2,
        }
    }
}

// ----------------------------------------------------------------------------- scope traits

/// `FirClassifierSymbol` found by a scope.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ClassifierSymbol {
    Class(ClassSymbol),
    TypeParameter(TypeParamId),
}

pub type NameSet = FxHashSet<Name>;

/// `FirScope`. Functions are symbols of kind `Function` (`FirNamedFunctionSymbol`), properties
/// are variables (`Property`, `Field`, `EnumEntry`, `SyntheticProperty`), constructors are
/// `Constructor`s.
pub trait FirScope: Send + Sync {
    fn process_classifiers_by_name_with_substitution(&self, _name: Name, _processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {}
    fn process_functions_by_name(&self, _name: Name, _processor: &mut dyn FnMut(CallableSymbol)) {}
    fn process_properties_by_name(&self, _name: Name, _processor: &mut dyn FnMut(CallableSymbol)) {}
    fn process_declared_constructors(&self, _processor: &mut dyn FnMut(CallableSymbol)) {}
    fn may_contain_name(&self, _name: Name) -> bool {
        true
    }
    /// The functions, then the properties named `name`, for one-off queries over every name of
    /// a scope (the not-implemented checker): a scope may answer without filling its long-lived
    /// per-name caches where that is unobservable (see the prewarm contract above).
    fn process_callables_by_name_once(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.process_functions_by_name(name, processor);
        self.process_properties_by_name(name, processor);
    }
}

/// `FirContainingNamesAwareScope`.
pub trait ContainingNamesAwareScope: FirScope {
    fn callable_names(&self) -> &NameSet;
    fn classifier_names(&self) -> &NameSet;
    fn has_definitely_no_static_members(&self) -> bool {
        false
    }
    /// The class whose nested classifiers this scope contains (static scopes of classes), for
    /// type resolution against the scopes of a tower data context.
    fn nested_classifier_owner(&self) -> Option<ClassSymbol> {
        None
    }
    /// The substitution a `FirNestedClassifierScopeWithSubstitution` attaches to the inner
    /// classes of `nested_classifier_owner` (the static scope of a generic super class).
    fn nested_classifier_substitution(&self) -> Option<&crate::scopes::ScopeSubstitution> {
        None
    }
}

/// `FirTypeScope`: member scope of a type, which also knows the direct overridden members of
/// the callables it returned.
pub trait TypeScope: ContainingNamesAwareScope {
    fn process_direct_overridden_functions_with_base_scope(
        &self,
        function: CallableSymbol,
        processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    ) -> ProcessorAction;

    fn process_direct_overridden_properties_with_base_scope(
        &self,
        property: CallableSymbol,
        processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    ) -> ProcessorAction;

    /// For debugging (`toString`).
    fn describe(&self) -> String;
}

pub type ScopeRef = &'static dyn TypeScope;
pub type NamesAwareRef = &'static dyn ContainingNamesAwareScope;

/// Address identity of a scope (FIR compares scopes by reference).
#[inline]
pub fn scope_addr(s: ScopeRef) -> usize {
    s as *const dyn TypeScope as *const () as usize
}

/// `ProcessorAction`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ProcessorAction {
    Stop,
    Next,
    None,
}

impl ProcessorAction {
    /// `!action` upstream.
    #[inline]
    pub fn stop(self) -> bool {
        self == ProcessorAction::Stop
    }
    #[inline]
    pub fn next(self) -> bool {
        self != ProcessorAction::Stop
    }
    /// `plus`.
    pub fn plus(self, other: ProcessorAction) -> ProcessorAction {
        if self == ProcessorAction::Next || other == ProcessorAction::Next {
            return ProcessorAction::Next;
        }
        self
    }
}

/// `FirTypeScope.Empty`.
pub struct EmptyTypeScope;

pub fn empty_type_scope() -> ScopeRef {
    static EMPTY: EmptyTypeScope = EmptyTypeScope;
    &EMPTY
}

impl FirScope for EmptyTypeScope {}
impl ContainingNamesAwareScope for EmptyTypeScope {
    fn callable_names(&self) -> &NameSet {
        declared::empty_names()
    }
    fn classifier_names(&self) -> &NameSet {
        declared::empty_names()
    }
}
impl TypeScope for EmptyTypeScope {
    fn process_direct_overridden_functions_with_base_scope(&self, _: CallableSymbol, _: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        ProcessorAction::Next
    }
    fn process_direct_overridden_properties_with_base_scope(&self, _: CallableSymbol, _: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        ProcessorAction::Next
    }
    fn describe(&self) -> String {
        "Empty scope".to_string()
    }
}

/// `MemberWithBaseScope`.
#[derive(Clone, Copy)]
pub struct MemberWithBaseScope {
    pub member: CallableSymbol,
    pub base_scope: ScopeRef,
}

impl PartialEq for MemberWithBaseScope {
    fn eq(&self, other: &Self) -> bool {
        self.member == other.member && scope_addr(self.base_scope) == scope_addr(other.base_scope)
    }
}
impl Eq for MemberWithBaseScope {}
impl std::hash::Hash for MemberWithBaseScope {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.member.hash(state);
        scope_addr(self.base_scope).hash(state);
    }
}
impl std::fmt::Debug for MemberWithBaseScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} in {}", self.member, self.base_scope.describe())
    }
}

/// Which `processDirectOverridden*WithBaseScope` to use (`ProcessOverriddenWithBaseScope`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverriddenKind {
    Function,
    Property,
}

impl OverriddenKind {
    /// The kind for a member (`is FirNamedFunctionSymbol` / `is FirPropertySymbol`); `None` for
    /// other callables (fields, enum entries, ...), which have no overridden members.
    pub fn of(symbol: CallableSymbol) -> Option<OverriddenKind> {
        match symbol.kind() {
            CallableKind::Function => Some(OverriddenKind::Function),
            CallableKind::Property | CallableKind::SyntheticProperty => Some(OverriddenKind::Property),
            _ => None,
        }
    }
}

/// `scope.processDirectOverriddenFunctionsWithBaseScope` / `...PropertiesWithBaseScope`.
pub fn process_direct_overridden_with_base_scope(
    scope: ScopeRef,
    kind: OverriddenKind,
    symbol: CallableSymbol,
    processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
) -> ProcessorAction {
    match kind {
        OverriddenKind::Function => scope.process_direct_overridden_functions_with_base_scope(symbol, processor),
        OverriddenKind::Property => scope.process_direct_overridden_properties_with_base_scope(symbol, processor),
    }
}

/// `doProcessAllOverriddenCallables` with a `visited` set of (scope, symbol).
fn do_process_all_overridden(
    scope: ScopeRef,
    kind: OverriddenKind,
    symbol: CallableSymbol,
    processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    visited: &mut FxHashSet<(usize, CallableSymbol)>,
) -> ProcessorAction {
    if !visited.insert((scope_addr(scope), symbol)) {
        return ProcessorAction::None;
    }
    process_direct_overridden_with_base_scope(scope, kind, symbol, &mut |overridden, base_scope| {
        if processor(overridden, base_scope).stop() {
            return ProcessorAction::Stop;
        }
        do_process_all_overridden(base_scope, kind, overridden, processor, visited)
    })
}

/// `processOverriddenFunctions` / `processOverriddenProperties` / `processAllOverriddenCallables`
/// (requires prewarm).
pub fn process_all_overridden(
    scope: ScopeRef,
    kind: OverriddenKind,
    symbol: CallableSymbol,
    processor: &mut dyn FnMut(CallableSymbol) -> ProcessorAction,
) -> ProcessorAction {
    do_process_all_overridden(scope, kind, symbol, &mut |s, _| processor(s), &mut FxHashSet::default())
}

/// `List<FirTypeScope>.processOverriddenFunctions/Properties` (shared `visited`).
pub fn process_all_overridden_in_scopes(scopes: &[ScopeRef], kind: OverriddenKind, symbol: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol) -> ProcessorAction) {
    let mut visited = FxHashSet::default();
    for &scope in scopes {
        if do_process_all_overridden(scope, kind, symbol, &mut |s, _| processor(s), &mut visited).stop() {
            return;
        }
    }
}

/// `anyOverriddenOf`.
pub fn any_overridden_of(scope: ScopeRef, kind: OverriddenKind, symbol: CallableSymbol, mut predicate: impl FnMut(CallableSymbol) -> bool) -> bool {
    let mut result = false;
    process_all_overridden(scope, kind, symbol, &mut |s| {
        if predicate(s) {
            result = true;
            ProcessorAction::Stop
        } else {
            ProcessorAction::Next
        }
    });
    result
}

/// Prewarms `scope` for a name (`process*ByName(name) {}`).
pub fn prewarm(scope: &dyn TypeScope, kind: OverriddenKind, name: Name) {
    match kind {
        OverriddenKind::Function => scope.process_functions_by_name(name, &mut |_| {}),
        OverriddenKind::Property => scope.process_properties_by_name(name, &mut |_| {}),
    }
}

/// `getDirectOverriddenMembersWithBaseScope` (requires prewarm). Distinct, in order.
pub fn get_direct_overridden_members_with_base_scope(scope: ScopeRef, member: CallableSymbol) -> Vec<MemberWithBaseScope> {
    let Some(kind) = OverriddenKind::of(member) else { return Vec::new() };
    let mut result: Vec<MemberWithBaseScope> = Vec::new();
    process_direct_overridden_with_base_scope(scope, kind, member, &mut |symbol, base_scope| {
        let m = MemberWithBaseScope { member: symbol, base_scope };
        if !result.contains(&m) {
            result.push(m);
        }
        ProcessorAction::Next
    });
    result
}

/// `getDirectOverriddenFunctions` / `getDirectOverriddenProperties` (requires prewarm).
pub fn get_direct_overridden(scope: ScopeRef, member: CallableSymbol, unwrap_intersection_and_substitution_override: bool) -> Vec<CallableSymbol> {
    let Some(kind) = OverriddenKind::of(member) else { return Vec::new() };
    let mut result: Vec<CallableSymbol> = Vec::new();
    process_direct_overridden_with_base_scope(scope, kind, member, &mut |symbol, _| {
        let mut add = |s: CallableSymbol| {
            if !result.contains(&s) {
                result.push(s);
            }
        };
        if unwrap_intersection_and_substitution_override {
            if is_intersection_override(symbol) {
                for &i in symbol.data().intersections.iter() {
                    add(i);
                }
            } else {
                add(original_for_substitution_override(symbol).unwrap_or(symbol));
            }
        } else {
            add(symbol);
        }
        ProcessorAction::Next
    });
    // The original symbol may appear in `processOverridden*`; a member never directly overrides
    // itself.
    result.retain(|s| *s != member);
    result
}

/// `getDirectOverriddenSafe`: prewarms, then [`get_direct_overridden`].
pub fn get_direct_overridden_safe(scope: ScopeRef, member: CallableSymbol) -> Vec<CallableSymbol> {
    let kind = OverriddenKind::of(member).unwrap_or_else(|| panic!("unexpected member kind {:?}", member.kind()));
    prewarm(scope, kind, member.name());
    get_direct_overridden(scope, member, false)
}

// ----------------------------------------------------------------------------- symbol utilities

/// `FirNamedFunctionSymbol` check.
#[inline]
pub fn is_function(s: CallableSymbol) -> bool {
    s.kind() == CallableKind::Function
}

/// A `FirVariableSymbol` that member scopes return from `processPropertiesByName`.
#[inline]
pub fn is_variable(s: CallableSymbol) -> bool {
    matches!(s.kind(), CallableKind::Property | CallableKind::Field | CallableKind::EnumEntry | CallableKind::SyntheticProperty)
}

fn synthetic_kind(s: CallableSymbol) -> Option<SyntheticKind> {
    match s.data().origin {
        Origin::Synthetic { kind, .. } => Some(kind),
        _ => None,
    }
}

/// `origin is FirDeclarationOrigin.SubstitutionOverride`.
#[inline]
pub fn is_substitution_override(s: CallableSymbol) -> bool {
    matches!(synthetic_kind(s), Some(SyntheticKind::FakeOverride | SyntheticKind::SubstitutionOverrideCallSite))
}

/// `origin == FirDeclarationOrigin.IntersectionOverride`.
#[inline]
pub fn is_intersection_override(s: CallableSymbol) -> bool {
    synthetic_kind(s) == Some(SyntheticKind::IntersectionOverride)
}

/// `origin == FirDeclarationOrigin.Delegated`.
#[inline]
pub fn is_delegated(s: CallableSymbol) -> bool {
    synthetic_kind(s) == Some(SyntheticKind::Delegated)
}

/// `origin.fromSupertypes`.
#[inline]
pub fn is_from_supertypes(s: CallableSymbol) -> bool {
    is_substitution_override(s) || is_intersection_override(s)
}

/// `originalForSubstitutionOverride`.
#[inline]
pub fn original_for_substitution_override(s: CallableSymbol) -> Option<CallableSymbol> {
    if is_substitution_override(s) {
        s.data().original
    } else {
        None
    }
}

/// `unwrapSubstitutionOverrides()`.
pub fn unwrap_substitution_overrides(mut s: CallableSymbol) -> CallableSymbol {
    while let Some(o) = original_for_substitution_override(s) {
        s = o;
    }
    s
}

/// `unwrapFakeOverrides()`: through substitution and intersection overrides.
pub fn unwrap_fake_overrides(mut s: CallableSymbol) -> CallableSymbol {
    while is_from_supertypes(s) {
        match s.data().original {
            Some(o) => s = o,
            None => break,
        }
    }
    s
}

/// `originalOrSelf()`: the declaration a copy (fake override, delegated member) was made from.
pub fn original_or_self(mut s: CallableSymbol) -> CallableSymbol {
    while is_from_supertypes(s) || is_delegated(s) {
        match s.data().original {
            Some(o) => s = o,
            None => break,
        }
    }
    s
}

/// `containingClassLookupTag()` (`dispatchReceiverClassLookupTagOrNull()` for members).
pub fn containing_class_lookup_tag(s: CallableSymbol) -> Option<ClassId> {
    let d = s.data();
    match d.dispatch_receiver_type {
        Some(t) => match t.lower_bound_if_flexible().kind() {
            ktrs_sema::types::TypeKind::Class { class, .. } => Some(*class),
            _ => None,
        },
        None => d.dispatch_class,
    }
}

/// `ClassId.toString()` upstream (`/Name` in the root package).
pub fn fir_class_id_string(id: ClassId) -> String {
    if id.package().is_root() {
        format!("/{}", id.relative().as_string())
    } else {
        id.as_string()
    }
}

/// `FirClassLikeDeclaration.defaultType()`: `C<T1, ..., Tn>` over all type parameters
/// (including outer ones for inner classes).
pub fn default_type(class: ClassSymbol) -> TypeId {
    let d = class.data();
    let args: ktrs_sema::types::Args =
        d.type_parameters.iter().map(|p| ktrs_sema::types::Projection::Invariant(TypeId::type_parameter(*p, false))).collect();
    TypeId::class(d.class_id, args, false)
}

/// `dispatchReceiverType` of a callable: explicit for copies, the default type of the
/// containing class for (non-static) members, `None` otherwise.
pub fn dispatch_receiver_type(env: &dyn ScopeEnv, s: CallableSymbol) -> Option<TypeId> {
    let d = s.data();
    if let Some(t) = d.dispatch_receiver_type {
        return Some(t);
    }
    let class = d.dispatch_class?;
    if d.kind == CallableKind::Constructor || is_static_raw(env, s) {
        return None;
    }
    Some(default_type(env.class_symbol(class)?))
}

/// The HIR declaration of a source symbol.
/// `FirProperty.getExplicitBackingField()`: the backing field of `property` when it is declared
/// (`field = ...`), or the copy of one a property copy carries (copies only carry explicit
/// backing fields, see [`fake_override::create_copy_for_property`]).
/// Explicit backing fields (`field = ...`) of members of local classes, anonymous objects and
/// enum entry bodies: their declarations live in body arenas, which scopes cannot see.
static LOCAL_EXPLICIT_BACKING_FIELDS: std::sync::LazyLock<concurrent::ShardedMap<CallableSymbol, ()>> = std::sync::LazyLock::new(concurrent::ShardedMap::new);

/// Records an explicit backing field declared in a body arena (see [`explicit_backing_field_of`]).
pub fn register_local_explicit_backing_field(field: CallableSymbol) {
    LOCAL_EXPLICIT_BACKING_FIELDS.insert_if_absent(field, ());
}

pub fn explicit_backing_field_of(env: &dyn ScopeEnv, property: CallableSymbol) -> Option<CallableSymbol> {
    if property.kind() != CallableKind::Property {
        return None;
    }
    let field = property.data().accessors.get()?.backing_field?;
    match field.data().origin {
        Origin::Synthetic { .. } => Some(field),
        Origin::Local { .. } => LOCAL_EXPLICIT_BACKING_FIELDS.get(&field).map(|_| field),
        origin => matches!(source_decl(env, origin)?.kind, ktrs_sema::hir::DeclKind::BackingField { is_default: false, .. }).then_some(field),
    }
}

pub fn source_decl(env: &dyn ScopeEnv, origin: Origin) -> Option<&Decl> {
    match origin {
        Origin::Source { session, file, decl } => env.hir_file(session, file).map(|f| f.decl(decl)),
        _ => None,
    }
}

/// Resolved status; panics when the STATUS phase has not run for the declaration (upstream
/// `resolvedStatus` resolves lazily; statuses are resolved before scopes need them).
pub fn status(s: CallableSymbol) -> Status {
    match s.data().status.get() {
        Some(st) => *st,
        None => panic!("status of {:?} ({:?}) is not resolved", s.data().id, s.kind()),
    }
}

/// Raw (declared) status of a callable: the resolved status when available, the declared
/// modifiers of a source declaration otherwise (`rawStatus`). `visibility`/`modality` are
/// `None` when not declared.
#[derive(Clone, Copy, Debug)]
pub struct RawStatus {
    pub visibility: Option<Visibility>,
    pub modality: Option<Modality>,
    pub is_static: bool,
    pub is_expect: bool,
}

pub fn raw_status_of_modifiers(m: Modifiers) -> RawStatus {
    RawStatus { visibility: visibility_of_modifiers(m), modality: modality_of_modifiers(m), is_static: m.has(Modifiers::STATIC), is_expect: m.has(Modifiers::EXPECT) }
}

/// Declared visibility (`Visibilities.Unknown` = `None`).
pub fn visibility_of_modifiers(m: Modifiers) -> Option<Visibility> {
    if m.has(Modifiers::LOCAL) {
        Some(Visibility::Local)
    } else if m.has(Modifiers::PRIVATE) {
        Some(Visibility::Private)
    } else if m.has(Modifiers::PROTECTED) {
        Some(Visibility::Protected)
    } else if m.has(Modifiers::INTERNAL) {
        Some(Visibility::Internal)
    } else if m.has(Modifiers::PUBLIC) {
        Some(Visibility::Public)
    } else {
        None
    }
}

/// Declared modality (`KtDeclaration.modality` of the raw builder).
pub fn modality_of_modifiers(m: Modifiers) -> Option<Modality> {
    if m.has(Modifiers::FINAL) {
        Some(Modality::Final)
    } else if m.has(Modifiers::SEALED) {
        Some(Modality::Sealed)
    } else if m.has(Modifiers::ABSTRACT) {
        Some(Modality::Abstract)
    } else if m.has(Modifiers::OPEN) {
        Some(Modality::Open)
    } else {
        None
    }
}

pub fn raw_status(env: &dyn ScopeEnv, s: CallableSymbol) -> RawStatus {
    let d = s.data();
    if let Some(st) = d.status.get() {
        return RawStatus { visibility: Some(st.visibility), modality: Some(st.modality), is_static: st.has(sf::STATIC), is_expect: st.has(sf::EXPECT) };
    }
    match source_decl(env, d.origin) {
        Some(decl) => raw_status_of_modifiers(decl.modifiers),
        None => match LOCAL_RAW_STATUSES.get(&s) {
            Some(raw) => raw,
            None => panic!("raw status of {:?}: unresolved non-source declaration", d.id),
        },
    }
}

/// The raw statuses of the members of local classes whose status is resolved with the member
/// headers of their class (overriding functions: `operator` and `infix` come from the overridden
/// members). Scopes of the class built before that read the raw status, as for source declarations.
static LOCAL_RAW_STATUSES: std::sync::LazyLock<concurrent::ShardedMap<CallableSymbol, RawStatus>> = std::sync::LazyLock::new(concurrent::ShardedMap::new);

/// Registers the raw status of a local declaration whose status is not resolved yet.
pub fn register_local_raw_status(s: CallableSymbol, raw: RawStatus) {
    LOCAL_RAW_STATUSES.insert_if_absent(s, raw);
}

/// `isStatic` (works before STATUS for source declarations).
#[inline]
pub fn is_static_raw(env: &dyn ScopeEnv, s: CallableSymbol) -> bool {
    match s.data().status.get() {
        Some(st) => st.has(sf::STATIC),
        None => raw_status(env, s).is_static,
    }
}

/// `isExpect` of a class (raw status before STATUS).
pub fn class_is_expect(env: &dyn ScopeEnv, c: ClassSymbol) -> bool {
    match c.data().status.get() {
        Some(st) => st.has(sf::EXPECT),
        None => source_decl(env, c.data().origin).is_some_and(|d| d.modifiers.has(Modifiers::EXPECT)),
    }
}

/// `toRegularClassSymbol`: a class/object/interface/enum/annotation class (no type aliases, no
/// anonymous objects).
pub fn regular_class_symbol(env: &dyn ScopeEnv, id: ClassId) -> Option<ClassSymbol> {
    env.class_symbol(id).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_)))
}

/// `toClassSymbol`: regular classes and anonymous objects.
pub fn class_symbol_no_alias(env: &dyn ScopeEnv, id: ClassId) -> Option<ClassSymbol> {
    env.class_symbol(id).filter(|c| !matches!(c.data().like, ClassLikeKind::TypeAlias))
}
