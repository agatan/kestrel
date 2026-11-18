//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/tower/TowerLevels.kt,
//! tower/TowerLevelHandler.kt and calls/ConstructorProcessing.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! Not supported yet: backing
//! field candidates of `field`, companion extensions, `FirActualizingScope`, type alias
//! constructors (the expanded class's constructors are used) and SAM constructors.

use ktrs_sema::hir::ClassKind;
use ktrs_sema::name::Name;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol};
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::types::{Projection, TypeId, TypeKind};

use crate::member_scopes::copy_type::CallableCopyTypeCalculator;
use crate::member_scopes::{ClassifierSymbol, FirScope, ScopeRef, ScopeSubstitutor};
use crate::scopes::{Scope, ScopeClassifier};
use crate::inference::model::position::CandidateApplicability;
use crate::tower_data::{ImplicitValueRef, TowerScope};

use super::super::atoms::AtomExpr;
use super::super::call_info::{CallInfo, CallKind, ExplicitReceiver};
use super::super::candidate::{CandidateSymbol, OriginScope};
use super::super::candidate_factory::fully_expanded_class;
use super::super::symbol_utils as su;
use super::super::{ExprKind, ResolutionHost};
use super::TowerContext;

/// `ProcessResult`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProcessResult {
    Found,
    ScopeEmpty,
}

impl ProcessResult {
    pub fn plus(self, other: ProcessResult) -> ProcessResult {
        if self == ProcessResult::Found || other == ProcessResult::Found {
            ProcessResult::Found
        } else {
            self
        }
    }
}

/// `ReceiverValue`: `ExpressionReceiverValue` or `ImplicitReceiverValue`.
#[derive(Clone, Debug)]
pub enum ReceiverValue {
    Expression(ExplicitReceiver),
    Implicit(ImplicitValueRef),
}

impl ReceiverValue {
    /// `receiverExpression`.
    pub fn atom_expr(&self) -> AtomExpr {
        match self {
            ReceiverValue::Expression(ExplicitReceiver::Expr(e)) => AtomExpr::Expr(*e),
            ReceiverValue::Expression(ExplicitReceiver::Stub { ty, source }) => AtomExpr::Stub { ty: Some(*ty), source: *source },
            ReceiverValue::Implicit(v) => AtomExpr::Implicit { value: v.clone(), ty: v.ty() },
        }
    }

    /// `type`.
    pub fn ty(&self, host: &dyn ResolutionHost) -> TypeId {
        match self {
            ReceiverValue::Expression(ExplicitReceiver::Expr(e)) => host.resolved_type(*e),
            ReceiverValue::Expression(ExplicitReceiver::Stub { ty, .. }) => *ty,
            ReceiverValue::Implicit(v) => v.ty(),
        }
    }

    /// The scope `DispatchReceiverMemberScopeTowerLevel.processMembers` looks members up in:
    /// with CacheLocalVariableScopes, `cachedScopeIfAvailable()` of expression receivers (the
    /// scope of the implicit receiver an explicit `this` refers to, or the cached scope of a
    /// local variable), else `scope()`.
    pub fn member_scope(&self, host: &dyn ResolutionHost) -> Option<ScopeRef> {
        let ReceiverValue::Expression(ExplicitReceiver::Expr(e)) = self else { return self.scope(host) };
        if !host.session().supports(ktrs_sema::typesystem::LanguageFeature::CacheLocalVariableScopes) {
            return self.scope(host);
        }
        if let ExprKind::ThisReceiver { bound: Some(owner), .. } = host.expr_kind(*e) {
            // `implicitValueStorage.getBySymbol(boundSymbol)?.scope()`: the receiver value of the
            // current context, whose scope is computed once.
            use crate::tower_data::ImplicitBoundSymbol as B;
            use ktrs_sema::hir::ThisOwner as O;
            let storage = &host.tower_data_context().implicit_value_storage;
            let current = storage.implicit_values().iter().find(|v| match (v.bound_symbol, owner) {
                (B::Class(a), O::Class(b)) => a == b,
                (B::ExtensionReceiver(a), O::ExtensionReceiver(b)) => a == b,
                _ => false,
            });
            if let Some(current) = current {
                return current.implicit_scope(host.session().scope_session);
            }
        }
        host.tower_data_context().local_variable_scope_storage.get_scope(host.resolved_variable_of(*e), || host.data_flow_variable(*e), host.resolved_type(*e), || self.scope(host))
    }

