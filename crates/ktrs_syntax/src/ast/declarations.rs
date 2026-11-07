//! Declarations: KtDeclaration and subclasses.
//!
//! Port of KtDeclaration, KtClassOrObject, KtClass, KtObjectDeclaration, KtEnumEntry, KtClassBody,
//! KtCompanionBlock, KtConstructor, KtNamedFunction, KtFunctionLiteral, KtProperty,
//! KtPropertyAccessor, KtBackingField, KtParameter, KtTypeAlias, KtAnonymousInitializer,
//! KtDestructuringDeclaration(Entry) and `KtPsiUtil.isLocal` from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use super::*;
use crate::kind::SyntaxKind::*;

ast_node!(
    /// `KtDeclaration`.
    KtDeclaration: CLASS | FUN | PROPERTY | DESTRUCTURING_DECLARATION | DESTRUCTURING_DECLARATION_ENTRY
        | OBJECT_DECLARATION | TYPEALIAS | ENUM_ENTRY | CLASS_INITIALIZER | SCRIPT_INITIALIZER
        | SECONDARY_CONSTRUCTOR | PRIMARY_CONSTRUCTOR | TYPE_PARAMETER | VALUE_PARAMETER
        | PROPERTY_ACCESSOR | BACKING_FIELD | SCRIPT | FUNCTION_LITERAL
);
impl KtModifierListOwner for KtDeclaration {}

impl KtDeclaration {
    pub fn as_expression(self) -> KtExpression {
        KtExpression(self.0)
    }
    /// `KtNamedDeclaration.getNameIdentifier()`.
    pub fn name_identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    /// `KtNamedDeclaration.getName()` (with the companion object default name).
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        if t.kind(self.0) == OBJECT_DECLARATION {
            return KtObjectDeclaration(self.0).name(t);
        }
        self.name_identifier(t).map(|i| unquote_identifier(t.node_text(i)))
    }
    /// `KtDeclaration.containingClassOrObject`: the class declaring this as a member.
    pub fn containing_class_or_object(self, t: &SyntaxTree) -> Option<KtClassOrObject> {
        if t.kind(self.0) == DESTRUCTURING_DECLARATION_ENTRY {
            let d = KtDestructuringDeclarationEntry(self.0).destructuring_declaration(t)?;
            return KtDeclaration(d.0).containing_class_or_object(t);
        }
        let parent = t.parent(self.0)?;
        match t.kind(parent) {
            CLASS_BODY => KtClassBody(parent).containing_class_or_object(t),
            CLASS | OBJECT_DECLARATION | ENUM_ENTRY => Some(KtClassOrObject(parent)),
            VALUE_PARAMETER_LIST => {
                let pc = t.parent(parent)?;
                (t.kind(pc) == PRIMARY_CONSTRUCTOR).then(|| KtPrimaryConstructor(pc).containing_class_or_object(t)).flatten()
            }
            _ => None,
        }
    }
    /// `isClassBodyMember`: declared directly in a class body (scripts are not supported).
    pub fn is_class_body_member(self, t: &SyntaxTree) -> bool {
        t.parent(self.0).is_some_and(|p| t.kind(p) == CLASS_BODY)
    }
    /// `KtPsiUtil.isLocal(declaration)`.
    pub fn is_local(self, t: &SyntaxTree) -> bool {
        enclosing_element_for_local_declaration(t, self.0, true).is_some()
    }
}

/// `KtPsiUtil.getEnclosingElementForLocalDeclaration(declaration, skipParameters)`.
pub fn enclosing_element_for_local_declaration(t: &SyntaxTree, declaration: NodeId, skip_parameters: bool) -> Option<NodeId> {
    let mut declaration = declaration;
    match t.kind(declaration) {
        TYPE_PARAMETER if skip_parameters => {
            // `getParentOfType(KtNamedDeclaration)`
            let mut cur = t.parent(declaration);
            while let Some(c) = cur {
                if matches!(t.kind(c), CLASS | OBJECT_DECLARATION | FUN | PROPERTY | TYPEALIAS | ENUM_ENTRY | VALUE_PARAMETER) {
                    break;
                }
                cur = t.parent(c);
            }
            declaration = cur?;
        }
        VALUE_PARAMETER => {
            let mut cur = t.parent(declaration);
            while let Some(c) = cur {
                if t.kind(c) == FUNCTION_TYPE {
                    return Some(c);
                }
                cur = t.parent(c);
            }
            let parent = t.parent(declaration);
            let grand = parent.and_then(|p| t.parent(p));
            if KtParameter(declaration).has_val_or_var(t) && grand.is_some_and(|g| t.kind(g) == PRIMARY_CONSTRUCTOR) {
                let class = KtPrimaryConstructor(grand.unwrap()).containing_class_or_object(t)?;
                return enclosing_element_for_local_declaration(t, class.0, skip_parameters);
            } else if skip_parameters
                && parent.is_some_and(|p| t.kind(p) != FOR)
                && grand.is_some_and(|g| t.kind(g) == FUN)
            {
                declaration = grand.unwrap();
            }
        }
        _ => {}
    }
    if t.kind(declaration) == KT_FILE {
        return Some(declaration);
    }
    let is_non_local_callable = match t.kind(declaration) {
        PROPERTY => !KtProperty(declaration).is_local(t),
        FUN => !KtNamedFunction(declaration).is_local(t),
        FUNCTION_LITERAL => false,
        _ => false,
    };
    let mut current = t.parent(declaration);
    while let Some(cur) = current {
        let ck = t.kind(cur);
        if ck == KT_FILE {
            return None;
        }
        let parent = t.parent(cur);
        let pk = parent.map(|p| t.kind(p));
        if pk == Some(SCRIPT) {
            return None;
        }
        if matches!(ck, CLASS_INITIALIZER | SCRIPT_INITIALIZER) {
            return KtAnonymousInitializer(cur).body(t).map(|b| b.0);
        }
        if matches!(ck, PROPERTY | FUN | FUNCTION_LITERAL) {
            match pk {
                Some(KT_FILE) => return Some(cur),
                Some(CLASS_BODY) if !is_member_of_object_expression(t, cur) => return parent,
                Some(BLOCK) => {
                    if parent.and_then(|p| t.parent(p)).is_some_and(|g| t.kind(g) == SCRIPT) {
                        return parent;
                    }
                }
                _ => {}
            }
        }
        if ck == VALUE_PARAMETER {
            return Some(cur);
        }
        if ck == VALUE_ARGUMENT && !is_non_local_callable {
            return Some(cur);
        }
        if ck == BLOCK && (!is_non_local_callable || pk != Some(FUNCTION_LITERAL)) {
            return Some(cur);
        }
        if matches!(ck, DELEGATED_SUPER_TYPE_ENTRY | SUPER_TYPE_CALL_ENTRY) {
            if let Some(g) = parent.and_then(|p| t.parent(p)) {
                if matches!(t.kind(g), CLASS | OBJECT_DECLARATION | ENUM_ENTRY)
                    && t.parent(g).is_none_or(|gp| t.kind(gp) != OBJECT_LITERAL)
                {
                    return Some(g);
                }
            }
        }
        if ck == CLASS_BODY && pk == Some(ENUM_ENTRY) {
            return Some(cur);
        }
        current = parent;
    }
    None
}

