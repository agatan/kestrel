//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/ConeResolutionAtoms.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Atoms are shared (`Rc`) and some of their state is assigned after creation (`subAtom`,
//! `analyzed`, revised expected types), hence `Cell`/`RefCell` fields. Postponed atoms are
//! [`PostponedAtom`]s, which implement the inference's `PostponedResolvedAtomMarker` family; the
//! `Rc<PostponedAtom>` is shared with the completer as an `inference::completer::AtomRef` so that
//! atom identity (pointer equality) is preserved, as upstream.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ktrs_sema::hir::Source;
use ktrs_sema::name::Name;
use ktrs_sema::standard::FunctionTypeKind;
use ktrs_sema::types::{TypeId, TypeVarId};

use crate::inference::model::position::{ConstraintPosition, ElementRef};
use crate::inference::postponed::{
    ConePostponedAtomKind, FunctionLikeAtomMarker, LambdaWithTypeVariableAsExpectedTypeMarker, PostponedAtomWithRevisableExpectedType,
    PostponedResolvedAtomMarker, RevisableAtomKind,
};
use crate::tower_data::ImplicitValueRef;

use super::call_info::{CallArgument, CallableReferenceLhsAsType};
use super::candidate::{Candidate, CandidateRef};
use super::{AnonymousFunctionRef, CallResolutionSession, ExprKind, ExprRef, ResolutionHost};

/// The expression of an atom (`ConeResolutionAtom.expression`).
#[derive(Clone, Debug)]
pub enum AtomExpr {
    /// An expression of the body.
    Expr(ExprRef),
    /// The implicit `this` of an implicit receiver or the access of a context parameter
    /// (`ImplicitValue.computeExpression()`), with the value's type when the atom was created.
    Implicit { value: ImplicitValueRef, ty: TypeId },
    /// `FirExpressionStub` (callable reference LHS types, stub context arguments of `invoke`).
    Stub { ty: Option<TypeId>, source: Source },
}

impl AtomExpr {
    pub fn expr(&self) -> Option<ExprRef> {
        match self {
            AtomExpr::Expr(e) => Some(*e),
            _ => None,
        }
    }
}

/// `FirNamedArgumentExpression` / `FirSpreadArgumentExpression` around an argument.
#[derive(Clone, Debug)]
pub struct ArgumentWrapper {
    pub name: Option<Name>,
    pub is_spread: bool,
    pub source: Source,
}

/// `ConeResolutionAtom`.
pub struct ConeResolutionAtom {
    pub expr: AtomExpr,
    /// The named/spread wrapper of an argument atom (`ConeResolutionAtomWithSingleChild` whose
    /// expression is a `FirWrappedArgumentExpression`).
    pub wrapper: Option<ArgumentWrapper>,
    pub kind: AtomKind,
}

pub type AtomRef = Rc<ConeResolutionAtom>;

pub enum AtomKind {
    /// `ConeSimpleLeafResolutionAtom`.
    SimpleLeaf,
    /// `ConeResolutionAtomWithSingleChild`.
    WithSingleChild { sub_atom: Option<AtomRef> },
    /// `ConeAtomWithCandidate`.
    WithCandidate { candidate: CandidateRef },
    /// `ConeResolutionAtomWithPostponedChild`.
    WithPostponedChild { sub_atom: RefCell<Option<AtomRef>>, fallback_sub_atom: Option<AtomRef> },
    /// `ConePostponedResolvedAtom` subclasses.
    Postponed(Rc<PostponedAtom>),
}

impl std::fmt::Debug for ConeResolutionAtom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let k = match &self.kind {
            AtomKind::SimpleLeaf => "Leaf",
            AtomKind::WithSingleChild { .. } => "WithSingleChild",
            AtomKind::WithCandidate { .. } => "WithCandidate",
            AtomKind::WithPostponedChild { .. } => "WithPostponedChild",
            AtomKind::Postponed(_) => "Postponed",
        };
        write!(f, "{k}({:?})", self.expr)
    }
}