    /// `scope()`.
    pub fn scope(&self, host: &dyn ResolutionHost) -> Option<ScopeRef> {
        let ss = host.session().scope_session;
        match self {
            ReceiverValue::Implicit(v) => v.implicit_scope(ss),
            ReceiverValue::Expression(ExplicitReceiver::Stub { ty, .. }) => ss.type_scope(*ty, CallableCopyTypeCalculator::DoNothing),
            ReceiverValue::Expression(ExplicitReceiver::Expr(e)) => {
                let mut e = *e;
                if let ExprKind::CheckNotNull { argument, .. } = host.expr_kind(e) {
                    e = argument;
                }
                // `FirSmartCastExpression.smartcastScope`: the scope of the smart cast type (the
                // intersection of the original and smart cast types is the expression type), or of
                // `smartcastTypeWithoutNullableNothing` when the smart cast type is `Nothing?`
                // (`x!!.length` where `x == null`).
                let t = host.resolved_type(e);
                let t = match host.expr_kind(e) {
                    ExprKind::SmartCast { smartcast_type, smartcast_type_without_nullable_nothing, is_stable: false, original, .. } if !smartcast_type.is_error() => {
                        // `FirUnstableSmartcastTypeScope`: members of the smart cast type are
                        // found, and rejected by `CheckDispatchReceiver`.
                        let smartcast_type = smartcast_type_without_nullable_nothing.unwrap_or(smartcast_type);
                        let smartcast_scope = ss.type_scope(smartcast_type, CallableCopyTypeCalculator::DoNothing);
                        let original_scope = ss.type_scope(host.resolved_type(original), CallableCopyTypeCalculator::DoNothing);
                        return match (smartcast_scope, original_scope) {
                            (Some(s), Some(o)) => Some(crate::member_scopes::unstable_smartcast::unstable_smartcast_scope(s, o)),
                            (s, None) => s,
                            (None, o) => o,
                        };
                    }
                    ExprKind::SmartCast { smartcast_type, smartcast_type_without_nullable_nothing, .. } if !smartcast_type.is_error() => {
                        smartcast_type_without_nullable_nothing.unwrap_or_else(|| host.resolved_type(e))
                    }
                    _ => t,
                };
                if matches!(t.kind(), TypeKind::IntegerLiteral { .. }) {
                    return super::super::integer_operators::integer_constant_operator_scope(ss, t);
                }
                ss.type_scope(t, CallableCopyTypeCalculator::DoNothing)
            }
        }
    }

    /// The original receiver of a stable smart cast (`getOriginalReceiverExpressionIfStableSmartCast`).
    fn original_if_stable_smart_cast(&self, host: &dyn ResolutionHost) -> Option<AtomExpr> {
        match self {
            ReceiverValue::Expression(ExplicitReceiver::Expr(e)) => match host.expr_kind(*e) {
                ExprKind::SmartCast { original, is_stable: true, .. } => Some(AtomExpr::Expr(original)),
                _ => None,
            },
            ReceiverValue::Implicit(v) if v.ty() != v.original_type() => Some(AtomExpr::Implicit { value: v.clone(), ty: v.original_type() }),
            _ => None,
        }
    }
}

/// `ConstructorFilter`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConstructorFilter {
    OnlyInner,
    OnlyNested,
    Both,
}

impl ConstructorFilter {
    fn accepts(self, is_inner: bool) -> bool {
        match self {
            ConstructorFilter::Both => true,
            ConstructorFilter::OnlyInner => is_inner,
            ConstructorFilter::OnlyNested => !is_inner,
        }
    }
}

/// The scope of a scope-based level: a scope of the task's tower data by position (shared by
/// the task's steps instead of cloned into each), or a scope of the level's own.
#[derive(Clone, Debug)]
pub enum LevelScope {
    /// `reversedFilteredLocalScopes[i]` of the task.
    Local(u32),
    /// The scope of the task's non-local tower data element at this depth.
    NonLocal(u32),
    Own(TowerScope),
}

