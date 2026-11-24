//! The resolved model of a file for lint rules (`requires_types`): expression types and resolved
//! call targets by CST node, plus traversal of resolved bodies (the reachable part of an arena:
//! nodes replaced during resolution are skipped).

use std::sync::Arc;

use rustc_hash::FxHashMap;

use ktrs_sema::hir::{Body, Decl, DeclKind, ExprId, ExprKind, FileId, Reference, ResolvedSymbol, Src, Stmt};
use ktrs_sema::types::TypeId;

use super::{BodyPhase, ResolvedBody};

/// Calls `f` for every child expression of a node (in evaluation order where it matters).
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
        | ExprKind::InaccessibleReceiver { .. } => {}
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
        ExprKind::Call { explicit_receiver, arguments, resolved, callee, .. } => {
            if let Some(r) = explicit_receiver {
                f(*r);
            }
            match resolved.as_deref().and_then(|a| a.argument_mapping.as_ref()) {
                Some(m) => {
                    m.iter().for_each(|a| f(a.expr));
                    // `buildArgumentListForErrorCall`: the argument list of an error call keeps
                    // the arguments mapped to no parameter (passed twice, too many).
                    if matches!(callee, ktrs_sema::hir::Reference::ResolvedError(_) | ktrs_sema::hir::Reference::ConeError { .. } | ktrs_sema::hir::Reference::WithCandidate { error: Some(_), .. }) {
                        arguments.iter().filter(|x| !m.iter().any(|a| a.expr == x.expr)).for_each(|x| f(x.expr));
                    }
                }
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
        ExprKind::While { condition, block, .. } | ExprKind::DoWhile { condition, block, .. } => {
            f(*condition);
            f(*block);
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
        ExprKind::AnnotationCall { .. } => {}
        ExprKind::WrappedDelegate { expression, .. } => f(*expression),
        ExprKind::DesugaredAssignmentValueReference { .. } => {}
        ExprKind::QualifiedErrorAccess { receiver, selector, .. } => {
            f(*receiver);
            f(*selector);
        }
        ExprKind::Error { expression, non_expression, .. } => {
            if let Some(e) = expression {
                f(*e);
            }
            // `nonExpressionElement`: a labeled loop (a statement in FIR).
            if let Some(Stmt::Expr(e)) = non_expression {
                f(*e);
            }
        }
        ExprKind::SmartCast { original, .. } => f(*original),
        ExprKind::VarargArguments { arguments, .. } => arguments.iter().for_each(|e| f(*e)),
        ExprKind::FunctionTypeConversion { expression, .. } => f(*expression),
        ExprKind::IntegerLiteralOperatorCall { call } => f(*call),
    }
}

/// Visits every expression reachable from `root` in a resolved arena, including local
/// declarations (their initializers, bodies, members) and lambda/object bodies.
pub fn walk(arena: &Body, root: ExprId, f: &mut dyn FnMut(ExprId)) {
    walk_with_declarations(arena, root, f, &mut |_| {});
}

/// [`walk`], also calling `on_declaration` for every local declaration below `root` (members,
/// parameters and accessors included).
pub fn walk_with_declarations(arena: &Body, root: ExprId, f: &mut dyn FnMut(ExprId), on_declaration: &mut dyn FnMut(ktrs_sema::hir::DeclId)) {
    let mut stack = vec![root];
    let mut decls: Vec<ktrs_sema::hir::DeclId> = Vec::new();
    while let Some(e) = stack.pop() {
        f(e);
        let expr = arena.expr(e);
        stack.extend(arena.expr_annotations(e).iter().copied());
        match &expr.kind {
            ExprKind::Block { statements } => {
                for s in statements {
                    match s {
                        Stmt::Expr(x) => stack.push(*x),
                        Stmt::Decl(d) => decls.push(*d),
                    }
                }
            }
            ExprKind::AnonymousFunction(d) | ExprKind::AnonymousObject(d) => decls.push(*d),
            ExprKind::When { subject_variable: Some(v), .. } => {
                decls.push(*v);
                for_each_child(&expr.kind, &mut |c| stack.push(c));
            }
            ExprKind::Try { catches, .. } => {
                decls.extend(catches.iter().map(|c| c.parameter));
                for_each_child(&expr.kind, &mut |c| stack.push(c));
            }
            k => for_each_child(k, &mut |c| stack.push(c)),
        }
        while let Some(d) = decls.pop() {
            on_declaration(d);
            decl_codes(arena.decl(d), &mut |code| stack.push(code), &mut |nested| decls.push(nested));
        }
    }
}

/// The code roots and nested declarations of a local declaration.
fn decl_codes(d: &Decl, code: &mut dyn FnMut(ExprId), nested: &mut dyn FnMut(ktrs_sema::hir::DeclId)) {
    d.annotations.iter().for_each(|a| code(*a));
    match &d.kind {
        DeclKind::Class(c) | DeclKind::AnonymousObject(c) => c.declarations.iter().for_each(|m| nested(*m)),
        DeclKind::Function(f) => {
            f.value_parameters.iter().chain(&f.context_parameters).for_each(|p| nested(*p));
            if let Some(b) = f.body {
                code(b.root);
            }
        }
        DeclKind::Constructor(c) => {
            c.value_parameters.iter().for_each(|p| nested(*p));
            if let Some(b) = c.delegated_call {
                code(b.root);
            }
            if let Some(b) = c.body {
                code(b.root);
            }
        }
        DeclKind::Property(p) => {
            if let Some(i) = p.initializer {
                code(i.root);
            }
            if let Some(i) = p.delegate {
                code(i.root);
            }
            for a in p.getter.iter().chain(&p.setter) {
                nested(*a);
            }
        }
        DeclKind::PropertyAccessor(a) => {
            if let Some(b) = a.body {
                code(b.root);
            }
        }
        DeclKind::ValueParameter(v) => {
            if let Some(b) = v.default_value {
                code(b.root);
            }
        }
        DeclKind::AnonymousFunction(f) => {
            if let Some(b) = f.body {
                code(b.root);
            }
        }
        DeclKind::AnonymousInitializer { body: Some(b) } => code(b.root),
        DeclKind::EnumEntry { initializer: Some(i), .. } => code(i.root),
        DeclKind::BackingField { initializer: Some(i), .. } => code(i.root),
        DeclKind::Field { initializer, .. } => code(initializer.root),
        _ => {}
    }
}

/// Resolved expressions of a file by CST node: types and call targets for lint rules.
pub struct FileModel {
    pub file: FileId,
    bodies: Vec<Arc<ResolvedBody>>,
    by_node: FxHashMap<Src, (u32, ExprId)>,
}

impl FileModel {
    pub fn new(phase: &BodyPhase, file: FileId) -> FileModel {
        let bodies: Vec<Arc<ResolvedBody>> = phase.file_results(file).cloned().collect();
        let mut by_node = FxHashMap::default();
        for (i, b) in bodies.iter().enumerate() {
            walk(&b.arena, b.root, &mut |e| {
                let s = b.arena.expr(e).source;
                if s.is_real() {
                    // The outermost node with a source wins (e.g. a smart cast over its original).
                    by_node.entry(s.node).or_insert((i as u32, e));
                }
            });
        }
        FileModel { file, bodies, by_node }
    }

    /// The type of the expression whose CST node is `node`.
    pub fn expression_type(&self, node: Src) -> Option<TypeId> {
        let (b, e) = *self.by_node.get(&node)?;
        self.bodies[b as usize].arena.expr(e).ty
    }

    /// The resolved callee of a call / property access whose CST node is `node`.
    pub fn resolved_symbol(&self, node: Src) -> Option<ResolvedSymbol> {
        let (b, e) = *self.by_node.get(&node)?;
        let arena = &self.bodies[b as usize].arena;
        let mut e = e;
        loop {
            match &arena.expr(e).kind {
                ExprKind::SmartCast { original, .. } | ExprKind::IntegerLiteralOperatorCall { call: original } => e = *original,
                ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } => {
                    return match callee {
                        Reference::ResolvedNamed { symbol, .. } => Some(*symbol),
                        _ => None,
                    };
                }
                _ => return None,
            }
        }
    }
}
