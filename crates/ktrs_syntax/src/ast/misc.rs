//! Files, modifiers, annotations, arguments and other non-expression, non-type PSI elements.
//!
//! Port of KtFile/KtCommonFile, KtPackageDirective, KtImportDirective, KtModifierList,
//! KtAnnotationEntry, KtAnnotationUseSiteTarget, KtValueArgument, KtTypeParameter, KtTypeConstraint,
//! KtSuperTypeListEntry, KtContextParameterList, KtContractEffectList, ... from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.

use super::*;
use crate::kind::SyntaxKind::*;

// ------------------------------------------------------------------------------- file

ast_node!(
    /// `KtFile`.
    KtFile: KT_FILE
);

impl KtFile {
    pub fn root(tree: &SyntaxTree) -> Option<KtFile> {
        KtFile::cast(tree, NodeId::ROOT)
    }
    /// Children of the file before the first declaration (inclusive) of the given kind
    /// (`findChildBeforeFirstDeclarationInclusiveByType`).
    fn child_before_first_declaration(self, t: &SyntaxTree, kind: SyntaxKind) -> Option<NodeId> {
        for c in t.children(self.0) {
            let k = t.kind(c);
            if k == kind {
                return Some(c);
            }
            if is_declaration_kind(k) {
                return None;
            }
        }
        None
    }
    pub fn package_directive(self, t: &SyntaxTree) -> Option<KtPackageDirective> {
        self.child_before_first_declaration(t, PACKAGE_DIRECTIVE).map(KtPackageDirective)
    }
    pub fn file_annotation_list(self, t: &SyntaxTree) -> Option<KtFileAnnotationList> {
        self.child_before_first_declaration(t, FILE_ANNOTATION_LIST).map(KtFileAnnotationList)
    }
    pub fn import_lists(self, t: &SyntaxTree) -> impl Iterator<Item = KtImportList> + '_ {
        children(t, self.0, IMPORT_LIST).map(KtImportList)
    }
    /// `KtFile.importDirectives` (directives of all import lists).
    pub fn import_directives(self, t: &SyntaxTree) -> impl Iterator<Item = KtImportDirective> + '_ {
        self.import_lists(t).flat_map(move |l| l.imports(t))
    }
    /// `KtFile.getDeclarations()`.
    pub fn declarations(self, t: &SyntaxTree) -> impl Iterator<Item = KtDeclaration> + '_ {
        children_cast::<KtDeclaration>(t, self.0)
    }
    /// `KtFile.danglingModifierLists`.
    pub fn dangling_modifier_lists(self, t: &SyntaxTree) -> impl Iterator<Item = KtModifierList> + '_ {
        children(t, self.0, MODIFIER_LIST).map(KtModifierList)
    }
    pub fn script(self, t: &SyntaxTree) -> Option<KtScript> {
        child(t, self.0, SCRIPT).map(KtScript)
    }
    pub fn annotation_entries(self, t: &SyntaxTree) -> Vec<KtAnnotationEntry> {
        self.file_annotation_list(t).map(|l| l.annotation_entries(t)).unwrap_or_default()
    }
}

ast_node!(
    /// `KtScript`.
    KtScript: SCRIPT
);

impl KtScript {
    pub fn block_expression(self, t: &SyntaxTree) -> Option<KtBlockExpression> {
        child(t, self.0, BLOCK).map(KtBlockExpression)
    }
    pub fn declarations(self, t: &SyntaxTree) -> Vec<KtDeclaration> {
        self.block_expression(t).map(|b| children_cast::<KtDeclaration>(t, b.0).collect()).unwrap_or_default()
    }
}

ast_node!(
    /// `KtPackageDirective`.
    KtPackageDirective: PACKAGE_DIRECTIVE
);

impl KtPackageDirective {
    /// `getPackageNameExpression()`.
    pub fn package_name_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    /// `getPackageNames()`: the name references of the package, outermost first.
    pub fn package_names(self, t: &SyntaxTree) -> Vec<KtSimpleNameExpression> {
        let mut out = Vec::new();
        if let Some(e) = self.package_name_expression(t) {
            collect_qualified_names(t, e.0, &mut out);
        }
        out
    }
    /// `getQualifiedName()`, segments separated by `.`.
    pub fn qualified_name(self, t: &SyntaxTree) -> String {
        let names: Vec<&str> = self.package_names(t).iter().map(|n| n.referenced_name(t)).collect();
        names.join(".")
    }
    pub fn is_root(self, t: &SyntaxTree) -> bool {
        self.package_name_expression(t).is_none()
    }
}

