//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/dfa/FirLocalVariableAssignmentAnalyzer.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! The syntactic `MiniCfgBuilder` walks the raw HIR (raw FIR equivalent) of the root declaration.
//! Upstream it walks the FIR tree as it is when first needed, i.e. partially resolved; the only
//! observable difference is `x++`/`x--`: resolved FIR has a desugared assignment marked
//! `DesugaredIncrementOrDecrement` (an operator assignment) while raw FIR has a
//! `FirIncrementDecrementExpression` that records nothing. The build is triggered on entering
//! the first nested declaration, loop or call with lambda arguments (whose receiver and
//! arguments are not resolved yet), and resolution follows the source order, so ktrs records an
//! increment as an operator assignment when its syntax node precedes the trigger's (node ids are
//! in preorder) and records nothing otherwise: `x++` in a lambda leaves smart casts of `x`
//! stable, as in kotlinc.
//!
//! Assignment sets are shared between scopes exactly like upstream (`VariableAssignments.copy()`
//! copies the map but shares the sets), hence `Rc<RefCell<..>>`.

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxBuildHasher, FxHashMap};

use ktrs_sema::hir::{ArgumentKind, BodyId, Code, DeclId, DeclKind, Desugaring, ExprId, ExprKind, HirFile, Reference, Src, SrcKind, Stmt};
use ktrs_sema::name::Name;
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};
use ktrs_sema::types::TypeId;

use super::cfg::builder::hir_decl;
use super::host::{DeclKey, LoopKey};

/// Fork keys: `FirBasedSymbol<*> | FirLoop`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ForkKey {
    Decl(DeclKey),
    Loop(LoopKey),
}

type AssignmentId = u32;

struct Assignment {
    operator_assignment: bool,
    ty: Option<TypeId>,
}

/// `VariableAssignments`.
#[derive(Clone, Default)]
struct VariableAssignments {
    assignments: IndexMap<DeclKey, Rc<RefCell<IndexSet<AssignmentId, FxBuildHasher>>>, FxBuildHasher>,
}

impl VariableAssignments {
    fn get(&self, p: DeclKey) -> Option<Vec<AssignmentId>> {
        self.assignments.get(&p).map(|s| s.borrow().iter().copied().collect())
    }
    fn add(&mut self, p: DeclKey, a: AssignmentId) -> bool {
        self.assignments.entry(p).or_default().borrow_mut().insert(a)
    }
    /// `copy()`: the sets are shared.
    fn copy(&self) -> VariableAssignments {
        self.clone()
    }
    fn merge(&mut self, other: Option<&VariableAssignments>) -> bool {
        let Some(other) = other else { return false };
        if other.assignments.is_empty() {
            return false;
        }
        let mut modified = false;
        for (p, values) in &other.assignments {
            let values: Vec<AssignmentId> = values.borrow().iter().copied().collect();
            let set = self.assignments.entry(*p).or_default();
            if Rc::ptr_eq(set, other.assignments.get(p).unwrap()) {
                continue;
            }
            let mut set = set.borrow_mut();
            for v in values {
                modified |= set.insert(v);
            }
        }
        modified
    }
    fn retain(&mut self, properties: &IndexSet<DeclKey, FxBuildHasher>) {
        self.assignments.retain(|k, _| properties.contains(k));
    }
    fn get_assigned_properties(&self, arena: &[Assignment]) -> Vec<DeclKey> {
        self.assignments
            .iter()
            .filter(|(_, v)| v.borrow().iter().any(|a| !arena[*a as usize].operator_assignment))
            .map(|(k, _)| *k)
            .collect()
    }
    /// A deep copy (no sharing), used to freeze mini-flow state.
    fn deep_copy(&self) -> VariableAssignments {
        VariableAssignments {
            assignments: self.assignments.iter().map(|(k, v)| (*k, Rc::new(RefCell::new(v.borrow().clone())))).collect(),
        }
    }
}

/// `Fork`.
struct Fork {
    assigned_later: VariableAssignments,
    assigned_inside: VariableAssignments,
}

