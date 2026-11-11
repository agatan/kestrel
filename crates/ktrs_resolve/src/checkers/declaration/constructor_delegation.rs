//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirCommonConstructorDelegationIssuesChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust; the delegation targets of the class's constructors are read
//! once from their resolved delegated calls, and a delegation chain is followed inside the
//! checked class only (upstream walks on into the constructors of superclasses).

use ktrs_sema::hir::{ConstructorDecl, Decl, DeclKind, ExprKind, Reference, ResolvedSymbol, Source};
use ktrs_sema::symbols::{status_flags as sf, CallableSymbol};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::expression::type_mismatch::code_root;
use crate::checkers::helpers::{is_effectively_expect, is_effectively_external};

/// A constructor of the checked class with its resolved delegated constructor call.
struct Constructor<'a> {
    decl: &'a Decl,
    data: &'a ConstructorDecl,
    symbol: CallableSymbol,
    /// `resolvedDelegatedConstructorCall`: source, `isThis`, erroneous callee reference.
    call: Option<DelegatedCall>,
    /// `getDelegated()`: the called constructor (`discardErrorReference = true`).
    delegated: Option<CallableSymbol>,
}

struct DelegatedCall {
    source: Source,
    is_this: bool,
    /// `calleeReference is FirDiagnosticHolder`.
    is_erroneous: bool,
}

impl Constructor<'_> {
    fn is_real_primary(&self) -> bool {
        self.data.is_primary && !self.data.is_error
    }
}

/// `FirCommonConstructorDelegationIssuesChecker`.
pub fn constructor_delegation_issues_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    // Only classes with secondary constructors have anything to check.
    if !k.declarations.iter().any(|&id| matches!(&d.arena.decl(id).kind, DeclKind::Constructor(c) if !c.is_primary || c.is_error)) {
        return;
    }
    if is_effectively_external(ctx, d) {
        return;
    }
    let is_effectively_expect = is_effectively_expect(ctx, d);
    // The delegated calls are read from the resolved bodies.
    if d.arena.is_file() && ctx.bodies.phase().is_none() {
        return;
    }
    let constructors: Vec<Constructor<'_>> = k
        .declarations
        .iter()
        .filter_map(|&id| {
            let decl = d.arena.decl(id);
            let DeclKind::Constructor(data) = &decl.kind else { return None };
            let Some(Sym::Callable(symbol)) = ctx.symbol_of(d.arena, id) else { return None };
            let call = data.delegated_call.and_then(|code| code_root(ctx, d.arena, code));
            let (call, delegated) = match call.as_ref().map(|c| (c.expr.source, &c.expr.kind)) {
                Some((source, ExprKind::DelegatedConstructorCall { is_this, callee, .. })) => {
                    let delegated = match callee {
                        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => Some(*c),
                        _ => None,
                    };
                    let is_erroneous = matches!(callee, Reference::ConeError { .. } | Reference::ResolvedError(_) | Reference::WithCandidate { error: Some(_), .. });
                    (Some(DelegatedCall { source, is_this: *is_this, is_erroneous }), delegated)
                }
                _ => (None, None),
            };
            Some(Constructor { decl, data, symbol, call, delegated })
        })
        .collect();
    let by_symbol = |s: CallableSymbol| constructors.iter().position(|c| c.symbol == s);

    // `findCycle`: constructors on a delegation chain that comes back to itself or reaches a
    // known cyclic constructor.
    let mut cyclic = vec![false; constructors.len()];
    let mut has_primary_constructor = false;
    for (start, constructor) in constructors.iter().enumerate() {
        if constructor.is_real_primary() {
            has_primary_constructor = true;
            continue;
        }
        let mut visited = vec![start];
        let mut it = start;
        let mut delegated = constructors[it].delegated.and_then(by_symbol);
        let mut found = false;
        while !constructors[it].is_real_primary() {
            let Some(next) = delegated else { break };
            if visited.contains(&next) || cyclic[next] {
                found = true;
                break;
            }
            it = next;
            delegated = constructors[it].delegated.and_then(by_symbol);
            visited.push(it);
        }
        if found {
            for v in visited {
                cyclic[v] = true;
            }
        }
    }

    for (index, constructor) in constructors.iter().enumerate() {
        if constructor.is_real_primary() || cyclic[index] {
            continue;
        }
        let call = constructor.call.as_ref();
        if has_primary_constructor {
            if !is_effectively_expect && !call.is_some_and(|c| c.is_this) {
                reporter.report(call.map_or(constructor.decl.source, |c| c.source), "PRIMARY_CONSTRUCTOR_DELEGATION_CALL_EXPECTED", vec![]);
            }
        } else if call.is_some_and(|c| c.is_erroneous && !c.source.is_real()) && !constructor.symbol.data().status.get().is_some_and(|s| s.has(sf::EXPECT)) {
            // Couldn't find a proper super() constructor implicitly.
            reporter.report(constructor.decl.source, "EXPLICIT_DELEGATION_CALL_REQUIRED", vec![]);
        }
    }
    for (index, constructor) in constructors.iter().enumerate() {
        if cyclic[index] {
            if let Some(call) = &constructor.call {
                reporter.report(call.source, "CYCLIC_CONSTRUCTOR_DELEGATION_CALL", vec![]);
            }
        }
    }
}
