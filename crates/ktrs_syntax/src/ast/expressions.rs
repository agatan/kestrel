//! Expressions: KtExpression and subclasses.
//!
//! Port of the expression classes of compiler/psi/psi-api (KtCallExpression, KtQualifiedExpression,
//! KtBinaryExpression, KtWhenExpression, KtStringTemplateEntry, ...) and of helpers from
//! psiUtil/ktPsiUtil.kt and psiUtil/psiUtils.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.

use super::*;
use crate::kind::SyntaxKind::*;

ast_node!(
    /// `KtExpression` (declarations included, as in PSI).
    KtExpression: CLASS | FUN | PROPERTY | DESTRUCTURING_DECLARATION | DESTRUCTURING_DECLARATION_ENTRY
        | OBJECT_DECLARATION | TYPEALIAS | ENUM_ENTRY | CLASS_INITIALIZER | SCRIPT_INITIALIZER
        | SECONDARY_CONSTRUCTOR | PRIMARY_CONSTRUCTOR | TYPE_PARAMETER | VALUE_PARAMETER
        | PROPERTY_ACCESSOR | BACKING_FIELD | SCRIPT | FUNCTION_LITERAL
        | CONSTRUCTOR_CALLEE | CONSTRUCTOR_DELEGATION_REFERENCE | NULL | BOOLEAN_CONSTANT | FLOAT_CONSTANT
        | CHARACTER_CONSTANT | INTEGER_CONSTANT | STRING_TEMPLATE | PARENTHESIZED | RETURN | THROW
        | CONTINUE | BREAK | IF | TRY | FOR | WHILE | DO_WHILE | BLOCK | LAMBDA_EXPRESSION
        | ANNOTATED_EXPRESSION | REFERENCE_EXPRESSION | ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION
        | OPERATION_REFERENCE | LABEL | THIS_EXPRESSION | SUPER_EXPRESSION | BINARY_EXPRESSION
        | BINARY_WITH_TYPE | IS_EXPRESSION | PREFIX_EXPRESSION | POSTFIX_EXPRESSION | LABELED_EXPRESSION
        | CALL_EXPRESSION | ARRAY_ACCESS_EXPRESSION | DOT_QUALIFIED_EXPRESSION
        | CALLABLE_REFERENCE_EXPRESSION | CLASS_LITERAL_EXPRESSION | SAFE_ACCESS_EXPRESSION
        | ERROR_SAFE_ACCESS_EXPRESSION | OBJECT_LITERAL | WHEN | COLLECTION_LITERAL_EXPRESSION
);