fn collect_qualified_names(t: &SyntaxTree, n: NodeId, out: &mut Vec<KtSimpleNameExpression>) {
    match t.kind(n) {
        DOT_QUALIFIED_EXPRESSION => {
            let q = KtQualifiedExpression(n);
            if let Some(r) = q.receiver_expression(t) {
                collect_qualified_names(t, r.0, out);
            }
            if let Some(s) = q.selector_expression(t) {
                collect_qualified_names(t, s.0, out);
            }
        }
        REFERENCE_EXPRESSION => out.push(KtSimpleNameExpression(n)),
        _ => {}
    }
}

ast_node!(
    /// `KtImportList`.
    KtImportList: IMPORT_LIST
);

impl KtImportList {
    pub fn imports(self, t: &SyntaxTree) -> impl Iterator<Item = KtImportDirective> + '_ {
        children(t, self.0, IMPORT_DIRECTIVE).map(KtImportDirective)
    }
}

ast_node!(
    /// `KtImportDirective`.
    KtImportDirective: IMPORT_DIRECTIVE
);

impl KtImportDirective {
    /// `getImportedReference()`.
    pub fn imported_reference(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    /// `isAllUnder()`.
    pub fn is_all_under(self, t: &SyntaxTree) -> bool {
        has_child(t, self.0, MUL)
    }
    /// `getAlias()`.
    pub fn alias(self, t: &SyntaxTree) -> Option<KtImportAlias> {
        child(t, self.0, IMPORT_ALIAS).map(KtImportAlias)
    }
    /// `getAliasName()`.
    pub fn alias_name(self, t: &SyntaxTree) -> Option<&str> {
        self.alias(t).and_then(|a| a.name(t))
    }
    /// `getImportedFqName()`: `None` if the reference is not a chain of simple names.
    pub fn imported_fq_name_segments(self, t: &SyntaxTree) -> Option<Vec<&str>> {
        let r = self.imported_reference(t)?;
        let mut out = Vec::new();
        fq_name_segments(t, r.0, &mut out)?;
        Some(out)
    }
}

fn fq_name_segments<'t>(t: &'t SyntaxTree, n: NodeId, out: &mut Vec<&'t str>) -> Option<()> {
    match t.kind(n) {
        DOT_QUALIFIED_EXPRESSION => {
            let q = KtQualifiedExpression(n);
            fq_name_segments(t, q.receiver_expression(t)?.0, out)?;
            fq_name_segments(t, q.selector_expression(t)?.0, out)
        }
        REFERENCE_EXPRESSION => {
            out.push(KtSimpleNameExpression(n).referenced_name(t));
            Some(())
        }
        _ => None,
    }
}

ast_node!(
    /// `KtImportAlias`.
    KtImportAlias: IMPORT_ALIAS
);

impl KtImportAlias {
    pub fn name_identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        self.name_identifier(t).map(|i| unquote_identifier(t.node_text(i)))
    }
}

ast_node!(
    /// `KtFileAnnotationList`.
    KtFileAnnotationList: FILE_ANNOTATION_LIST
);

impl KtFileAnnotationList {
    pub fn annotation_entries(self, t: &SyntaxTree) -> Vec<KtAnnotationEntry> {
        annotation_entries_of(t, self.0)
    }
    pub fn annotations(self, t: &SyntaxTree) -> impl Iterator<Item = KtAnnotation> + '_ {
        children(t, self.0, ANNOTATION).map(KtAnnotation)
    }
}

// ------------------------------------------------------------------------------- modifiers

ast_node!(
    /// `KtModifierList` (`KtDeclarationModifierList`).
    KtModifierList: MODIFIER_LIST
);

