//! The STATUS phase: a port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/
//! transformers/{FirStatusResolver, FirStatusResolveTransformer}.kt and the disabled-mode
//! `FirMustUseReturnValueStatusComponent` of compiler/fir/semantics.api/src/org/jetbrains/kotlin/
//! fir/declarations/FirMustUseReturnValueStatusComponent.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Fills `ClassData::status` and `CallableData::status` of the source declarations of a file
//! (classes, type aliases, functions, properties with accessors and backing fields,
//! constructors, enum entries). The status of an `override` depends on the members it
//! overrides, found through the use-site scope of the containing class, so the statuses of a
//! class's supertypes are resolved first (`StatusComputationSession.
//! forceResolveStatusesOfSupertypes`), on demand and from any thread.
//!
//! # Concurrency
//!
//! Files are resolved in parallel. Statuses are pure functions of the declarations and of the
//! supertypes' statuses, so declarations are never locked: a racing computation publishes the
//! same status and the first publication wins. A thread-local "computing" set plays the role of
//! `StatusComputationStatus.Computing` (a class in a — erroneous — cycle is not forced again).
//!
//! # Deviations
//!
//! - Effective visibility and `@PublishedApi` effective visibility are not stored (no field in
//!   `Status`); checkers compute them.
//! - Local declarations are resolved with their bodies (`runStatusResolveForLocalClass`), not
//!   here.
//! - `@ConsistentCopyVisibility`/`@ExposedCopyVisibility` are honored when the class's
//!   annotations are resolved (`ClassData::annotations`).
//! - The return value checker is assumed disabled (`ReturnValueCheckerMode.DISABLED`).

use std::cell::RefCell;

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_sema::hir::{ClassKind, Decl, DeclId, DeclKind, FileId, HirFile, Modality, Modifiers, Visibility};
use ktrs_sema::name::{known, ClassId, FqName, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableSymbol, ClassLikeKind, ClassSymbol, Origin, SessionId, Status};
use ktrs_sema::types::TypeKind;

use crate::member_scopes::concurrent::ShardedMap;
use crate::member_scopes::visibility::{compare, is_visible_for_overriding, normalize};
use crate::member_scopes::{
    modality_of_modifiers, process_direct_overridden_with_base_scope, visibility_of_modifiers, ModuleKey, OverriddenKind,
    ProcessorAction, ScopeSession,
};
use crate::plugins::{DeclarationStatus, StatusTarget};
use crate::source_provider::{DeclSymbol, SourceProvider};

/// One source session as seen by the STATUS phase.
pub struct StatusSession<'a> {
    pub scope_session: &'static ScopeSession,
    pub sources: &'a SourceProvider,
}

/// `FirStatusResolveProcessor` over a set of source sessions (statuses of supertypes from
/// other sessions are resolved by their own session).
pub struct StatusPhase<'a> {
    sessions: FxHashMap<SessionId, StatusSession<'a>>,
    /// FileId → index in its session's `SourceProvider::files`.
    file_index: FxHashMap<FileId, usize>,
    /// Classes whose members are resolved (`StatusComputationStatus.Computed`).
    computed: ShardedMap<ClassSymbol, ()>,
}

thread_local! {
    /// Classes being resolved on this thread (`StatusComputationStatus.Computing`).
    static COMPUTING: RefCell<FxHashSet<ClassSymbol>> = RefCell::new(FxHashSet::default());
}

/// Membership of a class in [`COMPUTING`] for the duration of its resolution.
struct ComputingGuard(ClassSymbol);

impl ComputingGuard {
    fn enter(class: ClassSymbol) -> Option<ComputingGuard> {
        COMPUTING.with(|c| c.borrow_mut().insert(class)).then_some(ComputingGuard(class))
    }
}

impl Drop for ComputingGuard {
    fn drop(&mut self) {
        COMPUTING.with(|c| c.borrow_mut().remove(&self.0));
    }
}

