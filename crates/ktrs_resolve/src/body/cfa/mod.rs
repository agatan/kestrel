//! Control-flow analyses of the checker stage, run when a control flow graph is completed.
//!
//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/collectors/
//! components/ControlFlowAnalysisDiagnosticComponent.kt (which graphs are analyzed, and for which
//! local variables) and of the graph-reading part of .../checkers/declaration/
//! {FirMemberPropertiesChecker,FirTopLevelPropertiesChecker}.kt (`collectInitializationInfo`)
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust and restructured as follows.
//!
//! # Business concept
//!
//! A variable must be written before it is read, and a `val` written at most once. Whether that
//! holds depends on the order in which code runs: the control flow graph of a function, of the
//! initialization of a class (property initializers, `init` blocks and constructors in
//! declaration order) or of a file's top-level properties.
//!
//! # Where the analyses run
//!
//! Upstream keeps every graph with its declaration and analyzes it in the checker stage. Here
//! the graphs live only while a file's bodies are resolved, so the analyses run when a graph is
//! completed and only their results are kept with the resolved bodies ([`CfaResults`]):
//!
//! - diagnostics, by analysis unit ([`CfaUnit`]): a declaration can be resolved more than once
//!   (racing computations of an implicit type), and the first recorded result of a unit wins;
//! - the facts the declaration checkers need ([`PropertyInitialization`]): which properties are
//!   definitely assigned when the initialization of their class or file ends.
//!
//! Analysis roots are the graphs that are not part of another graph: non-local functions and
//! accessors, the member and static graphs of non-local classes, the file graph. Everything
//! declared inside a body is a subgraph of one of them.
//!
//! # Invariants and edge cases
//!
//! - **Implicit types.** A body whose declaration has no explicit type is resolved in the
//!   IMPLICIT_TYPES phase, without the graphs of its class and file. Its own graph is complete
//!   then, so its local variables and functions are analyzed there, as a root. In BODY_RESOLVE
//!   such a body is already published and contributes no nodes to the graph of its class
//!   ("opaque"). A property initializer that could matter for the initialization of its owner
//!   (it assigns a member, reads one that may be uninitialized, may not complete, or, in an
//!   enum class, reads an entry or uses the companion object) is
//!   resolved again, privately, to rebuild its nodes ([`BodyResolver::cfa_replay`]); any other
//!   opaque initializer just initializes its property. Not resolved again: an initializer that
//!   refers to its own property (it was resolved while the type of the property was being
//!   computed, which a second resolution cannot reproduce), and delegates; a delegate that
//!   assigns a member makes the initialization of its owner unknown, and nothing is reported
//!   for that owner.
//! - **Cost.** Without local variables that need the analysis (no initializer), and without
//!   reads or assignments of the tracked member properties in the initialization code, no
//!   data flow is computed: the checks then are a scan of the graph nodes of the
//!   initialization code of each class and of the resolved arenas of opaque initializers.
//! - **No result means unknown, not uninitialized.** The declaration checkers report
//!   MUST_BE_INITIALIZED only for owners with recorded facts.
//! - Units of the IMPLICIT_TYPES and BODY_RESOLVE phases are distinct. A function analyzed in
//!   the first has an opaque body in the second, where only its default values are new; like
//!   kotlinc, which keeps the graph of the first resolution, they are not analyzed.
//!
//! - **Conditionally initialized variables** (`LocalPropertyCollector.
//!   conditionallyInitializedProperties`): a variable declared in the body of a `do`-`while`
//!   loop and accessed in the condition of that loop is analyzed even with an initializer, as a
//!   `continue` can reach the condition before the declaration. They are found while the
//!   condition is resolved ([`BodyResolver::cfa_access_in_do_while_condition`]).
//!
//! Not ported: the static graph analysis of FirMemberPropertiesChecker and
//! FirCallsEffectAnalyzer.

mod enum_companion;
mod enum_entries;
mod function_return;
mod tailrec;
pub(crate) mod info;
mod initialization;

use rustc_hash::FxHashMap;

use ktrs_sema::hir::{Body, BodyId, Code, DeclId, DeclKind, DeclRef, ExprId, ExprKind, Modality, Reference, ResolvedSymbol, Source, ThisOwner};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassSymbol, Origin};
use ktrs_sema::types::TypeId;

use crate::dfa::cfg::builder::{hir_decl, CfgExitClassResult};
use crate::dfa::cfg::{Cfg, GraphId, GraphOwner, NodeId, NodeKind};
use crate::dfa::host::{DeclKey, ExprRef};
use crate::diagnostics::{Diagnostic, Positioning};

use super::context::Container;
use super::transformer::BodyResolver;
use super::ResolvedBody;

/// What an analysis unit analyzes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CfaAnalysis {
    /// Initialization of the local variables of a root graph (`FirPropertyInitializationAnalyzer`).
    LocalVariables,
    /// `FirFunctionReturnChecker` of one function.
    FunctionReturn,
    /// `FirTailrecFunctionChecker` of one function.
    Tailrec,
    /// `FirEnumCompanionInEnumConstructorCallChecker` of one class.
    EnumCompanion,
    /// `FirEnumEntryInitializationChecker` of an enum class or of the object of one entry.
    EnumEntries,
    /// Initialization of the member properties of a class, or of the top-level properties of a
    /// file (`FirMemberPropertiesChecker` / `FirTopLevelPropertiesChecker`).
    Properties,
}

