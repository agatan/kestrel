//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/
//! {checkers/expression/FirReturnSyntaxAndLabelChecker,
//! checkers/expression/FirBreakOrContinueJumpsAcrossFunctionBoundaryChecker,
//! checkers/declaration/FirImplicitNothingReturnTypeChecker,
//! collectors/components/ErrorNodeDiagnosticCollectorComponent}.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust over bound HIR targets.

use ktrs_sema::hir::{DeclKind, DeclRef, Desugaring, SrcKind, DiagnosticKind, ExprKind, InlineStatus, LoopTarget, Modifiers, ReturnTarget, TypeRefKind};
use ktrs_sema::typesystem::type_utils::is_nothing;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, DeclNode, ExprNode, Reporter};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::features::{supports, Feature};
use ktrs_sema::typesystem::LanguageVersion;

pub fn loop_jump_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (ExprKind::Break { target } | ExprKind::Continue { target }) = &e.expr.kind else { return };
    match *target {
        LoopTarget::Error(kind) => {
            let factory = match kind {
                DiagnosticKind::JumpOutsideLoop => "BREAK_OR_CONTINUE_OUTSIDE_A_LOOP",
                DiagnosticKind::NotLoopLabel => "NOT_A_LOOP_LABEL",
                DiagnosticKind::UnresolvedLabel => "UNRESOLVED_LABEL",
                _ => return,
            };
            reporter.report(e.expr.source, factory, vec![]);
        }
        LoopTarget::Loop(target) => {
            let source = e.at(target).expr.source;
            if source.node.is_none() { return; }
            let start = ctx.tree.start(NodeId(source.node.0));
            // Only declarations entered after the target loop's block form the path to the
            // jump. Containing declarations outside that loop are transparent.
            for d in ctx.containing_declarations.iter().rev() {
                if d.arena.body_id() != e.arena.body_id() || d.decl.source.node.is_none() { continue; }
                if ctx.tree.start(NodeId(d.decl.source.node.0)) <= start { continue; }
                match &d.decl.kind {
                    DeclKind::AnonymousFunction(f) if f.resolved.as_ref().is_some_and(|r| r.inline_status == InlineStatus::Inline) => {}
                    DeclKind::AnonymousFunction(_) | DeclKind::Function(_) | DeclKind::Constructor(_) | DeclKind::PropertyAccessor(_) | DeclKind::Class(_) | DeclKind::AnonymousObject(_) => {
                        reporter.report(e.expr.source, "BREAK_OR_CONTINUE_JUMPS_ACROSS_FUNCTION_BOUNDARY", vec![]);
                        return;
                    }
                    _ => {}
                }
            }
        }
    }
}

