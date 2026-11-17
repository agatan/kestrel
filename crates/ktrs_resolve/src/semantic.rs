//! The resolver's implementation of the lint rules' semantic model
//! ([`ktrs_semantic::SemanticBackend`]) for one resolved file.
//!
//! Resolved bodies are indexed once per file by CST node: the outermost expression with a real
//! source per node, the expression owning each resolved callee reference, declared symbols and
//! resolved type references of bodies. Compiler diagnostics (body diagnostics plus the checker
//! stage) are computed on first use only.

use std::sync::{Arc, OnceLock};

use rustc_hash::FxHashSet;

use ktrs_semantic as api;
use ktrs_semantic::{SemanticBackend, SymbolHandle, TypeHandle};
use ktrs_sema::hir::{Body, ClassKind, DeclId, ExprId, ExprKind, FileId, Reference, ResolvedSymbol, SmartcastStability, SrcKind};
use ktrs_sema::name::{CallableId, ClassId, FqName, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableData, CallableKind, CallableSymbol, ClassData, ClassLikeKind, ClassSymbol, ConstValue, Origin, SessionId, Status};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::{TypeContext, TypeEnv};
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::body::{BodyPhase, LocalSymbol, ResolvedBody};
use crate::diagnostics::Diagnostic;

/// Semantic model of one file of a resolved [`BodyPhase`].
/// A map keyed by syntax node index (dense: a slot per node of the file's tree).
struct NodeMap<V> {
    slots: Vec<Option<V>>,
}

impl<V: Copy> NodeMap<V> {
    fn new(nodes: usize) -> Self {
        NodeMap { slots: vec![None; nodes] }
    }

    #[inline]
    fn get(&self, node: &u32) -> Option<&V> {
        self.slots.get(*node as usize)?.as_ref()
    }

    fn slot(&mut self, node: u32) -> &mut Option<V> {
        let i = node as usize;
        if i >= self.slots.len() {
            self.slots.resize(i + 1, None);
        }
        &mut self.slots[i]
    }

    fn insert(&mut self, node: u32, value: V) {
        *self.slot(node) = Some(value);
    }

    fn or_insert(&mut self, node: u32, value: V) {
        let slot = self.slot(node);
        if slot.is_none() {
            *slot = Some(value);
        }
    }

    fn map<W: Copy>(self, f: impl Fn(V) -> W) -> NodeMap<W> {
        NodeMap { slots: self.slots.into_iter().map(|v| v.map(&f)).collect() }
    }
}

pub struct FileSemantic<'t> {
    phase: &'static BodyPhase,
    session: SessionId,
    file: FileId,
    tree: &'t SyntaxTree,
    source_trees: Option<Arc<dyn Fn(u32) -> Option<&'t SyntaxTree> + Send + Sync + 't>>,
    bodies: Vec<Arc<ResolvedBody>>,
    exprs: NodeMap<(u32, ExprId)>,
    /// Outermost expression per node among those with a desugared source (`a += b`, `for`).
    desugared: NodeMap<(u32, ExprId)>,
    callees: NodeMap<(u32, ExprId)>,
    decls: NodeMap<SymbolHandle>,
    type_refs: NodeMap<TypeId>,
    header_diagnostics: Vec<Diagnostic>,
    diagnostics: OnceLock<Vec<api::CompilerDiagnostic>>,
}

fn sym_handle(s: ResolvedSymbol) -> SymbolHandle {
    match s {
        ResolvedSymbol::Callable(c) => SymbolHandle::Callable(c.raw()),
        ResolvedSymbol::Class(c) => SymbolHandle::Class(c.raw()),
        ResolvedSymbol::TypeParameter(p) => SymbolHandle::TypeParameter(p.raw()),
    }
}

fn receiver_owner(o: ktrs_sema::hir::ThisOwner) -> api::ReceiverOwner {
    use ktrs_sema::hir::ThisOwner;
    match o {
        ThisOwner::Class(c) => api::ReceiverOwner::Class(SymbolHandle::Class(c.raw())),
        ThisOwner::ExtensionReceiver(c) => api::ReceiverOwner::ExtensionReceiverOf(SymbolHandle::Callable(c.raw())),
        ThisOwner::ContextReceiver(c, _) => api::ReceiverOwner::ContextParameterOf(SymbolHandle::Callable(c.raw())),
    }
}

/// The owner of a `this` receiver expression (`implicit`: only implicit receivers).
fn bound_this(arena: &Body, mut e: ExprId, implicit: bool) -> Option<api::ReceiverOwner> {
    loop {
        match &arena.expr(e).kind {
            ExprKind::SmartCast { original, .. } => e = *original,
            ExprKind::QualifiedAccess { callee: Reference::BoundThis(t), .. } if t.bound.is_some() && (t.is_implicit || !implicit) => return t.bound.map(receiver_owner),
            _ => return None,
        }
    }
}

fn th(t: TypeId) -> TypeHandle {
    TypeHandle(t.raw())
}

fn tid(t: TypeHandle) -> TypeId {
    TypeId::from_raw(t.0)
}

fn callee_of(kind: &ExprKind) -> Option<&Reference> {
    match kind {
        ExprKind::QualifiedAccess { callee, .. }
        | ExprKind::Call { callee, .. }
        | ExprKind::CallableReference { callee, .. }
        | ExprKind::ComponentCall { callee, .. }
        | ExprKind::DelegatedConstructorCall { callee, .. } => Some(callee),
        _ => None,
    }
}

fn reference_source(r: &Reference) -> Option<ktrs_sema::hir::Source> {
    match r {
        Reference::ResolvedNamed { source, .. } => Some(*source),
        Reference::ResolvedError(e) => Some(e.source),
        _ => None,
    }
}

impl<'t> FileSemantic<'t> {
    /// `resolveToCall()` of the operation reference of `==`/`!=` (`FirEqualityOperatorCall`):
    /// the `equals` member of the left operand's class, called on it with the right operand.
    fn equality_operator_call(&self, node: NodeId) -> Option<api::CallInfo> {
        let t = self.tree;
        if t.kind(node) != OPERATION_REFERENCE {
            return None;
        }
        let binary = t.parent(node).filter(|p| t.kind(*p) == BINARY_EXPRESSION)?;
        if !t.children(node).any(|c| matches!(t.kind(c), EQEQ | EXCLEQ)) {
            return None;
        }
        let mut operands = t.children(binary).filter(|c| ktrs_lint_psi_is_expression(t.kind(*c)));
        let (left, right) = (operands.next()?, operands.next()?);
        let left_type = tid(SemanticBackend::expression_type(self, left)?);
        let env = self.phase.r.env(self.session);
        let class = env.expand_type_alias(left_type).unwrap_or(left_type).lower_bound_if_flexible().class_id()?;
        let class = self.phase.r.class_like(self.session, class)?;
        // The first `equals` function of one parameter in the member scope (by name, not by
        // listing every member).
        let mut equals = None;
        let scope = self.phase.scope_session(self.session).unsubstituted_scope(class);
        let name = Name::new("equals");
        // As listed by `member_scope_callables`: only names the scope reports.
        if !scope.callable_names().contains(&name) {
            return None;
        }
        scope.process_functions_by_name(name, &mut |f| {
            if equals.is_none() && f.kind() == CallableKind::Function && f.name() == name && f.data().signature.get().is_some_and(|s| s.value_parameters.len() == 1) {
                equals = Some(SymbolHandle::Callable(f.raw()));
            }
        });
        let equals = equals?;
        Some(api::CallInfo {
            kind: api::CallKind::Function,
            symbol: equals,
            node,
            dispatch_receiver: Some(th(left_type)),
            extension_receiver: None,
            explicit_receiver: Some(left),
            arguments: vec![api::CallArgument { node: right, parameter: 0, is_spread: false }],
            type_arguments: Vec::new(),
            is_implicit_invoke: false,
            return_type: Some(th(ktrs_sema::typesystem::type_utils::standard_types().boolean)),
            implicit_receiver: None,
        })
    }

    /// `KtValueArgumentName.referenceExpression.mainReference`: the name of a named argument
    /// refers to the parameter of the callee it names.
    fn argument_name_parameter(&self, node: NodeId) -> Option<SymbolHandle> {
        let t = self.tree;
        let name = t.parent(node).filter(|p| t.kind(*p) == VALUE_ARGUMENT_NAME)?;
        let argument = t.parent(name).filter(|p| t.kind(*p) == VALUE_ARGUMENT)?;
        let owner = t.parent(t.parent(argument).filter(|l| t.kind(*l) == VALUE_ARGUMENT_LIST)?)?;
        let SymbolHandle::Callable(callee) = SemanticBackend::call(self, owner)?.symbol else { return None };
        let callee = CallableSymbol::new(crate::member_scopes::unwrap_substitution_overrides(CallableSymbol::new(callee)).raw());
        let text = t.node_text(node);
        let text = text.strip_prefix('`').and_then(|x| x.strip_suffix('`')).unwrap_or(text);
        let parameter = callee.data().signature.get()?.value_parameters.iter().find(|p| p.name.as_str() == text)?;
        Some(SymbolHandle::Callable(parameter.symbol?.raw()))
    }