impl KtModifierList {
    /// `hasModifier(token)`.
    pub fn has_modifier(self, t: &SyntaxTree, kind: SyntaxKind) -> bool {
        has_child(t, self.0, kind)
    }
    /// `getModifier(token)`.
    pub fn modifier(self, t: &SyntaxTree, kind: SyntaxKind) -> Option<NodeId> {
        child(t, self.0, kind)
    }
    /// `getAnnotationEntries()`: entries directly in the list and inside `@[...]` annotations.
    pub fn annotation_entries(self, t: &SyntaxTree) -> Vec<KtAnnotationEntry> {
        annotation_entries_of(t, self.0)
    }
    /// `getAnnotations()` (`@[...]` / `@target:[...]` groups).
    pub fn annotations(self, t: &SyntaxTree) -> impl Iterator<Item = KtAnnotation> + '_ {
        children(t, self.0, ANNOTATION).map(KtAnnotation)
    }
    /// `contextParameterLists`.
    pub fn context_parameter_lists(self, t: &SyntaxTree) -> impl Iterator<Item = KtContextParameterList> + '_ {
        children(t, self.0, CONTEXT_PARAMETER_LIST).map(KtContextParameterList)
    }
    /// `getContextParameterList()` (the first one).
    pub fn context_parameter_list(self, t: &SyntaxTree) -> Option<KtContextParameterList> {
        child(t, self.0, CONTEXT_PARAMETER_LIST).map(KtContextParameterList)
    }
    /// Modifier keyword tokens in source order.
    pub fn modifier_keywords(self, t: &SyntaxTree) -> impl Iterator<Item = NodeId> + '_ {
        t.children(self.0).filter(|c| t.kind(*c).is_modifier_keyword())
    }
}

/// Annotation entries of an annotated element: `ANNOTATION_ENTRY` children and the entries of
/// `ANNOTATION` (`@[A B]`) children, in source order.
pub(crate) fn annotation_entries_of(t: &SyntaxTree, n: NodeId) -> Vec<KtAnnotationEntry> {
    let mut out = Vec::new();
    for c in t.children(n) {
        match t.kind(c) {
            ANNOTATION_ENTRY => out.push(KtAnnotationEntry(c)),
            ANNOTATION => out.extend(children(t, c, ANNOTATION_ENTRY).map(KtAnnotationEntry)),
            _ => {}
        }
    }
    out
}

/// `KtModifierListOwner`: elements with a leading modifier list.
pub trait KtModifierListOwner: AstNode {
    /// `getModifierList()`.
    fn modifier_list(self, t: &SyntaxTree) -> Option<KtModifierList> {
        child(t, self.node(), MODIFIER_LIST).map(KtModifierList)
    }
    /// `hasModifier(token)`.
    fn has_modifier(self, t: &SyntaxTree, kind: SyntaxKind) -> bool {
        self.modifier_list(t).is_some_and(|m| m.has_modifier(t, kind))
    }
    /// `getAnnotationEntries()`.
    fn annotation_entries(self, t: &SyntaxTree) -> Vec<KtAnnotationEntry> {
        self.modifier_list(t).map(|m| m.annotation_entries(t)).unwrap_or_default()
    }
    /// `hasExpectModifier()`.
    fn has_expect_modifier(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, EXPECT_KEYWORD)
    }
    /// `hasActualModifier()`.
    fn has_actual_modifier(self, t: &SyntaxTree) -> bool {
        self.has_modifier(t, ACTUAL_KEYWORD)
    }
    /// `KtModifierListOwner.visibilityModifierType()`.
    fn visibility_modifier_type(self, t: &SyntaxTree) -> Option<SyntaxKind> {
        let m = self.modifier_list(t)?;
        [PRIVATE_KEYWORD, PUBLIC_KEYWORD, PROTECTED_KEYWORD, INTERNAL_KEYWORD]
            .into_iter()
            .find(|k| m.has_modifier(t, *k))
    }
    /// `KtDeclaration.modalityModifierType()`.
    fn modality_modifier_type(self, t: &SyntaxTree) -> Option<SyntaxKind> {
        let m = self.modifier_list(t)?;
        [FINAL_KEYWORD, SEALED_KEYWORD, ABSTRACT_KEYWORD, OPEN_KEYWORD].into_iter().find(|k| m.has_modifier(t, *k))
    }
    /// `contextParameterLists` of the modifier list.
    fn context_parameter_lists(self, t: &SyntaxTree) -> Vec<KtContextParameterList> {
        self.modifier_list(t).map(|m| m.context_parameter_lists(t).collect()).unwrap_or_default()
    }
}

// ------------------------------------------------------------------------------- annotations

ast_node!(
    /// `KtAnnotation`: `@[A B]` / `@target:[A B]`.
    KtAnnotation: ANNOTATION
);

