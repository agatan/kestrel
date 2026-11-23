//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/{FirConventionFunctionCallChecker,FirForLoopChecker,FirAssignmentOperatorCallChecker}.kt
//! and declaration/FirDestructuringDeclarationChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! The business concept: a convention call (`a[i]`, `for (x in c)`, `val (a, b) = p`) that does
//! not resolve is reported as the missing convention (NO_GET_METHOD, ITERATOR_MISSING,
//! COMPONENT_FUNCTION_MISSING, ...), not as the unresolved reference of its desugared call. The
//! error-node collector (`body::errors`) therefore skips the diagnostics of these calls, and the
//! kind of the cone diagnostic is recorded when it is created (`body::cone::ConventionCallError`:
//! candidates do not outlive call resolution).
//!
//! Differences from upstream:
//! - `ConeConstraintSystemHasContradiction` is not distinguished from
//!   `ConeInapplicableCandidateError` (a candidate that became inapplicable during completion).
//! - FirDestructuringDeclarationChecker runs per block over a destructuring declaration's
//!   container and entries (the entry does not know its container's declaration here); as in
//!   kotlinc 2.4.21 the reported type is the type of the destructured variable (the element type
//!   of a `for` loop). The name-based destructuring diagnostics of later language versions
//!   (DESTRUCTURING_SHORT_FORM_*, UNSUPPORTED_FEATURE) are not ported.

use ktrs_sema::hir::{DeclId, DeclKind, Desugaring, ExprKind, Reference, ResolvedSymbol, Source, SrcKind, Stmt};
use ktrs_sema::name::Name;
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol};
use ktrs_sema::types::TypeId;
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::NodeId;

use crate::body::cone::{CallDiagnostic, ConeDiagnostic, ConventionCallError, InapplicableCandidateProblem};
use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::helpers::{fully_expanded, is_subtype_of};
use crate::checkers::renderers::{render_type, render_types};
use crate::checkers::symbol_renderer;

/// The call diagnostic of an erroneous callee reference (`calleeReference.diagnostic`).
fn callee_error<'a>(ctx: &CheckerContext<'a>, call: &ExprNode<'a>, callee: &Reference) -> Option<&'a CallDiagnostic> {
    let id = match callee {
        Reference::ConeError { diagnostic, .. } | Reference::WithCandidate { error: Some(diagnostic), .. } => *diagnostic,
        Reference::ResolvedError(r) => r.diagnostic,
        _ => return None,
    };
    match ctx.bodies.cone(call.arena.body_id()?, id) {
        Some(ConeDiagnostic::Call(c)) => Some(c),
        _ => None,
    }
}

fn is_error_reference(callee: &Reference) -> bool {
    matches!(callee, Reference::ConeError { .. } | Reference::WithCandidate { error: Some(_), .. } | Reference::ResolvedError(_) | Reference::Error { .. })
}

fn callee_of(kind: &ExprKind) -> Option<&Reference> {
    match kind {
        ExprKind::Call { callee, .. } | ExprKind::ComponentCall { callee, .. } | ExprKind::QualifiedAccess { callee, .. } => Some(callee),
        _ => None,
    }
}

fn callee_name_and_source(callee: &Reference) -> Option<(Name, Source)> {
    match callee {
        Reference::Named { name, source }
        | Reference::ConeError { name, source, .. }
        | Reference::WithCandidate { name, source, .. }
        | Reference::ResolvedNamed { name, source, .. } => Some((*name, *source)),
        Reference::ResolvedError(r) => Some((r.name, r.source)),
        _ => None,
    }
}

/// `toResolvedNamedFunctionSymbol()` of a successfully resolved callee.
fn resolved_named_function(callee: &Reference) -> Option<CallableSymbol> {
    match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } if c.kind() == CallableKind::Function => Some(*c),
        _ => None,
    }
}

// ------------------------------------------------------------ FirConventionFunctionCallChecker

