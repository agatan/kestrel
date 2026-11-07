//! KtPsi-style accessors over the flat CST, used by the detekt rule ports.
//!
//! The CST has the same node kinds and shapes as IntelliJ PSI, so these helpers mirror the
//! `org.jetbrains.kotlin.psi` API (`KtNamedFunction.valueParameters`, `KtClass.isInterface()`,
//! `KtPsiUtil.deparenthesize`, ...) and the detekt-psi-utils extensions
//! (detekt-psi-utils/src/main/kotlin/dev/detekt/psi, Copyright detekt contributors,
//! Apache License 2.0; modified: translated to Rust).
//!
//! All functions are methods of the [`Psi`] extension trait on [`SyntaxTree`].

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

/// Whether `kind` is a `KtExpression` node (including declarations, which are expressions in PSI).
pub fn is_expression(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        NULL | BOOLEAN_CONSTANT
            | FLOAT_CONSTANT
            | CHARACTER_CONSTANT
            | INTEGER_CONSTANT
            | STRING_TEMPLATE
            | PARENTHESIZED
            | RETURN
            | THROW
            | CONTINUE
            | BREAK
            | IF
            | TRY
            | FOR
            | WHILE
            | DO_WHILE
            | BLOCK
            | LAMBDA_EXPRESSION
            | ANNOTATED_EXPRESSION
            | REFERENCE_EXPRESSION
            | ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION
            | OPERATION_REFERENCE
            | LABEL
            | THIS_EXPRESSION
            | SUPER_EXPRESSION
            | BINARY_EXPRESSION
            | BINARY_WITH_TYPE
            | IS_EXPRESSION
            | PREFIX_EXPRESSION
            | POSTFIX_EXPRESSION
            | LABELED_EXPRESSION
            | CALL_EXPRESSION
            | ARRAY_ACCESS_EXPRESSION
            | DOT_QUALIFIED_EXPRESSION
            | CALLABLE_REFERENCE_EXPRESSION
            | CLASS_LITERAL_EXPRESSION
            | SAFE_ACCESS_EXPRESSION
            | OBJECT_LITERAL
            | WHEN
            | COLLECTION_LITERAL_EXPRESSION
            | FUNCTION_LITERAL
            | CLASS
            | OBJECT_DECLARATION
            | FUN
            | PROPERTY
            | TYPEALIAS
            | DESTRUCTURING_DECLARATION
    )
}

/// Declarations (`KtDeclaration`).
pub fn is_declaration(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        CLASS
            | OBJECT_DECLARATION
            | FUN
            | PROPERTY
            | TYPEALIAS
            | DESTRUCTURING_DECLARATION
            | ENUM_ENTRY
            | CLASS_INITIALIZER
            | SCRIPT_INITIALIZER
            | SECONDARY_CONSTRUCTOR
            | PRIMARY_CONSTRUCTOR
            | PROPERTY_ACCESSOR
            | VALUE_PARAMETER
            | TYPE_PARAMETER
            | DESTRUCTURING_DECLARATION_ENTRY
            | FUNCTION_LITERAL
    )
}

/// `KtNamedDeclaration` kinds.
pub fn is_named_declaration(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        CLASS
            | OBJECT_DECLARATION
            | FUN
            | PROPERTY
            | TYPEALIAS
            | ENUM_ENTRY
            | VALUE_PARAMETER
            | TYPE_PARAMETER
            | DESTRUCTURING_DECLARATION_ENTRY
            | SECONDARY_CONSTRUCTOR
            | PRIMARY_CONSTRUCTOR
    )
}