impl ConeResolutionAtom {
    pub fn leaf(expr: AtomExpr) -> AtomRef {
        Rc::new(ConeResolutionAtom { expr, wrapper: None, kind: AtomKind::SimpleLeaf })
    }

    pub fn postponed(expr: AtomExpr, atom: Rc<PostponedAtom>) -> AtomRef {
        Rc::new(ConeResolutionAtom { expr, wrapper: None, kind: AtomKind::Postponed(atom) })
    }

    /// `ConeResolutionAtomWithPostponedChild.subAtom` / `setPostponedSubAtom`.
    pub fn set_postponed_sub_atom(&self, atom: AtomRef) {
        match &self.kind {
            AtomKind::WithPostponedChild { sub_atom, .. } => {
                let mut s = sub_atom.borrow_mut();
                assert!(s.is_none(), "subAtom already initialized");
                *s = Some(atom);
            }
            _ => panic!("setPostponedSubAtom on a non-postponed-child atom"),
        }
    }

    /// `useFallbackSubAtom()`.
    pub fn use_fallback_sub_atom(&self) {
        match &self.kind {
            AtomKind::WithPostponedChild { sub_atom, fallback_sub_atom } => {
                let mut s = sub_atom.borrow_mut();
                assert!(s.is_none(), "subAtom already initialized");
                *s = fallback_sub_atom.clone();
            }
            _ => panic!("useFallbackSubAtom on a non-postponed-child atom"),
        }
    }

    /// The sub atom of a single-child or postponed-child atom.
    pub fn sub_atom(&self) -> Option<AtomRef> {
        match &self.kind {
            AtomKind::WithSingleChild { sub_atom } => sub_atom.clone(),
            AtomKind::WithPostponedChild { sub_atom, .. } => sub_atom.borrow().clone(),
            _ => None,
        }
    }

    /// `makeFreshCopy()` of a postponed-child atom (other atoms are returned as is).
    pub fn make_fresh_copy(self: &Rc<Self>) -> AtomRef {
        match &self.kind {
            AtomKind::WithPostponedChild { fallback_sub_atom, .. } => Rc::new(ConeResolutionAtom {
                expr: self.expr.clone(),
                wrapper: self.wrapper.clone(),
                kind: AtomKind::WithPostponedChild { sub_atom: RefCell::new(None), fallback_sub_atom: fallback_sub_atom.clone() },
            }),
            AtomKind::WithSingleChild { sub_atom } => Rc::new(ConeResolutionAtom {
                expr: self.expr.clone(),
                wrapper: self.wrapper.clone(),
                kind: AtomKind::WithSingleChild { sub_atom: sub_atom.as_ref().map(|s| s.make_fresh_copy()) },
            }),
            _ => self.clone(),
        }
    }

    /// The type of the atom's expression (`expression.resolvedType`).
    pub fn resolved_type(&self, host: &dyn ResolutionHost) -> TypeId {
        match &self.expr {
            AtomExpr::Expr(e) => host.resolved_type(*e),
            AtomExpr::Implicit { ty, .. } => *ty,
            AtomExpr::Stub { ty, .. } => ty.unwrap_or_else(|| host.session().ctx.create_error_type("stub", None)),
        }
    }

    /// `expression.source`.
    pub fn source(&self, host: &dyn ResolutionHost) -> Source {
        if let Some(w) = &self.wrapper {
            return w.source;
        }
        match &self.expr {
            AtomExpr::Expr(e) => host.expr_source(*e),
            AtomExpr::Implicit { value, .. } => value.source,
            AtomExpr::Stub { source, .. } => *source,
        }
    }

    /// `ConeAtomWithCandidate.candidate`.
    pub fn candidate(&self) -> Option<&CandidateRef> {
        match &self.kind {
            AtomKind::WithCandidate { candidate } => Some(candidate),
            _ => None,
        }
    }

