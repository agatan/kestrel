//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirConstPropertyChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust. The initializer is evaluated by the CONSTANT_EVALUATION phase evaluator
//! (`phases::annotations::const_value`); its failure kinds (division by zero, non-const vals,
//! control flow) are not distinguished: all report `CONST_VAL_WITH_NON_CONST_INITIALIZER`.

use ktrs_sema::hir::{ClassKind, DeclKind, Modifiers, Source, Src};
use ktrs_sema::standard::standard_class_ids;
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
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
        reporter.report(d.decl.source, "CONST_VAL_WITHOUT_INITIALIZER", vec![]);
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
    // A resolution error in the initializer is reported elsewhere (`ResolutionError`).
    if root.ty().is_none_or(|t| ktrs_sema::typesystem::type_utils::has_error(t)) {
        return;
    }
    if d.arena.is_file() && crate::phases::annotations::const_value(ctx.r, symbol).is_none() {
        reporter.report(root.expr.source, "CONST_VAL_WITH_NON_CONST_INITIALIZER", vec![]);
    }
}

/// `canBeUsedForConstVal`: non-null primitives, unsigned types and `String`.
fn can_be_used_for_const_val(t: ktrs_sema::types::TypeId) -> bool {
    if t.is_marked_nullable() || t.is_flexible() {
        return false;
    }
    let ids = standard_class_ids();
    t.class_id().is_some_and(|c| ids.is_primitive_type(c) || ids.is_unsigned_type(c) || c == ids.string)
}