/// Strip backticks like `KtPsiUtil.unquoteIdentifier`.
pub fn unquote(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('`') && s.ends_with('`') {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

pub trait Psi {
    fn tree(&self) -> &SyntaxTree;

    // ---------------------------------------------------------------- generic navigation

    /// Children that are not whitespace/comments.
    fn code_children(&self, id: NodeId) -> Vec<NodeId> {
        self.tree().child_nodes(id).collect()
    }
    /// First child of one of `kinds`.
    fn child_of_kinds(&self, id: NodeId, kinds: &[SyntaxKind]) -> Option<NodeId> {
        let t = self.tree();
        t.children(id).find(|c| kinds.contains(&t.kind(*c)))
    }
    /// Children of `kind`.
    fn children_of_kind(&self, id: NodeId, kind: SyntaxKind) -> impl Iterator<Item = NodeId> + '_ {
        let t = self.tree();
        t.children(id).filter(move |c| t.kind(*c) == kind)
    }
    /// `getStrictParentOfType` for any of `kinds`.
    fn strict_parent_of_kinds(&self, id: NodeId, kinds: &[SyntaxKind]) -> Option<NodeId> {
        let t = self.tree();
        t.ancestors(id).find(|a| kinds.contains(&t.kind(*a)))
    }
    /// `getNonStrictParentOfType` for any of `kinds`.
    fn parent_or_self_of_kinds(&self, id: NodeId, kinds: &[SyntaxKind]) -> Option<NodeId> {
        let t = self.tree();
        if kinds.contains(&t.kind(id)) {
            Some(id)
        } else {
            self.strict_parent_of_kinds(id, kinds)
        }
    }
    /// Descendants (excluding `id`) of `kind`, preorder.
    fn descendants_of_kind(&self, id: NodeId, kind: SyntaxKind) -> impl Iterator<Item = NodeId> + '_ {
        let t = self.tree();
        t.descendants(id).filter(move |c| t.kind(*c) == kind)
    }
    /// `isPartOf<KtStringTemplateEntry>()`.
    fn is_part_of_string(&self, id: NodeId) -> bool {
        self.parent_or_self_of_kinds(
            id,
            &[LITERAL_STRING_TEMPLATE_ENTRY, SHORT_STRING_TEMPLATE_ENTRY, LONG_STRING_TEMPLATE_ENTRY, ESCAPE_STRING_TEMPLATE_ENTRY],
        )
        .is_some()
    }
    /// First expression child (`findChildByClass(KtExpression)`).
    fn first_expression_child(&self, id: NodeId) -> Option<NodeId> {
        let t = self.tree();
        t.children(id).find(|c| is_expression(t.kind(*c)))
    }
    /// Last expression child.
    fn last_expression_child(&self, id: NodeId) -> Option<NodeId> {
        let t = self.tree();
        t.children(id).filter(|c| is_expression(t.kind(*c))).last()
    }
    /// Expression children.
    fn expression_children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let t = self.tree();
        t.children(id).filter(move |c| is_expression(t.kind(*c)))
    }

    // ---------------------------------------------------------------- modifiers & annotations

    /// `modifierList` (direct MODIFIER_LIST child).
    fn modifier_list(&self, id: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(id, MODIFIER_LIST)
    }
    /// Modifier keyword token of `kind`, if present.
    fn modifier(&self, id: NodeId, kind: SyntaxKind) -> Option<NodeId> {
        let ml = self.modifier_list(id)?;
        self.tree().first_child_of_kind(ml, kind)
    }
    /// `hasModifier(kind)`.
    fn has_modifier(&self, id: NodeId, kind: SyntaxKind) -> bool {
        self.modifier(id, kind).is_some()
    }
    fn is_private(&self, id: NodeId) -> bool {
        self.has_modifier(id, PRIVATE_KEYWORD)
    }
    fn is_protected(&self, id: NodeId) -> bool {
        self.has_modifier(id, PROTECTED_KEYWORD)
    }
    fn is_internal(&self, id: NodeId) -> bool {
        self.has_modifier(id, INTERNAL_KEYWORD)
    }
    /// psiUtil `isPublic`: no private/protected/internal modifier.
    fn is_public(&self, id: NodeId) -> bool {
        !(self.is_private(id) || self.is_protected(id) || self.is_internal(id))
    }
    fn is_override(&self, id: NodeId) -> bool {
        self.has_modifier(id, OVERRIDE_KEYWORD)
    }
    fn is_abstract(&self, id: NodeId) -> bool {
        self.has_modifier(id, ABSTRACT_KEYWORD)
    }
    fn is_open(&self, id: NodeId) -> bool {
        self.has_modifier(id, OPEN_KEYWORD)
    }
    /// detekt `isPublicNotOverridden(considerProtectedAsPublic)`.
    fn is_public_not_overridden(&self, id: NodeId, consider_protected_as_public: bool) -> bool {
        let public = if consider_protected_as_public { self.is_public(id) || self.is_protected(id) } else { self.is_public(id) };
        public && !self.is_override(id)
    }
    /// `KtAnnotated.annotationEntries` (entries in the modifier list, including `@[A B]` groups).
    /// For annotated expressions, the entries directly on the expression.
    fn annotation_entries(&self, id: NodeId) -> Vec<NodeId> {
        let t = self.tree();
        let holder = if t.kind(id) == ANNOTATED_EXPRESSION { Some(id) } else { self.modifier_list(id) };
        let mut out = Vec::new();
        if let Some(ml) = holder {
            for c in t.children(ml) {
                match t.kind(c) {
                    ANNOTATION_ENTRY => out.push(c),
                    ANNOTATION => out.extend(self.children_of_kind(c, ANNOTATION_ENTRY)),
                    _ => {}
                }
            }
        }
        out
    }
    /// `KtAnnotationEntry.typeReference`.
    fn annotation_type_reference(&self, entry: NodeId) -> Option<NodeId> {
        let t = self.tree();
        t.first_child_of_kind(entry, CONSTRUCTOR_CALLEE).and_then(|c| t.first_child_of_kind(c, TYPE_REFERENCE))
    }
    /// `KtAnnotationEntry.shortName` (the referenced name of the annotation's user type).
    fn annotation_short_name(&self, entry: NodeId) -> Option<&str> {
        let tr = self.annotation_type_reference(entry)?;
        let ut = self.tree().first_child_of_kind(tr, USER_TYPE)?;
        self.user_type_referenced_name(ut)
    }
    /// detekt `KtAnnotated.hasAnnotation(vararg names)` (matches the user type's referenced name).
    fn has_annotation(&self, id: NodeId, names: &[&str]) -> bool {
        self.annotation_entries(id)
            .into_iter()
            .any(|e| self.annotation_short_name(e).is_some_and(|n| names.contains(&n)))
    }

    // ---------------------------------------------------------------- types

    /// `KtUserType.referencedName` (last segment, unquoted).
    fn user_type_referenced_name(&self, user_type: NodeId) -> Option<&str> {
        let t = self.tree();
        let r = t.first_child_of_kind(user_type, REFERENCE_EXPRESSION)?;
        Some(unquote(t.node_text(t.first_child_of_kind(r, IDENTIFIER)?)))
    }
    /// `KtTypeReference.typeElement` (skipping modifier lists / parentheses are kept as in PSI).
    fn type_element(&self, type_ref: NodeId) -> Option<NodeId> {
        self.child_of_kinds(type_ref, &[USER_TYPE, NULLABLE_TYPE, FUNCTION_TYPE, DYNAMIC_TYPE, INTERSECTION_TYPE, UNION_TYPE])
    }

    // ---------------------------------------------------------------- declarations

    /// `nameIdentifier` of a named declaration.
    fn name_identifier(&self, id: NodeId) -> Option<NodeId> {
        let t = self.tree();
        t.first_child_of_kind(id, IDENTIFIER)
    }
    /// `KtNamedDeclaration.name` (unquoted).
    fn name(&self, id: NodeId) -> Option<&str> {
        let t = self.tree();
        self.name_identifier(id).map(|i| unquote(t.node_text(i)))
    }
    /// Text of the name identifier (with backticks, like `nameIdentifier.text`).
    fn name_text(&self, id: NodeId) -> Option<&str> {
        let t = self.tree();
        self.name_identifier(id).map(|i| t.node_text(i))
    }
    /// `KtNamedDeclaration` reported by `Entity.atName`: the name identifier or the element.
    fn name_or_self(&self, id: NodeId) -> NodeId {
        self.name_identifier(id).unwrap_or(id)
    }
    /// `valueParameterList`.
    fn value_parameter_list(&self, id: NodeId) -> Option<NodeId> {
        let t = self.tree();
        match t.kind(id) {
            CLASS => t.first_child_of_kind(id, PRIMARY_CONSTRUCTOR).and_then(|pc| t.first_child_of_kind(pc, VALUE_PARAMETER_LIST)),
            FUNCTION_LITERAL | LAMBDA_EXPRESSION => {
                let fl = if t.kind(id) == LAMBDA_EXPRESSION { t.first_child_of_kind(id, FUNCTION_LITERAL)? } else { id };
                t.first_child_of_kind(fl, VALUE_PARAMETER_LIST)
            }
            _ => t.first_child_of_kind(id, VALUE_PARAMETER_LIST),
        }
    }
    /// `valueParameters` of a function, constructor, accessor, lambda, catch clause, or class
    /// (primary constructor).
    fn value_parameters(&self, id: NodeId) -> Vec<NodeId> {
        match self.value_parameter_list(id) {
            Some(l) => self.children_of_kind(l, VALUE_PARAMETER).collect(),
            None => Vec::new(),
        }
    }
    /// `receiverTypeReference` of a function or property (TYPE_REFERENCE followed by `.`).
    fn receiver_type_reference(&self, id: NodeId) -> Option<NodeId> {
        let t = self.tree();
        t.children(id)
            .find(|c| t.kind(*c) == TYPE_REFERENCE && t.next_code_sibling(*c).is_some_and(|n| t.kind(n) == DOT))
    }
    /// Declared type (`typeReference`): the TYPE_REFERENCE following a `:`.
    fn type_reference(&self, id: NodeId) -> Option<NodeId> {
        let t = self.tree();
        t.children(id)
            .find(|c| t.kind(*c) == TYPE_REFERENCE && t.prev_code_sibling(*c).is_some_and(|p| t.kind(p) == COLON))
    }
    /// `equalsToken` of a function/accessor/property.
    fn equals_token(&self, id: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(id, EQ)
    }
    /// `bodyExpression` of a function, accessor, secondary constructor, class initializer or
    /// function literal: the block or the expression after `=`.
    fn body_expression(&self, id: NodeId) -> Option<NodeId> {
        let t = self.tree();
        match t.kind(id) {
            FUNCTION_LITERAL | CLASS_INITIALIZER | SECONDARY_CONSTRUCTOR => t.first_child_of_kind(id, BLOCK),
            LAMBDA_EXPRESSION => t.first_child_of_kind(id, FUNCTION_LITERAL).and_then(|f| t.first_child_of_kind(f, BLOCK)),
            _ => {
                if let Some(eq) = self.equals_token(id) {
                    let mut c = t.next_sibling(eq);
                    while let Some(n) = c {
                        if is_expression(t.kind(n)) {
                            return Some(n);
                        }
                        c = t.next_sibling(n);
                    }
                    None
                } else {
                    t.first_child_of_kind(id, BLOCK)
                }
            }
        }
    }
    /// `bodyBlockExpression`.
    fn body_block_expression(&self, id: NodeId) -> Option<NodeId> {
        self.body_expression(id).filter(|b| self.tree().kind(*b) == BLOCK && self.equals_token(id).is_none())
    }
    /// `hasBlockBody()`.
    fn has_block_body(&self, id: NodeId) -> bool {
        self.equals_token(id).is_none()
    }
    /// `KtProperty.initializer`: expression after `=`.
    fn initializer(&self, property: NodeId) -> Option<NodeId> {
        let t = self.tree();
        let eq = self.equals_token(property)?;
        let mut c = t.next_sibling(eq);
        while let Some(n) = c {
            if is_expression(t.kind(n)) {
                return Some(n);
            }
            c = t.next_sibling(n);
        }
        None
    }
    /// `KtProperty.delegate`.
    fn property_delegate(&self, property: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(property, PROPERTY_DELEGATE)
    }
    /// `KtProperty.delegateExpression`.
    fn property_delegate_expression(&self, property: NodeId) -> Option<NodeId> {
        self.property_delegate(property).and_then(|d| self.first_expression_child(d))
    }
    /// `isVar` for properties, value parameters and destructuring declarations.
    fn is_var(&self, id: NodeId) -> bool {
        self.tree().first_child_of_kind(id, VAR_KEYWORD).is_some()
    }
    /// `hasValOrVar()` for value parameters.
    fn has_val_or_var(&self, id: NodeId) -> bool {
        self.child_of_kinds(id, &[VAL_KEYWORD, VAR_KEYWORD]).is_some()
    }
    /// `KtProperty.getter`/`setter`.
    fn property_accessor(&self, property: NodeId, getter: bool) -> Option<NodeId> {
        let t = self.tree();
        let kw = if getter { GET_KEYWORD } else { SET_KEYWORD };
        self.children_of_kind(property, PROPERTY_ACCESSOR).find(|a| t.first_child_of_kind(*a, kw).is_some())
    }
    /// `isTopLevel`: parent is the file.
    fn is_top_level(&self, id: NodeId) -> bool {
        self.tree().parent(id).is_some_and(|p| self.tree().kind(p) == KT_FILE)
    }
    /// `KtProperty.isMember` / member function: parent is a class body.
    fn is_member(&self, id: NodeId) -> bool {
        self.tree().parent(id).is_some_and(|p| self.tree().kind(p) == CLASS_BODY)
    }
    /// `KtProperty.isLocal` / `KtNamedFunction.isLocal`: neither top level nor member.
    fn is_local(&self, id: NodeId) -> bool {
        !self.is_top_level(id) && !self.is_member(id)
    }
    /// `containingClassOrObject` of a member, primary constructor (parameter) or class
    /// initializer.
    fn containing_class_or_object(&self, id: NodeId) -> Option<NodeId> {
        let t = self.tree();
        let p = t.parent(id)?;
        match t.kind(p) {
            CLASS_BODY => t.parent(p).filter(|c| matches!(t.kind(*c), CLASS | OBJECT_DECLARATION | ENUM_ENTRY)),
            VALUE_PARAMETER_LIST => {
                let pc = t.parent(p)?;
                (t.kind(pc) == PRIMARY_CONSTRUCTOR).then(|| t.parent(pc)).flatten()
            }
            CLASS => (t.kind(id) == PRIMARY_CONSTRUCTOR).then_some(p),
            _ => None,
        }
    }
    /// Value parameter declared in a primary constructor (`KtParameter.ownerFunction is KtPrimaryConstructor`).
    fn is_primary_constructor_parameter(&self, param: NodeId) -> bool {
        let t = self.tree();
        t.parent(param).and_then(|l| t.parent(l)).is_some_and(|o| t.kind(o) == PRIMARY_CONSTRUCTOR)
    }
    /// `KtParameter.isVarArg`.
    fn is_vararg(&self, param: NodeId) -> bool {
        self.has_modifier(param, VARARG_KEYWORD)
    }
    /// Default value expression of a value parameter.
    fn default_value(&self, param: NodeId) -> Option<NodeId> {
        self.initializer(param)
    }

    // ---------------------------------------------------------------- classes

    /// `KtClass.isInterface()`.
    fn is_interface(&self, class: NodeId) -> bool {
        self.tree().first_child_of_kind(class, INTERFACE_KEYWORD).is_some()
    }
    fn is_data(&self, class: NodeId) -> bool {
        self.has_modifier(class, DATA_KEYWORD)
    }
    fn is_enum(&self, class: NodeId) -> bool {
        self.has_modifier(class, ENUM_KEYWORD)
    }
    fn is_sealed(&self, class: NodeId) -> bool {
        self.has_modifier(class, SEALED_KEYWORD)
    }
    fn is_inner(&self, class: NodeId) -> bool {
        self.has_modifier(class, INNER_KEYWORD)
    }
    fn is_annotation_class(&self, class: NodeId) -> bool {
        self.has_modifier(class, ANNOTATION_KEYWORD)
    }
    /// `KtObjectDeclaration.isCompanion()`.
    fn is_companion(&self, object: NodeId) -> bool {
        self.tree().kind(object) == OBJECT_DECLARATION && self.has_modifier(object, COMPANION_KEYWORD)
    }
    /// `KtObjectDeclaration.isObjectLiteral()`.
    fn is_object_literal(&self, object: NodeId) -> bool {
        let t = self.tree();
        t.kind(object) == OBJECT_DECLARATION && t.parent(object).is_some_and(|p| t.kind(p) == OBJECT_LITERAL)
    }
    /// `KtClassOrObject.body`.
    fn class_body(&self, id: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(id, CLASS_BODY)
    }
    /// `KtClassOrObject.declarations` (declarations in the class body, including enum entries).
    fn body_declarations(&self, id: NodeId) -> Vec<NodeId> {
        let t = self.tree();
        match self.class_body(id) {
            Some(b) => t.children(b).filter(|c| is_declaration(t.kind(*c))).collect(),
            None => Vec::new(),
        }
    }
    /// `KtClass.primaryConstructor`.
    fn primary_constructor(&self, class: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(class, PRIMARY_CONSTRUCTOR)
    }
    /// `KtClass.secondaryConstructors`.
    fn secondary_constructors(&self, class: NodeId) -> Vec<NodeId> {
        match self.class_body(class) {
            Some(b) => self.children_of_kind(b, SECONDARY_CONSTRUCTOR).collect(),
            None => Vec::new(),
        }
    }
    /// `KtClassOrObject.companionObjects`.
    fn companion_objects(&self, class: NodeId) -> Vec<NodeId> {
        match self.class_body(class) {
            Some(b) => self.children_of_kind(b, OBJECT_DECLARATION).filter(|o| self.is_companion(*o)).collect(),
            None => Vec::new(),
        }
    }
    /// `superTypeListEntries`.
    fn super_type_list_entries(&self, id: NodeId) -> Vec<NodeId> {
        let t = self.tree();
        match t.first_child_of_kind(id, SUPER_TYPE_LIST) {
            Some(l) => t
                .children(l)
                .filter(|c| matches!(t.kind(*c), SUPER_TYPE_ENTRY | SUPER_TYPE_CALL_ENTRY | DELEGATED_SUPER_TYPE_ENTRY))
                .collect(),
            None => Vec::new(),
        }
    }
    /// `KtSuperTypeListEntry.typeReference`.
    fn super_type_entry_type_reference(&self, entry: NodeId) -> Option<NodeId> {
        let t = self.tree();
        match t.kind(entry) {
            SUPER_TYPE_CALL_ENTRY => t.first_child_of_kind(entry, CONSTRUCTOR_CALLEE).and_then(|c| t.first_child_of_kind(c, TYPE_REFERENCE)),
            _ => t.first_child_of_kind(entry, TYPE_REFERENCE),
        }
    }

    // ---------------------------------------------------------------- expressions

    /// `KtPsiUtil.deparenthesize`: strips parentheses, annotations and labels.
    fn deparenthesize(&self, mut expr: NodeId) -> NodeId {
        let t = self.tree();
        loop {
            match t.kind(expr) {
                PARENTHESIZED | ANNOTATED_EXPRESSION | LABELED_EXPRESSION => match self.last_expression_child(expr) {
                    Some(inner) => expr = inner,
                    None => return expr,
                },
                _ => return expr,
            }
        }
    }
    /// `KtCallExpression.calleeExpression`.
    fn callee_expression(&self, call: NodeId) -> Option<NodeId> {
        self.first_expression_child(call)
    }
    /// psiUtil `KtExpression.getCalleeExpressionIfAny()`.
    fn callee_expression_if_any(&self, expr: NodeId) -> Option<NodeId> {
        let t = self.tree();
        let element = if matches!(t.kind(expr), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) { self.selector_expression(expr)? } else { expr };
        match t.kind(element) {
            REFERENCE_EXPRESSION | OPERATION_REFERENCE => Some(element),
            CALL_EXPRESSION | ANNOTATION_ENTRY | SUPER_TYPE_CALL_ENTRY | CONSTRUCTOR_DELEGATION_CALL => self.callee_expression(element),
            DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => self.callee_expression_if_any(element),
            BINARY_EXPRESSION | PREFIX_EXPRESSION | POSTFIX_EXPRESSION | BINARY_WITH_TYPE | IS_EXPRESSION => self.operation_reference(element),
            _ => None,
        }
    }
    /// `KtCallExpression.valueArgumentList`.
    fn value_argument_list(&self, call: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(call, VALUE_ARGUMENT_LIST)
    }
    /// `KtCallExpression.lambdaArguments`.
    fn lambda_arguments(&self, call: NodeId) -> Vec<NodeId> {
        self.children_of_kind(call, LAMBDA_ARGUMENT).collect()
    }
    /// `KtCallElement.valueArguments`: arguments in parentheses followed by lambda arguments.
    fn value_arguments(&self, call: NodeId) -> Vec<NodeId> {
        let mut v: Vec<NodeId> = match self.value_argument_list(call) {
            Some(l) => self.children_of_kind(l, VALUE_ARGUMENT).collect(),
            None => Vec::new(),
        };
        v.extend(self.lambda_arguments(call));
        v
    }
    /// `KtValueArgument.getArgumentExpression()`.
    fn argument_expression(&self, arg: NodeId) -> Option<NodeId> {
        self.first_expression_child(arg)
    }
    /// `KtValueArgument.getArgumentName()?.asName`.
    fn argument_name(&self, arg: NodeId) -> Option<&str> {
        let t = self.tree();
        let n = t.first_child_of_kind(arg, VALUE_ARGUMENT_NAME)?;
        Some(unquote(t.node_text(n).trim()))
    }
    /// Callee name for simple calls (`foo(...)`): the reference expression's text.
    fn call_name(&self, call: NodeId) -> Option<&str> {
        let t = self.tree();
        let c = self.callee_expression(call)?;
        (t.kind(c) == REFERENCE_EXPRESSION).then(|| unquote(t.node_text(c)))
    }
    /// `KtQualifiedExpression.receiverExpression`.
    fn receiver_expression(&self, q: NodeId) -> Option<NodeId> {
        self.first_expression_child(q)
    }
    /// `KtQualifiedExpression.selectorExpression`.
    fn selector_expression(&self, q: NodeId) -> Option<NodeId> {
        let t = self.tree();
        let op = t.children(q).find(|c| matches!(t.kind(*c), DOT | SAFE_ACCESS))?;
        let mut c = t.next_sibling(op);
        while let Some(n) = c {
            if is_expression(t.kind(n)) {
                return Some(n);
            }
            c = t.next_sibling(n);
        }
        None
    }
    /// The OPERATION_REFERENCE child of a binary/unary/is/as expression.
    fn operation_reference(&self, id: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(id, OPERATION_REFERENCE)
    }
    /// `operationToken`: kind of the operation token (IDENTIFIER for infix calls).
    fn operation_token(&self, id: NodeId) -> Option<SyntaxKind> {
        let t = self.tree();
        let op = self.operation_reference(id)?;
        t.first_child(op).map(|c| t.kind(c))
    }
    /// `KtBinaryExpression.left`.
    fn binary_left(&self, bin: NodeId) -> Option<NodeId> {
        let t = self.tree();
        let op = self.operation_reference(bin)?;
        t.children(bin).take_while(|c| *c != op).filter(|c| is_expression(t.kind(*c))).last()
    }
    /// `KtBinaryExpression.right`.
    fn binary_right(&self, bin: NodeId) -> Option<NodeId> {
        let t = self.tree();
        let op = self.operation_reference(bin)?;
        t.children(bin).skip_while(|c| *c != op).skip(1).find(|c| is_expression(t.kind(*c)))
    }
    /// `KtUnaryExpression.baseExpression`.
    fn unary_base(&self, id: NodeId) -> Option<NodeId> {
        let t = self.tree();
        t.children(id).find(|c| t.kind(*c) != OPERATION_REFERENCE && is_expression(t.kind(*c)))
    }
    /// detekt `isNullCheck` / `isNonNullCheck`.
    fn is_null_check(&self, bin: NodeId, eq: bool) -> bool {
        let t = self.tree();
        let tok = if eq { EQEQ } else { EXCLEQ };
        self.operation_token(bin) == Some(tok)
            && (self.binary_left(bin).is_some_and(|l| t.node_text(l) == "null")
                || self.binary_right(bin).is_some_and(|r| t.node_text(r) == "null"))
    }
    /// The expression inside a control structure body container (THEN/ELSE/BODY/CONDITION/LOOP_RANGE).
    fn container_expression(&self, container: NodeId) -> Option<NodeId> {
        self.first_expression_child(container)
    }
    /// `KtIfExpression.condition`.
    fn if_condition(&self, if_: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(if_, CONDITION).and_then(|c| self.first_expression_child(c))
    }
    /// `KtIfExpression.then`.
    fn if_then(&self, if_: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(if_, THEN).and_then(|c| self.first_expression_child(c))
    }
    /// `KtIfExpression.else`.
    fn if_else(&self, if_: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(if_, ELSE).and_then(|c| self.first_expression_child(c))
    }
    /// `KtLoopExpression.body`.
    fn loop_body(&self, loop_: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(loop_, BODY).and_then(|c| self.first_expression_child(c))
    }
    /// `KtBlockExpression.statements`.
    fn block_statements(&self, block: NodeId) -> Vec<NodeId> {
        let t = self.tree();
        t.children(block).filter(|c| is_expression(t.kind(*c))).collect()
    }
    /// `KtLambdaExpression.functionLiteral`.
    fn function_literal(&self, lambda: NodeId) -> Option<NodeId> {
        self.tree().first_child_of_kind(lambda, FUNCTION_LITERAL)
    }
    /// `KtLambdaArgument.getLambdaExpression()` (through labels/annotations).
    fn lambda_argument_expression(&self, arg: NodeId) -> Option<NodeId> {
        let e = self.first_expression_child(arg)?;
        let d = self.deparenthesize(e);
        (self.tree().kind(d) == LAMBDA_EXPRESSION).then_some(d)
    }
    /// `KtReturnExpression.returnedExpression`.
    fn returned_expression(&self, ret: NodeId) -> Option<NodeId> {
        self.first_expression_child(ret)
    }
    /// `KtReturnExpression.getLabelName()` / break / continue label (without `@`).
    fn target_label(&self, jump: NodeId) -> Option<&str> {
        let t = self.tree();
        let lq = t.first_child_of_kind(jump, LABEL_QUALIFIER)?;
        let l = t.first_child_of_kind(lq, LABEL)?;
        t.first_child_of_kind(l, IDENTIFIER).map(|i| unquote(t.node_text(i)))
    }
    /// `KtStringTemplateExpression.entries`.
    fn string_entries(&self, template: NodeId) -> Vec<NodeId> {
        let t = self.tree();
        t.children(template)
            .filter(|c| {
                matches!(t.kind(*c), LITERAL_STRING_TEMPLATE_ENTRY | SHORT_STRING_TEMPLATE_ENTRY | LONG_STRING_TEMPLATE_ENTRY | ESCAPE_STRING_TEMPLATE_ENTRY)
            })
            .collect()
    }
    /// Raw string (`"""`).
    fn is_raw_string(&self, template: NodeId) -> bool {
        let t = self.tree();
        t.first_child_of_kind(template, OPEN_QUOTE).is_some_and(|q| t.node_text(q).ends_with("\"\"\""))
    }
    /// `KtStringTemplateExpression.hasInterpolation()`.
    fn has_interpolation(&self, template: NodeId) -> bool {
        let t = self.tree();
        t.children(template).any(|c| matches!(t.kind(c), SHORT_STRING_TEMPLATE_ENTRY | LONG_STRING_TEMPLATE_ENTRY))
    }

    // ---------------------------------------------------------------- file

    /// `KtFile.packageFqName` as text (empty for the root package).
    fn package_name(&self) -> String {
        let t = self.tree();
        let Some(pd) = t.first_child_of_kind(NodeId::ROOT, PACKAGE_DIRECTIVE) else { return String::new() };
        match t.children(pd).find(|c| matches!(t.kind(*c), DOT_QUALIFIED_EXPRESSION | REFERENCE_EXPRESSION)) {
            Some(e) => t.node_text(e).split('.').map(|s| unquote(s.trim())).collect::<Vec<_>>().join("."),
            None => String::new(),
        }
    }

    // ---------------------------------------------------------------- detekt MethodSignature.kt

    /// `KtFunction.isEqualsFunction()`.
    fn is_equals_function(&self, f: NodeId) -> bool {
        self.name(f) == Some("equals") && self.is_override(f) && self.has_correct_equals_parameter(f) && self.receiver_type_reference(f).is_none()
    }
    /// `KtFunction.hasCorrectEqualsParameter()`.
    fn has_correct_equals_parameter(&self, f: NodeId) -> bool {
        let t = self.tree();
        let ps = self.value_parameters(f);
        ps.len() == 1 && self.type_reference(ps[0]).is_some_and(|tr| matches!(t.node_text(tr), "Any?" | "kotlin.Any?"))
    }
    /// `KtFunction.isHashCodeFunction()`.
    fn is_hash_code_function(&self, f: NodeId) -> bool {
        self.name(f) == Some("hashCode") && self.is_override(f) && self.value_parameters(f).is_empty() && self.receiver_type_reference(f).is_none()
    }
    /// `KtNamedFunction.isJvmFinalizeFunction()`.
    fn is_jvm_finalize_function(&self, f: NodeId) -> bool {
        self.name(f) == Some("finalize") && self.value_parameters(f).is_empty() && !self.is_override(f) && !self.is_private(f)
    }
    /// `KtNamedFunction.isMainFunction()`.
    fn is_main_function(&self, f: NodeId) -> bool {
        let t = self.tree();
        if self.name(f) != Some("main") || !self.is_public_not_overridden(f, false) {
            return false;
        }
        let ps = self.value_parameters(f);
        let tr_text = |p: NodeId| self.type_reference(p).map(|tr| t.node_text(tr));
        let has_main_param = ps.is_empty()
            || (ps.len() == 1 && tr_text(ps[0]) == Some("Array<String>"))
            || (ps.len() == 1 && self.is_vararg(ps[0]) && tr_text(ps[0]) == Some("String"));
        if !has_main_param {
            return false;
        }
        let in_object = t
            .parent(f)
            .and_then(|p| t.parent(p))
            .is_some_and(|o| t.kind(o) == OBJECT_DECLARATION)
            && self.has_annotation(f, &["JvmStatic", "kotlin.jvm.JvmStatic"]);
        self.is_top_level(f) || in_object
    }
}