    /// `tree` must be the tree the file's HIR was built from; `header_diagnostics` are the
    /// diagnostics of the header phases reported for this file.
    pub fn new(phase: &'static BodyPhase, file: FileId, tree: &'t SyntaxTree, header_diagnostics: Vec<Diagnostic>) -> FileSemantic<'t> {
        let r = phase.r;
        let (session, file_idx) = r.file_loc(file);
        let bodies: Vec<Arc<ResolvedBody>> = phase.file_results(file).cloned().collect();
        let n = tree.len();
        let mut exprs = NodeMap::new(n);
        let mut desugared = NodeMap::new(n);
        let mut callees: NodeMap<(u32, ExprId, bool)> = NodeMap::new(n);
        let mut decls = NodeMap::new(n);
        let mut type_refs = NodeMap::new(n);
        let hir = r.session(session).file(file_idx);
        let file_symbols = &r.session(session).sources.file_symbols[file_idx as usize];
        for (i, d) in hir.decls.iter().enumerate() {
            if d.source.kind == SrcKind::Real && !d.source.node.is_none() {
                if let Some(s) = file_symbols.get(DeclId::new(i as u32)) {
                    let h = match s {
                        crate::source_provider::DeclSymbol::Class(c) => SymbolHandle::Class(c.raw()),
                        crate::source_provider::DeclSymbol::Callable(c) => SymbolHandle::Callable(c.raw()),
                        crate::source_provider::DeclSymbol::TypeParameter(p) => SymbolHandle::TypeParameter(p.raw()),
                    };
                    decls.or_insert(d.source.node.0, h);
                }
            }
        }
        if let Some(annotations) = r.session(session).annotation_classes[file_idx as usize].get() {
            // A type ref naming a type alias resolves to the alias (`KaTypeAliasSymbol`).
            let aliased = r.session(session).aliased_annotation_types[file_idx as usize].get();
            for (&e, &class) in annotations {
                if let ExprKind::AnnotationCall { type_ref, .. } = &hir.expr(e).kind {
                    let source = hir.type_ref(*type_ref).source;
                    if source.kind == SrcKind::Real && !source.node.is_none() {
                        let ty = aliased.and_then(|a| a.get(&e)).copied().unwrap_or_else(|| TypeId::class(class, ktrs_sema::types::Args::new(), false));
                        type_refs.insert(source.node.0, ty);
                    }
                }
            }
        }
        for (bi, b) in bodies.iter().enumerate() {
            let bi = bi as u32;
            for (i, d) in b.arena.decls.iter().enumerate() {
                if d.source.kind != SrcKind::Real || d.source.node.is_none() {
                    continue;
                }
                if let Some(Some(s)) = b.decl_symbols.get(i) {
                    let h = match *s {
                        LocalSymbol::Callable(c) => SymbolHandle::Callable(c.raw()),
                        LocalSymbol::Class(c) => SymbolHandle::Class(c.raw()),
                        LocalSymbol::TypeParameter(p) => SymbolHandle::TypeParameter(p.raw()),
                    };
                    decls.or_insert(d.source.node.0, h);
                }
            }
            for t in &b.arena.type_refs {
                if let (Some(ty), SrcKind::Real) = (t.ty, t.source.kind) {
                    if !t.source.node.is_none() {
                        type_refs.or_insert(t.source.node.0, ty);
                    }
                }
            }
            crate::body::model::walk(&b.arena, b.root, &mut |e| {
                let expr = b.arena.expr(e);
                if !expr.source.node.is_none() {
                    match expr.source.kind {
                        // The outermost node with a source wins (e.g. a smart cast over its original).
                        SrcKind::Real => {
                            exprs.or_insert(expr.source.node.0, (bi, e));
                            // A resolved qualifier has the source of the whole `a.B`; the
                            // Analysis API still resolves the name `B` to it.
                            let node = NodeId(expr.source.node.0);
                            if matches!(expr.kind, ExprKind::ResolvedQualifier(_)) && matches!(tree.kind(node), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) {
                                if let Some(selector) = tree.children(node).filter(|c| ktrs_lint_psi_is_expression(tree.kind(*c))).nth(1) {
                                    exprs.or_insert(selector.0, (bi, e));
                                }
                            }
                        }
                        SrcKind::Desugared(_) => {
                            desugared.or_insert(expr.source.node.0, (bi, e));
                        }
                        SrcKind::Implicit => {}
                    }
                }
                if let Some(src) = callee_of(&expr.kind).and_then(reference_source) {
                    if !src.node.is_none() {
                        // Several calls may share a callee node (`a !in b` is `!a.contains(b)`):
                        // the one with a real source wins over desugared ones.
                        let real = src.kind == SrcKind::Real;
                        let slot = callees.slot(src.node.0);
                        if slot.is_none_or(|(_, _, was_real)| real && !was_real) {
                            *slot = Some((bi, e, real));
                        }
                    }
                }
            });
            // Header annotation arguments share an arena but only the first argument is its
            // root. Include the other resolved argument expressions without overriding the
            // outermost-expression choices made by the walk (smart casts, implicit invoke).
            for (i, expr) in b.arena.exprs.iter().enumerate() {
                if expr.source.kind == SrcKind::Real && !expr.source.node.is_none() && expr.ty.is_some() {
                    let e = ExprId::new(i as u32);
                    exprs.or_insert(expr.source.node.0, (bi, e));
                    if let Some(src) = callee_of(&expr.kind).and_then(reference_source) {
                        if !src.node.is_none() { callees.or_insert(src.node.0, (bi, e, src.kind == SrcKind::Real)); }
                    }
                }
            }
        }
        let callees = callees.map(|(b, e, _)| (b, e));
        FileSemantic { phase, session, file, tree, source_trees: None, bodies, exprs, desugared, callees, decls, type_refs, header_diagnostics, diagnostics: OnceLock::new() }
    }

    /// Supply the source PSI trees for `symbol.psi` inspection across files. The lookup uses
    /// global FileIds and must return the exact trees used to construct the project's HIR.
    pub fn with_source_trees(mut self, lookup: impl Fn(u32) -> Option<&'t SyntaxTree> + Send + Sync + 't) -> Self {
        self.source_trees = Some(Arc::new(lookup));
        self
    }

    fn arena(&self, b: u32) -> &Body {
        &self.bodies[b as usize].arena
    }

    fn with_types<T>(&self, f: impl FnOnce(TypeContext<'_>) -> T) -> T {
        let env = self.phase.r.env(self.session);
        f(TypeContext::new(&env))
    }

    /// Looks through nodes that wrap the call FIR attaches the information to.
    fn unwrap_call(&self, b: u32, mut e: ExprId) -> ExprId {
        let arena = self.arena(b);
        loop {
            match &arena.expr(e).kind {
                ExprKind::SmartCast { original, .. } | ExprKind::IntegerLiteralOperatorCall { call: original } => e = *original,
                ExprKind::SafeCall { selector, .. } => e = *selector,
                ExprKind::Comparison { compare_to_call, .. } => e = *compare_to_call,
                ExprKind::FunctionTypeConversion { expression, .. } => e = *expression,
                _ => return e,
            }
        }
    }

    fn call_expr(&self, node: NodeId) -> Option<(u32, ExprId)> {
        let t = self.tree;
        if let Some(&(b, e)) = self.exprs.get(&node.0) {
            let e = self.unwrap_call(b, e);
            if callee_of(&self.arena(b).expr(e).kind).is_some() {
                return Some((b, e));
            }
        }
        if let Some(&(b, e)) = self.callees.get(&node.0) {
            // `a !in b` is `!b.contains(a)`: the operator stands for `contains`.
            if t.kind(node) == OPERATION_REFERENCE && t.node_text(node) == "!in" {
                if let ExprKind::Call { callee: Reference::ResolvedNamed { name, .. }, explicit_receiver: Some(r), .. } = &self.arena(b).expr(e).kind {
                    if name.as_str() == "not" {
                        return Some((b, self.unwrap_call(b, *r)));
                    }
                }
            }
            return Some((b, e));
        }
        // The target of an assignment (`x = ...`, `a.x = ...`): the assignment's lvalue.
        if let Some(p) = t.parent(node).filter(|p| t.kind(*p) == BINARY_EXPRESSION) {
            let is_left = t.children(p).find(|c| ktrs_lint_psi_is_expression(t.kind(*c))) == Some(node);
            if is_left {
                if let Some(&(b, e)) = self.exprs.get(&p.0) {
                    if let ExprKind::Assignment { lvalue, .. } = &self.arena(b).expr(e).kind {
                        let l = self.unwrap_call(b, *lvalue);
                        if callee_of(&self.arena(b).expr(l).kind).is_some() {
                            return Some((b, l));
                        }
                    }
                }
            }
        }
        // The operator of `a op= b`: `a = a.op(b)` or `a.opAssign(b)`, attached to the binary
        // expression.
        if t.kind(node) == OPERATION_REFERENCE {
            let p = t.parent(node)?;
            let &(b, e) = self.exprs.get(&p.0).or_else(|| self.desugared.get(&p.0))?;
            let arena = self.arena(b);
            let e = self.unwrap_call(b, e);
            let target = match &arena.expr(e).kind {
                ExprKind::Assignment { rvalue, .. } => self.unwrap_call(b, *rvalue),
                _ => e,
            };
            return callee_of(&arena.expr(target).kind).map(|_| (b, target));
        }
        match t.kind(node) {
            CALL_EXPRESSION => {
                let callee = t.children(node).find(|c| ktrs_lint_psi_is_expression(t.kind(*c)))?;
                if let Some(c) = self.callees.get(&callee.0) {
                    return Some(*c);
                }
                // The selector call of `a.f()`: FIR attaches the call to the qualified expression.
                let p = t.parent(node)?;
                let is_selector = matches!(t.kind(p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)
                    && t.children(p).filter(|c| ktrs_lint_psi_is_expression(t.kind(*c))).nth(1) == Some(node);
                if !is_selector {
                    return None;
                }
                let &(b, e) = self.exprs.get(&p.0)?;
                let e = self.unwrap_call(b, e);
                callee_of(&self.arena(b).expr(e).kind).map(|_| (b, e))
            }
            DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => {
                let selector = t.children(node).filter(|c| ktrs_lint_psi_is_expression(t.kind(*c))).nth(1)?;
                if selector == node {
                    return None;
                }
                self.call_expr(selector)
            }
            BINARY_EXPRESSION | PREFIX_EXPRESSION | POSTFIX_EXPRESSION => {
                let op = t.children(node).find(|c| t.kind(*c) == OPERATION_REFERENCE)?;
                self.callees.get(&op.0).copied()
            }
            PARENTHESIZED | ANNOTATED_EXPRESSION | LABELED_EXPRESSION => {
                let inner = t.children(node).filter(|c| ktrs_lint_psi_is_expression(t.kind(*c))).last()?;
                self.call_expr(inner)
            }
            _ => None,
        }
    }

    fn call_info(&self, node: NodeId, b: u32, e: ExprId) -> Option<api::CallInfo> {
        let arena = self.arena(b);
        let expr = arena.expr(e);
        let (kind, callee, explicit_receiver, resolved, is_implicit_invoke) = match &expr.kind {
            ExprKind::Call { callee, explicit_receiver, resolved, is_implicit_invoke, .. } => (api::CallKind::Function, callee, *explicit_receiver, resolved, *is_implicit_invoke),
            ExprKind::QualifiedAccess { callee, explicit_receiver, resolved, .. } => (api::CallKind::VariableAccess, callee, *explicit_receiver, resolved, false),
            ExprKind::CallableReference { callee, explicit_receiver, resolved, .. } => (api::CallKind::CallableReference, callee, *explicit_receiver, resolved, false),
            ExprKind::ComponentCall { callee, receiver, resolved, .. } => (api::CallKind::Function, callee, Some(*receiver), resolved, false),
            ExprKind::DelegatedConstructorCall { callee, resolved, .. } => (api::CallKind::Function, callee, None, resolved, false),
            _ => return None,
        };
        // `successfulCallOrNull`: calls resolved with an error are not successful.
        let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(symbol), .. } = callee else { return None };
        let symbol = crate::member_scopes::unwrap_substitution_overrides(*symbol);
        let resolved = resolved.as_deref();
        // A qualifier that is not a value (`LocalDate` in `LocalDate.now()`) is no receiver.
        let ty_of = |x: ExprId| match &arena.expr(x).kind {
            ExprKind::ResolvedQualifier(q) if q.accessed_object.is_none() => None,
            _ => arena.expr(x).ty.map(th),
        };
        let mut arguments = Vec::new();
        if let Some(m) = resolved.and_then(|r| r.argument_mapping.as_ref()) {
            for a in m {
                let mut push = |x: ExprId| {
                    let src = arena.expr(x).source;
                    if src.kind == SrcKind::Real && !src.node.is_none() {
                        let n = NodeId(src.node.0);
                        arguments.push(api::CallArgument { node: n, parameter: a.parameter, is_spread: self.is_spread_argument(n) });
                    }
                };
                match &arena.expr(a.expr).kind {
                    ExprKind::VarargArguments { arguments: elements, .. } => elements.iter().for_each(|x| push(*x)),
                    _ => push(a.expr),
                }
            }
        }
        let explicit_receiver = explicit_receiver.map(|r| arena.expr(r).source).filter(|s| s.kind == SrcKind::Real && !s.node.is_none()).map(|s| NodeId(s.node.0));
        Some(api::CallInfo {
            kind,
            symbol: SymbolHandle::Callable(symbol.raw()),
            node,
            dispatch_receiver: resolved.and_then(|r| r.dispatch_receiver).and_then(ty_of),
            extension_receiver: resolved.and_then(|r| r.extension_receiver).and_then(ty_of),
            explicit_receiver,
            arguments,
            type_arguments: resolved.map(|r| r.type_arguments.iter().filter_map(|p| p.type_or_none()).map(th).collect()).unwrap_or_default(),
            is_implicit_invoke,
            return_type: expr.ty.map(th),
            implicit_receiver: resolved
                .and_then(|r| r.dispatch_receiver.and_then(|d| bound_this(arena, d, true)).or_else(|| r.extension_receiver.and_then(|x| bound_this(arena, x, true)))),
        })
    }

    fn is_spread_argument(&self, node: NodeId) -> bool {
        let t = self.tree;
        t.parent(node).is_some_and(|p| t.kind(p) == VALUE_ARGUMENT && t.children(p).any(|c| t.kind(c) == MUL))
    }

    /// Whether a value parameter symbol is declared `vararg` (from its declaration).
    fn is_vararg_parameter(&self, c: CallableSymbol) -> bool {
        let is_vararg = |k: &ktrs_sema::hir::DeclKind| matches!(k, ktrs_sema::hir::DeclKind::ValueParameter(v) if v.is_vararg);
        match c.data().origin {
            Origin::Source { file, decl, .. } => {
                let (s, i) = self.phase.r.file_loc(file);
                is_vararg(&self.phase.r.session(s).file(i).decl(decl).kind)
            }
            Origin::Local { file, body, decl, .. } => self.phase.resolved(file, body).is_some_and(|b| is_vararg(&b.arena.decl(decl).kind)),
            _ => false,
        }
    }

    fn class_symbol(&self, id: ClassId) -> Option<ClassSymbol> {
        self.phase.r.class_like(self.session, id)
    }

    fn class_status(&self, c: ClassSymbol) -> Option<Status> {
        match c.data().status.get() {
            Some(s) => Some(*s),
            None if c.data().origin.is_source() => Some(self.phase.r.class_status(c)),
            None => None,
        }
    }

    fn file_tree_node(&self, origin: Origin) -> Option<NodeId> {
        match origin {
            Origin::Source { file, decl, .. } if file == self.file => {
                let (s, i) = self.phase.r.file_loc(file);
                let src = self.phase.r.session(s).file(i).decl(decl).source;
                (!src.node.is_none()).then_some(NodeId(src.node.0))
            }
            Origin::Local { file, body, decl, .. } if file == self.file => {
                let b = self.phase.resolved(file, body)?;
                let src = b.arena.decl(decl).source;
                (!src.node.is_none()).then_some(NodeId(src.node.0))
            }
            _ => None,
        }
    }

    /// Classes that `ty`'s classifier is or inherits from.
    fn superclasses(&self, ty: TypeId, out: &mut FxHashSet<ClassId>) {
        let env = self.phase.r.env(self.session);
        let mut stack = vec![ty];
        let mut seen_types: FxHashSet<TypeId> = FxHashSet::default();
        while let Some(t) = stack.pop() {
            if !seen_types.insert(t) {
                continue;
            }
            match t.kind() {
                TypeKind::Class { class, .. } => {
                    let expanded = env.expand_type_alias(t).unwrap_or(t);
                    if expanded != t {
                        stack.push(expanded);
                        continue;
                    }
                    if out.insert(*class) {
                        if let Some(sup) = env.class_supertypes(*class) {
                            stack.extend(sup.iter().copied());
                        }
                    }
                }
                TypeKind::TypeParameter { param, .. } => stack.extend(param.data().bounds.get().map(|b| b.to_vec()).unwrap_or_default()),
                TypeKind::Flexible { lower, .. } => stack.push(*lower),
                TypeKind::DefinitelyNotNull { original } => stack.push(*original),
                TypeKind::Intersection { types, .. } => stack.extend(types.iter().copied()),
                TypeKind::Captured { constructor, .. } => stack.extend(constructor.supertypes().iter().copied()),
                _ => {}
            }
        }
    }

    fn convert_const(&self, v: &ConstValue) -> api::ConstantValue {
        use api::ConstantValue as C;
        match v {
            ConstValue::Bool(b) => C::Bool(*b),
            ConstValue::Char(c) => C::Char(char::from_u32(*c as u32).unwrap_or('\u{FFFD}')),
            ConstValue::Byte(x) => C::Int(*x as i64),
            ConstValue::Short(x) => C::Int(*x as i64),
            ConstValue::Int(x) => C::Int(*x as i64),
            ConstValue::Long(x) => C::Int(*x),
            ConstValue::UByte(x) => C::UInt(*x as u64),
            ConstValue::UShort(x) => C::UInt(*x as u64),
            ConstValue::UInt(x) => C::UInt(*x as u64),
            ConstValue::ULong(x) => C::UInt(*x),
            ConstValue::Float(x) => C::Float(*x as f64),
            ConstValue::Double(x) => C::Float(*x),
            ConstValue::String(s) => C::String(s.to_string()),
            ConstValue::Null => C::Null,
            ConstValue::Enum(c, n) => C::Enum(c.as_fq_name().as_string(), n.as_str().to_owned()),
            ConstValue::Class(t) => C::Class(th(*t)),
            ConstValue::Annotation(a) => C::Annotation(self.convert_annotation(a)),
            ConstValue::Array(items) => C::Array(items.iter().map(|x| self.convert_const(x)).collect()),
        }
    }

    fn convert_annotation(&self, a: &ktrs_sema::symbols::AnnotationValue) -> api::AnnotationInfo {
        api::AnnotationInfo {
            fq_name: a.class_id.as_fq_name().as_string(),
            arguments: a.arguments.iter().map(|(n, v)| (n.as_str().to_owned(), self.convert_const(v))).collect(),
        }
    }

    fn compute_diagnostics(&self) -> Vec<api::CompilerDiagnostic> {
        let r = self.phase.r;
        let (session, file_idx) = r.file_loc(self.file);
        let mut all = self.header_diagnostics.clone();
        // Sequential: this runs inside a `OnceLock` initializer, where nested rayon work can
        // deadlock (a worker blocked here may steal a task waiting on the same lock).
        for b in &self.bodies {
            crate::body::errors::body_diagnostics(self.file, b, &mut all);
        }
        let settings = crate::checkers::factory::DiagnosticSettings::default();
        let bodies = crate::checkers::context::PhaseBodies { phase: self.phase, file: self.file };
        let input = crate::checkers::FileInput { r, session, file_idx, tree: self.tree, bodies: &bodies, settings: &settings };
        all.extend(crate::checkers::check_file_settings_independent(self.phase, &input));
        let all = crate::checkers::finish_file(&input, all);
        let mut out: Vec<api::CompilerDiagnostic> = all
            .into_iter()
            .filter_map(|d| {
                let (start, end) = d.range(self.tree)?;
                let message = crate::checkers::messages::render(d.factory, &d.args).unwrap_or_else(|| d.factory.to_owned());
                Some(api::CompilerDiagnostic { factory: d.factory, node: NodeId(d.source.node.0), start, end, args: d.args, message })
            })
            .collect();
        out.extend(self.unreachable_code_diagnostics());
        out.sort_by(|a, b| (a.node, a.start, a.factory, &a.args).cmp(&(b.node, b.start, b.factory, &b.args)));
        out.dedup();
        out
    }

    /// `UnreachableCodeChecker` (extended checker, recorded during body resolution): one
    /// UNREACHABLE_CODE per dead element that is not inside another dead element
    /// (`collectInnerNodes`, by source range).
    fn unreachable_code_diagnostics(&self) -> Vec<api::CompilerDiagnostic> {
        let t = self.tree;
        let mut ranges: Vec<(u32, u32, NodeId)> = self
            .phase
            .unreachable_code(self.file)
            .into_iter()
            .map(|s| {
                let n = NodeId(s.node.0);
                let r = t.node(n);
                (r.start, r.end, n)
            })
            .collect();
        ranges.sort_by_key(|&(start, end, n)| (start, std::cmp::Reverse(end), n));
        ranges.dedup();
        let mut out = Vec::new();
        let mut outer_end = 0;
        for (start, end, node) in ranges {
            if !out.is_empty() && end <= outer_end {
                continue;
            }
            outer_end = end;
            let message = crate::checkers::messages::render("UNREACHABLE_CODE", &[]).unwrap_or_else(|| "Unreachable code.".to_owned());
            out.push(api::CompilerDiagnostic { factory: "UNREACHABLE_CODE", node, start, end, args: Vec::new(), message });
        }
        out
    }
}

