//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirContractChecker.kt and of .../checkers/expression/FirContractNotFirstStatementChecker.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust. The description is the one
//! the CONTRACTS phase port computes (`contracts::source`): only non-local functions,
//! constructors and accessors have one, so the checks of the description itself do not run on
//! local and anonymous functions (kotlinc reports CONTRACT_NOT_ALLOWED there and stops). The
//! erased cast check (language versions before 2.3) covers the resolved effects only. Type ref
//! annotations inside a contract block are not reported (ANNOTATION_IN_CONTRACT_ERROR).

use ktrs_sema::hir::{ContractDescription, DeclKind, ExprKind, Modality, Source, SrcKind, Stmt};
use ktrs_sema::name::Name;
use ktrs_sema::symbols::status_flags as sf;

use crate::checkers::context::{CheckerContext, DeclNode, ExprNode, Reporter};
use crate::checkers::features::{self, supports};
use crate::checkers::helpers::resolved_callable;
use crate::contracts::source::{SourceContractDescription, UnresolvedEffect};
use crate::dfa::contracts::{BooleanExpression, EffectDeclaration, ResolvedContract};
use ktrs_sema::types::TypeId;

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
    let Some(symbol) = d.callable() else { return };
    // `declaration.contractDescription ?: return`: the CONTRACTS phase removes the description
    // of a call to a user-defined `contract` function.
    let description = match ctx.bodies.phase().and_then(|p| p.scope_session(ctx.session).env.body_phase()) {
        Some(phase) if d.arena.is_file() => crate::contracts::source::source_contract_description(phase, symbol),
        _ => None,
    };
    if matches!(description.as_deref(), Some(SourceContractDescription::Dropped)) {
        return;
    }
    if check_contract_not_allowed(ctx, d, symbol, source, reporter) {
        return;
    }
    check_annotations_not_allowed(ctx, d, reporter);
    let builder_diagnostic = |reporter: &mut Reporter<'_>| {
        if matches!(contract, ContractDescription::LegacyRaw { diagnostic: Some(ktrs_sema::hir::DiagnosticKind::ContractMayNotHaveLabel), .. }) {
            reporter.report(source, "ERROR_IN_CONTRACT_DESCRIPTION", vec!["Contract call may not have a label.".into()]);
        }
    };
    match description.as_deref() {
        Some(SourceContractDescription::Resolved { contract, effect_sources, ignored_effects, unresolved }) => {
            check_unresolved_effects(ctx, d, symbol, contract, effect_sources, unresolved, reporter);
            check_duplicate_calls_in_place(contract, source, reporter);
            check_complex_argument_conditions(contract, source, reporter);
            let (value_parameters, has_context_parameters) = match &d.decl.kind {
                DeclKind::Function(f) => (f.value_parameters.len(), !f.context_parameters.is_empty()),
                DeclKind::Constructor(c) => (c.value_parameters.len(), !c.context_parameters.is_empty()),
                DeclKind::PropertyAccessor(a) => (a.value_parameters.len(), false),
                _ => (0, false),
            };
            if has_context_parameters {
                for effect in &contract.effects {
                    if matches!(effect, EffectDeclaration::CallsInPlace { parameter_index, .. } if *parameter_index >= value_parameters as i32) {
                        let message = "callsInPlace contract cannot be applied to context parameter because context arguments can never be lambdas.";
                        reporter.report(source, "ERROR_IN_CONTRACT_DESCRIPTION", vec![message.into()]);
                    }
                }
            }
            if contract.effects.is_empty() && *ignored_effects == 0 && unresolved.is_empty() {
                reporter.report(source, "ERROR_IN_CONTRACT_DESCRIPTION", vec!["Empty contract block is not allowed".into()]);
            }
            builder_diagnostic(reporter);
        }
        Some(SourceContractDescription::Error) => {
            reporter.report(source, "ERROR_IN_CONTRACT_DESCRIPTION", vec!["Contract block could not be resolved".into()]);
            builder_diagnostic(reporter);
        }
        Some(SourceContractDescription::Dropped) | None => {}
    }
}

/// `checkAnnotationsNotAllowed`: annotations in the lambda of the contract call.
fn check_annotations_not_allowed(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let code = match &d.decl.kind {
        DeclKind::Function(f) => f.body,
        DeclKind::PropertyAccessor(a) => a.body,
        DeclKind::Constructor(c) => c.body,
        _ => None,
    };
    let Some(code) = code else { return };
    let Some((arena, root)) = ctx.bodies.resolved(code.body) else { return };
    let ExprKind::Block { statements } = &arena.expr(root).kind else { return };
    let Some(Stmt::Expr(call)) = statements.first() else { return };
    let ExprKind::Call { arguments, .. } = &arena.expr(*call).kind else { return };
    let [argument] = arguments.as_slice() else { return };
    let ExprKind::AnonymousFunction(lambda) = arena.expr(argument.expr).kind else { return };
    let DeclKind::AnonymousFunction(f) = &arena.decl(lambda).kind else { return };
    let (true, Some(body)) = (f.is_lambda, f.body) else { return };
    crate::body::model::walk(arena, body.root, &mut |e| {
        if matches!(arena.expr(e).kind, ExprKind::AnnotationCall { .. }) {
            reporter.report(arena.expr(e).source, "ANNOTATION_IN_CONTRACT_ERROR", vec![]);
        }
    });
}

