//! The diagnostic collector: visits a resolved file and runs the checkers on every element.
//!
//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/collectors/
//! {AbstractDiagnosticCollectorVisitor,CheckerRunningDiagnosticCollectorVisitor}.kt and the
//! `*CheckersDiagnosticComponent`s from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust over HIR: non-local declarations and header type refs come from the file arena (their
//! resolved types from the symbols, see [`super::header_types`]), executable code from the
//! resolved body arenas.

use ktrs_sema::hir::{BodyId, Code, ContractDescription, DeclId, DeclKind, ExprId, ExprKind, Stmt, TypeProjectionRef, TypeRefId, TypeRefKind};
use ktrs_sema::symbols::CallableSymbol;
use ktrs_sema::types::TypeId;

use super::context::{Arena, CheckerContext, Containing, DeclNode, ExprNode, Reporter, Sym, TypeRefNode};
use super::header_types::nested_types;
use super::registry::{Checkers, DeclarationChecker, ExpressionChecker};

pub struct Collector<'c, 'a> {
    pub ctx: CheckerContext<'a>,
    pub checkers: &'c Checkers,
    pub reporter: Reporter<'a>,
    /// The leading `contract { }` call of the body being visited (`FirContractCallBlock`), by
    /// arena and expression: visited with `isContractBody` (`insideContractBody`).
    pub contract_call: Option<(BodyId, ExprId)>,
}

fn run_decl(list: &[DeclarationChecker], ctx: &CheckerContext<'_>, d: &DeclNode<'_>, r: &mut Reporter<'_>) {
    for c in list {
        c(ctx, d, r);
    }
}

fn run_expr(list: &[ExpressionChecker], ctx: &CheckerContext<'_>, e: &ExprNode<'_>, r: &mut Reporter<'_>) {
    for c in list {
        c(ctx, e, r);
    }
}

impl<'c, 'a> Collector<'c, 'a> {
    /// `visitFile`.
    pub fn visit_file(&mut self) {
        let file = self.ctx.file;
        for c in &self.checkers.declarations.file {
            c(&self.ctx, &mut self.reporter);
        }
        for &a in &file.file_annotations {
            self.visit_expr(Arena::File(file), a);
        }
        for &d in &file.declarations {
            self.visit_decl(Arena::File(file), d);
        }
    }

    // ------------------------------------------------------------------------------ declarations

    fn check_declaration(&mut self, d: &DeclNode<'a>) {
        let dc = &self.checkers.declarations;
        let (ctx, r) = (&self.ctx, &mut self.reporter);
        run_decl(&dc.basic, ctx, d, r);
        match &d.decl.kind {
            DeclKind::Class(_) => {
                run_decl(&dc.class_like, ctx, d, r);
                run_decl(&dc.class, ctx, d, r);
                run_decl(&dc.regular_class, ctx, d, r);
            }
            DeclKind::AnonymousObject(_) => {
                run_decl(&dc.class_like, ctx, d, r);
                run_decl(&dc.class, ctx, d, r);
                run_decl(&dc.anonymous_object, ctx, d, r);
            }
            DeclKind::TypeAlias { .. } => {
                run_decl(&dc.class_like, ctx, d, r);
                run_decl(&dc.type_alias, ctx, d, r);
            }
            DeclKind::Function(_) => {
                run_decl(&dc.callable, ctx, d, r);
                run_decl(&dc.function, ctx, d, r);
                run_decl(&dc.simple_function, ctx, d, r);
            }
            DeclKind::Constructor(_) => {
                run_decl(&dc.callable, ctx, d, r);
                run_decl(&dc.function, ctx, d, r);
                run_decl(&dc.constructor, ctx, d, r);
            }
            DeclKind::Property(_) => {
                run_decl(&dc.callable, ctx, d, r);
                run_decl(&dc.property, ctx, d, r);
            }
            DeclKind::PropertyAccessor(_) => {
                run_decl(&dc.callable, ctx, d, r);
                run_decl(&dc.function, ctx, d, r);
                run_decl(&dc.property_accessor, ctx, d, r);
            }
            DeclKind::BackingField { .. } => {
                run_decl(&dc.callable, ctx, d, r);
                run_decl(&dc.backing_field, ctx, d, r);
            }
            DeclKind::Field { .. } => run_decl(&dc.callable, ctx, d, r),
            DeclKind::ValueParameter(_) => {
                run_decl(&dc.callable, ctx, d, r);
                run_decl(&dc.value_parameter, ctx, d, r);
            }
            DeclKind::TypeParameter(_) => run_decl(&dc.type_parameter, ctx, d, r),
            DeclKind::EnumEntry { .. } => {
                run_decl(&dc.callable, ctx, d, r);
                run_decl(&dc.enum_entry, ctx, d, r);
            }
            DeclKind::AnonymousInitializer { .. } => run_decl(&dc.anonymous_initializer, ctx, d, r),
            DeclKind::AnonymousFunction(_) => {
                run_decl(&dc.callable, ctx, d, r);
                run_decl(&dc.function, ctx, d, r);
                run_decl(&dc.anonymous_function, ctx, d, r);
            }
            DeclKind::DanglingModifierList { .. } => {}
        }
    }

