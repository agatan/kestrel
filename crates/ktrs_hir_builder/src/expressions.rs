//! Expressions and statements.
//!
//! Port of the expression visitors of PsiRawFirBuilder.kt and of the expression helpers of
//! AbstractRawFirBuilder.kt, ConversionUtils.kt and PsiConversionUtils.kt
//! (compiler/fir/raw-fir/) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::*;
use ktrs_sema::name::Name;
use ktrs_syntax::ast::*;
use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::NodeId;

use crate::literals::escaped_string_to_character;
use crate::types::safe_name;
use crate::{names, ArenaKey, Builder, DeclLoc, Fir, FunctionTarget, LoopTargetEntry};

/// `DestructuringKind`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DestructuringKind {
    NameBased,
    PositionalWithSquareBrackets,
    PositionalWithParentheses,
}

/// `ValueParameterDeclaration`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ValueParameterDeclaration {
    Function,
    Catch,
    PrimaryConstructor,
    Setter,
    Lambda,
    ContextParameter,
}

impl ValueParameterDeclaration {
    pub fn should_explicit_parameter_type_be_present(self) -> bool {
        matches!(self, Self::Function | Self::Catch | Self::PrimaryConstructor | Self::ContextParameter)
    }
    pub fn is_annotation_owner(self) -> bool {
        matches!(self, Self::Function | Self::ContextParameter)
    }
}

/// `FirOperation` of assignments.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AssignOp {
    Assign,
    Augmented(AugmentedOperator),
}

/// Whether the FIR element is a `FirExpression` (loops, assignments and declarations are only
/// statements).
fn is_fir_expression_kind(kind: &ExprKind) -> bool {
    !matches!(
        kind,
        ExprKind::Assignment { .. }
            | ExprKind::AugmentedAssignment { .. }
            | ExprKind::IndexedAccessAugmentedAssignment { .. }
            | ExprKind::While { .. }
            | ExprKind::DoWhile { .. }
    )
}