/// Publishes a computed status; a racing computation must have computed the same one.
fn publish(cell: &std::sync::OnceLock<Status>, st: Status, what: &dyn std::fmt::Debug) {
    if let Err(other) = cell.set(st) {
        let existing = *cell.get().expect("set failed, so it is initialized");
        assert_eq!(existing, other, "conflicting statuses computed for {what:?}");
    }
}

/// Declaration kinds that `resolveStatus` distinguishes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DeclStatusKind {
    RegularClass,
    TypeAlias,
    Function,
    Property,
    PropertyAccessor,
    Constructor,
    BackingField,
    EnumEntry,
}

/// The containing class of a member: its symbol and declaration.
#[derive(Clone, Copy)]
struct ContainingClass<'f> {
    symbol: ClassSymbol,
    decl: &'f Decl,
}

impl ContainingClass<'_> {
    fn class_kind(&self) -> Option<ClassKind> {
        match &self.decl.kind {
            DeclKind::Class(c) | DeclKind::AnonymousObject(c) => Some(c.class_kind),
            _ => None,
        }
    }
    fn is_anonymous_object(&self) -> bool {
        matches!(self.decl.kind, DeclKind::AnonymousObject(_))
    }
    fn status(&self) -> Status {
        *self.symbol.data().status.get().expect("containing class status is resolved before its members")
    }
}

/// The containing property of an accessor or backing field.
#[derive(Clone, Copy)]
struct ContainingProperty {
    status: Status,
}