    /// `visitWithDeclaration`: checks the declaration, then visits its children with the
    /// declaration on the context stack.
    pub fn visit_decl(&mut self, arena: Arena<'a>, id: DeclId) {
        let decl = arena.decl(id);
        let symbol = self.ctx.symbol_of(arena, id);
        let node = DeclNode { arena, id, decl, symbol };
        self.check_declaration(&node);
        self.ctx.containing_declarations.push(Containing { arena, id, decl, symbol });
        let callable = node.callable();
        let saved_inline = self.ctx.inline_function;
        let saved_body_suppressed = self.ctx.inline_body_suppressed;
        if let Some(c) = callable {
            if is_inline(c, &self.ctx) {
                self.ctx.inline_function = Some(c);
                self.ctx.inline_body_suppressed = false;
            }
        }
        for &a in &decl.annotations {
            self.visit_expr(arena, a);
        }
        let signature = callable.and_then(|c| c.data().signature.get());
        let return_type = callable.and_then(|c| c.data().return_type.get().copied());
        match &decl.kind {
            DeclKind::Class(c) | DeclKind::AnonymousObject(c) => {
                for &p in &c.type_parameters {
                    self.visit_decl(arena, p);
                }
                for &p in &c.context_parameters {
                    self.visit_decl(arena, p);
                }
                let supertypes = node.class().and_then(|s| s.data().supertypes.get());
                for (i, &t) in c.super_types.iter().enumerate() {
                    let ty = supertypes.filter(|s| s.len() == c.super_types.len()).map(|s| s[i]);
                    self.visit_type_ref(arena, t, ty);
                }
                for &m in &c.declarations {
                    self.visit_decl(arena, m);
                }
            }
            DeclKind::TypeAlias { type_parameters, expanded, .. } => {
                for &p in type_parameters {
                    self.visit_decl(arena, p);
                }
                let ty = node.class().and_then(|s| s.data().alias_expansion.get().copied());
                self.visit_type_ref(arena, *expanded, ty);
            }
            DeclKind::Function(f) => {
                for &p in &f.type_parameters {
                    self.visit_decl(arena, p);
                }
                if let Some(rcv) = &f.receiver {
                    for &a in &rcv.annotations {
                        self.visit_expr(arena, a);
                    }
                    self.visit_type_ref(arena, rcv.type_ref, signature.and_then(|s| s.receiver));
                }
                self.visit_parameters(arena, &f.context_parameters, signature.map(|s| s.context_parameters.as_slice()));
                self.visit_parameters(arena, &f.value_parameters, signature.map(|s| s.value_parameters.as_slice()));
                self.visit_type_ref(arena, f.return_type, return_type);
                if let Some(b) = f.body {
                    self.visit_body(arena, b, f.contract.as_deref());
                }
            }
            DeclKind::Constructor(c) => {
                self.visit_parameters(arena, &c.context_parameters, signature.map(|s| s.context_parameters.as_slice()));
                self.visit_parameters(arena, &c.value_parameters, signature.map(|s| s.value_parameters.as_slice()));
                if let Some(b) = c.delegated_call {
                    self.visit_code(arena, b);
                }
                if let Some(b) = c.body {
                    self.visit_body(arena, b, c.contract.as_deref());
                }
            }
            DeclKind::Property(p) => {
                for &tp in &p.type_parameters {
                    self.visit_decl(arena, tp);
                }
                if let Some(rcv) = &p.receiver {
                    for &a in &rcv.annotations {
                        self.visit_expr(arena, a);
                    }
                    self.visit_type_ref(arena, rcv.type_ref, signature.and_then(|s| s.receiver));
                }
                self.visit_parameters(arena, &p.context_parameters, signature.map(|s| s.context_parameters.as_slice()));
                // A property from a constructor parameter shares the parameter's type ref,
                // which the parameter visits.
                if p.from_parameter.is_none() {
                    self.visit_type_ref(arena, p.return_type, return_type);
                }
                if let Some(i) = p.initializer {
                    self.visit_code(arena, i);
                }
                if let Some(d) = p.delegate {
                    self.visit_code(arena, d);
                }
                for a in p.getter.iter().chain(&p.setter).chain(&p.backing_field) {
                    self.visit_decl(arena, *a);
                }
            }
            DeclKind::PropertyAccessor(a) => {
                self.visit_parameters(arena, &a.value_parameters, signature.map(|s| s.value_parameters.as_slice()));
                if !a.is_default {
                    self.visit_type_ref(arena, a.return_type, return_type);
                }
                if let Some(b) = a.body {
                    self.visit_body(arena, b, a.contract.as_deref());
                }
            }
            DeclKind::BackingField { initializer, .. } => {
                if let Some(i) = initializer {
                    self.visit_code(arena, *i);
                }
            }
            DeclKind::Field { initializer, .. } => self.visit_code(arena, *initializer),
            DeclKind::ValueParameter(p) => {
                if let Some(d) = p.default_value {
                    // `shouldSuppressInlineContextAt`: a lambda that is the default value of a
                    // `noinline` parameter is not part of the inline function's body.
                    let suppress = p.is_noinline
                        && super::expression::type_mismatch::code_root(&self.ctx, arena, d).is_some_and(|root| matches!(root.expr.kind, ExprKind::AnonymousFunction(_)));
                    let saved = self.ctx.inline_body_suppressed;
                    self.ctx.inline_body_suppressed = saved || suppress;
                    self.visit_code(arena, d);
                    self.ctx.inline_body_suppressed = saved;
                }
            }
            DeclKind::TypeParameter(tp) => {
                let bounds = match symbol {
                    Some(Sym::TypeParameter(t)) => t.data().bounds.get(),
                    _ => None,
                };
                for (i, &b) in tp.bounds.iter().enumerate() {
                    let ty = bounds.filter(|bs| bs.len() == tp.bounds.len()).map(|bs| bs[i]);
                    self.visit_type_ref(arena, b, ty);
                }
            }
            DeclKind::EnumEntry { initializer, .. } => {
                if let Some(i) = initializer {
                    self.visit_code(arena, *i);
                }
            }
            DeclKind::AnonymousInitializer { body } => {
                if let Some(b) = body {
                    self.visit_code(arena, *b);
                }
            }
            DeclKind::AnonymousFunction(f) => {
                if let Some(rcv) = &f.receiver {
                    self.visit_type_ref(arena, rcv.type_ref, signature.and_then(|s| s.receiver));
                }
                self.visit_parameters(arena, &f.value_parameters, signature.map(|s| s.value_parameters.as_slice()));
                // `fun(): T {}` (a lambda's return type ref is implicit and skipped).
                self.visit_type_ref(arena, f.return_type, return_type);
                if let Some(b) = f.body {
                    self.visit_code(arena, b);
                }
            }
            DeclKind::DanglingModifierList { context_parameters } => {
                for &p in context_parameters {
                    self.visit_decl(arena, p);
                }
            }
        }
        self.ctx.inline_function = saved_inline;
        self.ctx.inline_body_suppressed = saved_body_suppressed;
        self.ctx.containing_declarations.pop();
    }

