//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/body/resolve/
//! FirControlFlowStatementsResolveTransformer.kt and `replaceReturnTypeIfNotExhaustive` of
//! BodyResolveUtils.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{Catch, DeclRef, ExprId, ExprKind, ReturnTarget, Stmt, WhenBranch};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::types::{Args, TypeId};
use ktrs_sema::typesystem::LanguageFeature;

use super::mode::ResolutionMode;

use super::transformer::BodyResolver;
use super::LocalSymbol;

impl BodyResolver {
    fn boolean_mode(&self) -> ResolutionMode {
        ResolutionMode::with_expected_type(self.builtin_types().boolean)
    }

    /// `transformWhileLoop`.
    pub fn transform_while_loop(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        let ExprKind::While { condition, block, .. } = self.kind(id).clone() else { unreachable!() };
        let c = self.transform_expr(condition, self.boolean_mode());
        let b = self.transform_expr(block, ResolutionMode::ContextIndependent);
        if let ExprKind::While { condition, block, .. } = &mut self.e_mut(id).kind {
            *condition = c;
            *block = b;
        }
        self.transform_annotations_of(id);
        id
    }

    /// `transformDoWhileLoop`: the block and the condition share a scope.
    pub fn transform_do_while_loop(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        let ExprKind::DoWhile { condition, block, .. } = self.kind(id).clone() else { unreachable!() };
        self.for_block(|this| {
            this.transform_block_in_current_scope(block, ResolutionMode::ContextIndependent);
            let c = this.transform_expr(condition, this.boolean_mode());
            if let ExprKind::DoWhile { condition, .. } = &mut this.e_mut(id).kind {
                *condition = c;
            }
        });
        self.transform_annotations_of(id);
        id
    }