/// `FirLocalVariableAssignmentAnalyzer`.
#[derive(Default)]
pub struct LocalVariableAssignmentAnalyzer {
    root: Option<DeclKey>,
    assigned_by_declaration: Option<FxHashMap<ForkKey, Rc<Fork>>>,
    variable_assignments: Option<FxHashMap<DeclKey, Vec<AssignmentId>>>,
    assignment_arena: Vec<Assignment>,
    scopes: Vec<(Option<Rc<Fork>>, VariableAssignments)>,
    /// Lambdas of calls being resolved: fork → data-flow only.
    postponed_lambdas: Vec<Vec<(Rc<Fork>, bool)>>,
}

impl LocalVariableAssignmentAnalyzer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `isUnstableInCurrentScope(declaration, types)`: `declaration` must be a local `var`
    /// (callers check `isEffectivelyLocal && isVar`).
    pub fn is_unstable_in_current_scope(&self, ctx: TypeContext<'_>, property: DeclKey, types: Option<&[TypeId]>) -> bool {
        if self.assigned_by_declaration.is_none() {
            return false;
        }
        let Some((_, top)) = self.scopes.last() else { return false };
        !self.all_assignments_preserve_type(ctx, top.get(property), types)
            || self.postponed_lambdas.iter().any(|lambdas| lambdas.iter().any(|(l, data_flow_only)| *data_flow_only && l.assigned_inside.assignments.contains_key(&property)))
    }

    fn all_assignments_preserve_type(&self, ctx: TypeContext<'_>, assignments: Option<Vec<AssignmentId>>, types: Option<&[TypeId]>) -> bool {
        let Some(assignments) = assignments.filter(|a| !a.is_empty()) else { return true };
        let Some(types) = types else { return false };
        assignments.iter().all(|a| self.assignment_arena[*a as usize].ty.is_some())
            && assignments.iter().all(|a| {
                let t = self.assignment_arena[*a as usize].ty.unwrap();
                types.iter().all(|u| AbstractTypeChecker::is_subtype_of_ctx(ctx, t, *u, false))
            })
    }

    /// `trigger`: the syntax node whose resolution starts when the info is first needed.
    fn get_info_for_declaration(&mut self, file: &HirFile, key: ForkKey, trigger: Src) -> Option<Rc<Fork>> {
        let root = self.root?;
        if ForkKey::Decl(root) == key {
            return None;
        }
        self.build_info_for_root(file, root, trigger);
        self.assigned_by_declaration.as_ref().unwrap().get(&key).cloned()
    }

    fn build_info_for_root(&mut self, file: &HirFile, root: DeclKey, trigger: Src) {
        if self.assigned_by_declaration.is_some() {
            return;
        }
        let mut b = MiniCfgBuilder::new(file, &mut self.assignment_arena, trigger);
        b.visit_root(root);
        let MiniCfgBuilder { flows, forks, assignments, .. } = b;
        let forks = forks
            .into_iter()
            .map(|(k, (flow, inside))| (k, Rc::new(Fork { assigned_later: flows[flow].assigned_later.deep_copy(), assigned_inside: inside })))
            .collect();
        self.assigned_by_declaration = Some(forks);
        self.variable_assignments = Some(assignments);
    }

    fn enter_scope(&mut self, file: &HirFile, key: ForkKey, evaluated_in_place: bool) {
        let trigger = match key {
            ForkKey::Decl(d) => hir_decl(file, d).source.node,
            ForkKey::Loop(l) => file.body(l.body).expr(l.expr).source.node,
        };
        let current = self.get_info_for_declaration(file, key, trigger);
        let mut prohibit_in_this_scope = self.scopes.last().expect("no scope").1.copy();
        if !evaluated_in_place {
            for (outer_info, prohibit_in_outer) in self.scopes.iter_mut().rev() {
                // The callable may be stored and called later: accesses of variables it touches are
                // no longer smartcastable, and writes outside invalidate smart casts inside it.
                prohibit_in_outer.merge(current.as_ref().map(|c| &c.assigned_inside));
                prohibit_in_this_scope.merge(outer_info.as_ref().map(|c| &c.assigned_later));
            }
            // The new scope is pushed after iterating; upstream pushes first and `scopes.all()`
            // includes the new scope itself (merging its own `assignedInside`/`assignedLater`).
            prohibit_in_this_scope.merge(current.as_ref().map(|c| &c.assigned_inside));
            prohibit_in_this_scope.merge(current.as_ref().map(|c| &c.assigned_later));
        }
        self.scopes.push((current, prohibit_in_this_scope));
    }

    /// `enterFunction`: properties declared outside and assigned inside.
    pub fn enter_function(&mut self, file: &HirFile, function: DeclKey, is_anonymous_in_place: bool) -> Vec<DeclKey> {
        if self.root.is_none() {
            self.root = Some(function);
            self.scopes.push((None, VariableAssignments::default()));
            return Vec::new();
        }
        self.enter_scope(file, ForkKey::Decl(function), is_anonymous_in_place);
        let info = self.scopes.last().unwrap().0.clone();
        let mut to_merge = Vec::new();
        for concurrent in &self.postponed_lambdas {
            for (other, data_flow_only) in concurrent {
                if !data_flow_only && !info.as_ref().is_some_and(|i| Rc::ptr_eq(i, other)) {
                    to_merge.push(other.clone());
                }
            }
        }
        let top = &mut self.scopes.last_mut().unwrap().1;
        for o in to_merge {
            top.merge(Some(&o.assigned_inside));
        }
        info.map(|i| i.assigned_inside.get_assigned_properties(&self.assignment_arena)).unwrap_or_default()
    }

    pub fn exit_function(&mut self) {
        self.scopes.pop();
        if self.scopes.is_empty() {
            self.root = None;
            self.assigned_by_declaration = None;
            self.variable_assignments = None;
        }
    }

    pub fn enter_anonymous_initializer(&mut self, init: DeclKey) {
        if self.root.is_some() {
            return;
        }
        self.root = Some(init);
        self.scopes.push((None, VariableAssignments::default()));
    }

    pub fn exit_anonymous_initializer(&mut self, init: DeclKey) {
        if self.root == Some(init) {
            self.root = None;
            self.scopes.pop();
            self.assigned_by_declaration = None;
            self.variable_assignments = None;
        }
    }

    pub fn enter_class(&mut self, file: &HirFile, class: DeclKey, is_anonymous_object: bool) {
        if self.root.is_none() {
            return;
        }
        self.enter_scope(file, ForkKey::Decl(class), is_anonymous_object);
        if is_anonymous_object {
            if let Some(info) = self.scopes.last().unwrap().0.clone() {
                // Assignments in initializers and methods invalidate smart casts in other members.
                self.scopes.last_mut().unwrap().1.merge(Some(&info.assigned_inside));
            }
        }
    }

    pub fn exit_class(&mut self) {
        if self.root.is_none() {
            return;
        }
        self.scopes.pop();
    }

    /// `call`: the call's syntax node (its explicit receiver and arguments are resolved after).
    pub fn enter_function_call(&mut self, file: &HirFile, call: Src, lambda_args: &[DeclKey]) {
        if self.root.is_none() {
            return;
        }
        let mut level = Vec::new();
        for l in lambda_args {
            if let Some(f) = self.get_info_for_declaration(file, ForkKey::Decl(*l), call) {
                if !level.iter().any(|(x, _): &(Rc<Fork>, bool)| Rc::ptr_eq(x, &f)) {
                    level.push((f, false));
                }
            }
        }
        self.postponed_lambdas.push(level);
    }

    pub fn exit_function_call(&mut self, call_completed: bool) {
        if self.root.is_none() {
            return;
        }
        let lambdas = self.postponed_lambdas.pop().expect("postponed lambdas level");
        if !call_completed {
            let Some(top) = self.postponed_lambdas.last_mut() else { return };
            for (l, _) in lambdas {
                match top.iter_mut().find(|(x, _)| Rc::ptr_eq(x, &l)) {
                    Some(e) => e.1 = true,
                    None => top.push((l, true)),
                }
            }
        }
    }

    /// `enterLoop`: properties declared before the loop that are assigned inside it.
    pub fn enter_loop(&mut self, file: &HirFile, loop_: LoopKey) -> Vec<DeclKey> {
        if self.root.is_none() {
            return Vec::new();
        }
        self.enter_scope(file, ForkKey::Loop(loop_), true);
        self.scopes.last().unwrap().0.as_ref().map(|i| i.assigned_inside.get_assigned_properties(&self.assignment_arena)).unwrap_or_default()
    }

    /// `exitLoop`.
    pub fn exit_loop(&mut self) -> Vec<DeclKey> {
        if self.root.is_none() {
            return Vec::new();
        }
        let (info, _) = self.scopes.pop().expect("loop scope");
        info.map(|i| i.assigned_inside.get_assigned_properties(&self.assignment_arena)).unwrap_or_default()
    }

    /// `visitAssignment`: records the type of the first not yet resolved assignment
    /// (`assignment`: the assignment's syntax node).
    pub fn visit_assignment(&mut self, file: &HirFile, assignment: Src, property: DeclKey, ty: TypeId) {
        let Some(root) = self.root else { return };
        self.build_info_for_root(file, root, assignment);
        let Some(list) = self.variable_assignments.as_ref().and_then(|m| m.get(&property)) else { return };
        if let Some(a) = list.iter().find(|a| self.assignment_arena[**a as usize].ty.is_none()) {
            self.assignment_arena[*a as usize].ty = Some(ty);
        }
    }
}