/// An analysis of one declaration in one resolution phase: the unit diagnostics are recorded by.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CfaUnit {
    /// The declaration (`None`: the file itself).
    pub owner: Option<DeclKey>,
    pub analysis: CfaAnalysis,
    /// Analyzed by a resolver of the IMPLICIT_TYPES phase.
    pub implicit_phase: bool,
}

/// The owner of initialized properties: a class, or the file (`None`) for top-level properties.
pub type InitializationOwner = Option<DeclKey>;

/// What the initialization graph of a class or file says about its properties (the inputs of
/// `checkProperty`: `isDefinitelyAssigned` and `reachable`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PropertyInitialization {
    /// The properties that are definitely assigned when the initialization ends.
    pub definitely_assigned: Vec<DeclId>,
    /// Where the initialization stops for good: the properties declared after it are not
    /// reachable.
    pub dead_end: Option<DeadEnd>,
}

/// `reachedDeadEnd` of `checkMemberPropertyInitialization`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeadEnd {
    /// The class is declared in dead code.
    Enter,
    /// The initializer of this member (property, `init` block or constructor) never completes.
    After(DeclId),
}

/// The results of the control-flow analyses of a file.
#[derive(Default)]
pub struct CfaResults {
    diagnostics: FxHashMap<CfaUnit, Vec<Diagnostic>>,
    initialization: FxHashMap<InitializationOwner, PropertyInitialization>,
}

impl CfaResults {
    /// Records the diagnostics of a unit; the first result of a unit wins.
    pub(crate) fn record_diagnostics(&mut self, unit: CfaUnit, diagnostics: Vec<Diagnostic>) {
        if !diagnostics.is_empty() {
            self.diagnostics.entry(unit).or_insert(diagnostics);
        }
    }

    pub(crate) fn record_initialization(&mut self, owner: InitializationOwner, facts: PropertyInitialization) {
        self.initialization.entry(owner).or_insert(facts);
    }

    /// All recorded diagnostics, in no particular order.
    pub fn diagnostics(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.values().flatten()
    }

    pub fn initialization(&self, owner: InitializationOwner) -> Option<&PropertyInitialization> {
        self.initialization.get(&owner)
    }
}

/// A statement that can run more than once (`PropertyDeclarationCollector.Data.repeatable`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Repeatable {
    Loop(ExprRef),
    /// An anonymous function whose invocation kind allows revisiting.
    Lambda(DeclKey),
}

/// A `do`-`while` loop being resolved.
#[derive(Default)]
struct DoWhileLoop {
    /// The local variables declared in the loop so far, each with the repeatables it was
    /// declared in (`declaredVariablesInLoop`, should it become a candidate).
    properties: Vec<(CallableSymbol, Vec<Repeatable>)>,
    /// The condition of the loop is being resolved.
    in_condition: bool,
}

/// Positions in the per-root state of [`CfaState`], taken when a possible root is entered.
#[derive(Clone, Copy, Debug)]
pub struct CfaMark {
    candidates: usize,
    replayed: usize,
}

/// The state of the control-flow analyses of the file being resolved.
#[derive(Default)]
pub struct CfaState {
    /// The resolver belongs to the IMPLICIT_TYPES phase (or computes an implicit type on demand).
    pub(crate) implicit_phase: bool,
    /// Local variables declared without initializer or delegate
    /// (`requiresInitialization(isForInitialization = false)`), not analyzed yet.
    candidates: Vec<CallableSymbol>,
    /// The loops and revisitable lambdas being resolved, outermost first.
    repeatables: Vec<Repeatable>,
    /// `declaredVariablesInLoop` restricted to [`Self::candidates`].
    declared_in_repeatable: Vec<(Repeatable, CallableSymbol)>,
    /// `doWhileLoopProperties` and `insideDoWhileConditions` of `LocalPropertyCollector`: the
    /// `do`-`while` loops being resolved, outermost first.
    do_while_loops: Vec<DoWhileLoop>,
    /// Published bodies resolved again to rebuild their graph nodes, until the graph of their
    /// owner is analyzed.
    replayed: Vec<ResolvedBody>,
    /// A published body is being resolved again: its own analyses were recorded when it was
    /// first resolved.
    replaying: bool,
    /// Owners whose initialization cannot be analyzed (see the module documentation).
    unknown_initialization: Vec<InitializationOwner>,
}

impl CfaState {
    /// The state of a resolver of the IMPLICIT_TYPES phase (`implicit_phase`) or of BODY_RESOLVE.
    pub(crate) fn new(implicit_phase: bool) -> CfaState {
        CfaState { implicit_phase, ..Default::default() }
    }

    pub(crate) fn replayed_arena(&self, body: BodyId) -> Option<&Body> {
        self.replayed.iter().find(|b| b.body == body).map(|b| &b.arena)
    }

    pub(crate) fn replayed_symbols(&self, body: BodyId) -> Option<&[Option<super::LocalSymbol>]> {
        self.replayed.iter().find(|b| b.body == body).map(|b| &b.decl_symbols[..])
    }
}