impl KtExpression {
    /// `unwrapParenthesesLabelsAndAnnotations()` / `KtPsiUtil.safeDeparenthesize`-like unwrapping
    /// of `(..)`, `label@ ..` and `@Ann ..`.
    pub fn unwrap_parentheses_labels_and_annotations(self, t: &SyntaxTree) -> KtExpression {
        let mut cur = self;
        loop {
            let next = match t.kind(cur.0) {
                PARENTHESIZED | LABELED_EXPRESSION | ANNOTATED_EXPRESSION => child_cast::<KtExpression>(t, cur.0),
                _ => None,
            };
            match next {
                Some(n) => cur = n,
                None => return cur,
            }
        }
    }
    /// `getQualifiedExpressionForSelector()`: the parent qualified expression if this is its
    /// selector.
    pub fn qualified_expression_for_selector(self, t: &SyntaxTree) -> Option<KtQualifiedExpression> {
        let parent = KtQualifiedExpression::cast(t, t.parent(self.0)?)?;
        (parent.selector_expression(t) == Some(self)).then_some(parent)
    }
    /// `isContractDescriptionCallPsiCheck()`.
    pub fn is_contract_description_call_psi_check(self, t: &SyntaxTree) -> bool {
        match t.kind(self.0) {
            CALL_EXPRESSION => KtCallExpression(self.0).callee_expression(t).is_some_and(|c| c.text(t) == "contract"),
            DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION | ERROR_SAFE_ACCESS_EXPRESSION => {
                let q = KtQualifiedExpression(self.0);
                match q.selector_expression(t) {
                    Some(s) => {
                        q.receiver_expression(t).is_some_and(|r| r.text(t) == "kotlin.contracts")
                            && s.is_contract_description_call_psi_check(t)
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }
    pub fn is_declaration(self, t: &SyntaxTree) -> bool {
        is_declaration_kind(t.kind(self.0))
    }
}

// ------------------------------------------------------------------------------- blocks, lambdas

ast_node!(
    /// `KtBlockExpression`.
    KtBlockExpression: BLOCK
);

impl KtBlockExpression {
    /// `getStatements()`.
    pub fn statements(self, t: &SyntaxTree) -> impl Iterator<Item = KtExpression> + '_ {
        children_cast::<KtExpression>(t, self.0)
    }
    /// `getFirstStatement()`.
    pub fn first_statement(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    pub fn l_brace(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, LBRACE)
    }
    pub fn r_brace(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, RBRACE)
    }
}

ast_node!(
    /// `KtLambdaExpression`.
    KtLambdaExpression: LAMBDA_EXPRESSION
);

impl KtLambdaExpression {
    /// `getFunctionLiteral()`.
    pub fn function_literal(self, t: &SyntaxTree) -> Option<KtFunctionLiteral> {
        child(t, self.0, FUNCTION_LITERAL).map(KtFunctionLiteral)
    }
    pub fn value_parameters(self, t: &SyntaxTree) -> Vec<KtParameter> {
        self.function_literal(t).map(|f| f.value_parameters(t)).unwrap_or_default()
    }
    pub fn body_expression(self, t: &SyntaxTree) -> Option<KtBlockExpression> {
        self.function_literal(t)?.body_expression(t)
    }
}

ast_node!(
    /// `KtObjectLiteralExpression`.
    KtObjectLiteralExpression: OBJECT_LITERAL
);

impl KtObjectLiteralExpression {
    /// `getObjectDeclaration()`.
    pub fn object_declaration(self, t: &SyntaxTree) -> Option<KtObjectDeclaration> {
        child(t, self.0, OBJECT_DECLARATION).map(KtObjectDeclaration)
    }
}

// ------------------------------------------------------------------------------- names

ast_node!(
    /// `KtSimpleNameExpression` (`KtNameReferenceExpression`, `KtOperationReferenceExpression`,
    /// `KtLabelReferenceExpression`, `KtEnumEntrySuperclassReferenceExpression`).
    KtSimpleNameExpression: REFERENCE_EXPRESSION | OPERATION_REFERENCE | LABEL | ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION
);

impl KtSimpleNameExpression {
    /// `getReferencedNameElement()`: the token carrying the name (`IDENTIFIER`, `this`, an
    /// operation sign, ...).
    pub fn referenced_name_element(self, t: &SyntaxTree) -> Option<NodeId> {
        if t.kind(self.0) == LABEL {
            return t.children(self.0).find(|c| t.kind(*c) != AT && !t.kind(*c).is_trivia());
        }
        t.child_nodes(self.0).next()
    }
    /// `getIdentifier()` (`KtNameReferenceExpression`).
    pub fn identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    /// `getReferencedName()`: unquoted name text.
    pub fn referenced_name(self, t: &SyntaxTree) -> &str {
        match self.referenced_name_element(t) {
            Some(e) => unquote_identifier_or_field_reference(t.node_text(e)),
            None => "",
        }
    }
    /// `getReferencedNameElementType()`.
    pub fn referenced_name_element_type(self, t: &SyntaxTree) -> Option<SyntaxKind> {
        self.referenced_name_element(t).map(|e| t.kind(e))
    }
    /// `KtOperationReferenceExpression.operationSignTokenType`.
    pub fn operation_sign_token_type(self, t: &SyntaxTree) -> Option<SyntaxKind> {
        self.referenced_name_element_type(t)
    }
}

/// `KtExpressionWithLabel.getTargetLabel()` for any labeled element (`return@l`, `this@l`, ...).
pub fn target_label(t: &SyntaxTree, n: NodeId) -> Option<KtSimpleNameExpression> {
    let q = child(t, n, LABEL_QUALIFIER)?;
    child(t, q, LABEL).map(KtSimpleNameExpression)
}

/// `KtExpressionWithLabel.getLabelName()`.
pub fn label_name(t: &SyntaxTree, n: NodeId) -> Option<&str> {
    target_label(t, n).map(|l| l.referenced_name(t))
}

ast_node!(
    /// `KtExpressionWithLabel` (`return`, `break`, `continue`, `this`, `super`).
    KtExpressionWithLabel: RETURN | BREAK | CONTINUE | THIS_EXPRESSION | SUPER_EXPRESSION
);

impl KtExpressionWithLabel {
    pub fn target_label(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        target_label(t, self.0)
    }
    pub fn label_qualifier(self, t: &SyntaxTree) -> Option<KtContainerNode> {
        child(t, self.0, LABEL_QUALIFIER).map(KtContainerNode)
    }
    pub fn label_name(self, t: &SyntaxTree) -> Option<&str> {
        label_name(t, self.0)
    }
}

ast_node!(
    /// `KtThisExpression`.
    KtThisExpression: THIS_EXPRESSION
);

impl KtThisExpression {
    pub fn label_name(self, t: &SyntaxTree) -> Option<&str> {
        label_name(t, self.0)
    }
    pub fn instance_reference(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        child(t, self.0, REFERENCE_EXPRESSION).map(KtSimpleNameExpression)
    }
}

ast_node!(
    /// `KtSuperExpression`.
    KtSuperExpression: SUPER_EXPRESSION
);

impl KtSuperExpression {
    pub fn label_name(self, t: &SyntaxTree) -> Option<&str> {
        label_name(t, self.0)
    }
    /// `getSuperTypeQualifier()`: `T` of `super<T>`.
    pub fn super_type_qualifier(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
}

// ------------------------------------------------------------------------------- calls

ast_node!(
    /// `KtCallExpression`.
    KtCallExpression: CALL_EXPRESSION
);

impl KtCallExpression {
    /// `getCalleeExpression()`.
    pub fn callee_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    pub fn value_argument_list(self, t: &SyntaxTree) -> Option<KtValueArgumentList> {
        child(t, self.0, VALUE_ARGUMENT_LIST).map(KtValueArgumentList)
    }
    /// `getLambdaArguments()`.
    pub fn lambda_arguments(self, t: &SyntaxTree) -> impl Iterator<Item = KtValueArgument> + '_ {
        children(t, self.0, LAMBDA_ARGUMENT).map(KtValueArgument)
    }
    /// `getValueArguments()`: parenthesized arguments followed by trailing lambdas.
    pub fn value_arguments(self, t: &SyntaxTree) -> Vec<KtValueArgument> {
        let mut out: Vec<KtValueArgument> = self.value_argument_list(t).map(|l| l.arguments(t).collect()).unwrap_or_default();
        out.extend(self.lambda_arguments(t));
        out
    }
    pub fn type_argument_list(self, t: &SyntaxTree) -> Option<KtTypeArgumentList> {
        child(t, self.0, TYPE_ARGUMENT_LIST).map(KtTypeArgumentList)
    }
    pub fn type_arguments(self, t: &SyntaxTree) -> Vec<KtTypeProjection> {
        self.type_argument_list(t).map(|l| l.arguments(t).collect()).unwrap_or_default()
    }
}

ast_node!(
    /// `KtQualifiedExpression` (`KtDotQualifiedExpression`, `KtSafeQualifiedExpression`,
    /// `KtErrorSafeQualifiedExpression`).
    KtQualifiedExpression: DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION | ERROR_SAFE_ACCESS_EXPRESSION
);

impl KtQualifiedExpression {
    /// `operationTokenNode` (`.`, `?.`, `!.`).
    pub fn operation_token_node(self, t: &SyntaxTree) -> Option<NodeId> {
        t.children(self.0).find(|c| matches!(t.kind(*c), DOT | SAFE_ACCESS | ERROR_SAFE_ACCESS))
    }
    /// `receiverExpressionOrNull`.
    pub fn receiver_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        let op = self.operation_token_node(t)?;
        prev_siblings(t, op).find_map(|c| KtExpression::cast(t, c))
    }
    /// `selectorExpression`.
    pub fn selector_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        let op = self.operation_token_node(t)?;
        next_siblings(t, op).find_map(|c| KtExpression::cast(t, c))
    }
    pub fn is_safe(self, t: &SyntaxTree) -> bool {
        t.kind(self.0) == SAFE_ACCESS_EXPRESSION
    }
}