    /// Value parameters with their declared types from the owner's signature (header
    /// parameters have no symbol of their own).
    fn visit_parameters(&mut self, arena: Arena<'a>, params: &[DeclId], signature: Option<&[ktrs_sema::symbols::ValueParam]>) {
        for (i, &p) in params.iter().enumerate() {
            self.visit_decl(arena, p);
            let DeclKind::ValueParameter(vp) = &arena.decl(p).kind else { continue };
            let ty = signature.and_then(|s| s.get(i)).map(|v| v.vararg_element.unwrap_or(v.ty));
            self.ctx.containing_declarations.push(Containing { arena, id: p, decl: arena.decl(p), symbol: self.ctx.symbol_of(arena, p) });
            self.visit_type_ref(arena, vp.type_ref, ty);
            self.ctx.containing_declarations.pop();
        }
    }

    /// Visits executable code: the resolved arena of a non-local body, or code of a local
    /// declaration inside the arena being visited.
    /// [`Self::visit_code`] for the body of a function, constructor or accessor: a legacy
    /// `contract { }` call is its first statement (the `FirContractCallBlock` of raw FIR).
    fn visit_body(&mut self, arena: Arena<'a>, code: Code, contract: Option<&ContractDescription>) {
        let saved = self.contract_call.take();
        if matches!(contract, Some(ContractDescription::LegacyRaw { .. })) {
            let target = match arena {
                Arena::File(_) => self.ctx.bodies.resolved(code.body).map(|(resolved, root)| (code.body, resolved, root)),
                Arena::Body(id, body) => Some((id, body, code.root)),
            };
            if let Some((id, body, root)) = target {
                if let ExprKind::Block { statements } = &body.expr(root).kind {
                    if let Some(Stmt::Expr(first)) = statements.first() {
                        self.contract_call = Some((id, *first));
                    }
                }
            }
        }
        self.visit_code(arena, code);
        self.contract_call = saved;
    }