    /// The postponed atom of a `ConePostponedResolvedAtom`.
    pub fn as_postponed(&self) -> Option<&Rc<PostponedAtom>> {
        match &self.kind {
            AtomKind::Postponed(p) => Some(p),
            _ => None,
        }
    }

    /// The `ElementRef` of the atom's expression for constraint positions.
    pub fn element_ref(&self) -> ElementRef {
        match &self.expr {
            AtomExpr::Expr(e) => element_of(*e),
            _ => ElementRef(u32::MAX),
        }
    }
}

/// `ElementRef` of an expression (constraint positions refer to expressions by identity).
#[inline]
pub fn element_of(e: ExprRef) -> ElementRef {
    ElementRef(e.0)
}

/// The expression of an `ElementRef` built by [`element_of`].
#[inline]
pub fn expr_of_element(e: ElementRef) -> Option<ExprRef> {
    (e.0 != u32::MAX).then_some(ExprRef(e.0))
}

/// `ConeResolutionAtom.createRawAtom(argument)` for a call argument (the wrapper becomes a
/// `ConeResolutionAtomWithSingleChild`).
pub fn create_raw_atom(host: &dyn ResolutionHost, argument: &CallArgument) -> AtomRef {
    let inner = create_raw_atom_for_expr(host, argument.expr);
    if matches!(argument.kind, ktrs_sema::hir::ArgumentKind::Positional | ktrs_sema::hir::ArgumentKind::TrailingLambda) {
        return inner;
    }
    Rc::new(ConeResolutionAtom {
        expr: AtomExpr::Expr(argument.expr),
        wrapper: Some(ArgumentWrapper { name: argument.name(), is_spread: argument.is_spread(), source: argument.source }),
        kind: AtomKind::WithSingleChild { sub_atom: Some(inner) },
    })
}

/// Whether `atom` is the atom of a trailing lambda (`FirAnonymousFunctionExpression.isTrailingLambda`).
pub fn is_trailing_lambda_atom(host: &dyn ResolutionHost, atom: &ConeResolutionAtom) -> bool {
    if atom.wrapper.is_some() {
        return false;
    }
    let Some(e) = atom.expr.expr() else { return false };
    match host.expr_kind(e) {
        ExprKind::AnonymousFunction(f) => f.is_trailing_lambda,
        _ => false,
    }
}

/// `createRawAtom(expression)`.
pub fn create_raw_atom_for_expr(host: &dyn ResolutionHost, e: ExprRef) -> AtomRef {
    let single = |sub: Option<ExprRef>| -> AtomRef {
        Rc::new(ConeResolutionAtom {
            expr: AtomExpr::Expr(e),
            wrapper: None,
            kind: AtomKind::WithSingleChild { sub_atom: sub.map(|s| create_raw_atom_for_expr(host, s)) },
        })
    };
    let postponed_child = || -> AtomRef {
        Rc::new(ConeResolutionAtom { expr: AtomExpr::Expr(e), wrapper: None, kind: AtomKind::WithPostponedChild { sub_atom: RefCell::new(None), fallback_sub_atom: None } })
    };
    match host.expr_kind(e) {
        ExprKind::AnonymousFunction(_) => postponed_child(),
        ExprKind::CallableReference(r) => {
            if r.has_resolved_type {
                ConeResolutionAtom::leaf(AtomExpr::Expr(e))
            } else {
                postponed_child()
            }
        }
        // Context-sensitive resolution of property accesses / qualifiers (`shouldBeResolvedInContextSensitiveMode`)
        // is not supported yet: such expressions become plain atoms.
        ExprKind::CollectionLiteral => postponed_child(),
        ExprKind::SafeCall { selector } => single(selector),
        ExprKind::ErrorExpression { expression } => single(expression),
        ExprKind::QualifiedErrorAccess { selector } => single(Some(selector)),
        ExprKind::Block { last_expression } => single(last_expression),
        ExprKind::Other { candidate: Some(candidate) } | ExprKind::CheckNotNull { candidate: Some(candidate), .. } => {
            Rc::new(ConeResolutionAtom { expr: AtomExpr::Expr(e), wrapper: None, kind: AtomKind::WithCandidate { candidate } })
        }
        _ => ConeResolutionAtom::leaf(AtomExpr::Expr(e)),
    }
}

