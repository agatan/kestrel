//! The boundary between the body transformers and call resolution (`FirCallResolver`,
//! `FirCallCompleter`, `FirSyntheticCallGenerator`), and data flow analysis
//! (`transformExpressionUsingSmartcastInfo`).
//!
//! Every function corresponds to one upstream entry point called by the transformers. While
//! call resolution (`calls`) is not wired, calls are left unresolved: their callee becomes a
//! `ConeError` reference with a `ConeUnsupported` diagnostic (never reported) and their type
//! an error type, so that no diagnostics are produced from missing call resolution. Simple
//! names that denote local variables and parameters are resolved through the local scopes
//! (the first tower level of an unqualified property access), and synthetic calls of `when`,
//! `try`, elvis and `!!` get the common supertype of their branches.

use ktrs_sema::hir::{ExprId, ExprKind, Reference, ResolvedReferenceKind, ResolvedSymbol, Source, Stmt};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol};
use ktrs_sema::types::{ErrorKind, TypeId};
use ktrs_sema::typesystem::common_supertype::common_super_type;
use ktrs_sema::typesystem::type_utils as tu;

use super::mode::ResolutionMode;
use crate::tower_data::ImplicitValueRef;

use super::cone::ConeDiagnostic;
use super::transformer::BodyResolver;

impl BodyResolver {
    fn mark_unresolved_call(&mut self, id: ExprId) -> ExprId {
        let (name, source) = match self.callee_of(id) {
            Some(Reference::Named { name, source }) => (*name, *source),
            _ => return id,
        };
        let d = self.cone(ConeDiagnostic::Unsupported { reason: "call resolution is not available".into() });
        self.set_callee(id, Reference::ConeError { name, diagnostic: d, source });
        let t = TypeId::error(ErrorKind::Other("unresolved call".into()));
        self.set_ty(id, t);
        id
    }

    /// `FirCallResolver.resolveVariableAccessAndSelectCandidate`.
    pub fn resolve_variable_access_and_select_candidate(&mut self, id: ExprId, _is_used_as_receiver: bool, _is_used_as_get_class_receiver: bool, _mode: &ResolutionMode) -> ExprId {
        let (name, source, has_receiver) = match self.kind(id) {
            ExprKind::QualifiedAccess { callee: Reference::Named { name, source }, explicit_receiver, .. } => (*name, *source, explicit_receiver.is_some()),
            _ => return id,
        };
        if !has_receiver {
            let mut found = None;
            for scope in self.context.tower_data_context().local_scopes().iter().rev() {
                scope.process_properties_by_name(name, &mut |s| {
                    if found.is_none() {
                        found = Some(s);
                    }
                });
                if found.is_some() {
                    break;
                }
            }
            if let Some(sym) = found {
                self.set_callee(id, Reference::ResolvedNamed { name, symbol: ResolvedSymbol::Callable(sym), kind: ResolvedReferenceKind::Plain, source });
                self.store_type_from_callee(id, false);
                return id;
            }
        }
        if let Some(r) = self.explicit_receiver_of(id) {
            let _ = r;
        }
        self.mark_unresolved_call(id)
    }

    /// `FirCallResolver.resolveCallAndSelectCandidate`.
    pub fn resolve_call_and_select_candidate(&mut self, id: ExprId, _mode: &ResolutionMode) -> ExprId {
        self.mark_unresolved_call(id)
    }

    /// `FirCallCompleter.completeCall`.
    pub fn complete_call(&mut self, id: ExprId, _mode: &ResolutionMode, _skip_even_partial_completion: bool) -> ExprId {
        id
    }

    /// `calleeReference is FirNamedReferenceWithCandidate`.
    pub fn has_candidate(&self, id: ExprId) -> bool {
        matches!(self.callee_of(id), Some(Reference::WithCandidate { .. }))
    }

    /// `candidate()?.symbol` of a not yet completed access.
    pub fn candidate_symbol(&self, _id: ExprId) -> Option<CallableSymbol> {
        None
    }

    /// `(calleeReference as? FirNamedReferenceWithCandidate)?.isError == false`; `None` when
    /// there is no candidate.
    pub fn candidate_is_successful(&self, _id: ExprId) -> Option<bool> {
        None
    }

    /// `diagnostic is ConeUnresolvedNameError` of an error reference with candidate.
    pub fn candidate_is_unresolved_name(&self, _id: ExprId) -> bool {
        true
    }

    /// `operatorReturnTypeMatches` of `transformAugmentedAssignment`.
    pub fn candidate_return_type_is_subtype_of(&self, _id: ExprId, _t: TypeId) -> bool {
        false
    }

    /// `ConeOperatorAmbiguityError` on an augmented assignment.
    pub fn report_operator_ambiguity(&mut self, _call: ExprId, _source: Source, _other: ExprId) {}

    /// `FirCallResolver.resolveDelegatingConstructorCall` + completion.
    pub fn resolve_delegated_constructor_call(&mut self, id: ExprId) -> ExprId {
        let ExprKind::DelegatedConstructorCall { arguments, .. } = self.kind(id).clone() else { unreachable!() };
        let mut out = Vec::with_capacity(arguments.len());
        for a in arguments {
            let e = self.transform_expr(a.expr, ResolutionMode::CONTEXT_DEPENDENT);
            out.push(ktrs_sema::hir::Argument { expr: e, ..a });
        }
        self.set_raw_arguments(id, out);
        let unit = self.builtin_types().unit;
        self.set_ty(id, unit);
        id
    }