/// `FirConventionFunctionCallChecker`: NOT_FUNCTION_AS_OPERATOR, NO_GET_METHOD / NO_SET_METHOD
/// and COMPARE_TO_TYPE_MISMATCH.
pub fn convention_function_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    // A component call is a function call (`FirComponentCall`).
    let (callee, origin, resolved) = match &e.expr.kind {
        ExprKind::Call { callee, origin, resolved, .. } => (callee, origin, resolved),
        ExprKind::ComponentCall { callee, resolved, .. } => (callee, &ktrs_sema::hir::CallOrigin::Regular, resolved),
        _ => return,
    };
    let receivers = resolved.as_deref().map(|r| (r.dispatch_receiver, r.extension_receiver)).unwrap_or((None, None));
    // A delegate operator found as a property with `invoke`: body resolution keeps the call of the
    // property itself (no separate receiver access carries `ConeNotFunctionAsOperator`).
    if let (Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(property), source, .. }, SrcKind::Desugared(Desugaring::DelegatedPropertyGetter | Desugaring::DelegatedPropertySetter)) = (callee, e.expr.source.kind) {
        if property.kind() == CallableKind::Property {
            let rendered = crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, crate::checkers::context::Sym::Callable(*property));
            reporter.report(*source, "NOT_FUNCTION_AS_OPERATOR", vec!["Property".into(), rendered]);
            return;
        }
    }
    let on_dispatch = check_not_function_as_operator(ctx, e, callee, receivers.0, receivers.0, reporter);
    let on_extension = check_not_function_as_operator(ctx, e, callee, receivers.0, receivers.1, reporter);
    // `checkCompareToTypeMismatch`
    if !on_dispatch && !on_extension && *origin == ktrs_sema::hir::CallOrigin::Operator && !is_error_reference(callee) {
        if let (Some((name, _)), Some(t)) = (callee_name_and_source(callee), e.ty()) {
            if name.as_str() == "compareTo" {
                let expanded = fully_expanded(ctx, t);
                let is_int = expanded.class_id() == Some(ktrs_sema::standard::standard_class_ids().int) && !expanded.is_marked_nullable();
                if !is_int && !ktrs_sema::typesystem::type_utils::has_error(expanded) {
                    reporter.report(e.expr.source, "COMPARE_TO_TYPE_MISMATCH", vec![render_type(t)]);
                }
            }
        }
    }
    // `checkNoGetSetMethods`
    let Some((name, source)) = callee_name_and_source(callee) else { return };
    if source.kind != SrcKind::Desugared(Desugaring::ArrayAccessNameReference) {
        return;
    }
    if !callee_error(ctx, e, callee).is_some_and(|c| c.is_unresolved_name) {
        return;
    }
    match name.as_str() {
        "get" => reporter.report(source, "NO_GET_METHOD", vec![]),
        "set" => reporter.report(source, "NO_SET_METHOD", vec![]),
        _ => {}
    }
}

/// `checkNotFunctionAsOperator`: a property or object used as an operator through its `invoke`
/// (`ConeNotFunctionAsOperator` on the receiver of the `invoke` call); true when
/// NOT_FUNCTION_AS_OPERATOR was reported.
fn check_not_function_as_operator(ctx: &CheckerContext<'_>, call: &ExprNode<'_>, callee: &Reference, dispatch: Option<ktrs_sema::hir::ExprId>, receiver: Option<ktrs_sema::hir::ExprId>, reporter: &mut Reporter<'_>) -> bool {
    if dispatch.and_then(|d| call.at(d).ty()).is_some_and(|t| matches!(t.kind(), ktrs_sema::types::TypeKind::Dynamic { .. })) {
        return false;
    }
    let Some(receiver) = receiver else { return false };
    let unwrapped = crate::checkers::helpers::unwrap_smartcast(call.at(receiver));
    let non_fatal: &[ktrs_sema::hir::ConeDiagnosticId] = match &unwrapped.expr.kind {
        ExprKind::QualifiedAccess { resolved, .. } | ExprKind::Call { resolved, .. } | ExprKind::CallableReference { resolved, .. } | ExprKind::ComponentCall { resolved, .. } => {
            resolved.as_deref().map(|r| &r.non_fatal_diagnostics[..]).unwrap_or(&[])
        }
        ExprKind::ResolvedQualifier(q) => &q.non_fatal_diagnostics,
        _ => return false,
    };
    let Some(body) = call.arena.body_id() else { return false };
    let Some(symbol) = non_fatal.iter().find_map(|d| match ctx.bodies.cone(body, *d) {
        Some(ConeDiagnostic::NotFunctionAsOperator(s)) => Some(*s),
        _ => None,
    }) else {
        return false;
    };
    if unwrapped.ty().and_then(|t| t.class_id()).is_some_and(|c| c.short_name().as_str() == "iterator") {
        reporter.report(unwrapped.expr.source, "ITERATOR_MISSING", vec![]);
        return false;
    }
    // Not reported for an ambiguous operator.
    if callee_error(ctx, call, callee).is_some_and(|c| c.factory == "ASSIGN_OPERATOR_AMBIGUITY") {
        return false;
    }
    let (kind, rendered) = match symbol {
        ResolvedSymbol::Callable(c) => (if c.kind() == CallableKind::Property { "Property" } else { "Object" }, crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, crate::checkers::context::Sym::Callable(c))),
        ResolvedSymbol::Class(c) => ("Object", crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, crate::checkers::context::Sym::Class(c))),
        _ => return false,
    };
    // Reported on the callee reference of the call (the operator).
    let Some((_, source)) = callee_name_and_source(callee) else { return false };
    reporter.report(source, "NOT_FUNCTION_AS_OPERATOR", vec![kind.into(), rendered]);
    true
}