    fn visit_code(&mut self, arena: Arena<'a>, code: Code) {
        match arena {
            Arena::File(_) => {
                let bodies = self.ctx.bodies;
                if let Some((resolved, root)) = bodies.resolved(code.body) {
                    self.visit_root(Arena::Body(code.body, resolved), root);
                }
            }
            Arena::Body(..) => self.visit_expr(arena, code.root),
        }
    }

    // ------------------------------------------------------------------------------ types

    fn visit_type_ref(&mut self, arena: Arena<'a>, id: TypeRefId, header_type: Option<TypeId>) {
        self.visit_type_ref_in(arena, id, header_type, false, false);
    }

    fn visit_type_ref_in(&mut self, arena: Arena<'a>, id: TypeRefId, header_type: Option<TypeId>, nested: bool, expression_type_argument: bool) {
        let tr = arena.type_ref(id);
        if matches!(tr.kind, TypeRefKind::Implicit | TypeRefKind::ImplicitBuiltin(_) | TypeRefKind::ImplicitNullableAny) {
            return;
        }
        // `shouldSkipErrorTypeReporting`: copies of type refs made by the raw builder are not
        // checked (the original is).
        if !tr.source.is_real() {
            return;
        }
        let ty = tr.ty.or(header_type);
        let node = TypeRefNode { arena, id, type_ref: tr, ty, nested, expression_type_argument };
        for c in &self.checkers.types.type_ref {
            c(&self.ctx, &node, &mut self.reporter);
        }
        for &a in &tr.annotations {
            self.visit_expr(arena, a);
        }
        for (nested, nested_ty) in nested_types(arena, id, ty) {
            self.visit_type_ref_in(arena, nested, nested_ty, true, false);
        }
    }

    // ------------------------------------------------------------------------------ expressions