/// A tower level.
#[derive(Clone, Debug)]
pub enum TowerLevel {
    /// `DispatchReceiverMemberScopeTowerLevel`.
    DispatchReceiverMember { dispatch_receiver: ReceiverValue, given_extension_receiver: Option<ReceiverValue>, skip_synthetics: bool },
    /// `ScopeBasedTowerLevel`.
    ScopeBased {
        scope: LevelScope,
        given_extension_receiver: Option<ReceiverValue>,
        with_hide_members_only: bool,
        constructor_filter: ConstructorFilter,
        /// `dispatchReceiverForStatics`: an implicit qualifier of this class.
        dispatch_receiver_for_statics: Option<StaticsReceiver>,
    },
}

/// The `ExpressionReceiverValue` of statics: an explicit qualifier or an implicit qualifier of
/// a class (`toImplicitResolvedQualifierReceiver`, materialized only when a static candidate uses it).
#[derive(Clone, Debug)]
pub enum StaticsReceiver {
    Explicit(ExplicitReceiver),
    ImplicitQualifier(ClassSymbol),
}

/// `TowerLevelProcessor` output: the candidate data before `createCandidate`.
pub struct LevelCandidate {
    pub symbol: CandidateSymbol,
    pub dispatch_receiver: Option<AtomExpr>,
    pub given_extension_receiver: Option<AtomExpr>,
    pub scope: Option<OriginScope>,
    pub objects_by_name: bool,
    pub is_from_original_type_in_presence_of_smart_cast: bool,
}

fn has_extension_receiver(s: CallableSymbol) -> bool {
    su::receiver_type(s).is_some()
}

fn is_function_symbol(s: CallableSymbol) -> bool {
    matches!(s.kind(), CallableKind::Function | CallableKind::Constructor)
}

fn is_variable_symbol(s: CallableSymbol) -> bool {
    matches!(s.kind(), CallableKind::Property | CallableKind::Field | CallableKind::EnumEntry | CallableKind::LocalVariable | CallableKind::ValueParameter | CallableKind::SyntheticProperty)
}

/// Processes the callables of a tower scope (functions or properties).
fn tower_scope_callables(scope: &TowerScope, name: Name, functions: bool, f: &mut dyn FnMut(CallableSymbol)) {
    match scope {
        TowerScope::Local(l) => {
            if functions {
                l.process_functions_by_name(name, f)
            } else {
                l.process_properties_by_name(name, f)
            }
        }
        TowerScope::Member(m) => {
            if functions {
                m.process_functions_by_name(name, f)
            } else {
                m.process_properties_by_name(name, f)
            }
        }
        TowerScope::Classifier(_) => {}
    }
}

/// The callables of an importing scope with the class each member of an object or static was
/// imported through (`importedFromObjectOrStaticData.objectClassId`).
fn importing_scope_callables(ctx: &TowerContext<'_>, scope: &Scope, name: Name, functions: bool, f: &mut dyn FnMut(CallableSymbol, Option<ClassSymbol>)) {
    let s = ctx.host.session();
    scope.process_callables_by_name(s.resolver, s.session, Some(s.scope_session), name, &mut |c, imported_from| {
        let ok = if functions { is_function_symbol(c) } else { is_variable_symbol(c) };
        if ok {
            f(c, imported_from)
        }
    });
}

fn origin_scope_of(scope: &TowerScope) -> OriginScope {
    match scope {
        TowerScope::Local(_) => OriginScope::Local,
        TowerScope::Classifier(Scope::DefaultStarImporting(..)) => OriginScope::Importing { is_default_star: true },
        TowerScope::Classifier(_) => OriginScope::Importing { is_default_star: false },
        TowerScope::Member(_) => OriginScope::Other,
    }
}

impl TowerLevel {
    /// `ScopeBasedTowerLevel.areThereExtensionReceiverOptions()`.
    pub fn is_scope_based_without_extension_receiver(&self) -> bool {
        matches!(self, TowerLevel::ScopeBased { given_extension_receiver: None, .. })
    }