impl KtAnnotation {
    pub fn entries(self, t: &SyntaxTree) -> impl Iterator<Item = KtAnnotationEntry> + '_ {
        children(t, self.0, ANNOTATION_ENTRY).map(KtAnnotationEntry)
    }
    pub fn use_site_target(self, t: &SyntaxTree) -> Option<KtAnnotationUseSiteTarget> {
        child(t, self.0, ANNOTATION_TARGET).map(KtAnnotationUseSiteTarget)
    }
}

ast_node!(
    /// `KtAnnotationEntry`.
    KtAnnotationEntry: ANNOTATION_ENTRY
);

impl KtAnnotationEntry {
    pub fn callee_expression(self, t: &SyntaxTree) -> Option<KtConstructorCalleeExpression> {
        child(t, self.0, CONSTRUCTOR_CALLEE).map(KtConstructorCalleeExpression)
    }
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        self.callee_expression(t)?.type_reference(t)
    }
    pub fn value_argument_list(self, t: &SyntaxTree) -> Option<KtValueArgumentList> {
        child(t, self.0, VALUE_ARGUMENT_LIST).map(KtValueArgumentList)
    }
    /// `getValueArguments()` (annotation entries have no lambda arguments).
    pub fn value_arguments(self, t: &SyntaxTree) -> Vec<KtValueArgument> {
        self.value_argument_list(t).map(|l| l.arguments(t).collect()).unwrap_or_default()
    }
    /// `getTypeArgumentList()`: type arguments of the annotation's user type.
    pub fn type_argument_list(self, t: &SyntaxTree) -> Option<KtTypeArgumentList> {
        match self.type_reference(t)?.type_element(t)? {
            KtTypeElement::User(u) => u.type_argument_list(t),
            _ => None,
        }
    }
    pub fn type_arguments(self, t: &SyntaxTree) -> Vec<KtTypeProjection> {
        self.type_argument_list(t).map(|l| l.arguments(t).collect()).unwrap_or_default()
    }
    pub fn at_symbol(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, AT)
    }
    /// `getUseSiteTarget()`: own target or the target of the enclosing `@target:[...]`.
    pub fn use_site_target(self, t: &SyntaxTree) -> Option<KtAnnotationUseSiteTarget> {
        if let Some(target) = child(t, self.0, ANNOTATION_TARGET) {
            return Some(KtAnnotationUseSiteTarget(target));
        }
        let parent = t.parent(self.0)?;
        if t.kind(parent) == ANNOTATION {
            return KtAnnotation(parent).use_site_target(t);
        }
        None
    }
    /// `getShortName()`.
    pub fn short_name(self, t: &SyntaxTree) -> Option<&str> {
        match self.type_reference(t)?.type_element(t)? {
            KtTypeElement::User(u) => u.referenced_name(t),
            _ => None,
        }
    }
}

/// `AnnotationUseSiteTarget`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum AnnotationUseSiteTarget {
    All,
    Field,
    File,
    Property,
    PropertyGetter,
    PropertySetter,
    Receiver,
    ConstructorParameter,
    SetterParameter,
    PropertyDelegateField,
}

ast_node!(
    /// `KtAnnotationUseSiteTarget`.
    KtAnnotationUseSiteTarget: ANNOTATION_TARGET
);

impl KtAnnotationUseSiteTarget {
    /// `getAnnotationUseSiteTarget()`; `None` for an unknown target token (PSI throws).
    pub fn annotation_use_site_target(self, t: &SyntaxTree) -> Option<AnnotationUseSiteTarget> {
        let first = t.child_nodes(self.0).next()?;
        Some(match t.kind(first) {
            ALL_KEYWORD => AnnotationUseSiteTarget::All,
            FIELD_KEYWORD => AnnotationUseSiteTarget::Field,
            FILE_KEYWORD => AnnotationUseSiteTarget::File,
            PROPERTY_KEYWORD => AnnotationUseSiteTarget::Property,
            GET_KEYWORD => AnnotationUseSiteTarget::PropertyGetter,
            SET_KEYWORD => AnnotationUseSiteTarget::PropertySetter,
            RECEIVER_KEYWORD => AnnotationUseSiteTarget::Receiver,
            PARAM_KEYWORD => AnnotationUseSiteTarget::ConstructorParameter,
            SETPARAM_KEYWORD => AnnotationUseSiteTarget::SetterParameter,
            DELEGATE_KEYWORD => AnnotationUseSiteTarget::PropertyDelegateField,
            _ => return None,
        })
    }
}