impl FileSemantic<'_> {
    /// Type of a type reference outside bodies: header type refs are not kept resolved, their
    /// types are stored in the declared symbols (declaration types, receivers, supertypes), and
    /// nested type arguments are found by position.
    fn header_type_reference(&self, node: NodeId) -> Option<TypeId> {
        let t = self.tree;
        if t.kind(node) != TYPE_REFERENCE {
            return None;
        }
        // Argument positions (in the class type's arguments) from the outermost type reference
        // down to `node`: type arguments of user types and the parts of function types
        // (`FunctionN<receiver, parameters..., return>`).
        let mut path = Vec::new();
        let mut root = node;
        loop {
            let p = t.parent(root)?;
            let (index, function_type) = match t.kind(p) {
                TYPE_PROJECTION => {
                    let list = t.parent(p)?;
                    let i = t.children(list).filter(|c| t.kind(*c) == TYPE_PROJECTION).position(|c| c == p)?;
                    (i, t.parent(list)?)
                }
                FUNCTION_TYPE_RECEIVER => (0, t.parent(p)?),
                VALUE_PARAMETER if t.parent(p).and_then(|l| t.parent(l)).is_some_and(|f| t.kind(f) == FUNCTION_TYPE) => {
                    let list = t.parent(p)?;
                    let f = t.parent(list)?;
                    let receiver = t.children(f).any(|c| t.kind(c) == FUNCTION_TYPE_RECEIVER) as usize;
                    (receiver + t.children(list).filter(|c| t.kind(*c) == VALUE_PARAMETER).position(|c| c == p)?, f)
                }
                FUNCTION_TYPE => {
                    let receiver = t.children(p).any(|c| t.kind(c) == FUNCTION_TYPE_RECEIVER) as usize;
                    let params = t.children(p).find(|c| t.kind(*c) == VALUE_PARAMETER_LIST).map(|l| t.children(l).filter(|c| t.kind(*c) == VALUE_PARAMETER).count()).unwrap_or(0);
                    (receiver + params, p)
                }
                _ => break,
            };
            path.push(index);
            let mut up = function_type;
            while matches!(t.kind(up), USER_TYPE | NULLABLE_TYPE | FUNCTION_TYPE) {
                up = t.parent(up)?;
            }
            if t.kind(up) != TYPE_REFERENCE {
                return None;
            }
            root = up;
        }
        let owner = t.parent(root)?;
        let mut ty = match t.kind(owner) {
            FUN | PROPERTY => {
                let sym = self.declaration(owner)?;
                let is_receiver = t.children(owner).take_while(|c| t.kind(*c) != IDENTIFIER).any(|c| c == root);
                if is_receiver {
                    self.receiver_type(sym).map(tid)?
                } else {
                    self.return_type(sym).map(tid)?
                }
            }
            VALUE_PARAMETER | TYPEALIAS => tid(self.return_type(self.declaration(owner)?)?),
            SUPER_TYPE_ENTRY | DELEGATED_SUPER_TYPE_ENTRY | CONSTRUCTOR_CALLEE => {
                let entry = if t.kind(owner) == CONSTRUCTOR_CALLEE { t.parent(owner)? } else { owner };
                let list = t.parent(entry)?;
                let index = t.children(list).filter(|c| matches!(t.kind(*c), SUPER_TYPE_ENTRY | DELEGATED_SUPER_TYPE_ENTRY | SUPER_TYPE_CALL_ENTRY)).position(|c| c == entry)?;
                let class = self.declaration(t.parent(list)?)?;
                tid(*self.supertypes(class).get(index)?)
            }
            _ => return None,
        };
        for &i in path.iter().rev() {
            let expanded = self.with_types(|cx| cx.fully_expanded_type(ty.lower_bound_if_flexible()));
            ty = match expanded.kind() {
                TypeKind::Class { args, .. } => args.get(i)?.type_or_none()?,
                _ => return None,
            };
        }
        Some(ty)
    }
}