// ------------------------------------------------------------- FirAssignmentOperatorCallChecker

/// `FirAssignmentOperatorCallChecker`.
pub fn assignment_operator_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { callee, origin, .. } = &e.expr.kind else { return };
    if *origin != ktrs_sema::hir::CallOrigin::Operator {
        return;
    }
    let Some(function) = resolved_named_function(callee) else { return };
    // `FirOperationNameConventions.ASSIGNMENT_NAMES`
    let operator = match function.name().as_str() {
        "plusAssign" => "+=",
        "minusAssign" => "-=",
        "timesAssign" => "*=",
        "divAssign" => "/=",
        "remAssign" => "%=",
        _ => return,
    };
    let Some(t) = e.ty() else { return };
    if ktrs_sema::typesystem::type_utils::is_unit(fully_expanded(ctx, t)) {
        return;
    }
    reporter.report(e.expr.source, "ASSIGNMENT_OPERATOR_SHOULD_RETURN_UNIT", vec![symbol_renderer::symbol(ctx.r, ctx.session, Sym::Callable(function)), operator.into()]);
}

// ----------------------------------------------------------------------------- FirForLoopChecker

struct ForLoopFactories {
    ambiguity: &'static str,
    missing: &'static str,
    none_applicable: Option<&'static str>,
    nullable_receiver: Option<&'static str>,
}

/// The parts of a desugared `for` loop block (`statements[0]` is the `<iterator>` variable,
/// `statements[1]` the `while` loop over `hasNext()`).
struct ForLoop<'a> {
    iterator_call: ExprNode<'a>,
    /// `iteratorCall.explicitReceiver?.source ?: iteratorCall.source`: the loop range.
    range_source: Source,
    /// The `in` expression (the explicit receiver of the `iterator()` call).
    range: Option<ExprNode<'a>>,
    has_next_call: ExprNode<'a>,
    body: ExprNode<'a>,
}

fn for_loop<'a>(e: &ExprNode<'a>) -> Option<ForLoop<'a>> {
    if e.expr.source.kind != SrcKind::Desugared(Desugaring::DesugaredForLoop) {
        return None;
    }
    let ExprKind::Block { statements } = &e.expr.kind else { return None };
    let (Some(Stmt::Decl(iterator)), Some(Stmt::Expr(while_loop))) = (statements.first(), statements.get(1)) else { return None };
    let iterator = e.arena.decl(*iterator);
    let DeclKind::Property(p) = &iterator.kind else { return None };
    if iterator.source.kind != SrcKind::Desugared(Desugaring::DesugaredForLoop) {
        return None;
    }
    let ExprKind::While { condition, block, .. } = &e.at(*while_loop).expr.kind else { return None };
    let iterator_call = e.at(p.initializer?.root);
    let ExprKind::Call { explicit_receiver, .. } = &iterator_call.expr.kind else { return None };
    let range_source = explicit_receiver.map(|r| e.at(r).expr.source).filter(|s| !s.node.is_none()).unwrap_or(iterator_call.expr.source);
    let has_next_call = e.at(*condition);
    if !matches!(has_next_call.expr.kind, ExprKind::Call { .. }) {
        return None;
    }
    let range = explicit_receiver.map(|r| e.at(r));
    Some(ForLoop { iterator_call, range_source, range, has_next_call, body: e.at(*block) })
}