/// `dispatchReceiver?.unwrapSmartcastExpression()` as far as the analyses distinguish it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ReceiverFacts {
    /// No dispatch receiver, or one that is neither `this` nor a qualifier.
    Other,
    /// `FirThisReceiverExpression` with its `boundSymbol`.
    This(Option<ThisOwner>),
    /// `FirResolvedQualifier` with its `qualifierSymbol`.
    Qualifier(Option<ClassSymbol>),
}

impl ReceiverFacts {
    /// `(receiver as? FirThisReceiverExpression)?.calleeReference?.boundSymbol == expected`.
    pub(super) fn is_this_of(self, expected: Option<ClassSymbol>) -> bool {
        let bound = match self {
            ReceiverFacts::This(bound) => bound,
            _ => None,
        };
        bound == expected.map(ThisOwner::Class)
    }

    /// `hasMatchingReceiver` of `PropertyInitializationCheckProcessor`.
    pub(super) fn matches(self, expected: Option<ClassSymbol>) -> bool {
        let qualifier = match self {
            ReceiverFacts::Qualifier(q) => q,
            _ => None,
        };
        self.is_this_of(expected) || qualifier == expected
    }
}

/// What the analyses read from a `FirQualifiedAccessExpression`.
#[derive(Clone, Copy, Debug)]
pub(super) struct AccessFacts {
    /// `calleeReference.toResolvedCallableSymbol()` (references resolved with an error included).
    pub symbol: Option<CallableSymbol>,
    pub receiver: ReceiverFacts,
    pub source: Source,
    /// The access is the receiver resolution creates for a candidate `f.invoke(...)` of a call
    /// `f(...)`. It has a graph node here, but none upstream (KT-76534), where the receiver of
    /// the chosen candidate is checked with its call instead.
    pub is_invoke_receiver: bool,
    /// The callee reference is resolved with an error (`FirResolvedErrorReference`).
    pub is_error: bool,
    pub ty: Option<TypeId>,
}

/// A substitution override that only changes the dispatch receiver type of its original
/// (`Base<T>.x: Any?` seen through `Derived : Base<String>`) stands for the same property. In
/// the scope of an intersection type (`this` smart-cast to a subclass) the member scopes pick
/// either the original or such a copy; the analyses, which compare symbols with the declared
/// members of a class, work on the original.
pub(crate) fn unwrap_receiver_only_substitution_override(mut symbol: CallableSymbol) -> CallableSymbol {
    while let Some(original) = crate::member_scopes::original_for_substitution_override(symbol) {
        let same = |a: Option<&TypeId>, b: Option<&TypeId>| a.is_some() && a == b;
        if !same(symbol.data().return_type.get(), original.data().return_type.get()) || symbol.data().signature.get().and_then(|s| s.receiver) != original.data().signature.get().and_then(|s| s.receiver) {
            break;
        }
        symbol = original;
    }
    symbol
}

/// `FirReference.toResolvedCallableSymbol()`.
fn resolved_callable(reference: &Reference) -> Option<CallableSymbol> {
    let symbol = match reference {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => *c,
        Reference::ResolvedError(e) => e.symbol.callable()?,
        _ => return None,
    };
    Some(unwrap_receiver_only_substitution_override(symbol))
}

/// The facts of the qualified access `id` of `arena`; `None` when it is no
/// `FirQualifiedAccessExpression`.
fn access_facts(arena: &Body, id: ExprId) -> Option<AccessFacts> {
    // A racing resolution of the body may have been published instead of the one the graph was
    // built from: nodes are read defensively.
    let e = arena.exprs.get(id.idx())?;
    let (callee, resolved) = match &e.kind {
        ExprKind::QualifiedAccess { callee, resolved, .. } | ExprKind::Call { callee, resolved, .. } | ExprKind::ComponentCall { callee, resolved, .. } | ExprKind::CallableReference { callee, resolved, .. } => (callee, resolved),
        _ => return None,
    };
    let receiver = match resolved.as_ref().and_then(|r| r.dispatch_receiver) {
        None => ReceiverFacts::Other,
        Some(r) => {
            let mut r = r;
            while let ExprKind::SmartCast { original, .. } = &arena.expr(r).kind {
                r = *original;
            }
            match &arena.expr(r).kind {
                ExprKind::QualifiedAccess { callee: Reference::BoundThis(this), .. } => ReceiverFacts::This(this.bound),
                ExprKind::QualifiedAccess { callee: Reference::This { .. } | Reference::ImplicitThis(_), .. } => ReceiverFacts::This(None),
                ExprKind::ResolvedQualifier(q) => ReceiverFacts::Qualifier(q.symbol),
                _ => ReceiverFacts::Other,
            }
        }
    };
    let is_invoke_receiver = e.source.kind == ktrs_sema::hir::SrcKind::Desugared(ktrs_sema::hir::Desugaring::ImplicitInvokeCall);
    Some(AccessFacts { symbol: resolved_callable(callee), receiver, source: e.source, is_invoke_receiver, is_error: matches!(callee, Reference::ResolvedError(_)), ty: e.ty })
}