/// `KtExpression` node kinds (mirror of `ktrs_lint::psi::is_expression`, which this crate cannot
/// depend on).
pub(crate) fn ktrs_lint_psi_is_expression(kind: ktrs_syntax::SyntaxKind) -> bool {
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
    )
}

fn visibility(v: ktrs_sema::hir::Visibility) -> api::Visibility {
    use ktrs_sema::hir::Visibility as V;
    match v {
        V::Public => api::Visibility::Public,
        V::Protected | V::ProtectedAndPackage => api::Visibility::Protected,
        V::Internal => api::Visibility::Internal,
        V::Private => api::Visibility::Private,
        V::PrivateToThis => api::Visibility::PrivateToThis,
        V::Local => api::Visibility::Local,
        V::PackagePrivate | V::Unknown => api::Visibility::Unknown,
    }
}

fn modality(m: ktrs_sema::hir::Modality) -> api::Modality {
    use ktrs_sema::hir::Modality as M;
    match m {
        M::Final => api::Modality::Final,
        M::Open => api::Modality::Open,
        M::Abstract => api::Modality::Abstract,
        M::Sealed => api::Modality::Sealed,
    }
}

fn modifiers(st: Status) -> api::Modifiers {
    api::Modifiers {
        is_override: st.has(sf::OVERRIDE),
        is_suspend: st.has(sf::SUSPEND),
        is_inline: st.has(sf::INLINE),
        is_operator: st.has(sf::OPERATOR),
        is_infix: st.has(sf::INFIX),
        is_data: st.has(sf::DATA),
        is_var: st.has(sf::IS_VAR),
        is_const: st.has(sf::CONST),
        is_lateinit: st.has(sf::LATEINIT),
        is_inner: st.has(sf::INNER),
        is_companion: st.has(sf::COMPANION),
        is_external: st.has(sf::EXTERNAL),
        is_expect: st.has(sf::EXPECT),
        is_actual: st.has(sf::ACTUAL),
        is_value: st.has(sf::VALUE_CLASS),
        is_fun_interface: st.has(sf::FUN_INTERFACE),
        is_static: st.has(sf::STATIC),
        is_vararg: false,
    }
}

