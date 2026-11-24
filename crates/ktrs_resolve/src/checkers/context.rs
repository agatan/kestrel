//! `CheckerContext` and diagnostic reporting for checkers.
//!
//! Port of compiler/fir/checkers/checkers.api/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! context/CheckerContext.kt and the `reportOn` helpers of compiler/frontend.common/src/org/
//! jetbrains/kotlin/diagnostics/KtDiagnosticReportHelpers.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. The context is a plain struct with stacks that the collector
//! pushes and pops (upstream's `MutableCheckerContext`); suppression is applied to the collected
//! diagnostics of a file at the end (see [`super::suppression`]), which is equivalent to the
//! pending reporter committing diagnostics on their element.

use ktrs_sema::hir::{Body, BodyId, Decl, DeclId, Expr, ExprId, FileId, HirFile, Source, TypeRef, TypeRefId};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, SessionId};
use ktrs_sema::typesystem::TypeContext;
use ktrs_sema::types::TypeParamId;
use ktrs_syntax::SyntaxTree;

use crate::diagnostics::{Diagnostic, Positioning};
use crate::session::{LanguageVersionSettings, Resolver, SessionEnv};
use crate::source_provider::{DeclSymbol, FileSymbols};

use super::factory::{factory, DiagnosticSettings};
use super::positioning::Strategy;

/// A symbol of a declaration (`FirBasedSymbol`): source declarations of the file or local
/// declarations of a resolved body.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Sym {
    Class(ClassSymbol),
    Callable(CallableSymbol),
    TypeParameter(TypeParamId),
}

impl From<DeclSymbol> for Sym {
    fn from(s: DeclSymbol) -> Sym {
        match s {
            DeclSymbol::Class(c) => Sym::Class(c),
            DeclSymbol::Callable(c) => Sym::Callable(c),
            DeclSymbol::TypeParameter(t) => Sym::TypeParameter(t),
        }
    }
}

/// Access to the resolved bodies of the checked file (the BODY_RESOLVE results).
pub trait BodyResults: Sync {
    /// The resolved arena of `body` and its root after resolution; `None` when the body has
    /// not been resolved (header-only analysis).
    fn resolved(&self, body: BodyId) -> Option<(&Body, ExprId)>;
    /// The symbol body resolution created for a local declaration of `body`.
    fn local_symbol(&self, body: BodyId, decl: DeclId) -> Option<Sym>;
    /// The body resolution phase (inference components, scope sessions), if bodies were
    /// resolved.
    fn phase(&self) -> Option<&crate::body::BodyPhase>;
    /// A cone diagnostic of `body` (e.g. the `nonFatalDiagnostics` of a resolved access).
    fn cone(&self, body: BodyId, id: ktrs_sema::hir::ConeDiagnosticId) -> Option<&crate::body::cone::ConeDiagnostic>;
    /// What the initialization graph of a class of the file, or of the file's top-level
    /// properties (`None`), says about its properties; `None` when it was not analyzed.
    fn property_initialization(&self, _owner: crate::body::cfa::InitializationOwner) -> Option<crate::body::cfa::PropertyInitialization> {
        None
    }
    /// The resolved copy of the annotation call of the file arena whose argument arena is
    /// `body` (`ResolvedBody::annotation_call`).
    fn annotation_call(&self, _body: BodyId) -> Option<ExprId> {
        None
    }
}

/// No resolved bodies: only declarations and header type refs are checked.
pub struct NoBodies;

impl BodyResults for NoBodies {
    fn resolved(&self, _body: BodyId) -> Option<(&Body, ExprId)> {
        None
    }
    fn local_symbol(&self, _body: BodyId, _decl: DeclId) -> Option<Sym> {
        None
    }
    fn phase(&self) -> Option<&crate::body::BodyPhase> {
        None
    }
    fn cone(&self, _body: BodyId, _id: ktrs_sema::hir::ConeDiagnosticId) -> Option<&crate::body::cone::ConeDiagnostic> {
        None
    }
}

/// The resolved bodies of a file in the BODY_RESOLVE store.
pub struct PhaseBodies<'a> {
    pub phase: &'a crate::body::BodyPhase,
    pub file: FileId,
}