fn is_member_of_object_expression(t: &SyntaxTree, n: NodeId) -> bool {
    let Some(parent) = t.parent(n) else { return false };
    if t.kind(parent) != CLASS_BODY {
        return false;
    }
    let Some(grand) = t.parent(parent) else { return false };
    if t.kind(grand) != OBJECT_DECLARATION {
        return false;
    }
    t.parent(grand).is_some_and(|g| t.kind(g) == OBJECT_LITERAL)
}

// ------------------------------------------------------------------------------- classes

ast_node!(
    /// `KtClassOrObject` (`KtClass`, `KtObjectDeclaration`, `KtEnumEntry`).
    KtClassOrObject: CLASS | OBJECT_DECLARATION | ENUM_ENTRY
);
impl KtModifierListOwner for KtClassOrObject {}
impl KtTypeParameterListOwner for KtClassOrObject {}

impl KtClassOrObject {
    pub fn as_declaration(self) -> KtDeclaration {
        KtDeclaration(self.0)
    }
    pub fn name_identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    /// `getName()` (`Companion` for unnamed nested companion objects).
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        KtDeclaration(self.0).name(t)
    }
    pub fn super_type_list(self, t: &SyntaxTree) -> Option<KtSuperTypeList> {
        child(t, self.0, SUPER_TYPE_LIST).map(KtSuperTypeList)
    }
    /// `getSuperTypeListEntries()` (for enum entries: the initializer list entries).
    pub fn super_type_list_entries(self, t: &SyntaxTree) -> Vec<KtSuperTypeListEntry> {
        if t.kind(self.0) == ENUM_ENTRY {
            return KtEnumEntry(self.0).initializer_list(t).map(|l| l.initializers(t).collect()).unwrap_or_default();
        }
        self.super_type_list(t).map(|l| l.entries(t).collect()).unwrap_or_default()
    }
    /// `getBody()`.
    pub fn body(self, t: &SyntaxTree) -> Option<KtClassBody> {
        child(t, self.0, CLASS_BODY).map(KtClassBody)
    }
    /// `getDeclarations()`.
    pub fn declarations(self, t: &SyntaxTree) -> Vec<KtDeclaration> {
        self.body(t).map(|b| b.declarations(t).collect()).unwrap_or_default()
    }
    /// `getPrimaryConstructor()`.
    pub fn primary_constructor(self, t: &SyntaxTree) -> Option<KtPrimaryConstructor> {
        child(t, self.0, PRIMARY_CONSTRUCTOR).map(KtPrimaryConstructor)
    }
    pub fn primary_constructor_parameters(self, t: &SyntaxTree) -> Vec<KtParameter> {
        self.primary_constructor(t).map(|c| c.value_parameters(t)).unwrap_or_default()
    }
    pub fn has_explicit_primary_constructor(self, t: &SyntaxTree) -> bool {
        self.primary_constructor(t).is_some()
    }
    pub fn has_primary_constructor(self, t: &SyntaxTree) -> bool {
        self.has_explicit_primary_constructor(t) || !self.has_secondary_constructors(t)
    }
    pub fn secondary_constructors(self, t: &SyntaxTree) -> Vec<KtSecondaryConstructor> {
        self.body(t).map(|b| b.secondary_constructors(t).collect()).unwrap_or_default()
    }
    pub fn has_secondary_constructors(self, t: &SyntaxTree) -> bool {
        self.body(t).is_some_and(|b| b.secondary_constructors(t).next().is_some())
    }
    pub fn is_annotation(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, ANNOTATION_KEYWORD)
    }
    pub fn is_data(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, DATA_KEYWORD)
    }
    /// `hasInnerModifier()`.
    pub fn has_inner_modifier(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, INNER_KEYWORD)
    }
    pub fn is_top_level(self, t: &SyntaxTree) -> bool {
        t.parent(self.0).is_some_and(|p| t.kind(p) == KT_FILE)
    }
    /// `isLocal()`.
    pub fn is_local(self, t: &SyntaxTree) -> bool {
        KtDeclaration(self.0).is_local(t)
    }
    /// `KtClass` view.
    pub fn as_class(self, t: &SyntaxTree) -> Option<KtClass> {
        KtClass::cast(t, self.0)
    }
    pub fn as_object_declaration(self, t: &SyntaxTree) -> Option<KtObjectDeclaration> {
        KtObjectDeclaration::cast(t, self.0)
    }
    pub fn is_interface(self, t: &SyntaxTree) -> bool {
        t.kind(self.0) == CLASS && KtClass(self.0).is_interface(t)
    }
    pub fn is_enum(self, t: &SyntaxTree) -> bool {
        t.kind(self.0) == CLASS && KtClass(self.0).is_enum(t)
    }
    pub fn companion_blocks(self, t: &SyntaxTree) -> Vec<KtCompanionBlock> {
        self.body(t).map(|b| b.companion_blocks(t).collect()).unwrap_or_default()
    }
    /// `getDeclarationKeyword()`.
    pub fn declaration_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        t.children(self.0).find(|c| matches!(t.kind(*c), CLASS_KEYWORD | INTERFACE_KEYWORD | OBJECT_KEYWORD))
    }
}

