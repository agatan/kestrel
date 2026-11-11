//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirFunctionReturnChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; runs when the graph of the function is completed (see `cfa`).
//!
//! Business concept: a function with a block body and a return type other than `Unit` must not
//! reach the end of its body.

use ktrs_sema::hir::{DeclKind, TypeRefKind};
use ktrs_sema::typesystem::type_utils::is_unit;

use crate::dfa::cfg::{Cfg, GraphId, NodeKind};
use crate::dfa::host::DeclKey;
use crate::diagnostics::Diagnostic;

use crate::body::transformer::BodyResolver;

/// `checkHasReturnIfBlock`.
pub(super) fn check(t: &BodyResolver, cfg: &Cfg, function: DeclKey, graph: GraphId) -> Option<Diagnostic> {
    let decl = t.cfa_decl(function);
    // Generated functions are not written with a body.
    if !decl.source.is_real() {
        return None;
    }
    match &decl.kind {
        DeclKind::PropertyAccessor(a) if !a.is_getter => return None,
        DeclKind::Constructor(_) => return None,
        DeclKind::AnonymousFunction(f) if f.is_lambda => return None,
        DeclKind::Function(_) | DeclKind::PropertyAccessor(_) | DeclKind::AnonymousFunction(_) => {}
        _ => return None,
    }
    let exit = cfg.graph(graph).exit_node;
    let block_exit = cfg.node(exit).previous_nodes.iter().rev().copied().find(|n| matches!(cfg.kind(*n), NodeKind::BlockExit { .. }))?;
    if cfg.is_dead(block_exit) {
        return None;
    }
    // Without a known return type nothing is reported (it is an error of its own). The symbol
    // of an anonymous function gets its type when its call is completed: the declared type of
    // `fun(): T { }` is read from its type ref (an implicit one stands for `Unit`, or for an
    // expected type that is not checked here).
    let return_type = match &decl.kind {
        DeclKind::AnonymousFunction(f) => {
            let type_ref = t.cfa_arena(function.body)?.type_refs.get(f.return_type.idx())?;
            if matches!(type_ref.kind, TypeRefKind::Implicit) {
                return None;
            }
            type_ref.ty?
        }
        _ => t.cfa_symbol(function)?.data().return_type.get().copied()?,
    };
    // A getter without a declared type has the type of its property, which is not known here
    // when it could not be read from the body (`val x = ... get() { }`): upstream then
    // compares the property type, here nothing is reported.
    if matches!(decl.kind, DeclKind::PropertyAccessor(_)) && return_type.is_error() {
        return None;
    }
    if is_unit(t.fully_expanded_type(return_type)) {
        return None;
    }
    t.cfa_diagnostic(decl.source, "NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY", Vec::new())
}
