//! Port of `checkContractNotAllowed` of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/
//! analysis/checkers/declaration/FirContractChecker.kt and of .../checkers/expression/
//! FirContractNotFirstStatementChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust. Not ported: the checks of the contract description itself
//! (ERROR_IN_CONTRACT_DESCRIPTION: unresolved effects, duplicate `callsInPlace`, erased casts;
//! ANNOTATION_IN_CONTRACT_ERROR), which need the unresolved effects ktrs drops.

use ktrs_sema::hir::{ContractDescription, DeclKind, ExprKind, Modality, Source, SrcKind, Stmt};
use ktrs_sema::name::Name;
use ktrs_sema::symbols::status_flags as sf;

use crate::checkers::context::{CheckerContext, DeclNode, ExprNode, Reporter};
use crate::checkers::features::{self, supports};
use crate::checkers::helpers::resolved_callable;

/// The contract description of a function-like declaration.
fn contract_of(kind: &DeclKind) -> Option<&ContractDescription> {
    match kind {
        DeclKind::Function(f) => f.contract.as_deref(),
        DeclKind::PropertyAccessor(a) => a.contract.as_deref(),
        DeclKind::Constructor(c) => c.contract.as_deref(),
        DeclKind::AnonymousFunction(f) => f.contract.as_deref(),
        _ => None,
    }
}

/// `FirContractChecker.checkContractNotAllowed`.
pub fn contract_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(contract) = contract_of(&d.decl.kind) else { return };
    let source: Source = match contract {
        ContractDescription::Raw { source, .. } => *source,
        ContractDescription::LegacyRaw { contract_call, .. } => {
            let code = match &d.decl.kind {
                DeclKind::Function(f) => f.body,
                DeclKind::PropertyAccessor(a) => a.body,
                DeclKind::Constructor(c) => c.body,
                DeclKind::AnonymousFunction(f) => f.body,
                _ => None,
            };
            let Some(code) = code else { return };
            if d.arena.is_file() {
                // The raw arenas of non-local bodies are released after BODY_RESOLVE: the call is
                // the first statement of the resolved body (`FirContractCallBlock`).
                let Some((arena, root)) = ctx.bodies.resolved(code.body) else { return };
                let ExprKind::Block { statements } = &arena.expr(root).kind else { return };
                let Some(Stmt::Expr(first)) = statements.first() else { return };
                arena.expr(*first).source
            } else {
                d.arena.expr(*contract_call).source
            }
        }
    };
    if source.kind != SrcKind::Real || source.node.is_none() {
        return;
    }
    let Some(symbol) = d.callable() else { return };
    let Some(status) = symbol.data().status.get() else { return };
    let language = ctx.language();
    let on_accessors = supports(language, features::AllowContractsOnPropertyAccessors);
    let on_operators = supports(language, features::AllowContractsOnSomeOperators);
    let is_accessor = matches!(d.decl.kind, DeclKind::PropertyAccessor(_));
    let is_anonymous = matches!(d.decl.kind, DeclKind::AnonymousFunction(_));
    let is_operator = status.has(sf::OPERATOR);
    let message = if !on_accessors && (is_accessor || is_anonymous) {
        "Contracts are only allowed for functions.".to_string()
    } else if on_accessors && is_anonymous {
        "Contracts are not allowed for anonymous functions.".to_string()
    } else if matches!(status.modality, Modality::Abstract | Modality::Open) || status.has(sf::OVERRIDE) {
        "Contracts are not allowed for open or override functions.".to_string()
    } else if !on_operators && is_operator {
        "Contracts are not allowed for operator functions.".to_string()
    } else if on_operators && is_operator && is_contract_on_operator_forbidden(d.decl.name) {
        format!("Contracts are not allowed for operator {}.", d.decl.name.as_str())
    } else if crate::calls::symbol_utils::is_local(symbol) {
        "Contracts are not allowed for local functions.".to_string()
    } else {
        return;
    };
    reporter.report(source, "CONTRACT_NOT_ALLOWED", vec![message]);
}

/// `isContractOnOperatorForbidden`.
fn is_contract_on_operator_forbidden(name: Name) -> bool {
    matches!(
        name.as_str(),
        "equals" | "compareTo" | "getValue" | "setValue" | "provideDelegate" | "get" | "set" | "plus" | "minus" | "times" | "div" | "rem" | "plusAssign" | "minusAssign" | "timesAssign" | "divAssign" | "remAssign" | "of"
    )
}

/// `FirContractNotFirstStatementChecker`.
pub fn contract_not_first_statement_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(callee) = resolved_callable(e) else { return };
    let id = callee.data().id;
    if id.class.is_some() || id.name.as_str() != "contract" || id.package.as_string() != "kotlin.contracts" {
        return;
    }
    let Some(container) = ctx.containing_declarations.last() else { return };
    let (body, contract) = match &container.decl.kind {
        DeclKind::Function(f) => (f.body, f.contract.as_deref()),
        DeclKind::PropertyAccessor(a) => (a.body, a.contract.as_deref()),
        DeclKind::Constructor(c) => (c.body, c.contract.as_deref()),
        DeclKind::AnonymousFunction(f) => (f.body, f.contract.as_deref()),
        _ => {
            reporter.report(e.expr.source, "CONTRACT_NOT_ALLOWED", vec!["Contract should be the first statement.".into()]);
            return;
        }
    };
    // `isCorrectlyPlacedIn`: the first statement of the body is this contract call, and the
    // description is not marked as a non-first statement.
    let correctly_placed = body.is_some_and(|code| {
        let first = if e.arena.body_id() == Some(code.body) && container.arena.is_file() {
            ctx.bodies.resolved(code.body).and_then(|(arena, root)| match &arena.expr(root).kind {
                ExprKind::Block { statements } => statements.first().copied(),
                _ => None,
            })
        } else if e.arena.body_id().is_some() && e.arena.body_id() == container.arena.body_id() {
            match &e.arena.expr(code.root).kind {
                ExprKind::Block { statements } => statements.first().copied(),
                _ => None,
            }
        } else {
            None
        };
        first == Some(Stmt::Expr(e.id)) && matches!(contract, Some(ContractDescription::LegacyRaw { diagnostic, .. }) if *diagnostic != Some(ktrs_sema::hir::DiagnosticKind::ContractShouldBeFirstStatement))
    });
    if correctly_placed {
        return;
    }
    let single_expression = match &container.decl.kind {
        DeclKind::Function(f) => f.has_expression_body,
        DeclKind::PropertyAccessor(a) => a.has_expression_body,
        DeclKind::AnonymousFunction(f) => f.has_expression_body,
        _ => false,
    };
    let message = if single_expression { "Contracts are only allowed in function body blocks." } else { "Contract should be the first statement." };
    reporter.report(e.expr.source, "CONTRACT_NOT_ALLOWED", vec![message.into()]);
}