    /// `TowerLevelHandler.handleLevel` for this level.
    pub(super) fn handle(
        &self,
        names: &super::TowerDataElementsForName,
        ctx: &mut TowerContext<'_>,
        info: &CallInfo,
        should_stop_resolve: &dyn Fn() -> bool,
        consumer: &mut dyn FnMut(&mut TowerContext<'_>, LevelCandidate) -> CandidateApplicability,
    ) -> ProcessResult {
        match info.call_kind {
            CallKind::VariableAccess => {
                let mut r = self.process_properties_by_name(names, ctx, info, consumer);
                if !should_stop_resolve() && self.is_scope_based_without_extension_receiver() {
                    r = r.plus(self.process_objects_by_name(names, ctx, info, consumer));
                }
                r
            }
            CallKind::Function | CallKind::CollectionLiteral => self.process_functions_by_name(names, ctx, info, consumer),
            CallKind::CallableReference => {
                let a = self.process_functions_by_name(names, ctx, info, consumer);
                a.plus(self.process_properties_by_name(names, ctx, info, consumer))
            }
            other => panic!("Unsupported call kind in tower resolver: {other:?}"),
        }
    }

    fn process_functions_by_name(&self, names: &super::TowerDataElementsForName, ctx: &mut TowerContext<'_>, info: &CallInfo, consumer: &mut dyn FnMut(&mut TowerContext<'_>, LevelCandidate) -> CandidateApplicability) -> ProcessResult {
        match self {
            TowerLevel::DispatchReceiverMember { dispatch_receiver, given_extension_receiver, skip_synthetics } => {
                process_members(ctx, info, dispatch_receiver, given_extension_receiver.as_ref(), *skip_synthetics, true, consumer)
            }
            TowerLevel::ScopeBased { scope, given_extension_receiver, with_hide_members_only, constructor_filter, dispatch_receiver_for_statics } => {
                let scope = names.scope(scope);
                let mut symbols: Vec<(CallableSymbol, Option<ClassSymbol>)> = Vec::new();
                process_constructors_by_name(ctx, scope, info, *constructor_filter, &mut |c| symbols.push((c, None)));
                match scope {
                    TowerScope::Classifier(s) => importing_scope_callables(ctx, s, info.name, true, &mut |c, from| symbols.push((c, from))),
                    other => tower_scope_callables(other, info.name, true, &mut |c| symbols.push((c, None))),
                }
                let empty = symbols.is_empty();
                for (c, imported_from) in symbols {
                    consume_callable_candidate(ctx, scope, c, imported_from, given_extension_receiver.as_ref(), *with_hide_members_only, dispatch_receiver_for_statics.as_ref(), consumer);
                }
                if empty {
                    ProcessResult::ScopeEmpty
                } else {
                    ProcessResult::Found
                }
            }
        }
    }

    fn process_properties_by_name(&self, names: &super::TowerDataElementsForName, ctx: &mut TowerContext<'_>, info: &CallInfo, consumer: &mut dyn FnMut(&mut TowerContext<'_>, LevelCandidate) -> CandidateApplicability) -> ProcessResult {
        match self {
            TowerLevel::DispatchReceiverMember { dispatch_receiver, given_extension_receiver, skip_synthetics } => {
                process_members(ctx, info, dispatch_receiver, given_extension_receiver.as_ref(), *skip_synthetics, false, consumer)
            }
            TowerLevel::ScopeBased { scope, given_extension_receiver, with_hide_members_only, dispatch_receiver_for_statics, .. } => {
                let scope = names.scope(scope);
                let mut symbols: Vec<(CallableSymbol, Option<ClassSymbol>)> = Vec::new();
                match scope {
                    TowerScope::Classifier(s) => importing_scope_callables(ctx, s, info.name, false, &mut |c, from| symbols.push((c, from))),
                    other => tower_scope_callables(other, info.name, false, &mut |c| symbols.push((c, None))),
                }
                let empty = symbols.is_empty();
                for (c, imported_from) in symbols {
                    consume_callable_candidate(ctx, scope, c, imported_from, given_extension_receiver.as_ref(), *with_hide_members_only, dispatch_receiver_for_statics.as_ref(), consumer);
                }
                if empty {
                    ProcessResult::ScopeEmpty
                } else {
                    ProcessResult::Found
                }
            }
        }
    }

    fn process_objects_by_name(&self, names: &super::TowerDataElementsForName, ctx: &mut TowerContext<'_>, info: &CallInfo, consumer: &mut dyn FnMut(&mut TowerContext<'_>, LevelCandidate) -> CandidateApplicability) -> ProcessResult {
        let TowerLevel::ScopeBased { scope, .. } = self else { return ProcessResult::Found };
        let scope = names.scope(scope);
        let mut classes: Vec<CandidateSymbol> = Vec::new();
        process_classifiers_by_name(ctx, scope, info.name, &mut |c, _| match c {
            ClassifierSymbol::Class(c) => classes.push(CandidateSymbol::Class(c)),
            ClassifierSymbol::TypeParameter(p) => classes.push(CandidateSymbol::TypeParameter(p)),
        });
        let empty = classes.is_empty();
        for symbol in classes {
            consumer(
                ctx,
                LevelCandidate {
                    symbol,
                    dispatch_receiver: None,
                    given_extension_receiver: None,
                    scope: Some(origin_scope_of(scope)),
                    objects_by_name: true,
                    is_from_original_type_in_presence_of_smart_cast: false,
                },
            );
        }
        if empty {
            ProcessResult::ScopeEmpty
        } else {
            ProcessResult::Found
        }
    }
}