/// `FirProperty.hasBackingField` of a source property with resolved `status`: `member` gives
/// the declarations of its accessors and backing field, `refers_to_field` whether the resolved
/// body of an accessor refers to the backing field (`isReferredViaField`, which upstream sets
/// while it resolves the body).
pub(crate) fn has_backing_field<'a>(
    p: &ktrs_sema::hir::PropertyDecl,
    status: &ktrs_sema::symbols::Status,
    member: impl Fn(DeclId) -> &'a ktrs_sema::hir::Decl,
    refers_to_field: impl Fn(Code) -> bool,
) -> bool {
    if status.modality == Modality::Abstract || status.has(sf::EXPECT) || p.delegate.is_some() {
        return false;
    }
    if p.backing_field.is_some_and(|b| matches!(member(b).kind, DeclKind::BackingField { is_default: false, .. })) {
        return true;
    }
    // (body, `isAbstract`) of an accessor.
    let accessor = |id: Option<DeclId>| -> Option<(Option<Code>, bool)> {
        id.map(|a| {
            let decl = member(a);
            match &decl.kind {
                DeclKind::PropertyAccessor(acc) => (acc.body, decl.modifiers.has(ktrs_sema::hir::Modifiers::ABSTRACT)),
                _ => (None, false),
            }
        })
    };
    let Some(getter) = accessor(p.getter) else { return true };
    let setter = accessor(p.setter);
    if p.is_var && setter.is_none() {
        return true;
    }
    if setter == Some((None, false)) || getter == (None, false) {
        return true;
    }
    [getter.0, setter.and_then(|s| s.0)].into_iter().flatten().any(refers_to_field)
}

/// Whether an expression of the resolved `arena` refers to `symbol`.
pub(crate) fn arena_refers_to(arena: &Body, symbol: CallableSymbol) -> bool {
    arena.exprs.iter().any(|e| matches!(&e.kind, ExprKind::QualifiedAccess { callee, .. } if resolved_callable(callee) == Some(symbol)))
}

/// `symbol is FirPropertySymbol` (`toResolvedPropertySymbol`).
pub(super) fn is_property_symbol(c: CallableSymbol) -> bool {
    matches!(c.kind(), CallableKind::Property | CallableKind::LocalVariable | CallableKind::SyntheticProperty)
}

impl BodyResolver {
    // ------------------------------------------------------------------ facts

    /// The resolved arena of `body` for the analyses: the one whose nodes the graphs refer to.
    pub(super) fn cfa_arena(&self, body: Option<BodyId>) -> Option<&Body> {
        self.arena_of(body)
    }

    /// The facts of the access a `QualifiedAccessNode` (or the receiver of an implicit `invoke`)
    /// stands for.
    pub(super) fn cfa_access(&self, expr: ExprRef) -> Option<AccessFacts> {
        let (body, id) = self.deref_xref(expr);
        access_facts(self.cfa_arena(body)?, id)
    }

    /// The facts of the left-hand side of the assignment of a `VariableAssignmentNode`:
    /// (`unwrapLValue()` access, `calleeReference` symbol, `lValue.source`).
    pub(super) fn cfa_assignment(&self, expr: ExprRef) -> Option<(Option<AccessFacts>, Option<CallableSymbol>, Source)> {
        let (body, id) = self.deref_xref(expr);
        let arena = self.cfa_arena(body)?;
        let ExprKind::Assignment { lvalue, .. } = &arena.exprs.get(id.idx())?.kind else { return None };
        let source = arena.expr(*lvalue).source;
        // `unwrapLValue()`
        let unwrapped = match &arena.expr(*lvalue).kind {
            ExprKind::DesugaredAssignmentValueReference { expression } => *expression,
            _ => *lvalue,
        };
        let access = access_facts(arena, unwrapped);
        // `calleeReference` (`toReferenceImpl`: through smart casts too)
        let mut target = *lvalue;
        loop {
            match &arena.expr(target).kind {
                ExprKind::SmartCast { original, .. } => target = *original,
                ExprKind::DesugaredAssignmentValueReference { expression } => target = *expression,
                _ => break,
            }
        }
        let symbol = access_facts(arena, target).and_then(|a| a.symbol);
        Some((access, symbol, source))
    }

    /// The declaration of a variable of this file (`symbol.fir`).
    pub(super) fn cfa_variable_decl(&self, c: CallableSymbol) -> Option<&ktrs_sema::hir::Decl> {
        match c.data().origin {
            Origin::Source { file, decl, .. } if file == self.file.id => Some(self.file.decl(decl)),
            Origin::Local { file, body, decl, .. } if file == self.file.id => self.cfa_arena(Some(body)).map(|a| a.decl(decl)),
            _ => None,
        }
    }

    /// The symbol of the callable declaration `key` (`declaration.symbol`), in the resolution
    /// the graphs refer to.
    pub(super) fn cfa_symbol(&self, key: DeclKey) -> Option<CallableSymbol> {
        match key.body {
            None => match self.file_decl_symbol(key.decl) {
                Some(crate::source_provider::DeclSymbol::Callable(c)) => Some(c),
                _ => None,
            },
            Some(body) => match self.decl_symbols_of(body)?.get(key.decl.idx()).copied().flatten() {
                Some(super::LocalSymbol::Callable(c)) => Some(c),
                _ => None,
            },
        }
    }