// ------------------------------------------------------------------------------- MiniCfgBuilder

struct MiniFlow {
    parents: Vec<usize>,
    assigned_later: VariableAssignments,
}

struct MiniCfgBuilder<'a> {
    file: &'a HirFile,
    arena: &'a mut Vec<Assignment>,
    flows: Vec<MiniFlow>,
    flow: usize,
    variable_declarations: Vec<FxHashMap<Name, DeclKey>>,
    assignments: FxHashMap<DeclKey, Vec<AssignmentId>>,
    /// fork key → (flow whose `assignedLater` is the fork's, assignedInside).
    forks: FxHashMap<ForkKey, (usize, VariableAssignments)>,
    /// The node whose resolution triggered the build: increments from it on are still raw.
    raw_from: Src,
}

impl<'a> MiniCfgBuilder<'a> {
    fn new(file: &'a HirFile, arena: &'a mut Vec<Assignment>, raw_from: Src) -> Self {
        MiniCfgBuilder {
            file,
            arena,
            flows: vec![MiniFlow { parents: Vec::new(), assigned_later: VariableAssignments::default() }],
            flow: 0,
            variable_declarations: vec![FxHashMap::default()],
            assignments: FxHashMap::default(),
            forks: FxHashMap::default(),
            raw_from,
        }
    }