    /// `transformWhenExpression`.
    pub fn transform_when_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        if self.has_resolved_type(id) {
            return id;
        }
        self.transform_annotations_of(id);
        let ExprKind::When { subject_variable, branches, used_as_expression, .. } = self.kind(id).clone() else { unreachable!() };
        let run = |this: &mut Self| {
            if let Some(v) = subject_variable {
                this.transform_local_declaration(v, ResolutionMode::ContextIndependent);
            }
            let mut completion_needed = false;
            if branches.is_empty() {
                let t = this.builtin_types().unit;
                this.set_ty(id, t);
            } else if this.is_one_branch(&branches) && mode.force_full_completion() && !matches!(mode, ResolutionMode::WithExpected(_)) {
                let out = this.transform_when_branches(&branches, ResolutionMode::ContextIndependent);
                let t = this.resolved_type(out[0].result);
                this.set_branches(id, out);
                this.set_ty(id, t);
            } else {
                let branch_mode = match &mode {
                    ResolutionMode::WithExpected(w) if !w.from_cast => {
                        let mut w = w.clone();
                        w.force_full_completion = false;
                        w.hint_for_context_sensitive_resolution = None;
                        ResolutionMode::WithExpected(w)
                    }
                    _ => ResolutionMode::CONTEXT_DEPENDENT,
                };
                let out = this.transform_when_branches(&branches, branch_mode);
                this.set_branches(id, out);
                completion_needed = true;
            }
            let status = this.compute_exhaustiveness_status(id);
            let is_properly_exhaustive = status.is_exhaustive();
            if let ExprKind::When { exhaustiveness, .. } = &mut this.e_mut(id).kind {
                *exhaustiveness = Some(Box::new(status));
            }
            if completion_needed {
                let completion_mode = if is_properly_exhaustive { mode.clone() } else { ResolutionMode::ContextIndependent };
                this.complete_synthetic_when_call(id, &completion_mode);
            }
            // `replaceReturnTypeIfNotExhaustive`
            if !is_properly_exhaustive && !used_as_expression {
                let t = this.builtin_types().unit;
                this.set_ty(id, t);
            }
        };
        if subject_variable.is_some() {
            self.for_block(run);
        } else {
            run(self);
        }
        id
    }

    fn set_branches(&mut self, id: ExprId, out: Vec<WhenBranch>) {
        if let ExprKind::When { branches, .. } = &mut self.e_mut(id).kind {
            *branches = out;
        }
    }

    /// `isOneBranch`.
    fn is_one_branch(&self, branches: &[WhenBranch]) -> bool {
        if branches.len() == 1 {
            return true;
        }
        if branches.len() > 2 {
            return false;
        }
        let last = &branches[1];
        let empty_block = matches!(self.kind(last.result), ExprKind::Block { statements } if statements.is_empty());
        !last.source.node.is_none() && matches!(self.kind(last.condition), ExprKind::ElseIfTrue) && empty_block
    }

    /// `transformWhenBranch` for each branch.
    fn transform_when_branches(&mut self, branches: &[WhenBranch], mode: ResolutionMode) -> Vec<WhenBranch> {
        let mut out = Vec::with_capacity(branches.len());
        for b in branches {
            let condition = self.transform_expr(b.condition, self.boolean_mode());
            let result = self.transform_expr(b.result, mode.clone());
            out.push(WhenBranch { condition, result, ..b.clone() });
        }
        out
    }

    /// `transformWhenSubjectExpression`.
    pub fn transform_when_subject_expression(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        let ExprKind::WhenSubject { variable } = self.kind(id).clone() else { unreachable!() };
        let t = match variable.and_then(|v| self.local_symbol(v)) {
            Some(LocalSymbol::Callable(c)) => self.return_type_of(c),
            _ => ktrs_sema::types::TypeId::error(ktrs_sema::types::ErrorKind::Other("no when subject".into())),
        };
        self.set_ty(id, t);
        self.transform_expression_using_smartcast_info(id)
    }

    /// `transformTryExpression`.
    pub fn transform_try_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        if self.has_resolved_type(id) {
            return id;
        }
        self.transform_annotations_of(id);
        let ExprKind::Try { block, catches, finally } = self.kind(id).clone() else { unreachable!() };
        let b = self.transform_expr(block, ResolutionMode::CONTEXT_DEPENDENT);
        let mut out = Vec::with_capacity(catches.len());
        for c in catches {
            out.push(self.transform_catch(c));
        }
        if let ExprKind::Try { block, catches, .. } = &mut self.e_mut(id).kind {
            *block = b;
            *catches = out;
        }
        self.complete_synthetic_try_call(id, &mode);
        if let Some(f) = finally {
            let f2 = self.transform_expr(f, ResolutionMode::ContextIndependent);
            if let ExprKind::Try { finally, .. } = &mut self.e_mut(id).kind {
                *finally = Some(f2);
            }
        }
        id
    }

    /// `transformCatch`.
    fn transform_catch(&mut self, c: Catch) -> Catch {
        self.for_block(|this| {
            this.transform_local_declaration(c.parameter, ResolutionMode::ContextIndependent);
            let block = this.transform_expr(c.block, ResolutionMode::CONTEXT_DEPENDENT);
            Catch { block, ..c }
        })
    }

    /// `transformJump` for `break`/`continue`: type `Nothing`.
    pub fn transform_loop_jump(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let t = self.builtin_types().nothing;
        self.set_ty(id, t);
        id
    }

    /// `transformReturnExpression`.
    pub fn transform_return_expression(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        let ExprKind::Return { target, result } = self.kind(id).clone() else { unreachable!() };
        let mode = match target {
            ReturnTarget::AnonymousFunction(r) => {
                let key = self.decl_ref_key(r);
                if self.context.anonymous_functions_analyzed_in_dependent_context.contains(&key) {
                    ResolutionMode::CONTEXT_DEPENDENT
                } else {
                    match self.declared_return_type_of_target(r) {
                        Some(t) => ResolutionMode::with_expected_type(t),
                        None => ResolutionMode::ContextIndependent,
                    }
                }
            }
            ReturnTarget::Function(r) => match self.declared_return_type_of_target(r) {
                Some(t) => ResolutionMode::with_expected_type(t),
                None => ResolutionMode::ContextIndependent,
            },
            ReturnTarget::Error(_) => ResolutionMode::ContextIndependent,
        };
        self.transform_annotations_of(id);
        let r = self.transform_expr(result, mode);
        if let ExprKind::Return { result, .. } = &mut self.e_mut(id).kind {
            *result = r;
        }
        let t = self.builtin_types().nothing;
        self.set_ty(id, t);
        id
    }

    /// `labeledElement.returnTypeRef` when resolved.
    fn declared_return_type_of_target(&mut self, r: DeclRef) -> Option<TypeId> {
        let sym = match self.decl_ref_symbol(r)? {
            LocalSymbol::Callable(c) => c,
            _ => return None,
        };
        if let Some(t) = sym.data().return_type.get() {
            return Some(*t);
        }
        // Explicit return types of local functions/lambdas are resolved with their symbol; an
        // implicit one is not known while its body is being resolved.
        None
    }

    /// `transformThrowExpression`.
    pub fn transform_throw_expression(&mut self, id: ExprId, _mode: ResolutionMode) -> ExprId {
        self.transform_annotations_of(id);
        let ExprKind::Throw { exception } = self.kind(id).clone() else { unreachable!() };
        let throwable = TypeId::class(standard_class_ids().throwable, Args::new(), false);
        let e = self.transform_expr(exception, ResolutionMode::with_expected_type(throwable));
        if let ExprKind::Throw { exception } = &mut self.e_mut(id).kind {
            *exception = e;
        }
        let t = self.builtin_types().nothing;
        self.set_ty(id, t);
        id
    }

    /// `transformElvisExpression`.
    pub fn transform_elvis_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        if self.has_resolved_type(id) {
            return id;
        }
        self.transform_annotations_of(id);
        let mode = match &mode {
            ResolutionMode::WithExpected(w) if !w.force_full_completion => ResolutionMode::CONTEXT_DEPENDENT,
            other => other.clone(),
        };
        let ExprKind::Elvis { lhs, rhs } = self.kind(id).clone() else { unreachable!() };
        let lhs_mode = self.compute_resolution_mode_for_elvis_lhs(&mode);
        let l = self.transform_expr(lhs, lhs_mode);
        let last_statement = matches!(&mode, ResolutionMode::WithExpected(w) if w.last_statement_in_block);
        let r = self.transform_expr(rhs, ResolutionMode::with_expected_type_nullable_for(mode.expected_type(), last_statement));
        if let ExprKind::Elvis { lhs, rhs } = &mut self.e_mut(id).kind {
            *lhs = l;
            *rhs = r;
        }
        self.complete_synthetic_elvis_call(id, &mode);
        if self.ty(r).is_some_and(|t| ktrs_sema::typesystem::type_utils::is_nothing(t)) {
            let lhs_type = self.resolved_type(l);
            let t = ktrs_sema::typesystem::type_utils::convert_to_non_raw_version(self.ctx.make_definitely_not_null_or_not_null(lhs_type, false));
            self.set_ty(id, t);
        }
        let result_type = self.resolved_type(id);
        if !matches!(result_type.kind(), ktrs_sema::types::TypeKind::TypeVariable { .. }) && self.ctx.can_be_null(result_type, false) {
            let rhs_type = self.resolved_type(r);
            if !self.ctx.can_be_null(rhs_type, false) {
                let t = self.ctx.make_definitely_not_null_or_not_null(result_type, false);
                self.set_ty(id, t);
            }
        }
        id
    }

    /// `computeResolutionModeForElvisLhs`.
    fn compute_resolution_mode_for_elvis_lhs(&self, mode: &ResolutionMode) -> ResolutionMode {
        let expected = mode.expected_type();
        let last_statement = matches!(mode, ResolutionMode::WithExpected(w) if w.last_statement_in_block);
        if last_statement && expected.is_some_and(|t| self.is_unit_or_flexible_unit(t)) {
            if !self.supports(LanguageFeature::ElvisInferenceImprovementsIn21) {
                return ResolutionMode::with_expected_type_nullable_for(expected, true);
            }
            return ResolutionMode::CONTEXT_DEPENDENT;
        }
        ResolutionMode::with_expected_type_nullable_for(expected.map(|t| self.ctx.with_nullability(t, true)), false)
    }

    /// The `DeclKey` of a declaration reference.
    pub fn decl_ref_key(&self, r: DeclRef) -> crate::dfa::host::DeclKey {
        match r {
            DeclRef::Local(d) => crate::dfa::host::DeclKey { body: self.body_id, decl: d },
            DeclRef::File(d) => crate::dfa::host::DeclKey { body: None, decl: d },
        }
    }

    /// Statements of a block.
    pub fn block_statements(&self, id: ExprId) -> Vec<Stmt> {
        match self.kind(id) {
            ExprKind::Block { statements } => statements.clone(),
            _ => Vec::new(),
        }
    }
}

/// `withExpectedType(coneType: ConeKotlinType?, lastStatementInBlock)`.
pub trait WithExpectedTypeNullable {
    fn with_expected_type_nullable_for(t: Option<TypeId>, last_statement_in_block: bool) -> ResolutionMode;
}

impl WithExpectedTypeNullable for ResolutionMode {
    fn with_expected_type_nullable_for(t: Option<TypeId>, last_statement_in_block: bool) -> ResolutionMode {
        match t {
            Some(t) => {
                let mut m = ResolutionMode::with_expected_type(t);
                if let ResolutionMode::WithExpected(w) = &mut m {
                    w.last_statement_in_block = last_statement_in_block;
                }
                m
            }
            None => ResolutionMode::CONTEXT_DEPENDENT,
        }
    }
}