pub fn return_syntax_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Return { target, .. } = e.expr.kind else { return };
    if !e.expr.source.is_real() { return; }
    let target = match target {
        ReturnTarget::Error(kind) => {
            let factory = match kind {
                DiagnosticKind::ReturnNotAllowed if ctx.containing_declarations.iter().any(|d| matches!(d.decl.kind,
                    DeclKind::AnonymousFunction(_) | DeclKind::Function(_) | DeclKind::Constructor(_) | DeclKind::PropertyAccessor(_) | DeclKind::Class(_) | DeclKind::AnonymousObject(_) | DeclKind::Property(_) | DeclKind::ValueParameter(_))) => "RETURN_NOT_ALLOWED",
                DiagnosticKind::NotAFunctionLabel => "NOT_A_FUNCTION_LABEL",
                DiagnosticKind::UnresolvedLabel => "UNRESOLVED_LABEL",
                _ => return,
            };
            reporter.report(e.expr.source, factory, vec![]);
            return;
        }
        ReturnTarget::Function(d) | ReturnTarget::AnonymousFunction(d) => d,
    };
    let mut edge_case = false;
    for d in ctx.containing_declarations.iter().rev() {
        let is_target = match target {
            DeclRef::File(id) => d.arena.is_file() && d.id == id,
            DeclRef::Local(id) => !d.arena.is_file() && d.arena.body_id() == e.arena.body_id() && d.id == id,
        };
        if is_target {
            let (expression_body, explicit) = match &d.decl.kind {
                DeclKind::Function(f) => (f.has_expression_body, !matches!(d.arena.type_ref(f.return_type).kind, TypeRefKind::Implicit)),
                DeclKind::AnonymousFunction(f) => (f.has_expression_body, !matches!(d.arena.type_ref(f.return_type).kind, TypeRefKind::Implicit)),
                DeclKind::PropertyAccessor(f) => (f.has_expression_body, !matches!(d.arena.type_ref(f.return_type).kind, TypeRefKind::Implicit)),
                _ => (false, true),
            };
            if expression_body {
                let allow_explicit = supports(ctx.language(), Feature { name: "AllowReturnInExpressionBodyWithExplicitType", since: Some(LanguageVersion::KOTLIN_2_3) });
                let forbid_edge_cases = supports(ctx.language(), Feature { name: "ForbidReturnInExpressionBodyWithoutExplicitTypeEdgeCases", since: Some(LanguageVersion::KOTLIN_2_5) });
                if (allow_explicit || edge_case) && explicit {
                    if allow_explicit && ctx.containing_exprs.iter().any(|&id| {
                        let parent = e.at(id);
                        parent.expr.source.kind == SrcKind::Desugared(Desugaring::ImplicitReturnFromExpressionBody)
                            && matches!(parent.expr.kind, ExprKind::Return { result, .. } if result == e.id)
                    }) {
                        reporter.report(e.expr.source, "REDUNDANT_RETURN", vec![]);
                    }
                    return;
                }
                let factory = if allow_explicit {
                    if edge_case && !forbid_edge_cases { "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY_WARNING" } else { "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY_AND_IMPLICIT_TYPE" }
                } else if edge_case { return; } else { "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY" };
                reporter.report(e.expr.source, factory, vec![]);
            }
            return;
        }
        let forbidden = match &d.decl.kind {
            DeclKind::AnonymousFunction(f) if f.resolved.as_ref().is_some_and(|r| r.inline_status == InlineStatus::Inline) => {
                edge_case = true;
                false
            }
            DeclKind::Property(p) if p.is_local => {
                edge_case = true;
                false
            }
            DeclKind::AnonymousFunction(_) | DeclKind::Function(_) | DeclKind::Constructor(_) | DeclKind::PropertyAccessor(_) | DeclKind::Class(_) | DeclKind::AnonymousObject(_) | DeclKind::Property(_) | DeclKind::ValueParameter(_) => true,
            _ => false,
        };
        if forbidden {
            reporter.report(e.expr.source, "RETURN_NOT_ALLOWED", vec![]);
            return;
        }
    }
}

pub fn implicit_nothing_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (type_ref, implicit_factory, abbreviated_factory) = match &d.decl.kind {
        DeclKind::Function(f) => (f.return_type, "IMPLICIT_NOTHING_RETURN_TYPE", "ABBREVIATED_NOTHING_RETURN_TYPE"),
        DeclKind::Property(p) if !p.is_local => (p.return_type, "IMPLICIT_NOTHING_PROPERTY_TYPE", "ABBREVIATED_NOTHING_PROPERTY_TYPE"),
        _ => return,
    };
    if d.decl.modifiers.has(Modifiers::OVERRIDE) { return; }
    let Some(ty) = d.callable().and_then(|c| c.data().return_type.get().copied()) else { return };
    if !is_nothing(fully_expanded(ctx, ty)) { return; }
    let explicit = !matches!(d.arena.type_ref(type_ref).kind, TypeRefKind::Implicit);
    if !explicit {
        reporter.report(d.decl.source, implicit_factory, vec![]);
    } else if ty.attrs().abbreviation.is_some() {
        reporter.report(d.decl.source, abbreviated_factory, vec![]);
    }
}