    /// The resolved declaration `key` refers to (local declarations carry resolution results).
    pub(super) fn cfa_decl(&self, key: DeclKey) -> &ktrs_sema::hir::Decl {
        match key.body {
            None => self.file.decl(key.decl),
            Some(_) => match self.cfa_arena(key.body).and_then(|arena| arena.decls.get(key.decl.idx())) {
                Some(decl) => decl,
                None => hir_decl(self.file, key),
            },
        }
    }

    /// `FirBasedSymbol.evaluatedInPlace` of the declaration of a graph.
    pub(super) fn cfa_evaluated_in_place(&self, owner: GraphOwner) -> bool {
        let GraphOwner::Decl(key) = owner else { return true };
        match &self.cfa_decl(key).kind {
            DeclKind::AnonymousFunction(f) => f.resolved.as_ref().is_some_and(|r| r.invocation_kind.is_some()),
            DeclKind::AnonymousObject(_) | DeclKind::Constructor(_) => true,
            DeclKind::Function(_) | DeclKind::PropertyAccessor(_) | DeclKind::Class(_) => false,
            _ => true,
        }
    }

    /// `FirDeclaration.evaluatedInline` of the declaration of a graph.
    pub(super) fn cfa_evaluated_inline(&self, owner: GraphOwner) -> bool {
        let GraphOwner::Decl(key) = owner else { return true };
        match &self.cfa_decl(key).kind {
            DeclKind::AnonymousFunction(f) => f.resolved.as_ref().is_some_and(|r| r.inline_status == ktrs_sema::hir::InlineStatus::Inline),
            DeclKind::Constructor(_) => true,
            DeclKind::Function(_) | DeclKind::PropertyAccessor(_) | DeclKind::Class(_) | DeclKind::AnonymousObject(_) => false,
            _ => true,
        }
    }

    /// `FirProperty.hasBackingField` of a property declared in this file.
    pub(super) fn cfa_has_backing_field(&self, property: DeclKey, symbol: CallableSymbol) -> bool {
        let DeclKind::Property(p) = &self.cfa_decl(property).kind else { return false };
        let Some(status) = symbol.data().status.get() else { return false };
        let field = symbol.data().accessors.get().and_then(|a| a.backing_field);
        has_backing_field(p, status, |d| self.cfa_decl(DeclKey { body: property.body, decl: d }), |code| match (field, self.cfa_arena(Some(code.body))) {
            (Some(field), Some(arena)) => arena_refers_to(arena, field),
            _ => false,
        })
    }

    /// `reporter.reportOn(source, FACTORY, args)`.
    pub(super) fn cfa_diagnostic(&self, source: Source, name: &'static str, args: Vec<String>) -> Option<Diagnostic> {
        if source.node.is_none() {
            return None;
        }
        let f = crate::checkers::factory::factory(name);
        Some(Diagnostic { file: self.file.id, source, positioning: Positioning::Strategy(f.positioning), factory: f.name, args, severity: f.default_severity() })
    }

    fn cfa_unit(&self, owner: Option<DeclKey>, analysis: CfaAnalysis) -> CfaUnit {
        CfaUnit { owner, analysis, implicit_phase: self.cfa.implicit_phase }
    }

    // ------------------------------------------------------------------ resolution hooks

    /// A possible analysis root is entered.
    pub(crate) fn cfa_mark(&self) -> CfaMark {
        CfaMark { candidates: self.cfa.candidates.len(), replayed: self.cfa.replayed.len() }
    }

    /// A loop is entered.
    pub(crate) fn cfa_enter_loop(&mut self, loop_: ExprRef) {
        self.cfa.repeatables.push(Repeatable::Loop(loop_));
    }

    /// The body of an anonymous function is entered; returns whether it is a repeatable
    /// statement, for [`Self::cfa_exit_repeatable`].
    pub(crate) fn cfa_enter_anonymous_function(&mut self, function: DeclKey) -> bool {
        use crate::dfa::host::DfaHost;
        let revisitable = self.invocation_kind(function).is_some_and(|k| k.can_be_revisited());
        if revisitable {
            self.cfa.repeatables.push(Repeatable::Lambda(function));
        }
        revisitable
    }

    pub(crate) fn cfa_exit_repeatable(&mut self) {
        self.cfa.repeatables.pop();
    }

    /// A `do`-`while` loop is entered (`visitDoWhileLoop`).
    pub(crate) fn cfa_enter_do_while_loop(&mut self) {
        self.cfa.do_while_loops.push(DoWhileLoop::default());
    }

    /// The block of the innermost `do`-`while` loop is resolved; its condition follows.
    pub(crate) fn cfa_enter_do_while_condition(&mut self) {
        self.cfa.do_while_loops.last_mut().expect("do-while loop").in_condition = true;
    }

    pub(crate) fn cfa_exit_do_while_loop(&mut self) {
        self.cfa.do_while_loops.pop().expect("do-while loop");
    }

    /// A local variable was declared (`visitProperty`): it belongs to the innermost `do`-`while`
    /// loop being resolved.
    pub(crate) fn cfa_declare_local(&mut self, symbol: CallableSymbol) {
        if self.cfa.replaying {
            return;
        }
        let repeatables = &self.cfa.repeatables;
        if let Some(l) = self.cfa.do_while_loops.last_mut() {
            l.properties.push((symbol, repeatables.clone()));
        }
    }