// ----------------------------------------------------------------------------- postponed atoms

/// `ConePostponedResolvedAtom` subclasses.
pub enum PostponedAtomKind {
    ResolvedLambda(ConeResolvedLambdaAtom),
    LambdaWithTypeVariableAsExpectedType(ConeLambdaWithTypeVariableAsExpectedTypeAtom),
    ResolvedCallableReference(ConeResolvedCallableReferenceAtom),
}

/// `ConePostponedResolvedAtom`.
pub struct PostponedAtom {
    pub expr: ExprRef,
    pub analyzed: Cell<bool>,
    /// `containingCallCandidate` (weak: the candidate owns its postponed atoms).
    pub containing_call_candidate: Option<Weak<Candidate>>,
    /// `ConePostponedAtomWithRevisableExpectedType.registeredTypeVariables`.
    registered_type_variables: RefCell<Vec<TypeVarId>>,
    /// `anonymousFunctionIfReturnExpression`.
    pub anonymous_function_if_return_expression: Option<ExprRef>,
    pub kind: PostponedAtomKind,
    session: &'static CallResolutionSession,
}

/// `ConeResolvedLambdaAtom`.
pub struct ConeResolvedLambdaAtom {
    pub anonymous_function: AnonymousFunctionRef,
    expected_type: Cell<Option<TypeId>>,
    pub expected_function_type_kind: Option<FunctionTypeKind>,
    pub receiver_type: Option<TypeId>,
    pub context_parameter_types: Vec<TypeId>,
    pub parameter_types: Vec<TypeId>,
    return_type: Cell<TypeId>,
    type_variable_for_lambda_return_type: Cell<Option<TypeVarId>>,
    pub coerce_first_parameter_to_extension_receiver: bool,
    pub source_for_function_expression: Option<Source>,
    /// `returnStatements` (set after analysis).
    pub return_statements: RefCell<Vec<super::atoms::AtomRef>>,
    /// The lambda's `returnTypeRef` once its body is analyzed with an expected return type from the
    /// call position (`transformAnonymousFunctionBody`: `UpdateImplicitTypeRef(expectedReturnTypeRef)`);
    /// `None` while it stays implicit (dependent analysis).
    pub analyzed_return_type_ref: Cell<Option<TypeId>>,
}

/// `ConeLambdaWithTypeVariableAsExpectedTypeAtom`.
pub struct ConeLambdaWithTypeVariableAsExpectedTypeAtom {
    pub anonymous_function: AnonymousFunctionRef,
    initial_expected_type: TypeId,
    revised_expected_type: Cell<Option<TypeId>>,
    parameter_types_from_declaration: RefCell<Option<Vec<Option<TypeId>>>>,
    /// `subAtom`.
    pub sub_atom: RefCell<Option<Rc<PostponedAtom>>>,
}

/// `ConeResolvedCallableReferenceAtom.State`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallableReferenceState {
    NotResolvedYet,
    PostponedBecauseOfAmbiguity,
    Resolved,
}

impl CallableReferenceState {
    pub fn needs_resolution(self) -> bool {
        !matches!(self, CallableReferenceState::Resolved)
    }
}

/// `ConeResolvedCallableReferenceAtom`.
pub struct ConeResolvedCallableReferenceAtom {
    initial_expected_type: Option<TypeId>,
    pub lhs_as_type: Option<CallableReferenceLhsAsType>,
    pub state: Cell<CallableReferenceState>,
    revised_expected_type: Cell<Option<TypeId>>,
    /// `resultingReference` (the resolution result of the reference).
    pub resulting_reference: RefCell<Option<super::call_resolver::NamedReference>>,
    pub resulting_type_for_callable_reference: Cell<Option<TypeId>>,
}