impl Builder<'_> {
    // ======================================================================= dispatch

    /// `convertElement(element)`: the visitor dispatch.
    pub(crate) fn convert_element(&mut self, n: NodeId) -> Option<Fir> {
        let t = self.t;
        Some(match t.kind(n) {
            CLASS | OBJECT_DECLARATION | ENUM_ENTRY => Fir::Decl(self.visit_class_or_object(KtClassOrObject(n))),
            FUN => self.visit_named_function(KtNamedFunction(n)),
            PROPERTY => Fir::Decl(self.visit_property(KtProperty(n))),
            TYPEALIAS => Fir::Decl(self.visit_type_alias(KtTypeAlias(n))),
            DESTRUCTURING_DECLARATION => Fir::Expr(self.visit_destructuring_declaration(KtDestructuringDeclaration(n))),
            LAMBDA_EXPRESSION => Fir::Expr(self.visit_lambda_expression(KtLambdaExpression(n))),
            OBJECT_LITERAL => Fir::Expr(self.visit_object_literal_expression(KtObjectLiteralExpression(n))),
            BLOCK => Fir::Expr(self.visit_block_expression(KtBlockExpression(n))),
            REFERENCE_EXPRESSION | OPERATION_REFERENCE | LABEL | ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION => {
                Fir::Expr(self.visit_simple_name_expression(KtSimpleNameExpression(n)))
            }
            NULL | BOOLEAN_CONSTANT | FLOAT_CONSTANT | CHARACTER_CONSTANT | INTEGER_CONSTANT => {
                Fir::Expr(self.generate_constant_expression_by_literal(n))
            }
            STRING_TEMPLATE => Fir::Expr(self.visit_string_template_expression(KtStringTemplateExpression(n))),
            RETURN => Fir::Expr(self.visit_return_expression(KtReturnExpression(n))),
            TRY => Fir::Expr(self.visit_try_expression(KtTryExpression(n))),
            IF => Fir::Expr(self.visit_if_expression(KtIfExpression(n))),
            WHEN => Fir::Expr(self.visit_when_expression(KtWhenExpression(n))),
            DO_WHILE => Fir::Expr(self.visit_do_while_expression(KtLoopExpression(n))),
            WHILE => Fir::Expr(self.visit_while_expression(KtLoopExpression(n))),
            FOR => Fir::Expr(self.visit_for_expression(KtLoopExpression(n))),
            BREAK | CONTINUE => Fir::Expr(self.visit_break_or_continue(n)),
            BINARY_EXPRESSION => Fir::Expr(self.visit_binary_expression(KtBinaryExpression(n))),
            BINARY_WITH_TYPE => Fir::Expr(self.visit_binary_with_type_rhs_expression(KtBinaryExpressionWithTypeRHS(n))),
            IS_EXPRESSION => Fir::Expr(self.visit_is_expression(KtIsExpression(n))),
            PREFIX_EXPRESSION | POSTFIX_EXPRESSION => Fir::Expr(self.visit_unary_expression(KtUnaryExpression(n))),
            CALL_EXPRESSION => Fir::Expr(self.visit_call_expression(KtCallExpression(n))),
            ARRAY_ACCESS_EXPRESSION => Fir::Expr(self.visit_array_access_expression(KtArrayAccessExpression(n))),
            DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION | ERROR_SAFE_ACCESS_EXPRESSION => {
                Fir::Expr(self.visit_qualified_expression(KtQualifiedExpression(n)))
            }
            THIS_EXPRESSION => Fir::Expr(self.visit_this_expression(KtThisExpression(n))),
            SUPER_EXPRESSION => Fir::Expr(self.visit_super_expression(KtSuperExpression(n))),
            PARENTHESIZED => Fir::Expr(self.visit_parenthesized_expression(KtParenthesizedExpression(n))),
            LABELED_EXPRESSION => return self.visit_labeled_expression(KtLabeledExpression(n)),
            ANNOTATED_EXPRESSION => return self.visit_annotated_expression(KtAnnotatedExpression(n)),
            THROW => Fir::Expr(self.visit_throw_expression(KtThrowExpression(n))),
            CLASS_LITERAL_EXPRESSION => Fir::Expr(self.visit_class_literal_expression(KtDoubleColonExpression(n))),
            CALLABLE_REFERENCE_EXPRESSION => Fir::Expr(self.visit_callable_reference_expression(KtDoubleColonExpression(n))),
            COLLECTION_LITERAL_EXPRESSION => Fir::Expr(self.visit_collection_literal_expression(KtCollectionLiteralExpression(n))),
            // `visitTypeParameter` throws in FIR; type parameters never appear as statements.
            TYPE_PARAMETER => return None,
            // Other `KtExpression`s (`visitExpression`): an expression stub.
            k if is_expression_kind(k) => {
                let source = self.src(n);
                Fir::Expr(self.expr(source, ExprKind::Stub))
            }
            // Non-expression elements (`visitKtElement`).
            _ => return None,
        })
    }

    // ======================================================================= expression helpers

    fn is_fir_expression(&self, fir: Fir) -> bool {
        match fir {
            Fir::Expr(e) => is_fir_expression_kind(&self.e(e).kind),
            Fir::Decl(_) => false,
        }
    }

    /// `FirExpression.isStatementLikeExpression`.
    pub(crate) fn is_statement_like_expression(&self, e: ExprId) -> bool {
        match &self.e(e).kind {
            ExprKind::Call { origin: CallOrigin::Operator, callee: Reference::Named { name, .. }, .. } => {
                let n = name.as_str();
                matches!(n, "set" | "plusAssign" | "minusAssign" | "timesAssign" | "divAssign" | "modAssign" | "remAssign")
            }
            ExprKind::Block { statements } => match statements.last() {
                Some(Stmt::Expr(last)) => {
                    self.e(*last).source.kind == SrcKind::Desugared(Desugaring::ImplicitUnitIndexedAssignmentCoercion)
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// `FirExpression.isArraySet`.
    fn is_array_set(&self, e: ExprId) -> bool {
        matches!(
            &self.e(e).kind,
            ExprKind::Call { origin: CallOrigin::Operator, callee: Reference::Named { name, .. }, .. } if name.as_str() == "set"
        )
    }

    /// `KtElement?.toFirExpression(errorReason, sourceWhenInvalidExpression)`.
    pub(crate) fn to_fir_expression(&mut self, element: Option<NodeId>, error_reason: &str, source_when_invalid: NodeId) -> ExprId {
        self.to_fir_expression_with(element, source_when_invalid, |b, e| !b.is_statement_like_expression(e), |missing| {
            if missing {
                Diagnostic::syntax(error_reason)
            } else {
                Diagnostic::new(DiagnosticKind::ExpressionExpected, error_reason)
            }
        })
    }

    /// `KtElement.toFirExpression(errorReason)` (the element is the source when invalid).
    pub(crate) fn to_fir_expression_self(&mut self, element: NodeId, error_reason: &str) -> ExprId {
        self.to_fir_expression(Some(element), error_reason, element)
    }

    /// `KtElement?.toFirExpression(sourceWhenInvalidExpression, isValidExpression, diagnosticFn)`.
    pub(crate) fn to_fir_expression_with(
        &mut self,
        element: Option<NodeId>,
        source_when_invalid: NodeId,
        is_valid_expression: impl Fn(&Self, ExprId) -> bool,
        diagnostic_fn: impl Fn(bool) -> Diagnostic,
    ) -> ExprId {
        let Some(element) = element else {
            let source = self.fake(source_when_invalid, Desugaring::ErrorExpression);
            return self.error_expr(source, diagnostic_fn(true));
        };
        let fir = self.convert_element(element);
        match fir {
            Some(Fir::Expr(e)) if self.is_fir_expression(Fir::Expr(e)) => {
                if is_valid_expression(self, e) {
                    self.check_selector_invariant(element, e)
                } else {
                    let source = self.e(e).source.real_element();
                    let source = if source.node.is_none() { self.fake(source_when_invalid, Desugaring::ErrorExpression) } else { source };
                    self.expr(source, ExprKind::Error { diagnostic: diagnostic_fn(false), expression: None, non_expression: Some(Stmt::Expr(e)) })
                }
            }
            other => {
                let (source, non_expression) = match other {
                    Some(Fir::Expr(e)) => (self.e(e).source.real_element(), Some(Stmt::Expr(e))),
                    Some(Fir::Decl(d)) => (self.d(d).source.real_element(), Some(Stmt::Decl(d))),
                    None => (Source::NONE, None),
                };
                let source = if source.node.is_none() { self.src(element) } else { source };
                self.expr(source, ExprKind::Error { diagnostic: diagnostic_fn(other.is_none()), expression: None, non_expression })
            }
        }
    }

    /// `checkSelectorInvariant`.
    fn check_selector_invariant(&mut self, element: NodeId, result: ExprId) -> ExprId {
        let t = self.t;
        let call_callee = if t.kind(element) == CALL_EXPRESSION {
            KtCallExpression(element).callee_expression(t).map(|c| c.unwrap_parentheses_labels_and_annotations(t))
        } else {
            None
        };
        let is_name_reference = t.kind(element) == REFERENCE_EXPRESSION;
        let is_call_with_non_lambda_callee =
            t.kind(element) == CALL_EXPRESSION && call_callee.is_none_or(|c| t.kind(c.0) != LAMBDA_EXPRESSION);
        let is_selector = KtExpression::cast(t, element).and_then(|e| e.qualified_expression_for_selector(t)).is_some();
        if is_name_reference || is_call_with_non_lambda_callee || !is_selector {
            return result;
        }
        let source = call_callee.map(|c| self.src(c.0)).unwrap_or_else(|| self.src(element));
        let kind = if call_callee.is_none() { DiagnosticKind::IllegalSelector } else { DiagnosticKind::NoReceiverAllowed };
        self.expr(
            source,
            ExprKind::Error {
                diagnostic: Diagnostic::new(kind, "The expression cannot be a selector (occur after a dot)"),
                expression: Some(result),
                non_expression: None,
            },
        )
    }

    /// `KtExpression.toFirStatement(errorReasonLazy)`.
    pub(crate) fn to_fir_statement(&mut self, n: NodeId, error_reason: impl FnOnce() -> String) -> Fir {
        match self.convert_element(n) {
            Some(f) => f,
            None => {
                let source = self.src(n);
                Fir::Expr(self.error_expr(source, Diagnostic::syntax(error_reason())))
            }
        }
    }

    /// A `Code` for an expression of the current body arena.
    pub(crate) fn code_here(&mut self, root: ExprId) -> Code {
        match self.key {
            ArenaKey::Body(body) => Code { body, root },
            // Expressions are only built inside bodies; keep the invariant without panicking.
            ArenaKey::File => self.with_body(|b| b.error_expr(Source::NONE, Diagnostic::syntax("Expression outside of a body"))),
        }
    }

    fn set_explicit_receiver(&mut self, e: ExprId, receiver: ExprId) {
        match &mut self.e_mut(e).kind {
            ExprKind::QualifiedAccess { explicit_receiver, .. }
            | ExprKind::Call { explicit_receiver, .. }
            | ExprKind::CallableReference { explicit_receiver, .. } => *explicit_receiver = Some(receiver),
            _ => {}
        }
    }

    fn explicit_receiver_of(&self, e: ExprId) -> Option<ExprId> {
        match &self.e(e).kind {
            ExprKind::QualifiedAccess { explicit_receiver, .. }
            | ExprKind::Call { explicit_receiver, .. }
            | ExprKind::CallableReference { explicit_receiver, .. } => *explicit_receiver,
            _ => None,
        }
    }

    fn is_qualified_access(&self, e: ExprId) -> bool {
        matches!(self.e(e).kind, ExprKind::QualifiedAccess { .. } | ExprKind::Call { .. } | ExprKind::CallableReference { .. })
    }

    fn is_implicit_invoke(&self, e: ExprId) -> bool {
        matches!(self.e(e).kind, ExprKind::Call { is_implicit_invoke: true, .. })
    }

    /// `KtSourceElement.isChildInParentheses()`.
    fn is_child_in_parentheses(&self, source: Source) -> bool {
        if source.node.is_none() {
            return false;
        }
        self.t.parent(NodeId(source.node.0)).is_some_and(|p| self.t.kind(p) == PARENTHESIZED)
    }

    /// `pullUpSafeCallIfNecessary`: turns `a?.b.f(...)` into `a?.{ b.f(...) }`.
    pub(crate) fn pull_up_safe_call_if_necessary(&mut self, e: ExprId) -> ExprId {
        let receiver = match &self.e(e).kind {
            ExprKind::IncrementDecrement { expression, .. } => Some(*expression),
            _ => self.explicit_receiver_of(e),
        };
        let Some(safe_call) = receiver else { return e };
        let ExprKind::SafeCall { selector, .. } = self.e(safe_call).kind else { return e };
        if self.is_child_in_parentheses(self.e(safe_call).source) {
            return e;
        }
        match &mut self.e_mut(e).kind {
            ExprKind::IncrementDecrement { expression, .. } => *expression = selector,
            _ => self.set_explicit_receiver(e, selector),
        }
        if let ExprKind::SafeCall { selector, .. } = &mut self.e_mut(safe_call).kind {
            *selector = e;
        }
        safe_call
    }

    /// `buildPossiblyUnderSafeCall`.
    fn build_possibly_under_safe_call(
        &mut self,
        receiver: ExprId,
        is_receiver_wrapped_with_parentheses: bool,
        build_selector: impl FnOnce(&mut Self, ExprId) -> ExprId,
    ) -> ExprId {
        if let ExprKind::SafeCall { selector, .. } = self.e(receiver).kind {
            if !is_receiver_wrapped_with_parentheses {
                let new_selector = build_selector(self, selector);
                if let ExprKind::SafeCall { selector, .. } = &mut self.e_mut(receiver).kind {
                    *selector = new_selector;
                }
                return receiver;
            }
        }
        build_selector(self, receiver)
    }

    /// `generateResolvedAccessExpression(source, variable)`.
    pub(crate) fn generate_resolved_access_expression(&mut self, source: Source, variable: DeclLoc) -> ExprId {
        let name = self.decl_name(variable);
        let target = self.decl_ref(variable);
        self.expr(source, ExprKind::QualifiedAccess { callee: Reference::Resolved { name, target, source }, explicit_receiver: None, type_arguments: Vec::new().into(), resolved: None })
    }

    pub(crate) fn decl_name(&self, loc: DeclLoc) -> Name {
        if loc.key == self.key {
            self.d(loc.id).name
        } else {
            self.arena_decl(loc).name
        }
    }

    /// `generateTemporaryVariable`.
    pub(crate) fn generate_temporary_variable(
        &mut self,
        source: Source,
        name: Name,
        initializer: ExprId,
        type_ref: Option<TypeRefId>,
        annotations: Vec<ExprId>,
    ) -> DeclId {
        let return_type = match type_ref {
            Some(t) => t,
            None => self.implicit_type(),
        };
        let initializer = self.code_here(initializer);
        self.decl(Decl {
            source,
            name,
            origin: DeclOrigin::Source,
            modifiers: Modifiers(Modifiers::LOCAL | Modifiers::FINAL),
            annotations: annotations.into(),
            kind: DeclKind::Property(local_property(return_type, Some(initializer), false)),
        })
    }

    /// `createConventionCall`.
    fn create_convention_call(
        &mut self,
        receiver: ExprId,
        operation_reference_source: Source,
        base_source: Source,
        argument: ExprId,
        name: Name,
    ) -> ExprId {
        self.call(base_source, Reference::Named { name, source: operation_reference_source }, Some(receiver), vec![positional(self.e(argument).source, argument)], CallOrigin::Operator)
    }

    pub(crate) fn call(&mut self, source: Source, callee: Reference, receiver: Option<ExprId>, arguments: Vec<Argument>, origin: CallOrigin) -> ExprId {
        self.expr(
            source,
            ExprKind::Call { callee, explicit_receiver: receiver, type_arguments: Vec::new().into(), arguments: arguments.into(), origin, is_implicit_invoke: false, is_call_with_explicit_receiver: false, resolved: None },
        )
    }

    /// `generateContainsOperation`.
    fn generate_contains_operation(
        &mut self,
        receiver: ExprId,
        argument: ExprId,
        inverted: bool,
        base_source: Source,
        operation_reference_source: Source,
    ) -> ExprId {
        let result_reference_source =
            if inverted { operation_reference_source.with_kind(Desugaring::DesugaredInvertedContains) } else { operation_reference_source };
        let contains_call = self.create_convention_call(receiver, result_reference_source, base_source, argument, *names::CONTAINS);
        if !inverted {
            return contains_call;
        }
        self.call(
            base_source.with_kind(Desugaring::DesugaredInvertedContains),
            Reference::Named { name: *names::NOT, source: result_reference_source },
            Some(contains_call),
            Vec::new(),
            CallOrigin::Operator,
        )
    }

    /// `generateLazyLogicalOperation`.
    fn generate_lazy_logical_operation(&mut self, left: ExprId, right: ExprId, is_and: bool, source: Source) -> ExprId {
        self.expr(source, ExprKind::BooleanOperator { is_and, left, right })
    }

    /// `buildBalancedOrExpressionTree`.
    fn build_balanced_or_expression_tree(&mut self, conditions: &[ExprId]) -> ExprId {
        if conditions.len() == 1 {
            return conditions[0];
        }
        let middle = conditions.len() / 2;
        let left = self.build_balanced_or_expression_tree(&conditions[..middle]);
        let right = self.build_balanced_or_expression_tree(&conditions[middle..]);
        let base = if self.e(left).source.node.is_none() { self.e(right).source } else { self.e(left).source };
        self.generate_lazy_logical_operation(left, right, false, base.with_kind(Desugaring::WhenCondition))
    }

    /// `guardedBy`.
    fn guarded_by(&mut self, condition: ExprId, guard: Option<ExprId>) -> ExprId {
        match guard {
            None => condition,
            Some(g) => {
                let base = if self.e(condition).source.node.is_none() { self.e(g).source } else { self.e(condition).source };
                self.generate_lazy_logical_operation(condition, g, true, base.with_kind(Desugaring::WhenCondition))
            }
        }
    }

    pub(crate) fn unit_expression(&mut self, source: Source) -> ExprId {
        self.expr(source, ExprKind::Unit)
    }

    pub(crate) fn block(&mut self, source: Source, statements: Vec<Stmt>) -> ExprId {
        self.expr(source, ExprKind::Block { statements: statements.into() })
    }

    /// `FirSingleExpressionBlock(statement)`.
    pub(crate) fn single_expression_block(&mut self, statement: Fir) -> ExprId {
        let src = match statement {
            Fir::Expr(e) => self.e(e).source,
            Fir::Decl(d) => self.d(d).source,
        };
        self.block(src.with_kind(Desugaring::SingleExpressionBlock), vec![statement.stmt()])
    }

    // ======================================================================= returns

    /// `FirExpression.toReturn(baseSource, labelName, fromKtReturnExpression)`.
    pub(crate) fn to_return(&mut self, result: ExprId, base_source: Source, label_name: Option<Name>, from_kt_return_expression: bool) -> ExprId {
        let source = if from_kt_return_expression {
            base_source.real_element()
        } else {
            base_source.with_kind(Desugaring::ImplicitReturnFromExpressionBody)
        };
        let target = match label_name {
            None => match self.ctx.fir_function_targets.iter().rev().find(|t| !t.is_lambda).copied() {
                Some(t) => self.function_target_ref(t),
                None => ReturnTarget::Error(DiagnosticKind::ReturnNotAllowed),
            },
            Some(label) => match self.ctx.fir_function_targets.iter().rev().find(|t| t.label_name == Some(label)).copied() {
                Some(t) => self.function_target_ref(t),
                None => {
                    if self.ctx.fir_labels.iter().any(|l| l.name == label) {
                        ReturnTarget::Error(DiagnosticKind::NotAFunctionLabel)
                    } else {
                        ReturnTarget::Error(DiagnosticKind::UnresolvedLabel)
                    }
                }
            },
        };
        self.expr(source, ExprKind::Return { target, result })
    }

    pub(crate) fn function_target_ref(&self, t: FunctionTarget) -> ReturnTarget {
        let r = self.decl_ref(t.decl);
        // The declaration's kind is only set once its body is built.
        if t.is_anonymous {
            ReturnTarget::AnonymousFunction(r)
        } else {
            ReturnTarget::Function(r)
        }
    }

    // ======================================================================= blocks

    /// `KtExpression?.toFirBlock()`.
    pub(crate) fn to_fir_block(&mut self, e: Option<NodeId>) -> ExprId {
        let t = self.t;
        let Some(e) = e else {
            // `buildEmptyExpressionBlock()`
            return self.block(Source::NONE, Vec::new());
        };
        if t.kind(e) == BLOCK {
            return self.visit_block_expression(KtBlockExpression(e));
        }
        if t.kind(e) == ANNOTATED_EXPRESSION {
            let last_composite = t.children(e).filter(|c| !t.kind(*c).is_token()).last();
            if let Some(last) = last_composite.filter(|l| t.kind(*l) == BLOCK) {
                let block = self.to_fir_block(Some(last));
                let annotations = self.convert_annotation_entries(&KtAnnotatedExpression(e).annotation_entries(t));
                self.add_e_annotations(block, annotations);
                return block;
            }
        }
        let statement = match self.convert_element(e) {
            Some(f) => f,
            None => {
                let source = self.src(e);
                Fir::Expr(self.error_expr(source, Diagnostic::syntax("Statement expected")))
            }
        };
        self.single_expression_block(statement)
    }

    /// `visitBlockExpression`.
    pub(crate) fn visit_block_expression(&mut self, expression: KtBlockExpression) -> ExprId {
        let (source, statements) = self.configure_block_without_building(expression, None);
        self.block(source, statements)
    }

    /// `configureBlockWithoutBuilding`.
    pub(crate) fn configure_block_without_building(&mut self, expression: KtBlockExpression, kind: Option<Desugaring>) -> (Source, Vec<Stmt>) {
        let t = self.t;
        let source = match kind {
            Some(k) => self.fake(expression.0, k),
            None => self.src(expression.0),
        };
        let mut statements = Vec::new();
        for statement in expression.statements(t).collect::<Vec<_>>() {
            let fir = self.to_fir_statement(statement.0, || format!("Statement expected: {}", t.node_text(statement.0)));
            match fir {
                Fir::Expr(e) => {
                    let expr = self.e(e);
                    let flatten = match &expr.kind {
                        ExprKind::Block { .. } => {
                            let is_for_loop_block = expr.source.kind == SrcKind::Desugared(Desugaring::DesugaredForLoop);
                            let is_inc_dec = matches!(
                                expr.source.kind,
                                SrcKind::Desugared(Desugaring::DesugaredIncrementOrDecrement { .. })
                            );
                            !is_for_loop_block && self.e_annotations(e).is_empty() && !is_inc_dec
                        }
                        _ => false,
                    };
                    if flatten {
                        if let ExprKind::Block { statements: inner } = &self.e(e).kind {
                            statements.extend(inner.iter().copied());
                        }
                    } else {
                        statements.push(Stmt::Expr(e));
                    }
                }
                Fir::Decl(d) => statements.push(Stmt::Decl(d)),
            }
        }
        (source, statements)
    }

    // ======================================================================= names, literals

    /// `visitSimpleNameExpression`.
    fn visit_simple_name_expression(&mut self, expression: KtSimpleNameExpression) -> ExprId {
        let t = self.t;
        let qualified_node = match KtExpression(expression.0).qualified_expression_for_selector(t) {
            Some(q) => q.0,
            None => expression.0,
        };
        let qualified_source = self.src(qualified_node);
        let callee_source = self.src(expression.0);
        let name = Name::identifier(expression.referenced_name(t));
        self.generate_access_expression(qualified_source, callee_source, name)
    }

    /// `generateAccessExpression`.
    pub(crate) fn generate_access_expression(&mut self, qualified_source: Source, callee_reference_source: Source, name: Name) -> ExprId {
        let reference_source = if callee_reference_source == qualified_source {
            callee_reference_source.with_kind(Desugaring::ReferenceInAtomicQualifiedAccess)
        } else {
            callee_reference_source
        };
        self.expr(
            qualified_source,
            ExprKind::QualifiedAccess {
                callee: Reference::Named { name, source: reference_source },
                explicit_receiver: None,
                type_arguments: Vec::new().into(), resolved: None
            },
        )
    }

    /// `visitStringTemplateExpression` / `toInterpolatingCall`.
    fn visit_string_template_expression(&mut self, expression: KtStringTemplateExpression) -> ExprId {
        let t = self.t;
        let mut sb: Vec<u16> = Vec::new();
        let mut has_expressions = false;
        let mut has_error = false;
        let mut arguments = Vec::new();
        for entry in expression.entries(t).collect::<Vec<_>>() {
            let entry_source = self.src(entry.0);
            let entry_text = t.node_text(entry.0);
            match t.kind(entry.0) {
                LITERAL_STRING_TEMPLATE_ENTRY => {
                    sb.extend(entry_text.encode_utf16());
                    arguments.push(self.literal(entry_source, LiteralKind::String, LiteralValue::String(entry_text.into())));
                }
                ESCAPE_STRING_TEMPLATE_ENTRY => match escaped_string_to_character(entry_text) {
                    Ok(c) => {
                        sb.push(c as u16);
                        let s = String::from_utf16_lossy(&[c as u16]);
                        arguments.push(self.literal(entry_source, LiteralKind::String, LiteralValue::String(s.into())));
                    }
                    Err(d) => {
                        has_error = true;
                        arguments.push(self.error_expr(entry_source, Diagnostic::new(d, format!("Incorrect character: {entry_text}"))));
                    }
                },
                SHORT_STRING_TEMPLATE_ENTRY | LONG_STRING_TEMPLATE_ENTRY => {
                    has_expressions = true;
                    match entry.expression(t) {
                        Some(e) => arguments.push(self.to_fir_expression_self(e.0, "Incorrect template argument")),
                        None => arguments.push(self.error_expr(entry_source, Diagnostic::syntax("Incorrect template argument"))),
                    }
                }
                _ => {
                    has_expressions = true;
                    arguments.push(self.error_expr(entry_source, Diagnostic::syntax(format!("Incorrect template entry: {entry_text}"))));
                }
            }
        }
        let source = self.src(expression.0);
        let prefix: Box<str> = expression.interpolation_prefix(t).map(|p| t.node_text(p)).unwrap_or("").into();
        let any_error = has_error || arguments.iter().any(|a| matches!(self.e(*a).kind, ExprKind::Error { .. }));
        if !has_expressions && !any_error {
            let value = String::from_utf16_lossy(&sb);
            return self.expr(
                source,
                ExprKind::Literal {
                    kind: LiteralKind::String,
                    value: LiteralValue::String(value.into()),
                    prefix: (!prefix.is_empty()).then_some(prefix),
                },
            );
        }
        self.expr(source, ExprKind::StringConcatenation { arguments: arguments.into(), interpolation_prefix: prefix, is_folded_strings: false })
    }

    // ======================================================================= jumps

    fn visit_return_expression(&mut self, expression: KtReturnExpression) -> ExprId {
        let t = self.t;
        let source = self.fake(expression.0, Desugaring::ImplicitUnitReturn);
        let result = match expression.returned_expression(t) {
            Some(e) => self.to_fir_expression_self(e.0, "Incorrect return expression"),
            None => self.unit_expression(source),
        };
        let label = expression.label_name(t).map(Name::new);
        self.to_return(result, source, label, true)
    }

    fn visit_throw_expression(&mut self, expression: KtThrowExpression) -> ExprId {
        let t = self.t;
        let exception = self.to_fir_expression(expression.thrown_expression(t).map(|e| e.0), "Nothing to throw", expression.0);
        let source = self.src(expression.0);
        self.expr(source, ExprKind::Throw { exception })
    }

    /// `visitBreakExpression` / `visitContinueExpression` with `bindLabel`.
    fn visit_break_or_continue(&mut self, expression: NodeId) -> ExprId {
        let t = self.t;
        let label_name = label_name(t, expression).map(Name::new);
        let last_loop_target = self.ctx.fir_loop_targets.last().copied();
        let target = match label_name {
            None => match last_loop_target {
                Some(l) => self.loop_target(l),
                None => LoopTarget::Error(DiagnosticKind::JumpOutsideLoop),
            },
            Some(label) => match self.ctx.fir_loop_targets.iter().rev().find(|l| l.label_name == Some(label)).copied() {
                Some(l) => self.loop_target(l),
                None => LoopTarget::Error(if last_loop_target.is_some() { DiagnosticKind::NotLoopLabel } else { DiagnosticKind::JumpOutsideLoop }),
            },
        };
        let source = self.src(expression);
        let kind = if t.kind(expression) == BREAK { ExprKind::Break { target } } else { ExprKind::Continue { target } };
        self.expr(source, kind)
    }

    fn loop_target(&self, l: LoopTargetEntry) -> LoopTarget {
        if l.key == self.key {
            LoopTarget::Loop(l.loop_expr)
        } else {
            LoopTarget::Error(DiagnosticKind::JumpOutsideLoop)
        }
    }

    // ======================================================================= control flow

    fn visit_try_expression(&mut self, expression: KtTryExpression) -> ExprId {
        let t = self.t;
        let try_block = self.to_fir_block(expression.try_block(t).map(|b| b.0));
        let finally = expression.finally_block(t).and_then(|f| f.final_expression(t)).map(|b| self.to_fir_block(Some(b.0)));
        let mut catches = Vec::new();
        for clause in expression.catch_clauses(t).collect::<Vec<_>>() {
            let Some(parameter) = clause.catch_parameter(t) else { continue };
            let name = self.convert_value_parameter_name(parameter, ValueParameterDeclaration::Catch);
            let parameter_source = self.src(parameter.0);
            let return_type = match parameter.type_reference(t) {
                Some(r) => self.to_fir_type(r),
                None => self.create_no_type_for_parameter_type_ref(parameter_source),
            };
            let annotations = self.extract_annotations(parameter);
            let mut property = local_property(return_type, None, false);
            property.is_catch_parameter = true;
            let decl = self.decl(Decl {
                source: parameter_source,
                name,
                origin: DeclOrigin::Source,
                modifiers: Modifiers(Modifiers::LOCAL | Modifiers::FINAL),
                annotations: annotations.into(),
                kind: DeclKind::Property(property),
            });
            let block = self.to_fir_block(clause.catch_body(t).map(|b| b.0));
            let source = self.src(clause.0);
            catches.push(Catch { source, parameter: decl, block });
        }
        let source = self.src(expression.0);
        self.expr(source, ExprKind::Try { block: try_block, catches: catches.into(), finally })
    }

    fn visit_if_expression(&mut self, expression: KtIfExpression) -> ExprId {
        let t = self.t;
        let kt_condition = expression.condition(t);
        let branch_source = kt_condition.map(|c| self.fake(c.0, Desugaring::WhenCondition)).unwrap_or(Source::NONE);
        let condition = self.to_fir_expression(kt_condition.map(|c| c.0), "If statement should have condition", expression.0);
        let result = self.to_fir_block(expression.then(t).map(|e| e.0));
        let mut branches = vec![WhenBranch { source: branch_source, condition, result, has_guard: false }];
        if let Some(else_) = expression.else_(t) {
            let source = expression.else_keyword(t).map(|k| self.src(k)).unwrap_or(Source::NONE);
            let condition = self.expr(Source::NONE, ExprKind::ElseIfTrue);
            let result = self.to_fir_block(Some(else_.0));
            branches.push(WhenBranch { source, condition, result, has_guard: false });
        }
        let used_as_expression = self.used_as_expression(expression.0);
        let source = self.src(expression.0);
        self.expr(source, ExprKind::When { subject_variable: None, branches, used_as_expression, exhaustiveness: None })
    }

    fn visit_when_expression(&mut self, expression: KtWhenExpression) -> ExprId {
        let t = self.t;
        let kt_subject_expression = expression.subject_expression(t);
        let subject_variable_psi = kt_subject_expression.and_then(|s| KtProperty::cast(t, s.0));
        let subject_source_node = match subject_variable_psi {
            Some(v) => v.initializer(t).map(|i| i.0),
            None => kt_subject_expression.map(|s| s.0),
        };
        let subject_expression = subject_source_node.map(|n| {
            let reason = format!("Incorrect when subject expression: {}", kt_subject_expression.map(|s| t.node_text(s.0)).unwrap_or(""));
            self.to_fir_expression_self(n, &reason)
        });
        let mut subject_variable = match subject_variable_psi {
            Some(v) => {
                let name = if v.is_single_underscore(t) { *names::UNDERSCORE_FOR_UNUSED_VAR } else { safe_name(v.name(t)) };
                let return_type = self.to_fir_or_implicit_type(v.type_reference(t));
                let receiver = v.receiver_type_reference(t).map(|r| self.create_receiver_parameter(r));
                let annotations = self.extract_annotations(v);
                let initializer = subject_expression.map(|e| self.code_here(e));
                let mut property = local_property(return_type, initializer, false);
                property.receiver = receiver;
                let source = self.src(v.0);
                Some(self.decl(Decl {
                    source,
                    name,
                    origin: DeclOrigin::Source,
                    modifiers: Modifiers(Modifiers::LOCAL | Modifiers::FINAL),
                    annotations: annotations.into(),
                    kind: DeclKind::Property(property),
                }))
            }
            None => None,
        };
        let has_subject = subject_expression.is_some();
        if let (Some(subject), None) = (subject_expression, subject_variable) {
            let source = self.e(subject).source.with_kind(Desugaring::WhenGeneratedSubject);
            let return_type = self.implicit_type();
            let initializer = self.code_here(subject);
            subject_variable = Some(self.decl(Decl {
                source,
                name: *names::WHEN_SUBJECT,
                origin: DeclOrigin::ImplicitWhenSubject,
                modifiers: Modifiers(Modifiers::LOCAL | Modifiers::FINAL),
                annotations: Vec::new().into(),
                kind: DeclKind::Property(local_property(return_type, Some(initializer), false)),
            }));
        }
        let used_as_expression = self.used_as_expression(expression.0);
        let mut branches = Vec::new();
        for entry in expression.entries(t).collect::<Vec<_>>() {
            let entry_source = self.src(entry.0);
            let entry_guard = entry.guard(t).map(|g| self.to_fir_expression(g.expression(t).map(|e| e.0), "No expression in guard", g.0));
            let branch_body = self.to_fir_block(entry.expression(t).map(|e| e.0));
            let has_guard = entry_guard.is_some();
            let conditions = entry.conditions(t);
            let condition = if entry.else_keyword(t).is_none() {
                // A subject variable without initializer (`when (val y: Any)`, an error of its
                // own) is still the subject of the conditions, as in the light tree builder
                // (`createWhenConditionConvertedResults(subjectVariable != null, ...)`).
                if has_subject || subject_variable.is_some() {
                    let c = self.to_fir_when_conditions(&conditions, subject_variable);
                    self.guarded_by(c, entry_guard)
                } else {
                    let c = if conditions.len() == 1 && matches!(conditions[0], KtWhenCondition::WithExpression(_)) {
                        let kt_condition = conditions[0];
                        let target = kt_condition.expression(t).map(|e| e.0).unwrap_or(kt_condition.node());
                        self.to_fir_expression_self(target, "No expression in condition with expression")
                    } else if conditions.is_empty() {
                        self.error_expr(entry_source, Diagnostic::syntax("No expression in condition with expression"))
                    } else {
                        let mut converted = Vec::new();
                        for condition in &conditions {
                            converted.push(match condition {
                                KtWhenCondition::WithExpression(n) => self.to_fir_expression(
                                    condition.expression(t).map(|e| e.0),
                                    "No expression in condition with expression",
                                    *n,
                                ),
                                _ => {
                                    let converted_condition = self.to_fir_when_condition(*condition, None);
                                    let source = self.src(condition.node());
                                    self.expr(
                                        source,
                                        ExprKind::Error {
                                            diagnostic: Diagnostic::new(
                                                DiagnosticKind::ExpressionExpected,
                                                "No expression in condition with expression",
                                            ),
                                            expression: None,
                                            non_expression: Some(Stmt::Expr(converted_condition)),
                                        },
                                    )
                                }
                            });
                        }
                        self.build_balanced_or_expression_tree(&converted)
                    };
                    self.guarded_by(c, entry_guard)
                }
            } else {
                match entry_guard {
                    Some(g) => g,
                    None => self.expr(Source::NONE, ExprKind::ElseIfTrue),
                }
            };
            branches.push(WhenBranch { source: entry_source, condition, result: branch_body, has_guard });
        }
        let source = self.src(expression.0);
        self.expr(source, ExprKind::When { subject_variable, branches, used_as_expression, exhaustiveness: None })
    }

    /// `Array<KtWhenCondition>.toFirWhenCondition`.
    fn to_fir_when_conditions(&mut self, conditions: &[KtWhenCondition], subject_variable: Option<DeclId>) -> ExprId {
        let converted: Vec<ExprId> = conditions.iter().map(|c| self.to_fir_when_condition(*c, subject_variable)).collect();
        if converted.is_empty() {
            return self.error_expr(Source::NONE, Diagnostic::syntax("No condition in when entry"));
        }
        self.build_balanced_or_expression_tree(&converted)
    }

    /// `KtWhenCondition.toFirWhenCondition`.
    fn to_fir_when_condition(&mut self, condition: KtWhenCondition, subject_variable: Option<DeclId>) -> ExprId {
        let t = self.t;
        let n = condition.node();
        let subject_source = self.fake(n, Desugaring::WhenGeneratedSubject);
        let subject = self.expr(subject_source, ExprKind::WhenSubject { variable: subject_variable });
        match condition {
            KtWhenCondition::WithExpression(_) => {
                let expression = condition.expression(t);
                let source_node = expression.map(|e| e.0).or_else(|| t.children(n).next());
                let source = source_node.map(|s| self.fake(s, Desugaring::WhenCondition)).unwrap_or(Source::NONE);
                let right = self.to_fir_expression(expression.map(|e| e.0), "No expression in condition with expression", n);
                self.expr(source, ExprKind::Equality { op: EqualityOperator::Eq, left: subject, right })
            }
            KtWhenCondition::InRange(_) => {
                let range = self.to_fir_expression(condition.expression(t).map(|e| e.0), "No range in condition with range", n);
                let base = self.src(n);
                let op_source = condition.operation_reference(t).map(|o| self.src(o.0)).unwrap_or(Source::NONE);
                self.generate_contains_operation(range, subject, condition.is_negated(t), base, op_source)
            }
            KtWhenCondition::IsPattern(_) => {
                let op = if condition.is_negated(t) { TypeOperator::NotIs } else { TypeOperator::Is };
                let type_ref = self.to_fir_or_error_type(condition.type_reference(t));
                let source = self.src(n);
                self.expr(source, ExprKind::TypeOperator { op, argument: subject, type_ref })
            }
        }
    }

    /// `KtExpression.usedAsExpression`.
    pub(crate) fn used_as_expression(&self, expression: NodeId) -> bool {
        let t = self.t;
        let mut parent = match t.parent(expression) {
            Some(p) => p,
            None => return true,
        };
        while matches!(t.kind(parent), ANNOTATED_EXPRESSION | LABELED_EXPRESSION) {
            parent = match t.parent(parent) {
                Some(p) => p,
                None => return true,
            };
        }
        if matches!(t.kind(parent), THEN | ELSE | WHEN_ENTRY) {
            return match t.parent(parent) {
                Some(gp) if is_expression_kind(t.kind(gp)) => self.used_as_expression(gp),
                _ => true,
            };
        }
        let last_child_expression =
            |p: NodeId| t.children(p).filter(|c| !t.kind(*c).is_token()).filter(|c| is_expression_kind(t.kind(*c))).last();
        match t.kind(parent) {
            BLOCK | TRY => last_child_expression(parent) == Some(expression) && self.used_as_expression(parent),
            CATCH => t.parent(parent).filter(|g| t.kind(*g) == TRY).is_some_and(|g| self.used_as_expression(g)),
            CLASS_INITIALIZER | SCRIPT_INITIALIZER | SECONDARY_CONSTRUCTOR | FUNCTION_LITERAL | FINALLY => false,
            DOT_QUALIFIED_EXPRESSION => t.children(parent).next() == Some(expression),
            FUN => {
                let f = KtNamedFunction(parent);
                f.has_body(t) && !f.has_block_body(t)
            }
            PROPERTY_ACCESSOR => {
                let a = KtPropertyAccessor(parent);
                a.has_body(t) && !a.has_block_body(t)
            }
            BODY => !t.parent(parent).is_some_and(|g| matches!(t.kind(g), FOR | WHILE | DO_WHILE)),
            _ => true,
        }
    }

    // ======================================================================= loops

    /// `prepareTarget`: reserves the loop expression and pushes its target.
    fn prepare_target(&mut self, label_user: NodeId) -> (ExprId, Option<Label>) {
        let label = self.ctx.get_last_label(label_user);
        let loop_expr = self.reserve_expr();
        self.ctx.fir_loop_targets.push(LoopTargetEntry { label_name: label.map(|l| l.name), key: self.key, loop_expr });
        (loop_expr, label)
    }

    fn visit_do_while_expression(&mut self, expression: KtLoopExpression) -> ExprId {
        let t = self.t;
        let source = self.src(expression.0);
        let (loop_expr, label) = self.prepare_target(expression.0);
        let condition_node = child_of_kind(t, expression.0, CONDITION).unwrap_or(expression.0);
        let condition = self.to_fir_expression(expression.condition(t).map(|e| e.0), "No condition in do-while loop", condition_node);
        let block = self.to_fir_block(expression.body(t).map(|e| e.0));
        self.ctx.fir_loop_targets.pop();
        *self.e_mut(loop_expr) = Expr { source, kind: ExprKind::DoWhile { label, condition, block }, ty: None };
        loop_expr
    }

    fn visit_while_expression(&mut self, expression: KtLoopExpression) -> ExprId {
        let t = self.t;
        let source = self.src(expression.0);
        let condition_node = child_of_kind(t, expression.0, CONDITION).unwrap_or(expression.0);
        let condition = self.to_fir_expression(expression.condition(t).map(|e| e.0), "No condition in while loop", condition_node);
        let (loop_expr, label) = self.prepare_target(expression.0);
        let block = self.to_fir_block(expression.body(t).map(|e| e.0));
        self.ctx.fir_loop_targets.pop();
        *self.e_mut(loop_expr) = Expr { source, kind: ExprKind::While { label, condition, block }, ty: None };
        loop_expr
    }

    fn visit_for_expression(&mut self, expression: KtLoopExpression) -> ExprId {
        let t = self.t;
        let loop_range_node = child_of_kind(t, expression.0, LOOP_RANGE).unwrap_or(expression.0);
        let range_expression = self.to_fir_expression(expression.loop_range(t).map(|e| e.0), "No range in for loop", loop_range_node);
        let kt_parameter = expression.loop_parameter(t);
        let fake_source = self.fake(expression.0, Desugaring::DesugaredForLoop);
        let range_source = expression.loop_range(t).map(|r| self.fake(r.0, Desugaring::DesugaredForLoop)).unwrap_or(fake_source);

        let mut statements = Vec::new();
        let iterator_call =
            self.call(range_source, Reference::Named { name: *names::ITERATOR, source: range_source }, Some(range_expression), Vec::new(), CallOrigin::Operator);
        let iterator_val = self.generate_temporary_variable(range_source, *names::ITERATOR_VAR, iterator_call, None, Vec::new());
        let iterator_loc = self.loc(iterator_val);
        statements.push(Stmt::Decl(iterator_val));

        let while_source = self.src(expression.0);
        let has_next_receiver = self.generate_resolved_access_expression(range_source, iterator_loc);
        let condition =
            self.call(range_source, Reference::Named { name: *names::HAS_NEXT, source: range_source }, Some(has_next_receiver), Vec::new(), CallOrigin::Operator);
        let (loop_expr, label) = self.prepare_target(expression.0);
        let mut block_statements = Vec::new();
        if let Some(kt_parameter) = kt_parameter {
            let multi_declaration = kt_parameter.destructuring_declaration(t);
            let name = if multi_declaration.is_some() {
                *names::DESTRUCT_
            } else if kt_parameter.is_single_underscore(t) {
                *names::UNDERSCORE_FOR_UNUSED_VAR
            } else {
                safe_name(kt_parameter.name(t))
            };
            let next_receiver = self.generate_resolved_access_expression(range_source, iterator_loc);
            let next_call =
                self.call(range_source, Reference::Named { name: *names::NEXT, source: range_source }, Some(next_receiver), Vec::new(), CallOrigin::Operator);
            let type_ref = self.to_fir_or_implicit_type(kt_parameter.type_reference(t));
            let annotations = match kt_parameter.modifier_list(t) {
                Some(m) => self.convert_annotation_entries(&m.annotation_entries(t)),
                None => Vec::new(),
            };
            let parameter_source = self.src(kt_parameter.0);
            let loop_parameter = self.generate_temporary_variable(parameter_source, name, next_call, Some(type_ref), annotations);
            if let DeclKind::Property(p) = &mut self.d_mut(loop_parameter).kind {
                p.is_for_loop_parameter = true;
            }
            match multi_declaration {
                Some(multi) => {
                    let container = self.loc(loop_parameter);
                    self.add_destructuring_variables(&mut block_statements, multi, container, true, true, false, false);
                }
                None => block_statements.push(Stmt::Decl(loop_parameter)),
            }
        }
        let body = self.to_fir_block(expression.body(t).map(|e| e.0));
        block_statements.push(Stmt::Expr(body));
        let block = self.block(while_source, block_statements);
        self.ctx.fir_loop_targets.pop();
        *self.e_mut(loop_expr) = Expr { source: while_source, kind: ExprKind::While { label, condition, block }, ty: None };
        statements.push(Stmt::Expr(loop_expr));
        self.block(fake_source, statements)
    }

    // ======================================================================= operators

    fn visit_binary_expression(&mut self, expression: KtBinaryExpression) -> ExprId {
        let t = self.t;
        if let Some(arguments) = expression.try_flatten_string_concatenation_arguments(t) {
            let source = self.src(expression.0);
            let arguments = arguments.into_iter().map(|a| self.visit_string_template_expression(a)).collect();
            return self.expr(source, ExprKind::StringConcatenation { arguments, interpolation_prefix: "".into(), is_folded_strings: true });
        }
        self.visit_binary_expression_fallback(expression)
    }

    fn visit_binary_expression_fallback(&mut self, expression: KtBinaryExpression) -> ExprId {
        let t = self.t;
        let operation_token = expression.operation_token(t);
        let operation_reference = expression.operation_reference(t);
        let source = self.src(expression.0);
        let op_source = operation_reference.map(|o| self.src(o.0)).unwrap_or(Source::NONE);
        let left_node = expression.left(t).map(|e| e.0);
        let right_node = expression.right(t).map(|e| e.0);

        let assign_op = match operation_token {
            Some(EQ) => Some(AssignOp::Assign),
            Some(PLUSEQ) => Some(AssignOp::Augmented(AugmentedOperator::PlusAssign)),
            Some(MINUSEQ) => Some(AssignOp::Augmented(AugmentedOperator::MinusAssign)),
            Some(MULTEQ) => Some(AssignOp::Augmented(AugmentedOperator::TimesAssign)),
            Some(DIVEQ) => Some(AssignOp::Augmented(AugmentedOperator::DivAssign)),
            Some(PERCEQ) => Some(AssignOp::Augmented(AugmentedOperator::RemAssign)),
            _ => None,
        };
        if let Some(op) = assign_op {
            // The left operand is converted (again) by `generateAssignment`; FIR's first
            // conversion is only used for its annotations, which are collected directly.
            let annotations = self.lhs_annotations(left_node);
            let lhs_is_indexed_augmented =
                op != AssignOp::Assign && left_node.map(|l| self.unwrap(l)).is_some_and(|u| t.kind(u) == ARRAY_ACCESS_EXPRESSION);
            self.ctx.callee_names_for_lambda.push(None);
            let right_argument = if lhs_is_indexed_augmented {
                None
            } else {
                Some(self.to_fir_expression(right_node, "No right operand", expression.0))
            };
            self.ctx.callee_names_for_lambda.pop();
            let is_lhs_parenthesized = left_node.is_some_and(|l| matches!(t.kind(l), PARENTHESIZED | LABELED_EXPRESSION | ANNOTATED_EXPRESSION));
            let array_access_source = left_node.map(|l| self.src(l)).unwrap_or(Source::NONE);
            return self.generate_assignment(
                left_node,
                expression.0,
                source,
                array_access_source,
                right_argument,
                op,
                annotations,
                right_node,
                is_lhs_parenthesized,
            );
        }

        let callee_name = match (operation_token, operation_reference) {
            (Some(IDENTIFIER), Some(r)) => Some(Name::identifier(r.referenced_name(t))),
            _ => None,
        };
        self.ctx.callee_names_for_lambda.push(callee_name);
        let left_argument = self.to_fir_expression(left_node, "No left operand", expression.0);
        let right_argument = self.to_fir_expression(right_node, "No right operand", expression.0);
        self.ctx.callee_names_for_lambda.pop();

        match operation_token {
            Some(ELVIS) => return self.expr(source, ExprKind::Elvis { lhs: left_argument, rhs: right_argument }),
            Some(ANDAND) | Some(OROR) => {
                return self.generate_lazy_logical_operation(left_argument, right_argument, operation_token == Some(ANDAND), source);
            }
            Some(IN_KEYWORD) | Some(NOT_IN) => {
                return self.generate_contains_operation(right_argument, left_argument, operation_token == Some(NOT_IN), source, op_source);
            }
            Some(LT) | Some(GT) | Some(LTEQ) | Some(GTEQ) => {
                let op = match operation_token {
                    Some(LT) => ComparisonOperator::Lt,
                    Some(GT) => ComparisonOperator::Gt,
                    Some(LTEQ) => ComparisonOperator::LtEq,
                    _ => ComparisonOperator::GtEq,
                };
                let compare_to_call = self.create_convention_call(
                    left_argument,
                    op_source,
                    source.with_kind(Desugaring::GeneratedComparisonExpression),
                    right_argument,
                    *names::COMPARE_TO,
                );
                return self.expr(source, ExprKind::Comparison { op, compare_to_call });
            }
            _ => {}
        }
        let convention_call_name = operation_token.and_then(binary_name);
        if convention_call_name.is_some() || operation_token == Some(IDENTIFIER) {
            let name = convention_call_name.or(callee_name).unwrap_or(*names::NO_NAME_PROVIDED_);
            let origin = if convention_call_name.is_some() { CallOrigin::Operator } else { CallOrigin::Infix };
            let argument = positional(self.e(right_argument).source, right_argument);
            return self.call(source, Reference::Named { name, source: op_source }, Some(left_argument), vec![argument], origin);
        }
        let op = match operation_token {
            Some(EQEQ) => EqualityOperator::Eq,
            Some(EXCLEQ) => EqualityOperator::NotEq,
            Some(EQEQEQ) => EqualityOperator::Identity,
            Some(EXCLEQEQEQ) => EqualityOperator::NotIdentity,
            other => {
                // `toFirOperation()` throws in FIR.
                let message = format!("Cannot convert element type to FIR operation: {:?}", other.map(|k| k.debug_name()));
                return self.expr(
                    source,
                    ExprKind::Error { diagnostic: Diagnostic::syntax(message), expression: Some(left_argument), non_expression: Some(Stmt::Expr(right_argument)) },
                );
            }
        };
        self.expr(source, ExprKind::Equality { op, left: left_argument, right: right_argument })
    }

    /// Annotations FIR's conversion of an assignment's left operand would carry: those of the
    /// annotated expressions around it (innermost first).
    fn lhs_annotations(&mut self, lhs: Option<NodeId>) -> Vec<ExprId> {
        let t = self.t;
        let mut chain = Vec::new();
        let mut cur = lhs;
        while let Some(n) = cur {
            match t.kind(n) {
                ANNOTATED_EXPRESSION => {
                    chain.push(KtAnnotatedExpression(n));
                    cur = KtAnnotatedExpression(n).base_expression(t).map(|e| e.0);
                }
                PARENTHESIZED => cur = KtParenthesizedExpression(n).expression(t).map(|e| e.0),
                LABELED_EXPRESSION => cur = KtLabeledExpression(n).base_expression(t).map(|e| e.0),
                _ => break,
            }
        }
        let mut out = Vec::new();
        for a in chain.into_iter().rev() {
            let entries = a.annotation_entries(t);
            out.extend(self.convert_annotation_entries(&entries));
        }
        out
    }

    /// `unwrap()`: strips parentheses, labels and annotations.
    pub(crate) fn unwrap(&self, n: NodeId) -> NodeId {
        let t = self.t;
        let mut cur = n;
        loop {
            let next = match t.kind(cur) {
                PARENTHESIZED => KtParenthesizedExpression(cur).expression(t).map(|e| e.0),
                LABELED_EXPRESSION => KtLabeledExpression(cur).base_expression(t).map(|e| e.0),
                ANNOTATED_EXPRESSION => KtAnnotatedExpression(cur).base_expression(t).map(|e| e.0),
                _ => return cur,
            };
            match next {
                Some(x) => cur = x,
                None => return cur,
            }
        }
    }

    /// The `convert` lambda of assignments.
    fn convert_assignment_operand(&mut self, n: NodeId, whole: NodeId) -> ExprId {
        self.to_fir_expression_with(
            Some(n),
            whole,
            |b, e| !b.is_statement_like_expression(e) || b.is_array_set(e),
            |missing| {
                if missing {
                    Diagnostic::syntax("Incorrect expression in assignment")
                } else {
                    Diagnostic::new(DiagnosticKind::ExpressionExpected, "Incorrect expression in assignment")
                }
            },
        )
    }

    /// `generateAssignment`.
    #[allow(clippy::too_many_arguments)]
    fn generate_assignment(
        &mut self,
        lhs: Option<NodeId>,
        whole: NodeId,
        base_source: Source,
        array_access_source: Source,
        rhs_expression: Option<ExprId>,
        operation: AssignOp,
        annotations: Vec<ExprId>,
        rhs_ast: Option<NodeId>,
        is_lhs_parenthesized: bool,
    ) -> ExprId {
        let t = self.t;
        let Some(lhs) = lhs else {
            return self.error_expr(base_source, Diagnostic::syntax("Inc/dec without operand"));
        };
        let unwrapped_lhs = self.unwrap(lhs);
        if t.kind(unwrapped_lhs) == ARRAY_ACCESS_EXPRESSION {
            let mut statements = Vec::new();
            let block_source;
            if operation == AssignOp::Assign {
                if let Some(rhs) = rhs_expression {
                    self.ctx.array_set_argument.insert(unwrapped_lhs, rhs);
                }
                let result = self.convert_assignment_operand(unwrapped_lhs, whole);
                self.add_e_annotations(result, annotations);
                block_source = self.e(result).source.with_kind(Desugaring::IndexedAssignmentCoercionBlock);
                let result = if self.is_qualified_access(result) { self.pull_up_safe_call_if_necessary(result) } else { result };
                statements.push(Stmt::Expr(result));
            } else {
                let receiver = self.convert_assignment_operand(unwrapped_lhs, whole);
                let wrapped = self.is_child_in_parentheses(self.src(unwrapped_lhs));
                let AssignOp::Augmented(op) = operation else { unreachable!() };
                let result = self.build_possibly_under_safe_call(receiver, wrapped, |b, actual_receiver| {
                    b.generate_indexed_access_augmented_assignment(
                        actual_receiver,
                        base_source,
                        array_access_source,
                        op,
                        annotations,
                        rhs_ast,
                        whole,
                        is_lhs_parenthesized,
                    )
                });
                block_source = self.e(result).source.with_kind(Desugaring::IndexedAssignmentCoercionBlock);
                statements.push(Stmt::Expr(result));
            }
            let unit = self.unit_expression(base_source.with_kind(Desugaring::ImplicitUnitIndexedAssignmentCoercion));
            statements.push(Stmt::Expr(unit));
            return self.block(block_source, statements);
        }

        let rhs_expression = match rhs_expression {
            Some(r) => r,
            None => self.to_fir_expression(rhs_ast, "No right operand", whole),
        };

        if let AssignOp::Augmented(op) = operation {
            let lhs_receiver = self.convert_assignment_operand(lhs, whole);
            if self.is_qualified_access(lhs_receiver) {
                let s = self.e(lhs_receiver).source.with_kind(augmented_assign_source_kind(op));
                self.e_mut(lhs_receiver).source = s;
            }
            let prohibit = self.settings.forbid_parenthesized_lhs_in_assignments;
            return self.build_possibly_under_safe_call(lhs_receiver, is_lhs_parenthesized, |b, actual_receiver| {
                if is_lhs_parenthesized && prohibit {
                    b.generate_assignment_operator_call(op, base_source, lhs_receiver, rhs_expression, annotations)
                } else {
                    let e = b.expr(base_source, ExprKind::AugmentedAssignment { op, lhs: actual_receiver, rhs: rhs_expression });
                    b.set_e_annotations(e, annotations);
                    e
                }
            });
        }

        if t.kind(lhs) == SAFE_ACCESS_EXPRESSION {
            let converted = self.convert_assignment_operand(lhs, whole);
            if let ExprKind::SafeCall { selector, .. } = self.e(converted).kind {
                // `putAssignmentToSafeCall`
                let assignment = self.expr(base_source, ExprKind::Assignment { lvalue: selector, rvalue: rhs_expression });
                self.set_e_annotations(assignment, annotations);
                if let ExprKind::SafeCall { selector, .. } = &mut self.e_mut(converted).kind {
                    *selector = assignment;
                }
                return converted;
            }
        }

        let assignment_lvalue = self.convert_assignment_operand(unwrapped_lhs, whole);
        let lvalue = match base_source.kind {
            SrcKind::Desugared(k @ Desugaring::DesugaredIncrementOrDecrement { .. }) => {
                let s = self.e(assignment_lvalue).source;
                let source = if s.node.is_none() {
                    base_source.with_kind(Desugaring::DesugaredAssignmentLValueSourceIsNull)
                } else {
                    s.with_kind(k)
                };
                self.expr(source, ExprKind::DesugaredAssignmentValueReference { expression: assignment_lvalue })
            }
            _ => assignment_lvalue,
        };
        let e = self.expr(base_source, ExprKind::Assignment { lvalue, rvalue: rhs_expression });
        self.set_e_annotations(e, annotations);
        e
    }

    /// `generateIndexedAccessAugmentedAssignment`.
    #[allow(clippy::too_many_arguments)]
    fn generate_indexed_access_augmented_assignment(
        &mut self,
        receiver: ExprId,
        base_source: Source,
        array_access_source: Source,
        op: AugmentedOperator,
        annotations: Vec<ExprId>,
        rhs: Option<NodeId>,
        whole: NodeId,
        is_lhs_parenthesized: bool,
    ) -> ExprId {
        let prohibit = self.settings.forbid_parenthesized_lhs_in_assignments;
        let is_safe_call = matches!(self.e(receiver).kind, ExprKind::SafeCall { .. });
        let rhs = match rhs {
            Some(r) => self.convert_assignment_operand(r, whole),
            None => self.error_expr(base_source, Diagnostic::syntax("No value for array set")),
        };
        if is_safe_call || (is_lhs_parenthesized && prohibit) {
            return self.generate_assignment_operator_call(op, base_source, receiver, rhs, annotations);
        }
        let e = self.expr(base_source, ExprKind::IndexedAccessAugmentedAssignment { op, lhs_get_call: receiver, rhs, array_access_source });
        self.set_e_annotations(e, annotations);
        e
    }

    /// `generateAssignmentOperatorCall`.
    fn generate_assignment_operator_call(
        &mut self,
        op: AugmentedOperator,
        source: Source,
        receiver: ExprId,
        rhs: ExprId,
        annotations: Vec<ExprId>,
    ) -> ExprId {
        let name = match op {
            AugmentedOperator::PlusAssign => *names::PLUS_ASSIGN,
            AugmentedOperator::MinusAssign => *names::MINUS_ASSIGN,
            AugmentedOperator::TimesAssign => *names::TIMES_ASSIGN,
            AugmentedOperator::DivAssign => *names::DIV_ASSIGN,
            AugmentedOperator::RemAssign => *names::REM_ASSIGN,
        };
        let argument = positional(self.e(rhs).source, rhs);
        let e = self.call(source, Reference::Named { name, source }, Some(receiver), vec![argument], CallOrigin::Operator);
        self.set_e_annotations(e, annotations);
        e
    }

    fn visit_binary_with_type_rhs_expression(&mut self, expression: KtBinaryExpressionWithTypeRHS) -> ExprId {
        let t = self.t;
        let op = match expression.operation_reference(t).and_then(|o| o.referenced_name_element_type(t)) {
            Some(AS_SAFE) => TypeOperator::SafeAs,
            _ => TypeOperator::As,
        };
        let type_ref = self.to_fir_or_error_type(expression.right(t));
        let argument = self.to_fir_expression(expression.left(t).map(|e| e.0), "No left operand", expression.0);
        let source = self.src(expression.0);
        self.expr(source, ExprKind::TypeOperator { op, argument, type_ref })
    }

    fn visit_is_expression(&mut self, expression: KtIsExpression) -> ExprId {
        let t = self.t;
        let op = if expression.is_negated(t) { TypeOperator::NotIs } else { TypeOperator::Is };
        let type_ref = self.to_fir_or_error_type(expression.type_reference(t));
        let argument = self.to_fir_expression(expression.left_hand_side(t).map(|e| e.0), "No left operand", expression.0);
        let source = self.src(expression.0);
        self.expr(source, ExprKind::TypeOperator { op, argument, type_ref })
    }

    fn visit_unary_expression(&mut self, expression: KtUnaryExpression) -> ExprId {
        let t = self.t;
        let operation_token = expression.operation_token(t);
        let argument = expression.base_expression(t).map(|e| e.0);
        let source = self.src(expression.0);
        if operation_token == Some(EXCLEXCL) {
            let argument = self.to_fir_expression(argument, "No operand", expression.0);
            return self.expr(source, ExprKind::CheckNotNull { argument });
        }
        let convention_call_name = match operation_token {
            Some(PLUSPLUS) => Some(*names::INC),
            Some(MINUSMINUS) => Some(*names::DEC),
            Some(PLUS) => Some(*names::UNARY_PLUS),
            Some(MINUS) => Some(*names::UNARY_MINUS),
            Some(EXCL) => Some(*names::NOT),
            _ => None,
        };
        let Some(name) = convention_call_name else {
            return self.error_expr(source, Diagnostic::syntax(format!("Unexpected expression: {}", t.node_text(expression.0))));
        };
        let op_reference = expression.operation_reference(t).map(|o| o.0);
        if matches!(operation_token, Some(PLUSPLUS) | Some(MINUSMINUS)) {
            return self.generate_increment_or_decrement_block(expression.0, op_reference, argument, name, expression.is_prefix(t));
        }
        let receiver = self.to_fir_expression(argument, "No operand", expression.0);
        // `convertUnaryPlusMinusCallOnIntegerLiteralIfNecessary`
        if matches!(operation_token, Some(PLUS) | Some(MINUS)) {
            if let ExprKind::Literal { kind: LiteralKind::IntegerLiteral, value: LiteralValue::Integer(v), .. } = self.e(receiver).kind {
                let converted = if operation_token == Some(MINUS) { v.wrapping_neg() } else { v };
                return self.literal(source, LiteralKind::IntegerLiteral, LiteralValue::Integer(converted));
            }
        }
        let op_source = op_reference.map(|o| self.src(o)).unwrap_or(Source::NONE);
        self.call(source, Reference::Named { name, source: op_source }, Some(receiver), Vec::new(), CallOrigin::Operator)
    }

    /// `generateIncrementOrDecrementBlock`.
    fn generate_increment_or_decrement_block(
        &mut self,
        whole_expression: NodeId,
        operation_reference: Option<NodeId>,
        receiver: Option<NodeId>,
        call_name: Name,
        prefix: bool,
    ) -> ExprId {
        let t = self.t;
        let Some(unwrapped_receiver) = receiver.map(|r| self.unwrap(r)) else {
            let source = self.src(whole_expression);
            return self.error_expr(source, Diagnostic::syntax("Inc/dec without operand"));
        };
        if t.kind(unwrapped_receiver) == ARRAY_ACCESS_EXPRESSION {
            return self.generate_increment_or_decrement_block_for_array_access(
                whole_expression,
                operation_reference,
                KtArrayAccessExpression(unwrapped_receiver),
                call_name,
                prefix,
            );
        }
        let source = self.src(whole_expression);
        let operation_source = operation_reference.map(|o| self.src(o)).unwrap_or(Source::NONE);
        let expression = self.to_fir_expression_self(unwrapped_receiver, "Incorrect expression inside inc/dec");
        let e = self.expr(source, ExprKind::IncrementDecrement { is_prefix: prefix, operation_name: call_name, expression, operation_source });
        self.pull_up_safe_call_if_necessary(e)
    }

    /// `generateIncrementOrDecrementBlockForArrayAccess`.
    fn generate_increment_or_decrement_block_for_array_access(
        &mut self,
        whole_expression: NodeId,
        operation_reference: Option<NodeId>,
        receiver: KtArrayAccessExpression,
        call_name: Name,
        prefix: bool,
    ) -> ExprId {
        let t = self.t;
        let array = receiver.array_expression(t);
        let is_inc = call_name == *names::INC;
        let source_kind = |element| Desugaring::DesugaredIncrementOrDecrement { is_prefix: prefix, is_inc, element };
        let receiver_source = self.src(receiver.0);
        let is_child_in_parentheses =
            self.is_child_in_parentheses(receiver_source) || array.is_some_and(|a| self.is_child_in_parentheses(self.src(a.0)));
        // `buildBlockPossiblyUnderSafeCall`
        let receiver_fir = match array {
            Some(a) => self.to_fir_expression_self(a.0, "Incorrect expression inside inc/dec"),
            None => self.error_expr(receiver_source, Diagnostic::syntax("No receiver expression")),
        };
        self.build_possibly_under_safe_call(receiver_fir, is_child_in_parentheses, |b, array_receiver| {
            let base_source = b.src(whole_expression);
            let desugared_source = base_source.with_kind(source_kind(IncDecElement::DesugaredExpression));
            let mut statements = Vec::new();
            let indices = receiver.index_expressions(t);
            let array_source = array.map(|a| b.fake(a.0, Desugaring::ArrayAccessNameReference)).unwrap_or(Source::NONE);
            let array_variable = b.generate_temporary_variable(array_source, *names::ARRAY_, array_receiver, None, Vec::new());
            statements.push(Stmt::Decl(array_variable));
            let array_variable = b.loc(array_variable);
            let mut index_variables = Vec::new();
            for (i, index) in indices.iter().enumerate() {
                let index_source = b.fake(index.0, Desugaring::ArrayIndexExpressionReference);
                let value = b.to_fir_expression_self(index.0, "Incorrect expression inside inc/dec");
                let v = b.generate_temporary_variable(index_source, Name::new(&format!("<index_{i}>")), value, None, Vec::new());
                statements.push(Stmt::Decl(v));
                index_variables.push(b.loc(v));
            }
            let indexed_arguments = |b: &mut Builder<'_>| -> Vec<Argument> {
                index_variables
                    .iter()
                    .map(|v| {
                        let s = b.arena_decl(*v).source;
                        let e = b.generate_resolved_access_expression(s, *v);
                        positional(s, e)
                    })
                    .collect()
            };
            let build_get_call = |b: &mut Builder<'_>, kind: Desugaring| {
                let fake_source = b.fake(receiver.0, kind);
                let array_source = b.arena_decl(array_variable).source;
                let array_access = b.generate_resolved_access_expression(array_source, array_variable);
                let args = indexed_arguments(b);
                b.call(fake_source, Reference::Named { name: *names::GET, source: fake_source }, Some(array_access), args, CallOrigin::Operator)
            };
            let build_set_call = |b: &mut Builder<'_>, argument: ExprId, kind: Desugaring| {
                let callee_source = b.fake(receiver.0, kind);
                let array_source = b.arena_decl(array_variable).source;
                let array_access = b.generate_resolved_access_expression(array_source, array_variable);
                let mut args = indexed_arguments(b);
                args.push(positional(b.e(argument).source, argument));
                b.call(desugared_source, Reference::Named { name: *names::SET, source: callee_source }, Some(array_access), args, CallOrigin::Operator)
            };
            let build_inc_dec_call = |b: &mut Builder<'_>, kind: Desugaring, receiver: ExprId| {
                let callee_source = operation_reference.map(|o| b.fake(o, kind)).unwrap_or(Source::NONE);
                b.call(desugared_source, Reference::Named { name: call_name, source: callee_source }, Some(receiver), Vec::new(), CallOrigin::Operator)
            };
            let kind = source_kind(IncDecElement::DesugaredExpression);
            if prefix {
                let get = build_get_call(b, kind);
                let inc = build_inc_dec_call(b, kind, get);
                let set = build_set_call(b, inc, kind);
                statements.push(Stmt::Expr(set));
                let second_get = build_get_call(b, source_kind(IncDecElement::SecondGetReference));
                statements.push(Stmt::Expr(second_get));
            } else {
                let unary_variable_source = base_source.with_kind(source_kind(IncDecElement::UnaryVariable));
                let get = build_get_call(b, kind);
                let initial_value_var = b.generate_temporary_variable(unary_variable_source, *names::UNARY_, get, None, Vec::new());
                statements.push(Stmt::Decl(initial_value_var));
                let initial = b.loc(initial_value_var);
                let access = b.generate_resolved_access_expression(Source::NONE, initial);
                let inc = build_inc_dec_call(b, kind, access);
                let set = build_set_call(b, inc, kind);
                statements.push(Stmt::Expr(set));
                let result = b.generate_resolved_access_expression(Source::NONE, initial);
                statements.push(Stmt::Expr(result));
            }
            b.block(desugared_source, statements)
        })
    }

    // ======================================================================= calls

    /// `ValueArgument.toFirExpression()` with the argument wrapper.
    pub(crate) fn value_argument_to_fir(&mut self, argument: KtValueArgument) -> Argument {
        let t = self.t;
        let name = argument.argument_name(t).and_then(|n| n.as_name(t)).map(Name::identifier);
        let expression = argument.argument_expression(t);
        let fir_expression = match expression {
            Some(e) if matches!(t.kind(e.0), NULL | BOOLEAN_CONSTANT | FLOAT_CONSTANT | CHARACTER_CONSTANT | INTEGER_CONSTANT | STRING_TEMPLATE) => {
                match self.convert_element(e.0) {
                    Some(Fir::Expr(x)) => x,
                    _ => self.error_expr(self.src(e.0), Diagnostic::syntax("Argument is absent")),
                }
            }
            _ => self.to_fir_expression(expression.map(|e| e.0), "Argument is absent", argument.0),
        };
        let is_spread = argument.is_spread(t);
        let (kind, source) = match name {
            Some(n) => (if is_spread { ArgumentKind::NamedSpread(n) } else { ArgumentKind::Named(n) }, self.src(argument.0)),
            None if is_spread => (ArgumentKind::Spread, self.src(argument.0)),
            None => {
                let is_trailing_lambda =
                    argument.is_lambda_argument(t) && matches!(self.e(fir_expression).kind, ExprKind::AnonymousFunction(_));
                (if is_trailing_lambda { ArgumentKind::TrailingLambda } else { ArgumentKind::Positional }, self.e(fir_expression).source)
            }
        };
        Argument { source, kind, expr: fir_expression }
    }

    /// `KtCallElement.extractArgumentsTo(container)`.
    pub(crate) fn extract_arguments(&mut self, arguments: &[KtValueArgument]) -> Vec<Argument> {
        arguments.iter().map(|a| self.value_argument_to_fir(*a)).collect()
    }

    /// `splitToCalleeAndReceiver`: (callee reference, receiver for invoke).
    fn split_to_callee_and_receiver(&mut self, callee_expression: Option<KtExpression>, default_source: Source) -> (Reference, Option<ExprId>) {
        let t = self.t;
        let parenthesized_argument = callee_expression
            .filter(|c| t.kind(c.0) == PARENTHESIZED)
            .and_then(|c| KtParenthesizedExpression(c.0).expression(t))
            .map(|e| self.to_fir_expression_self(e.0, "Incorrect invoke receiver"));
        let parenthesized_super = parenthesized_argument.filter(|p| matches!(&self.e(*p).kind, ExprKind::QualifiedAccess { callee: Reference::Super { .. }, .. }));
        match callee_expression {
            Some(c) if matches!(t.kind(c.0), REFERENCE_EXPRESSION | OPERATION_REFERENCE | LABEL | ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION) => {
                let name = Name::identifier(KtSimpleNameExpression(c.0).referenced_name(t));
                (Reference::Named { name, source: self.src(c.0) }, None)
            }
            c if c.is_some_and(|c| t.kind(c.0) == SUPER_EXPRESSION) || parenthesized_super.is_some() => {
                let source = match c.filter(|c| t.kind(c.0) == SUPER_EXPRESSION) {
                    Some(c) => self.src(c.0),
                    None => match &self.e(parenthesized_super.unwrap()).kind {
                        ExprKind::QualifiedAccess { callee: Reference::Super { source, .. }, .. } => *source,
                        _ => Source::NONE,
                    },
                };
                (
                    Reference::Error { name: None, diagnostic: Box::new(Diagnostic::new(DiagnosticKind::SuperNotAllowed, "Super cannot be a callee")), source },
                    None,
                )
            }
            _ if parenthesized_argument.is_some() => (
                Reference::Named { name: *names::INVOKE, source: default_source.with_kind(Desugaring::ImplicitInvokeCall) },
                parenthesized_argument,
            ),
            None => (Reference::Error { name: None, diagnostic: Box::new(Diagnostic::syntax("Call has no callee")), source: default_source }, None),
            Some(c) => {
                let receiver = self.to_fir_expression_self(c.0, "Incorrect invoke receiver");
                (Reference::Named { name: *names::INVOKE, source: default_source.with_kind(Desugaring::ImplicitInvokeCall) }, Some(receiver))
            }
        }
    }

    fn visit_call_expression(&mut self, expression: KtCallExpression) -> ExprId {
        let t = self.t;
        // TODO(KT-22765) in upstream: `suspend { }` is a lambda with the suspend modifier.
        if self.settings.parse_lambda_with_suspend_modifier {
            if let Some(callee) = expression.callee_expression(t).filter(|c| t.kind(c.0) == REFERENCE_EXPRESSION) {
                let callee_name = KtSimpleNameExpression(callee.0);
                let is_selector_with_receiver = t
                    .parent(expression.0)
                    .and_then(|p| KtQualifiedExpression::cast(t, p))
                    .is_some_and(|q| q.selector_expression(t).map(|s| s.0) == Some(expression.0) && q.receiver_expression(t).is_some());
                let lambda_arguments: Vec<KtValueArgument> = expression.lambda_arguments(t).collect();
                let name_element_is_quoted = callee_name.referenced_name_element(t).is_some_and(|e| t.node_text(e).starts_with('`'));
                if callee_name.referenced_name(t) == "suspend"
                    && !is_selector_with_receiver
                    && expression.value_argument_list(t).is_none()
                    && lambda_arguments.len() == 1
                    && expression.type_argument_list(t).is_none()
                    && !name_element_is_quoted
                {
                    let argument = self.value_argument_to_fir(lambda_arguments[0]);
                    if let ExprKind::AnonymousFunction(f) = self.e(argument.expr).kind {
                        self.d_mut(f).modifiers.set(Modifiers::SUSPEND);
                    }
                    return argument.expr;
                }
            }
        }

        let source = self.src(expression.0);
        let (callee_reference, receiver_for_invoke) = self.split_to_callee_and_receiver(expression.callee_expression(t), source);
        let has_arguments = expression.value_argument_list(t).is_some() || expression.lambda_arguments(t).next().is_some();
        let result = if !has_arguments {
            self.expr(source, ExprKind::QualifiedAccess { callee: callee_reference, explicit_receiver: None, type_arguments: Vec::new().into(), resolved: None })
        } else {
            let callee_name = match &callee_reference {
                Reference::Named { name, .. } => *name,
                _ => *names::NO_NAME_PROVIDED_,
            };
            self.ctx.callee_names_for_lambda.push(Some(callee_name));
            let arguments = self.extract_arguments(&expression.value_arguments(t));
            self.ctx.callee_names_for_lambda.pop();
            self.expr(
                source,
                ExprKind::Call {
                    callee: callee_reference,
                    explicit_receiver: None,
                    type_arguments: Vec::new().into(),
                    arguments: arguments.into(),
                    origin: CallOrigin::Regular,
                    is_implicit_invoke: receiver_for_invoke.is_some(), is_call_with_explicit_receiver: false, resolved: None
                },
            )
        };
        let type_arguments = self.append_type_arguments(&expression.type_arguments(t));
        match &mut self.e_mut(result).kind {
            ExprKind::QualifiedAccess { explicit_receiver, type_arguments: ta, .. } | ExprKind::Call { explicit_receiver, type_arguments: ta, .. } => {
                *explicit_receiver = receiver_for_invoke;
                *ta = type_arguments.into();
            }
            _ => {}
        }
        self.pull_up_safe_call_if_necessary(result)
    }

    fn visit_array_access_expression(&mut self, expression: KtArrayAccessExpression) -> ExprId {
        let t = self.t;
        let set_argument = self.ctx.array_set_argument.remove(&expression.0);
        let is_get = set_argument.is_none();
        let source_node = if is_get { Some(expression.0) } else { t.parent(expression.0) };
        let source = source_node.map(|n| self.src(n)).unwrap_or(Source::NONE);
        let callee_source = self.fake(expression.0, Desugaring::ArrayAccessNameReference);
        let name = if is_get { *names::GET } else { *names::SET };
        let receiver = self.to_fir_expression(expression.array_expression(t).map(|e| e.0), "No array expression", expression.0);
        let mut arguments = Vec::new();
        for index in expression.index_expressions(t) {
            let e = self.to_fir_expression_self(index.0, "Incorrect index expression");
            arguments.push(positional(self.e(e).source, e));
        }
        if let Some(a) = set_argument {
            arguments.push(positional(self.e(a).source, a));
        }
        let call = self.call(source, Reference::Named { name, source: callee_source }, Some(receiver), arguments, CallOrigin::Operator);
        self.pull_up_safe_call_if_necessary(call)
    }

    fn visit_qualified_expression(&mut self, expression: KtQualifiedExpression) -> ExprId {
        let t = self.t;
        let source = self.src(expression.0);
        let receiver = match expression.receiver_expression(t) {
            Some(r) => self.to_fir_expression_self(r.0, "Incorrect receiver expression"),
            None => self.error_expr(source, Diagnostic::syntax("No receiver found in qualified expression")),
        };
        let Some(selector) = expression.selector_expression(t) else {
            return self.expr(
                source,
                ExprKind::Error { diagnostic: Diagnostic::syntax("Qualified expression without selector"), expression: Some(receiver), non_expression: None },
            );
        };
        let fir_selector = self.to_fir_expression_self(selector.0, "Incorrect selector expression");
        if self.is_qualified_access(fir_selector) {
            let kind = match t.kind(expression.0) {
                SAFE_ACCESS_EXPRESSION => Some(SafeCallKind::NullSafe),
                ERROR_SAFE_ACCESS_EXPRESSION => Some(SafeCallKind::ErrorSafe),
                _ => None,
            };
            if let Some(kind) = kind {
                self.e_mut(fir_selector).source = self.fake(expression.0, Desugaring::DesugaredSafeCallExpression);
                return self.create_safe_call(fir_selector, receiver, source, kind);
            }
            return self.convert_fir_selector(fir_selector, source, receiver);
        }
        if matches!(self.e(fir_selector).kind, ExprKind::Error { .. }) {
            return self.expr(
                source,
                ExprKind::QualifiedErrorAccess {
                    receiver,
                    selector: fir_selector,
                    diagnostic: Diagnostic::syntax("Qualified expression with unexpected selector"),
                },
            );
        }
        fir_selector
    }

    /// `convertFirSelector`.
    fn convert_fir_selector(&mut self, fir_selector: ExprId, source: Source, receiver: ExprId) -> ExprId {
        if self.is_implicit_invoke(fir_selector) {
            let old = self.e(fir_selector).clone();
            let ExprKind::Call { callee, explicit_receiver, type_arguments, arguments, origin, .. } = old.kind else { unreachable!() };
            let mut new_arguments = vec![positional(self.e(receiver).source, receiver)];
            new_arguments.extend(arguments);
            let e = self.expr(
                source,
                ExprKind::Call { callee, explicit_receiver, type_arguments, arguments: new_arguments.into(), origin, is_implicit_invoke: true, is_call_with_explicit_receiver: true, resolved: None },
            );
            let old_annotations = self.e_annotations(fir_selector).to_vec();
            self.set_e_annotations(e, old_annotations);
            return e;
        }
        self.set_explicit_receiver(fir_selector, receiver);
        self.e_mut(fir_selector).source = source;
        fir_selector
    }

    /// `createSafeCall`.
    fn create_safe_call(&mut self, selector: ExprId, receiver: ExprId, source: Source, kind: SafeCallKind) -> ExprId {
        let subject_source = self.e(receiver).source.with_kind(Desugaring::CheckedSafeCallSubject);
        let subject = self.expr(subject_source, ExprKind::CheckedSafeCallSubject { original_receiver: receiver });
        if self.is_implicit_invoke(selector) {
            let arg = positional(subject_source, subject);
            if let ExprKind::Call { arguments, .. } = &mut self.e_mut(selector).kind {
                arguments.insert(0, arg);
            }
        } else {
            self.set_explicit_receiver(selector, subject);
        }
        self.expr(source, ExprKind::SafeCall { receiver, subject, selector, kind })
    }

    fn visit_this_expression(&mut self, expression: KtThisExpression) -> ExprId {
        let t = self.t;
        let source = self.src(expression.0);
        let label = expression.label_name(t).map(Name::new);
        self.expr(
            source,
            ExprKind::QualifiedAccess {
                callee: Reference::This { label, source: source.with_kind(Desugaring::ReferenceInAtomicQualifiedAccess) },
                explicit_receiver: None,
                type_arguments: Vec::new().into(), resolved: None
            },
        )
    }

    fn visit_super_expression(&mut self, expression: KtSuperExpression) -> ExprId {
        let t = self.t;
        let source = self.src(expression.0);
        let label = expression.label_name(t).map(Name::new);
        let super_type = self.to_fir_or_implicit_type(expression.super_type_qualifier(t));
        self.expr(
            source,
            ExprKind::QualifiedAccess {
                callee: Reference::Super { label, super_type, source: source.with_kind(Desugaring::ReferenceInAtomicQualifiedAccess) },
                explicit_receiver: None,
                type_arguments: Vec::new().into(), resolved: None
            },
        )
    }

    fn visit_parenthesized_expression(&mut self, expression: KtParenthesizedExpression) -> ExprId {
        let t = self.t;
        let inner = expression.expression(t).map(|e| e.0);
        self.ctx.forward_label_usage_permission(expression.0, inner);
        self.to_fir_expression(inner, "Empty parentheses", expression.0)
    }

    fn visit_labeled_expression(&mut self, expression: KtLabeledExpression) -> Option<Fir> {
        let t = self.t;
        let base = expression.base_expression(t).map(|e| e.0);
        let is_repetitive_label = base.is_some_and(|b| t.kind(b) == LABELED_EXPRESSION);
        let mut forbidden = None;
        let mut label_source = Source::NONE;
        let result = match expression.target_label(t) {
            Some(label) => {
                let raw_name = label.referenced_name_element(t).map(|e| t.node_text(e)).unwrap_or("");
                // `getForbiddenLabelKind`: `isUnderscore` is vacuously true for an empty name.
                forbidden = if raw_name.chars().all(|c| c == '_') {
                    Some(DiagnosticKind::UnderscoreIsReserved)
                } else if is_repetitive_label {
                    Some(DiagnosticKind::MultipleLabelsAreForbidden)
                } else {
                    None
                };
                label_source = self.src(label.0);
                let fir_label = Label { name: Name::new(unquote_identifier(raw_name)), source: label_source };
                self.with_new_label(fir_label, base, |b| base.and_then(|n| b.convert_element(n)))
            }
            None => base.and_then(|n| self.convert_element(n)),
        };
        // `buildExpressionHandlingLabelErrors`
        let Some(element) = result else {
            let source = self.src(expression.0);
            return Some(Fir::Expr(self.error_expr(source, Diagnostic::syntax("Empty label"))));
        };
        let Some(kind) = forbidden else { return Some(element) };
        let message = match kind {
            DiagnosticKind::UnderscoreIsReserved => "Names _, __, ___, ..., are reserved in Kotlin",
            _ => "Multiple labels per statement are forbidden",
        };
        let (source, expression_, non_expression) = match element {
            Fir::Expr(e) if self.is_fir_expression(element) => (self.e(e).source, Some(e), None),
            Fir::Expr(e) => (self.e(e).source, None, Some(Stmt::Expr(e))),
            Fir::Decl(d) => (self.d(d).source, None, Some(Stmt::Decl(d))),
        };
        let diagnostic = Diagnostic { source: label_source, ..Diagnostic::new(kind, message) };
        Some(Fir::Expr(self.expr(source, ExprKind::Error { diagnostic, expression: expression_, non_expression })))
    }

    fn visit_annotated_expression(&mut self, expression: KtAnnotatedExpression) -> Option<Fir> {
        let t = self.t;
        let base = expression.base_expression(t).map(|e| e.0);
        self.ctx.forward_label_usage_permission(expression.0, base);
        let raw = base.and_then(|b| self.convert_element(b));
        let result = match raw {
            Some(r) => r,
            None => {
                let source = self.src(expression.0);
                Fir::Expr(self.error_expr(source, Diagnostic::new(DiagnosticKind::NotAnnotationContainer, "???")))
            }
        };
        let annotations = self.convert_annotation_entries(&expression.annotation_entries(t));
        match result {
            // `FirAnonymousFunctionExpression.annotations` are those of its anonymous function.
            Fir::Expr(e) if matches!(self.e_mut(e).kind, ExprKind::AnonymousFunction(_)) => {
                let ExprKind::AnonymousFunction(d) = self.e_mut(e).kind else { unreachable!() };
                self.d_mut(d).annotations.extend(annotations)
            }
            Fir::Expr(e) => self.add_e_annotations(e, annotations),
            Fir::Decl(d) => self.d_mut(d).annotations.extend(annotations),
        }
        Some(result)
    }

    fn visit_class_literal_expression(&mut self, expression: KtDoubleColonExpression) -> ExprId {
        let t = self.t;
        let argument = self.to_fir_expression_with(
            expression.receiver_expression(t).map(|e| e.0),
            expression.0,
            |b, e| !b.is_statement_like_expression(e),
            |_| Diagnostic::new(DiagnosticKind::UnsupportedClassLiteralsWithEmptyLhs, "No receiver in class literal"),
        );
        let source = self.src(expression.0);
        self.expr(source, ExprKind::GetClass { argument })
    }

    fn visit_callable_reference_expression(&mut self, expression: KtDoubleColonExpression) -> ExprId {
        let t = self.t;
        let callee = match expression.callable_reference(t) {
            Some(r) => Reference::Named { name: Name::identifier(r.referenced_name(t)), source: self.src(r.0) },
            None => Reference::Error { name: None, diagnostic: Box::new(Diagnostic::syntax("No callable reference")), source: self.src(expression.0) },
        };
        let explicit_receiver = expression.receiver_expression(t).map(|r| self.to_fir_expression_self(r.0, "Incorrect receiver expression"));
        let has_question_mark_at_lhs = expression.has_question_marks(t);
        // `errorValueArgumentList`: `::foo(args)`.
        let error_list = t
            .children(expression.0)
            .filter(|c| t.kind(*c) == ERROR_ELEMENT)
            .find_map(|e| t.children(e).find(|c| t.kind(*c) == VALUE_ARGUMENT_LIST));
        let error_arguments = error_list.map(|l| {
            let args: Vec<KtValueArgument> = KtValueArgumentList(l).arguments(t).collect();
            args.into_iter().map(|a| self.value_argument_to_fir(a).expr).collect()
        });
        let source = self.src(expression.0);
        self.expr(
            source,
            ExprKind::CallableReference { callee, explicit_receiver, has_question_mark_at_lhs, type_arguments: Vec::new().into(), error_arguments, resolved: None },
        )
    }

    fn visit_collection_literal_expression(&mut self, expression: KtCollectionLiteralExpression) -> ExprId {
        let t = self.t;
        let elements = expression
            .inner_expressions(t)
            .collect::<Vec<_>>()
            .into_iter()
            .map(|e| self.to_fir_expression_self(e.0, "Incorrect collection literal argument"))
            .collect();
        let source = self.src(expression.0);
        self.expr(source, ExprKind::CollectionLiteral { elements })
    }

    // ======================================================================= destructuring

    /// `visitDestructuringDeclaration` (local).
    fn visit_destructuring_declaration(&mut self, multi_declaration: KtDestructuringDeclaration) -> ExprId {
        let t = self.t;
        let initializer = self.to_fir_expression(
            multi_declaration.initializer(t).map(|e| e.0),
            "Initializer required for destructuring declaration",
            multi_declaration.0,
        );
        let annotations = self.extract_annotations(multi_declaration);
        let source = self.src(multi_declaration.0);
        let base_variable = self.generate_temporary_variable(source, *names::DESTRUCT_, initializer, None, annotations);
        // `generateDestructuringBlock`
        let mut statements = Vec::new();
        let container = self.loc(base_variable);
        self.add_destructuring_variables(&mut statements, multi_declaration, container, true, false, false, false);
        let block_source = self.fake(multi_declaration.0, Desugaring::DestructuringBlock);
        self.block(block_source, statements)
    }

    /// `destructuringKindOf`.
    fn destructuring_kind_of(&self, has_square_brackets: bool, is_full_form: bool) -> DestructuringKind {
        if has_square_brackets {
            DestructuringKind::PositionalWithSquareBrackets
        } else if is_full_form || self.settings.enable_name_based_destructuring_short_form {
            DestructuringKind::NameBased
        } else {
            DestructuringKind::PositionalWithParentheses
        }
    }

    /// `addDestructuringVariables`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn add_destructuring_variables(
        &mut self,
        destination: &mut Vec<Stmt>,
        multi_declaration: KtDestructuringDeclaration,
        container: DeclLoc,
        is_tmp_variable: bool,
        force_local: bool,
        is_member: bool,
        is_companion_block_member: bool,
    ) -> Vec<DeclId> {
        let t = self.t;
        let kind = self.destructuring_kind_of(multi_declaration.has_square_brackets(t), multi_declaration.is_full_form(t));
        if is_tmp_variable && container.key == self.key {
            destination.push(Stmt::Decl(container.id));
        }
        let mut out = Vec::new();
        for (index, entry) in multi_declaration.entries(t).into_iter().enumerate() {
            let v = self.build_destructuring_variable(container, entry, kind, force_local, index, is_member, is_companion_block_member);
            destination.push(Stmt::Decl(v));
            out.push(v);
        }
        out
    }

    /// `buildDestructuringVariable`.
    #[allow(clippy::too_many_arguments)]
    fn build_destructuring_variable(
        &mut self,
        container: DeclLoc,
        entry: KtDestructuringDeclarationEntry,
        kind: DestructuringKind,
        force_local: bool,
        index: usize,
        is_member: bool,
        is_companion_block_member: bool,
    ) -> DeclId {
        let t = self.t;
        let in_local_context = force_local || self.ctx.in_local_context;
        let local_entries = in_local_context && !is_member;
        let name = if entry.is_single_underscore(t) { *names::UNDERSCORE_FOR_UNUSED_VAR } else { safe_name(entry.name(t)) };
        let initializer_name = entry.initializer(t).map(|i| Name::identifier(i.referenced_name(t)));
        let entry_source = self.src(entry.0);
        let entry_initializer_node = entry.initializer(t).map(|i| i.0);
        let decl_id = self.reserve_decl();
        let this_loc = self.loc(decl_id);
        let (return_type, initializer, annotations) = self.with_container(local_entries, |b| {
            let return_type = b.to_fir_or_implicit_type(entry.type_reference(t));
            let build_initializer = |b: &mut Builder<'_>| -> ExprId {
                if kind == DestructuringKind::NameBased {
                    let entry_fake_source = b.fake(entry.0, Desugaring::DesugaredNameBasedDestructuring);
                    let initializer_fake_source =
                        entry_initializer_node.map(|n| b.fake(n, Desugaring::DesugaredNameBasedDestructuring)).unwrap_or(entry_fake_source);
                    if name == *names::UNDERSCORE_FOR_UNUSED_VAR && initializer_name.is_none() {
                        b.error_expr(
                            initializer_fake_source,
                            Diagnostic::new(DiagnosticKind::UnderscoreWithoutRenamingInDestructuring, "Underscore without renaming in destructuring"),
                        )
                    } else {
                        let receiver = b.generate_resolved_access_expression(entry_fake_source, container);
                        b.expr(
                            initializer_fake_source,
                            ExprKind::QualifiedAccess {
                                callee: Reference::Named { name: initializer_name.unwrap_or(name), source: initializer_fake_source },
                                explicit_receiver: Some(receiver),
                                type_arguments: Vec::new().into(), resolved: None
                            },
                        )
                    }
                } else {
                    // `toComponentCall`
                    let component_call_source = entry_source.with_kind(Desugaring::DesugaredComponentFunctionCall);
                    let receiver = b.generate_resolved_access_expression(component_call_source, container);
                    b.expr(
                        component_call_source,
                        ExprKind::ComponentCall {
                            callee: Reference::Named { name: Name::identifier(&format!("component{}", index + 1)), source: component_call_source },
                            receiver,
                            index: index as u32 + 1,
                            initializer_name: initializer_name.unwrap_or(name),
                            is_short_form_with_parentheses: kind == DestructuringKind::PositionalWithParentheses, resolved: None
                        },
                    )
                }
            };
            let initializer = if local_entries {
                let e = build_initializer(b);
                b.code_here(e)
            } else {
                b.with_body(build_initializer)
            };
            let annotations = b.extract_annotations(entry);
            (return_type, initializer, annotations)
        });
        let is_var = entry.is_var(t);
        let mut modifiers = Modifiers(Modifiers::FINAL);
        if local_entries {
            modifiers.set(Modifiers::LOCAL);
        } else {
            modifiers.set(Modifiers::PUBLIC);
        }
        if is_companion_block_member {
            modifiers.set(Modifiers::STATIC);
        }
        let mut property = local_property(return_type, Some(initializer), is_var);
        property.is_local = in_local_context;
        if !local_entries {
            let getter_source = entry_source.with_kind(Desugaring::DefaultAccessorGetter);
            let getter_type = self.copy_type_ref(self.type_loc(return_type), None);
            property.getter = Some(self.default_getter(getter_source, getter_type, modifiers.with(Modifiers::PUBLIC), Vec::new()));
            if is_var {
                let setter_source = entry_source.with_kind(Desugaring::DefaultAccessorSetter);
                let setter_type = self.copy_type_ref(self.type_loc(return_type), None);
                property.setter = Some(self.default_setter(setter_source, setter_type, None, modifiers.with(Modifiers::PUBLIC), Vec::new(), Vec::new()));
            }
        }
        let _ = this_loc;
        self.set_decl(
            decl_id,
            Decl { source: entry_source, name, origin: DeclOrigin::Source, modifiers, annotations: annotations.into(), kind: DeclKind::Property(property) },
        );
        decl_id
    }
}

