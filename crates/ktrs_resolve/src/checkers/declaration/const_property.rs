//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirConstPropertyChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust. The resolved initializer is evaluated by the checkers' port of
//! `FirExpressionEvaluator` (`checkers::evaluator`); kotlinc before 2.5 reports on the
//! initializer, later versions on the element the evaluator names.

use ktrs_sema::hir::{ClassKind, DeclKind, Modifiers, Source, Src};
use ktrs_sema::standard::standard_class_ids;
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::evaluator::{evaluate_expression, Evaluation, Failure};
use crate::checkers::expression::type_mismatch::code_root;
use crate::checkers::helpers::fully_expanded;
use crate::checkers::renderers::TypeRenderer;

/// `FirConstPropertyChecker`.
pub fn const_property_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    if !d.decl.modifiers.has(Modifiers::CONST) {
        return;
    }
    if p.is_var {
        if let Some(m) = (!d.decl.source.node.is_none())
            .then(|| ctx.tree.first_child_of_kind(NodeId(d.decl.source.node.0), SyntaxKind::MODIFIER_LIST))
            .flatten()
            .and_then(|l| ctx.tree.first_child_of_kind(l, SyntaxKind::CONST_KEYWORD))
        {
            reporter.report(Source::real(Src(m.0)), "WRONG_MODIFIER_TARGET", vec!["const".into(), "vars".into()]);
        }
    }
    // `isDeclaredInTheProperScope`.
    let proper = match ctx.containing_declarations.last() {
        None => true,
        Some(c) => match &c.decl.kind {
            DeclKind::Class(k) => k.class_kind == ClassKind::Object || c.decl.modifiers.has(Modifiers::COMPANION),
            _ => false,
        },
    };
    if !proper {
        reporter.report(d.decl.source, "CONST_VAL_NOT_TOP_LEVEL_OR_OBJECT", vec![]);
        return;
    }
    if let Some(g) = p.getter {
        let gs = d.arena.decl(g).source;
        if gs.is_real() {
            reporter.report(gs, "CONST_VAL_WITH_GETTER", vec![]);
            return;
        }
    }
    if let Some(del) = p.delegate {
        if let Some(e) = code_root(ctx, d.arena, del) {
            reporter.report(e.expr.source, "CONST_VAL_WITH_DELEGATE", vec![]);
        }
        return;
    }
    let Some(init) = p.initializer else {
        // `hasExplicitBackingField`: a backing field that is not the default one.
        let has_explicit_backing_field = p.backing_field.is_some_and(|f| matches!(d.arena.decl(f).kind, DeclKind::BackingField { is_default: false, .. }));
        let factory = if has_explicit_backing_field { "CONST_VAL_WITH_EBF" } else { "CONST_VAL_WITHOUT_INITIALIZER" };
        reporter.report(d.decl.source, factory, vec![]);
        return;
    };
    let Some(symbol) = d.callable() else { return };
    let Some(ty) = symbol.data().return_type.get().copied() else { return };
    let expanded = fully_expanded(ctx, ty);
    if !expanded.is_error() && !can_be_used_for_const_val(expanded) {
        reporter.report(d.decl.source, "TYPE_CANT_BE_USED_FOR_CONST_VAL", vec![TypeRenderer::new(&[ty]).render(ty)]);
        return;
    }
    let Some(root) = code_root(ctx, d.arena, init) else { return };
    if !d.arena.is_file() {
        return;
    }
    let Some(Evaluation::NotEvaluated(failure, inner)) = evaluate_expression(ctx, root) else { return };
    // kotlinc before 2.5 reports on the initializer.
    let source = if ctx.settings.compiler_before(2, 5) { root.expr.source } else { inner };
    let factory = match failure {
        Failure::ResolutionError => return,
        Failure::DivisionByZero => {
            reporter.report(source, "DIVISION_BY_ZERO", vec![]);
            "CONST_VAL_WITH_NON_CONST_INITIALIZER"
        }
        Failure::TrimMarginBlankPrefix => {
            reporter.report(source, "TRIM_MARGIN_BLANK_PREFIX", vec![]);
            "CONST_VAL_WITH_NON_CONST_INITIALIZER"
        }
        Failure::NotConstValInConstExpression => "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION",
        Failure::ControlFlowNotSupported => "CONST_VAL_WITH_CONTROL_FLOW_IN_INITIALIZER",
        _ => "CONST_VAL_WITH_NON_CONST_INITIALIZER",
    };
    reporter.report(source, factory, vec![]);
}

/// `canBeUsedForConstVal`: non-null primitives, unsigned types and `String`.
fn can_be_used_for_const_val(t: ktrs_sema::types::TypeId) -> bool {
    // `with(lowerBoundIfFlexible())`: a Java field of type `String!` is a `String`.
    let t = t.lower_bound_if_flexible();
    if t.is_marked_nullable() {
        return false;
    }
    let ids = standard_class_ids();
    t.class_id().is_some_and(|c| ids.is_primitive_type(c) || ids.is_unsigned_type(c) || c == ids.string)
}