ast_node!(
    /// `KtClass` (classes, interfaces, enum and annotation classes).
    KtClass: CLASS
);
impl KtModifierListOwner for KtClass {}
impl KtTypeParameterListOwner for KtClass {}

impl KtClass {
    pub fn as_class_or_object(self) -> KtClassOrObject {
        KtClassOrObject(self.0)
    }
    /// `isInterface()`.
    pub fn is_interface(self, t: &SyntaxTree) -> bool {
        has_child(t, self.0, INTERFACE_KEYWORD)
    }
    /// `isEnum()`.
    pub fn is_enum(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, ENUM_KEYWORD)
    }
    pub fn is_sealed(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, SEALED_KEYWORD)
    }
    pub fn is_inner(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, INNER_KEYWORD)
    }
    pub fn is_value(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, VALUE_KEYWORD)
    }
    pub fn is_inline(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, INLINE_KEYWORD)
    }
    pub fn is_fun(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, FUN_KEYWORD)
    }
}

ast_node!(
    /// `KtObjectDeclaration` (object declarations, companion objects, object literal bodies).
    KtObjectDeclaration: OBJECT_DECLARATION
);
impl KtModifierListOwner for KtObjectDeclaration {}
impl KtTypeParameterListOwner for KtObjectDeclaration {}

impl KtObjectDeclaration {
    pub fn as_class_or_object(self) -> KtClassOrObject {
        KtClassOrObject(self.0)
    }
    /// `isCompanion()`.
    pub fn is_companion(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, COMPANION_KEYWORD)
    }
    /// `isObjectLiteral()`.
    pub fn is_object_literal(self, t: &SyntaxTree) -> bool {
        t.parent(self.0).is_some_and(|p| t.kind(p) == OBJECT_LITERAL)
    }
    /// `getName()`: `Companion` for an unnamed non-top-level companion object.
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        if let Some(i) = child(t, self.0, IDENTIFIER) {
            return Some(unquote_identifier(t.node_text(i)));
        }
        if self.is_companion(t) && !KtClassOrObject(self.0).is_top_level(t) {
            return Some("Companion");
        }
        None
    }
    pub fn object_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, OBJECT_KEYWORD)
    }
}

ast_node!(
    /// `KtEnumEntry`.
    KtEnumEntry: ENUM_ENTRY
);
impl KtModifierListOwner for KtEnumEntry {}

impl KtEnumEntry {
    pub fn as_class_or_object(self) -> KtClassOrObject {
        KtClassOrObject(self.0)
    }
    pub fn name_identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        self.name_identifier(t).map(|i| unquote_identifier(t.node_text(i)))
    }
    /// `getInitializerList()`.
    pub fn initializer_list(self, t: &SyntaxTree) -> Option<KtInitializerList> {
        child(t, self.0, INITIALIZER_LIST).map(KtInitializerList)
    }
    pub fn body(self, t: &SyntaxTree) -> Option<KtClassBody> {
        child(t, self.0, CLASS_BODY).map(KtClassBody)
    }
}

ast_node!(
    /// `KtClassBody`.
    KtClassBody: CLASS_BODY
);

/// An element of `KtClassBody.declarationsAndCompanionBlocks`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KtDeclarationOrCompanionBlock {
    Declaration(KtDeclaration),
    CompanionBlock(KtCompanionBlock),
}