ast_node!(
    /// `KtArrayAccessExpression`.
    KtArrayAccessExpression: ARRAY_ACCESS_EXPRESSION
);

impl KtArrayAccessExpression {
    pub fn array_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    pub fn indices_node(self, t: &SyntaxTree) -> Option<KtContainerNode> {
        child(t, self.0, INDICES).map(KtContainerNode)
    }
    pub fn index_expressions(self, t: &SyntaxTree) -> Vec<KtExpression> {
        self.indices_node(t).map(|i| children_cast::<KtExpression>(t, i.0).collect()).unwrap_or_default()
    }
}

ast_node!(
    /// `KtDoubleColonExpression` (`KtCallableReferenceExpression`, `KtClassLiteralExpression`).
    KtDoubleColonExpression: CALLABLE_REFERENCE_EXPRESSION | CLASS_LITERAL_EXPRESSION
);

impl KtDoubleColonExpression {
    /// `receiverExpression`: the first child if it is an expression.
    pub fn receiver_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        let first = t.children(self.0).next()?;
        KtExpression::cast(t, first)
    }
    /// `hasQuestionMarks`.
    pub fn has_question_marks(self, t: &SyntaxTree) -> bool {
        for c in t.children(self.0) {
            match t.kind(c) {
                QUEST => return true,
                COLONCOLON => return false,
                _ => {}
            }
        }
        false
    }
    pub fn find_colon_colon(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, COLONCOLON)
    }
    /// `isEmptyLHS`.
    pub fn is_empty_lhs(self, t: &SyntaxTree) -> bool {
        self.find_colon_colon(t).is_some_and(|cc| t.children(self.0).next() == Some(cc))
    }
    /// `KtCallableReferenceExpression.getCallableReference()`.
    pub fn callable_reference(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        let cc = self.find_colon_colon(t)?;
        next_siblings(t, cc).find_map(|c| KtSimpleNameExpression::cast(t, c))
    }
}