/// `FirForLoopChecker`.
pub fn for_loop_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(for_loop) = for_loop(e) else { return };
    let source = for_loop.range_source;
    let iterator = ForLoopFactories { ambiguity: "ITERATOR_AMBIGUITY", missing: "ITERATOR_MISSING", none_applicable: None, nullable_receiver: Some("ITERATOR_ON_NULLABLE") };
    if check_special_function_call(ctx, &for_loop.iterator_call, source, &iterator, reporter) {
        return;
    }
    let has_next = ForLoopFactories { ambiguity: "HAS_NEXT_FUNCTION_AMBIGUITY", missing: "HAS_NEXT_MISSING", none_applicable: Some("HAS_NEXT_FUNCTION_NONE_APPLICABLE"), nullable_receiver: None };
    check_special_function_call(ctx, &for_loop.has_next_call, source, &has_next, reporter);

    let ExprKind::Block { statements } = &for_loop.body.expr.kind else { return };
    let Some(Stmt::Decl(loop_parameter)) = statements.first() else { return };
    let parameter = e.arena.decl(*loop_parameter);
    let DeclKind::Property(p) = &parameter.kind else { return };
    let Some(next_call) = p.initializer.map(|c| e.at(c.root)) else { return };
    if next_call.expr.source.kind != SrcKind::Desugared(Desugaring::DesugaredForLoop) || !matches!(next_call.expr.kind, ExprKind::Call { .. }) {
        return;
    }
    let next = ForLoopFactories { ambiguity: "NEXT_AMBIGUITY", missing: "NEXT_MISSING", none_applicable: Some("NEXT_NONE_APPLICABLE"), nullable_receiver: None };
    check_special_function_call(ctx, &next_call, source, &next, reporter);

    // `loopParameterSource.valOrVarKeyword`
    let parameter_source = parameter.source;
    if !parameter_source.node.is_none() {
        let node = NodeId(parameter_source.node.0);
        if let Some(keyword) = ctx.tree.children(node).find(|c| matches!(ctx.tree.kind(*c), SyntaxKind::VAL_KEYWORD | SyntaxKind::VAR_KEYWORD)) {
            let text = if ctx.tree.kind(keyword) == SyntaxKind::VAL_KEYWORD { "val" } else { "var" };
            reporter.report(parameter_source, "VAL_OR_VAR_ON_LOOP_PARAMETER", vec![text.into()]);
        }
    }
}

/// `checkSpecialFunctionCall`: whether the call has an error.
fn check_special_function_call(ctx: &CheckerContext<'_>, call: &ExprNode<'_>, source: Source, factories: &ForLoopFactories, reporter: &mut Reporter<'_>) -> bool {
    let Some(callee) = callee_of(&call.expr.kind) else { return false };
    if !is_error_reference(callee) {
        if let Some(function) = resolved_named_function(callee) {
            if !symbol_renderer::callable_status(ctx.r, function).has(sf::OPERATOR) {
                reporter.report(source, "OPERATOR_MODIFIER_REQUIRED", vec![symbol_renderer::symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(function))]);
            }
        }
        return false;
    }
    let Some(error) = callee_error(ctx, call, callee).and_then(|c| c.convention.as_deref()) else { return true };
    match error {
        ConventionCallError::Ambiguity { is_success, candidates } => {
            let factory = match factories.none_applicable {
                Some(none_applicable) if !*is_success => none_applicable,
                _ => factories.ambiguity,
            };
            reporter.report(source, factory, vec![candidates.clone()]);
        }
        ConventionCallError::UnresolvedName => reporter.report(source, factories.missing, vec![]),
        ConventionCallError::InapplicableWrongReceiver { candidates } => match factories.none_applicable {
            Some(none_applicable) => reporter.report(source, none_applicable, vec![candidates.clone()]),
            // Only `iterator()` has no NONE_APPLICABLE factory.
            None => reporter.report(source, factories.missing, vec![]),
        },
        ConventionCallError::InapplicableCandidate { candidate, problems, .. } => {
            for problem in problems {
                match problem {
                    InapplicableCandidateProblem::UnsafeReceiver(actual_type) => {
                        match (factories.nullable_receiver, factories.none_applicable) {
                            (Some(nullable_receiver), _) => reporter.report(source, nullable_receiver, vec![render_type(*actual_type)]),
                            (None, Some(none_applicable)) => reporter.report(source, none_applicable, vec![candidate.clone()]),
                            (None, None) => unreachable!("a for-loop convention has a nullable receiver or a none-applicable factory"),
                        }
                        return true;
                    }
                    InapplicableCandidateProblem::NonOperator(function) => reporter.report(source, "OPERATOR_MODIFIER_REQUIRED", vec![function.clone()]),
                }
            }
        }
        ConventionCallError::HiddenCandidate | ConventionCallError::Visibility { .. } | ConventionCallError::Other => {}
    }
    true
}