impl PostponedAtom {
    fn new(
        session: &'static CallResolutionSession,
        expr: ExprRef,
        containing: Option<&CandidateRef>,
        anonymous_function_if_return_expression: Option<ExprRef>,
        kind: PostponedAtomKind,
    ) -> Rc<PostponedAtom> {
        Rc::new(PostponedAtom {
            expr,
            analyzed: Cell::new(false),
            containing_call_candidate: containing.map(Rc::downgrade),
            registered_type_variables: RefCell::new(Vec::new()),
            anonymous_function_if_return_expression,
            kind,
            session,
        })
    }

    /// `ConeResolvedLambdaAtom(...)`.
    #[allow(clippy::too_many_arguments)]
    pub fn resolved_lambda(
        session: &'static CallResolutionSession,
        anonymous_function: AnonymousFunctionRef,
        expected_type: Option<TypeId>,
        expected_function_type_kind: Option<FunctionTypeKind>,
        receiver_type: Option<TypeId>,
        context_parameter_types: Vec<TypeId>,
        parameter_types: Vec<TypeId>,
        return_type: TypeId,
        type_variable_for_lambda_return_type: Option<TypeVarId>,
        coerce_first_parameter_to_extension_receiver: bool,
        containing: Option<&CandidateRef>,
        source_for_function_expression: Option<Source>,
    ) -> Rc<PostponedAtom> {
        let expr = anonymous_function.expr;
        Self::new(
            session,
            expr,
            containing,
            None,
            PostponedAtomKind::ResolvedLambda(ConeResolvedLambdaAtom {
                anonymous_function,
                expected_type: Cell::new(expected_type),
                expected_function_type_kind,
                receiver_type,
                context_parameter_types,
                parameter_types,
                return_type: Cell::new(return_type),
                type_variable_for_lambda_return_type: Cell::new(type_variable_for_lambda_return_type),
                coerce_first_parameter_to_extension_receiver,
                source_for_function_expression,
                return_statements: RefCell::new(Vec::new()),
                analyzed_return_type_ref: Cell::new(None),
            }),
        )
    }

    /// `ConeLambdaWithTypeVariableAsExpectedTypeAtom(...)`.
    pub fn lambda_with_type_variable_as_expected_type(
        session: &'static CallResolutionSession,
        anonymous_function: AnonymousFunctionRef,
        initial_expected_type: TypeId,
        containing: &CandidateRef,
        anonymous_function_if_return_expression: Option<ExprRef>,
    ) -> Rc<PostponedAtom> {
        let expr = anonymous_function.expr;
        Self::new(
            session,
            expr,
            Some(containing),
            anonymous_function_if_return_expression,
            PostponedAtomKind::LambdaWithTypeVariableAsExpectedType(ConeLambdaWithTypeVariableAsExpectedTypeAtom {
                anonymous_function,
                initial_expected_type,
                revised_expected_type: Cell::new(None),
                parameter_types_from_declaration: RefCell::new(None),
                sub_atom: RefCell::new(None),
            }),
        )
    }

    /// `ConeResolvedCallableReferenceAtom(...)`.
    pub fn resolved_callable_reference(
        session: &'static CallResolutionSession,
        expr: ExprRef,
        initial_expected_type: Option<TypeId>,
        lhs_as_type: Option<CallableReferenceLhsAsType>,
        containing: &CandidateRef,
        anonymous_function_if_return_expression: Option<ExprRef>,
    ) -> Rc<PostponedAtom> {
        Self::new(
            session,
            expr,
            Some(containing),
            anonymous_function_if_return_expression,
            PostponedAtomKind::ResolvedCallableReference(ConeResolvedCallableReferenceAtom {
                initial_expected_type,
                lhs_as_type,
                state: Cell::new(CallableReferenceState::NotResolvedYet),
                revised_expected_type: Cell::new(None),
                resulting_reference: RefCell::new(None),
                resulting_type_for_callable_reference: Cell::new(None),
            }),
        )
    }

