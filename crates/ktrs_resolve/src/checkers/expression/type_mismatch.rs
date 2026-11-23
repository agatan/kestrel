//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {declaration/FirInitializerTypeMismatchChecker,expression/FirFunctionReturnTypeMismatchChecker,
//! expression/FirAssignmentTypeMismatchChecker}.kt and `checkTypeMismatch`,
//! `isSubtypeForTypeMismatch`, `reportReturnTypeMismatchInLambda` of checkers/FirHelpers.kt and
//! `isTypeMismatchDueToNullability` (compiler/fir/semantics.api .../types/InferenceUtils.kt) from
//! the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{DeclKind, DeclRef, Desugaring, ExprKind, ReturnTarget, SmartcastStability, Source, SrcKind, TypeRefKind};
use ktrs_sema::standard::{standard_class_ids, FunctionTypeKind};
use ktrs_sema::symbols::CallableSymbol;
use ktrs_sema::typesystem::checker::TypeCheckerState;
use ktrs_sema::typesystem::type_utils::{is_marked_or_flexibly_nullable, is_unit, standard_types};
use ktrs_sema::typesystem::{AbstractTypeChecker, NoHooks};
use ktrs_sema::types::{Projection, TypeId, TypeKind};
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::NodeId;

use crate::checkers::context::{Arena, CheckerContext, DeclNode, ExprNode, Reporter, Sym};
use crate::checkers::helpers::{fully_expanded, is_null_literal, resolved_callable};
use crate::checkers::renderers::TypeRenderer;

/// `isSubtypeForTypeMismatch`.
pub fn is_subtype_for_type_mismatch(ctx: &CheckerContext<'_>, sub: TypeId, sup: TypeId) -> bool {
    let (sub, sup) = (fully_expanded(ctx, sub), fully_expanded(ctx, sup));
    ctx.with_types(|c| {
        let mut state = TypeCheckerState::new(c, true, false, false, NoHooks);
        AbstractTypeChecker::is_subtype_of(&mut state, sub, sup)
    })
}

fn render2(a: TypeId, b: TypeId) -> Vec<String> {
    let r = TypeRenderer::new(&[a, b]);
    vec![r.render(a), r.render(b)]
}

/// The executable code `code` of a declaration of `arena`: the resolved body root for a
/// non-local declaration, the node in the same arena for a local one.
pub fn code_root<'a>(ctx: &CheckerContext<'a>, arena: Arena<'a>, code: ktrs_sema::hir::Code) -> Option<ExprNode<'a>> {
    match arena {
        Arena::File(_) => ctx.bodies.resolved(code.body).map(|(b, root)| ExprNode::new(Arena::Body(code.body, b), root)),
        Arena::Body(..) => Some(ExprNode::new(arena, code.root)),
    }
}

/// `FirInitializerTypeMismatchChecker`.
pub fn initializer_type_mismatch_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    // `declaration.backingField?.let { checkInitializerOf(it) }`: an explicit field with a type.
    if let Some(field_id) = p.backing_field {
        let field = d.arena.decl(field_id);
        if let DeclKind::BackingField { is_default: false, type_ref, initializer: Some(code), .. } = &field.kind {
            let field_type = d.arena.type_ref(*type_ref).ty.or_else(|| match ctx.symbol_of(d.arena, field_id) {
                Some(Sym::Callable(f)) => f.data().return_type.get().copied(),
                _ => None,
            });
            let declared = !matches!(d.arena.type_ref(*type_ref).kind, ktrs_sema::hir::TypeRefKind::Implicit);
            if let (true, Some(field_type), Some(initializer)) = (declared, field_type, code_root(ctx, d.arena, *code)) {
                if !matches!(initializer.expr.kind, ExprKind::Error { .. } | ExprKind::ComponentCall { .. }) && !field.source.node.is_none() {
                    check_type_mismatch(ctx, field_type, None, initializer, field.source, true, reporter);
                }
            }
        }
    }
    if !d.arena.type_ref(p.return_type).source.is_real() {
        return;
    }
    let Some(code) = p.initializer else { return };
    let Some(initializer) = code_root(ctx, d.arena, code) else { return };
    if matches!(initializer.expr.kind, ExprKind::Error { .. } | ExprKind::ComponentCall { .. }) {
        return;
    }
    let source = d.decl.source;
    if source.node.is_none() || ctx.tree.kind(NodeId(source.node.0)) == SyntaxKind::DESTRUCTURING_DECLARATION {
        return;
    }
    let Some(property_type) = d.callable().and_then(|c| c.data().return_type.get().copied()).or_else(|| d.arena.type_ref(p.return_type).ty) else { return };
    check_type_mismatch(ctx, property_type, None, initializer, source, true, reporter);
}

