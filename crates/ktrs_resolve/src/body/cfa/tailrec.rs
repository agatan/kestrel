//! Port of the graph-reading part of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/
//! checkers/declaration/FirTailrecFunctionChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; runs when the graph of the function is completed (see `cfa`).
//! TAILREC_ON_VIRTUAL_MEMBER_ERROR, which needs no graph, is reported by the declaration checker
//! (`checkers::declaration::tailrec`).
//!
//! Business concept: a `tailrec` function must call itself only as the last thing it does, so
//! that the call can be compiled into a loop.

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_sema::hir::{BodyId, ClassKind, DeclKind, ExprId, ExprKind, Reference, ResolvedSymbol, ThisOwner};
use ktrs_sema::symbols::{status_flags as sf, CallableKind};

use crate::dfa::cfg::{Cfg, GraphId, NodeId, NodeKind};
use crate::dfa::host::DeclKey;
use crate::diagnostics::Diagnostic;

use crate::body::transformer::BodyResolver;

/// `TailrecCallKind`, ordered from least to most severe.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Kind {
    Valid,
    FollowingInstructions,
    InsideTry,
    WrongReceiver,
    DefaultArguments,
}

/// `FirTailrecFunctionChecker.check` after the virtual-member check.
pub(super) fn check(t: &BodyResolver, cfg: &Cfg, function: DeclKey, graph: GraphId) -> Vec<Diagnostic> {
    let decl = t.cfa_decl(function);
    if !matches!(decl.kind, DeclKind::Function(_)) || !decl.source.is_real() {
        return Vec::new();
    }
    let Some(symbol) = t.cfa_symbol(function) else { return Vec::new() };
    let Some(status) = symbol.data().status.get() else { return Vec::new() };
    if !status.has(sf::TAILREC) {
        return Vec::new();
    }
    let return_type_may_be_nullable = symbol.data().return_type.get().is_some_and(|r| t.ctx.can_be_null(*r, false));
    let owner_is_singleton = symbol.data().dispatch_class.and_then(|c| t.r.class_like(t.session, c)).is_some_and(|c| matches!(t.r.class_kind(c), Some(ClassKind::Object | ClassKind::EnumEntry)));
    let owner_class = symbol.data().dispatch_class;
    // `graph.traverse` visits the subgraphs too (lambdas, local functions).
    let mut calls: Vec<((Option<BodyId>, ExprId), Kind)> = Vec::new();
    for n in cfg.all_nodes(graph) {
        let NodeKind::FunctionCallExit { call } = cfg.kind(n) else { continue };
        let (body, id) = t.deref_xref(*call);
        let Some(arena) = t.cfa_arena(body) else { continue };
        let Some(expr) = arena.exprs.get(id.idx()) else { continue };
        let ExprKind::Call { callee, arguments, resolved, .. } = &expr.kind else { continue };
        let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(target), .. } = callee else { continue };
        if *target != symbol || target.kind() != CallableKind::Function {
            continue;
        }
        let argument_count = match resolved.as_ref().and_then(|r| r.argument_mapping.as_ref()) {
            Some(m) => m.len(),
            None => arguments.len(),
        };
        let parameter_count = symbol.data().signature.get().map_or(0, |s| s.value_parameters.len());
        let kind = if argument_count != parameter_count && status.has(sf::OVERRIDE) {
            // Overridden functions using default arguments at tail call are not included: KT-4285
            Kind::DefaultArguments
        } else {
            let dispatch_receiver = resolved.as_ref().and_then(|r| r.dispatch_receiver);
            let same_receiver = match dispatch_receiver {
                None => true,
                Some(r) => owner_is_singleton || is_this_of(arena.expr(r), owner_class),
            };
            if !same_receiver {
                Kind::WrongReceiver
            } else if has_more_following_instructions(t, cfg, n, function, return_type_may_be_nullable) {
                Kind::FollowingInstructions
            } else if !cfg.is_dead(n) {
                Kind::Valid
            } else {
                continue;
            }
        };
        calls.push(((body, id), kind));
    }
    // Tailrec calls inside `try` expressions (any part of them).
    let mut inside_try: FxHashSet<(Option<BodyId>, ExprId)> = FxHashSet::default();
    let bodies: FxHashSet<Option<BodyId>> = calls.iter().map(|(k, _)| k.0).collect();
    for body in bodies {
        let Some(arena) = t.cfa_arena(body) else { continue };
        for e in &arena.exprs {
            if matches!(e.kind, ExprKind::Try { .. }) {
                let mut stack = Vec::new();
                crate::checkers::collector::for_each_child(&e.kind, &mut |c| stack.push(c));
                while let Some(c) = stack.pop() {
                    if inside_try.insert((body, c)) {
                        crate::checkers::collector::for_each_child(&arena.expr(c).kind, &mut |x| stack.push(x));
                    }
                }
            }
        }
    }
    let mut kinds: FxHashMap<(Option<BodyId>, ExprId), Kind> = FxHashMap::default();
    let mut order = Vec::new();
    for (k, kind) in calls {
        let kind = if inside_try.contains(&k) && kind < Kind::InsideTry { Kind::InsideTry } else { kind };
        if kinds.insert(k, kind).is_none() {
            order.push(k);
        }
    }
    let mut diagnostics = Vec::new();
    let mut tailrec_count = 0;
    for k in order {
        let source = t.cfa_arena(k.0).map(|a| a.expr(k.1).source);
        let factory = match kinds[&k] {
            Kind::Valid => {
                tailrec_count += 1;
                continue;
            }
            Kind::FollowingInstructions | Kind::WrongReceiver | Kind::DefaultArguments => "NON_TAIL_RECURSIVE_CALL",
            Kind::InsideTry => "TAIL_RECURSION_IN_TRY_IS_NOT_SUPPORTED",
        };
        if let Some(d) = source.and_then(|s| t.cfa_diagnostic(s, factory, Vec::new())) {
            diagnostics.push(d);
        }
    }
    if tailrec_count == 0 {
        diagnostics.extend(t.cfa_diagnostic(decl.source, "NO_TAIL_CALLS_FOUND", Vec::new()));
    }
    diagnostics
}

