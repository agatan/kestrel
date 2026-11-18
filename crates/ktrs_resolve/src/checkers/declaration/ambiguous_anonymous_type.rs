//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirAmbiguousAnonymousTypeChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.
//!
//! The inferred type of a non-private declaration is approximated when it is an anonymous object:
//! with one supertype to that supertype, with several there is no single type to take.

use ktrs_sema::hir::{Code, DeclKind, ExprKind, Source, Visibility};
use ktrs_sema::symbols::{status_flags as sf, ClassLikeKind};
use ktrs_sema::types::TypeId;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::expression::type_mismatch::code_root;

/// `FirAmbiguousAnonymousTypeChecker`.
pub fn ambiguous_anonymous_type_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (return_type, is_local) = match &d.decl.kind {
        DeclKind::Function(f) => (f.return_type, f.is_local),
        DeclKind::Property(p) => (p.return_type, p.is_local),
        _ => return,
    };
    // `hasExplicitReturnType`: a declared type cannot be inferred to an anonymous one.
    if d.arena.type_ref(return_type).source.is_real() || is_local {
        return;
    }
    let Some(symbol) = d.callable() else { return };
    let Some(status) = symbol.data().status.get() else { return };
    // `visibilityForApproximation(container)`
    let container = ctx.containing_declarations.iter().rev().find(|c| !std::ptr::eq(c.decl, d.decl));
    let container_visibility = match container {
        None => Visibility::Public,
        Some(c) => match c.symbol {
            Some(Sym::Class(class)) if matches!(class.data().like, ClassLikeKind::Class(_)) && !class.class_id().is_local() => class.data().status.get().map_or(Visibility::Local, |s| s.visibility),
            _ => Visibility::Local,
        },
    };
    let visibility = if container_visibility == Visibility::Local { Visibility::Local } else { status.visibility };
    // `shouldApproximateLocalTypesOfNonLocalDeclaration`
    let approximated = match visibility {
        Visibility::Public | Visibility::Protected | Visibility::Internal => true,
        Visibility::Private => status.has(sf::INLINE),
        _ => false,
    };
    if !approximated {
        return;
    }
    // Only a type inferred from a single expression: `fun foo() = ...`, `val x = ...`,
    // `val x get() = ...`.
    let (ty, source) = match &d.decl.kind {
        DeclKind::Property(p) => match p.initializer.and_then(|code| code_root(ctx, d.arena, code)).and_then(|e| e.ty()) {
            Some(t) => (Some(t), d.decl.source),
            None => {
                let getter = p.getter.map(|g| d.arena.decl(g));
                let body = getter.and_then(|g| match &g.kind {
                    DeclKind::PropertyAccessor(a) if a.has_expression_body || p.delegate.is_some() => a.body,
                    _ => None,
                });
                // A getter generated for a delegate has the source of the delegate call.
                let source = if p.delegate.is_some() { d.decl.source } else { getter.map_or(Source::NONE, |g| g.source) };
                (body.and_then(|code| single_expression_type(ctx, d, code)), source)
            }
        },
        DeclKind::Function(f) if f.has_expression_body => (f.body.and_then(|code| single_expression_type(ctx, d, code)), d.decl.source),
        _ => return,
    };
    if let Some(t) = ty {
        check_type_and_arguments(ctx, t, source, reporter);
    }
}

/// `singleExpressionType`: the type of the result of the `return` of a `FirSingleExpressionBlock`.
fn single_expression_type(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, code: Code) -> Option<TypeId> {
    let root = code_root(ctx, d.arena, code)?;
    let ExprKind::Block { statements } = &root.expr.kind else { return None };
    let [ktrs_sema::hir::Stmt::Expr(statement)] = &statements[..] else { return None };
    let ExprKind::Return { result, .. } = &root.at(*statement).expr.kind else { return None };
    root.at(*result).ty()
}

/// `checkTypeAndArguments`.
fn check_type_and_arguments(ctx: &CheckerContext<'_>, t: TypeId, report_on: Source, reporter: &mut Reporter<'_>) {
    let class = t.lower_bound_if_flexible().class_id().and_then(|id| ctx.r.class_like(ctx.session, id));
    // An anonymous object with one supertype is approximated to it (`hideLocalTypeIfNeeded`).
    if class.is_some_and(|c| c.data().like == ClassLikeKind::AnonymousObject && ctx.r.supertypes(c).len() > 1) {
        reporter.report(report_on, "AMBIGUOUS_ANONYMOUS_TYPE_INFERRED", vec![String::new()]);
    }
    for argument in t.type_arguments() {
        if let Some(argument) = argument.type_or_none() {
            check_type_and_arguments(ctx, argument, report_on, reporter);
        }
    }
}