fn origin(o: Origin) -> api::SymbolOrigin {
    match o {
        Origin::Source { .. } | Origin::Local { .. } => api::SymbolOrigin::Source,
        Origin::Library { .. } => api::SymbolOrigin::Library,
        Origin::Java { .. } => api::SymbolOrigin::JavaLibrary,
        Origin::JavaSource { .. } => api::SymbolOrigin::JavaSource,
        Origin::BuiltIns => api::SymbolOrigin::BuiltIns,
        Origin::Synthetic { .. } => api::SymbolOrigin::Synthetic,
        Origin::Plugin { .. } => api::SymbolOrigin::Plugin,
    }
}

/// `SymbolInfo::fq_name` of a callable (`short`: its short name).
fn callable_fq_name(id: CallableId, short: bool) -> String {
    let name = id.name.as_str();
    if short {
        return name.to_owned();
    }
    match id.class {
        Some(c) => format!("{}.{name}", c.as_fq_name().as_string()),
        None => {
            let pkg = id.package.as_string();
            if pkg.is_empty() {
                name.to_owned()
            } else {
                format!("{pkg}.{name}")
            }
        }
    }
}

/// `SymbolInfo::id` of a callable (`short`: its short name).
fn callable_id_string(id: CallableId, short: bool) -> String {
    let name = id.name.as_str();
    if short {
        return name.to_owned();
    }
    match id.class {
        Some(c) => format!("{}.{name}", c.as_string()),
        None => {
            let pkg = id.package.as_string();
            if pkg.is_empty() {
                name.to_owned()
            } else {
                format!("{}/{name}", pkg.replace('.', "/"))
            }
        }
    }
}

/// `SymbolInfo::is_local` of a callable.
fn is_local_callable(d: &CallableData) -> bool {
    matches!(d.origin, Origin::Local { .. }) || matches!(d.kind, CallableKind::LocalVariable | CallableKind::AnonymousFunction)
}

/// Whether `SymbolInfo::fq_name` and `id` of a callable are its short name.
fn has_short_fq_name(d: &CallableData) -> bool {
    is_local_callable(d) || d.kind == CallableKind::ValueParameter
}

fn callable_symbol_kind(d: &CallableData) -> api::SymbolKind {
    match d.kind {
        CallableKind::Function => api::SymbolKind::Function,
        CallableKind::PropertyAccessor => api::SymbolKind::PropertyAccessor,
        CallableKind::Constructor => api::SymbolKind::Constructor,
        CallableKind::Property => api::SymbolKind::Property,
        CallableKind::Field => api::SymbolKind::Field,
        CallableKind::EnumEntry => api::SymbolKind::EnumEntry,
        CallableKind::LocalVariable => api::SymbolKind::LocalVariable,
        CallableKind::ValueParameter => api::SymbolKind::ValueParameter,
        CallableKind::AnonymousFunction => api::SymbolKind::AnonymousFunction,
        CallableKind::SyntheticProperty => api::SymbolKind::JavaSyntheticProperty,
    }
}

fn class_symbol_kind(d: &ClassData) -> api::SymbolKind {
    match d.like {
        ClassLikeKind::TypeAlias => api::SymbolKind::TypeAlias,
        ClassLikeKind::AnonymousObject => api::SymbolKind::AnonymousObject,
        ClassLikeKind::Class(k) => match k {
            ClassKind::Class => api::SymbolKind::Class,
            ClassKind::Interface => api::SymbolKind::Interface,
            ClassKind::EnumClass => api::SymbolKind::EnumClass,
            ClassKind::EnumEntry => api::SymbolKind::AnonymousObject,
            ClassKind::AnnotationClass => api::SymbolKind::AnnotationClass,
            ClassKind::Object => api::SymbolKind::Object,
        },
    }
}