/// `processClassifiersByName` of a tower scope.
fn process_classifiers_by_name(ctx: &TowerContext<'_>, scope: &TowerScope, name: Name, f: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
    match scope {
        TowerScope::Classifier(s) => {
            let session = ctx.host.session();
            s.process_classifiers_by_name_with_substitution(session.resolver, session.session, name, &mut |c, substitution| {
                let substitutor = if substitution.is_empty() { ScopeSubstitutor::EMPTY } else { substitution.to_scope_substitutor() };
                match c {
                    ScopeClassifier::Class(c) => f(ClassifierSymbol::Class(c), &substitutor),
                    ScopeClassifier::TypeParameter(p) => f(ClassifierSymbol::TypeParameter(p), &substitutor),
                }
            });
        }
        TowerScope::Local(l) => l.process_classifiers_by_name(name, &mut |c| f(ClassifierSymbol::Class(c), &ScopeSubstitutor::EMPTY)),
        TowerScope::Member(m) => m.process_classifiers_by_name_with_substitution(name, f),
    }
}

/// `processConstructorsByName`: constructors of the matching classifier, substituted by the
/// substitutor the scope attaches to it (`processConstructors(matchedClassSymbol, substitutor)`).
/// `getFirstClassifierOrNull` (`FirTypeCandidateCollector`): the classifier of the best
/// applicability; when two differ (two explicit imports of one name) the scope offers no
/// constructor at all.
fn process_constructors_by_name(ctx: &TowerContext<'_>, scope: &TowerScope, info: &CallInfo, filter: ConstructorFilter, f: &mut dyn FnMut(CallableSymbol)) {
    let mut collector = crate::type_resolver::ClassCandidateCollector::new();
    let s = ctx.host.session();
    let containing = containing_classes(ctx);
    process_classifiers_by_name(ctx, scope, info.name, &mut |c, substitutor| {
        let ClassifierSymbol::Class(c) = c else { return };
        if !filter.accepts(s.resolver.is_inner(c)) {
            return;
        }
        collector.process(s.resolver, s.session, ctx.host.file(), &containing, c, substitutor.clone());
    });
    let Some((matched, substitutor)) = collector.single() else { return };
    let Some(class) = fully_expanded_class(ctx.host, matched) else { return };
    if !matches!(class.data().like, ClassLikeKind::Class(_)) {
        return;
    }
    let ss = ctx.host.session().scope_session;
    if matched.data().like == ClassLikeKind::TypeAlias {
        let mut constructors = Vec::new();
        ss.declared_member_scope(class).process_declared_constructors(&mut |c| constructors.push(c));
        for c in constructors {
            if let Some(copy) = super::super::typealias_constructors::type_alias_constructor(&*ctx.host, matched, c) {
                f(copy);
            }
        }
    } else {
        scope_for_constructors(ctx.host, class, substitutor).process_declared_constructors(f);
    }
    // `processSyntheticConstructors`
    if let Some(sam) = super::super::sam_constructor::sam_constructor(&*ctx.host, matched) {
        f(sam);
    }
}

/// `FirClass.scopeForConstructors(substitutor, memberOwnerClass = null)`: the constructors of
/// `class` as the scope that found the class sees them, i.e. with the outer type parameters an
/// inner class captures substituted (`stack.Cursor(1)` constructs `Stack<String>.Cursor`).
pub(crate) fn scope_for_constructors(host: &dyn ResolutionHost, class: ClassSymbol, substitutor: ScopeSubstitutor) -> ScopeRef {
    host.session().scope_session.scope_for_class(class, substitutor, class.class_id())
}

