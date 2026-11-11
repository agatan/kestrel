//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirPropertyInitializationChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. Upstream is a class checker that walks the members of a class backwards
//! and visits the code of each for assignments to the properties declared after it; here every
//! assignment asks the same question of the classes it is nested in, which costs nothing for
//! the classes without such assignments.
//!
//! Business concept: the initialization code of a class runs in declaration order, so a
//! property must not be assigned by code that precedes its declaration
//! (`init { x = 1 }; val x: Int`).

use ktrs_sema::hir::{DeclId, DeclKind, ExprKind};
use ktrs_sema::symbols::{CallableKind, Origin};

use crate::checkers::context::{Arena, CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::features::{self, supports};

use super::reassignment::{lvalue_reference, resolved_callable_of};

/// `FirPropertyInitializationChecker`.
pub fn initialization_before_declaration_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Assignment { lvalue, .. } = &e.expr.kind else { return };
    let lvalue = e.at(*lvalue);
    let Some(property) = resolved_callable_of(lvalue_reference(lvalue)) else { return };
    if !matches!(property.kind(), CallableKind::Property) {
        return;
    }
    // The declaration of the property, in the arena of its class.
    let (property_body, property_decl): (Option<ktrs_sema::hir::BodyId>, DeclId) = match property.data().origin {
        Origin::Source { file, decl, .. } if file == ctx.file.id => (None, decl),
        Origin::Local { file, body, decl, .. } if file == ctx.file.id => (Some(body), decl),
        _ => return,
    };
    let stack = &ctx.containing_declarations;
    for (i, containing) in stack.iter().enumerate().rev() {
        match &containing.decl.kind {
            DeclKind::Class(class) | DeclKind::AnonymousObject(class) => {
                // The member of the class whose code contains the assignment.
                if let Some(member) = stack.get(i + 1) {
                    let same_arena = match containing.arena {
                        Arena::File(_) => property_body.is_none(),
                        Arena::Body(body, _) => property_body == Some(body),
                    };
                    let position = |d: DeclId| class.declarations.iter().position(|m| *m == d);
                    let declared_later = same_arena && matches!((position(property_decl), position(member.id)), (Some(p), Some(m)) if p > m);
                    if declared_later {
                        let is_anonymous = matches!(containing.decl.kind, DeclKind::AnonymousObject(_));
                        let factory = if is_anonymous && !supports(ctx.language(), features::ForbidInitializationBeforeDeclarationInAnonymous) {
                            "INITIALIZATION_BEFORE_DECLARATION_WARNING"
                        } else {
                            "INITIALIZATION_BEFORE_DECLARATION"
                        };
                        reporter.report(lvalue.expr.source, factory, vec![crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, Sym::Callable(property))]);
                    }
                }
                // The visitor of an outer class does not enter a regular class.
                if matches!(containing.decl.kind, DeclKind::Class(_)) {
                    return;
                }
            }
            // Nor constructors, functions, accessors, lambdas and enum entries.
            DeclKind::Constructor(_) | DeclKind::Function(_) | DeclKind::PropertyAccessor(_) | DeclKind::AnonymousFunction(_) | DeclKind::EnumEntry { .. } => return,
            _ => {}
        }
    }
}