impl SemanticBackend for FileSemantic<'_> {
    fn explicit_api_mode_active(&self) -> bool {
        self.phase.r.session(self.session).language.explicit_api_mode_active()
    }

    fn is_package_reference(&self, node: NodeId) -> bool {
        if let Some(&(b, e)) = self.exprs.get(&node.0) {
            return matches!(&self.arena(b).expr(e).kind, ExprKind::ResolvedQualifier(q) if q.symbol.is_none() && q.class_id.is_none());
        }
        // The package part of a package-qualified call (`kotlin.run { }`) has no FIR expression;
        // its reference resolves to a `KaPackageSymbol`.
        let t = self.tree;
        if !matches!(t.kind(node), REFERENCE_EXPRESSION | DOT_QUALIFIED_EXPRESSION) {
            return false;
        }
        let text: String = t.node_text(node).chars().filter(|c| !c.is_whitespace()).collect();
        if text.is_empty() || !text.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '`')) {
            return false;
        }
        self.phase.r.has_package(self.session, ktrs_sema::name::FqName::parse(&text.replace('`', "")))
    }

    fn type_abbreviation(&self, ty: TypeHandle) -> Option<TypeHandle> {
        tid(ty).attrs().abbreviation.map(th)
    }

    fn expression_type(&self, node: NodeId) -> Option<TypeHandle> {
        if let Some(&(b, e)) = self.exprs.get(&node.0) {
            // FIR resolved qualifiers can carry Unit as their cone type even when used
            // as an object/companion value. Analysis API exposes the accessed object's
            // default type, including an object reached through a type alias.
            if let ExprKind::ResolvedQualifier(q) = &self.arena(b).expr(e).kind {
                if let Some(object) = q.accessed_object {
                    return Some(th(crate::member_scopes::default_type(object)));
                }
            }
            if let Some(t) = self.arena(b).expr(e).ty {
                return Some(th(t));
            }
        } else if let Some(&(b, e)) = self.desugared.get(&node.0) {
            // A name resolved to a qualifier keeps the source of its callee reference
            // (`ReferenceInAtomicQualifiedAccess`); an object qualifier is still a value there.
            if let ExprKind::ResolvedQualifier(q) = &self.arena(b).expr(e).kind {
                if let Some(object) = q.accessed_object {
                    return Some(th(crate::member_scopes::default_type(object)));
                }
            }
        }
        let t = self.tree;
        match t.kind(node) {
            PARENTHESIZED | ANNOTATED_EXPRESSION | LABELED_EXPRESSION => {
                let inner = t.children(node).filter(|c| ktrs_lint_psi_is_expression(t.kind(*c))).last()?;
                self.expression_type(inner)
            }
            _ => {
                // The selector of `a.b` / `a?.b` has the type of the qualified expression.
                let p = t.parent(node)?;
                if matches!(t.kind(p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)
                    && t.children(p).filter(|c| ktrs_lint_psi_is_expression(t.kind(*c))).nth(1) == Some(node)
                {
                    return self.expression_type(p);
                }
                None
            }
        }
    }

    fn call(&self, node: NodeId) -> Option<api::CallInfo> {
        if let Some(info) = self.equality_operator_call(node) {
            return Some(info);
        }
        // On a function-valued callee name the Analysis API resolves the variable access;
        // the enclosing call expression resolves its implicit invoke.
        let t = self.tree;
        if t.kind(node) == REFERENCE_EXPRESSION {
            if let Some(parent) = t.parent(node).filter(|p| t.kind(*p) == CALL_EXPRESSION) {
                if let Some((b, e)) = self.call_expr(parent) {
                    if let ExprKind::Call { is_implicit_invoke: true, explicit_receiver: Some(receiver), .. } = &self.arena(b).expr(e).kind {
                        let receiver = self.unwrap_call(b, *receiver);
                        if matches!(self.arena(b).expr(receiver).kind, ExprKind::QualifiedAccess { .. }) {
                            return self.call_info(node, b, receiver);
                        }
                    }
                }
            }
        }
        let (b, e) = self.call_expr(node)?;
        self.call_info(node, b, e)
    }

    fn for_loop_calls(&self, node: NodeId) -> Vec<api::CallInfo> {
        let t = self.tree;
        if t.kind(node) != FOR { return Vec::new(); }
        let Some(range) = t.first_child_of_kind(node, LOOP_RANGE)
            .and_then(|r| t.children(r).find(|c| ktrs_lint_psi_is_expression(t.kind(*c)))) else { return Vec::new() };
        let Some(&(b, root)) = self.desugared.get(&node.0) else { return Vec::new() };
        let arena = self.arena(b);
        let mut out = Vec::new();
        crate::body::model::walk(arena, root, &mut |e| {
            let expr = arena.expr(e);
            if expr.source.node.0 != range.0 || expr.source.kind != SrcKind::Desugared(ktrs_sema::hir::Desugaring::DesugaredForLoop) { return; }
            if let Some(info) = self.call_info(node, b, e) {
                if matches!(self.symbol_info(info.symbol).name.as_str(), "iterator" | "hasNext" | "next") { out.push(info); }
            }
        });
        out
    }

    fn property_delegate_calls(&self, node: NodeId) -> Vec<api::CallInfo> {
        use ktrs_sema::hir::Desugaring::*;
        let t = self.tree;
        let node = if t.kind(node) == PROPERTY_DELEGATE {
            match t.children(node).find(|c| ktrs_lint_psi_is_expression(t.kind(*c))) {
                Some(e) => e,
                None => return Vec::new(),
            }
        } else {
            node
        };
        // The operator calls are generated with the delegate expression as their fake source:
        // `provideDelegate` in the delegate's body, `getValue`/`setValue` in the accessors'.
        let mut out = Vec::new();
        for b in 0..self.bodies.len() as u32 {
            let arena = self.arena(b);
            crate::body::model::walk(arena, self.bodies[b as usize].root, &mut |e| {
                let expr = arena.expr(e);
                let generated = matches!(expr.source.kind, SrcKind::Desugared(DelegatedPropertyGetter | DelegatedPropertySetter | DelegatedPropertyDelegateExpression));
                if expr.source.node.0 != node.0 || !generated || !matches!(expr.kind, ExprKind::Call { .. }) {
                    return;
                }
                if let Some(info) = self.call_info(node, b, e) {
                    if matches!(self.symbol_info(info.symbol).name.as_str(), "provideDelegate" | "getValue" | "setValue") {
                        out.push(info);
                    }
                }
            });
        }
        out
    }

    fn is_exhaustive_when(&self, node: NodeId) -> bool {
        let Some(&(b, e)) = self.exprs.get(&node.0) else { return false };
        let ExprKind::When { exhaustiveness, .. } = &self.arena(b).expr(e).kind else { return false };
        exhaustiveness.as_deref().is_some_and(|s| s.is_exhaustive())
    }

    fn reference(&self, node: NodeId) -> Option<SymbolHandle> {
        let resolved = |r: &Reference| match r {
            Reference::ResolvedNamed { symbol, .. } => Some(match *symbol {
                ResolvedSymbol::Callable(c) => SymbolHandle::Callable(crate::member_scopes::unwrap_substitution_overrides(c).raw()),
                s => sym_handle(s),
            }),
            Reference::ResolvedError(e) => Some(match e.symbol {
                ResolvedSymbol::Callable(c) => SymbolHandle::Callable(crate::member_scopes::unwrap_substitution_overrides(c).raw()),
                s => sym_handle(s),
            }),
            _ => None,
        };
        if let Some(p) = self.argument_name_parameter(node) {
            return Some(p);
        }
        // The access whose source is the node (e.g. the variable of an implicit `invoke`, whose
        // call shares the callee's node), then the expression owning the callee reference.
        if let Some(&(b, e)) = self.exprs.get(&node.0) {
            let arena = self.arena(b);
            let mut x = e;
            while let ExprKind::SmartCast { original, .. } = &arena.expr(x).kind {
                x = *original;
            }
            match &arena.expr(x).kind {
                ExprKind::ResolvedQualifier(q) => return q.symbol.map(|c| SymbolHandle::Class(c.raw())),
                ExprKind::QualifiedAccess { callee, .. } | ExprKind::CallableReference { callee, .. } => {
                    if let Some(s) = resolved(callee) {
                        return Some(s);
                    }
                }
                _ => {}
            }
        }
        // The callee name of an implicit `invoke` (`f(x)` with a variable `f`): the variable.
        // Resolve it before the shared callee source, which may instead point to `invoke`.
        let t = self.tree;
        if let Some(call) = t.parent(node).filter(|p| t.kind(*p) == CALL_EXPRESSION && t.children(*p).find(|c| ktrs_lint_psi_is_expression(t.kind(*c))) == Some(node)) {
            if let Some((b, e)) = self.call_expr(call) {
                let arena = self.arena(b);
                if let ExprKind::Call { is_implicit_invoke: true, explicit_receiver: Some(r), .. } = &arena.expr(e).kind {
                    let r = self.unwrap_call(b, *r);
                    return callee_of(&arena.expr(r).kind).and_then(resolved);
                }
            }
        }
        if let Some(&(b, e)) = self.callees.get(&node.0) {
            if let Some(s) = callee_of(&self.arena(b).expr(e).kind).and_then(resolved) {
                return Some(s);
            }
        }
        // A name whose reference has no source of its own (selectors, assignment targets).
        let (b, e) = self.call_expr(node)?;
        callee_of(&self.arena(b).expr(e).kind).and_then(resolved)
    }

    fn declaration(&self, node: NodeId) -> Option<SymbolHandle> {
        if let Some(s) = self.decls.get(&node.0) {
            return Some(*s);
        }
        // A lambda's symbol is on its `LAMBDA_EXPRESSION` or its `FUNCTION_LITERAL`.
        let t = self.tree;
        match t.kind(node) {
            LAMBDA_EXPRESSION => {
                let f = t.children(node).find(|c| t.kind(*c) == FUNCTION_LITERAL)?;
                self.decls.get(&f.0).copied()
            }
            FUNCTION_LITERAL => self.decls.get(&t.parent(node)?.0).copied(),
            OBJECT_LITERAL => {
                let object = t.children(node).find(|c| t.kind(*c) == OBJECT_DECLARATION)?;
                self.decls.get(&object.0).copied()
            }
            _ => None,
        }
    }

    fn smart_cast(&self, node: NodeId) -> Option<api::SmartCastInfo> {
        let &(b, e) = self.exprs.get(&node.0)?;
        let arena = self.arena(b);
        match &arena.expr(e).kind {
            ExprKind::SmartCast { original, smartcast_type, stability, .. } => Some(api::SmartCastInfo {
                original_type: th(arena.expr(*original).ty?),
                smart_cast_type: th(*smartcast_type),
                is_stable: *stability == SmartcastStability::StableValue,
            }),
            _ => None,
        }
    }

    fn this_owner(&self, node: NodeId) -> Option<api::ReceiverOwner> {
        let &(b, e) = self.exprs.get(&node.0)?;
        bound_this(self.arena(b), e, false)
    }

    fn type_reference(&self, node: NodeId) -> Option<TypeHandle> {
        if let Some(t) = self.type_refs.get(&node.0) {
            return Some(th(*t));
        }
        self.header_type_reference(node).map(th)
    }

    fn diagnostics(&self) -> &[api::CompilerDiagnostic] {
        self.diagnostics.get_or_init(|| self.compute_diagnostics())
    }

    fn type_kind(&self, ty: TypeHandle) -> api::TypeKind {
        let t = tid(ty);
        let env = self.phase.r.env(self.session);
        let t = match t.kind() {
            TypeKind::Class { .. } => env.expand_type_alias(t).unwrap_or(t),
            _ => t,
        };
        match t.kind() {
            TypeKind::Class { class, args, nullable } => api::TypeKind::Class {
                fq_name: class.as_fq_name().as_string(),
                arguments: args
                    .iter()
                    .map(|p| match *p {
                        Projection::Star => api::TypeArgument::Star,
                        Projection::Invariant(t) | Projection::Conflicting(t) => api::TypeArgument::Type(api::Variance::Invariant, th(t)),
                        Projection::In(t) => api::TypeArgument::Type(api::Variance::In, th(t)),
                        Projection::Out(t) => api::TypeArgument::Type(api::Variance::Out, th(t)),
                    })
                    .collect(),
                nullable: *nullable,
            },
            TypeKind::TypeParameter { param, nullable } => api::TypeKind::TypeParameter { name: param.name().as_str().to_owned(), nullable: *nullable },
            TypeKind::Flexible { lower, upper } => api::TypeKind::Flexible { lower: th(*lower), upper: th(*upper) },
            TypeKind::DefinitelyNotNull { original } => api::TypeKind::DefinitelyNotNull { original: th(*original) },
            TypeKind::Intersection { types, .. } => api::TypeKind::Intersection(types.iter().map(|t| th(*t)).collect()),
            TypeKind::Error { .. } => api::TypeKind::Error,
            _ => api::TypeKind::Other,
        }
    }

    fn render_type(&self, ty: TypeHandle) -> String {
        ktrs_sema::render::render_type(tid(ty))
    }

    fn is_subtype(&self, sub: TypeHandle, sup: TypeHandle) -> bool {
        self.with_types(|cx| cx.is_subtype_of_types(tid(sub), tid(sup), false))
    }

    fn is_subclass_of(&self, ty: TypeHandle, fq_name: &str) -> bool {
        let mut classes = FxHashSet::default();
        self.superclasses(tid(ty), &mut classes);
        classes.iter().any(|c| c.as_fq_name().as_string() == fq_name)
    }

    fn can_be_null(&self, ty: TypeHandle) -> bool {
        self.with_types(|cx| cx.can_be_null(tid(ty), true))
    }

    fn with_nullability(&self, ty: TypeHandle, nullable: bool) -> TypeHandle {
        th(self.with_types(|cx| cx.with_nullability(tid(ty), nullable)))
    }

    fn type_class(&self, ty: TypeHandle) -> Option<SymbolHandle> {
        let t = self.with_types(|cx| cx.fully_expanded_type(tid(ty).lower_bound_if_flexible()));
        let t = match t.kind() {
            TypeKind::DefinitelyNotNull { original } => *original,
            _ => t,
        };
        match t.kind() {
            TypeKind::Class { class, .. } => self.class_symbol(*class).map(|c| SymbolHandle::Class(c.raw())),
            _ => None,
        }
    }

    fn class_type(&self, fq_name: &str) -> Option<TypeHandle> {
        let segments: Vec<&str> = fq_name.split('.').collect();
        // The longest package prefix wins (`a.b.C.D`: package `a.b`, class `C.D`).
        for split in (0..segments.len()).rev() {
            let package = FqName::from_segments(segments[..split].iter().map(|s| Name::new(s)));
            let relative = FqName::from_segments(segments[split..].iter().map(|s| Name::new(s)));
            let id = ClassId::new(package, relative, false);
            if let Some(c) = self.class_symbol(id) {
                let args: ktrs_sema::types::Args = c.data().type_parameters.iter().map(|_| Projection::Star).collect();
                return Some(th(TypeId::class(id, args, false)));
            }
        }
        None
    }

    fn top_level_callables(&self, package: &str, name: &str) -> Vec<SymbolHandle> {
        let mut out = crate::providers::Callables::new();
        self.phase.r.top_level_callables(self.session, FqName::parse(package), Name::new(name), &mut out);
        out.into_iter().map(|s| SymbolHandle::Callable(s.raw())).collect()
    }

    fn symbol_info(&self, symbol: SymbolHandle) -> api::SymbolInfo {
        match symbol {
            SymbolHandle::Callable(c) => {
                let c = CallableSymbol::new(c);
                let d = c.data();
                let is_local = is_local_callable(d);
                let short = has_short_fq_name(d);
                let st = d.status.get().copied();
                let mut mods = st.map(modifiers).unwrap_or_default();
                mods.is_vararg = d.kind == CallableKind::ValueParameter && self.is_vararg_parameter(c);
                api::SymbolInfo {
                    kind: callable_symbol_kind(d),
                    name: d.id.name.as_str().to_owned(),
                    fq_name: callable_fq_name(d.id, short),
                    id: callable_id_string(d.id, short),
                    containing_class: d.dispatch_class.map(|c| c.as_fq_name().as_string()),
                    origin: origin(d.origin),
                    visibility: st.map(|s| visibility(s.visibility)).unwrap_or(api::Visibility::Unknown),
                    modality: st.map(|s| modality(s.modality)).unwrap_or(api::Modality::Final),
                    modifiers: mods,
                    is_extension: d.signature.get().is_some_and(|s| s.receiver.is_some()),
                    has_stable_parameter_names: matches!(d.kind, CallableKind::Function | CallableKind::Constructor | CallableKind::AnonymousFunction)
                        && st.is_some_and(|s| s.has(sf::HAS_STABLE_PARAMETER_NAMES)),
                    is_local,
                }
            }
            SymbolHandle::Class(c) => {
                let c = ClassSymbol::new(c);
                let d = c.data();
                let st = self.class_status(c);
                api::SymbolInfo {
                    kind: class_symbol_kind(d),
                    name: d.class_id.short_name().as_str().to_owned(),
                    fq_name: d.class_id.as_fq_name().as_string(),
                    id: d.class_id.as_string(),
                    containing_class: d.class_id.outer().map(|o| o.as_fq_name().as_string()),
                    origin: origin(d.origin),
                    visibility: st.map(|s| visibility(s.visibility)).unwrap_or(api::Visibility::Unknown),
                    modality: st.map(|s| modality(s.modality)).unwrap_or(api::Modality::Final),
                    modifiers: st.map(modifiers).unwrap_or_default(),
                    is_extension: false,
                    has_stable_parameter_names: false,
                    is_local: d.class_id.is_local(),
                }
            }
            SymbolHandle::TypeParameter(p) => {
                let p = TypeParamId::new(p);
                let name = p.name().as_str().to_owned();
                api::SymbolInfo {
                    kind: api::SymbolKind::TypeParameter,
                    name: name.clone(),
                    fq_name: name.clone(),
                    id: name,
                    containing_class: None,
                    origin: api::SymbolOrigin::Source,
                    visibility: api::Visibility::Local,
                    modality: api::Modality::Final,
                    modifiers: api::Modifiers::default(),
                    is_extension: false,
                    has_stable_parameter_names: false,
                    is_local: true,
                }
            }
        }
    }

    fn symbol_kind(&self, symbol: SymbolHandle) -> api::SymbolKind {
        match symbol {
            SymbolHandle::Callable(c) => callable_symbol_kind(CallableSymbol::new(c).data()),
            SymbolHandle::Class(c) => class_symbol_kind(ClassSymbol::new(c).data()),
            SymbolHandle::TypeParameter(_) => api::SymbolKind::TypeParameter,
        }
    }

    fn symbol_fq_name(&self, symbol: SymbolHandle) -> String {
        match symbol {
            SymbolHandle::Callable(c) => {
                let d = CallableSymbol::new(c).data();
                callable_fq_name(d.id, has_short_fq_name(d))
            }
            SymbolHandle::Class(c) => ClassSymbol::new(c).data().class_id.as_fq_name().as_string(),
            SymbolHandle::TypeParameter(p) => TypeParamId::new(p).name().as_str().to_owned(),
        }
    }

    fn symbol_visibility(&self, symbol: SymbolHandle) -> api::Visibility {
        let status = match symbol {
            SymbolHandle::Callable(c) => CallableSymbol::new(c).data().status.get().copied(),
            SymbolHandle::Class(c) => self.class_status(ClassSymbol::new(c)),
            SymbolHandle::TypeParameter(_) => return api::Visibility::Local,
        };
        status.map(|s| visibility(s.visibility)).unwrap_or(api::Visibility::Unknown)
    }

    fn property_accessor(&self, symbol: SymbolHandle, setter: bool) -> Option<SymbolHandle> {
        let SymbolHandle::Callable(c) = symbol else { return None };
        let accessors = CallableSymbol::new(c).data().accessors.get()?;
        (if setter { accessors.setter } else { accessors.getter }).map(|s| SymbolHandle::Callable(s.raw()))
    }

    fn value_parameters(&self, symbol: SymbolHandle) -> Vec<api::ParameterInfo> {
        let SymbolHandle::Callable(c) = symbol else { return Vec::new() };
        // Lambdas: the parameters of the resolved declaration, including an implicit `it`.
        if let (CallableKind::AnonymousFunction, Origin::Local { file, body, decl, .. }) = (CallableSymbol::new(c).kind(), CallableSymbol::new(c).data().origin) {
            let Some(b) = self.phase.resolved(file, body) else { return Vec::new() };
            let ktrs_sema::hir::DeclKind::AnonymousFunction(af) = &b.arena.decl(decl).kind else { return Vec::new() };
            return af
                .value_parameters
                .iter()
                .filter_map(|p| {
                    let Some(Some(LocalSymbol::Callable(ps))) = b.decl_symbols.get(p.idx()) else { return None };
                    let ty = ps.data().return_type.get().copied()?;
                    Some(api::ParameterInfo {
                        name: b.arena.decl(*p).name.as_str().to_owned(),
                        ty: th(ty),
                        vararg_element: None,
                        has_default_value: false,
                        is_noinline: false,
                        is_crossinline: false,
                        symbol: Some(SymbolHandle::Callable(ps.raw())),
                    })
                })
                .collect();
        }
        let Some(sig) = CallableSymbol::new(c).data().signature.get() else { return Vec::new() };
        sig.value_parameters
            .iter()
            .map(|p| api::ParameterInfo {
                name: p.name.as_str().to_owned(),
                ty: th(p.ty),
                vararg_element: p.vararg_element.map(th),
                has_default_value: p.has_default,
                is_noinline: p.is_noinline,
                is_crossinline: p.is_crossinline,
                symbol: p.symbol.map(|s| SymbolHandle::Callable(s.raw())),
            })
            .collect()
    }

    fn return_type(&self, symbol: SymbolHandle) -> Option<TypeHandle> {
        match symbol {
            SymbolHandle::Callable(c) => {
                let c = CallableSymbol::new(c);
                match c.data().return_type.get() {
                    Some(t) => Some(th(*t)),
                    None => Some(th(crate::body::implicit::return_type(self.phase, c))),
                }
            }
            SymbolHandle::Class(c) => Some(th(crate::member_scopes::default_type(ClassSymbol::new(c)))),
            SymbolHandle::TypeParameter(p) => Some(th(TypeId::type_parameter(TypeParamId::new(p), false))),
        }
    }

    fn receiver_type(&self, symbol: SymbolHandle) -> Option<TypeHandle> {
        let SymbolHandle::Callable(c) = symbol else { return None };
        CallableSymbol::new(c).data().signature.get().and_then(|s| s.receiver).map(th)
    }

    fn type_parameters(&self, symbol: SymbolHandle) -> Vec<SymbolHandle> {
        let params: &[TypeParamId] = match symbol {
            SymbolHandle::Callable(c) => &CallableSymbol::new(c).data().type_parameters,
            SymbolHandle::Class(c) => &ClassSymbol::new(c).data().type_parameters,
            SymbolHandle::TypeParameter(_) => &[],
        };
        params.iter().map(|p| SymbolHandle::TypeParameter(p.raw())).collect()
    }

    fn annotations(&self, symbol: SymbolHandle) -> Vec<api::AnnotationInfo> {
        let annotations = match symbol {
            SymbolHandle::Callable(c) => CallableSymbol::new(c).data().annotations.get(),
            SymbolHandle::Class(c) => ClassSymbol::new(c).data().annotations.get(),
            SymbolHandle::TypeParameter(p) => TypeParamId::new(p).data().annotations.get(),
        };
        annotations.map(|a| a.iter().map(|x| self.convert_annotation(x)).collect()).unwrap_or_default()
    }

    fn overridden(&self, symbol: SymbolHandle) -> Vec<SymbolHandle> {
        let SymbolHandle::Callable(c) = symbol else { return Vec::new() };
        let c = CallableSymbol::new(c);
        let Some(class) = c.data().dispatch_class.and_then(|id| self.class_symbol(id)) else { return Vec::new() };
        if !matches!(c.kind(), CallableKind::Function | CallableKind::Property) {
            return Vec::new();
        }
        let scope = self.phase.scope_session(self.session).unsubstituted_scope(class);
        let direct = crate::member_scopes::get_direct_overridden_safe(scope, c);
        let mut out: Vec<SymbolHandle> = Vec::new();
        for s in direct {
            let unwrapped: Vec<CallableSymbol> = if crate::member_scopes::is_intersection_override(s) {
                s.data().intersections.to_vec()
            } else {
                vec![crate::member_scopes::unwrap_substitution_overrides(s)]
            };
            for u in unwrapped {
                let h = SymbolHandle::Callable(crate::member_scopes::unwrap_substitution_overrides(u).raw());
                if !out.contains(&h) {
                    out.push(h);
                }
            }
        }
        out
    }

    fn supertypes(&self, class: SymbolHandle) -> Vec<TypeHandle> {
        let SymbolHandle::Class(c) = class else { return Vec::new() };
        ClassSymbol::new(c).data().supertypes.get().map(|s| s.iter().map(|t| th(*t)).collect()).unwrap_or_default()
    }

    fn declaration_node(&self, symbol: SymbolHandle) -> Option<NodeId> {
        match symbol {
            SymbolHandle::Callable(c) => self.file_tree_node(CallableSymbol::new(c).data().origin),
            SymbolHandle::Class(c) => self.file_tree_node(ClassSymbol::new(c).data().origin),
            SymbolHandle::TypeParameter(_) => None,
        }
    }

    fn inspect_declaration(&self, symbol: SymbolHandle, visitor: &mut dyn FnMut(&SyntaxTree, NodeId, api::Semantic<'_>)) -> bool {
        if let Some(node) = self.declaration_node(symbol) {
            visitor(self.tree, node, api::Semantic::new(self));
            return true;
        }
        let origin = match symbol {
            SymbolHandle::Callable(c) => CallableSymbol::new(c).data().origin,
            SymbolHandle::Class(c) => ClassSymbol::new(c).data().origin,
            SymbolHandle::TypeParameter(_) => return false,
        };
        let file = match origin {
            Origin::Source { file, .. } | Origin::Local { file, .. } => file,
            _ => return false,
        };
        let Some(lookup) = &self.source_trees else { return false };
        let Some(tree) = lookup(file.raw()) else { return false };
        let mut semantic = FileSemantic::new(self.phase, file, tree, Vec::new());
        semantic.source_trees = self.source_trees.clone();
        let Some(node) = semantic.declaration_node(symbol) else { return false };
        visitor(tree, node, api::Semantic::new(&semantic));
        true
    }

    fn declared_members(&self, class: SymbolHandle) -> Vec<SymbolHandle> {
        let SymbolHandle::Class(c) = class else { return Vec::new() };
        let Some(m) = ClassSymbol::new(c).data().members.get() else { return Vec::new() };
        let mut out: Vec<SymbolHandle> = m.constructors.iter().map(|s| SymbolHandle::Callable(s.raw())).collect();
        let mut callables: Vec<CallableSymbol> = m.callables.values().flatten().copied().chain(m.static_callables.values().flatten().copied()).collect();
        callables.sort();
        out.extend(callables.into_iter().map(|s| SymbolHandle::Callable(s.raw())));
        let mut nested: Vec<ClassId> = m.classifiers.values().copied().collect();
        nested.sort_by_key(|c| c.as_string());
        out.extend(nested.into_iter().filter_map(|id| self.class_symbol(id)).map(|s| SymbolHandle::Class(s.raw())));
        out
    }

    fn member_scope_callables(&self, class: SymbolHandle) -> Vec<SymbolHandle> {
        let SymbolHandle::Class(c) = class else { return Vec::new() };
        let scope = self.phase.scope_session(self.session).unsubstituted_scope(ClassSymbol::new(c));
        let mut names: Vec<Name> = scope.callable_names().iter().copied().collect();
        names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let mut out = Vec::new();
        for n in names {
            scope.process_functions_by_name(n, &mut |f| out.push(SymbolHandle::Callable(f.raw())));
            scope.process_properties_by_name(n, &mut |p| out.push(SymbolHandle::Callable(p.raw())));
        }
        out
    }
}