impl KtClassBody {
    /// `getDeclarations()`.
    pub fn declarations(self, t: &SyntaxTree) -> impl Iterator<Item = KtDeclaration> + '_ {
        children_cast::<KtDeclaration>(t, self.0)
    }
    /// `declarationsAndCompanionBlocks`.
    pub fn declarations_and_companion_blocks(self, t: &SyntaxTree) -> impl Iterator<Item = KtDeclarationOrCompanionBlock> + '_ {
        t.children(self.0).filter_map(move |c| {
            let k = t.kind(c);
            if k == COMPANION_BLOCK {
                Some(KtDeclarationOrCompanionBlock::CompanionBlock(KtCompanionBlock(c)))
            } else if is_declaration_kind(k) {
                Some(KtDeclarationOrCompanionBlock::Declaration(KtDeclaration(c)))
            } else {
                None
            }
        })
    }
    pub fn anonymous_initializers(self, t: &SyntaxTree) -> impl Iterator<Item = KtAnonymousInitializer> + '_ {
        children(t, self.0, CLASS_INITIALIZER).map(KtAnonymousInitializer)
    }
    pub fn secondary_constructors(self, t: &SyntaxTree) -> impl Iterator<Item = KtSecondaryConstructor> + '_ {
        children(t, self.0, SECONDARY_CONSTRUCTOR).map(KtSecondaryConstructor)
    }
    pub fn properties(self, t: &SyntaxTree) -> impl Iterator<Item = KtProperty> + '_ {
        children(t, self.0, PROPERTY).map(KtProperty)
    }
    pub fn functions(self, t: &SyntaxTree) -> impl Iterator<Item = KtNamedFunction> + '_ {
        children(t, self.0, FUN).map(KtNamedFunction)
    }
    pub fn enum_entries(self, t: &SyntaxTree) -> impl Iterator<Item = KtEnumEntry> + '_ {
        children(t, self.0, ENUM_ENTRY).map(KtEnumEntry)
    }
    pub fn companion_blocks(self, t: &SyntaxTree) -> impl Iterator<Item = KtCompanionBlock> + '_ {
        children(t, self.0, COMPANION_BLOCK).map(KtCompanionBlock)
    }
    /// `allCompanionObjects`.
    pub fn all_companion_objects(self, t: &SyntaxTree) -> impl Iterator<Item = KtObjectDeclaration> + '_ {
        children(t, self.0, OBJECT_DECLARATION).map(KtObjectDeclaration).filter(move |o| o.is_companion(t))
    }
    /// `danglingModifierLists`.
    pub fn dangling_modifier_lists(self, t: &SyntaxTree) -> impl Iterator<Item = KtModifierList> + '_ {
        children(t, self.0, MODIFIER_LIST).map(KtModifierList)
    }
    pub fn l_brace(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, LBRACE)
    }
    pub fn r_brace(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, RBRACE)
    }
    /// The class or object owning this body (`getParent() as? KtClassOrObject`).
    pub fn containing_class_or_object(self, t: &SyntaxTree) -> Option<KtClassOrObject> {
        KtClassOrObject::cast(t, t.parent(self.0)?)
    }
}

ast_node!(
    /// `KtCompanionBlock` (`companion { ... }` in a class body).
    KtCompanionBlock: COMPANION_BLOCK
);

impl KtCompanionBlock {
    pub fn body(self, t: &SyntaxTree) -> Option<KtClassBody> {
        child(t, self.0, CLASS_BODY).map(KtClassBody)
    }
    pub fn declarations(self, t: &SyntaxTree) -> Vec<KtDeclaration> {
        self.body(t).map(|b| b.declarations(t).collect()).unwrap_or_default()
    }
}

// ------------------------------------------------------------------------------- constructors

ast_node!(
    /// `KtPrimaryConstructor`.
    KtPrimaryConstructor: PRIMARY_CONSTRUCTOR
);
impl KtModifierListOwner for KtPrimaryConstructor {}

impl KtPrimaryConstructor {
    pub fn value_parameter_list(self, t: &SyntaxTree) -> Option<KtParameterList> {
        child(t, self.0, VALUE_PARAMETER_LIST).map(KtParameterList)
    }
    pub fn value_parameters(self, t: &SyntaxTree) -> Vec<KtParameter> {
        self.value_parameter_list(t).map(|l| l.parameters(t).collect()).unwrap_or_default()
    }
    /// `getContainingClassOrObject()`.
    pub fn containing_class_or_object(self, t: &SyntaxTree) -> Option<KtClassOrObject> {
        KtClassOrObject::cast(t, t.parent(self.0)?)
    }
    pub fn constructor_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, CONSTRUCTOR_KEYWORD)
    }
}

ast_node!(
    /// `KtSecondaryConstructor`.
    KtSecondaryConstructor: SECONDARY_CONSTRUCTOR
);
impl KtModifierListOwner for KtSecondaryConstructor {}

impl KtSecondaryConstructor {
    pub fn value_parameter_list(self, t: &SyntaxTree) -> Option<KtParameterList> {
        child(t, self.0, VALUE_PARAMETER_LIST).map(KtParameterList)
    }
    pub fn value_parameters(self, t: &SyntaxTree) -> Vec<KtParameter> {
        self.value_parameter_list(t).map(|l| l.parameters(t).collect()).unwrap_or_default()
    }
    /// `getDelegationCallOrNull()` (PSI's `getDelegationCall()` asserts presence).
    pub fn delegation_call(self, t: &SyntaxTree) -> Option<KtConstructorDelegationCall> {
        child(t, self.0, CONSTRUCTOR_DELEGATION_CALL).map(KtConstructorDelegationCall)
    }
    /// `isDelegatedCallToThis()`.
    pub fn is_delegated_call_to_this(self, t: &SyntaxTree) -> bool {
        self.delegation_call(t).is_none_or(|c| c.is_call_to_this(t))
    }
    /// `isExplicitDelegationCall()`.
    pub fn is_explicit_delegation_call(self, t: &SyntaxTree) -> bool {
        self.delegation_call(t).is_some_and(|c| !c.is_implicit(t))
    }
    /// `getBodyExpression()`.
    pub fn body_expression(self, t: &SyntaxTree) -> Option<KtBlockExpression> {
        child(t, self.0, BLOCK).map(KtBlockExpression)
    }
    pub fn contract_description(self, t: &SyntaxTree) -> Option<KtContractEffectList> {
        child(t, self.0, CONTRACT_EFFECT_LIST).map(KtContractEffectList)
    }
    pub fn containing_class_or_object(self, t: &SyntaxTree) -> Option<KtClassOrObject> {
        KtDeclaration(self.0).containing_class_or_object(t)
    }
    /// `mayHaveContract()` (`isLegacyContractPresentPsiCheck`).
    pub fn may_have_contract(self, t: &SyntaxTree) -> bool {
        self.body_expression(t).is_some_and(|b| is_legacy_contract_present(t, b))
    }
}

