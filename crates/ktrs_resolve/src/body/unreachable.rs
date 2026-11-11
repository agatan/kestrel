//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! extra/UnreachableCodeChecker.kt from the Kotlin project (v2.3.21; Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! An extended ("extra") checker: kotlinc runs it only with `-Wextra`, the Analysis API (and
//! so detekt) always. Its results are therefore kept apart from the checker diagnostics:
//! `ktrs check` does not report them, the lint semantic view does (`FileSemantic`).
//!
//! The control-flow graphs are not kept after body resolution, so the checker runs when the
//! graph of a declaration of the file arena (function, property, class, file) is completed and
//! records the sources of its dead elements in the `BodyPhase` (`unreachable_code`). Elements
//! nested in another unreachable element (`collectInnerNodes`) are dropped by source range when
//! the diagnostics are rendered (`unreachable_code_diagnostics`), where the syntax tree is known.

use ktrs_sema::hir::{Desugaring, Source, SrcKind};

use super::transformer::BodyResolver;
use crate::dfa::cfg::{Cfg, GraphId, NodeKind};
use crate::dfa::host::DeclKey;

/// The FIR element of a node (`CFGNode.fir`), for the kinds that can be reported (not
/// `AlwaysReachableNodeMarker`s, except `MustBeReachableNodeMarker`s).
enum NodeFir {
    Expr(crate::dfa::host::ExprRef),
    Decl(DeclKey),
}

fn node_fir(kind: &NodeKind) -> Option<NodeFir> {
    use NodeKind::*;
    Some(match kind {
        LoopEnter { loop_ } | LoopBlockEnter { loop_ } => NodeFir::Expr(loop_.expr),
        TryExpressionEnter { try_expr } => NodeFir::Expr(*try_expr),
        AnonymousFunctionCapture { expr, .. }
        | AnonymousFunctionExpression { expr, .. }
        | AnonymousObjectExpressionExit { expr }
        | DelegateExpressionExit { expr }
        | TypeOperatorCall { expr }
        | ComparisonExpression { expr }
        | EqualityOperatorCall { expr }
        | Jump { expr, .. }
        | LiteralExpression { expr }
        | CheckNotNullCall { expr }
        | QualifiedAccess { expr }
        | ResolvedQualifier { expr }
        | CallableReference { expr }
        | GetClassCall { expr }
        | DelegatedConstructorCall { expr }
        | StringConcatenationCall { expr }
        | ThrowException { expr }
        | VariableAssignment { expr }
        | EnterSafeCall { expr }
        | ElvisRhsEnter { expr }
        | WhenSubjectExpressionExit { expr }
        | SmartCastExpressionExit { expr } => NodeFir::Expr(*expr),
        FunctionCallEnter { call } => NodeFir::Expr(*call),
        LocalFunctionDeclaration { function } => NodeFir::Decl(*function),
        EnterValueParameter { parameter } | ExitValueParameter { parameter } => NodeFir::Decl(*parameter),
        LocalClassExit { class } | AnonymousObjectEnter { class } => NodeFir::Decl(*class),
        VariableDeclarationEnter { property } | VariableDeclarationExit { property } => NodeFir::Decl(*property),
        _ => return None,
    })
}

/// `skipNode` by source: implicit returns of expression bodies, desugared `for` loops.
fn is_skipped_source(s: Source) -> bool {
    s.node.is_none() || matches!(s.kind, SrcKind::Desugared(Desugaring::ImplicitReturnFromExpressionBody | Desugaring::DesugaredForLoop))
}

impl BodyResolver {
    /// `UnreachableCodeChecker.analyze` on the completed graph of `owner` and its subgraphs, for
    /// declarations of the file arena (local declarations are subgraphs of those).
    pub(super) fn record_unreachable_code(&self, cfg: &Cfg, owner: Option<DeclKey>, graph: Option<GraphId>) {
        let Some(graph) = graph else { return };
        // A body resolved again for the initialization analysis was recorded the first time.
        if owner.is_some_and(|k| k.body.is_some()) || self.cfa_is_replaying() {
            return;
        }
        let mut dead = Vec::new();
        for n in cfg.all_nodes(graph) {
            let kind = cfg.kind(n);
            if !cfg.is_dead(n) || (kind.is_always_reachable() && !kind.must_be_reachable()) {
                continue;
            }
            let source = match node_fir(kind) {
                Some(NodeFir::Expr(e)) => self.expr_of(e).map(|e| e.source),
                Some(NodeFir::Decl(d)) => Some(crate::dfa::cfg::builder::hir_decl(self.file, d).source),
                None => None,
            };
            if let Some(s) = source.filter(|s| !is_skipped_source(*s)) {
                dead.push(s);
            }
        }
        if !dead.is_empty() {
            self.phase.record_unreachable_code(self.file.id, dead);
        }
    }
}