// ------------------------------------------------------------------------------- arguments

ast_node!(
    /// `KtValueArgumentList`.
    KtValueArgumentList: VALUE_ARGUMENT_LIST
);

impl KtValueArgumentList {
    pub fn arguments(self, t: &SyntaxTree) -> impl Iterator<Item = KtValueArgument> + '_ {
        children(t, self.0, VALUE_ARGUMENT).map(KtValueArgument)
    }
    pub fn left_parenthesis(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, LPAR)
    }
    pub fn right_parenthesis(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, RPAR)
    }
}

ast_node!(
    /// `KtValueArgument` (and its subclass `KtLambdaArgument`).
    KtValueArgument: VALUE_ARGUMENT | LAMBDA_ARGUMENT
);

impl KtValueArgument {
    /// `getArgumentExpression()`.
    pub fn argument_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
    /// `getArgumentName()`.
    pub fn argument_name(self, t: &SyntaxTree) -> Option<KtValueArgumentName> {
        child(t, self.0, VALUE_ARGUMENT_NAME).map(KtValueArgumentName)
    }
    pub fn is_named(self, t: &SyntaxTree) -> bool {
        self.argument_name(t).is_some()
    }
    /// `getSpreadElement()`.
    pub fn spread_element(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, MUL)
    }
    /// `isSpread()`.
    pub fn is_spread(self, t: &SyntaxTree) -> bool {
        self.spread_element(t).is_some()
    }
    pub fn is_lambda_argument(self, t: &SyntaxTree) -> bool {
        t.kind(self.0) == LAMBDA_ARGUMENT
    }
    /// `KtLambdaArgument.getLambdaExpression()`: the argument without labels and annotations.
    pub fn lambda_expression(self, t: &SyntaxTree) -> Option<KtLambdaExpression> {
        let e = self.argument_expression(t)?;
        KtLambdaExpression::cast(t, e.unwrap_parentheses_labels_and_annotations(t).0)
    }
}

ast_node!(
    /// `KtValueArgumentName`.
    KtValueArgumentName: VALUE_ARGUMENT_NAME
);

impl KtValueArgumentName {
    pub fn reference_expression(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        child(t, self.0, REFERENCE_EXPRESSION).map(KtSimpleNameExpression)
    }
    /// `getAsName()`.
    pub fn as_name(self, t: &SyntaxTree) -> Option<&str> {
        self.reference_expression(t).map(|r| r.referenced_name(t))
    }
}

ast_node!(
    /// `KtTypeArgumentList`.
    KtTypeArgumentList: TYPE_ARGUMENT_LIST
);

impl KtTypeArgumentList {
    pub fn arguments(self, t: &SyntaxTree) -> impl Iterator<Item = KtTypeProjection> + '_ {
        children(t, self.0, TYPE_PROJECTION).map(KtTypeProjection)
    }
}

// ------------------------------------------------------------------------------- type parameters

ast_node!(
    /// `KtTypeParameterList`.
    KtTypeParameterList: TYPE_PARAMETER_LIST
);

impl KtTypeParameterList {
    pub fn parameters(self, t: &SyntaxTree) -> impl Iterator<Item = KtTypeParameter> + '_ {
        children(t, self.0, TYPE_PARAMETER).map(KtTypeParameter)
    }
}

ast_node!(
    /// `KtTypeParameter`.
    KtTypeParameter: TYPE_PARAMETER
);
impl KtModifierListOwner for KtTypeParameter {}

/// `org.jetbrains.kotlin.types.Variance`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Variance {
    Invariant,
    In,
    Out,
}

impl KtTypeParameter {
    pub fn name_identifier(self, t: &SyntaxTree) -> Option<NodeId> {
        child(t, self.0, IDENTIFIER)
    }
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        self.name_identifier(t).map(|i| unquote_identifier(t.node_text(i)))
    }
    /// `getVariance()`.
    pub fn variance(self, t: &SyntaxTree) -> Variance {
        match self.modifier_list(t) {
            Some(m) if m.has_modifier(t, OUT_KEYWORD) => Variance::Out,
            Some(m) if m.has_modifier(t, IN_KEYWORD) => Variance::In,
            _ => Variance::Invariant,
        }
    }
    /// `getExtendsBound()`.
    pub fn extends_bound(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
}

ast_node!(
    /// `KtTypeConstraintList`.
    KtTypeConstraintList: TYPE_CONSTRAINT_LIST
);