/// `checkUnresolvedEffects`.
fn check_unresolved_effects(
    ctx: &CheckerContext<'_>,
    d: &DeclNode<'_>,
    symbol: ktrs_sema::symbols::CallableSymbol,
    contract: &ResolvedContract,
    effect_sources: &[Source],
    unresolved: &[UnresolvedEffect],
    reporter: &mut Reporter<'_>,
) {
    for effect in unresolved {
        if let Some(reason) = &effect.reason {
            reporter.report(effect.source, "ERROR_IN_CONTRACT_DESCRIPTION", vec![reason.clone()]);
        }
    }
    if supports(ctx.language(), features::AllowCheckForErasedTypesInContracts) {
        return;
    }
    // `ErasedCastChecker` on the resolved effects.
    let parameter_type = |index: i32| -> Option<TypeId> {
        // The receiver and context parameters of an accessor are its property's.
        let owner = match &d.decl.kind {
            DeclKind::PropertyAccessor(_) => ctx.containing_declarations.last().and_then(|c| match c.symbol {
                Some(crate::checkers::context::Sym::Callable(p)) => Some(p),
                _ => None,
            })?,
            _ => symbol,
        };
        let signature = symbol.data().signature.get()?;
        let owner_signature = owner.data().signature.get()?;
        if index == -1 {
            return owner_signature.receiver.or_else(|| {
                let class = ctx.r.class_like(ctx.session, symbol.data().dispatch_class?)?;
                Some(crate::member_scopes::default_type(class))
            });
        }
        let index = index as usize;
        match signature.value_parameters.get(index) {
            Some(p) => Some(p.ty),
            None => owner_signature.context_parameters.get(index - signature.value_parameters.len()).map(|p| p.ty),
        }
    };
    fn erased(ctx: &CheckerContext<'_>, condition: &BooleanExpression, parameter_type: &dyn Fn(i32) -> Option<TypeId>) -> bool {
        match condition {
            BooleanExpression::IsInstance { parameter_index, ty, .. } => parameter_type(*parameter_index).is_some_and(|p| crate::checkers::type_compat::is_cast_erased(ctx, p, *ty)),
            BooleanExpression::Binary { left, right, .. } => erased(ctx, left, parameter_type) || erased(ctx, right, parameter_type),
            BooleanExpression::Not(argument) => erased(ctx, argument, parameter_type),
            _ => false,
        }
    }
    for (effect, source) in contract.effects.iter().zip(effect_sources) {
        let condition = match effect {
            EffectDeclaration::Conditional { condition, .. } => condition,
            EffectDeclaration::ConditionalReturns { arguments_condition, .. } | EffectDeclaration::HoldsIn { arguments_condition, .. } => arguments_condition,
            _ => continue,
        };
        if erased(ctx, condition, &parameter_type) {
            reporter.report(*source, "ERROR_IN_CONTRACT_DESCRIPTION", vec!["instance check for erased type".into()]);
        }
    }
}

/// `checkDuplicateCallsInPlace`.
fn check_duplicate_calls_in_place(contract: &ResolvedContract, source: Source, reporter: &mut Reporter<'_>) {
    let mut seen = Vec::new();
    for effect in &contract.effects {
        let EffectDeclaration::CallsInPlace { parameter_index, .. } = effect else { continue };
        if seen.contains(parameter_index) {
            reporter.report(source, "ERROR_IN_CONTRACT_DESCRIPTION", vec!["A value parameter may not be annotated with callsInPlace twice".into()]);
        } else {
            seen.push(*parameter_index);
        }
    }
}

/// `checkComplexArgumentConditions`.
fn check_complex_argument_conditions(contract: &ResolvedContract, source: Source, reporter: &mut Reporter<'_>) {
    fn unsupported(condition: &BooleanExpression) -> bool {
        match condition {
            BooleanExpression::Not(argument) => unsupported(argument),
            BooleanExpression::Binary { .. } | BooleanExpression::BooleanParameter { .. } | BooleanExpression::Constant(_) => true,
            _ => false,
        }
    }
    for effect in &contract.effects {
        let EffectDeclaration::ConditionalReturns { arguments_condition, .. } = effect else { continue };
        if unsupported(arguments_condition) {
            let message = "Arbitrary expressions are not supported in this contract, only 'null'` and 'is' checks are supported";
            reporter.report(source, "ERROR_IN_CONTRACT_DESCRIPTION", vec![message.into()]);
        }
    }
}

/// `checkContractNotAllowed`: whether it reported.
fn check_contract_not_allowed(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, symbol: ktrs_sema::symbols::CallableSymbol, source: Source, reporter: &mut Reporter<'_>) -> bool {
    if source.kind != SrcKind::Real || source.node.is_none() {
        return false;
    }
    let Some(status) = symbol.data().status.get() else { return false };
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
        return false;
    };
    reporter.report(source, "CONTRACT_NOT_ALLOWED", vec![message]);
    true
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
    // An error contract description puts the call back as an ordinary first statement
    // (`transformOwnerOfErrorContract`).
    let is_error_description = match (container.symbol, ctx.bodies.phase().and_then(|p| p.scope_session(ctx.session).env.body_phase())) {
        (Some(crate::checkers::context::Sym::Callable(c)), Some(phase)) if container.arena.is_file() => {
            matches!(crate::contracts::source::source_contract_description(phase, c).as_deref(), Some(SourceContractDescription::Error))
        }
        _ => false,
    };
    // `isCorrectlyPlacedIn`: the first statement of the body is this contract call, and the
    // description is not marked as a non-first statement.
    let correctly_placed = !is_error_description && body.is_some_and(|code| {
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