ast_node!(
    /// `KtCollectionLiteralExpression` (`[a, b]`).
    KtCollectionLiteralExpression: COLLECTION_LITERAL_EXPRESSION
);

impl KtCollectionLiteralExpression {
    pub fn inner_expressions(self, t: &SyntaxTree) -> impl Iterator<Item = KtExpression> + '_ {
        children_cast::<KtExpression>(t, self.0)
    }
}

// ------------------------------------------------------------------------------- operators

ast_node!(
    /// `KtBinaryExpression`.
    KtBinaryExpression: BINARY_EXPRESSION
);

impl KtBinaryExpression {
    pub fn operation_reference(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        child(t, self.0, OPERATION_REFERENCE).map(KtSimpleNameExpression)
    }
    /// `getOperationToken()`.
    pub fn operation_token(self, t: &SyntaxTree) -> Option<SyntaxKind> {
        self.operation_reference(t)?.referenced_name_element_type(t)
    }
    /// `getLeft()`.
    pub fn left(self, t: &SyntaxTree) -> Option<KtExpression> {
        let op = self.operation_reference(t)?;
        prev_siblings(t, op.0).find_map(|c| KtExpression::cast(t, c))
    }
    /// `getRight()`.
    pub fn right(self, t: &SyntaxTree) -> Option<KtExpression> {
        let op = self.operation_reference(t)?;
        next_siblings(t, op.0).find_map(|c| KtExpression::cast(t, c))
    }
    /// `tryFlattenStringConcatenationArguments()`: the string templates of a `"a" + "b" + ...`
    /// concatenation of literals, or `None`.
    pub fn try_flatten_string_concatenation_arguments(self, t: &SyntaxTree) -> Option<Vec<KtStringTemplateExpression>> {
        if self.operation_token(t) != Some(PLUS) {
            return None;
        }
        let mut input = vec![self.0];
        let mut output = std::collections::VecDeque::new();
        while let Some(node) = input.pop() {
            match t.kind(node) {
                BINARY_EXPRESSION => {
                    let b = KtBinaryExpression(node);
                    if b.operation_token(t) != Some(PLUS) {
                        return None;
                    }
                    input.push(b.left(t)?.0);
                    input.push(b.right(t)?.0);
                }
                STRING_TEMPLATE => output.push_front(KtStringTemplateExpression(node)),
                _ => return None,
            }
        }
        Some(output.into())
    }
}

ast_node!(
    /// `KtBinaryExpressionWithTypeRHS` (`as`, `as?`).
    KtBinaryExpressionWithTypeRHS: BINARY_WITH_TYPE
);

