//! Type syntax: KtTypeReference, KtTypeElement and its subclasses, KtTypeProjection.
//!
//! Port of the corresponding classes of compiler/psi/psi-api from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use super::*;
use crate::kind::SyntaxKind::*;

ast_node!(
    /// `KtTypeReference`.
    KtTypeReference: TYPE_REFERENCE
);
impl KtModifierListOwner for KtTypeReference {}

impl KtTypeReference {
    /// `getTypeElement()`.
    pub fn type_element(self, t: &SyntaxTree) -> Option<KtTypeElement> {
        t.children(self.0).find_map(|c| KtTypeElement::cast(t, c))
    }
    /// All `MODIFIER_LIST` children (`allModifierLists`); PSI's `getModifierList()` only returns
    /// the first.
    pub fn all_modifier_lists(self, t: &SyntaxTree) -> impl Iterator<Item = KtModifierList> + '_ {
        children(t, self.0, MODIFIER_LIST).map(KtModifierList)
    }
    /// `isPlaceholder`: `_` in explicit type arguments.
    pub fn is_placeholder(self, t: &SyntaxTree) -> bool {
        match self.type_element(t) {
            Some(KtTypeElement::User(u)) => u
                .reference_expression(t)
                .and_then(|r| r.identifier(t))
                .is_some_and(|i| t.node_text(i) == "_"),
            _ => false,
        }
    }
    /// `nameForReceiverLabel()`.
    pub fn name_for_receiver_label(self, t: &SyntaxTree) -> Option<&str> {
        match self.type_element(t)? {
            KtTypeElement::User(u) => u.referenced_name(t),
            _ => None,
        }
    }
}

/// `KtTypeElement`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KtTypeElement {
    User(KtUserType),
    Nullable(KtNullableType),
    Function(KtFunctionType),
    Dynamic(KtDynamicType),
    Intersection(KtIntersectionType),
    Union(KtUnionType),
}

impl KtTypeElement {
    pub fn cast(t: &SyntaxTree, n: NodeId) -> Option<KtTypeElement> {
        Some(match t.kind(n) {
            USER_TYPE => KtTypeElement::User(KtUserType(n)),
            NULLABLE_TYPE => KtTypeElement::Nullable(KtNullableType(n)),
            FUNCTION_TYPE => KtTypeElement::Function(KtFunctionType(n)),
            DYNAMIC_TYPE => KtTypeElement::Dynamic(KtDynamicType(n)),
            INTERSECTION_TYPE => KtTypeElement::Intersection(KtIntersectionType(n)),
            UNION_TYPE => KtTypeElement::Union(KtUnionType(n)),
            _ => return None,
        })
    }
    pub fn node(self) -> NodeId {
        match self {
            KtTypeElement::User(x) => x.0,
            KtTypeElement::Nullable(x) => x.0,
            KtTypeElement::Function(x) => x.0,
            KtTypeElement::Dynamic(x) => x.0,
            KtTypeElement::Intersection(x) => x.0,
            KtTypeElement::Union(x) => x.0,
        }
    }
    /// `getTypeArgumentsAsTypes()`.
    pub fn type_arguments_as_types(self, t: &SyntaxTree) -> Vec<KtTypeReference> {
        match self {
            KtTypeElement::User(u) => u.type_arguments(t).into_iter().filter_map(|p| p.type_reference(t)).collect(),
            KtTypeElement::Nullable(n) => n.inner_type(t).map(|i| i.type_arguments_as_types(t)).unwrap_or_default(),
            KtTypeElement::Function(f) => {
                let mut out = Vec::new();
                out.extend(f.receiver_type_reference(t));
                out.extend(f.parameters(t).filter_map(|p| p.type_reference(t)));
                out.extend(f.return_type_reference(t));
                out
            }
            _ => Vec::new(),
        }
    }
}

ast_node!(
    /// `KtUserType`: `a.b.C<T>`.
    KtUserType: USER_TYPE
);

impl KtUserType {
    /// `getQualifier()`.
    pub fn qualifier(self, t: &SyntaxTree) -> Option<KtUserType> {
        child(t, self.0, USER_TYPE).map(KtUserType)
    }
    /// `getReferenceExpression()`.
    pub fn reference_expression(self, t: &SyntaxTree) -> Option<KtSimpleNameExpression> {
        child(t, self.0, REFERENCE_EXPRESSION).map(KtSimpleNameExpression)
    }
    /// `getReferencedName()`.
    pub fn referenced_name(self, t: &SyntaxTree) -> Option<&str> {
        self.reference_expression(t).map(|r| r.referenced_name(t))
    }
    pub fn type_argument_list(self, t: &SyntaxTree) -> Option<KtTypeArgumentList> {
        child(t, self.0, TYPE_ARGUMENT_LIST).map(KtTypeArgumentList)
    }
    pub fn type_arguments(self, t: &SyntaxTree) -> Vec<KtTypeProjection> {
        self.type_argument_list(t).map(|l| l.arguments(t).collect()).unwrap_or_default()
    }
}

