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
        let lp = crate::dfa::cfg::LoopRef { expr: self.xref(id), is_do_while: false };
        let key = crate::dfa::host::LoopKey { body: self.body_id.expect("loop in a body"), expr: id };
        let cr0 = self.xref(condition);
        self.cfa_enter_loop(lp.expr);
        self.with_dfa(|d, h| d.enter_while_loop(h, lp, key, cr0));
        let c = self.transform_expr(condition, self.boolean_mode());
        let (cr, cv) = (self.xref(c), self.boolean_literal_value(c));
        self.with_dfa(|d, h| d.exit_while_loop_condition(h, lp, cr, cv));
        let b = self.transform_expr(block, ResolutionMode::ContextIndependent);
        self.with_dfa(|d, h| d.exit_while_loop(h, lp));
        self.cfa_exit_repeatable();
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
        let lp = crate::dfa::cfg::LoopRef { expr: self.xref(id), is_do_while: true };
        let key = crate::dfa::host::LoopKey { body: self.body_id.expect("loop in a body"), expr: id };
        self.for_block(|this| {
            let cr0 = this.xref(condition);
            this.cfa_enter_loop(lp.expr);
            this.cfa_enter_do_while_loop();
            this.with_dfa(|d, h| d.enter_do_while_loop(h, lp, key, cr0));
            this.transform_block_in_current_scope(block, ResolutionMode::ContextIndependent);
            this.with_dfa(|d, h| d.enter_do_while_loop_condition(h, lp));
            this.cfa_enter_do_while_condition();
            let c = this.transform_expr(condition, this.boolean_mode());
            let (cr, cv) = (this.xref(c), this.boolean_literal_value(c));
            this.with_dfa(|d, h| d.exit_do_while_loop(h, lp, cr, cv));
            this.cfa_exit_do_while_loop();
            this.cfa_exit_repeatable();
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
        let wr = self.xref(id);
        self.with_dfa(|d, h| d.enter_when_expression(h, wr));
        let run = |this: &mut Self| {
            if let Some(v) = subject_variable {
                this.transform_local_declaration(v, ResolutionMode::ContextIndependent);
            }
            let mut completion_needed = false;
            if branches.is_empty() {
                let t = this.builtin_types().unit;
                this.set_ty(id, t);
            } else if this.is_one_branch(&branches) && mode.force_full_completion() && !matches!(mode, ResolutionMode::WithExpected(_)) {
                let out = this.transform_when_branches(id, &branches, ResolutionMode::ContextIndependent);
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
                let out = this.transform_when_branches(id, &branches, branch_mode);
                this.set_branches(id, out);
                this.generate_callee_for_when_expression(id, &mode);
                completion_needed = true;
            }
            let status = this.compute_exhaustiveness_status(id);
            let is_properly_exhaustive = status.is_exhaustive();
            if let ExprKind::When { exhaustiveness, .. } = &mut this.e_mut(id).kind {
                *exhaustiveness = Some(Box::new(status));
            }
            if completion_needed {
                let completion_mode = if is_properly_exhaustive { mode.clone() } else { ResolutionMode::ContextIndependent };
                this.complete_call(id, &completion_mode, false);
                if completion_mode.force_full_completion() {
                    this.analyze_remaining_lambda_arguments(id);
                }
            }
            let full = mode.force_full_completion();
            this.with_dfa(|d, h| d.exit_when_expression(h, wr, is_properly_exhaustive, full));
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
    fn transform_when_branches(&mut self, when: ExprId, branches: &[WhenBranch], mode: ResolutionMode) -> Vec<WhenBranch> {
        let mut out = Vec::with_capacity(branches.len());
        let wr = self.xref(when);
        for (i, b) in branches.iter().enumerate() {
            let br = crate::dfa::cfg::BranchRef { when_expr: wr, index: i as u32 };
            let is_else = matches!(self.kind(b.condition), ExprKind::ElseIfTrue);
            self.with_dfa(|d, h| d.enter_when_branch_condition(h, br, is_else));
            let condition = self.transform_expr(b.condition, self.boolean_mode());
            let cr = self.xref(condition);
            self.with_dfa(|d, h| d.exit_when_branch_condition(h, br, cr));
            let result = self.transform_expr(b.result, mode.clone());
            self.with_dfa(|d, h| d.exit_when_branch_result(h, br));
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
        let sr = self.xref(id);
        self.with_dfa(|d, h| d.exit_when_subject_expression(h, sr));
        self.transform_expression_using_smartcast_info(id)
    }

    /// `transformTryExpression`.
    pub fn transform_try_expression(&mut self, id: ExprId, mode: ResolutionMode) -> ExprId {
        if self.has_resolved_type(id) {
            return id;
        }
        self.transform_annotations_of(id);
        let ExprKind::Try { block, catches, finally } = self.kind(id).clone() else { unreachable!() };
        let tr = self.xref(id);
        let (n, has_finally) = (catches.len() as u32, finally.is_some());
        self.with_dfa(|d, h| d.enter_try_expression(h, tr, n, has_finally));
        let b = self.transform_expr(block, ResolutionMode::CONTEXT_DEPENDENT);
        self.with_dfa(|d, h| d.exit_try_main_block(h));
        let mut out = Vec::with_capacity(catches.len());
        for (i, c) in catches.into_iter().enumerate() {
            let cr = crate::dfa::cfg::CatchRef { try_expr: tr, index: i as u32 };
            self.with_dfa(|d, h| d.enter_catch_clause(h, cr));
            out.push(self.transform_catch(c));
            self.with_dfa(|d, h| d.exit_catch_clause(h, cr));
        }
        if let ExprKind::Try { block, catches, .. } = &mut self.e_mut(id).kind {
            *block = b;
            *catches = out.into();
        }
        self.generate_callee_for_try_expression(id, &mode);
        self.complete_call(id, &mode, false);
        if mode.force_full_completion() {
            self.analyze_remaining_lambda_arguments(id);
        }
        if let Some(f) = finally {
            self.with_dfa(|d, h| d.enter_finally_block(h));
            let f2 = self.transform_expr(f, ResolutionMode::ContextIndependent);
            self.with_dfa(|d, h| d.exit_finally_block(h));
            if let ExprKind::Try { finally, .. } = &mut self.e_mut(id).kind {
                *finally = Some(f2);
            }
        }
        let full = mode.force_full_completion();
        self.with_dfa(|d, h| d.exit_try_expression(h, full));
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
        let target = match self.kind(id) {
            ExprKind::Break { target: ktrs_sema::hir::LoopTarget::Loop(l) } => {
                Some(crate::dfa::cfg::JumpTarget::Break(crate::dfa::cfg::LoopRef { expr: self.xref(*l), is_do_while: matches!(self.kind(*l), ExprKind::DoWhile { .. }) }))
            }
            ExprKind::Continue { target: ktrs_sema::hir::LoopTarget::Loop(l) } => {
                Some(crate::dfa::cfg::JumpTarget::Continue(crate::dfa::cfg::LoopRef { expr: self.xref(*l), is_do_while: matches!(self.kind(*l), ExprKind::DoWhile { .. }) }))
            }
            _ => None,
        };
        let jr = self.xref(id);
        if let Some(t) = target {
            self.dfa.enter_jump(t);
            self.with_dfa(|d, h| d.exit_jump(h, jr, t));
        }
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
        let jump = match target {
            ReturnTarget::Function(r) => Some(crate::dfa::cfg::JumpTarget::Return { function: self.decl_ref_key(r), is_anonymous: false }),
            ReturnTarget::AnonymousFunction(r) => Some(crate::dfa::cfg::JumpTarget::Return { function: self.decl_ref_key(r), is_anonymous: true }),
            // A `return` to an error target is still a jump: the code after it is dead (no edge
            // leaves the node).
            ReturnTarget::Error(_) => Some(crate::dfa::cfg::JumpTarget::Error),
        };
        if let Some(t) = jump {
            self.dfa.enter_jump(t);
        }
        self.transform_annotations_of(id);
        let r = self.transform_expr(result, mode);
        if let ExprKind::Return { result, .. } = &mut self.e_mut(id).kind {
            *result = r;
        }
        if let Some(t) = jump {
            let jr = self.xref(id);
            self.with_dfa(|d, h| d.exit_jump(h, jr, t));
        }
        let t = self.builtin_types().nothing;
        self.set_ty(id, t);
        id
    }

    /// `labeledElement.returnTypeRef` when resolved.
    fn declared_return_type_of_target(&mut self, r: DeclRef) -> Option<TypeId> {
        if let DeclRef::Local(d) = r {
            if let ktrs_sema::hir::DeclKind::AnonymousFunction(f) = &self.arena.decls[d.idx()].kind {
                if let Some(t) = self.arena.type_ref(f.return_type).ty {
                    return Some(t);
                }
            }
        }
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
        let tr = self.xref(id);
        self.with_dfa(|d, h| d.exit_throw_exception_node(h, tr));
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
        let er = self.xref(id);
        let lr0 = self.xref(lhs);
        self.dfa.enter_elvis(er, lr0);
        let lhs_mode = self.compute_resolution_mode_for_elvis_lhs(&mode);
        let l = self.transform_expr(lhs, lhs_mode);
        let lr = self.xref(l);
        self.with_dfa(|d, h| d.exit_elvis_lhs(h, er, lr));
        let last_statement = matches!(&mode, ResolutionMode::WithExpected(w) if w.last_statement_in_block);
        let r = self.transform_expr(rhs, ResolutionMode::with_expected_type_nullable_for(mode.expected_type(), last_statement));
        if let ExprKind::Elvis { lhs, rhs } = &mut self.e_mut(id).kind {
            *lhs = l;
            *rhs = r;
        }
        self.generate_callee_for_elvis_expression(id, &mode);
        self.complete_call(id, &mode, false);
        if mode.force_full_completion() {
            self.analyze_remaining_lambda_arguments(id);
        }
        let mut is_lhs_not_null = false;
        if self.ty(r).is_some_and(|t| ktrs_sema::typesystem::type_utils::is_nothing(t)) {
            is_lhs_not_null = true;
            let lhs_type = self.resolved_type(l);
            let t = ktrs_sema::typesystem::type_utils::convert_to_non_raw_version(self.ctx.make_definitely_not_null_or_not_null(lhs_type, false));
            self.set_ty(id, t);
            // `inferenceSession.updateExpressionReturnTypeWithCurrentSubstitutorInPCLA`: the lhs type
            // may still contain type variables of the session.
            self.update_expression_return_type_with_current_substitutor_in_pcla(id, &mode);
        }
        let result_type = self.resolved_type(id);
        if !matches!(result_type.kind(), ktrs_sema::types::TypeKind::TypeVariable { .. }) && self.ctx.can_be_null(result_type, false) {
            let rhs_type = self.resolved_type(r).refined_type_for_data_flow_or_self();
            if !self.ctx.can_be_null(rhs_type, false) {
                let t = self.ctx.make_definitely_not_null_or_not_null(result_type, false);
                self.set_ty(id, t);
            } else if matches!(rhs_type.kind(), ktrs_sema::types::TypeKind::Flexible { lower, .. } if !self.ctx.can_be_null(*lower, false)) {
                // `isFlexibleWithNotNullable`: `a ?: javaField` keeps the flexibility of the rhs.
                let t = self.make_flexible_type_with_not_nullable_lower_bound(result_type);
                self.set_ty(id, t);
            }
        }
        let rr = self.xref(r);
        let full = mode.force_full_completion();
        self.with_dfa(|d, h| d.exit_elvis(h, er, lr, rr, is_lhs_not_null, full));
        id
    }

    /// `FirPCLAInferenceSession.updateExpressionReturnTypeWithCurrentSubstitutorInPCLA` (no-op
    /// outside PCLA).
    fn update_expression_return_type_with_current_substitutor_in_pcla(&mut self, id: ExprId, mode: &ResolutionMode) {
        use ktrs_sema::typesystem::substitution::ConeSubstitutor;
        let Some(crate::calls::completion::InferenceSession::Pcla(session)) = self.inference_session.clone() else { return };
        let t = self.resolved_type(id);
        let r = self.xref(id);
        let receiver = matches!(mode, ResolutionMode::ReceiverResolution { .. });
        let update = |cs: &mut crate::inference::model::system::NewConstraintSystemImpl<'static>| -> TypeId {
            let binding: Vec<_> = if receiver { session.semi_fix_current_result_if_type_variable_and_return_binding(t, cs, false).into_iter().collect() } else { Vec::new() };
            cs.build_current_substitutor_with(&binding).substitute_or_self(cs.ctx(), t)
        };
        let updated = match self.calls.candidate_of.get(&r).cloned() {
            Some(c) => update(&mut c.system()),
            None => session.with_common_system(update),
        };
        self.set_ty(id, updated);
    }

    /// `makeConeFlexibleTypeWithNotNullableLowerBound` (of a type that can be null).
    fn make_flexible_type_with_not_nullable_lower_bound(&self, t: TypeId) -> TypeId {
        use ktrs_sema::types::TypeKind;
        match t.kind() {
            TypeKind::DefinitelyNotNull { .. } => panic!("definitely not-null elvis result type {t:?} can be null"),
            TypeKind::Flexible { lower, upper } => {
                if !self.ctx.can_be_null(*lower, false) {
                    t
                } else {
                    TypeId::flexible(self.ctx.make_definitely_not_null_or_not_null(*lower, false), *upper)
                }
            }
            TypeKind::Intersection { .. } => ktrs_sema::typesystem::type_utils::intersection_map_types(t, |x| self.make_flexible_type_with_not_nullable_lower_bound(x)),
            _ => TypeId::flexible(self.ctx.make_definitely_not_null_or_not_null(t, false), t),
        }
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
            ExprKind::Block { statements } => statements.to_vec(),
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