// ------------------------------------------------------------------------------- helpers

pub(crate) fn positional(source: Source, expr: ExprId) -> Argument {
    Argument { source, kind: ArgumentKind::Positional, expr }
}

/// A local (or plain) property with the given type and initializer.
pub(crate) fn local_property(return_type: TypeRefId, initializer: Option<Code>, is_var: bool) -> PropertyDecl {
    PropertyDecl {
        is_var,
        type_parameters: Vec::new().into(),
        receiver: None,
        context_parameters: Vec::new().into(),
        return_type,
        initializer,
        delegate: None,
        getter: None,
        setter: None,
        backing_field: None,
        is_local: true,
        from_parameter: None,
        is_destructuring_container: false,
        destructuring_container: None,
        is_catch_parameter: false,
        is_for_loop_parameter: false,
        component_function: None,
    }
}

/// `toBinaryName()` (`OperatorConventions.BINARY_OPERATION_NAMES`).
fn binary_name(kind: SyntaxKind) -> Option<Name> {
    Some(match kind {
        MUL => *names::TIMES,
        PLUS => *names::PLUS,
        MINUS => *names::MINUS,
        DIV => *names::DIV,
        PERC => *names::REM,
        RANGE => *names::RANGE_TO,
        RANGE_UNTIL => *names::RANGE_UNTIL,
        _ => return None,
    })
}

/// `FirOperation.toAugmentedAssignSourceKind()`.
fn augmented_assign_source_kind(op: AugmentedOperator) -> Desugaring {
    match op {
        AugmentedOperator::PlusAssign => Desugaring::DesugaredPlusAssign,
        AugmentedOperator::MinusAssign => Desugaring::DesugaredMinusAssign,
        AugmentedOperator::TimesAssign => Desugaring::DesugaredTimesAssign,
        AugmentedOperator::DivAssign => Desugaring::DesugaredDivAssign,
        AugmentedOperator::RemAssign => Desugaring::DesugaredRemAssign,
    }
}

fn child_of_kind(t: &ktrs_syntax::SyntaxTree, n: NodeId, kind: SyntaxKind) -> Option<NodeId> {
    t.children(n).find(|c| t.kind(*c) == kind)
}