    /// `visitQualifiedAccessExpression`: an access, inside the condition of a `do`-`while` loop,
    /// to a variable declared in that loop makes the variable conditionally initialized: it is
    /// analyzed like a variable without initializer.
    pub(crate) fn cfa_access_in_do_while_condition(&mut self, access: ExprId) {
        if self.cfa.replaying || !self.cfa.do_while_loops.iter().any(|l| l.in_condition) {
            return;
        }
        let Some(symbol) = self.resolved_callable(access) else { return };
        let Some(repeatables) = self
            .cfa
            .do_while_loops
            .iter()
            .filter(|l| l.in_condition)
            .find_map(|l| l.properties.iter().find(|(s, _)| *s == symbol).map(|(_, r)| r.clone()))
        else {
            return;
        };
        if self.cfa.candidates.contains(&symbol) {
            return;
        }
        self.cfa.candidates.push(symbol);
        for r in repeatables {
            self.cfa.declared_in_repeatable.push((r, symbol));
        }
    }

    /// A local variable without initializer and delegate was declared.
    pub(crate) fn cfa_declare_uninitialized_local(&mut self, symbol: CallableSymbol) {
        if self.cfa.replaying {
            return;
        }
        self.cfa.candidates.push(symbol);
        for i in 0..self.cfa.repeatables.len() {
            let r = self.cfa.repeatables[i];
            self.cfa.declared_in_repeatable.push((r, symbol));
        }
    }

    /// Takes the candidates declared since `mark`.
    fn cfa_take_candidates(&mut self, mark: CfaMark) -> Vec<CallableSymbol> {
        let taken = self.cfa.candidates.split_off(mark.candidates.min(self.cfa.candidates.len()));
        if self.cfa.candidates.is_empty() && taken.is_empty() {
            self.cfa.declared_in_repeatable.clear();
        }
        taken
    }

    /// The function entered at `mark` has a body that was published before: its graph was
    /// analyzed when the body was resolved. kotlinc does not analyze the graph again either,
    /// so the local variables of its default values (the only code resolved now) are never
    /// checked.
    pub(crate) fn cfa_discard(&mut self, mark: CfaMark) {
        self.cfa_take_candidates(mark);
    }

    fn cfa_record(&self, unit: CfaUnit, diagnostics: Vec<Diagnostic>) {
        if !diagnostics.is_empty() {
            self.phase.record_cfa_diagnostics(self.file.id, unit, diagnostics);
        }
    }

    /// The local variable analysis of a root: `graphs` with the candidates declared since `mark`.
    fn cfa_analyze_root(&mut self, cfg: &Cfg, owner: Option<DeclKey>, graphs: &[GraphId], mark: CfaMark) {
        let candidates = self.cfa_take_candidates(mark);
        if candidates.is_empty() {
            return;
        }
        let declared = std::mem::take(&mut self.cfa.declared_in_repeatable);
        let mut diagnostics = Vec::new();
        for &graph in graphs {
            diagnostics.extend(initialization::analyze_local_variables(self, cfg, graph, &candidates, &declared));
        }
        if !self.cfa.candidates.is_empty() {
            // Variables of an enclosing root are still to be analyzed.
            self.cfa.declared_in_repeatable = declared;
        }
        self.cfa_record(self.cfa_unit(owner, CfaAnalysis::LocalVariables), diagnostics);
    }

    /// The graph of a function (named or anonymous function, accessor, constructor) is complete.
    pub(crate) fn cfa_function_completed(&mut self, cfg: &Cfg, function: DeclKey, graph: Option<GraphId>, mark: CfaMark) {
        let Some(graph) = graph else { return };
        if self.cfa.replaying {
            return;
        }
        if let Some(d) = function_return::check(self, cfg, function, graph) {
            self.cfa_record(self.cfa_unit(Some(function), CfaAnalysis::FunctionReturn), vec![d]);
        }
        self.cfa_record(self.cfa_unit(Some(function), CfaAnalysis::Tailrec), tailrec::check(self, cfg, function, graph));
        // Roots: non-local functions and accessors (a constructor is part of its class graph).
        let is_root = function.body.is_none() && matches!(self.file.decl(function.decl).kind, DeclKind::Function(_) | DeclKind::PropertyAccessor(_));
        if is_root {
            self.cfa_analyze_root(cfg, Some(function), &[graph], mark);
        }
    }

    /// The initializer graph of a property is complete.
    pub(crate) fn cfa_property_completed(&mut self, cfg: &Cfg, property: DeclKey, graph: Option<GraphId>, mark: CfaMark) {
        let Some(graph) = graph else { return };
        // A root only without the graph of its class or file (IMPLICIT_TYPES phase).
        if property.body.is_none() && self.cfa.implicit_phase && !self.cfa.replaying {
            self.cfa_analyze_root(cfg, Some(property), &[graph], mark);
        }
    }

    /// The member and static graphs of a class are complete.
    pub(crate) fn cfa_class_completed(&mut self, cfg: &Cfg, class: DeclKey, symbol: ClassSymbol, result: &CfgExitClassResult, mark: CfaMark) {
        if !self.cfa.replaying {
            initialization::analyze_member_properties(self, cfg, Some(class), Some(symbol), result.member_graph);
            self.cfa_record(self.cfa_unit(Some(class), CfaAnalysis::EnumCompanion), enum_companion::check(self, cfg, class, symbol, result.member_graph));
            self.cfa_record(self.cfa_unit(Some(class), CfaAnalysis::EnumEntries), enum_entries::check(self, cfg, class, symbol, result.member_graph));
            if class.body.is_none() {
                let graphs: Vec<GraphId> = std::iter::once(result.member_graph).chain(result.static_graph).collect();
                self.cfa_analyze_root(cfg, Some(class), &graphs, mark);
            }
        }
        if class.body.is_none() {
            self.cfa.replayed.truncate(mark.replayed);
        }
    }