impl<'a> StatusPhase<'a> {
    pub fn new(sessions: impl IntoIterator<Item = (SessionId, StatusSession<'a>)>) -> StatusPhase<'a> {
        let sessions: FxHashMap<SessionId, StatusSession<'a>> = sessions.into_iter().collect();
        let mut file_index = FxHashMap::default();
        for s in sessions.values() {
            for (i, f) in s.sources.files.iter().enumerate() {
                file_index.insert(f.id, i);
            }
        }
        StatusPhase { sessions, file_index, computed: ShardedMap::new() }
    }

    fn session(&self, id: SessionId) -> &StatusSession<'a> {
        match self.sessions.get(&id) {
            Some(s) => s,
            None => panic!("session {id:?} is not part of the STATUS phase"),
        }
    }

    fn file(&self, session: SessionId, file: FileId) -> (&'a HirFile, &'a crate::source_provider::FileSymbols) {
        let s = self.session(session);
        let i = self.file_index[&file];
        (&s.sources.files[i], &s.sources.file_symbols[i])
    }

    /// Resolves every non-local declaration of a file (`FirStatusResolveTransformer.transformFile`).
    pub fn resolve_file(&self, session: SessionId, file: FileId) {
        let (hir, syms) = self.file(session, file);
        // Non-class declarations first, then classifiers (`transformDeclarationContent`).
        for &d in &hir.declarations {
            if !is_class_like(hir.decl(d)) {
                self.resolve_member(session, hir, syms, d, None);
            }
        }
        for &d in &hir.declarations {
            if is_class_like(hir.decl(d)) {
                self.resolve_classifier_tree(session, hir, syms, d, None);
            }
        }
    }

    /// A class-like declaration and, recursively, its nested classifiers.
    fn resolve_classifier_tree(&self, session: SessionId, hir: &'a HirFile, syms: &crate::source_provider::FileSymbols, d: DeclId, outer: Option<ContainingClass<'a>>) {
        let decl = hir.decl(d);
        match (&decl.kind, syms.get(d)) {
            (DeclKind::TypeAlias { .. }, Some(DeclSymbol::Class(alias))) => {
                let st = self.resolve_status_with(session, hir, decl, DeclStatusKind::TypeAlias, outer, None, &[], None, Some(alias));
                publish(&alias.data().status, st, &alias.class_id());
            }
            (DeclKind::Class(c), Some(DeclSymbol::Class(class))) => {
                self.resolve_class(class);
                let this = Some(ContainingClass { symbol: class, decl });
                for &m in &c.declarations {
                    if is_class_like(hir.decl(m)) {
                        self.resolve_classifier_tree(session, hir, syms, m, this);
                    }
                }
            }
            (k, s) => panic!("classifier declaration {k:?} with symbol {s:?}"),
        }
    }

    /// `FirStatusResolveTransformer.transformClassContent` / the designated transformer for a
    /// supertype: forces the supertypes, resolves the class status and its members' statuses.
    pub fn resolve_class(&self, class: ClassSymbol) {
        if self.computed.get(&class).is_some() {
            return;
        }
        // `Computing` on this thread (cyclic hierarchy): do not force it again.
        let Some(_guard) = ComputingGuard::enter(class) else { return };
        self.resolve_class_computing(class);
        self.computed.insert_if_absent(class, ());
    }

    fn resolve_class_computing(&self, class: ClassSymbol) {
        let Origin::Source { session, file, decl } = class.data().origin else {
            panic!("resolve_class on non-source class {:?}", class.class_id())
        };
        self.force_resolve_statuses_of_supertypes(session, class);
        let (hir, syms) = self.file(session, file);
        let d = hir.decl(decl);
        let outer = self.ensure_outer_class_status(session, class);
        self.resolve_class_status(session, hir, class, d, outer);
        let DeclKind::Class(c) = &d.kind else { panic!("class symbol {:?} for {:?}", class.class_id(), d.kind) };
        let this = Some(ContainingClass { symbol: class, decl: d });
        for &m in &c.declarations {
            if !is_class_like(hir.decl(m)) {
                self.resolve_member(session, hir, syms, m, this);
            }
        }
    }

    /// The containing class of a nested class with its status resolved
    /// (`computeOnlyClassStatus` for outer classes of a designated class).
    fn ensure_outer_class_status(&self, session: SessionId, class: ClassSymbol) -> Option<ContainingClass<'a>> {
        let outer_id = class.class_id().outer()?;
        let outer = self.session(session).scope_session.env.class_symbol(outer_id)?;
        let Origin::Source { session: os, file, decl } = outer.data().origin else { return None };
        let (hir, _) = self.file(os, file);
        let d = hir.decl(decl);
        if outer.data().status.get().is_none() {
            let outer_outer = self.ensure_outer_class_status(os, outer);
            self.resolve_class_status(os, hir, outer, d, outer_outer);
        }
        Some(ContainingClass { symbol: outer, decl: d })
    }

    fn resolve_class_status(&self, session: SessionId, hir: &HirFile, class: ClassSymbol, d: &Decl, outer: Option<ContainingClass<'_>>) {
        if class.data().status.get().is_some() {
            return;
        }
        let st = self.resolve_status_with(session, hir, d, DeclStatusKind::RegularClass, outer, None, &[], None, Some(class));
        publish(&class.data().status, st, &class.class_id());
    }

    /// `StatusComputationSession.forceResolveStatusesOfSupertypes`.
    fn force_resolve_statuses_of_supertypes(&self, session: SessionId, class: ClassSymbol) {
        let env = self.session(session).scope_session.env;
        let Some(supertypes) = class.data().supertypes.get() else {
            panic!("STATUS of {:?} before its SUPERTYPES", class.class_id())
        };
        for t in supertypes.iter() {
            let Some(id) = (match t.kind() {
                TypeKind::Class { class, .. } => Some(*class),
                _ => None,
            }) else {
                continue;
            };
            let Some(symbol) = env.class_symbol(id) else { continue };
            self.force_resolve_status_of_corresponding_class(session, symbol);
        }
    }