    pub fn containing_candidate(&self) -> Option<CandidateRef> {
        self.containing_call_candidate.as_ref().and_then(|w| w.upgrade())
    }

    pub fn as_lambda(&self) -> Option<&ConeResolvedLambdaAtom> {
        match &self.kind {
            PostponedAtomKind::ResolvedLambda(l) => Some(l),
            _ => None,
        }
    }

    pub fn as_lambda_with_tv(&self) -> Option<&ConeLambdaWithTypeVariableAsExpectedTypeAtom> {
        match &self.kind {
            PostponedAtomKind::LambdaWithTypeVariableAsExpectedType(l) => Some(l),
            _ => None,
        }
    }

    pub fn as_callable_reference(&self) -> Option<&ConeResolvedCallableReferenceAtom> {
        match &self.kind {
            PostponedAtomKind::ResolvedCallableReference(c) => Some(c),
            _ => None,
        }
    }

    /// `expectedType` of the atom.
    pub fn expected_type_of(&self) -> Option<TypeId> {
        match &self.kind {
            PostponedAtomKind::ResolvedLambda(l) => l.expected_type.get(),
            PostponedAtomKind::LambdaWithTypeVariableAsExpectedType(l) => Some(l.revised_expected_type.get().unwrap_or(l.initial_expected_type)),
            PostponedAtomKind::ResolvedCallableReference(c) => {
                if c.state.get() != CallableReferenceState::PostponedBecauseOfAmbiguity {
                    c.initial_expected_type
                } else {
                    c.revised_expected_type.get().or(c.initial_expected_type)
                }
            }
        }
    }
}

impl ConeResolvedLambdaAtom {
    pub fn expected_type(&self) -> Option<TypeId> {
        self.expected_type.get()
    }
    pub fn return_type(&self) -> TypeId {
        self.return_type.get()
    }
    pub fn set_return_type(&self, t: TypeId) {
        self.return_type.set(t);
    }
    pub fn type_variable_for_lambda_return_type(&self) -> Option<TypeVarId> {
        self.type_variable_for_lambda_return_type.get()
    }

    /// `replaceExpectedType(expectedType, newReturnType)`.
    pub fn replace_expected_type(&self, expected_type: TypeId, new_return_type: TypeId) {
        self.expected_type.set(Some(expected_type));
        self.return_type.set(new_return_type);
    }

    /// `replaceTypeVariableForLambdaReturnType(...)`.
    pub fn replace_type_variable_for_lambda_return_type(&self, v: TypeVarId) {
        self.type_variable_for_lambda_return_type.set(Some(v));
    }

    /// `inputTypes`.
    pub fn input_types(&self) -> Vec<TypeId> {
        let mut v = self.parameter_types.clone();
        v.extend(self.receiver_type);
        v.extend(self.context_parameter_types.iter().copied());
        v
    }
}

impl ConeResolvedCallableReferenceAtom {
    /// `isPostponedBecauseOfAmbiguity`.
    pub fn is_postponed_because_of_ambiguity(&self) -> bool {
        self.state.get() == CallableReferenceState::PostponedBecauseOfAmbiguity
    }
}

/// `extractInputOutputTypesFromCallableReferenceExpectedType`.
pub fn extract_input_output_types_from_callable_reference_expected_type(
    session: &CallResolutionSession,
    expected_type: Option<TypeId>,
) -> Option<(Vec<TypeId>, TypeId)> {
    let t = expected_type?.lower_bound_if_flexible();
    let ctx = session.ctx;
    if !matches!(t.kind(), ktrs_sema::types::TypeKind::Class { .. }) || !ctx.is_some_function_type(t) {
        return None;
    }
    Some((super::stages::function_types::value_parameter_types_including_receiver(ctx, t), super::stages::function_types::return_type(ctx, t)))
}