impl KtBinaryExpressionWithTypeRHS {
    pub fn left(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    /// `getRight()`.
    pub fn right(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    pub fn operation_reference(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        child(t, self.0, OPERATION_REFERENCE).map(KtSimpleNameExpression)
    }
}

ast_node!(
    /// `KtIsExpression`.
    KtIsExpression: IS_EXPRESSION
);

impl KtIsExpression {
    pub fn left_hand_side(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    pub fn operation_reference(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        child(t, self.0, OPERATION_REFERENCE).map(KtSimpleNameExpression)
    }
    /// `isNegated()`.
    pub fn is_negated(self, t: &SyntaxTree) -> bool {
        self.operation_reference(t).and_then(|o| o.referenced_name_element_type(t)) == Some(NOT_IS)
    }
}

ast_node!(
    /// `KtUnaryExpression` (`KtPrefixExpression`, `KtPostfixExpression`).
    KtUnaryExpression: PREFIX_EXPRESSION | POSTFIX_EXPRESSION
);

impl KtUnaryExpression {
    pub fn operation_reference(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        child(t, self.0, OPERATION_REFERENCE).map(KtSimpleNameExpression)
    }
    pub fn operation_token(self, t: &SyntaxTree) -> Option<SyntaxKind> {
        self.operation_reference(t)?.referenced_name_element_type(t)
    }
    pub fn is_prefix(self, t: &SyntaxTree) -> bool {
        t.kind(self.0) == PREFIX_EXPRESSION
    }
    /// `getBaseExpression()`.
    pub fn base_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        let op = self.operation_reference(t)?;
        if self.is_prefix(t) {
            next_siblings(t, op.0).find_map(|c| KtExpression::cast(t, c))
        } else {
            prev_siblings(t, op.0).find_map(|c| KtExpression::cast(t, c))
        }
    }
}

ast_node!(
    /// `KtParenthesizedExpression`.
    KtParenthesizedExpression: PARENTHESIZED
);

impl KtParenthesizedExpression {
    pub fn expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
}

ast_node!(
    /// `KtLabeledExpression`.
    KtLabeledExpression: LABELED_EXPRESSION
);

impl KtLabeledExpression {
    pub fn target_label(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        target_label(t, self.0)
    }
    pub fn label_name(self, t: &SyntaxTree) -> Option<&str> {
        label_name(t, self.0)
    }
    /// `getBaseExpression()`.
    pub fn base_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
}

ast_node!(
    /// `KtAnnotatedExpression`.
    KtAnnotatedExpression: ANNOTATED_EXPRESSION
);

impl KtAnnotatedExpression {
    pub fn base_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    pub fn annotation_entries(self, t: &SyntaxTree) -> Vec<KtAnnotationEntry> {
        annotation_entries_of(t, self.0)
    }
}

// ------------------------------------------------------------------------------- literals

ast_node!(
    /// `KtConstantExpression`.
    KtConstantExpression: NULL | BOOLEAN_CONSTANT | FLOAT_CONSTANT | CHARACTER_CONSTANT | INTEGER_CONSTANT
);

ast_node!(
    /// `KtStringTemplateExpression`.
    KtStringTemplateExpression: STRING_TEMPLATE
);

impl KtStringTemplateExpression {
    /// `getEntries()`.
    pub fn entries(self, t: &SyntaxTree) -> impl Iterator<Item = KtStringTemplateEntry> + '_ {
        children_cast::<KtStringTemplateEntry>(t, self.0)
    }
    /// `getInterpolationPrefix()` (`$$` of multi-dollar strings).
    pub fn interpolation_prefix(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, STRING_INTERPOLATION_PREFIX)
    }
    /// `hasInterpolation()`.
    pub fn has_interpolation(self, t: &SyntaxTree) -> bool {
        self.entries(t).any(|e| e.is_with_expression(t))
    }
}

ast_node!(
    /// `KtStringTemplateEntry`.
    KtStringTemplateEntry: LONG_STRING_TEMPLATE_ENTRY | SHORT_STRING_TEMPLATE_ENTRY | LITERAL_STRING_TEMPLATE_ENTRY
        | ESCAPE_STRING_TEMPLATE_ENTRY
);

impl KtStringTemplateEntry {
    /// `KtStringTemplateEntryWithExpression`.
    pub fn is_with_expression(self, t: &SyntaxTree) -> bool {
        matches!(t.kind(self.0), LONG_STRING_TEMPLATE_ENTRY | SHORT_STRING_TEMPLATE_ENTRY)
    }
    /// `getExpression()`.
    pub fn expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
}