fn containing_classes(ctx: &TowerContext<'_>) -> Vec<ClassSymbol> {
    ctx.host
        .containing_declarations()
        .iter()
        .filter_map(|d| match d {
            super::super::ContainingDeclaration::Class(c) => Some(*c),
            _ => None,
        })
        .collect()
}

/// `ScopeBasedTowerLevel.consumeCallableCandidate`.
fn consume_callable_candidate(
    ctx: &mut TowerContext<'_>,
    scope: &TowerScope,
    candidate: CallableSymbol,
    imported_from: Option<ClassSymbol>,
    given_extension_receiver: Option<&ReceiverValue>,
    with_hide_members_only: bool,
    dispatch_receiver_for_statics: Option<&StaticsReceiver>,
    consumer: &mut dyn FnMut(&mut TowerContext<'_>, LevelCandidate) -> CandidateApplicability,
) {
    if su::is_companion_extension(candidate) {
        return;
    }
    if with_hide_members_only && !su::has_annotation(candidate, standard_class_ids().annotations.hides_members) {
        return;
    }
    let receiver_expected = with_hide_members_only || given_extension_receiver.is_some();
    if has_extension_receiver(candidate) != receiver_expected {
        return;
    }
    // `importedFromObjectOrStaticData`: members of objects and statics imported by name are called
    // on the class they were imported through (an implicit qualifier).
    let imported_from = imported_from.filter(|c| matches!(c.data().like, ClassLikeKind::Class(_)));
    // `candidate is FirBackingFieldSymbol`: the dispatch receiver of the property's class.
    let backing_field_receiver = if matches!(scope, TowerScope::Local(_)) && candidate.kind() == CallableKind::Field {
        candidate.data().dispatch_class.and_then(|owner| {
            ctx.host.tower_data_context().implicit_receivers().iter().rev().find(|r| {
                r.kind == crate::tower_data::ImplicitValueKind::DispatchReceiver && ctx.host.session().ctx.fully_expanded_type(r.ty()).class_id() == Some(owner)
            }).cloned()
        })
    } else {
        None
    };
    let dispatch_receiver = if let Some(r) = backing_field_receiver {
        Some(AtomExpr::Implicit { ty: r.ty(), value: r })
    } else if let Some(class) = imported_from {
        Some(AtomExpr::Expr(ctx.implicit_qualifier(class)))
    } else if candidate.kind() != CallableKind::Constructor && su::is_static(candidate) {
        dispatch_receiver_for_statics.map(|s| match s {
            StaticsReceiver::Explicit(ExplicitReceiver::Expr(e)) => AtomExpr::Expr(*e),
            StaticsReceiver::Explicit(ExplicitReceiver::Stub { ty, source }) => AtomExpr::Stub { ty: Some(*ty), source: *source },
            StaticsReceiver::ImplicitQualifier(c) => AtomExpr::Expr(ctx.implicit_qualifier(*c)),
        })
    } else {
        None
    };
    if dispatch_receiver.is_none() && should_skip_candidate_with_inconsistent_extension_receiver(ctx, scope, candidate, given_extension_receiver) {
        return;
    }
    consumer(
        ctx,
        LevelCandidate {
            symbol: CandidateSymbol::Callable(candidate),
            dispatch_receiver,
            given_extension_receiver: given_extension_receiver.map(ReceiverValue::atom_expr),
            scope: Some(origin_scope_of(scope)),
            objects_by_name: false,
            is_from_original_type_in_presence_of_smart_cast: false,
        },
    );
}

/// `shouldSkipCandidateWithInconsistentExtensionReceiver`.
fn should_skip_candidate_with_inconsistent_extension_receiver(ctx: &TowerContext<'_>, scope: &TowerScope, candidate: CallableSymbol, given: Option<&ReceiverValue>) -> bool {
    if !matches!(scope, TowerScope::Classifier(Scope::DefaultStarImporting(..))) {
        return false;
    }
    let Some(given) = given else { return false };
    let Some(declaration_receiver_type) = su::receiver_type(candidate) else { return false };
    let TypeKind::Class { class, args, .. } = declaration_receiver_type.kind() else { return false };
    let star: ktrs_sema::types::Args = args.iter().map(|_| Projection::Star).collect();
    let star_projected = TypeId::class(*class, star, true);
    let extension_receiver_type = given.ty(ctx.host);
    if !matches!(extension_receiver_type.kind(), TypeKind::Class { .. }) {
        return false;
    }
    !ctx.host.session().ctx.is_subtype_of_types(extension_receiver_type, star_projected, false)
}

/// `DispatchReceiverMemberScopeTowerLevel.processMembers`.
fn process_members(
    ctx: &mut TowerContext<'_>,
    info: &CallInfo,
    dispatch_receiver: &ReceiverValue,
    given_extension_receiver: Option<&ReceiverValue>,
    skip_synthetics: bool,
    functions: bool,
    consumer: &mut dyn FnMut(&mut TowerContext<'_>, LevelCandidate) -> CandidateApplicability,
) -> ProcessResult {
    let Some(scope) = dispatch_receiver.member_scope(ctx.host) else { return ProcessResult::ScopeEmpty };
    let ss = ctx.host.session().scope_session;
    let collect = |scope: ScopeRef, out: &mut Vec<CallableSymbol>| -> ProcessResult {
        let mut result = ProcessResult::ScopeEmpty;
        let mut f = |s: CallableSymbol| {
            result = ProcessResult::Found;
            if has_extension_receiver(s) == given_extension_receiver.is_some() {
                out.push(s);
            }
        };
        if functions {
            // `processFunctionsAndConstructorsByName(info, ConstructorFilter.OnlyInner)`: inner
            // class constructors through the member scope.
            let mut constructor_owner: Option<(ClassSymbol, ScopeSubstitutor)> = None;
            scope.process_classifiers_by_name_with_substitution(info.name, &mut |c, substitutor| {
                if constructor_owner.is_none() {
                    if let ClassifierSymbol::Class(c) = c {
                        constructor_owner = Some((c, substitutor.clone()));
                    }
                }
            });
            if let Some((c, substitutor)) = constructor_owner {
                if su::is_inner_class(c) {
                    ss.scope_for_class(c, substitutor, c.class_id()).process_declared_constructors(&mut f);
                }
            }
            scope.process_functions_by_name(info.name, &mut f);
        } else {
            scope.process_properties_by_name(info.name, &mut f);
        }
        result
    };
    let original = dispatch_receiver.original_if_stable_smart_cast(ctx.host);
    let scope_without_smartcast = original.as_ref().and_then(|o| {
        let t = match o {
            AtomExpr::Expr(e) => ctx.host.resolved_type(*e),
            AtomExpr::Implicit { ty, .. } => *ty,
            AtomExpr::Stub { ty, .. } => (*ty)?,
        };
        ss.type_scope(t, CallableCopyTypeCalculator::DoNothing)
    });
    let mut process_result;
    match scope_without_smartcast {
        None => {
            let mut found = Vec::new();
            process_result = collect(scope, &mut found);
            for c in found {
                consumer(
                    ctx,
                    LevelCandidate {
                        symbol: CandidateSymbol::Callable(c),
                        dispatch_receiver: Some(dispatch_receiver.atom_expr()),
                        given_extension_receiver: given_extension_receiver.map(ReceiverValue::atom_expr),
                        scope: Some(OriginScope::Type(scope)),
                        objects_by_name: false,
                        is_from_original_type_in_presence_of_smart_cast: false,
                    },
                );
            }
        }
        Some(scope_without_smartcast) => {
            // (member, base scope, dispatch receiver to use: unwrap smart cast?, smartcast if unwrapped invisible)
            let mut map: Vec<(CallableSymbol, ScopeRef, DispatchReceiverToUse)> = Vec::new();
            let mut from_original = Vec::new();
            process_result = collect(scope_without_smartcast, &mut from_original);
            for c in from_original {
                map.push((c, scope_without_smartcast, DispatchReceiverToUse::UnwrapSmartcast));
            }
            let mut from_smartcast = Vec::new();
            process_result = process_result.plus(collect(scope, &mut from_smartcast));
            let receiver_type = dispatch_receiver.ty(ctx.host);
            let original_type = match original.as_ref().expect("original") {
                AtomExpr::Expr(e) => ctx.host.resolved_type(*e),
                AtomExpr::Implicit { ty, .. } => *ty,
                AtomExpr::Stub { ty, .. } => ty.expect("stub type"),
            };
            let tctx = ctx.host.session().ctx;
            let original_unsafe = !ktrs_sema::typesystem::checker::AbstractNullabilityChecker::is_subtype_of_any_ctx(tctx, original_type);
            for m in from_smartcast {
                match map.iter_mut().find(|(k, _, _)| *k == m) {
                    Some(existing) if !tu::is_nullable_nothing(receiver_type) && !original_unsafe => existing.2 = DispatchReceiverToUse::SmartcastIfUnwrappedInvisible,
                    Some(existing) => {
                        existing.1 = scope;
                        existing.2 = DispatchReceiverToUse::SmartcastWithoutUnwrapping;
                    }
                    None => map.push((m, scope, DispatchReceiverToUse::SmartcastWithoutUnwrapping)),
                }
            }
            for (c, base_scope, to_use) in map {
                let unwrap = to_use != DispatchReceiverToUse::SmartcastWithoutUnwrapping;
                let receiver = if unwrap { original.clone() } else { Some(dispatch_receiver.atom_expr()) };
                let applicability = Some(consumer(
                    ctx,
                    LevelCandidate {
                        symbol: CandidateSymbol::Callable(c),
                        dispatch_receiver: receiver,
                        given_extension_receiver: given_extension_receiver.map(ReceiverValue::atom_expr),
                        scope: Some(OriginScope::Type(base_scope)),
                        objects_by_name: false,
                        is_from_original_type_in_presence_of_smart_cast: unwrap,
                    },
                ));
                if applicability == Some(CandidateApplicability::K2VisibilityError) && to_use == DispatchReceiverToUse::SmartcastIfUnwrappedInvisible {
                    consumer(
                        ctx,
                        LevelCandidate {
                            symbol: CandidateSymbol::Callable(c),
                            dispatch_receiver: Some(dispatch_receiver.atom_expr()),
                            given_extension_receiver: given_extension_receiver.map(ReceiverValue::atom_expr),
                            scope: Some(OriginScope::Type(base_scope)),
                            objects_by_name: false,
                            is_from_original_type_in_presence_of_smart_cast: false,
                        },
                    );
                }
            }
        }
    }
    if given_extension_receiver.is_none() && !skip_synthetics && !functions {
        let dispatch_receiver_type = dispatch_receiver.ty(ctx.host);
        let (type_for_synthetic_scope, use_site) = if tu::is_raw(dispatch_receiver_type) {
            let t = tu::convert_to_non_raw_version(dispatch_receiver_type);
            (t, ss.type_scope(t, CallableCopyTypeCalculator::DoNothing).expect("No scope for flexible type scope, while it's not null"))
        } else {
            (dispatch_receiver_type, scope)
        };
        // `isSuperCall = info.callSite.isSuperCall()`.
        let is_super_call = matches!(info.explicit_receiver, Some(ExplicitReceiver::Expr(e)) if matches!(ctx.host.expr_kind(e), ExprKind::SuperReceiver));
        let synthetic = crate::java::synthetic::SyntheticPropertiesScope::new(ss.env, use_site, type_for_synthetic_scope, is_super_call);
        let mut found = Vec::new();
        synthetic.process_properties_by_name(info.name, &mut |s| found.push(s));
        for s in found {
            process_result = ProcessResult::Found;
            consumer(
                ctx,
                LevelCandidate {
                    symbol: CandidateSymbol::Callable(s),
                    dispatch_receiver: Some(dispatch_receiver.atom_expr()),
                    given_extension_receiver: None,
                    scope: Some(OriginScope::Type(scope)),
                    objects_by_name: false,
                    is_from_original_type_in_presence_of_smart_cast: false,
                },
            );
        }
    }
    process_result
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DispatchReceiverToUse {
    UnwrapSmartcast,
    SmartcastWithoutUnwrapping,
    SmartcastIfUnwrappedInvisible,
}

/// Classes are values when they are objects (for diagnostics on qualifiers).
pub fn is_object(c: ClassSymbol) -> bool {
    su::class_kind(c) == Some(ClassKind::Object)
}