impl PostponedResolvedAtomMarker for PostponedAtom {
    fn expected_type(&self) -> Option<TypeId> {
        self.expected_type_of()
    }

    fn analyzed(&self) -> bool {
        self.analyzed.get()
    }

    fn cone_kind(&self) -> ConePostponedAtomKind {
        match &self.kind {
            PostponedAtomKind::ResolvedLambda(_) => ConePostponedAtomKind::ResolvedLambda,
            PostponedAtomKind::LambdaWithTypeVariableAsExpectedType(_) => ConePostponedAtomKind::LambdaWithTypeVariableAsExpectedType,
            PostponedAtomKind::ResolvedCallableReference(_) => ConePostponedAtomKind::ResolvedCallableReference,
        }
    }

    fn as_function_like(&self) -> Option<&dyn FunctionLikeAtomMarker> {
        Some(self)
    }

    fn as_revisable(&self) -> Option<&dyn PostponedAtomWithRevisableExpectedType> {
        match &self.kind {
            PostponedAtomKind::ResolvedLambda(_) => None,
            _ => Some(self),
        }
    }
}

impl FunctionLikeAtomMarker for PostponedAtom {
    fn input_types(&self) -> Vec<TypeId> {
        match &self.kind {
            PostponedAtomKind::ResolvedLambda(l) => l.input_types(),
            PostponedAtomKind::LambdaWithTypeVariableAsExpectedType(l) => vec![l.initial_expected_type],
            PostponedAtomKind::ResolvedCallableReference(c) => {
                if c.state.get() == CallableReferenceState::NotResolvedYet {
                    return Vec::new();
                }
                let expected = self.expected_type_of();
                match extract_input_output_types_from_callable_reference_expected_type(self.session, expected) {
                    Some((inputs, _)) => inputs,
                    None => expected.into_iter().collect(),
                }
            }
        }
    }

    fn output_type(&self) -> Option<TypeId> {
        match &self.kind {
            PostponedAtomKind::ResolvedLambda(l) => Some(l.return_type.get()),
            PostponedAtomKind::LambdaWithTypeVariableAsExpectedType(_) => None,
            PostponedAtomKind::ResolvedCallableReference(c) => {
                if c.state.get() == CallableReferenceState::NotResolvedYet {
                    return None;
                }
                extract_input_output_types_from_callable_reference_expected_type(self.session, self.expected_type_of()).map(|(_, o)| o)
            }
        }
    }
}

impl PostponedAtomWithRevisableExpectedType for PostponedAtom {
    fn revised_expected_type(&self) -> Option<TypeId> {
        match &self.kind {
            PostponedAtomKind::ResolvedLambda(_) => None,
            PostponedAtomKind::LambdaWithTypeVariableAsExpectedType(l) => l.revised_expected_type.get(),
            PostponedAtomKind::ResolvedCallableReference(c) => {
                if c.is_postponed_because_of_ambiguity() {
                    c.revised_expected_type.get()
                } else {
                    self.expected_type_of()
                }
            }
        }
    }

    fn revise_expected_type(&self, expected_type: TypeId) {
        match &self.kind {
            PostponedAtomKind::ResolvedLambda(_) => panic!("ConeResolvedLambdaAtom is not revisable"),
            PostponedAtomKind::LambdaWithTypeVariableAsExpectedType(l) => l.revised_expected_type.set(Some(expected_type)),
            PostponedAtomKind::ResolvedCallableReference(c) => c.revised_expected_type.set(Some(expected_type)),
        }
    }

    fn registered_type_variables(&self) -> Vec<TypeVarId> {
        self.registered_type_variables.borrow().clone()
    }

    fn add_registered_type_variables(&self, type_variables: &[TypeVarId]) {
        self.registered_type_variables.borrow_mut().extend_from_slice(type_variables);
    }