impl KtTypeConstraintList {
    pub fn constraints(self, t: &SyntaxTree) -> impl Iterator<Item = KtTypeConstraint> + '_ {
        children(t, self.0, TYPE_CONSTRAINT).map(KtTypeConstraint)
    }
}

ast_node!(
    /// `KtTypeConstraint`.
    KtTypeConstraint: TYPE_CONSTRAINT
);

impl KtTypeConstraint {
    /// `getSubjectTypeParameterName()`.
    pub fn subject_type_parameter_name(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        child(t, self.0, REFERENCE_EXPRESSION).map(KtSimpleNameExpression)
    }
    /// `getBoundTypeReference()`.
    pub fn bound_type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    /// `getAnnotationEntries()`.
    pub fn annotation_entries(self, t: &SyntaxTree) -> Vec<KtAnnotationEntry> {
        let mut out = annotation_entries_of(t, self.0);
        if let Some(m) = child(t, self.0, MODIFIER_LIST) {
            out.extend(KtModifierList(m).annotation_entries(t));
        }
        out
    }
}

/// `KtTypeParameterListOwner`.
pub trait KtTypeParameterListOwner: AstNode {
    fn type_parameter_list(self, t: &SyntaxTree) -> Option<KtTypeParameterList> {
        child(t, self.node(), TYPE_PARAMETER_LIST).map(KtTypeParameterList)
    }
    fn type_parameters(self, t: &SyntaxTree) -> Vec<KtTypeParameter> {
        self.type_parameter_list(t).map(|l| l.parameters(t).collect()).unwrap_or_default()
    }
    fn type_constraint_list(self, t: &SyntaxTree) -> Option<KtTypeConstraintList> {
        child(t, self.node(), TYPE_CONSTRAINT_LIST).map(KtTypeConstraintList)
    }
    fn type_constraints(self, t: &SyntaxTree) -> Vec<KtTypeConstraint> {
        self.type_constraint_list(t).map(|l| l.constraints(t).collect()).unwrap_or_default()
    }
}

// ------------------------------------------------------------------------------- value parameters

ast_node!(
    /// `KtParameterList`.
    KtParameterList: VALUE_PARAMETER_LIST
);

impl KtParameterList {
    pub fn parameters(self, t: &SyntaxTree) -> impl Iterator<Item = KtParameter> + '_ {
        children(t, self.0, VALUE_PARAMETER).map(KtParameter)
    }
}

// ------------------------------------------------------------------------------- super types

ast_node!(
    /// `KtSuperTypeList`.
    KtSuperTypeList: SUPER_TYPE_LIST
);

impl KtSuperTypeList {
    pub fn entries(self, t: &SyntaxTree) -> impl Iterator<Item = KtSuperTypeListEntry> + '_ {
        children_cast::<KtSuperTypeListEntry>(t, self.0)
    }
}

ast_node!(
    /// `KtSuperTypeListEntry` (`KtSuperTypeEntry`, `KtSuperTypeCallEntry`, `KtDelegatedSuperTypeEntry`).
    KtSuperTypeListEntry: SUPER_TYPE_ENTRY | SUPER_TYPE_CALL_ENTRY | DELEGATED_SUPER_TYPE_ENTRY
);

impl KtSuperTypeListEntry {
    /// `getTypeReference()` (through the constructor callee for call entries).
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        match t.kind(self.0) {
            SUPER_TYPE_CALL_ENTRY => KtSuperTypeCallEntry(self.0).type_reference(t),
            _ => child(t, self.0, TYPE_REFERENCE).map(KtTypeReference),
        }
    }
    pub fn as_call_entry(self, t: &SyntaxTree) -> Option<KtSuperTypeCallEntry> {
        KtSuperTypeCallEntry::cast(t, self.0)
    }
    pub fn as_delegated_entry(self, t: &SyntaxTree) -> Option<KtDelegatedSuperTypeEntry> {
        KtDelegatedSuperTypeEntry::cast(t, self.0)
    }
}

ast_node!(
    /// `KtSuperTypeCallEntry`.
    KtSuperTypeCallEntry: SUPER_TYPE_CALL_ENTRY
);