// ------------------------------------------------------------ FirDestructuringDeclarationChecker

/// What a positional destructuring declaration destructures
/// (`originalDestructuringDeclarationOrInitializer`).
struct Destructured {
    /// The initializer of `val (a, b) = initializer`, the range of `for ((a, b) in range)`, the
    /// parameter of `{ (a, b) -> }`.
    source: Source,
    /// The type of the destructured variable.
    ty: TypeId,
    /// `originalDestructuringDeclaration is FirValueParameter`.
    is_value_parameter: bool,
}

/// `FirDestructuringDeclarationChecker`, over the statements of a block: the variable holding the
/// destructured value (`<destruct>`) followed by its entries, or the entries of the destructured
/// parameters of a lambda.
pub fn destructuring_declaration_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Block { statements } = &e.expr.kind else { return };
    // The last variable that is not an entry (the container of the entries following it), and
    // what it destructures once an entry asked for it.
    let mut last_variable: Option<DeclId> = None;
    let mut container: Option<(DeclId, CallableSymbol, Option<Destructured>)> = None;
    for statement in statements.iter() {
        let Stmt::Decl(id) = statement else { continue };
        let decl = e.arena.decl(*id);
        let DeclKind::Property(p) = &decl.kind else { continue };
        let is_entry = !decl.source.node.is_none() && ctx.tree.kind(NodeId(decl.source.node.0)) == SyntaxKind::DESTRUCTURING_DECLARATION_ENTRY;
        let initializer = p.initializer.map(|c| e.at(c.root));
        if is_entry && initializer.is_some_and(|i| matches!(i.expr.kind, ExprKind::ComponentCall { .. } | ExprKind::QualifiedAccess { .. })) {
            if let Some(container) = last_variable {
                check_full_form_language_feature(ctx, NodeId(decl.source.node.0), e.arena.decl(container).source, reporter);
            }
        }
        let component_call = initializer.filter(|i| matches!(i.expr.kind, ExprKind::ComponentCall { .. }));
        let Some(component_call) = component_call else {
            if is_entry {
                continue;
            }
            // `val (...) = initializer`: `checkInitializer`.
            if is_missing_initializer(e, p) && !decl.source.node.is_none() && ctx.tree.kind(NodeId(decl.source.node.0)) == SyntaxKind::DESTRUCTURING_DECLARATION {
                reporter.report(decl.source, "INITIALIZER_REQUIRED_FOR_DESTRUCTURING_DECLARATION", vec![]);
            }
            last_variable = Some(*id);
            continue;
        };
        let ExprKind::ComponentCall { callee, receiver, .. } = &component_call.expr.kind else { continue };
        if decl.source.node.is_none() || ctx.tree.kind(NodeId(decl.source.node.0)) != SyntaxKind::DESTRUCTURING_DECLARATION_ENTRY {
            continue;
        }
        // The initializer is a component call, so the destructuring is positional: `(a = b)` is
        // the name-based short form (EnableNameBasedDestructuringShortForm, `sinceVersion = null`,
        // `-Xname-based-destructuring=complete`).
        let entry_node = NodeId(decl.source.node.0);
        if let Some(eq) = ctx.tree.children(entry_node).find(|c| ctx.tree.kind(*c) == SyntaxKind::EQ) {
            let message = crate::checkers::declaration::operator_modifier::unsupported_feature_message_of(
                "EnableNameBasedDestructuringShortForm",
                None,
                Some("-Xname-based-destructuring=complete"),
            );
            reporter.report(ktrs_sema::hir::Source::real(ktrs_sema::hir::Src(eq.0)), "UNSUPPORTED_FEATURE", vec![message]);
        }
        let Some(destructured_variable) = crate::checkers::helpers::resolved_callable(&e.at(*receiver)) else { continue };
        if container.as_ref().is_none_or(|(id, _, _)| Some(*id) != last_variable) {
            container = last_variable.and_then(|id| match ctx.symbol_of(e.arena, id) {
                Some(Sym::Callable(symbol)) => Some((id, symbol, container_variable(ctx, e, id, symbol))),
                _ => None,
            });
        }
        let lambda_parameter;
        let destructured = match &container {
            Some((_, symbol, destructured)) if *symbol == destructured_variable => destructured.as_ref(),
            _ => {
                lambda_parameter = destructured_lambda_parameter(ctx, destructured_variable);
                lambda_parameter.as_ref()
            }
        };
        let Some(destructured) = destructured else { continue };
        check_entry(ctx, e, *id, &component_call, callee, destructured, reporter);
    }
}