    fn new_flow(&mut self, parents: Vec<usize>) -> usize {
        self.flows.push(MiniFlow { parents, assigned_later: VariableAssignments::default() });
        self.flows.len() - 1
    }

    fn visit_root(&mut self, root: DeclKey) {
        self.visit_decl_children(root);
    }

    /// `visitElementWithLexicalScope`: detach the flow so that variables declared inside do not leak.
    fn visit_with_lexical_scope(&mut self, f: &mut dyn FnMut(&mut Self)) -> VariableAssignments {
        let flow = self.new_flow(Vec::new());
        let mut free: IndexSet<DeclKey, FxBuildHasher> = IndexSet::default();
        for scope in &self.variable_declarations {
            free.extend(scope.values().copied());
        }
        self.flow = flow;
        f(self);
        let mut a = self.flows[flow].assigned_later.copy();
        a.retain(&free);
        a
    }

    fn visit_local_declaration(&mut self, d: DeclKey) {
        let flow = self.flow;
        let inside = self.visit_with_lexical_scope(&mut |s| s.visit_decl_children(d));
        self.record_assignments(flow, &inside);
        let forked = self.new_flow(vec![flow]);
        self.flow = forked;
        self.forks.insert(ForkKey::Decl(d), (forked, inside));
    }

    fn join(&mut self, mut flows: Vec<usize>) -> usize {
        flows.dedup();
        let mut unique = Vec::new();
        for f in flows {
            if !unique.contains(&f) {
                unique.push(f);
            }
        }
        if unique.len() == 1 {
            unique[0]
        } else {
            self.new_flow(unique)
        }
    }

    fn record_assignment(&mut self, flow: usize, property: DeclKey, a: AssignmentId) {
        if !self.flows[flow].assigned_later.add(property, a) {
            return;
        }
        let parents = self.flows[flow].parents.clone();
        for p in parents {
            self.record_assignment(p, property, a);
        }
    }

    fn record_assignments(&mut self, flow: usize, properties: &VariableAssignments) {
        if !self.flows[flow].assigned_later.merge(Some(properties)) {
            return;
        }
        let parents = self.flows[flow].parents.clone();
        for p in parents {
            self.record_assignments(p, properties);
        }
    }