/// `FirValueParameterDefaultValueTypeMismatchChecker`: the default value of a parameter is not
/// of the parameter's type (`fun f(limit: Int = "20")`). The declared type comes from the owner's
/// signature (header parameters have no symbol of their own).
pub fn value_parameter_default_value_type_mismatch_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::ValueParameter(p) = &d.decl.kind else { return };
    let Some(code) = p.default_value else { return };
    let Some(default_value) = code_root(ctx, d.arena, code) else { return };
    if matches!(default_value.expr.kind, ExprKind::Error { .. }) {
        return;
    }
    let Some(owner) = ctx.containing_declarations.last() else { return };
    let parameters: &[ktrs_sema::hir::DeclId] = match &owner.decl.kind {
        DeclKind::Function(f) => &f.value_parameters,
        DeclKind::Constructor(c) => &c.value_parameters,
        DeclKind::PropertyAccessor(a) => &a.value_parameters,
        DeclKind::AnonymousFunction(f) => &f.value_parameters,
        _ => return,
    };
    let Some(index) = parameters.iter().position(|x| *x == d.id) else { return };
    let Some(Sym::Callable(owner_symbol)) = owner.symbol else { return };
    let Some(parameter_type) = owner_symbol.data().signature.get().and_then(|s| s.value_parameters.get(index)).map(|v| v.ty) else { return };
    check_type_mismatch(ctx, parameter_type, None, default_value, d.decl.source, true, reporter);
}

/// `FirAssignmentTypeMismatchChecker`.
pub fn assignment_type_mismatch_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Assignment { lvalue, rvalue } = &e.expr.kind else { return };
    let rvalue = e.at(*rvalue);
    if rvalue.expr.source.node.is_none() {
        return;
    }
    let Some(l_type) = e.at(*lvalue).ty() else { return };
    check_type_mismatch(ctx, l_type, Some(e), rvalue, rvalue.expr.source, false, reporter);
}