/// `checkFullFormLanguageFeature` of an entry in `ParensFull` syntax (`(val a = x)`: a `val` or
/// `var` in the entry, no `[` in the destructuring declaration).
fn check_full_form_language_feature(ctx: &CheckerContext<'_>, entry: NodeId, container: ktrs_sema::hir::Source, reporter: &mut Reporter<'_>) {
    let feature = ktrs_sema::typesystem::LanguageFeature::NameBasedDestructuring;
    if ctx.language().supports(feature) {
        return;
    }
    let square_brackets = !container.node.is_none() && {
        let node = NodeId(container.node.0);
        ctx.tree.kind(node) == SyntaxKind::DESTRUCTURING_DECLARATION && ctx.tree.first_child_of_kind(node, SyntaxKind::LBRACKET).is_some()
    };
    if square_brackets {
        return;
    }
    if let Some(keyword) = ctx.tree.children(entry).find(|c| matches!(ctx.tree.kind(*c), SyntaxKind::VAL_KEYWORD | SyntaxKind::VAR_KEYWORD)) {
        let message = crate::checkers::declaration::operator_modifier::unsupported_feature_message(feature);
        reporter.report(ktrs_sema::hir::Source::real(ktrs_sema::hir::Src(keyword.0)), "UNSUPPORTED_FEATURE", vec![message]);
    }
}

/// `isMissingInitializer`: no initializer, or the error expression of a syntax error.
fn is_missing_initializer(block: &ExprNode<'_>, p: &ktrs_sema::hir::PropertyDecl) -> bool {
    p.initializer.map(|c| block.at(c.root)).is_none_or(|i| is_syntax_error(&i))
}

fn is_syntax_error(e: &ExprNode<'_>) -> bool {
    matches!(&e.expr.kind, ExprKind::Error { diagnostic, .. } if diagnostic.kind == ktrs_sema::hir::DiagnosticKind::Syntax)
}

/// What the variable `id` holding a destructured value destructures (`val (a, b) = initializer`
/// or the parameter of a `for` loop): `None` when its initializer is missing.
fn container_variable(ctx: &CheckerContext<'_>, block: &ExprNode<'_>, id: DeclId, symbol: CallableSymbol) -> Option<Destructured> {
    let DeclKind::Property(p) = &block.arena.decl(id).kind else { return None };
    let ty = symbol.data().return_type.get().copied();
    if p.is_for_loop_parameter {
        // `for ((entry, ...) in range)`: the range (the explicit receiver of the `iterator()`
        // call) is what upstream reports on and tests with `isMissingInitializer`
        // (`for ((a, b)) {}` gets no component diagnostics); the type is the loop variable's
        // (kotlinc 2.4.21: "destructuring of type 'String'" for a `List<String>` range).
        let range = enclosing_for_loop_range(ctx, block)?;
        if is_syntax_error(&range) {
            return None;
        }
        let source = Some(range.expr.source).filter(|s| !s.node.is_none()).or_else(|| Some(block.at(p.initializer?.root).expr.source))?;
        return Some(Destructured { source, ty: ty?, is_value_parameter: false });
    }
    if is_missing_initializer(block, p) {
        return None;
    }
    Some(Destructured { source: block.at(p.initializer?.root).expr.source, ty: ty?, is_value_parameter: false })
}