ast_node!(
    /// `KtNullableType`: `T?`.
    KtNullableType: NULLABLE_TYPE
);

impl KtNullableType {
    /// `getInnerType()`.
    pub fn inner_type(self, t: &SyntaxTree) -> Option<KtTypeElement> {
        t.children(self.0).find_map(|c| KtTypeElement::cast(t, c))
    }
    pub fn all_modifier_lists(self, t: &SyntaxTree) -> impl Iterator<Item = KtModifierList> + '_ {
        children(t, self.0, MODIFIER_LIST).map(KtModifierList)
    }
}

ast_node!(
    /// `KtFunctionType`: `context(C) R.(P) -> T`.
    KtFunctionType: FUNCTION_TYPE
);

impl KtFunctionType {
    pub fn parameter_list(self, t: &SyntaxTree) -> Option<KtParameterList> {
        child(t, self.0, VALUE_PARAMETER_LIST).map(KtParameterList)
    }
    pub fn parameters(self, t: &SyntaxTree) -> impl Iterator<Item = KtParameter> + '_ {
        self.parameter_list(t).into_iter().flat_map(move |l| l.parameters(t))
    }
    /// `getReceiver()`.
    pub fn receiver(self, t: &SyntaxTree) -> Option<KtFunctionTypeReceiver> {
        child(t, self.0, FUNCTION_TYPE_RECEIVER).map(KtFunctionTypeReceiver)
    }
    /// `getReceiverTypeReference()`.
    pub fn receiver_type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        self.receiver(t)?.type_reference(t)
    }
    /// `getReturnTypeReference()`.
    pub fn return_type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
    /// `getContextParameterList()`.
    pub fn context_parameter_list(self, t: &SyntaxTree) -> Option<KtContextParameterList> {
        child(t, self.0, CONTEXT_PARAMETER_LIST).map(KtContextParameterList)
    }
}

ast_node!(
    /// `KtFunctionTypeReceiver`.
    KtFunctionTypeReceiver: FUNCTION_TYPE_RECEIVER
);

impl KtFunctionTypeReceiver {
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
}

ast_node!(
    /// `KtDynamicType`.
    KtDynamicType: DYNAMIC_TYPE
);

ast_node!(
    /// `KtIntersectionType`: `T & Any`.
    KtIntersectionType: INTERSECTION_TYPE
);

impl KtIntersectionType {
    /// `getLeftTypeRef()`.
    pub fn left_type_ref(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        children(t, self.0, TYPE_REFERENCE).next().map(KtTypeReference)
    }
    /// `getRightTypeRef()`.
    pub fn right_type_ref(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        children(t, self.0, TYPE_REFERENCE).nth(1).map(KtTypeReference)
    }
}

ast_node!(
    /// `KtUnionType`: `A | B` (rich errors).
    KtUnionType: UNION_TYPE
);

impl KtUnionType {
    pub fn types(self, t: &SyntaxTree) -> impl Iterator<Item = KtTypeReference> + '_ {
        children(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
}

/// `KtProjectionKind`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KtProjectionKind {
    In,
    Out,
    Star,
    None,
}

ast_node!(
    /// `KtTypeProjection`.
    KtTypeProjection: TYPE_PROJECTION
);
impl KtModifierListOwner for KtTypeProjection {}

impl KtTypeProjection {
    /// `getProjectionKind()`.
    pub fn projection_kind(self, t: &SyntaxTree) -> KtProjectionKind {
        if has_child(t, self.0, MUL) {
            return KtProjectionKind::Star;
        }
        match self.modifier_list(t) {
            Some(m) if m.has_modifier(t, IN_KEYWORD) => KtProjectionKind::In,
            Some(m) if m.has_modifier(t, OUT_KEYWORD) => KtProjectionKind::Out,
            _ => KtProjectionKind::None,
        }
    }
    pub fn type_reference(self, t: &SyntaxTree) -> Option<KtTypeReference> {
        child(t, self.0, TYPE_REFERENCE).map(KtTypeReference)
    }
}