/// `checkTypeMismatch`.
fn check_type_mismatch(
    ctx: &CheckerContext<'_>,
    l_original: TypeId,
    assignment: Option<&ExprNode<'_>>,
    r_value: ExprNode<'_>,
    source: Source,
    is_initializer: bool,
    reporter: &mut Reporter<'_>,
) {
    let Some(r_type) = r_value.ty() else { return };
    let (mut l, mut r) = (l_original, r_type);
    let is_inc_dec = |s: Source| matches!(s.kind, SrcKind::Desugared(Desugaring::DesugaredIncrementOrDecrement { .. }));
    if is_inc_dec(source) && !is_marked_or_flexibly_nullable(l) && is_marked_or_flexibly_nullable(r) {
        std::mem::swap(&mut l, &mut r);
    }
    if is_subtype_for_type_mismatch(ctx, r, l) {
        return;
    }
    // `SETTER_PROJECTED_OUT`: assignment to a property through a captured `out`/`*` receiver.
    if let Some(a) = assignment {
        if let ExprKind::Assignment { lvalue, .. } = &a.expr.kind {
            // `FirVariableAssignment.unwrapLValue()`: `a.b += c` reads `a.b` through a
            // desugared reference.
            let lv = match &a.at(*lvalue).expr.kind {
                ExprKind::DesugaredAssignmentValueReference { expression } => a.at(*expression),
                _ => a.at(*lvalue),
            };
            let property = resolved_callable(&lv).filter(|c| c.kind() == ktrs_sema::symbols::CallableKind::Property);
            let receiver = match &lv.expr.kind {
                ExprKind::QualifiedAccess { resolved: Some(res), .. } => res.extension_receiver.or(res.dispatch_receiver).and_then(|r| lv.at(r).ty()),
                _ => None,
            };
            if let (Some(p), Some(receiver_type), TypeKind::Captured { constructor, .. }) = (property, receiver, l.kind()) {
                let kind = match constructor.data().projection {
                    Projection::Star => Some("star"),
                    Projection::Out(_) => Some("out"),
                    _ => None,
                };
                if let Some(kind) = kind {
                    let rt = TypeRenderer::new(&[receiver_type]).render(receiver_type);
                    reporter.report(a.expr.source, "SETTER_PROJECTED_OUT", vec![rt, kind.into(), p.name().as_str().into()]);
                    return;
                }
            }
        }
    }
    if is_null_literal(&r_value) && !is_marked_or_flexibly_nullable(l) {
        reporter.report(r_value.expr.source, "NULL_FOR_NONNULL_TYPE", vec![TypeRenderer::new(&[l]).render(l)]);
        return;
    }
    if is_inc_dec(source) || assignment.is_some_and(|a| is_inc_dec(a.expr.source)) {
        if !is_marked_or_flexibly_nullable(l) && is_marked_or_flexibly_nullable(r) {
            std::mem::swap(&mut l, &mut r);
        }
        if is_unit(r) {
            reporter.report(source, "INC_DEC_SHOULD_NOT_RETURN_UNIT", vec![]);
        } else {
            reporter.report(source, "RESULT_TYPE_MISMATCH", render2(l, r));
        }
        return;
    }
    if report_return_type_mismatch_in_lambda(ctx, fully_expanded(ctx, l), r_value, fully_expanded(ctx, r), reporter) {
        return;
    }
    let callee_is_for_loop = match &r_value.expr.kind {
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } => {
            callee_source(callee).is_some_and(|s| s.kind == SrcKind::Desugared(Desugaring::DesugaredForLoop))
        }
        _ => false,
    };
    let is_backing_field = !source.node.is_none() && ctx.tree.kind(NodeId(source.node.0)) == SyntaxKind::BACKING_FIELD;
    let factory = if !is_initializer {
        "ASSIGNMENT_TYPE_MISMATCH"
    } else if is_backing_field {
        "FIELD_INITIALIZER_TYPE_MISMATCH"
    } else if callee_is_for_loop && !ctx.settings.compiler_before(2, 5) {
        // kotlinc before 2.5: INITIALIZER_TYPE_MISMATCH on the type of the loop parameter.
        "TYPE_MISMATCH"
    } else {
        "INITIALIZER_TYPE_MISMATCH"
    };
    reporter.report(assignment.map(|a| a.expr.source).unwrap_or(source), factory, render2(l, r));
}

fn callee_source(r: &ktrs_sema::hir::Reference) -> Option<Source> {
    use ktrs_sema::hir::Reference::*;
    match r {
        Named { source, .. }
        | Resolved { source, .. }
        | This { source, .. }
        | Super { source, .. }
        | DelegateField { source, .. }
        | Error { source, .. }
        | WithCandidate { source, .. }
        | ResolvedNamed { source, .. }
        | ConeError { source, .. } => Some(*source),
        ResolvedError(e) => Some(e.source),
        BoundThis(t) => Some(t.source),
        ImplicitThis(_) | ToSymbol(_) => None,
    }
}

/// `reportReturnTypeMismatchInLambda`: reports on the lambda's returned expressions instead of
/// the whole lambda.
fn report_return_type_mismatch_in_lambda(ctx: &CheckerContext<'_>, l: TypeId, r_value: ExprNode<'_>, r: TypeId, reporter: &mut Reporter<'_>) -> bool {
    let ExprKind::AnonymousFunction(lambda) = r_value.expr.kind else { return false };
    let is_function_type = l.class_id().is_some_and(|c| FunctionTypeKind::of_class_id(c).is_some() || c == standard_class_ids().function);
    if !is_function_type {
        return false;
    }
    let Some(expected_return) = l.type_arguments().last().and_then(|p| p.type_or_none()) else { return false };
    let mut args: Vec<Projection> = r.type_arguments().to_vec();
    if args.is_empty() {
        return false;
    }
    let last = args.len() - 1;
    args[last] = Projection::Invariant(expected_return);
    let with_expected = ktrs_sema::typesystem::type_utils::with_arguments(r, &args);
    if !is_subtype_for_type_mismatch(ctx, with_expected, l) {
        return false;
    }
    let mut reported = false;
    for e in returned_expressions(r_value, lambda) {
        let Some(t) = e.ty() else { continue };
        if !is_subtype_for_type_mismatch(ctx, t, expected_return) {
            reported = true;
            reporter.report(e.expr.source, "RETURN_TYPE_MISMATCH", render2(expected_return, t));
        }
    }
    reported
}

