//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirTypeConstraintsChecker.kt, with `fillDanglingConstraintsTo` of
//! compiler/fir/raw-fir/psi2fir/src/org/jetbrains/kotlin/fir/builder/PsiRawFirBuilder.kt, from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; the dangling constraints are
//! read from the syntax tree instead of a raw FIR attribute.

use ktrs_sema::hir::{DeclKind, DiagnosticKind, ExprKind, Source, Src};
use ktrs_syntax::{NodeId, SyntaxKind as K};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::symbol_renderer::declaration_name;

/// `FirTypeConstraintsChecker`: `where X : T` on a name `X` that is not a type parameter of the
/// declaration (`getDanglingTypeConstraintsOrEmpty`: classes, named and anonymous functions and
/// properties).
pub fn type_constraints_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if !matches!(d.decl.kind, DeclKind::Class(_) | DeclKind::Function(_) | DeclKind::AnonymousFunction(_) | DeclKind::Property(_)) {
        return;
    }
    let (Some(symbol), source) = (d.symbol, d.decl.source) else { return };
    if !source.is_real() || source.node.is_none() {
        return;
    }
    let t = ctx.tree;
    let node = NodeId(source.node.0);
    let Some(constraints) = t.first_child_of_kind(node, K::TYPE_CONSTRAINT_LIST) else { return };
    let declared: Vec<&str> = t
        .first_child_of_kind(node, K::TYPE_PARAMETER_LIST)
        .into_iter()
        .flat_map(|list| t.children(list).filter(|p| t.kind(*p) == K::TYPE_PARAMETER).collect::<Vec<_>>())
        .filter_map(|p| t.children(p).find(|c| t.kind(*c) == K::IDENTIFIER).map(|c| unquote(t.node_text(c))))
        .collect();
    for constraint in t.children(constraints).filter(|c| t.kind(*c) == K::TYPE_CONSTRAINT) {
        let Some(subject) = t.first_child_of_kind(constraint, K::REFERENCE_EXPRESSION) else { continue };
        let name = unquote(t.node_text(subject));
        if !declared.contains(&name) {
            reporter.report(Source::real(Src(subject.0)), "NAME_IN_CONSTRAINT_IS_NOT_A_TYPE_PARAMETER", vec![name.to_string(), declaration_name(symbol)]);
        }
    }
}

/// `nameAsName`: an identifier without its backticks.
fn unquote(name: &str) -> &str {
    name.strip_prefix('`').and_then(|n| n.strip_suffix('`')).unwrap_or(name)
}

/// `ErrorNodeDiagnosticCollectorComponent` on the error annotation calls the raw builder makes of
/// the annotations of a `where` constraint (`DiagnosticKind.AnnotationInWhereClause`).
pub fn annotation_in_where_clause_checker(_ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::TypeParameter(p) = &d.decl.kind else { return };
    for &a in &p.constraint_annotations {
        let call = d.arena.expr(a);
        if matches!(&call.kind, ExprKind::AnnotationCall { error: Some(e), .. } if e.kind == DiagnosticKind::AnnotationInWhereClause) {
            reporter.report(call.source, "ANNOTATION_IN_WHERE_CLAUSE_ERROR", vec![]);
        }
    }
}