impl KtSuperTypeCallEntry {
    pub fn callee_expression(self, t: &SyntaxTree) -> Option<KtConstructorCalleeExpression> {
        child(t, self.0, CONSTRUCTOR_CALLEE).map(KtConstructorCalleeExpression)
    }
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        self.callee_expression(t)?.type_reference(t)
    }
    pub fn value_argument_list(self, t: &SyntaxTree) -> Option<KtValueArgumentList> {
        child(t, self.0, VALUE_ARGUMENT_LIST).map(KtValueArgumentList)
    }
    pub fn value_arguments(self, t: &SyntaxTree) -> Vec<KtValueArgument> {
        self.value_argument_list(t).map(|l| l.arguments(t).collect()).unwrap_or_default()
    }
}

ast_node!(
    /// `KtDelegatedSuperTypeEntry`.
    KtDelegatedSuperTypeEntry: DELEGATED_SUPER_TYPE_ENTRY
);

impl KtDelegatedSuperTypeEntry {
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    /// `getDelegateExpression()`.
    pub fn delegate_expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
}

ast_node!(
    /// `KtConstructorCalleeExpression`.
    KtConstructorCalleeExpression: CONSTRUCTOR_CALLEE
);

impl KtConstructorCalleeExpression {
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    /// `getConstructorReferenceExpression()`.
    pub fn constructor_reference_expression(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        match self.type_reference(t)?.type_element(t)? {
            KtTypeElement::User(u) => u.reference_expression(t),
            _ => None,
        }
    }
}

ast_node!(
    /// `KtInitializerList` (enum entry `(args)` super call).
    KtInitializerList: INITIALIZER_LIST
);

impl KtInitializerList {
    pub fn initializers(self, t: &SyntaxTree) -> impl Iterator<Item = KtSuperTypeListEntry> + '_ {
        children_cast::<KtSuperTypeListEntry>(t, self.0)
    }
}

// ------------------------------------------------------------------------------- context parameters

ast_node!(
    /// `KtContextParameterList` (`context(...)`).
    KtContextParameterList: CONTEXT_PARAMETER_LIST
);

impl KtContextParameterList {
    /// `contextParameters`.
    pub fn context_parameters(self, t: &SyntaxTree) -> impl Iterator<Item = KtParameter> + '_ {
        children(t, self.0, VALUE_PARAMETER).map(KtParameter)
    }
    /// `contextReceivers()` (legacy `context(A, B)` receivers).
    pub fn context_receivers(self, t: &SyntaxTree) -> impl Iterator<Item = KtContextReceiver> + '_ {
        children(t, self.0, CONTEXT_RECEIVER).map(KtContextReceiver)
    }
}

ast_node!(
    /// `KtContextReceiver`.
    KtContextReceiver: CONTEXT_RECEIVER
);

impl KtContextReceiver {
    pub fn target_label(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        let q = child(t, self.0, LABEL_QUALIFIER)?;
        child(t, q, LABEL).map(KtSimpleNameExpression)
    }
    pub fn label_name(self, t: &SyntaxTree) -> Option<&str> {
        self.target_label(t).map(|l| l.referenced_name(t))
    }
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    /// `name()`.
    pub fn name(self, t: &SyntaxTree) -> Option<&str> {
        self.label_name(t).or_else(|| self.type_reference(t)?.name_for_receiver_label(t))
    }
}

// ------------------------------------------------------------------------------- contracts

ast_node!(
    /// `KtContractEffectList` (`contract [...]`).
    KtContractEffectList: CONTRACT_EFFECT_LIST
);

impl KtContractEffectList {
    pub fn contract_effects(self, t: &SyntaxTree) -> impl Iterator<Item = KtContractEffect> + '_ {
        children(t, self.0, CONTRACT_EFFECT).map(KtContractEffect)
    }
}

ast_node!(
    /// `KtContractEffect`.
    KtContractEffect: CONTRACT_EFFECT
);

impl KtContractEffect {
    pub fn expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
}

// ------------------------------------------------------------------------------- containers

ast_node!(
    /// `KtContainerNode` (`CONDITION`, `LOOP_RANGE`, `INDICES`, `LABEL_QUALIFIER`) and
    /// `KtContainerNodeForControlStructureBody` (`THEN`, `ELSE`, `BODY`).
    KtContainerNode: CONDITION | LOOP_RANGE | INDICES | LABEL_QUALIFIER | THEN | ELSE | BODY
);

impl KtContainerNode {
    pub fn expression(self, t: &SyntaxTree) -> Option<KtExpression> {
        child_cast(t, self.0)
    }
}
