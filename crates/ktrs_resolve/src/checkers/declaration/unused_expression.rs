//! FIR's FirUnusedExpressionChecker / FirUnusedCheckerBase usage visitor and hasSideEffect.
//! Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors.
//! Apache License 2.0. Block coercion is preserved through postponed-lambda completion.
use crate::checkers::collector::for_each_child;
use crate::checkers::context::{Arena, CheckerContext, DeclNode, Reporter};
use ktrs_sema::hir::{Code, DeclKind, Desugaring, ExprId, ExprKind, Reference, SrcKind, Stmt};
use ktrs_sema::symbols::CallableKind;

pub fn unused_expression_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, r: &mut Reporter<'_>) {
    if ctx.is_contract_body {
        return;
    }
    let mut visitor = Visitor { ctx, reporter: r };
    match &d.decl.kind {
        DeclKind::Function(f) => visitor.code(d.arena, f.body, false),
        DeclKind::Constructor(f) => visitor.code(d.arena, f.body, false),
        DeclKind::PropertyAccessor(f) => visitor.code(d.arena, f.body, false),
        DeclKind::AnonymousInitializer { body } => visitor.code(d.arena, *body, false),
        DeclKind::Property(p) => {
            visitor.code(d.arena, p.initializer, true);
            visitor.code(d.arena, p.delegate, true);
        }
        DeclKind::BackingField { initializer, .. } => visitor.code(d.arena, *initializer, true),
        DeclKind::Field { initializer, .. } => visitor.code(d.arena, Some(*initializer), true),
        // Anonymous functions are visited in place; declarations have their own checker.
        _ => {}
    }
}

struct Visitor<'c, 'a, 'r, 's> {
    ctx: &'c CheckerContext<'a>,
    reporter: &'r mut Reporter<'s>,
}
impl Visitor<'_, '_, '_, '_> {
    fn code(&mut self, arena: Arena<'_>, code: Option<Code>, used: bool) {
        let Some(code) = code else { return };
        match arena {
            Arena::File(_) => {
                if let Some((body, root)) = self.ctx.bodies.resolved(code.body) {
                    self.expr(Arena::Body(code.body, body), root, used);
                }
            }
            Arena::Body(..) => self.expr(arena, code.root, used),
        }
    }

    fn expr(&mut self, arena: Arena<'_>, id: ExprId, used: bool) {
        let e = arena.expr(id);
        match &e.kind {
            ExprKind::AnnotationCall { .. } => return,
            ExprKind::Block { statements } => {
                if matches!(
                    e.source.kind,
                    SrcKind::Desugared(Desugaring::DesugaredIncrementOrDecrement { .. })
                ) {
                    return;
                }
                let coerced = arena
                    .body_id()
                    .and_then(|b| self.ctx.bodies.phase()?.resolved(self.ctx.file.id, b))
                    .is_some_and(|b| b.unit_coerced_blocks.contains(&id));
                for (i, s) in statements.iter().enumerate() {
                    if let Stmt::Expr(child) = s {
                        self.expr(arena, *child, used && !coerced && i + 1 == statements.len());
                    }
                }
                return;
            }
            ExprKind::When {
                subject_variable,
                branches,
                used_as_expression,
                exhaustiveness,
                ..
            } => {
                if let Some(d) = subject_variable {
                    if let DeclKind::Property(p) = &arena.decl(*d).kind {
                        self.code(arena, p.initializer, true);
                    }
                }
                let branch_used = used
                    && (*used_as_expression
                        || exhaustiveness.as_ref().is_some_and(|s| s.is_exhaustive()));
                for b in branches {
                    self.expr(arena, b.condition, true);
                    let result = arena.expr(b.result);
                    // FIR skips the synthetic Unit-only branch of a single-expression block.
                    let unit_block = matches!(
                        result.source.kind,
                        SrcKind::Desugared(Desugaring::SingleExpressionBlock)
                    ) && matches!(&result.kind, ExprKind::Block { statements } if matches!(statements.as_slice(), [Stmt::Expr(e)] if matches!(&arena.expr(*e).kind, ExprKind::ResolvedQualifier(q) if q.class_id == Some(ktrs_sema::standard::standard_class_ids().unit))));
                    if !unit_block {
                        self.expr(arena, b.result, branch_used);
                    }
                }
                return;
            }
            ExprKind::Try {
                block,
                catches,
                finally,
            } => {
                self.expr(arena, *block, used);
                for c in catches {
                    self.expr(arena, c.block, used);
                }
                if let Some(f) = finally {
                    self.expr(arena, *f, false);
                }
                return;
            }
            ExprKind::While {
                condition, block, ..
            }
            | ExprKind::DoWhile {
                condition, block, ..
            } => {
                self.expr(arena, *condition, true);
                self.expr(arena, *block, false);
                return;
            }
            _ => {}
        }
        if !used && !e.source.node.is_none() && !has_side_effect(self.ctx, arena, id) {
            let name = if matches!(&e.kind, ExprKind::AnonymousFunction(d) if matches!(&arena.decl(*d).kind, DeclKind::AnonymousFunction(f) if f.is_lambda))
            {
                "UNUSED_LAMBDA_EXPRESSION"
            } else {
                "UNUSED_EXPRESSION"
            };
            self.reporter.report(e.source, name, vec![]);
        }
        if let ExprKind::AnonymousFunction(d) = &e.kind {
            if let DeclKind::AnonymousFunction(f) = &arena.decl(*d).kind {
                self.code(arena, f.body, f.is_lambda);
            }
        } else {
            for_each_child(&e.kind, &mut |c| self.expr(arena, c, true));
        }
    }
}