impl BodyResults for PhaseBodies<'_> {
    fn resolved(&self, body: BodyId) -> Option<(&Body, ExprId)> {
        self.phase.resolved(self.file, body).map(|b| (&b.arena, b.root))
    }
    fn local_symbol(&self, body: BodyId, decl: DeclId) -> Option<Sym> {
        let b = self.phase.resolved(self.file, body)?;
        b.decl_symbols.get(decl.idx()).copied().flatten().map(|s| match s {
            crate::body::LocalSymbol::Callable(c) => Sym::Callable(c),
            crate::body::LocalSymbol::Class(c) => Sym::Class(c),
            crate::body::LocalSymbol::TypeParameter(t) => Sym::TypeParameter(t),
        })
    }
    fn phase(&self) -> Option<&crate::body::BodyPhase> {
        Some(self.phase)
    }
    fn cone(&self, body: BodyId, id: ktrs_sema::hir::ConeDiagnosticId) -> Option<&crate::body::cone::ConeDiagnostic> {
        self.phase.resolved(self.file, body).map(|b| b.cone(id))
    }
    fn property_initialization(&self, owner: crate::body::cfa::InitializationOwner) -> Option<crate::body::cfa::PropertyInitialization> {
        self.phase.property_initialization(self.file, owner)
    }
    fn annotation_call(&self, body: BodyId) -> Option<ExprId> {
        self.phase.resolved(self.file, body)?.annotation_call
    }
}

/// The arena a node lives in: the file arena (non-local declarations, header type refs and
/// annotations) or a resolved body arena.
#[derive(Clone, Copy)]
pub enum Arena<'a> {
    File(&'a HirFile),
    Body(BodyId, &'a Body),
}

impl<'a> Arena<'a> {
    pub fn decl(self, id: DeclId) -> &'a Decl {
        match self {
            Arena::File(f) => f.decl(id),
            Arena::Body(_, b) => b.decl(id),
        }
    }
    pub fn expr(self, id: ExprId) -> &'a Expr {
        match self {
            Arena::File(f) => f.expr(id),
            Arena::Body(_, b) => b.expr(id),
        }
    }
    pub fn type_ref(self, id: TypeRefId) -> &'a TypeRef {
        match self {
            Arena::File(f) => f.type_ref(id),
            Arena::Body(_, b) => b.type_ref(id),
        }
    }
    pub fn expr_annotations(self, id: ExprId) -> &'a [ExprId] {
        match self {
            Arena::File(f) => f.expr_annotations(id),
            Arena::Body(_, b) => b.expr_annotations(id),
        }
    }
    pub fn body_id(self) -> Option<BodyId> {
        match self {
            Arena::File(_) => None,
            Arena::Body(id, _) => Some(id),
        }
    }
    pub fn is_file(self) -> bool {
        matches!(self, Arena::File(_))
    }
}

/// A declaration being checked (`FirDeclaration` + its symbol).
#[derive(Clone, Copy)]
pub struct DeclNode<'a> {
    pub arena: Arena<'a>,
    pub id: DeclId,
    pub decl: &'a Decl,
    pub symbol: Option<Sym>,
}

impl DeclNode<'_> {
    pub fn callable(&self) -> Option<CallableSymbol> {
        match self.symbol {
            Some(Sym::Callable(c)) => Some(c),
            _ => None,
        }
    }
    pub fn class(&self) -> Option<ClassSymbol> {
        match self.symbol {
            Some(Sym::Class(c)) => Some(c),
            _ => None,
        }
    }
}

/// An expression being checked (`FirExpression` / `FirStatement`): a node of a resolved body
/// arena, or an annotation call of a non-local declaration (file arena).
#[derive(Clone, Copy)]
pub struct ExprNode<'a> {
    pub arena: Arena<'a>,
    pub id: ExprId,
    pub expr: &'a Expr,
}

impl<'a> ExprNode<'a> {
    pub fn new(arena: Arena<'a>, id: ExprId) -> ExprNode<'a> {
        ExprNode { arena, id, expr: arena.expr(id) }
    }
    /// Another node of the same arena.
    pub fn at(&self, id: ExprId) -> ExprNode<'a> {
        ExprNode::new(self.arena, id)
    }
    /// `resolvedType` (`coneTypeOrNull`).
    pub fn ty(&self) -> Option<ktrs_sema::types::TypeId> {
        self.expr.ty
    }
}

/// A type reference being checked (`FirResolvedTypeRef`) with its resolved type.
#[derive(Clone, Copy)]
pub struct TypeRefNode<'a> {
    pub arena: Arena<'a>,
    pub id: TypeRefId,
    pub type_ref: &'a TypeRef,
    /// `coneType`; `None` when the type could not be determined (implicit or unresolved).
    pub ty: Option<ktrs_sema::types::TypeId>,
    /// The type ref is nested in another one (a type argument or a function type part).
    pub nested: bool,
    /// The type ref is a type argument written on an expression (a call, a qualifier): its
    /// container is a `FirTypeProjectionWithVariance`.
    pub expression_type_argument: bool,
}

/// An element of `containingDeclarations`.
#[derive(Clone, Copy)]
pub struct Containing<'a> {
    pub arena: Arena<'a>,
    pub id: DeclId,
    pub decl: &'a Decl,
    pub symbol: Option<Sym>,
}