// ------------------------------------------------------------------------------- jumps

ast_node!(
    /// `KtReturnExpression`.
    KtReturnExpression: RETURN
);

impl KtReturnExpression {
    /// `getReturnedExpression()`.
    pub fn returned_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    pub fn target_label(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        target_label(t, self.0)
    }
    pub fn label_name(self, t: &SyntaxTree) -> Option<&str> {
        label_name(t, self.0)
    }
}

ast_node!(
    /// `KtThrowExpression`.
    KtThrowExpression: THROW
);

impl KtThrowExpression {
    pub fn thrown_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
}

// ------------------------------------------------------------------------------- control flow

ast_node!(
    /// `KtIfExpression`.
    KtIfExpression: IF
);

impl KtIfExpression {
    pub fn condition(self, t: &SyntaxTree) -> Option<KtExpression> {
        child(t, self.0, CONDITION).and_then(|c| KtContainerNode(c).expression(t))
    }
    pub fn then(self, t: &SyntaxTree) -> Option<KtExpression> {
        child(t, self.0, THEN).and_then(|c| KtContainerNode(c).expression(t))
    }
    /// `getElse()`.
    pub fn else_(self, t: &SyntaxTree) -> Option<KtExpression> {
        child(t, self.0, ELSE).and_then(|c| KtContainerNode(c).expression(t))
    }
    pub fn else_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, ELSE_KEYWORD)
    }
    pub fn if_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IF_KEYWORD)
    }
}

ast_node!(
    /// `KtWhenExpression`.
    KtWhenExpression: WHEN
);

impl KtWhenExpression {
    pub fn entries(self, t: &SyntaxTree) -> impl Iterator<Item = KtWhenEntry> + '_ {
        children(t, self.0, WHEN_ENTRY).map(KtWhenEntry)
    }
    /// `getSubjectVariable()`.
    pub fn subject_variable(self, t: &SyntaxTree) -> Option<KtProperty> {
        child(t, self.0, PROPERTY).map(KtProperty)
    }
    /// `getSubjectExpression()` (the subject variable declaration if there is one).
    pub fn subject_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    pub fn when_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, WHEN_KEYWORD)
    }
    /// `getElseExpression()`.
    pub fn else_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        self.entries(t).find(|e| e.is_else(t)).and_then(|e| e.expression(t))
    }
}

ast_node!(
    /// `KtWhenEntry`.
    KtWhenEntry: WHEN_ENTRY
);

impl KtWhenEntry {
    pub fn is_else(self, t: &SyntaxTree) -> bool {
        self.else_keyword(t).is_some()
    }
    pub fn else_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, ELSE_KEYWORD)
    }
    /// `getExpression()`: the branch body.
    pub fn expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    /// `getConditions()`.
    pub fn conditions(self, t: &SyntaxTree) -> Vec<KtWhenCondition> {
        t.children(self.0).filter_map(|c| KtWhenCondition::cast(t, c)).collect()
    }
    /// `getGuard()`.
    pub fn guard(self, t: &SyntaxTree) -> Option<KtWhenEntryGuard> {
        child(t, self.0, WHEN_ENTRY_GUARD).map(KtWhenEntryGuard)
    }
    pub fn arrow(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, ARROW)
    }
}

ast_node!(
    /// `KtWhenEntryGuard` (`if (cond)` after when conditions).
    KtWhenEntryGuard: WHEN_ENTRY_GUARD
);

impl KtWhenEntryGuard {
    pub fn expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
}

/// `KtWhenCondition`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KtWhenCondition {
    /// `KtWhenConditionWithExpression`.
    WithExpression(NodeId),
    /// `KtWhenConditionInRange`.
    InRange(NodeId),
    /// `KtWhenConditionIsPattern`.
    IsPattern(NodeId),
}