ast_node!(
    /// `KtConstructorDelegationCall` (`: this(...)` / `: super(...)`, empty when implicit).
    KtConstructorDelegationCall: CONSTRUCTOR_DELEGATION_CALL
);

impl KtConstructorDelegationCall {
    pub fn callee_expression(self, t: &SyntaxTree) -> Option<KtConstructorDelegationReferenceExpression> {
        child(t, self.0, CONSTRUCTOR_DELEGATION_REFERENCE).map(KtConstructorDelegationReferenceExpression)
    }
    pub fn value_argument_list(self, t: &SyntaxTree) -> Option<KtValueArgumentList> {
        child(t, self.0, VALUE_ARGUMENT_LIST).map(KtValueArgumentList)
    }
    pub fn value_arguments(self, t: &SyntaxTree) -> Vec<KtValueArgument> {
        self.value_argument_list(t).map(|l| l.arguments(t).collect()).unwrap_or_default()
    }
    /// `isImplicit()`: the callee has no text.
    pub fn is_implicit(self, t: &SyntaxTree) -> bool {
        self.callee_expression(t).is_some_and(|c| t.children(c.0).next().is_none())
    }
    /// `isCallToThis()`.
    pub fn is_call_to_this(self, t: &SyntaxTree) -> bool {
        self.callee_expression(t).is_some_and(|c| c.is_this(t))
    }
}

ast_node!(
    /// `KtConstructorDelegationReferenceExpression`.
    KtConstructorDelegationReferenceExpression: CONSTRUCTOR_DELEGATION_REFERENCE
);

impl KtConstructorDelegationReferenceExpression {
    pub fn is_this(self, t: &SyntaxTree) -> bool {
        has_child(t, self.0, THIS_KEYWORD)
    }
}

// ------------------------------------------------------------------------------- functions

/// `isLegacyContractPresentPsiCheck`: the first statement of `block` (unwrapped) is a
/// `contract { }` or `kotlin.contracts.contract { }` call.
pub fn is_legacy_contract_present(t: &SyntaxTree, block: KtBlockExpression) -> bool {
    let Some(first) = block.first_statement(t) else { return false };
    first.unwrap_parentheses_labels_and_annotations(t).is_contract_description_call_psi_check(t)
}

ast_node!(
    /// `KtNamedFunction` (named functions and anonymous `fun() {}` expressions).
    KtNamedFunction: FUN
);
impl KtModifierListOwner for KtNamedFunction {}
impl KtTypeParameterListOwner for KtNamedFunction {}

impl KtNamedFunction {
    pub fn as_declaration(self) -> KtDeclaration {
        KtDeclaration(self.0)
    }
    pub fn name_identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        self.name_identifier(t).map(|i| unquote_identifier(t.node_text(i)))
    }
    pub fn fun_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, FUN_KEYWORD)
    }
    pub fn equals_token(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, EQ)
    }
    /// `hasBlockBody()`: no `=`.
    pub fn has_block_body(self, t: &SyntaxTree) -> bool {
        self.equals_token(t).is_none()
    }
    /// `getBodyExpression()`.
    pub fn body_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    /// `getBodyBlockExpression()`.
    pub fn body_block_expression(self, t: &SyntaxTree) -> Option<KtBlockExpression> {
        self.body_expression(t).and_then(|e| KtBlockExpression::cast(t, e.0))
    }
    pub fn has_body(self, t: &SyntaxTree) -> bool {
        self.body_expression(t).is_some()
    }
    pub fn value_parameter_list(self, t: &SyntaxTree) -> Option<KtParameterList> {
        child(t, self.0, VALUE_PARAMETER_LIST).map(KtParameterList)
    }
    pub fn value_parameters(self, t: &SyntaxTree) -> Vec<KtParameter> {
        self.value_parameter_list(t).map(|l| l.parameters(t).collect()).unwrap_or_default()
    }
    /// `getReceiverTypeReference()`: a type reference before `(` or `:`.
    pub fn receiver_type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        for c in t.children(self.0) {
            match t.kind(c) {
                LPAR | COLON | VALUE_PARAMETER_LIST => return None,
                TYPE_REFERENCE => return Some(KtTypeReference(c)),
                _ => {}
            }
        }
        None
    }
    /// `getTypeReference()`: the first type reference after `:`.
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        type_reference_after_colon(t, self.0)
    }
    pub fn contract_description(self, t: &SyntaxTree) -> Option<KtContractEffectList> {
        child(t, self.0, CONTRACT_EFFECT_LIST).map(KtContractEffectList)
    }
    /// `isLocal()`.
    pub fn is_local(self, t: &SyntaxTree) -> bool {
        match t.parent(self.0) {
            None => false,
            Some(p) => !matches!(t.kind(p), KT_FILE | CLASS_BODY) && !is_script_member(t, self.0),
        }
    }
    /// `isAnonymous`: a local function without name.
    pub fn is_anonymous(self, t: &SyntaxTree) -> bool {
        self.name_identifier(t).is_none() && self.is_local(t)
    }
    pub fn is_top_level(self, t: &SyntaxTree) -> bool {
        t.parent(self.0).is_some_and(|p| t.kind(p) == KT_FILE)
    }
    /// `mayHaveContract()` (`isLegacyContractPresentPsiCheck`).
    pub fn may_have_contract(self, t: &SyntaxTree) -> bool {
        self.body_block_expression(t).is_some_and(|b| is_legacy_contract_present(t, b))
    }
}