/// `dispatchReceiver is FirThisReceiverExpression && calleeReference.boundSymbol == dispatchReceiverOwner`.
fn is_this_of(e: &ktrs_sema::hir::Expr, owner: Option<ktrs_sema::name::ClassId>) -> bool {
    let ExprKind::QualifiedAccess { callee: Reference::BoundThis(b), .. } = &e.kind else { return false };
    matches!((b.bound, owner), (Some(ThisOwner::Class(c)), Some(o)) if c.class_id() == o)
}

/// `CFGNode.hasMoreFollowingInstructions`.
fn has_more_following_instructions(t: &BodyResolver, cfg: &Cfg, node: NodeId, function: DeclKey, return_type_may_be_nullable: bool) -> bool {
    for &next in &cfg.node(node).following_nodes {
        let edge = cfg.edge_to(node, next);
        if !edge.kind.used_in_cfa() || edge.kind.is_dead() {
            continue;
        }
        if edge.kind.is_back() {
            return true;
        }
        let has_more = match cfg.kind(next) {
            // Exiting another function: the call is inside a nested local function.
            NodeKind::FunctionExit { function: exited } => return *exited != function,
            NodeKind::ElvisLhsExit { .. } if !return_type_may_be_nullable => match corresponding_elvis_exit(cfg, next) {
                Some(exit) => has_more_following_instructions(t, cfg, exit, function, return_type_may_be_nullable),
                None => return true,
            },
            k if k.is_tailrec_exit() => has_more_following_instructions(t, cfg, next, function, return_type_may_be_nullable),
            _ => return true,
        };
        if has_more {
            return true;
        }
    }
    false
}

/// `ElvisLhsExitNode.correspondingElvisExitNode`.
fn corresponding_elvis_exit(cfg: &Cfg, lhs_exit: NodeId) -> Option<NodeId> {
    let not_null = cfg.node(lhs_exit).following_nodes.iter().copied().find(|n| matches!(cfg.kind(*n), NodeKind::ElvisLhsIsNotNull { .. }))?;
    cfg.node(not_null).following_nodes.iter().copied().find(|n| matches!(cfg.kind(*n), NodeKind::ElvisExit { .. }))
}