    /// `FirCallResolver.resolveAnnotationCall` + completion + argument mapping.
    pub fn resolve_and_complete_annotation_call(&mut self, id: ExprId, _ty: TypeId) -> ExprId {
        let ExprKind::AnnotationCall { arguments, arguments_body, .. } = self.kind(id).clone() else { unreachable!() };
        // Annotation arguments live in their own body arena when the annotation belongs to a
        // non-local declaration; they are resolved with that body.
        if Some(arguments_body) == self.body_id {
            let mut out = Vec::with_capacity(arguments.len());
            for a in arguments {
                let e = self.transform_expr(a.expr, ResolutionMode::CONTEXT_DEPENDENT);
                out.push(ktrs_sema::hir::Argument { expr: e, ..a });
            }
            self.set_raw_arguments(id, out);
        }
        id
    }

    /// `FirSyntheticCallGenerator.resolveCallableReferenceWithSyntheticOuterCall`.
    pub fn resolve_callable_reference_with_synthetic_outer_call(&mut self, id: ExprId, _expected: Option<TypeId>) -> ExprId {
        let (name, source) = match self.callee_of(id) {
            Some(Reference::Named { name, source }) => (*name, *source),
            _ => return id,
        };
        let d = self.cone(ConeDiagnostic::Unsupported { reason: "callable reference resolution is not available".into() });
        self.set_callee(id, Reference::ConeError { name, diagnostic: d, source });
        let t = TypeId::error(ErrorKind::Other("unresolved callable reference".into()));
        self.set_ty(id, t);
        id
    }

    /// `findTypesForSuperCandidates` (a single candidate super type).
    pub fn find_type_for_super_candidates(&mut self, _super_types: &[TypeId], _containing_call: ExprId) -> TypeId {
        TypeId::error(ErrorKind::Other("Unresolved super method".into()))
    }

    /// `ImplicitValue.computeExpression()`: an implicit `this` receiver expression.
    pub fn implicit_receiver_expression_of(&mut self, v: &ImplicitValueRef) -> ExprId {
        let bound = Some(super::expressions::this_owner(v.bound_symbol));
        let callee = Reference::BoundThis { label: None, bound, context_receiver_number: None, is_implicit: true, diagnostic: None, source: v.source };
        self.alloc(Source::NONE, ExprKind::QualifiedAccess { callee, explicit_receiver: None, type_arguments: Vec::new(), resolved: None }, Some(v.ty()))
    }

    /// `components.transformExpressionUsingSmartcastInfo` (data flow analysis).
    pub fn transform_expression_using_smartcast_info(&mut self, id: ExprId) -> ExprId {
        id
    }

    // ------------------------------------------------------------------ synthetic calls

    /// The type of a synthetic call over `branches` (`when`, `try`, elvis): the common supertype
    /// of the branch types that are not `Nothing`.
    fn synthetic_call_type(&self, branch_types: &[TypeId], mode: &ResolutionMode) -> TypeId {
        let proper: Vec<TypeId> = branch_types.iter().copied().filter(|t| !t.is_error()).collect();
        if proper.len() != branch_types.len() {
            return TypeId::error(ErrorKind::Other("synthetic call with error branch".into()));
        }
        if let Some(e) = mode.expected_type() {
            if self.is_unit_or_flexible_unit(e) {
                return e;
            }
        }
        if proper.is_empty() {
            return self.builtin_types().nothing;
        }
        common_super_type(self.ctx, &proper)
    }

    /// `generateCalleeForWhenExpression` + completion.
    pub fn complete_synthetic_when_call(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::When { branches, .. } = self.kind(id).clone() else { unreachable!() };
        let types: Vec<TypeId> = branches.iter().map(|b| self.resolved_type(b.result)).collect();
        let t = self.synthetic_call_type(&types, mode);
        self.set_ty(id, t);
    }

    /// `generateCalleeForTryExpression` + completion.
    pub fn complete_synthetic_try_call(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::Try { block, catches, .. } = self.kind(id).clone() else { unreachable!() };
        let mut types = vec![self.resolved_type(block)];
        for c in &catches {
            types.push(self.resolved_type(c.block));
        }
        let t = self.synthetic_call_type(&types, mode);
        self.set_ty(id, t);
    }

    /// `generateCalleeForElvisExpression` + completion.
    pub fn complete_synthetic_elvis_call(&mut self, id: ExprId, mode: &ResolutionMode) {
        let ExprKind::Elvis { lhs, rhs } = self.kind(id).clone() else { unreachable!() };
        let lhs_type = self.resolved_type(lhs);
        let lhs_not_null = self.ctx.make_definitely_not_null_or_not_null(lhs_type, false);
        let t = self.synthetic_call_type(&[lhs_not_null, self.resolved_type(rhs)], mode);
        self.set_ty(id, t);
    }

    /// `generateCalleeForCheckNotNullCall` + completion.
    pub fn complete_synthetic_check_not_null_call(&mut self, id: ExprId, _mode: &ResolutionMode) {
        let ExprKind::CheckNotNull { argument } = self.kind(id).clone() else { unreachable!() };
        let t = self.resolved_type(argument);
        let t = if t.is_error() { t } else { self.ctx.make_definitely_not_null_or_not_null(t, false) };
        self.set_ty(id, t);
    }

    /// `generateCalleeForEqualityOperatorCall` + completion.
    pub fn complete_synthetic_equality_call(&mut self, _id: ExprId, _mode: &ResolutionMode) {}

    /// The last statement of a block as an expression (`FirBlock.lastExpression`).
    pub fn last_expression(&self, block: ExprId) -> Option<ExprId> {
        match self.kind(block) {
            ExprKind::Block { statements } => match statements.last() {
                Some(Stmt::Expr(e)) => Some(*e),
                _ => None,
            },
            _ => None,
        }
    }

    #[allow(unused)]
    fn class_of(&self, t: TypeId) -> Option<ClassSymbol> {
        tu::class_id(t).and_then(|c| self.r.class_like(self.session, c))
    }
}