/// Declaration directly inside a script block.
fn is_script_member(t: &SyntaxTree, n: NodeId) -> bool {
    t.parent(n)
        .filter(|p| t.kind(*p) == BLOCK)
        .and_then(|p| t.parent(p))
        .is_some_and(|g| t.kind(g) == SCRIPT)
}

/// `typeRefHelpers.getTypeReference`: first `TYPE_REFERENCE` sibling after the first `:`.
fn type_reference_after_colon(t: &SyntaxTree, n: NodeId) -> Option<KtTypeReference> {
    t.children(n)
        .skip_while(|c| t.kind(*c) != COLON)
        .find(|c| t.kind(*c) == TYPE_REFERENCE)
        .map(KtTypeReference)
}

ast_node!(
    /// `KtFunctionLiteral` (the function inside a `KtLambdaExpression`).
    KtFunctionLiteral: FUNCTION_LITERAL
);

impl KtFunctionLiteral {
    pub fn value_parameter_list(self, t: &SyntaxTree) -> Option<KtParameterList> {
        child(t, self.0, VALUE_PARAMETER_LIST).map(KtParameterList)
    }
    pub fn value_parameters(self, t: &SyntaxTree) -> Vec<KtParameter> {
        self.value_parameter_list(t).map(|l| l.parameters(t).collect()).unwrap_or_default()
    }
    /// `getBodyExpression()`.
    pub fn body_expression(self, t: &SyntaxTree) -> Option<KtBlockExpression> {
        child(t, self.0, BLOCK).map(KtBlockExpression)
    }
    /// `getArrow()`.
    pub fn arrow(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, ARROW)
    }
    /// `hasParameterSpecification()`.
    pub fn has_parameter_specification(self, t: &SyntaxTree) -> bool {
        self.arrow(t).is_some()
    }
    pub fn l_brace(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, LBRACE)
    }
    pub fn r_brace(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, RBRACE)
    }
}

// ------------------------------------------------------------------------------- properties

ast_node!(
    /// `KtProperty` (member, top-level and local variables, `when` subject variables).
    KtProperty: PROPERTY
);
impl KtModifierListOwner for KtProperty {}
impl KtTypeParameterListOwner for KtProperty {}

impl KtProperty {
    pub fn as_declaration(self) -> KtDeclaration {
        KtDeclaration(self.0)
    }
    pub fn name_identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        self.name_identifier(t).map(|i| unquote_identifier(t.node_text(i)))
    }
    /// `isSingleUnderscore`.
    pub fn is_single_underscore(self, t: &SyntaxTree) -> bool {
        self.name_identifier(t).is_some_and(|i| t.node_text(i) == "_")
    }
    /// `isVar()`.
    pub fn is_var(self, t: &SyntaxTree) -> bool {
        has_child(t, self.0, VAR_KEYWORD)
    }
    pub fn val_or_var_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        t.children(self.0).find(|c| matches!(t.kind(*c), VAL_KEYWORD | VAR_KEYWORD))
    }
    /// `isTopLevel()`.
    pub fn is_top_level(self, t: &SyntaxTree) -> bool {
        t.parent(self.0).is_some_and(|p| t.kind(p) == KT_FILE)
    }
    /// `isMember()`: declared in a class body or a script.
    pub fn is_member(self, t: &SyntaxTree) -> bool {
        t.parent(self.0).is_some_and(|p| t.kind(p) == CLASS_BODY) || is_script_member(t, self.0)
    }
    /// `isLocal()`.
    pub fn is_local(self, t: &SyntaxTree) -> bool {
        !self.is_top_level(t) && !self.is_member(t)
    }
    /// `getReceiverTypeReference()`: a type reference before `:`.
    pub fn receiver_type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        for c in t.children(self.0) {
            match t.kind(c) {
                COLON => return None,
                TYPE_REFERENCE => return Some(KtTypeReference(c)),
                _ => {}
            }
        }
        None
    }
    /// `getTypeReference()`.
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        type_reference_after_colon(t, self.0)
    }
    /// `getInitializer()`.
    pub fn initializer(self, t: &SyntaxTree) -> Option<KtExpression> {
        next_sibling_cast_after(t, self.0, EQ)
    }
    pub fn has_initializer(self, t: &SyntaxTree) -> bool {
        self.initializer(t).is_some()
    }
    /// `getDelegate()`.
    pub fn delegate(self, t: &SyntaxTree) -> Option<KtPropertyDelegate> {
        child(t, self.0, PROPERTY_DELEGATE).map(KtPropertyDelegate)
    }
    pub fn has_delegate(self, t: &SyntaxTree) -> bool {
        self.delegate(t).is_some()
    }
    /// `getDelegateExpression()`.
    pub fn delegate_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        self.delegate(t)?.expression(t)
    }
    pub fn accessors(self, t: &SyntaxTree) -> impl Iterator<Item = KtPropertyAccessor> + '_ {
        children(t, self.0, PROPERTY_ACCESSOR).map(KtPropertyAccessor)
    }
    /// `getGetter()`.
    pub fn getter(self, t: &SyntaxTree) -> Option<KtPropertyAccessor> {
        self.accessors(t).find(|a| a.is_getter(t))
    }
    /// `getSetter()`.
    pub fn setter(self, t: &SyntaxTree) -> Option<KtPropertyAccessor> {
        self.accessors(t).find(|a| a.is_setter(t))
    }
    /// `getFieldDeclaration()`.
    pub fn field_declaration(self, t: &SyntaxTree) -> Option<KtBackingField> {
        child(t, self.0, BACKING_FIELD).map(KtBackingField)
    }
}

