//! Port of FirFunctionParameterChecker from compiler/fir/checkers/checkers.common/src/org/
//! jetbrains/kotlin/fir/analysis/checkers/declaration of the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License
//! 2.0). Modified: translated to Rust; resolved signatures provide vararg element types.
use ktrs_sema::hir::{DeclKind, DiagnosticKind, TypeRefKind};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::status_flags as sf;
use ktrs_syntax::{NodeId, SyntaxKind as K};
use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::helpers::{class_symbol, fully_expanded};
use crate::checkers::renderers::TypeRenderer;

pub fn function_parameter_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (parameters, anonymous, primary) = match &d.decl.kind {
        DeclKind::Function(f) => (f.value_parameters.as_slice(), false, false),
        DeclKind::Constructor(c) => (c.value_parameters.as_slice(), false, c.is_primary),
        DeclKind::AnonymousFunction(f) => (f.value_parameters.as_slice(), true, false),
        DeclKind::PropertyAccessor(a) => (a.value_parameters.as_slice(), false, false),
        _ => return,
    };
    let vararg_count = parameters.iter().filter(|&&p| matches!(&d.arena.decl(p).kind, DeclKind::ValueParameter(p) if p.is_vararg)).count();
    let signature = d.callable().and_then(|c| c.data().signature.get());
    for (index, &id) in parameters.iter().enumerate() {
        let decl = d.arena.decl(id);
        let DeclKind::ValueParameter(p) = &decl.kind else { continue };
        if !decl.source.is_real() { continue; }
        if p.is_vararg {
            if vararg_count > 1 { reporter.report(decl.source, "MULTIPLE_VARARG_PARAMETERS", vec![]); }
            let ty = signature.and_then(|s| s.value_parameters.get(index)).and_then(|p| p.vararg_element);
            if let Some(ty) = ty {
                let ty = fully_expanded(ctx, ty);
                let ids = standard_class_ids();
                let nothing = ty.lower_bound_if_flexible().class_id() == Some(ids.nothing);
                let inline = class_symbol(ctx, ty).is_some_and(|c| ctx.r.class_status(c).has(sf::VALUE_CLASS));
                let unsigned = ty.class_id().is_some_and(|c| ids.is_unsigned_type(c));
                if nothing || inline && !unsigned {
                    reporter.report(decl.source, "FORBIDDEN_VARARG_PARAMETER_TYPE", vec![TypeRenderer::new(&[ty]).render(ty)]);
                }
            }
        }
        let type_ref = d.arena.type_ref(p.type_ref);
        if !anonymous && matches!(&type_ref.kind, TypeRefKind::Error { diagnostic, .. } if diagnostic.kind == DiagnosticKind::ValueParameterWithNoTypeAnnotation) {
            reporter.report(decl.source, "VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE", vec![]);
        }
        if !primary && !decl.source.node.is_none() {
            let node = NodeId(decl.source.node.0);
            if let Some(keyword) = ctx.tree.children(node).find(|&n| matches!(ctx.tree.kind(n), K::VAL_KEYWORD | K::VAR_KEYWORD)) {
                let text = if ctx.tree.kind(keyword) == K::VAR_KEYWORD { "var" } else { "val" };
                reporter.report(decl.source, if matches!(d.decl.kind, DeclKind::Constructor(_)) { "VAL_OR_VAR_ON_SECONDARY_CONSTRUCTOR_PARAMETER" } else { "VAL_OR_VAR_ON_FUN_PARAMETER" }, vec![text.into()]);
            }
        }
    }
}

/// The collector visits parameter defaults with the parameter on its declaration stack.
/// This is the same walk that FirFunctionParameterChecker performs explicitly upstream.
pub fn uninitialized_parameter_checker(ctx: &CheckerContext<'_>, e: &crate::checkers::context::ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(referred) = crate::checkers::helpers::resolved_callable(e) else { return };
    for pair in ctx.containing_declarations.windows(2) {
        let owner = pair[0];
        let parameter = pair[1];
        let DeclKind::ValueParameter(p) = &parameter.decl.kind else { continue };
        let Some(default) = p.default_value.and_then(|code| crate::checkers::expression::type_mismatch::code_root(ctx, parameter.arena, code)) else { continue };
        // Type/parameter annotations are also visited with the parameter on the stack;
        // upstream visits only its default expression. Test syntax containment explicitly.
        if default.expr.source.node.is_none() || e.expr.source.node.is_none() { continue; }
        let mut root = NodeId(default.expr.source.node.0);
        while let Some(parent) = ctx.tree.parent(root).filter(|&n| ctx.tree.kind(n) == K::ANNOTATED_EXPRESSION) { root = parent; }
        let node = NodeId(e.expr.source.node.0);
        if ctx.tree.start(node) < ctx.tree.start(root) || ctx.tree.end(node) > ctx.tree.end(root) { continue; }
        let parameters = match &owner.decl.kind {
            DeclKind::Function(f) => f.value_parameters.as_slice(),
            DeclKind::Constructor(c) => c.value_parameters.as_slice(),
            DeclKind::AnonymousFunction(f) => f.value_parameters.as_slice(),
            _ => continue,
        };
        let Some(index) = parameters.iter().position(|&id| id == parameter.id) else { continue };
        let Some(crate::checkers::context::Sym::Callable(function)) = owner.symbol else { continue };
        let Some(signature) = function.data().signature.get() else { continue };
        if signature.value_parameters.iter().position(|p| p.symbol == Some(referred)).is_some_and(|other| index <= other) {
            let source = match &e.expr.kind {
                ktrs_sema::hir::ExprKind::QualifiedAccess { callee: ktrs_sema::hir::Reference::ResolvedNamed { source, .. }, .. } => *source,
                _ => e.expr.source,
            };
            reporter.report_positioned(source, "UNINITIALIZED_PARAMETER", vec![referred.name().as_str().into()], crate::checkers::positioning::Strategy::ReferencedNameByQualified);
            return;
        }
    }
}