    fn check_expression(&mut self, e: &ExprNode<'a>) {
        let ec = &self.checkers.expressions;
        let (ctx, r) = (&self.ctx, &mut self.reporter);
        run_expr(&ec.basic, ctx, e, r);
        match &e.expr.kind {
            ExprKind::QualifiedAccess { callee, .. } => {
                if matches!(callee, ktrs_sema::hir::Reference::This { .. } | ktrs_sema::hir::Reference::BoundThis(_) | ktrs_sema::hir::Reference::ImplicitThis(_)) {
                    run_expr(&ec.this_receiver_expression, ctx, e, r);
                }
                run_expr(&ec.qualified_access_expression, ctx, e, r);
                run_expr(&ec.property_access_expression, ctx, e, r);
            }
            ExprKind::Call { .. } => {
                run_expr(&ec.qualified_access_expression, ctx, e, r);
                run_expr(&ec.call, ctx, e, r);
                run_expr(&ec.function_call, ctx, e, r);
            }
            ExprKind::ComponentCall { .. } => {
                run_expr(&ec.qualified_access_expression, ctx, e, r);
                run_expr(&ec.call, ctx, e, r);
                run_expr(&ec.function_call, ctx, e, r);
                run_expr(&ec.component_call, ctx, e, r);
            }
            ExprKind::IntegerLiteralOperatorCall { .. } => run_expr(&ec.integer_literal_operator_call, ctx, e, r),
            ExprKind::CallableReference { .. } => {
                run_expr(&ec.qualified_access_expression, ctx, e, r);
                run_expr(&ec.callable_reference_access, ctx, e, r);
            }
            ExprKind::Assignment { .. } => run_expr(&ec.variable_assignment, ctx, e, r),
            ExprKind::Try { .. } => run_expr(&ec.try_expression, ctx, e, r),
            ExprKind::When { .. } => run_expr(&ec.when_expression, ctx, e, r),
            ExprKind::While { .. } | ExprKind::DoWhile { .. } => run_expr(&ec.loop_expression, ctx, e, r),
            ExprKind::Break { .. } | ExprKind::Continue { .. } => run_expr(&ec.loop_jump, ctx, e, r),
            ExprKind::BooleanOperator { .. } => run_expr(&ec.boolean_operator_expression, ctx, e, r),
            ExprKind::Return { .. } => run_expr(&ec.return_expression, ctx, e, r),
            ExprKind::Block { .. } => run_expr(&ec.block, ctx, e, r),
            ExprKind::AnnotationCall { .. } => {
                run_expr(&ec.call, ctx, e, r);
                run_expr(&ec.annotation_call, ctx, e, r);
            }
            ExprKind::CheckNotNull { .. } => {
                run_expr(&ec.call, ctx, e, r);
                run_expr(&ec.check_not_null_call, ctx, e, r);
            }
            ExprKind::Elvis { .. } => run_expr(&ec.elvis_expression, ctx, e, r),
            ExprKind::GetClass { .. } => {
                run_expr(&ec.call, ctx, e, r);
                run_expr(&ec.get_class_call, ctx, e, r);
            }
            ExprKind::SafeCall { .. } => run_expr(&ec.safe_call_expression, ctx, e, r),
            ExprKind::SmartCast { .. } => run_expr(&ec.smart_cast_expression, ctx, e, r),
            ExprKind::TypeOperator { .. } => {
                run_expr(&ec.call, ctx, e, r);
                run_expr(&ec.type_operator_call, ctx, e, r);
            }
            ExprKind::ResolvedQualifier(_) => run_expr(&ec.resolved_qualifier, ctx, e, r),
            ExprKind::Equality { .. } => {
                run_expr(&ec.call, ctx, e, r);
                run_expr(&ec.equality_operator_call, ctx, e, r);
            }
            ExprKind::StringConcatenation { .. } => {
                run_expr(&ec.call, ctx, e, r);
                run_expr(&ec.string_concatenation_call, ctx, e, r);
            }
            ExprKind::Throw { .. } => run_expr(&ec.throw_expression, ctx, e, r),
            ExprKind::Literal { .. } => run_expr(&ec.literal_expression, ctx, e, r),
            ExprKind::AnonymousFunction(_) => run_expr(&ec.anonymous_function_as_expression, ctx, e, r),
            ExprKind::DelegatedConstructorCall { .. } => {
                run_expr(&ec.call, ctx, e, r);
                run_expr(&ec.delegated_constructor_call, ctx, e, r);
            }
            ExprKind::CollectionLiteral { .. } => run_expr(&ec.collection_literal, ctx, e, r),
            ExprKind::InaccessibleReceiver { .. } => run_expr(&ec.inaccessible_receiver, ctx, e, r),
            _ => {}
        }
    }

