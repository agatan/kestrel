//! Positioning strategies of diagnostic factories.
//!
//! Port of compiler/frontend.common-psi/src/org/jetbrains/kotlin/diagnostics/{PositioningStrategies,
//! PositioningStrategy,SourceElementPositioningStrategies,PsiPositioningStrategies}.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust over the ktrs CST (which has
//! the PSI shapes, so the PSI variants of the strategies are ported).
//!
//! [`Strategy`] lists every `SourceElementPositioningStrategies` entry used by a FIR factory
//! (`FirErrors`/`FirJvmErrors`). [`mark`] returns the first range of `mark(element)` when
//! `isValid(element)` holds (the test-data view; `None` hides the diagnostic like upstream's
//! diagnostic tests do).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::diagnostics::{has_syntax_errors, mark_element};

/// `SourceElementPositioningStrategies` entries (upstream names in UpperCamelCase).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Strategy {
    AbstractModifier,
    ActualDeclarationName,
    AnnotationUseSite,
    ArrayAccess,
    AsType,
    CallableDeclarationSignatureNoModifiers,
    Commas,
    CompanionObject,
    ConstModifier,
    ContextKeyword,
    DataModifier,
    DeclarationName,
    DeclarationNameOnly,
    DeclarationReturnType,
    DeclarationSignature,
    DeclarationSignatureOrDefault,
    DeclarationStartToName,
    DeclarationWithBody,
    Default,
    Deprecation,
    DotByQualified,
    ElseEntry,
    EnumModifier,
    ExpectActualModifier,
    ExternalModifier,
    FieldKeyword,
    FunInterface,
    FunModifier,
    IfExpression,
    ImportAlias,
    ImportLastButOneName,
    ImportLastName,
    InfixModifier,
    InlineFunModifier,
    InlineOrValueModifier,
    InlineParameterModifier,
    InnerModifier,
    Label,
    LateinitModifier,
    LongLiteralSuffix,
    ModalityModifier,
    NameIdentifier,
    NameOfNamedArgument,
    NonFinalModifierOrName,
    NotSupportedInInlineMostRelevant,
    OpenModifier,
    Operator,
    OperatorModifier,
    OutermostParenthesesInAssignmentLhs,
    OverrideModifier,
    PackageDirectiveNameExpression,
    ParameterDefaultValue,
    ParameterVarargModifier,
    ParametersWithDefaultValue,
    PrivateModifier,
    PropertyDelegate,
    PropertyDelegateByKeyword,
    QuestionMarkByType,
    RedundantNullable,
    ReferenceByQualified,
    ReferenceOrOperator,
    ReferencedNameByQualified,
    ReifiedModifier,
    ReturnWithLabel,
    SafeAccess,
    SecondaryConstructorDelegationCall,
    SelectorByQualified,
    SpreadOperator,
    SupertypeInitializedInExpectedClassDiagnostic,
    SupertypesList,
    SuspendModifier,
    TailrecModifier,
    TypeArgumentListOrSelf,
    TypeArgumentListOrWithoutReceiver,
    TypeParametersList,
    TypealiasTypeReference,
    UnreachableCode,
    UselessElvis,
    UselessElvisLeft,
    ValOrVarNode,
    ValueArguments,
    ValueArgumentsList,
    ValueModifier,
    VariableInitializer,
    VarianceModifier,
    VisibilityModifier,
    WhenExpression,
    WhenGuard,
    WholeElement,
}

type Range = (u32, u32);

/// The range a diagnostic on `node` is shown at, or `None` when the strategy considers the
/// element invalid (`isValid == false`: the element ends in a syntax error).
pub fn mark(tree: &SyntaxTree, node: NodeId, strategy: Strategy) -> Option<Range> {
    let p = P { tree };
    if !p.is_valid(node, strategy) {
        return None;
    }
    Some(p.mark(node, strategy))
}

/// The first range of `mark(element)` whether or not `isValid(element)` holds: the compiler's
/// view (the CLI's message collector reports invalid diagnostics too).
pub fn mark_unchecked(tree: &SyntaxTree, node: NodeId, strategy: Strategy) -> Range {
    P { tree }.mark(node, strategy)
}

const VISIBILITY_MODIFIERS: &[SyntaxKind] = &[PRIVATE_KEYWORD, PUBLIC_KEYWORD, INTERNAL_KEYWORD, PROTECTED_KEYWORD];
const MODALITY_MODIFIERS: &[SyntaxKind] = &[ABSTRACT_KEYWORD, FINAL_KEYWORD, SEALED_KEYWORD, OPEN_KEYWORD];

struct P<'a> {
    tree: &'a SyntaxTree,
}