impl KtWhenCondition {
    pub fn cast(t: &SyntaxTree, n: NodeId) -> Option<KtWhenCondition> {
        Some(match t.kind(n) {
            WHEN_CONDITION_EXPRESSION => KtWhenCondition::WithExpression(n),
            WHEN_CONDITION_IN_RANGE => KtWhenCondition::InRange(n),
            WHEN_CONDITION_IS_PATTERN => KtWhenCondition::IsPattern(n),
            _ => return None,
        })
    }
    pub fn node(self) -> NodeId {
        match self {
            KtWhenCondition::WithExpression(n) | KtWhenCondition::InRange(n) | KtWhenCondition::IsPattern(n) => n,
        }
    }
    /// The condition expression (`KtWhenConditionWithExpression.getExpression()`) or range
    /// (`KtWhenConditionInRange.getRangeExpression()`).
    pub fn expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        match self {
            KtWhenCondition::WithExpression(n) | KtWhenCondition::InRange(n) => {
                t.children(n).filter(|c| t.kind(*c) != OPERATION_REFERENCE).find_map(|c| KtExpression::cast(t, c))
            }
            KtWhenCondition::IsPattern(_) => None,
        }
    }
    /// `getOperationReference()` of an in-range condition.
    pub fn operation_reference(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        child(t, self.node(), OPERATION_REFERENCE).map(KtSimpleNameExpression)
    }
    /// `isNegated()` (`!in` / `!is`).
    pub fn is_negated(self, t: &SyntaxTree) -> bool {
        match self {
            KtWhenCondition::InRange(_) => {
                self.operation_reference(t).and_then(|o| o.referenced_name_element_type(t)) == Some(NOT_IN)
            }
            KtWhenCondition::IsPattern(n) => has_child(t, n, NOT_IS),
            KtWhenCondition::WithExpression(_) => false,
        }
    }
    /// `KtWhenConditionIsPattern.getTypeReference()`.
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.node(), TYPE_REFERENCE).map(KtTypeReference)
    }
}

ast_node!(
    /// `KtTryExpression`.
    KtTryExpression: TRY
);

impl KtTryExpression {
    pub fn try_block(self, t: &SyntaxTree) -> Option<KtBlockExpression> {
        child(t, self.0, BLOCK).map(KtBlockExpression)
    }
    pub fn catch_clauses(self, t: &SyntaxTree) -> impl Iterator<Item = KtCatchClause> + '_ {
        children(t, self.0, CATCH).map(KtCatchClause)
    }
    pub fn finally_block(self, t: &SyntaxTree) -> Option<KtFinallySection> {
        child(t, self.0, FINALLY).map(KtFinallySection)
    }
}

ast_node!(
    /// `KtCatchClause`.
    KtCatchClause: CATCH
);

impl KtCatchClause {
    pub fn parameter_list(self, t: &SyntaxTree) -> Option<KtParameterList> {
        child(t, self.0, VALUE_PARAMETER_LIST).map(KtParameterList)
    }
    /// `getCatchParameter()`.
    pub fn catch_parameter(self, t: &SyntaxTree) -> Option<KtParameter> {
        self.parameter_list(t)?.parameters(t).next()
    }
    /// `getCatchBody()`.
    pub fn catch_body(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
}

ast_node!(
    /// `KtFinallySection`.
    KtFinallySection: FINALLY
);

impl KtFinallySection {
    /// `getFinalExpression()`.
    pub fn final_expression(self, t: &SyntaxTree) -> Option<KtBlockExpression> {
        child(t, self.0, BLOCK).map(KtBlockExpression)
    }
}

ast_node!(
    /// `KtLoopExpression` (`for`, `while`, `do-while`).
    KtLoopExpression: FOR | WHILE | DO_WHILE
);

impl KtLoopExpression {
    /// `getBody()`.
    pub fn body(self, t: &SyntaxTree) -> Option<KtExpression> {
        child(t, self.0, BODY).and_then(|c| KtContainerNode(c).expression(t))
    }
    /// `getCondition()` of `while`/`do-while`.
    pub fn condition(self, t: &SyntaxTree) -> Option<KtExpression> {
        child(t, self.0, CONDITION).and_then(|c| KtContainerNode(c).expression(t))
    }
    /// `KtForExpression.getLoopParameter()`.
    pub fn loop_parameter(self, t: &SyntaxTree) -> Option<KtParameter> {
        child(t, self.0, VALUE_PARAMETER).map(KtParameter)
    }
    /// `KtForExpression.getLoopRange()`.
    pub fn loop_range(self, t: &SyntaxTree) -> Option<KtExpression> {
        child(t, self.0, LOOP_RANGE).and_then(|c| KtContainerNode(c).expression(t))
    }
}