fn has_side_effect(ctx: &CheckerContext<'_>, arena: Arena<'_>, id: ExprId) -> bool {
    let e = arena.expr(id);
    match &e.kind {
        ExprKind::Literal { .. }
        | ExprKind::ResolvedQualifier(_)
        | ExprKind::AnonymousFunction(_) => false,
        ExprKind::SmartCast { original, .. } => has_side_effect(ctx, arena, *original),
        ExprKind::CallableReference {
            explicit_receiver,
            resolved,
            ..
        } => explicit_receiver
            .iter()
            .copied()
            .chain(resolved.iter().flat_map(|r| {
                r.dispatch_receiver
                    .iter()
                    .chain(&r.extension_receiver)
                    .copied()
            }))
            // The stub receiver of an unbound reference (`A::foo`) is no receiver upstream
            // (`dispatchReceiverExpression` drops `FirExpressionStub`).
            .filter(|receiver| !matches!(arena.expr(*receiver).kind, ExprKind::Stub))
            .any(|receiver| has_side_effect(ctx, arena, receiver)),
        ExprKind::StringConcatenation { .. } | ExprKind::GetClass { .. } => {
            let mut effects = false;
            for_each_child(&e.kind, &mut |c| effects |= has_side_effect(ctx, arena, c));
            effects
        }
        ExprKind::QualifiedAccess { callee, .. } => {
            if matches!(
                e.source.kind,
                SrcKind::Desugared(Desugaring::ReferenceInAtomicQualifiedAccess)
            ) {
                return true;
            }
            match callee {
                Reference::This { .. } | Reference::BoundThis(_) | Reference::ImplicitThis(_) => {
                    false
                }
                _ => match crate::checkers::helpers::resolved_callable(
                    &crate::checkers::context::ExprNode::new(arena, id),
                ) {
                    Some(symbol) => match symbol.data().kind {
                        CallableKind::ValueParameter => false,
                        CallableKind::LocalVariable => {
                            // Delegated locals may invoke a custom getter.
                            let Some(body) = arena.body_id() else {
                                return true;
                            };
                            let Arena::Body(_, b) = arena else {
                                return true;
                            };
                            b.decls.iter().enumerate().find(|(i, _)| {
                            ctx.bodies.local_symbol(body, ktrs_sema::hir::DeclId::new(*i as u32)) == Some(crate::checkers::context::Sym::Callable(symbol))
                        }).is_none_or(|(_, d)| matches!(&d.kind, DeclKind::Property(p) if p.delegate.is_some()))
                        }
                        _ => true,
                    },
                    None => true,
                },
            }
        }
        _ => true,
    }
}