/// `CheckerContext`.
pub struct CheckerContext<'a> {
    pub r: &'a Resolver,
    pub session: SessionId,
    pub file: &'a HirFile,
    pub file_idx: u32,
    pub file_symbols: &'a FileSymbols,
    pub tree: &'a SyntaxTree,
    pub bodies: &'a dyn BodyResults,
    pub settings: &'a DiagnosticSettings,
    /// `containingDeclarations` (outermost first).
    pub containing_declarations: Vec<Containing<'a>>,
    /// `callsOrAssignments`: enclosing qualified accesses, calls, annotation calls, delegated
    /// constructor calls and assignments (outermost first), each with the arena it lives in
    /// (`None`: the file arena): the arguments of an annotation of a non-local declaration are
    /// in another arena than the annotation call.
    pub calls_or_assignments: Vec<(Option<BodyId>, ExprId)>,
    /// `containingElements` restricted to the expressions enclosing the current one in its
    /// arena (outermost first; the current expression is last while it is checked).
    pub containing_exprs: Vec<ExprId>,
    /// `isContractBody`.
    pub is_contract_body: bool,
    /// Enclosing inline function (`inlinableParameterContext` is non-null), if any.
    pub inline_function: Option<CallableSymbol>,
    /// `inlineFunctionBodyContext` is null inside [`Self::inline_function`]
    /// (`suppressInlineFunctionBodyContext`: the default value of a `noinline` parameter).
    pub inline_body_suppressed: bool,
    /// Experimentalities of the callables the file references (opt-in checker).
    pub opt_in: crate::checkers::expression::opt_in::Memo,
    /// RestrictsSuspension receiver types, shared by accesses of this file.
    pub restricted_suspension: crate::checkers::expression::restricted_suspension::Memo,
}

impl<'a> CheckerContext<'a> {
    pub fn file_id(&self) -> FileId {
        self.file.id
    }

    pub fn env(&self) -> SessionEnv<'a> {
        self.r.env(self.session)
    }

    /// Type context of the use-site session.
    pub fn with_types<T>(&self, f: impl FnOnce(TypeContext<'_>) -> T) -> T {
        let env = self.env();
        f(TypeContext::new(&env))
    }

    pub fn language(&self) -> &'a LanguageVersionSettings {
        self.r.language(self.session)
    }

    /// The symbol of a declaration of the file arena.
    pub fn file_symbol(&self, decl: DeclId) -> Option<Sym> {
        self.file_symbols.get(decl).map(Sym::from)
    }

    /// The symbol of a declaration of `arena`.
    pub fn symbol_of(&self, arena: Arena<'_>, decl: DeclId) -> Option<Sym> {
        match arena {
            Arena::File(_) => self.file_symbol(decl),
            Arena::Body(b, _) => self.bodies.local_symbol(b, decl),
        }
    }

    /// `findClosest<FirClassSymbol>()`.
    pub fn containing_class(&self) -> Option<Containing<'a>> {
        self.containing_declarations.iter().rev().find(|c| matches!(c.symbol, Some(Sym::Class(_)))).copied()
    }
}

/// Collects the diagnostics of one file (`DiagnosticReporter`).
pub struct Reporter<'s> {
    pub file: FileId,
    pub settings: &'s DiagnosticSettings,
    pub diagnostics: Vec<Diagnostic>,
}

impl<'s> Reporter<'s> {
    pub fn new(file: FileId, settings: &'s DiagnosticSettings) -> Reporter<'s> {
        Reporter { file, settings, diagnostics: Vec::new() }
    }

    /// `reporter.reportOn(source, FACTORY, args...)` with the factory's positioning strategy.
    pub fn report(&mut self, source: Source, name: &'static str, args: Vec<String>) {
        let f = factory(name);
        self.report_positioned(source, name, args, f.positioning);
    }

    /// `reportOn(source, FACTORY.chooseFactory(context), args...)` for a
    /// `KtDiagnosticFactoryForDeprecation` named `base`.
    pub fn report_deprecation(&mut self, source: Source, base: &str, args: Vec<String>, language: &LanguageVersionSettings) {
        let f = super::factory::choose_deprecation_factory(base, language);
        self.report_positioned(source, f.name, args, f.positioning);
    }

    /// `reportOn(source, FACTORY, args..., positioningStrategy)`.
    pub fn report_positioned(&mut self, source: Source, name: &'static str, args: Vec<String>, strategy: Strategy) {
        if source.node.is_none() {
            // `reportOn(null, ...)` / sources without PSI are not reported.
            return;
        }
        let f = factory(name);
        debug_assert!(args.len() <= f.arity as usize, "{name} takes {} arguments, got {}", f.arity, args.len());
        // Severity settings (`-Xwarning-level`, `-nowarn`, `-Werror`) apply in `finish_file`,
        // so the checker output itself does not depend on them.
        self.diagnostics.push(Diagnostic { file: self.file, source, positioning: Positioning::Strategy(strategy), factory: f.name, args, severity: f.default_severity() });
    }
}