/// The range of the `for` loop whose body block is `block` (the block of the loop's `while`).
fn enclosing_for_loop_range<'a>(ctx: &CheckerContext<'_>, block: &ExprNode<'a>) -> Option<ExprNode<'a>> {
    // `containing_exprs`: ..., the desugared `for` block, its `while` loop, `block`.
    let n = ctx.containing_exprs.len();
    let for_block = *ctx.containing_exprs.get(n.checked_sub(3)?)?;
    let for_loop = for_loop(&block.at(for_block))?;
    if for_loop.body.id != block.id {
        return None;
    }
    for_loop.range
}

/// The destructured parameter `parameter` of the lambda whose body is being checked.
fn destructured_lambda_parameter(ctx: &CheckerContext<'_>, parameter: CallableSymbol) -> Option<Destructured> {
    let function = ctx.containing_declarations.last()?;
    let DeclKind::AnonymousFunction(f) = &function.decl.kind else { return None };
    let declaration = f.value_parameters.iter().copied().find(|p| ctx.symbol_of(function.arena, *p) == Some(Sym::Callable(parameter)))?;
    let source = function.arena.decl(declaration).source;
    let ty = parameter.data().return_type.get().copied()?;
    Some(Destructured { source, ty, is_value_parameter: true })
}

/// The checks of one `val (entry, ...)` entry: `reportGivenDiagnostic` and
/// `checkComponentTypeMismatch`.
fn check_entry(ctx: &CheckerContext<'_>, block: &ExprNode<'_>, entry: DeclId, component_call: &ExprNode<'_>, callee: &Reference, destructured: &Destructured, reporter: &mut Reporter<'_>) {
    if destructured.source.node.is_none() {
        return;
    }
    let entry_source = block.arena.decl(entry).source;
    let Some((name, _)) = callee_name_and_source(callee) else { return };
    let name = name.as_str().to_string();
    let missing = |reporter: &mut Reporter<'_>| reporter.report(destructured.source, "COMPONENT_FUNCTION_MISSING", vec![name.clone(), render_type(destructured.ty)]);
    if let Some(error) = callee_error(ctx, component_call, callee) {
        match error.convention.as_deref() {
            Some(ConventionCallError::UnresolvedName | ConventionCallError::HiddenCandidate | ConventionCallError::InapplicableWrongReceiver { .. }) => missing(reporter),
            Some(ConventionCallError::Ambiguity { is_success: true, candidates }) => {
                reporter.report(destructured.source, "COMPONENT_FUNCTION_AMBIGUITY", vec![name.clone(), candidates.clone(), render_type(destructured.ty)]);
            }
            Some(ConventionCallError::Ambiguity { is_success: false, .. }) => missing(reporter),
            // `is ConeConstraintSystemHasContradiction`: COMPONENT_FUNCTION_MISSING when the
            // component has an error type (`operator fun <T> X.component1(): T`), else nothing.
            Some(ConventionCallError::InapplicableCandidate { system_has_contradiction: true, .. }) => {
                if component_call.ty().is_some_and(|t| t.is_error()) {
                    missing(reporter);
                }
            }
            Some(ConventionCallError::InapplicableCandidate { .. }) if fully_expanded(ctx, destructured.ty).is_marked_nullable() => {
                reporter.report(destructured.source, "COMPONENT_FUNCTION_ON_NULLABLE", vec![name.clone(), render_type(destructured.ty)]);
            }
            Some(ConventionCallError::Visibility { args }) => reporter.report(entry_source, "INVISIBLE_REFERENCE", args.clone()),
            // `reportDefaultDiagnostics`: `diagnostic.toFirDiagnostics(session, componentCall.source, null)`.
            Some(ConventionCallError::InapplicableCandidate { .. } | ConventionCallError::Other) | None => {
                reporter.diagnostics.extend(error.default_diagnostics.iter().cloned());
            }
        }
    }
    // `checkComponentTypeMismatch`
    let Some(component_type) = component_call.ty() else { return };
    let Some(expected_type) = (match ctx.symbol_of(block.arena, entry) {
        Some(Sym::Callable(c)) => c.data().return_type.get().copied(),
        _ => None,
    }) else {
        return;
    };
    if !is_subtype_of(ctx, component_type, expected_type) {
        let source = if destructured.is_value_parameter { entry_source } else { destructured.source };
        let [actual, expected] = render_types([component_type, expected_type]);
        reporter.report(source, "COMPONENT_FUNCTION_RETURN_TYPE_MISMATCH", vec![name, actual, expected]);
    }
}