impl Psi for SyntaxTree {
    #[inline]
    fn tree(&self) -> &SyntaxTree {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations() {
        let t = ktrs_syntax::parse_file("package a.`b`\nclass A(val x: Int) { private fun `f`(y: Int = 1): Int = y\n val p get() = 1 }");
        assert_eq!(t.package_name(), "a.b");
        let f = t.descendants(NodeId::ROOT).find(|n| t.kind(*n) == FUN).unwrap();
        assert_eq!(t.name(f), Some("f"));
        assert!(t.is_private(f));
        assert!(!t.has_block_body(f));
        assert_eq!(t.node_text(t.body_expression(f).unwrap()), "y");
        assert_eq!(t.node_text(t.type_reference(f).unwrap()), "Int");
        assert_eq!(t.value_parameters(f).len(), 1);
        let class = t.descendants(NodeId::ROOT).find(|n| t.kind(*n) == CLASS).unwrap();
        assert_eq!(t.value_parameters(class).len(), 1);
        assert_eq!(t.containing_class_or_object(f), Some(class));
        assert_eq!(t.containing_class_or_object(t.value_parameters(class)[0]), Some(class));
    }

    #[test]
    fn expressions() {
        let t = ktrs_syntax::parse_file("fun f() { ((a)).b(1) { } ; x == null }");
        let q = t.descendants(NodeId::ROOT).find(|n| t.kind(*n) == DOT_QUALIFIED_EXPRESSION).unwrap();
        let r = t.receiver_expression(q).unwrap();
        assert_eq!(t.node_text(t.deparenthesize(r)), "a");
        let call = t.selector_expression(q).unwrap();
        assert_eq!(t.call_name(call), Some("b"));
        assert_eq!(t.value_arguments(call).len(), 2);
        let bin = t.descendants(NodeId::ROOT).find(|n| t.kind(*n) == BINARY_EXPRESSION).unwrap();
        assert!(t.is_null_check(bin, true));
    }
}