/// `FirAnonymousFunctionSymbol.getReturnedExpressions()`: results of the returns targeting the
/// lambda in its body.
fn returned_expressions<'a>(lambda_expr: ExprNode<'a>, lambda: ktrs_sema::hir::DeclId) -> Vec<ExprNode<'a>> {
    let DeclKind::AnonymousFunction(f) = &lambda_expr.arena.decl(lambda).kind else { return Vec::new() };
    let Some(body) = f.body else { return Vec::new() };
    let mut out = Vec::new();
    // The last statement of a lambda body is returned (FIR wraps it into a return during
    // resolution).
    if let ExprKind::Block { statements } = &lambda_expr.at(body.root).expr.kind {
        if let Some(ktrs_sema::hir::Stmt::Expr(last)) = statements.last() {
            if !matches!(lambda_expr.at(*last).expr.kind, ExprKind::Return { .. } | ExprKind::Throw { .. } | ExprKind::Break { .. } | ExprKind::Continue { .. }) {
                out.push(lambda_expr.at(*last));
            }
        }
    }
    let mut stack = vec![body.root];
    while let Some(id) = stack.pop() {
        let e = lambda_expr.at(id);
        if let ExprKind::Return { target: ReturnTarget::AnonymousFunction(DeclRef::Local(d)), result } = &e.expr.kind {
            if *d == lambda && !out.iter().any(|x: &ExprNode<'_>| x.id == *result) {
                out.push(e.at(*result));
            }
        }
        crate::checkers::collector::for_each_child(&e.expr.kind, &mut |c| stack.push(c));
    }
    out
}

/// The function a `return` targets: its declaration node and symbol.
fn return_target<'a>(ctx: &CheckerContext<'a>, e: &ExprNode<'a>, target: ReturnTarget) -> Option<(Arena<'a>, ktrs_sema::hir::DeclId, Option<CallableSymbol>)> {
    let r = match target {
        ReturnTarget::Function(r) | ReturnTarget::AnonymousFunction(r) => r,
        ReturnTarget::Error(_) => return None,
    };
    let (arena, id) = match r {
        DeclRef::Local(d) => (e.arena, d),
        DeclRef::File(d) => (Arena::File(ctx.file), d),
    };
    let symbol = match ctx.symbol_of(arena, id) {
        Some(Sym::Callable(c)) => Some(c),
        _ => None,
    };
    Some((arena, id, symbol))
}