ast_node!(
    /// `KtPropertyDelegate` (`by expr`).
    KtPropertyDelegate: PROPERTY_DELEGATE
);

impl KtPropertyDelegate {
    pub fn expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    pub fn by_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, BY_KEYWORD)
    }
}

ast_node!(
    /// `KtPropertyAccessor`.
    KtPropertyAccessor: PROPERTY_ACCESSOR
);
impl KtModifierListOwner for KtPropertyAccessor {}

impl KtPropertyAccessor {
    pub fn is_getter(self, t: &SyntaxTree) -> bool {
        has_child(t, self.0, GET_KEYWORD)
    }
    pub fn is_setter(self, t: &SyntaxTree) -> bool {
        has_child(t, self.0, SET_KEYWORD)
    }
    pub fn equals_token(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, EQ)
    }
    pub fn has_block_body(self, t: &SyntaxTree) -> bool {
        self.equals_token(t).is_none()
    }
    /// `getBodyExpression()`.
    pub fn body_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    pub fn body_block_expression(self, t: &SyntaxTree) -> Option<KtBlockExpression> {
        self.body_expression(t).and_then(|e| KtBlockExpression::cast(t, e.0))
    }
    pub fn has_body(self, t: &SyntaxTree) -> bool {
        self.body_expression(t).is_some()
    }
    pub fn value_parameter_list(self, t: &SyntaxTree) -> Option<KtParameterList> {
        child(t, self.0, VALUE_PARAMETER_LIST).map(KtParameterList)
    }
    pub fn value_parameters(self, t: &SyntaxTree) -> Vec<KtParameter> {
        self.value_parameter_list(t).map(|l| l.parameters(t).collect()).unwrap_or_default()
    }
    /// `getReturnTypeReference()` / `getTypeReference()`.
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    pub fn contract_description(self, t: &SyntaxTree) -> Option<KtContractEffectList> {
        child(t, self.0, CONTRACT_EFFECT_LIST).map(KtContractEffectList)
    }
    /// `getProperty()`.
    pub fn property(self, t: &SyntaxTree) -> Option<KtProperty> {
        KtProperty::cast(t, t.parent(self.0)?)
    }
    /// `mayHaveContract()` (`isLegacyContractPresentPsiCheck`).
    pub fn may_have_contract(self, t: &SyntaxTree) -> bool {
        self.body_block_expression(t).is_some_and(|b| is_legacy_contract_present(t, b))
    }
}

ast_node!(
    /// `KtBackingField` (`field = ...` explicit backing field).
    KtBackingField: BACKING_FIELD
);
impl KtModifierListOwner for KtBackingField {}

impl KtBackingField {
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    pub fn initializer(self, t: &SyntaxTree) -> Option<KtExpression> {
        next_sibling_cast_after(t, self.0, EQ)
    }
}

// ------------------------------------------------------------------------------- parameters

ast_node!(
    /// `KtParameter` (function, constructor, lambda, catch, for-loop and context parameters).
    KtParameter: VALUE_PARAMETER
);
impl KtModifierListOwner for KtParameter {}

impl KtParameter {
    pub fn as_declaration(self) -> KtDeclaration {
        KtDeclaration(self.0)
    }
    pub fn name_identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        self.name_identifier(t).map(|i| unquote_identifier(t.node_text(i)))
    }
    pub fn is_single_underscore(self, t: &SyntaxTree) -> bool {
        self.name_identifier(t).is_some_and(|i| t.node_text(i) == "_")
    }
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    /// `getDefaultValue()`.
    pub fn default_value(self, t: &SyntaxTree) -> Option<KtExpression> {
        next_sibling_cast_after(t, self.0, EQ)
    }
    /// `hasDefaultValue()`.
    pub fn has_default_value(self, t: &SyntaxTree) -> bool {
        self.default_value(t).is_some()
    }
    pub fn equals_token(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, EQ)
    }
    /// `hasValOrVar()`.
    pub fn has_val_or_var(self, t: &SyntaxTree) -> bool {
        self.val_or_var_keyword(t).is_some()
    }
    pub fn val_or_var_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        t.children(self.0).find(|c| matches!(t.kind(*c), VAL_KEYWORD | VAR_KEYWORD))
    }
    /// `isMutable()`.
    pub fn is_mutable(self, t: &SyntaxTree) -> bool {
        has_child(t, self.0, VAR_KEYWORD)
    }
    /// `isVarArg()`.
    pub fn is_var_arg(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, VARARG_KEYWORD)
    }
    /// `getDestructuringDeclaration()`.
    pub fn destructuring_declaration(self, t: &SyntaxTree) -> Option<KtDestructuringDeclaration> {
        child(t, self.0, DESTRUCTURING_DECLARATION).map(KtDestructuringDeclaration)
    }
    /// `isLoopParameter()`.
    pub fn is_loop_parameter(self, t: &SyntaxTree) -> bool {
        t.parent(self.0).is_some_and(|p| t.kind(p) == FOR)
    }
    /// `getOwnerFunction()`-like: the declaration owning the parameter list.
    pub fn owner(self, t: &SyntaxTree) -> Option<NodeId> {
        let list = t.parent(self.0)?;
        if t.kind(list) == VALUE_PARAMETER_LIST {
            t.parent(list)
        } else {
            Some(list)
        }
    }
}