    /// The file graph (the initializers of the top-level properties) is complete.
    pub(crate) fn cfa_file_completed(&mut self, cfg: &Cfg, graph: Option<GraphId>) {
        if let Some(graph) = graph {
            initialization::analyze_member_properties(self, cfg, None, None, graph);
            self.cfa_analyze_root(cfg, None, &[graph], CfaMark { candidates: 0, replayed: 0 });
        }
        self.cfa.replayed.clear();
    }

    // ------------------------------------------------------------------ opaque initializers

    /// The class whose initialization graph the member being transformed belongs to, or the
    /// file (`Some(None)`); `None` elsewhere.
    fn cfa_initialization_owner(&self) -> Option<(InitializationOwner, Option<ClassSymbol>)> {
        // The innermost container is the member itself.
        let mut containers = self.context.containers.iter().rev();
        if !matches!(containers.next(), Some(Container::Callable { .. })) {
            return None;
        }
        match containers.next() {
            Some(Container::Class { symbol, decl, .. }) => Some((Some(*decl), Some(*symbol))),
            Some(Container::File) => Some((None, None)),
            _ => None,
        }
    }

    /// Whether `symbol` is a property initialized by `owner` (a member of the class, or a
    /// top-level property of this file).
    fn cfa_initialized_by(&self, symbol: CallableSymbol, owner: Option<ClassSymbol>) -> Option<DeclId> {
        if symbol.kind() != CallableKind::Property {
            return None;
        }
        let Origin::Source { file, decl, .. } = symbol.data().origin else { return None };
        (file == self.file.id && symbol.data().dispatch_class == owner.map(|c| c.class_id())).then_some(decl)
    }