    pub fn visit_expr(&mut self, arena: Arena<'a>, id: ExprId) {
        let is_contract_call = matches!(arena, Arena::Body(body, _) if self.contract_call == Some((body, id)));
        if is_contract_call {
            assert!(!self.ctx.is_contract_body, "nested contract body");
            self.ctx.is_contract_body = true;
        }
        self.ctx.containing_exprs.push(id);
        self.visit_expr_inner(arena, id);
        self.ctx.containing_exprs.pop();
        if is_contract_call {
            self.ctx.is_contract_body = false;
        }
    }

    /// Visits the root of another arena (a body or annotation arguments): the enclosing
    /// expressions of the current arena are not its containing elements.
    fn visit_root(&mut self, arena: Arena<'a>, id: ExprId) {
        let saved = std::mem::take(&mut self.ctx.containing_exprs);
        self.visit_expr(arena, id);
        self.ctx.containing_exprs = saved;
    }

    fn visit_expr_inner(&mut self, arena: Arena<'a>, id: ExprId) {
        let node = ExprNode::new(arena, id);
        let expr = node.expr;
        let is_call_or_assignment = matches!(
            expr.kind,
            ExprKind::QualifiedAccess { .. }
                | ExprKind::Call { .. }
                | ExprKind::ComponentCall { .. }
                | ExprKind::AnnotationCall { .. }
                | ExprKind::Assignment { .. }
                | ExprKind::DelegatedConstructorCall { .. }
                | ExprKind::CallableReference { .. }
        );
        // Annotation call arguments live in their own arena (`arguments_body`).
        if let ExprKind::AnnotationCall { arguments_body, type_ref, .. } = &expr.kind {
            self.check_expression(&node);
            let saved_inline = self.ctx.inline_function.take();
            self.ctx.calls_or_assignments.push((arena.body_id(), id));
            // `annotationTypeRef` (opt-in and deprecation of the annotation class).
            let annotation_type = super::declaration::annotation_target::annotation_class(&self.ctx, arena, id);
            self.visit_type_ref(arena, *type_ref, annotation_type);
            let args_arena = match arena {
                Arena::Body(b, a) if b == *arguments_body => Some(Arena::Body(b, a)),
                _ => self.ctx.bodies.resolved(*arguments_body).map(|(a, _)| Arena::Body(*arguments_body, a)),
            };
            if let Some(args_arena) = args_arena {
                // A call of the file arena is resolved as a copy in the argument arena: its
                // argument mapping names the resolved arguments (a qualifier replaces the raw
                // access).
                let resolved_copy = (args_arena.body_id() != arena.body_id()).then(|| self.ctx.bodies.annotation_call(*arguments_body)).flatten();
                let call = resolved_copy.map_or(expr, |c| args_arena.expr(c));
                for a in annotation_arguments(args_arena, call) {
                    if args_arena.body_id() == arena.body_id() {
                        self.visit_expr(args_arena, a);
                    } else {
                        self.visit_root(args_arena, a);
                    }
                }
            }
            self.ctx.calls_or_assignments.pop();
            self.ctx.inline_function = saved_inline;
            return;
        }
        self.check_expression(&node);
        if is_call_or_assignment {
            self.ctx.calls_or_assignments.push((arena.body_id(), id));
        }
        for &a in arena.expr_annotations(id) {
            self.visit_expr(arena, a);
        }
        self.visit_children(arena, id);
        if is_call_or_assignment {
            self.ctx.calls_or_assignments.pop();
        }
    }