    fn record_assignment_by_reference(&mut self, reference: &Reference, operator_assignment: bool) {
        // `(reference as? FirNamedReference)?.name`
        let name = match reference {
            Reference::Named { name, .. }
            | Reference::Resolved { name, .. }
            | Reference::WithCandidate { name, .. }
            | Reference::ResolvedNamed { name, .. }
            | Reference::ConeError { name, .. } => *name,
            Reference::ResolvedError(e) => e.name,
            Reference::Error { name: Some(name), .. } => *name,
            _ => return,
        };
        let Some(property) = self.variable_declarations.iter().rev().find_map(|s| s.get(&name).copied()) else { return };
        let id = self.arena.len() as AssignmentId;
        self.arena.push(Assignment { operator_assignment, ty: None });
        self.assignments.entry(property).or_default().push(id);
        self.record_assignment(self.flow, property, id);
    }

    // ------------------------------------------------------------------ declarations

    fn visit_decl(&mut self, d: DeclKey) {
        let decl = hir_decl(self.file, d);
        match &decl.kind {
            DeclKind::AnonymousInitializer { .. } | DeclKind::AnonymousFunction(_) | DeclKind::Class(_) | DeclKind::AnonymousObject(_) => {
                self.visit_local_declaration(d)
            }
            DeclKind::Function(_) => self.visit_local_declaration(d),
            DeclKind::Property(p) => {
                let is_local = p.is_local;
                self.visit_decl_children(d);
                if is_local {
                    self.variable_declarations.last_mut().unwrap().insert(decl.name, d);
                }
            }
            _ => self.visit_decl_children(d),
        }
    }

    fn visit_code(&mut self, c: Code) {
        self.visit_expr(c.body, c.root);
    }

    /// `acceptChildren` of a declaration.
    fn visit_decl_children(&mut self, d: DeclKey) {
        let decl = hir_decl(self.file, d);
        let member = |id: DeclId| DeclKey { body: d.body, decl: id };
        match &decl.kind {
            DeclKind::Class(c) | DeclKind::AnonymousObject(c) => {
                for m in c.declarations.clone() {
                    self.visit_decl(member(m));
                }
            }
            DeclKind::Function(f) => {
                for p in f.value_parameters.clone() {
                    self.visit_decl(member(p));
                }
                if let Some(b) = f.body {
                    self.visit_code(b);
                }
            }
            DeclKind::Constructor(c) => {
                for p in c.value_parameters.clone() {
                    self.visit_decl(member(p));
                }
                if let Some(dc) = c.delegated_call {
                    self.visit_code(dc);
                }
                if let Some(b) = c.body {
                    self.visit_code(b);
                }
            }
            DeclKind::Property(p) => {
                let (init, delegate, getter, setter, bf) = (p.initializer, p.delegate, p.getter, p.setter, p.backing_field);
                if let Some(i) = init {
                    self.visit_code(i);
                }
                if let Some(dl) = delegate {
                    self.visit_code(dl);
                }
                for a in [getter, setter, bf].into_iter().flatten() {
                    self.visit_decl(member(a));
                }
            }
            DeclKind::PropertyAccessor(a) => {
                for p in a.value_parameters.clone() {
                    self.visit_decl(member(p));
                }
                if let Some(b) = a.body {
                    self.visit_code(b);
                }
            }
            DeclKind::BackingField { initializer, .. } => {
                if let Some(i) = initializer {
                    self.visit_code(*i);
                }
            }
            DeclKind::Field { initializer, .. } => self.visit_code(*initializer),
            DeclKind::ValueParameter(p) => {
                if let Some(dv) = p.default_value {
                    self.visit_code(dv);
                }
            }
            DeclKind::EnumEntry { initializer, .. } => {
                if let Some(i) = initializer {
                    self.visit_code(*i);
                }
            }
            DeclKind::AnonymousInitializer { body } => {
                if let Some(b) = body {
                    self.visit_code(*b);
                }
            }
            DeclKind::AnonymousFunction(f) => {
                for p in f.value_parameters.clone() {
                    self.visit_decl(member(p));
                }
                if let Some(b) = f.body {
                    self.visit_code(b);
                }
            }
            DeclKind::TypeAlias { .. } | DeclKind::TypeParameter(_) | DeclKind::DanglingModifierList { .. } => {}
        }
    }

    // ------------------------------------------------------------------ expressions