    /// What an already published initializer or delegate of the non-local `property` does to the
    /// initialization of its owner, as far as a scan of its resolved arena can tell.
    fn cfa_scan_opaque(&self, property: DeclId, code: Code, owner_key: InitializationOwner, owner: Option<ClassSymbol>) -> OpaqueEffect {
        let Some(published) = self.phase.resolved(self.file.id, code.body) else { return OpaqueEffect::None };
        let arena = &published.arena;
        let members: &[DeclId] = match owner_key {
            Some(class) => match &self.file.decl(class.decl).kind {
                DeclKind::Class(c) | DeclKind::AnonymousObject(c) => &c.declarations,
                _ => return OpaqueEffect::None,
            },
            None => &self.file.declarations,
        };
        let position = |d: DeclId| members.iter().position(|m| *m == d);
        // The initializers of an enum class and of the objects of its entries are checked for
        // reads of entries that do not exist yet (`enum_entries`).
        let owner_is_enum = owner_key.is_some_and(|class| match &self.file.decl(class.decl).kind {
            DeclKind::Class(c) | DeclKind::AnonymousObject(c) => matches!(c.class_kind, ktrs_sema::hir::ClassKind::EnumClass | ktrs_sema::hir::ClassKind::EnumEntry),
            _ => false,
        });
        // ... and for accesses to the companion of the enum class (`enum_companion`).
        let enum_companion = if owner_is_enum {
            let enum_class = owner.and_then(|o| if self.r.class_kind(o) == Some(ktrs_sema::hir::ClassKind::EnumEntry) { enum_companion::enum_super_class(self, o) } else { Some(o) });
            enum_class.and_then(|e| self.companion_object_symbol(e))
        } else {
            None
        };
        let uses_companion = |e: &ktrs_sema::hir::Expr| {
            let Some(companion) = enum_companion else { return false };
            match &e.kind {
                ExprKind::ResolvedQualifier(q) => q.symbol == Some(companion) || q.accessed_object == Some(companion),
                ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } => match callee {
                    Reference::BoundThis(b) => b.bound == Some(ThisOwner::Class(companion)),
                    _ => resolved_callable(callee).is_some_and(|s| s.data().dispatch_class == Some(companion.class_id())),
                },
                _ => false,
            }
        };
        let mut own_position = None;
        let mut effect = OpaqueEffect::None;
        // A body that refers to its own property was resolved while the type of the property
        // was being computed (a recursion error). Resolving it again, with the type known,
        // would not rebuild the same graph: it stays opaque. (A property with an explicit type
        // can be published early only for its explicit backing field, whose references to the
        // property resolve the same way again.)
        let has_implicit_type = match &self.file.decl(property).kind {
            DeclKind::Property(p) => matches!(self.file.type_ref(p.return_type).kind, ktrs_sema::hir::TypeRefKind::Implicit),
            _ => true,
        };
        let refers_to_itself = has_implicit_type && arena.exprs.iter().any(|e| match &e.kind {
            ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } => {
                resolved_callable(callee).and_then(|s| self.cfa_initialized_by(s, owner)) == Some(property)
            }
            _ => false,
        });
        if refers_to_itself {
            return OpaqueEffect::None;
        }
        for e in &arena.exprs {
            // The initializer may not complete: the members after it may be unreachable.
            if e.ty.is_some_and(ktrs_sema::typesystem::type_utils::is_nothing) {
                effect = effect.max(OpaqueEffect::Reads);
            }
            if uses_companion(e) {
                effect = effect.max(OpaqueEffect::Reads);
            }
            match &e.kind {
                ExprKind::Assignment { lvalue, .. } => {
                    let mut target = *lvalue;
                    loop {
                        match &arena.expr(target).kind {
                            ExprKind::SmartCast { original, .. } => target = *original,
                            ExprKind::DesugaredAssignmentValueReference { expression } => target = *expression,
                            _ => break,
                        }
                    }
                    let assigned = access_facts(arena, target).and_then(|a| a.symbol);
                    if assigned.is_some_and(|s| self.cfa_initialized_by(s, owner).is_some()) {
                        return OpaqueEffect::Assigns;
                    }
                }
                ExprKind::QualifiedAccess { callee, .. } => {
                    if owner_is_enum && resolved_callable(callee).is_some_and(|s| s.kind() == CallableKind::EnumEntry) {
                        effect = effect.max(OpaqueEffect::Reads);
                        continue;
                    }
                    let Some(read) = resolved_callable(callee).and_then(|s| self.cfa_initialized_by(s, owner)) else { continue };
                    // A property declared before this one with an initializer or delegate is
                    // initialized here.
                    let initialized_at_declaration = matches!(&self.file.decl(read).kind, DeclKind::Property(p) if p.initializer.is_some() || p.delegate.is_some());
                    let own = *own_position.get_or_insert_with(|| position(property));
                    let before = matches!((position(read), own), (Some(r), Some(o)) if r < o);
                    if !(initialized_at_declaration && before) {
                        effect = effect.max(OpaqueEffect::Reads);
                    }
                }
                _ => {}
            }
        }
        effect
    }

    /// Whether the initializer `init` of the non-local `property`, already published by the
    /// IMPLICIT_TYPES phase, has to be resolved again for the initialization analysis of its
    /// owner (see the module documentation).
    pub(crate) fn cfa_initializer_needs_replay(&self, property: DeclRef, init: Code) -> bool {
        let DeclRef::File(property) = property else { return false };
        if self.cfa.implicit_phase || self.cfa.replaying {
            return false;
        }
        let Some((owner_key, owner)) = self.cfa_initialization_owner() else { return false };
        self.cfa_scan_opaque(property, init, owner_key, owner) != OpaqueEffect::None
    }

    /// Resolves the published body `code` again with `f`, to rebuild its graph nodes, and keeps
    /// the private result until the graph of its owner is analyzed. Returns the type and root of
    /// the published body, as `resolve_code` does.
    pub(crate) fn cfa_replay(&mut self, code: Code, f: impl FnOnce(&mut Self, ExprId) -> ExprId) -> (Option<TypeId>, ExprId) {
        let published = self.phase.resolved(self.file.id, code.body).expect("a replayed body is published").clone();
        let replaying = std::mem::replace(&mut self.cfa.replaying, true);
        let (root, resolved) = self.with_private_body(code, f);
        self.cfa.replaying = replaying;
        self.cfa.replayed.push(ResolvedBody { root, ..resolved });
        (published.arena.expr(published.root).ty, published.root)
    }

    /// The delegate `delegate` of the non-local `property` is already published: it is not
    /// resolved again, so an assignment of a member inside it makes the initialization of the
    /// owner unknown.
    pub(crate) fn cfa_opaque_delegate(&mut self, property: DeclRef, delegate: Code) {
        let DeclRef::File(property) = property else { return };
        if self.cfa.implicit_phase || self.cfa.replaying {
            return;
        }
        let Some((owner_key, owner)) = self.cfa_initialization_owner() else { return };
        if self.cfa_scan_opaque(property, delegate, owner_key, owner) == OpaqueEffect::Assigns && !self.cfa.unknown_initialization.contains(&owner_key) {
            self.cfa.unknown_initialization.push(owner_key);
        }
    }

    pub(crate) fn cfa_is_replaying(&self) -> bool {
        self.cfa.replaying
    }
}

/// What an opaque body does to the initialization of its owner.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum OpaqueEffect {
    None,
    /// It reads a property that may be uninitialized, or may not complete.
    Reads,
    /// It assigns a property of the owner.
    Assigns,
}

/// The nodes of `graph` and of its subgraphs that take part in the initialization of a class or
/// file: the subgraphs of class exit nodes (member functions of local classes) are left out
/// when `skip_class_exits`.
pub(super) fn initialization_nodes(cfg: &Cfg, graph: GraphId, skip_class_exits: bool) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = vec![graph];
    let mut seen = rustc_hash::FxHashSet::default();
    while let Some(g) = stack.pop() {
        if !seen.insert(g) {
            continue;
        }
        for &n in &cfg.graph(g).nodes {
            out.push(n);
            if skip_class_exits && matches!(cfg.kind(n), NodeKind::ClassExit { .. }) && cfg.graph(cfg.node(n).owner).exit_node == n {
                continue;
            }
            stack.extend(cfg.sub_graphs(n));
        }
    }
    out
}