    /// `acceptChildren` of an expression.
    fn visit_children(&mut self, arena: Arena<'a>, id: ExprId) {
        let expr = arena.expr(id);
        let type_args = |s: &mut Self, args: &[TypeProjectionRef]| {
            for a in args {
                match a {
                    TypeProjectionRef::Invariant(t, _) | TypeProjectionRef::In(t, _) | TypeProjectionRef::Out(t, _) => s.visit_type_ref_in(arena, *t, None, false, true),
                    TypeProjectionRef::Star(_) | TypeProjectionRef::Placeholder(_) => {}
                }
            }
        };
        match &expr.kind {
            ExprKind::Block { statements } => {
                for s in statements {
                    match s {
                        Stmt::Expr(e) => self.visit_expr(arena, *e),
                        Stmt::Decl(d) => self.visit_decl(arena, *d),
                    }
                }
            }
            ExprKind::AnonymousFunction(d) | ExprKind::AnonymousObject(d) => self.visit_decl(arena, *d),
            ExprKind::When { subject_variable, branches, .. } => {
                if let Some(v) = subject_variable {
                    self.visit_decl(arena, *v);
                }
                for b in branches {
                    self.visit_expr(arena, b.condition);
                    self.visit_expr(arena, b.result);
                }
            }
            ExprKind::Try { block, catches, finally } => {
                self.visit_expr(arena, *block);
                for c in catches {
                    self.visit_decl(arena, c.parameter);
                    self.visit_expr(arena, c.block);
                }
                if let Some(f) = finally {
                    self.visit_expr(arena, *f);
                }
            }
            ExprKind::TypeOperator { argument, type_ref, .. } => {
                self.visit_expr(arena, *argument);
                self.visit_type_ref(arena, *type_ref, None);
            }
            ExprKind::QualifiedAccess { type_arguments, .. } | ExprKind::CallableReference { type_arguments, .. } => {
                for_each_child(&expr.kind, &mut |c| self.visit_expr(arena, c));
                type_args(self, type_arguments);
            }
            ExprKind::Call { type_arguments, .. } => {
                for_each_child(&expr.kind, &mut |c| self.visit_expr(arena, c));
                type_args(self, type_arguments);
            }
            ExprKind::ResolvedQualifier(q) => {
                for_each_child(&expr.kind, &mut |c| self.visit_expr(arena, c));
                type_args(self, &q.type_argument_refs);
            }
            kind => for_each_child(kind, &mut |c| self.visit_expr(arena, c)),
        }
    }
}

fn is_inline(c: CallableSymbol, _ctx: &CheckerContext<'_>) -> bool {
    c.data().status.get().is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::INLINE))
}

/// The argument expressions of an annotation call (resolved mapping or raw arguments).
fn annotation_arguments(arena: Arena<'_>, call: &ktrs_sema::hir::Expr) -> Vec<ExprId> {
    let ExprKind::AnnotationCall { arguments, resolved, .. } = &call.kind else { return Vec::new() };
    match resolved {
        Some(r) => r.argument_mapping.iter().map(|(_, e)| *e).collect(),
        None => {
            let _ = arena;
            arguments.iter().map(|a| a.expr).collect()
        }
    }
}