impl P<'_> {
    fn kind(&self, n: NodeId) -> SyntaxKind {
        self.tree.kind(n)
    }

    fn child(&self, n: NodeId, k: SyntaxKind) -> Option<NodeId> {
        self.tree.first_child_of_kind(n, k)
    }

    /// `VALUE_ARGUMENTS` (compilers before 2.4.20 for NO_VALUE_FOR_PARAMETER / NONE_APPLICABLE):
    /// the last argument to the closing parenthesis, `()` without arguments, else the callee.
    fn value_arguments(&self, n: NodeId) -> Range {
        let t = self.tree;
        let is_assignment = self.kind(n) == BINARY_EXPRESSION
            && self.child(n, OPERATION_REFERENCE).is_some_and(|op| t.children(op).any(|c| matches!(self.kind(c), EQ | PLUSEQ | MINUSEQ | MULTEQ | DIVEQ | PERCEQ)));
        if is_assignment {
            if let Some(lhs) = t.child_nodes(n).find(|c| crate::semantic::ktrs_lint_psi_is_expression(self.kind(*c))) {
                return self.el(lhs);
            }
        }
        let start = match self.kind(n) {
            DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => t.child_nodes(n).filter(|c| self.kind(*c) == CALL_EXPRESSION).last().unwrap_or(n),
            CLASS => t.child_nodes(n).filter(|c| self.kind(*c) == SUPER_TYPE_LIST).last().unwrap_or(n),
            _ => n,
        };
        let list = if self.kind(start) == VALUE_ARGUMENT_LIST { Some(start) } else { self.child(start, VALUE_ARGUMENT_LIST) };
        if let Some(list) = list {
            let Some(rpar) = t.children(list).filter(|c| self.kind(*c) == RPAR).last() else { return self.el(start) };
            return match t.children(list).filter(|c| self.kind(*c) == VALUE_ARGUMENT).last() {
                Some(last) => self.range(last, rpar),
                None => self.range(t.children(list).filter(|c| self.kind(*c) == LPAR).last().unwrap_or(start), rpar),
            };
        }
        if self.kind(start) == CALL_EXPRESSION {
            return self.el(self.child(start, REFERENCE_EXPRESSION).unwrap_or(start));
        }
        self.el(start)
    }

    fn el(&self, n: NodeId) -> Range {
        mark_element(self.tree, n)
    }

    fn range(&self, from: NodeId, to: NodeId) -> Range {
        (self.el(from).0, self.el(to).1)
    }

    /// `KtNamedDeclaration.nameIdentifier`.
    fn name_identifier(&self, n: NodeId) -> Option<NodeId> {
        match self.kind(n) {
            CLASS | OBJECT_DECLARATION | FUN | PROPERTY | VALUE_PARAMETER | TYPE_PARAMETER | TYPEALIAS | ENUM_ENTRY
            | DESTRUCTURING_DECLARATION_ENTRY => self.child(n, IDENTIFIER),
            // `KtLabelReferenceExpression.getReferencedNameElement()` (light tree: the
            // `LABEL_QUALIFIER` without `@`).
            LABEL => self.child(n, IDENTIFIER),
            LABEL_QUALIFIER => self.child(n, LABEL).and_then(|l| self.child(l, IDENTIFIER)),
            _ => None,
        }
    }

    fn modifier_list(&self, n: NodeId) -> Option<NodeId> {
        self.child(n, MODIFIER_LIST)
    }

    /// `modifierList.getModifier(token)`.
    fn modifier(&self, n: NodeId, token: SyntaxKind) -> Option<NodeId> {
        self.modifier_list(n).and_then(|m| self.child(m, token))
    }

    /// `KtCallableDeclaration.typeReference`: the type after the colon following the name /
    /// parameter list.
    fn type_reference(&self, n: NodeId) -> Option<NodeId> {
        let mut after_colon = false;
        for c in self.tree.child_nodes(n) {
            match self.kind(c) {
                COLON => after_colon = true,
                TYPE_REFERENCE if after_colon => return Some(c),
                EQ | BLOCK | PROPERTY_DELEGATE => return None,
                _ => {}
            }
        }
        None
    }

    fn value_parameter_list(&self, n: NodeId) -> Option<NodeId> {
        match self.kind(n) {
            CLASS => self.child(n, PRIMARY_CONSTRUCTOR).and_then(|c| self.child(c, VALUE_PARAMETER_LIST)),
            _ => self.child(n, VALUE_PARAMETER_LIST),
        }
    }

    /// `KtPropertyAccessor.namePlaceholder` (`get`/`set` keyword).
    fn name_placeholder(&self, n: NodeId) -> NodeId {
        self.child(n, GET_KEYWORD).or_else(|| self.child(n, SET_KEYWORD)).unwrap_or(n)
    }

    fn val_or_var(&self, n: NodeId) -> Option<NodeId> {
        self.child(n, VAL_KEYWORD).or_else(|| self.child(n, VAR_KEYWORD))
    }

    fn is_declaration(&self, n: NodeId) -> bool {
        matches!(
            self.kind(n),
            CLASS
                | OBJECT_DECLARATION
                | FUN
                | PROPERTY
                | VALUE_PARAMETER
                | TYPE_PARAMETER
                | TYPEALIAS
                | ENUM_ENTRY
                | DESTRUCTURING_DECLARATION_ENTRY
                | DESTRUCTURING_DECLARATION
                | PRIMARY_CONSTRUCTOR
                | SECONDARY_CONSTRUCTOR
                | PROPERTY_ACCESSOR
                | CLASS_INITIALIZER
                | SCRIPT
                | FUNCTION_LITERAL
                | BACKING_FIELD
        )
    }

    fn selector(&self, n: NodeId) -> Option<NodeId> {
        match self.kind(n) {
            DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION | ERROR_SAFE_ACCESS_EXPRESSION => {
                let mut seen_op = false;
                for c in self.tree.child_nodes(n) {
                    if matches!(self.kind(c), DOT | SAFE_ACCESS | ERROR_SAFE_ACCESS) {
                        seen_op = true;
                    } else if seen_op {
                        return Some(c);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn receiver(&self, n: NodeId) -> Option<NodeId> {
        self.tree.child_nodes(n).next()
    }

    fn operation_reference(&self, n: NodeId) -> Option<NodeId> {
        self.child(n, OPERATION_REFERENCE)
    }

    fn is_assignment(&self, n: NodeId) -> bool {
        self.kind(n) == BINARY_EXPRESSION
            && self.operation_reference(n).is_some_and(|o| {
                self.tree.child_nodes(o).next().is_some_and(|t| matches!(self.kind(t), EQ | PLUSEQ | MINUSEQ | MULTEQ | DIVEQ | PERCEQ))
            })
    }

    fn binary_left(&self, n: NodeId) -> Option<NodeId> {
        self.tree.child_nodes(n).next().filter(|c| self.kind(*c) != OPERATION_REFERENCE)
    }

    fn binary_right(&self, n: NodeId) -> Option<NodeId> {
        let mut seen = false;
        for c in self.tree.child_nodes(n) {
            if self.kind(c) == OPERATION_REFERENCE {
                seen = true;
            } else if seen {
                return Some(c);
            }
        }
        None
    }

    // ------------------------------------------------------------------------------ validity

    fn is_valid(&self, n: NodeId, s: Strategy) -> bool {
        match s {
            Strategy::Commas => true,
            Strategy::DeclarationReturnType => !has_syntax_errors(self.tree, self.declaration_return_type_target(n)),
            _ => !has_syntax_errors(self.tree, n),
        }
    }

    // ------------------------------------------------------------------------------ marks

    fn mark(&self, n: NodeId, s: Strategy) -> Range {
        use Strategy::*;
        match s {
            Default => self.default(n),
            WholeElement => self.el(n),
            DeclarationName => self.declaration_name(n),
            // `PsiPositioningStrategies.ACTUAL_DECLARATION_NAME`: the name identifier alone, also
            // of classes.
            ActualDeclarationName => match self.name_identifier(n) {
                Some(id) => self.el(id),
                None => self.el(n),
            },
            DeclarationNameOnly => match self.name_identifier(n) {
                Some(id) => self.el(id),
                None if self.kind(n) == FUN => self.declaration_signature(n),
                None => self.default(n),
            },
            DeclarationSignature => self.declaration_signature(n),
            DeclarationSignatureOrDefault => {
                if self.is_declaration(n) {
                    self.declaration_signature(n)
                } else {
                    self.default(n)
                }
            }
            CallableDeclarationSignatureNoModifiers => self.callable_signature_no_modifiers(n),
            DeclarationReturnType => self.el(self.declaration_return_type_target(n)),
            DeclarationStartToName => self.declaration_start_to_name(n),
            NameIdentifier => match self.name_identifier(n) {
                Some(id) => self.el(id),
                None if self.kind(n) == PACKAGE_DIRECTIVE => match self.package_name_expression(n) {
                    Some(e) => self.el(e),
                    None => self.default(n),
                },
                None => self.default(n),
            },
            AbstractModifier => self.modifier_set(n, &[ABSTRACT_KEYWORD]),
            OpenModifier => self.modifier_set(n, &[OPEN_KEYWORD]),
            OverrideModifier => self.modifier_set(n, &[OVERRIDE_KEYWORD]),
            PrivateModifier => self.modifier_set(n, &[PRIVATE_KEYWORD]),
            LateinitModifier => self.modifier_set(n, &[LATEINIT_KEYWORD]),
            ConstModifier => self.modifier_set(n, &[CONST_KEYWORD]),
            FunModifier => self.modifier_set(n, &[FUN_KEYWORD]),
            SuspendModifier => self.modifier_set(n, &[SUSPEND_KEYWORD]),
            DataModifier => self.modifier_set(n, &[DATA_KEYWORD]),
            OperatorModifier => self.modifier_set(n, &[OPERATOR_KEYWORD]),
            InfixModifier => self.modifier_set(n, &[INFIX_KEYWORD]),
            EnumModifier => self.modifier_set(n, &[ENUM_KEYWORD]),
            TailrecModifier => self.modifier_set(n, &[TAILREC_KEYWORD]),
            ExternalModifier => self.modifier_set(n, &[EXTERNAL_KEYWORD]),
            ExpectActualModifier => self.modifier_set(n, &[EXPECT_KEYWORD, ACTUAL_KEYWORD]),
            VisibilityModifier => self.modifier_set(n, VISIBILITY_MODIFIERS),
            ModalityModifier => self.modifier_set(n, MODALITY_MODIFIERS),
            InlineOrValueModifier => self.modifier_set(n, &[INLINE_KEYWORD, VALUE_KEYWORD]),
            ValueModifier => self.modifier_set(n, &[VALUE_KEYWORD]),
            InnerModifier => self.modifier_set(n, &[INNER_KEYWORD]),
            InlineParameterModifier => self.modifier_set(n, &[NOINLINE_KEYWORD, CROSSINLINE_KEYWORD]),
            CompanionObject => self.modifier_set(n, &[COMPANION_KEYWORD]),
            ReifiedModifier => self.modifier_set(n, &[REIFIED_KEYWORD]),
            NonFinalModifierOrName => self.modifier_set(n, &[ABSTRACT_KEYWORD, OPEN_KEYWORD, SEALED_KEYWORD]),
            InlineFunModifier => {
                if self.kind(n) == PROPERTY {
                    for acc in self.tree.child_nodes(n).filter(|c| self.kind(*c) == PROPERTY_ACCESSOR) {
                        if let Some(m) = self.modifier(acc, INLINE_KEYWORD) {
                            return self.el(m);
                        }
                    }
                }
                self.modifier_set(n, &[INLINE_KEYWORD])
            }
            VarianceModifier => {
                if self.kind(n) == TYPE_PROJECTION && self.child(n, MUL).is_some() {
                    return self.el(n);
                }
                match self.modifier(n, IN_KEYWORD).or_else(|| self.modifier(n, OUT_KEYWORD)) {
                    Some(m) => self.el(m),
                    None => self.el(n),
                }
            }
            FieldKeyword => self.el(self.child(n, FIELD_KEYWORD).unwrap_or(n)),
            PropertyDelegate => match self.child(n, PROPERTY_DELEGATE) {
                Some(d) => self.el(d),
                None => self.default(n),
            },
            ArrayAccess => self.el(self.child(n, INDICES).unwrap_or(n)),
            SafeAccess => self.el(self.child(n, SAFE_ACCESS).or_else(|| self.child(n, ERROR_SAFE_ACCESS)).unwrap_or(n)),
            AsType => match self.operation_reference(n) {
                Some(op) => (self.el(op).0, self.el(n).1),
                None => self.el(n),
            },
            UselessElvis => match self.operation_reference(n) {
                Some(op) => (self.tree.start(op), self.tree.end(n)),
                None => self.el(n),
            },
            UselessElvisLeft => match self.operation_reference(n) {
                Some(op) => (self.tree.start(n), self.tree.end(op)),
                None => self.el(n),
            },
            ValOrVarNode => match self.kind(n) {
                VALUE_PARAMETER | PROPERTY | DESTRUCTURING_DECLARATION => self.el(self.val_or_var(n).unwrap_or(n)),
                _ => self.el(n),
            },
            ElseEntry => self.el(self.child(n, ELSE_KEYWORD).unwrap_or(n)),
            WhenExpression => self.el(self.child(n, WHEN_KEYWORD).unwrap_or(n)),
            WhenGuard => self.el(self.child(n, WHEN_ENTRY_GUARD).unwrap_or(n)),
            IfExpression => self.el(self.child(n, IF_KEYWORD).unwrap_or(n)),
            RedundantNullable => self.redundant_nullable(n),
            QuestionMarkByType => match self.tree.child_nodes(n).find(|c| self.kind(*c) == NULLABLE_TYPE) {
                Some(t) => self.el(self.child(t, QUEST).unwrap_or(t)),
                None => self.el(n),
            },
            ParameterDefaultValue => match self.parameter_default_value(n) {
                Some(d) => self.el(d),
                None => self.el(n),
            },
            ParametersWithDefaultValue => {
                let with_default = self
                    .value_parameter_list(n)
                    .and_then(|l| self.tree.child_nodes(l).find(|p| self.kind(*p) == VALUE_PARAMETER && self.parameter_default_value(*p).is_some()));
                match with_default.or_else(|| self.value_parameter_list(n)).or_else(|| self.name_identifier(n)) {
                    Some(x) => self.el(x),
                    None => self.el(n),
                }
            }
            ParameterVarargModifier => self.el(self.modifier(n, VARARG_KEYWORD).unwrap_or(n)),
            NameOfNamedArgument => match self.child(n, VALUE_ARGUMENT_NAME) {
                Some(a) => self.el(a),
                None => self.el(n),
            },
            ValueArgumentsList => self.el(self.child(n, VALUE_ARGUMENT_LIST).unwrap_or(n)),
            ValueArguments => self.value_arguments(n),
            SupertypesList => match self.child(n, SUPER_TYPE_LIST) {
                Some(l) => {
                    let entries: Vec<NodeId> = self.tree.child_nodes(l).filter(|c| self.kind(*c) != COMMA).collect();
                    match (entries.first(), entries.last()) {
                        (Some(a), Some(b)) => self.range(*a, *b),
                        _ => self.el(n),
                    }
                }
                None => self.el(n),
            },
            DotByQualified => self.dot_by_qualified(n),
            SelectorByQualified => self.selector_by_qualified(n),
            ReferenceByQualified => self.find_reference(n, false),
            ReferencedNameByQualified => self.find_reference(n, true),
            Deprecation => {
                if self.kind(n) == CONSTRUCTOR_CALLEE {
                    if let Some(t) = self.child(n, TYPE_REFERENCE) {
                        return self.selector_by_qualified(t);
                    }
                }
                if self.kind(n) == TYPE_REFERENCE {
                    return self.selector_by_qualified(n);
                }
                self.find_reference(n, true)
            }
            Operator => self.operator(n),
            ReferenceOrOperator => {
                if self.kind(n) == BINARY_EXPRESSION {
                    if let Some(r) = self.binary_right(n).and_then(|r| self.reference_if_short(r)) {
                        return self.el(r);
                    }
                }
                self.operator(n)
            }
            ReturnWithLabel => match self.child(n, LABEL_QUALIFIER) {
                Some(l) => self.range(n, l),
                None => self.el(self.child(n, RETURN_KEYWORD).unwrap_or(n)),
            },
            VariableInitializer => self.el(self.variable_initializer(n)),
            LongLiteralSuffix => {
                if self.kind(n) == INTEGER_CONSTANT {
                    let end = self.tree.end(n);
                    (end - 1, end)
                } else {
                    self.el(n)
                }
            }
            TypeParametersList => self.el(self.child(n, TYPE_PARAMETER_LIST).unwrap_or(n)),
            TypeArgumentListOrSelf => {
                let el = self.selector(n).unwrap_or(n);
                match self.child(el, TYPE_ARGUMENT_LIST) {
                    Some(l) => self.el(l),
                    None => self.el(n),
                }
            }
            TypeArgumentListOrWithoutReceiver => {
                let sel = self.selector(n);
                match self.child(sel.unwrap_or(n), TYPE_ARGUMENT_LIST) {
                    Some(l) => self.el(l),
                    None => self.el(sel.unwrap_or(n)),
                }
            }
            ImportLastName => {
                if self.kind(n) == IMPORT_DIRECTIVE {
                    match self.imported_reference(n) {
                        Some(r) if self.kind(r) == DOT_QUALIFIED_EXPRESSION => self.el(self.selector(r).unwrap_or(r)),
                        Some(r) => self.el(r),
                        None => self.el(n),
                    }
                } else {
                    self.el(n)
                }
            }
            ImportLastButOneName => {
                let target = self
                    .imported_reference(n)
                    .filter(|r| self.kind(*r) == DOT_QUALIFIED_EXPRESSION)
                    .and_then(|r| self.receiver(r))
                    .filter(|r| self.kind(*r) == DOT_QUALIFIED_EXPRESSION)
                    .and_then(|r| self.selector(r));
                self.el(target.unwrap_or(n))
            }
            ImportAlias => {
                if let Some(id) = self.child(n, IMPORT_ALIAS).and_then(|a| self.child(a, IDENTIFIER)) {
                    return self.el(id);
                }
                match self.imported_reference(n) {
                    Some(r) => self.el(self.selector(r).unwrap_or(r)),
                    None => self.el(n),
                }
            }
            Label => self.el(self.child(n, LABEL_QUALIFIER).unwrap_or(n)),
            Commas => match self.child(n, COMMA) {
                Some(c) => self.el(c),
                None => self.el(n),
            },
            AnnotationUseSite => self.el(self.child(n, ANNOTATION_TARGET).unwrap_or(n)),
            PackageDirectiveNameExpression => self.el(self.package_name_expression(n).unwrap_or(n)),
            SpreadOperator => self.el(if self.kind(n) == VALUE_ARGUMENT { self.child(n, MUL).unwrap_or(n) } else { n }),
            TypealiasTypeReference => self.el(self.child(n, TYPE_REFERENCE).unwrap_or(n)),
            DeclarationWithBody => {
                // The light-tree strategy (the compiler's): a body without `}` (it ends in a
                // syntax error) marks the last character of the block.
                let body = if self.kind(n) == BLOCK { Some(n) } else { self.child(n, BLOCK) };
                match (body, body.and_then(|b| self.tree.children(b).filter(|c| self.kind(*c) == RBRACE).last())) {
                    (_, Some(r)) => self.el(r),
                    (Some(b), None) => {
                        let (start, end) = self.el(b);
                        let text = &self.tree.text()[start as usize..end as usize];
                        match text.chars().next_back() {
                            Some(c) => (end - c.len_utf8() as u32, end),
                            None => (start, end),
                        }
                    }
                    (None, None) => self.el(n),
                }
            }
            SecondaryConstructorDelegationCall => self.secondary_constructor_delegation_call(n),
            FunInterface => match self.kind(n) {
                CLASS => self.modifier_set(n, &[FUN_KEYWORD]),
                PROPERTY => self.el(self.val_or_var(n).unwrap_or(n)),
                FUN => {
                    if let Some(l) = self.child(n, TYPE_PARAMETER_LIST) {
                        self.el(l)
                    } else if self.modifier(n, SUSPEND_KEYWORD).is_some() {
                        self.modifier_set(n, &[SUSPEND_KEYWORD])
                    } else {
                        self.el(self.child(n, FUN_KEYWORD).unwrap_or(n))
                    }
                }
                _ => self.el(n),
            },
            NotSupportedInInlineMostRelevant => match self.kind(n) {
                CLASS | OBJECT_DECLARATION => self.el(
                    self.child(n, CLASS_KEYWORD)
                        .or_else(|| self.child(n, INTERFACE_KEYWORD))
                        .or_else(|| self.child(n, OBJECT_KEYWORD))
                        .or_else(|| self.name_identifier(n))
                        .unwrap_or(n),
                ),
                FUN => self.el(self.modifier(n, INLINE_KEYWORD).or_else(|| self.child(n, FUN_KEYWORD)).unwrap_or(n)),
                _ => self.el(n),
            },
            ContextKeyword => match self.tree.descendants(n).find(|d| self.kind(*d) == CONTEXT_PARAMETER_LIST) {
                Some(l) => self.el(self.tree.children(l).next().unwrap_or(l)),
                None => self.default(n),
            },
            PropertyDelegateByKeyword => match self.tree.parent(n).filter(|p| self.kind(*p) == PROPERTY_DELEGATE) {
                Some(p) => self.el(self.child(p, BY_KEYWORD).unwrap_or(n)),
                None => self.el(n),
            },
            OutermostParenthesesInAssignmentLhs => self.el(n),
            SupertypeInitializedInExpectedClassDiagnostic => match self.kind(n) {
                ENUM_ENTRY => self.el(self.child(n, INITIALIZER_LIST).unwrap_or(n)),
                _ => self.el(n),
            },
            UnreachableCode => self.el(n),
        }
    }

    /// `DEFAULT`.
    fn default(&self, n: NodeId) -> Range {
        match self.kind(n) {
            OBJECT_LITERAL => {
                let Some(decl) = self.child(n, OBJECT_DECLARATION) else { return self.el(n) };
                let Some(kw) = self.child(decl, OBJECT_KEYWORD) else { return self.el(n) };
                match self.child(decl, SUPER_TYPE_LIST) {
                    Some(l) => self.range(kw, l),
                    None => self.el(kw),
                }
            }
            OBJECT_DECLARATION => match self.child(n, OBJECT_KEYWORD) {
                Some(kw) => self.range(kw, self.child(n, IDENTIFIER).unwrap_or(kw)),
                None => self.el(n),
            },
            CONSTRUCTOR_DELEGATION_CALL => self.secondary_constructor_delegation_call(n),
            _ => self.el(n),
        }
    }

    fn secondary_constructor_delegation_call(&self, n: NodeId) -> Range {
        match self.kind(n) {
            SECONDARY_CONSTRUCTOR => match (self.child(n, CONSTRUCTOR_KEYWORD), self.child(n, VALUE_PARAMETER_LIST)) {
                (Some(kw), Some(l)) => (self.el(kw).0, self.el(self.tree.children(l).last().unwrap_or(l)).1),
                _ => self.el(n),
            },
            CONSTRUCTOR_DELEGATION_CALL => {
                // Implicit delegation calls have an empty text range.
                if self.tree.start(n) == self.tree.end(n) {
                    let ctor = std::iter::successors(self.tree.parent(n), |p| self.tree.parent(*p)).find(|p| self.kind(*p) == SECONDARY_CONSTRUCTOR);
                    return match ctor {
                        Some(c) => self.secondary_constructor_delegation_call(c),
                        None => self.el(n),
                    };
                }
                self.el(self.child(n, CONSTRUCTOR_DELEGATION_REFERENCE).unwrap_or(n))
            }
            _ => self.el(n),
        }
    }

    /// `findStartingPsiElementForDeclarationName`.
    fn declaration_name_start(&self, n: NodeId) -> NodeId {
        self.modifier(n, ENUM_KEYWORD).or_else(|| self.child(n, CLASS_KEYWORD)).or_else(|| self.child(n, OBJECT_KEYWORD)).unwrap_or(n)
    }

    /// `DeclarationName`.
    fn declaration_name(&self, n: NodeId) -> Range {
        if let Some(id) = self.name_identifier(n) {
            if matches!(self.kind(n), CLASS | OBJECT_DECLARATION) {
                return self.range(self.declaration_name_start(n), id);
            }
            return self.el(id);
        }
        match self.kind(n) {
            FUN => self.declaration_signature(n),
            PROPERTY_ACCESSOR => self.el(self.name_placeholder(n)),
            _ => self.default(n),
        }
    }

    /// `DeclarationSignature`.
    fn declaration_signature(&self, n: NodeId) -> Range {
        match self.kind(n) {
            PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR => {
                let kw = self.child(n, CONSTRUCTOR_KEYWORD);
                let params = self.child(n, VALUE_PARAMETER_LIST);
                match (kw.or(params), params.or(kw)) {
                    (Some(b), Some(e)) => self.range(b, e),
                    _ => self.el(n),
                }
            }
            FUN | FUNCTION_LITERAL => {
                let end = self.type_reference(n).or_else(|| self.child(n, VALUE_PARAMETER_LIST)).or_else(|| self.name_identifier(n)).unwrap_or(n);
                let start = if self.kind(n) == FUNCTION_LITERAL { self.child(n, VALUE_PARAMETER_LIST).unwrap_or(n) } else { n };
                self.range(start, end)
            }
            PROPERTY => {
                let end = self.type_reference(n).or_else(|| self.name_identifier(n)).unwrap_or(n);
                self.range(n, end)
            }
            PROPERTY_ACCESSOR => {
                let end = self.type_reference(n).or_else(|| self.child(n, VALUE_PARAMETER_LIST)).unwrap_or_else(|| self.name_placeholder(n));
                self.range(n, end)
            }
            CLASS => match self.name_identifier(n) {
                Some(id) => match self.value_parameter_list(n) {
                    Some(l) => self.range(id, l),
                    None => self.el(id),
                },
                None => self.el(n),
            },
            OBJECT_DECLARATION => self.declaration_name(n),
            CLASS_INITIALIZER => self.el(self.child(n, INIT_KEYWORD).unwrap_or(n)),
            _ => self.el(n),
        }
    }

    /// `CALLABLE_DECLARATION_SIGNATURE_NO_MODIFIERS`.
    fn callable_signature_no_modifiers(&self, n: NodeId) -> Range {
        match self.kind(n) {
            FUN => {
                let start = self.child(n, FUN_KEYWORD).unwrap_or(n);
                let end = self.type_reference(n).or_else(|| self.child(n, VALUE_PARAMETER_LIST)).or_else(|| self.name_identifier(n)).unwrap_or(n);
                self.range(start, end)
            }
            PROPERTY => {
                let end = self.type_reference(n).or_else(|| self.name_identifier(n)).unwrap_or(n);
                self.range(self.val_or_var(n).unwrap_or(n), end)
            }
            PROPERTY_ACCESSOR => {
                let ph = self.name_placeholder(n);
                let end = self.type_reference(n).or_else(|| self.child(n, VALUE_PARAMETER_LIST)).unwrap_or(ph);
                self.range(ph, end)
            }
            _ if self.is_declaration(n) => self.declaration_signature(n),
            _ => self.default(n),
        }
    }

    fn declaration_return_type_target(&self, n: NodeId) -> NodeId {
        match self.kind(n) {
            FUN | PROPERTY | VALUE_PARAMETER | DESTRUCTURING_DECLARATION_ENTRY => self.type_reference(n).or_else(|| self.name_identifier(n)).unwrap_or(n),
            PROPERTY_ACCESSOR => self.type_reference(n).unwrap_or_else(|| self.name_placeholder(n)),
            _ => n,
        }
    }

    /// `DECLARATION_START_TO_NAME`.
    fn declaration_start_to_name(&self, n: NodeId) -> Range {
        let start = self.first_non_comment_non_annotation_leaf(n).unwrap_or(n);
        if let Some(id) = self.name_identifier(n) {
            return self.range(start, id);
        }
        match self.kind(n) {
            PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR => self.range(start, self.child(n, CONSTRUCTOR_KEYWORD).unwrap_or(n)),
            OBJECT_DECLARATION => self.range(start, self.child(n, OBJECT_KEYWORD).unwrap_or(n)),
            _ => self.default(n),
        }
    }

    fn first_non_comment_non_annotation_leaf(&self, n: NodeId) -> Option<NodeId> {
        let mut children = self.tree.children(n).peekable();
        if children.peek().is_none() {
            return Some(n);
        }
        for c in children {
            let k = self.kind(c);
            if k.is_trivia() || matches!(k, ANNOTATION_ENTRY | ANNOTATION) {
                continue;
            }
            if let Some(l) = self.first_non_comment_non_annotation_leaf(c) {
                return Some(l);
            }
        }
        None
    }

    /// `ModifierSetBasedPositioningStrategy`.
    fn modifier_set(&self, n: NodeId, tokens: &[SyntaxKind]) -> Range {
        for t in tokens {
            if let Some(m) = self.modifier(n, *t) {
                return self.el(m);
            }
        }
        if let Some(id) = self.name_identifier(n) {
            return self.el(id);
        }
        let target = match self.kind(n) {
            OBJECT_DECLARATION => self.child(n, OBJECT_KEYWORD).unwrap_or(n),
            PROPERTY_ACCESSOR => self.name_placeholder(n),
            _ => n,
        };
        self.el(target)
    }

    /// `REDUNDANT_NULLABLE`: the last two `?` of a type reference (or the only one).
    fn redundant_nullable(&self, n: NodeId) -> Range {
        let mut t = self.tree.child_nodes(n).find(|c| !matches!(self.kind(*c), MODIFIER_LIST));
        let mut question = None;
        let mut prev_question = None;
        let mut last_question = None;
        while let Some(te) = t.filter(|te| self.kind(*te) == NULLABLE_TYPE) {
            prev_question = question;
            question = self.child(te, QUEST);
            if last_question.is_none() {
                last_question = question;
            }
            t = self.tree.child_nodes(te).find(|c| !matches!(self.kind(*c), QUEST | LPAR | RPAR | MODIFIER_LIST));
        }
        match last_question {
            Some(last) => self.range(prev_question.unwrap_or(last), last),
            None => self.el(n),
        }
    }

    fn parameter_default_value(&self, n: NodeId) -> Option<NodeId> {
        let mut after_eq = false;
        for c in self.tree.child_nodes(n) {
            if self.kind(c) == EQ {
                after_eq = true;
            } else if after_eq {
                return Some(c);
            }
        }
        None
    }

    fn imported_reference(&self, import: NodeId) -> Option<NodeId> {
        self.tree.child_nodes(import).find(|c| matches!(self.kind(*c), DOT_QUALIFIED_EXPRESSION | REFERENCE_EXPRESSION))
    }

    fn package_name_expression(&self, n: NodeId) -> Option<NodeId> {
        self.tree.child_nodes(n).find(|c| matches!(self.kind(*c), DOT_QUALIFIED_EXPRESSION | REFERENCE_EXPRESSION))
    }

    /// `DOT_BY_QUALIFIED`.
    fn dot_by_qualified(&self, n: NodeId) -> Range {
        if self.is_assignment(n) {
            if let Some(left) = self.binary_left(n) {
                if let Some(d) = std::iter::once(left).chain(self.tree.descendants(left)).find(|d| self.kind(*d) == DOT_QUALIFIED_EXPRESSION) {
                    return self.dot_by_qualified(d);
                }
            }
        }
        if matches!(self.kind(n), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION | ERROR_SAFE_ACCESS_EXPRESSION) {
            if let Some(op) = self.tree.child_nodes(n).find(|c| matches!(self.kind(*c), DOT | SAFE_ACCESS | ERROR_SAFE_ACCESS)) {
                return self.el(op);
            }
        }
        self.find_reference(n, false)
    }

    /// `SELECTOR_BY_QUALIFIED`.
    fn selector_by_qualified(&self, n: NodeId) -> Range {
        if self.is_assignment(n) {
            if let Some(left) = self.binary_left(n) {
                return self.selector_by_qualified(left);
            }
        }
        if let Some(s) = self.selector(n) {
            return self.selector_by_qualified(s);
        }
        match self.kind(n) {
            IMPORT_DIRECTIVE => {
                if let Some(id) = self.child(n, IMPORT_ALIAS).and_then(|a| self.child(a, IDENTIFIER)) {
                    return self.el(id);
                }
                if let Some(r) = self.imported_reference(n) {
                    return self.selector_by_qualified(r);
                }
                self.el(n)
            }
            TYPE_REFERENCE => {
                let mut el = self.tree.child_nodes(n).find(|c| matches!(self.kind(*c), USER_TYPE | NULLABLE_TYPE));
                while let Some(e) = el {
                    match self.kind(e) {
                        USER_TYPE => return self.el(self.child(e, REFERENCE_EXPRESSION).unwrap_or(n)),
                        _ => el = self.tree.child_nodes(e).find(|c| matches!(self.kind(*c), USER_TYPE | NULLABLE_TYPE)),
                    }
                }
                self.el(n)
            }
            _ => self.el(n),
        }
    }

    fn call_callee(&self, call: NodeId) -> Option<NodeId> {
        self.tree.child_nodes(call).next().filter(|c| !matches!(self.kind(*c), TYPE_ARGUMENT_LIST | VALUE_ARGUMENT_LIST | LAMBDA_ARGUMENT))
    }

    /// `FindReferencePositioningStrategy`.
    fn find_reference(&self, n: NodeId, locate_referenced_name: bool) -> Range {
        match self.kind(n) {
            OBJECT_LITERAL => return self.default(n),
            BINARY_EXPRESSION if self.is_assignment(n) && self.binary_assignment_is_eq(n) => {
                if let Some(left) = self.binary_left(n) {
                    return self.find_reference(left, locate_referenced_name);
                }
            }
            CLASS | OBJECT_DECLARATION => {
                if let Some(id) = self.name_identifier(n) {
                    return self.range(self.declaration_name_start(n), id);
                }
            }
            _ => {}
        }
        let mut result = match self.kind(n) {
            DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION | ERROR_SAFE_ACCESS_EXPRESSION => match self.selector(n) {
                Some(s) if self.kind(s) == CALL_EXPRESSION => self.call_callee(s).unwrap_or(s),
                Some(s) if matches!(self.kind(s), REFERENCE_EXPRESSION | ARRAY_ACCESS_EXPRESSION) => s,
                _ => n,
            },
            CALLABLE_REFERENCE_EXPRESSION => self.tree.child_nodes(n).filter(|c| self.kind(*c) != COLONCOLON).last().unwrap_or(n),
            CALL_EXPRESSION => self.call_callee(n).unwrap_or(n),
            CONSTRUCTOR_DELEGATION_CALL => self.child(n, CONSTRUCTOR_DELEGATION_REFERENCE).unwrap_or(n),
            SUPER_TYPE_CALL_ENTRY => {
                let callee = self.child(n, CONSTRUCTOR_CALLEE).unwrap_or(n);
                if self.tree.start(callee) == self.tree.end(callee) {
                    if let Some(gp) = self.tree.parent(n).and_then(|p| self.tree.parent(p)).filter(|gp| self.kind(*gp) == ENUM_ENTRY) {
                        return self.find_reference(gp, locate_referenced_name);
                    }
                }
                callee
            }
            CONSTRUCTOR_CALLEE if self.tree.start(n) == self.tree.end(n) => {
                let ggp = self.tree.parent(n).and_then(|p| self.tree.parent(p)).and_then(|p| self.tree.parent(p));
                match ggp.filter(|g| self.kind(*g) == ENUM_ENTRY) {
                    Some(g) => return self.find_reference(g, locate_referenced_name),
                    None => n,
                }
            }
            BINARY_EXPRESSION | PREFIX_EXPRESSION | POSTFIX_EXPRESSION | BINARY_WITH_TYPE | IS_EXPRESSION | WHEN_CONDITION_IN_RANGE => {
                self.operation_reference(n).unwrap_or(n)
            }
            ANNOTATION_ENTRY => self.child(n, CONSTRUCTOR_CALLEE).unwrap_or(n),
            TYPE_REFERENCE => match self.tree.child_nodes(n).find(|c| self.kind(*c) == NULLABLE_TYPE) {
                Some(t) => self.tree.child_nodes(t).find(|c| matches!(self.kind(*c), USER_TYPE | FUNCTION_TYPE | DYNAMIC_TYPE)).unwrap_or(n),
                None => n,
            },
            IMPORT_DIRECTIVE => self.imported_reference(n).unwrap_or(n),
            IMPORT_ALIAS => self.child(n, IDENTIFIER).unwrap_or(n),
            DESTRUCTURING_DECLARATION_ENTRY => self.child(n, IDENTIFIER).unwrap_or(n),
            _ => n,
        };
        while locate_referenced_name && self.kind(result) == PARENTHESIZED {
            match self.tree.child_nodes(result).find(|c| !matches!(self.kind(*c), LPAR | RPAR)) {
                Some(inner) => result = inner,
                None => break,
            }
        }
        self.el(result)
    }

    fn binary_assignment_is_eq(&self, n: NodeId) -> bool {
        self.operation_reference(n).and_then(|o| self.tree.child_nodes(o).next()).is_some_and(|t| self.kind(t) == EQ)
    }

    /// `OPERATOR`.
    fn operator(&self, n: NodeId) -> Range {
        match self.kind(n) {
            BINARY_EXPRESSION | BINARY_WITH_TYPE | PREFIX_EXPRESSION | POSTFIX_EXPRESSION | IS_EXPRESSION => match self.operation_reference(n) {
                Some(op) => self.el(op),
                None => self.el(n),
            },
            _ => self.el(n),
        }
    }

    /// `referenceIfShort`.
    fn reference_if_short(&self, n: NodeId) -> Option<NodeId> {
        match self.kind(n) {
            CALLABLE_REFERENCE_EXPRESSION => {
                let r = self.tree.child_nodes(n).filter(|c| self.kind(*c) != COLONCOLON).last()?;
                self.reference_if_short(r)
            }
            DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => self.selector(n).and_then(|s| self.reference_if_short(s)),
            CALL_EXPRESSION => self.call_callee(n),
            ARRAY_ACCESS_EXPRESSION => None,
            REFERENCE_EXPRESSION | THIS_EXPRESSION => Some(n),
            _ => None,
        }
    }

    /// `VARIABLE_INITIALIZER`.
    fn variable_initializer(&self, n: NodeId) -> NodeId {
        match self.kind(n) {
            PROPERTY | DESTRUCTURING_DECLARATION_ENTRY | BACKING_FIELD | VALUE_PARAMETER => {
                let init = self.parameter_default_value(n);
                if let Some(r) = init.and_then(|i| self.reference_if_short(i)) {
                    return r;
                }
                if let Some(eq) = self.child(n, EQ) {
                    return eq;
                }
                if let Some(i) = init {
                    return i;
                }
                if matches!(self.kind(n), VALUE_PARAMETER | DESTRUCTURING_DECLARATION_ENTRY) {
                    if let Some(t) = self.child(n, TYPE_REFERENCE) {
                        return t;
                    }
                }
                n
            }
            _ => n,
        }
    }
}