    fn force_resolve_status_of_corresponding_class(&self, session: SessionId, symbol: ClassSymbol) {
        match symbol.data().like {
            ClassLikeKind::Class(_) => {
                if matches!(symbol.data().origin, Origin::Source { .. }) {
                    self.resolve_class(symbol);
                } else {
                    // Binary classes may have supertypes from sources (classpath substitution).
                    if self.computed.get(&symbol).is_some() {
                        return;
                    }
                    let Some(_guard) = ComputingGuard::enter(symbol) else { return };
                    if symbol.data().supertypes.get().is_some() {
                        self.force_resolve_statuses_of_supertypes(session, symbol);
                    }
                    self.computed.insert_if_absent(symbol, ());
                }
            }
            ClassLikeKind::TypeAlias => {
                let env = self.session(session).scope_session.env;
                let expansion = symbol.data().alias_expansion.get().copied();
                if let Some(id) = expansion.and_then(|e| e.class_id()) {
                    if let Some(s) = env.class_symbol(id) {
                        self.force_resolve_status_of_corresponding_class(session, s);
                    }
                }
            }
            ClassLikeKind::AnonymousObject => {}
        }
    }

    /// A member declaration (function, property, constructor, enum entry).
    fn resolve_member(&self, session: SessionId, hir: &HirFile, syms: &crate::source_provider::FileSymbols, d: DeclId, class: Option<ContainingClass<'_>>) {
        let decl = hir.decl(d);
        let symbol = match syms.get(d) {
            Some(DeclSymbol::Callable(s)) => s,
            // Delegate fields (`$$delegate_N`), init blocks, dangling modifier lists: no status.
            None => return,
            Some(other) => panic!("member {:?} has symbol {other:?}", decl.kind),
        };
        if symbol.data().status.get().is_some() && !matches!(decl.kind, DeclKind::Property(_)) {
            return;
        }
        match &decl.kind {
            DeclKind::Function(_) => {
                let overridden = self.overridden_statuses(session, symbol, class, OverriddenKind::Function);
                let mut raw_visibility_override = None;
                // `property.componentFunctionSymbol`: componentN of a data class inherits the
                // property's visibility when it has none.
                if let Some(class) = class {
                    if let Some(p) = component_function_property(hir, class.decl, d) {
                        if let Some(DeclSymbol::Callable(ps)) = syms.get(p) {
                            self.resolve_member(session, hir, syms, p, Some(class));
                            raw_visibility_override = Some(ps.data().status.get().expect("property resolved").visibility);
                        }
                    }
                }
                let st = self.resolve_status_with(session, hir, decl, DeclStatusKind::Function, class, None, &overridden, raw_visibility_override, None);
                publish(&symbol.data().status, st, &symbol.data().id);
            }
            DeclKind::Property(p) => {
                if symbol.data().status.get().is_some() && accessors_resolved(symbol) {
                    return;
                }
                let overridden_properties = self.overridden(session, symbol, class, OverriddenKind::Property);
                let overridden: Vec<Status> = overridden_properties.iter().map(|o| status_of(*o)).collect();
                let overridden_setters: Vec<Status> =
                    overridden_properties.iter().filter_map(|o| o.data().accessors.get().and_then(|a| a.setter)).map(status_of).collect();
                let st = self.resolve_status(session, hir, decl, DeclStatusKind::Property, class, None, &overridden);
                publish(&symbol.data().status, st, &symbol.data().id);
                let property = Some(ContainingProperty { status: st });
                let accessors = symbol.data().accessors.get().copied().unwrap_or_default();
                if let (Some(g), Some(gs)) = (p.getter, accessors.getter) {
                    let gst = self.resolve_status(session, hir, hir.decl(g), DeclStatusKind::PropertyAccessor, class, property, &[]);
                    publish(&gs.data().status, gst, &gs.data().id);
                }
                if let (Some(s), Some(ss)) = (p.setter, accessors.setter) {
                    let sst = self.resolve_status(session, hir, hir.decl(s), DeclStatusKind::PropertyAccessor, class, property, &overridden_setters);
                    publish(&ss.data().status, sst, &ss.data().id);
                }
                if let (Some(f), Some(fs)) = (p.backing_field, accessors.backing_field) {
                    let fst = self.resolve_status(session, hir, hir.decl(f), DeclStatusKind::BackingField, class, property, &[]);
                    publish(&fs.data().status, fst, &fs.data().id);
                }
            }
            DeclKind::Constructor(_) => {
                let st = self.resolve_status(session, hir, decl, DeclStatusKind::Constructor, class, None, &[]);
                publish(&symbol.data().status, st, &symbol.data().id);
            }
            DeclKind::EnumEntry { .. } => {
                let st = self.resolve_status(session, hir, decl, DeclStatusKind::EnumEntry, class, None, &[]);
                publish(&symbol.data().status, st, &symbol.data().id);
            }
            k => panic!("unexpected member {k:?} with a callable symbol"),
        }
    }