    fn visit_expr(&mut self, b: BodyId, e: ExprId) {
        let file = self.file;
        let expr = file.body(b).expr(e);
        let decl_key = |d: DeclId| DeclKey { body: Some(b), decl: d };
        match &expr.kind {
            ExprKind::Literal { .. }
            | ExprKind::WhenSubject { .. }
            | ExprKind::ElseIfTrue
            | ExprKind::Break { .. }
            | ExprKind::Continue { .. }
            | ExprKind::CheckedSafeCallSubject { .. }
            | ExprKind::ResolvedQualifier(_)
            | ExprKind::DesugaredAssignmentValueReference { .. }
            | ExprKind::Unit
            | ExprKind::Stub
            | ExprKind::AnnotationCall { .. } => {}
            ExprKind::StringConcatenation { arguments, .. } => arguments.iter().for_each(|a| self.visit_expr(b, *a)),
            ExprKind::QualifiedAccess { explicit_receiver, .. } | ExprKind::CallableReference { explicit_receiver, .. } => {
                if let Some(r) = explicit_receiver {
                    self.visit_expr(b, *r);
                }
            }
            ExprKind::Call { explicit_receiver, arguments, resolved, .. } => {
                // Implicit dispatch/extension receivers (`this`) contain no assignments.
                if let Some(r) = explicit_receiver {
                    self.visit_expr(b, *r);
                }
                // Delay processing of lambda args: lambda bodies are evaluated after all arguments.
                // Raw argument lists wrap named/spread arguments (not `FirAnonymousFunctionExpression`).
                let args: Vec<(ExprId, bool)> = match resolved.as_ref().and_then(|r| r.argument_mapping.as_ref()) {
                    Some(mapping) => mapping.iter().map(|m| (m.expr, true)).collect(),
                    None => arguments.iter().map(|a| (a.expr, matches!(a.kind, ArgumentKind::Positional | ArgumentKind::TrailingLambda))).collect(),
                };
                let is_postponed = |(x, direct): &(ExprId, bool)| *direct && matches!(file.body(b).expr(*x).kind, ExprKind::AnonymousFunction(_));
                for a in args.iter().filter(|a| !is_postponed(a)) {
                    self.visit_expr(b, a.0);
                }
                for a in args.iter().filter(|a| is_postponed(a)) {
                    self.visit_expr(b, a.0);
                }
            }
            ExprKind::SmartCast { original, .. } => self.visit_expr(b, *original),
            ExprKind::VarargArguments { arguments, .. } => arguments.iter().for_each(|x| self.visit_expr(b, *x)),
            ExprKind::FunctionTypeConversion { expression, .. } => self.visit_expr(b, *expression),
            ExprKind::IntegerLiteralOperatorCall { call } => self.visit_expr(b, *call),
            ExprKind::ResolvedReifiedParameterReference { .. } | ExprKind::InaccessibleReceiver { .. } => {}
            ExprKind::ComponentCall { receiver, .. } => self.visit_expr(b, *receiver),
            ExprKind::Block { statements } => {
                self.variable_declarations.push(FxHashMap::default());
                for s in statements {
                    match s {
                        Stmt::Expr(x) => self.visit_expr(b, *x),
                        Stmt::Decl(d) => self.visit_decl(decl_key(*d)),
                    }
                }
                self.variable_declarations.pop();
            }
            ExprKind::When { subject_variable, branches, .. } => {
                if let Some(s) = subject_variable {
                    self.visit_decl(decl_key(*s));
                }
                let flow = self.flow;
                let mut results = vec![flow];
                for br in branches {
                    self.flow = flow;
                    self.visit_expr(b, br.condition);
                    self.visit_expr(b, br.result);
                    results.push(self.flow);
                }
                self.flow = self.join(results);
            }
            ExprKind::Try { block, catches, finally } => {
                self.visit_expr(b, *block);
                let flow = self.flow;
                let mut results = vec![flow];
                for c in catches {
                    self.flow = flow;
                    self.visit_decl(decl_key(c.parameter));
                    self.visit_expr(b, c.block);
                    results.push(self.flow);
                }
                self.flow = self.join(results);
                if let Some(f) = finally {
                    self.visit_expr(b, *f);
                }
            }
            ExprKind::While { condition, block, .. } | ExprKind::DoWhile { condition, block, .. } => {
                let (first, second) = if matches!(expr.kind, ExprKind::While { .. }) { (*condition, *block) } else { (*block, *condition) };
                let entry = self.flow;
                let inside = self.visit_with_lexical_scope(&mut |s| {
                    s.visit_expr(b, first);
                    s.visit_expr(b, second);
                });
                self.record_assignments(entry, &inside);
                // All forks in the loop should have the same set of variables assigned later.
                let current = self.flow;
                self.record_assignments(current, &inside);
                let forked = self.new_flow(vec![entry]);
                self.flow = forked;
                self.forks.insert(ForkKey::Loop(LoopKey { body: b, expr: e }), (forked, inside));
            }
            ExprKind::Return { result, .. } => self.visit_expr(b, *result),
            ExprKind::Throw { exception } => self.visit_expr(b, *exception),
            ExprKind::Assignment { lvalue, rvalue } => {
                self.visit_expr(b, *lvalue);
                self.visit_expr(b, *rvalue);
                if let ExprKind::QualifiedAccess { callee, explicit_receiver: None, .. } = &file.body(b).expr(*lvalue).kind {
                    let operator = matches!(expr.source.kind, SrcKind::Desugared(Desugaring::DesugaredIncrementOrDecrement { .. }));
                    self.record_assignment_by_reference(callee, operator);
                }
            }
            ExprKind::AugmentedAssignment { lhs, rhs, .. } => {
                self.visit_expr(b, *lhs);
                self.visit_expr(b, *rhs);
                if let ExprKind::QualifiedAccess { callee, explicit_receiver: None, .. } = &file.body(b).expr(*lhs).kind {
                    self.record_assignment_by_reference(callee, true);
                }
            }
            ExprKind::IndexedAccessAugmentedAssignment { lhs_get_call, rhs, .. } => {
                self.visit_expr(b, *lhs_get_call);
                self.visit_expr(b, *rhs);
            }
            ExprKind::IncrementDecrement { expression, .. } => {
                self.visit_expr(b, *expression);
                let resolved = expr.source.node.0 < self.raw_from.0;
                if let (true, ExprKind::QualifiedAccess { callee, explicit_receiver: None, .. }) = (resolved, &file.body(b).expr(*expression).kind) {
                    self.record_assignment_by_reference(callee, true);
                }
            }
            ExprKind::TypeOperator { argument, .. } => self.visit_expr(b, *argument),
            ExprKind::Equality { left, right, .. } | ExprKind::BooleanOperator { left, right, .. } => {
                self.visit_expr(b, *left);
                self.visit_expr(b, *right);
            }
            ExprKind::Comparison { compare_to_call, .. } => self.visit_expr(b, *compare_to_call),
            ExprKind::Elvis { lhs, rhs } => {
                self.visit_expr(b, *lhs);
                self.visit_expr(b, *rhs);
            }
            ExprKind::SafeCall { receiver, selector, .. } => {
                self.visit_expr(b, *receiver);
                self.visit_expr(b, *selector);
            }
            ExprKind::CheckNotNull { argument } | ExprKind::GetClass { argument } => self.visit_expr(b, *argument),
            ExprKind::AnonymousFunction(d) | ExprKind::AnonymousObject(d) => self.visit_decl(decl_key(*d)),
            ExprKind::CollectionLiteral { elements } => elements.iter().for_each(|x| self.visit_expr(b, *x)),
            ExprKind::DelegatedConstructorCall { arguments, .. } => arguments.iter().for_each(|a| self.visit_expr(b, a.expr)),
            ExprKind::MultiDelegatedConstructorCall { calls } => calls.iter().for_each(|x| self.visit_expr(b, *x)),
            // Only visit `expression`: `provideDelegateCall` contains it again.
            ExprKind::WrappedDelegate { expression, .. } => self.visit_expr(b, *expression),
            ExprKind::QualifiedErrorAccess { receiver, selector, .. } => {
                self.visit_expr(b, *receiver);
                self.visit_expr(b, *selector);
            }
            ExprKind::Error { expression, non_expression, .. } => {
                if let Some(x) = expression {
                    self.visit_expr(b, *x);
                }
                match non_expression {
                    Some(Stmt::Expr(x)) => self.visit_expr(b, *x),
                    Some(Stmt::Decl(d)) => self.visit_decl(decl_key(*d)),
                    None => {}
                }
            }
        }
    }
}