// ------------------------------------------------------------------------------- others

ast_node!(
    /// `KtTypeAlias`.
    KtTypeAlias: TYPEALIAS
);
impl KtModifierListOwner for KtTypeAlias {}
impl KtTypeParameterListOwner for KtTypeAlias {}

impl KtTypeAlias {
    pub fn name_identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        self.name_identifier(t).map(|i| unquote_identifier(t.node_text(i)))
    }
    /// `getTypeReference()`: the expanded type.
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    pub fn is_top_level(self, t: &SyntaxTree) -> bool {
        t.parent(self.0).is_some_and(|p| t.kind(p) == KT_FILE)
    }
}

ast_node!(
    /// `KtAnonymousInitializer` (`init {}` / script initializer).
    KtAnonymousInitializer: CLASS_INITIALIZER | SCRIPT_INITIALIZER
);
impl KtModifierListOwner for KtAnonymousInitializer {}

impl KtAnonymousInitializer {
    /// `getBody()`.
    pub fn body(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
}

ast_node!(
    /// `KtDestructuringDeclaration`.
    KtDestructuringDeclaration: DESTRUCTURING_DECLARATION
);
impl KtModifierListOwner for KtDestructuringDeclaration {}

impl KtDestructuringDeclaration {
    /// `getEntries()`, including entries wrapped in error elements.
    pub fn entries(self, t: &SyntaxTree) -> Vec<KtDestructuringDeclarationEntry> {
        let mut out = Vec::new();
        for c in t.children(self.0) {
            match t.kind(c) {
                DESTRUCTURING_DECLARATION_ENTRY => out.push(KtDestructuringDeclarationEntry(c)),
                ERROR_ELEMENT => out.extend(children(t, c, DESTRUCTURING_DECLARATION_ENTRY).map(KtDestructuringDeclarationEntry)),
                _ => {}
            }
        }
        out
    }
    /// `getInitializer()`.
    pub fn initializer(self, t: &SyntaxTree) -> Option<KtExpression> {
        next_sibling_cast_after(t, self.0, EQ)
    }
    pub fn is_var(self, t: &SyntaxTree) -> bool {
        has_child(t, self.0, VAR_KEYWORD)
    }
    pub fn val_or_var_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        t.children(self.0).find(|c| matches!(t.kind(*c), VAL_KEYWORD | VAR_KEYWORD))
    }
    /// `isFullForm()`: entries carry their own `val`/`var`.
    pub fn is_full_form(self, t: &SyntaxTree) -> bool {
        self.entries(t).first().is_some_and(|e| e.own_val_or_var_keyword(t).is_some())
    }
    /// `hasSquareBrackets()`.
    pub fn has_square_brackets(self, t: &SyntaxTree) -> bool {
        if has_child(t, self.0, LBRACKET) {
            return true;
        }
        child(t, self.0, ERROR_ELEMENT).is_some_and(|e| has_child(t, e, LBRACKET))
    }
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
}

ast_node!(
    /// `KtDestructuringDeclarationEntry`.
    KtDestructuringDeclarationEntry: DESTRUCTURING_DECLARATION_ENTRY
);
impl KtModifierListOwner for KtDestructuringDeclarationEntry {}

impl KtDestructuringDeclarationEntry {
    pub fn name_identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        self.name_identifier(t).map(|i| unquote_identifier(t.node_text(i)))
    }
    pub fn is_single_underscore(self, t: &SyntaxTree) -> bool {
        self.name_identifier(t).is_some_and(|i| t.node_text(i) == "_")
    }
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    /// `getDestructuringDeclaration()` (looking through a wrapping error element).
    pub fn destructuring_declaration(self, t: &SyntaxTree) -> Option<KtDestructuringDeclaration> {
        let mut parent = t.parent(self.0)?;
        if t.kind(parent) == ERROR_ELEMENT {
            parent = t.parent(parent)?;
        }
        KtDestructuringDeclaration::cast(t, parent)
    }
    /// `isVar()`.
    pub fn is_var(self, t: &SyntaxTree) -> bool {
        has_child(t, self.0, VAR_KEYWORD) || self.destructuring_declaration(t).is_some_and(|d| d.is_var(t))
    }
    pub fn own_val_or_var_keyword(self, t: &SyntaxTree) -> Option<NodeId> {
        t.children(self.0).find(|c| matches!(t.kind(*c), VAL_KEYWORD | VAR_KEYWORD))
    }
    /// `getInitializer()`: the name reference of `(val a = b)`.
    pub fn initializer(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        let eq = child(t, self.0, EQ)?;
        next_siblings(t, eq).find(|c| t.kind(*c) == REFERENCE_EXPRESSION).map(KtSimpleNameExpression)
    }
}