    fn overridden_statuses(&self, session: SessionId, symbol: CallableSymbol, class: Option<ContainingClass<'_>>, kind: OverriddenKind) -> Vec<Status> {
        self.overridden(session, symbol, class, kind).into_iter().map(status_of).collect()
    }

    /// `getOverriddenFunctions` / `getOverriddenProperties`: the direct overridden members
    /// visible for overriding, through the containing class's use-site scope.
    fn overridden(&self, session: SessionId, symbol: CallableSymbol, class: Option<ContainingClass<'_>>, kind: OverriddenKind) -> Vec<CallableSymbol> {
        let Some(class) = class else { return Vec::new() };
        let ss = self.session(session).scope_session;
        let scope = ss.unsubstituted_scope(class.symbol);
        crate::member_scopes::prewarm(scope, kind, symbol.name());
        let mut result = Vec::new();
        let module = ModuleKey::of(symbol.data().origin);
        let package: FqName = symbol.data().id.package;
        process_direct_overridden_with_base_scope(scope, kind, symbol, &mut |overridden, _| {
            if is_visible_for_overriding(ss.env, module, package, overridden) {
                result.push(overridden);
            }
            ProcessorAction::Next
        });
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_status(
        &self,
        session: SessionId,
        hir: &HirFile,
        decl: &Decl,
        kind: DeclStatusKind,
        class: Option<ContainingClass<'_>>,
        property: Option<ContainingProperty>,
        overridden: &[Status],
    ) -> Status {
        self.resolve_status_with(session, hir, decl, kind, class, property, overridden, None, None)
    }

    /// `FirStatusResolver.resolveStatus(declaration, status, containingClass, containingProperty,
    /// isLocal = false, overriddenStatuses)`, starting from the raw status of the declared
    /// modifiers transformed by the compiler plugins' status transformers
    /// (`applyExtensionTransformers`). `this_class` is the symbol of a class-like `decl`.
    #[allow(clippy::too_many_arguments)]
    fn resolve_status_with(
        &self,
        session: SessionId,
        hir: &HirFile,
        decl: &Decl,
        kind: DeclStatusKind,
        class: Option<ContainingClass<'_>>,
        property: Option<ContainingProperty>,
        overridden: &[Status],
        raw_visibility_override: Option<Visibility>,
        this_class: Option<ClassSymbol>,
    ) -> Status {
        let m = decl.modifiers;
        let mut flags = raw_flags(decl, kind, class);
        let raw_visibility = visibility_of_modifiers(m).or(raw_visibility_override);
        let is_local = m.has(Modifiers::LOCAL);
        let visibility = match raw_visibility {
            Some(v) => v,
            None if is_local => Visibility::Local,
            None => self.resolve_visibility(session, decl, kind, class, property, overridden),
        };

        let raw_modality = modality_of_modifiers(m).filter(|md| *md != Modality::Sealed || matches!(kind, DeclStatusKind::RegularClass));
        let raw_modality = self.transform_raw_modality(session, kind, class, property, this_class, decl, raw_modality);
        let modality = match raw_modality {
            Some(Modality::Open)
                if class.is_some_and(|c| c.class_kind() == Some(ClassKind::Interface)) && !(has_own_body_or_accessor_body(hir, decl) || m.has(Modifiers::EXPECT)) =>
            {
                Modality::Abstract
            }
            Some(md) => md,
            None => resolve_modality(hir, decl, kind, class, property, raw_visibility),
        };

        if !overridden.is_empty() {
            // `MODIFIERS_FROM_OVERRIDDEN`.
            for bit in [sf::OPERATOR, sf::INFIX] {
                if overridden.iter().any(|o| o.has(bit)) {
                    flags |= bit;
                }
            }
        }

        if kind == DeclStatusKind::RegularClass && flags & sf::VALUE_CLASS != 0 {
            // `@JvmInline` or `FullValueClasses` disabled (the default): an inline class.
            flags |= sf::INLINE;
        }

        if class.is_some_and(|c| c.status().has(sf::EXPECT)) {
            flags |= sf::EXPECT;
        }

        // `computeMustUseReturnValue` (return value checker disabled): the first overridden's.
        if is_callable(kind) {
            if let Some(first) = overridden.first() {
                flags |= first.flags & (sf::RETURN_VALUE_MUST_USE | sf::RETURN_VALUE_IGNORABLE);
            }
        }
        Status { visibility, modality, flags }
    }

    /// The raw modality after the status transformers of the session's compiler plugins.
    #[allow(clippy::too_many_arguments)]
    fn transform_raw_modality(
        &self,
        session: SessionId,
        kind: DeclStatusKind,
        class: Option<ContainingClass<'_>>,
        property: Option<ContainingProperty>,
        this_class: Option<ClassSymbol>,
        decl: &Decl,
        raw_modality: Option<Modality>,
    ) -> Option<Modality> {
        let env = self.session(session).scope_session.env;
        let target = match kind {
            DeclStatusKind::RegularClass => StatusTarget::RegularClass(this_class.expect("class symbol")),
            DeclStatusKind::TypeAlias => StatusTarget::TypeAlias(this_class.expect("type alias symbol")),
            _ => StatusTarget::Callable {
                containing_class: class.map(|c| c.symbol),
                is_static: decl.modifiers.has(Modifiers::STATIC),
                // `propertySymbol.fir.status`: the property's status is resolved before its accessors.
                accessor_property_modality: (kind == DeclStatusKind::PropertyAccessor).then(|| property.map(|p| p.status.modality)),
            },
        };
        env.transform_status(target, DeclarationStatus { modality: raw_modality, default_modality: None }).modality
    }

    /// `resolveVisibility`.
    fn resolve_visibility(&self, session: SessionId, decl: &Decl, kind: DeclStatusKind, class: Option<ContainingClass<'_>>, property: Option<ContainingProperty>, overridden: &[Status]) -> Visibility {
        if kind == DeclStatusKind::Constructor && class.is_some_and(|c| has_private_constructor(c)) {
            return Visibility::Private;
        }
        let fallback_visibility = match (kind, property) {
            (DeclStatusKind::PropertyAccessor, Some(p)) => p.status.visibility,
            _ => Visibility::Public,
        };
        if let Some(c) = class {
            if c.status().has(sf::DATA) && kind == DeclStatusKind::Function && decl.origin == ktrs_sema::hir::DeclOrigin::DataClassMember && decl.name == known::COPY {
                let annotations = c.symbol.data().annotations.get();
                let has = |name: &str| annotations.is_some_and(|a| a.iter().any(|x| x.class_id == ClassId::top_level(FqName::parse("kotlin"), Name::identifier(name))));
                if has("ExposedCopyVisibility") {
                    return Visibility::Public;
                }
                // `DataClassCopyRespectsConstructorVisibility` is not enabled by default.
                if has("ConsistentCopyVisibility") {
                    return self.primary_constructor_visibility(session, c).unwrap_or(fallback_visibility);
                }
                return fallback_visibility;
            }
        }
        let mut max: Option<Visibility> = None;
        for o in overridden {
            max = Some(match max {
                None => o.visibility,
                // `maxWithOrNull { v1, v2 -> Visibilities.compare(v1, v2) ?: -1 }`.
                Some(cur) => {
                    if compare(cur, o.visibility).unwrap_or(-1) >= 0 {
                        cur
                    } else {
                        o.visibility
                    }
                }
            });
        }
        max.map(normalize).unwrap_or(fallback_visibility)
    }

    /// `containingClass.primaryConstructorIfAny(session)?.fir?.visibility`.
    fn primary_constructor_visibility(&self, session: SessionId, class: ContainingClass<'_>) -> Option<Visibility> {
        let DeclKind::Class(c) = &class.decl.kind else { return None };
        let Origin::Source { file, .. } = class.symbol.data().origin else { return None };
        let (hir, syms) = self.file(session, file);
        for &m in &c.declarations {
            if let DeclKind::Constructor(k) = &hir.decl(m).kind {
                if k.is_primary {
                    self.resolve_member(session, hir, syms, m, Some(class));
                    let Some(DeclSymbol::Callable(s)) = syms.get(m) else { return None };
                    return Some(status_of(s).visibility);
                }
            }
        }
        None
    }
}

fn status_of(s: CallableSymbol) -> Status {
    match s.data().status.get() {
        Some(st) => *st,
        None => panic!("overridden {:?} has no resolved status", s.data().id),
    }
}

fn accessors_resolved(s: CallableSymbol) -> bool {
    s.data().accessors.get().is_none_or(|a| [a.getter, a.setter, a.backing_field].into_iter().flatten().all(|x| x.data().status.get().is_some()))
}

fn is_class_like(d: &Decl) -> bool {
    matches!(d.kind, DeclKind::Class(_) | DeclKind::TypeAlias { .. } | DeclKind::AnonymousObject(_))
}

fn is_callable(kind: DeclStatusKind) -> bool {
    !matches!(kind, DeclStatusKind::RegularClass | DeclStatusKind::TypeAlias)
}

/// The property whose `componentFunctionSymbol` is `function`.
fn component_function_property(hir: &HirFile, class: &Decl, function: DeclId) -> Option<DeclId> {
    let DeclKind::Class(c) = &class.kind else { return None };
    c.declarations.iter().copied().find(|m| matches!(&hir.decl(*m).kind, DeclKind::Property(p) if p.component_function == Some(function)))
}

/// `FirClass.hasPrivateConstructor()`.
fn has_private_constructor(c: ContainingClass<'_>) -> bool {
    matches!(c.class_kind(), Some(ClassKind::EnumClass | ClassKind::EnumEntry)) || c.status().modality == Modality::Sealed || c.is_anonymous_object()
}

/// `hasOwnBodyOrAccessorBody()`.
fn has_own_body_or_accessor_body(hir: &HirFile, decl: &Decl) -> bool {
    match &decl.kind {
        DeclKind::Function(f) => f.body.is_some(),
        DeclKind::Property(p) => {
            let accessor_body = |a: Option<DeclId>| a.is_some_and(|a| matches!(&hir.decl(a).kind, DeclKind::PropertyAccessor(x) if x.body.is_some()));
            p.initializer.is_some() || accessor_body(p.getter) || accessor_body(p.setter)
        }
        _ => true,
    }
}

/// `resolveModality`.
fn resolve_modality(hir: &HirFile, decl: &Decl, kind: DeclStatusKind, class: Option<ContainingClass<'_>>, property: Option<ContainingProperty>, raw_visibility: Option<Visibility>) -> Modality {
    match kind {
        DeclStatusKind::RegularClass => {
            let is_interface = matches!(&decl.kind, DeclKind::Class(c) if c.class_kind == ClassKind::Interface);
            if is_interface {
                Modality::Abstract
            } else {
                Modality::Final
            }
        }
        DeclStatusKind::TypeAlias => Modality::Final,
        _ => {
            let containing_property_modality = property.map(|p| p.status.modality);
            match class {
                None => Modality::Final,
                Some(_) if decl.modifiers.has(Modifiers::STATIC) => Modality::Final,
                Some(_) if kind == DeclStatusKind::PropertyAccessor && containing_property_modality.is_some() => containing_property_modality.expect("checked"),
                Some(c) if c.class_kind() == Some(ClassKind::Interface) => {
                    if raw_visibility == Some(Visibility::Private) {
                        Modality::Final
                    } else if !has_own_body_or_accessor_body(hir, decl) {
                        Modality::Abstract
                    } else {
                        Modality::Open
                    }
                }
                Some(_) if decl.modifiers.has(Modifiers::OVERRIDE) => Modality::Open,
                Some(_) => Modality::Final,
            }
        }
    }
}

/// The raw status flags of a declaration (`FirDeclarationStatusImpl` built by the raw builder).
fn raw_flags(decl: &Decl, kind: DeclStatusKind, class: Option<ContainingClass<'_>>) -> u32 {
    let m = decl.modifiers;
    let mut flags = sf::HAS_STABLE_PARAMETER_NAMES;
    let mut map = |bit: u64, flag: u32| {
        if m.has(bit) {
            flags |= flag;
        }
    };
    map(Modifiers::EXPECT, sf::EXPECT);
    map(Modifiers::ACTUAL, sf::ACTUAL);
    map(Modifiers::EXTERNAL, sf::EXTERNAL);
    match kind {
        DeclStatusKind::RegularClass => {
            map(Modifiers::INNER, sf::INNER);
            map(Modifiers::COMPANION, sf::COMPANION);
            map(Modifiers::DATA, sf::DATA);
            map(Modifiers::INLINE, sf::INLINE);
            map(Modifiers::VALUE, sf::VALUE_CLASS);
            map(Modifiers::INLINE, sf::VALUE_CLASS);
            map(Modifiers::FUN, sf::FUN_INTERFACE);
        }
        DeclStatusKind::TypeAlias => {}
        _ => {
            map(Modifiers::OVERRIDE, sf::OVERRIDE);
            map(Modifiers::OPERATOR, sf::OPERATOR);
            map(Modifiers::INFIX, sf::INFIX);
            map(Modifiers::INLINE, sf::INLINE);
            map(Modifiers::TAILREC, sf::TAILREC);
            map(Modifiers::CONST, sf::CONST);
            map(Modifiers::LATEINIT, sf::LATEINIT);
            map(Modifiers::SUSPEND, sf::SUSPEND);
            map(Modifiers::STATIC, sf::STATIC);
        }
    }
    match &decl.kind {
        DeclKind::Property(p) => {
            if p.is_var {
                flags |= sf::IS_VAR;
            }
            if p.delegate.is_some() {
                flags |= sf::DELEGATED;
            }
        }
        DeclKind::BackingField { is_var: true, .. } => flags |= sf::IS_VAR,
        DeclKind::Constructor(_) => {
            if let Some(c) = class {
                let owner = c.decl.modifiers;
                if owner.has(Modifiers::SEALED) && visibility_of_modifiers(m) != Some(Visibility::Private) {
                    flags |= sf::FROM_SEALED;
                }
                if owner.has(Modifiers::ENUM) {
                    flags |= sf::FROM_ENUM;
                }
            }
        }
        _ => {}
    }
    flags
}

/// Resolves all files of the given sessions in parallel (the STATUS phase of the pipeline).
pub fn run_status_phase(phase: &StatusPhase<'_>) {
    use rayon::prelude::*;
    let files: Vec<(SessionId, FileId)> = phase.sessions.iter().flat_map(|(id, s)| s.sources.files.iter().map(move |f| (*id, f.id))).collect();
    files.par_iter().for_each(|(s, f)| phase.resolve_file(*s, *f));
}