/// `FirFunctionReturnTypeMismatchChecker`.
pub fn function_return_type_mismatch_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Return { target, result } = &e.expr.kind else { return };
    if matches!(e.expr.source.kind, SrcKind::Desugared(Desugaring::DelegatedPropertyGetter | Desugaring::DelegatedPropertySetter)) {
        return;
    }
    let Some((arena, decl_id, symbol)) = return_target(ctx, e, *target) else { return };
    let decl = arena.decl(decl_id);
    let explicit_return_type = match &decl.kind {
        DeclKind::Function(f) => !matches!(arena.type_ref(f.return_type).kind, TypeRefKind::Implicit),
        DeclKind::PropertyAccessor(_) | DeclKind::Constructor(_) => true,
        DeclKind::AnonymousFunction(f) => !matches!(arena.type_ref(f.return_type).kind, TypeRefKind::Implicit),
        _ => true,
    };
    let is_real = e.expr.source.is_real();
    if !explicit_return_type && !is_real && !matches!(decl.kind, DeclKind::PropertyAccessor(_)) {
        return;
    }
    let result = e.at(*result);
    if let ExprKind::When { exhaustiveness, .. } = &result.expr.kind {
        if !exhaustiveness.as_deref().is_some_and(|s| s.is_exhaustive()) {
            return;
        }
    }
    let function_return_type = match &decl.kind {
        DeclKind::Constructor(_) => standard_types().unit,
        DeclKind::AnonymousFunction(f) => match f.resolved.as_deref().and_then(|r| r.function_type.type_arguments().last().and_then(|p| p.type_or_none())) {
            Some(t) => fully_expanded(ctx, t),
            None => return,
        },
        _ => match symbol.and_then(|s| s.data().return_type.get().copied()) {
            Some(t) => fully_expanded(ctx, t),
            None => return,
        },
    };
    if let DeclKind::AnonymousFunction(f) = &decl.kind {
        // `ImplicitReturn.FromLastStatement` into a Unit lambda.
        if !is_real && is_unit(function_return_type) {
            return;
        }
        if f.is_lambda {
            let implicit_unit = matches!(result.expr.kind, ExprKind::Unit) && matches!(result.expr.source.kind, SrcKind::Desugared(Desugaring::ImplicitUnitReturn));
            if !(is_unit(function_return_type) || implicit_unit) {
                return;
            }
        }
    }
    let Some(return_type) = result.ty() else { return };
    if !is_subtype_for_type_mismatch(ctx, return_type, function_return_type) {
        if is_null_literal(&result) && !is_marked_or_flexibly_nullable(function_return_type) {
            reporter.report(result.expr.source, "NULL_FOR_NONNULL_TYPE", vec![TypeRenderer::new(&[function_return_type]).render(function_return_type)]);
            return;
        }
        if let ExprKind::SmartCast { smartcast_type, stability, original, .. } = &result.expr.kind {
            if *stability != SmartcastStability::StableValue && is_subtype_for_type_mismatch(ctx, *smartcast_type, function_return_type) {
                let callee = callee_name(&result.at(*original));
                reporter.report(
                    result.expr.source,
                    "SMARTCAST_IMPOSSIBLE",
                    vec![TypeRenderer::new(&[function_return_type]).render(function_return_type), callee, stability_description(*stability).to_string(), String::new()],
                );
                return;
            }
        }
        reporter.report(result.expr.source, "RETURN_TYPE_MISMATCH", render2(function_return_type, return_type));
    } else if matches!(result.expr.source.kind, SrcKind::Desugared(Desugaring::ImplicitUnitReturn)) && !is_unit(function_return_type.lower_bound_if_flexible()) {
        reporter.report(result.expr.source, "RETURN_TYPE_MISMATCH", render2(function_return_type, return_type));
    }
}

/// `CALLEE_NAME`.
pub fn callee_name(e: &ExprNode<'_>) -> String {
    use ktrs_sema::hir::Reference::*;
    let callee = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } => callee,
        ExprKind::SmartCast { original, .. } => return callee_name(&e.at(*original)),
        _ => return "???".into(),
    };
    match callee {
        Named { name, .. } | Resolved { name, .. } | WithCandidate { name, .. } | ResolvedNamed { name, .. } | ConeError { name, .. } => {
            name.as_str().to_string()
        }
        ResolvedError(e) => e.name.as_str().to_string(),
        Error { name: Some(name), .. } => name.as_str().to_string(),
        This { .. } | BoundThis(_) | ImplicitThis(_) => "this".into(),
        Super { .. } => "super".into(),
        _ => "???".into(),
    }
}

/// `SmartcastStability.description`.
pub fn stability_description(s: SmartcastStability) -> &'static str {
    match s {
        SmartcastStability::StableValue => "stable val",
        SmartcastStability::ExpectProperty => "expect property",
        SmartcastStability::PropertyWithGetter => "property that has an open or custom getter",
        SmartcastStability::AlienPublicProperty => "public API property declared in different module",
        SmartcastStability::CapturedVariable => "local variable that is mutated in a capturing closure",
        SmartcastStability::MutableProperty => "mutable property that could be mutated concurrently",
        SmartcastStability::DelegatedProperty => "delegated property",
    }
}