/// Calls `f` for every child expression of a node (`acceptChildren` order). Declarations and
/// type refs are handled by the caller.
pub fn for_each_child(kind: &ExprKind, f: &mut dyn FnMut(ExprId)) {
    let args = |a: &[ktrs_sema::hir::Argument], f: &mut dyn FnMut(ExprId)| a.iter().for_each(|x| f(x.expr));
    match kind {
        ExprKind::Literal { .. }
        | ExprKind::WhenSubject { .. }
        | ExprKind::ElseIfTrue
        | ExprKind::Break { .. }
        | ExprKind::Continue { .. }
        | ExprKind::CheckedSafeCallSubject { .. }
        | ExprKind::AnonymousFunction(_)
        | ExprKind::AnonymousObject(_)
        | ExprKind::Unit
        | ExprKind::Stub
        | ExprKind::ResolvedReifiedParameterReference { .. }
        | ExprKind::InaccessibleReceiver { .. }
        | ExprKind::AnnotationCall { .. }
        | ExprKind::DesugaredAssignmentValueReference { .. } => {}
        ExprKind::StringConcatenation { arguments, .. } => arguments.iter().for_each(|e| f(*e)),
        ExprKind::QualifiedAccess { explicit_receiver, resolved, .. } => {
            if let Some(r) = explicit_receiver {
                f(*r);
            }
            if let Some(a) = resolved {
                for r in a.dispatch_receiver.iter().chain(&a.extension_receiver).chain(&a.context_arguments) {
                    if Some(*r) != *explicit_receiver {
                        f(*r);
                    }
                }
            }
        }
        ExprKind::Call { explicit_receiver, arguments, resolved, .. } => {
            if let Some(r) = explicit_receiver {
                f(*r);
            }
            if let Some(a) = resolved {
                for r in a.dispatch_receiver.iter().chain(&a.extension_receiver).chain(&a.context_arguments) {
                    if Some(*r) != *explicit_receiver {
                        f(*r);
                    }
                }
            }
            match resolved.as_deref().and_then(|a| a.argument_mapping.as_ref()) {
                Some(m) => m.iter().for_each(|a| f(a.expr)),
                None => args(arguments, f),
            }
        }
        ExprKind::ComponentCall { receiver, .. } => f(*receiver),
        ExprKind::Block { statements } => statements.iter().for_each(|s| {
            if let Stmt::Expr(e) = s {
                f(*e)
            }
        }),
        ExprKind::When { branches, .. } => branches.iter().for_each(|b| {
            f(b.condition);
            f(b.result);
        }),
        ExprKind::Try { block, catches, finally } => {
            f(*block);
            catches.iter().for_each(|c| f(c.block));
            if let Some(x) = finally {
                f(*x);
            }
        }
        ExprKind::While { condition, block, .. } => {
            f(*condition);
            f(*block);
        }
        ExprKind::DoWhile { condition, block, .. } => {
            f(*block);
            f(*condition);
        }
        ExprKind::Return { result, .. } => f(*result),
        ExprKind::Throw { exception } => f(*exception),
        ExprKind::Assignment { lvalue, rvalue } => {
            f(*lvalue);
            f(*rvalue);
        }
        ExprKind::AugmentedAssignment { lhs, rhs, .. } => {
            f(*lhs);
            f(*rhs);
        }
        ExprKind::IndexedAccessAugmentedAssignment { lhs_get_call, rhs, .. } => {
            f(*lhs_get_call);
            f(*rhs);
        }
        ExprKind::IncrementDecrement { expression, .. } => f(*expression),
        ExprKind::TypeOperator { argument, .. } => f(*argument),
        ExprKind::Equality { left, right, .. } | ExprKind::BooleanOperator { left, right, .. } => {
            f(*left);
            f(*right);
        }
        ExprKind::Comparison { compare_to_call, .. } => f(*compare_to_call),
        ExprKind::Elvis { lhs, rhs } => {
            f(*lhs);
            f(*rhs);
        }
        ExprKind::SafeCall { receiver, selector, .. } => {
            f(*receiver);
            f(*selector);
        }
        ExprKind::CheckNotNull { argument } => f(*argument),
        ExprKind::CallableReference { explicit_receiver, error_arguments, .. } => {
            if let Some(r) = explicit_receiver {
                f(*r);
            }
            if let Some(a) = error_arguments {
                a.iter().for_each(|e| f(*e));
            }
        }
        ExprKind::GetClass { argument } => f(*argument),
        ExprKind::ResolvedQualifier(q) => {
            if let Some(p) = q.explicit_parent {
                f(p);
            }
        }
        ExprKind::CollectionLiteral { elements } => elements.iter().for_each(|e| f(*e)),
        ExprKind::DelegatedConstructorCall { arguments, resolved, .. } => match resolved.as_deref().and_then(|a| a.argument_mapping.as_ref()) {
            Some(m) => m.iter().for_each(|a| f(a.expr)),
            None => args(arguments, f),
        },
        ExprKind::MultiDelegatedConstructorCall { calls } => calls.iter().for_each(|e| f(*e)),
        ExprKind::WrappedDelegate { expression, .. } => f(*expression),
        ExprKind::QualifiedErrorAccess { receiver, selector, .. } => {
            f(*receiver);
            f(*selector);
        }
        ExprKind::Error { expression, .. } => {
            if let Some(e) = expression {
                f(*e);
            }
        }
        ExprKind::SmartCast { original, .. } => f(*original),
        ExprKind::VarargArguments { arguments, .. } => arguments.iter().for_each(|e| f(*e)),
        ExprKind::FunctionTypeConversion { expression, .. } => f(*expression),
        ExprKind::IntegerLiteralOperatorCall { call } => f(*call),
    }
}