    fn revisable_kind(&self) -> RevisableAtomKind<'_> {
        match &self.kind {
            PostponedAtomKind::LambdaWithTypeVariableAsExpectedType(_) => RevisableAtomKind::Lambda(self),
            PostponedAtomKind::ResolvedCallableReference(c) => RevisableAtomKind::CallableReference { needs_resolution: c.state.get().needs_resolution() },
            PostponedAtomKind::ResolvedLambda(_) => panic!("ConeResolvedLambdaAtom is not revisable"),
        }
    }

    fn create_argument_constraint_position(&self) -> ConstraintPosition {
        match self.anonymous_function_if_return_expression {
            Some(f) => ConstraintPosition::LambdaArgument {
                anonymous_function: element_of(f),
                return_expression: Some(element_of(self.expr)),
                with_coercion_to_unit: false,
            },
            None => ConstraintPosition::RegularArgument { argument: element_of(self.expr) },
        }
    }

    fn is_function_expression(&self) -> bool {
        self.anonymous_function().is_some_and(|f| !f.is_lambda)
    }

    fn is_function_expression_with_receiver(&self) -> bool {
        self.anonymous_function().is_some_and(|f| !f.is_lambda && f.receiver_type.is_some())
    }

    fn context_parameter_count_of_function_expression(&self) -> usize {
        self.anonymous_function().filter(|f| !f.is_lambda).map_or(0, |f| f.context_parameter_types.len())
    }

    fn is_lambda(&self) -> bool {
        self.anonymous_function().is_some_and(|f| f.is_lambda)
    }

    fn is_suspend(&self) -> bool {
        self.anonymous_function().is_some_and(|f| f.is_suspend)
    }
}

impl PostponedAtom {
    fn anonymous_function(&self) -> Option<&AnonymousFunctionRef> {
        match &self.kind {
            PostponedAtomKind::ResolvedLambda(l) => Some(&l.anonymous_function),
            PostponedAtomKind::LambdaWithTypeVariableAsExpectedType(l) => Some(&l.anonymous_function),
            PostponedAtomKind::ResolvedCallableReference(_) => None,
        }
    }
}

impl LambdaWithTypeVariableAsExpectedTypeMarker for PostponedAtom {
    fn parameter_types_from_declaration(&self) -> Option<Vec<Option<TypeId>>> {
        self.as_lambda_with_tv().expect("lambda with type variable").parameter_types_from_declaration.borrow().clone()
    }

    fn update_parameter_types_from_declaration(&self, types: Option<Vec<Option<TypeId>>>) {
        *self.as_lambda_with_tv().expect("lambda with type variable").parameter_types_from_declaration.borrow_mut() = types;
    }

    fn extract_lambda_parameter_types_from_declaration(&self) -> Option<Vec<Option<TypeId>>> {
        let f = &self.as_lambda_with_tv().expect("lambda with type variable").anonymous_function;
        if f.is_lambda {
            if f.value_parameter_types.is_empty() {
                None
            } else {
                Some(f.value_parameter_types.clone())
            }
        } else {
            let mut v: Vec<Option<TypeId>> = f.context_parameter_types.iter().map(|t| Some(*t)).collect();
            if let Some(r) = f.receiver_type {
                v.push(Some(r));
            }
            v.extend(f.value_parameter_types.iter().copied());
            Some(v)
        }
    }
}

/// `ConeResolutionAtom.processPostponedAtoms` helpers: the postponed atoms reachable through
/// sub atoms (not through nested candidates).
pub fn unwrap_postponed(atom: &AtomRef) -> Option<Rc<PostponedAtom>> {
    match &atom.kind {
        AtomKind::Postponed(p) => Some(p.clone()),
        AtomKind::WithPostponedChild { sub_atom, .. } => sub_atom.borrow().as_ref().and_then(unwrap_postponed),
        AtomKind::WithSingleChild { sub_atom } => sub_atom.as_ref().and_then(unwrap_postponed),
        _ => None,
    }
}
