//! Data flow tests driven by hand: each test parses a snippet (for the declarations the graph
//! builder and the assignment analyzer read from HIR) and then makes the `DataFlowAnalyzer` calls
//! body resolution makes for it, in `FirExpressionsResolveTransformer` order, with expression
//! identities, types and callees supplied by a test host.

use std::sync::{Arc, OnceLock};

use rustc_hash::FxHashMap;

use ktrs_sema::hir::{self, BodyId, ClassKind, DeclId, DeclKind, EqualityOperator, ExprKind, FileId, HirFile, Modality, TypeOperator, Visibility};
use ktrs_sema::name::{CallableId, ClassId, FqName, Name};
use ktrs_sema::symbols::{CallableData, CallableKind, CallableSymbol, ClassLikeKind, Origin, SessionId, Status};
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::type_utils::standard_types;
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeContext, TypeEnv};
use ktrs_sema::types::TypeId;

use super::analyzer::{DataFlowAnalyzer, SmartCastStatement};
use super::cfg::builder::LambdaLastStatement;
use super::cfg::render::{render_graphs, root_graphs, CfgRenderHost, RenderOptions};
use super::cfg::{BranchRef, CatchRef, JumpTarget, LoopRef};
use super::contracts::{BooleanExpression, ConstantReference, EffectDeclaration, EventOccurrencesRange, ResolvedContract};
use super::host::*;
use super::variables::SmartcastStability;

// ------------------------------------------------------------------------------ environment

struct Env {
    classes: FxHashMap<ClassId, (ClassInfo, &'static [TypeId])>,
    cache: CorrespondingSupertypesCache,
}

impl TypeEnv for Env {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        self.classes.get(&class).map(|e| e.0)
    }
    fn class_type_parameters(&self, _class: ClassId) -> &'static [ktrs_sema::types::TypeParamId] {
        &[]
    }
    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        self.classes.get(&class).map(|e| e.1)
    }
    fn expand_type_alias(&self, _ty: TypeId) -> Option<TypeId> {
        None
    }
    fn type_parameter_bounds(&self, param: ktrs_sema::types::TypeParamId) -> &'static [TypeId] {
        param.data().bounds.get().map(|b| &b[..]).unwrap_or_else(|| std::slice::from_ref(&standard_types().nullable_any))
    }
    fn supports_feature(&self, feature: LanguageFeature) -> bool {
        feature.is_enabled_by_default(LanguageVersion::KOTLIN_2_3)
    }
    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        &self.cache
    }
}

fn env() -> Env {
    let st = standard_types();
    let any: &'static [TypeId] = Box::leak(Box::new([st.any]));
    let cs = ktrs_sema::class_id!("kotlin/CharSequence");
    let cs_t = TypeId::class(cs, smallvec::SmallVec::new(), false);
    let string_supers: &'static [TypeId] = Box::leak(Box::new([st.any, cs_t]));
    let info = |kind: ClassKind, modality: Modality| ClassInfo {
        like: ClassLikeKind::Class(kind),
        status: Status { visibility: Visibility::Public, modality, flags: 0 },
    };
    let mut classes = FxHashMap::default();
    classes.insert(ktrs_sema::class_id!("kotlin/Any"), (info(ClassKind::Class, Modality::Open), &[][..]));
    for c in ["kotlin/Int", "kotlin/Boolean", "kotlin/Unit", "kotlin/Nothing"] {
        classes.insert(ClassId::from_string(c), (info(ClassKind::Class, Modality::Final), any));
    }
    classes.insert(ktrs_sema::class_id!("kotlin/String"), (info(ClassKind::Class, Modality::Final), string_supers));
    classes.insert(cs, (info(ClassKind::Interface, Modality::Abstract), any));
    Env { classes, cache: CorrespondingSupertypesCache::default() }
}

fn nullable(t: TypeId) -> TypeId {
    t.with_marked_nullable(true)
}

// ------------------------------------------------------------------------------ host

struct ExprData {
    shape: ExprShape,
    ty: Option<TypeId>,
    label: String,
}

#[derive(Default)]
struct CallInfo {
    contract: Option<Arc<ResolvedContract>>,
    arguments: Vec<Option<ExprRef>>,
}

struct Host {
    file: HirFile,
    env: &'static Env,
    exprs: Vec<ExprData>,
    vars: FxHashMap<CallableSymbol, VariableDeclInfo>,
    local_syms: FxHashMap<DeclKey, CallableSymbol>,
    calls: FxHashMap<ExprRef, CallInfo>,
    invocation: FxHashMap<DeclKey, Option<EventOccurrencesRange>>,
    lambda_parent: FxHashMap<DeclKey, ExprRef>,
    last_statement: FxHashMap<DeclKey, LambdaLastStatement>,
    /// `renderAsCallableDeclarationString` of declarations.
    decl_labels: FxHashMap<DeclKey, String>,
}

static ENV: OnceLock<Env> = OnceLock::new();

impl DfaHost for Host {
    fn type_context(&self) -> TypeContext<'_> {
        TypeContext::new(self.env)
    }
    fn features(&self) -> DfaFeatures {
        DfaFeatures {
            unstable_smartcast_on_delegated_properties: true,
            allow_smart_casts_on_value_class_underlying_properties: true,
            prohibit_not_null_smart_casts_based_on_flexible_components_in_equalities: true,
            prohibit_illegal_not_null_smart_casts_in_equalities: true,
            strict_equals: false,
            dfa_boolean_variables: true,
            infer_more_implications_from_boolean_expressions: true,
        }
    }
    fn hir_file(&self) -> &HirFile {
        &self.file
    }
    fn shape(&self, e: ExprRef) -> ExprShape {
        self.exprs[e.0 as usize].shape
    }
    fn source_node(&self, _e: ExprRef) -> ktrs_sema::hir::Src {
        ktrs_sema::hir::Src::NONE
    }
    fn resolved_type(&self, e: ExprRef) -> Option<TypeId> {
        self.exprs[e.0 as usize].ty
    }
    fn variable_decl_info(&self, symbol: DfaSymbol) -> VariableDeclInfo {
        match symbol {
            DfaSymbol::Callable(c) => self.vars.get(&c).copied().unwrap_or(VariableDeclInfo::NotAVariable),
            _ => VariableDeclInfo::NotAVariable,
        }
    }
    fn is_in_current_or_friend_module(&self, _symbol: DfaSymbol) -> bool {
        true
    }
    fn is_value_class_underlying_property(&self, _symbol: DfaSymbol) -> bool {
        false
    }
    fn symbol_type(&self, symbol: CallableSymbol) -> TypeId {
        *symbol.data().return_type.get().unwrap()
    }
    fn local_property_symbol(&self, decl: DeclKey) -> Option<CallableSymbol> {
        self.local_syms.get(&decl).copied()
    }
    fn local_property_decl(&self, symbol: CallableSymbol) -> Option<DeclKey> {
        self.local_syms.iter().find(|(_, s)| **s == symbol).map(|(d, _)| *d)
    }
    fn sealed_siblings(&self, _class: ClassId) -> Vec<DfaSymbol> {
        Vec::new()
    }
    fn enum_siblings(&self, _entry: CallableSymbol) -> Vec<DfaSymbol> {
        Vec::new()
    }
    fn is_class_visible_for_smartcast(&self, _class: ClassId) -> Option<bool> {
        Some(true)
    }
    fn call_contract_info(&self, call: ExprRef) -> Option<CallContractInfo> {
        let c = self.calls.get(&call)?;
        Some(CallContractInfo {
            boolean_not_receiver: None,
            direct_equals: None,
            contract: c.contract.clone(),
            ordered_arguments: Some(c.arguments.clone()),
            substitution: Vec::new(),
        })
    }
    fn equals_is_safe_for_smart_cast(&self, _left_type: TypeId) -> bool {
        false
    }
    fn equality_bound_type(&self, _left_type: TypeId) -> Option<TypeId> {
        None
    }
    fn explicit_backing_field_type(&self, _access: ExprRef) -> Option<TypeId> {
        None
    }
    fn equality_bound_type_of_parameter_access(&self, _access: ExprRef) -> Option<TypeId> {
        None
    }
    fn report_smartcast_to_type_variable(&mut self, _e: ExprRef) {}
    fn this_delegation_target(&self, _constructor: DeclKey) -> Option<DeclKey> {
        None
    }
    fn anonymous_function_last_statement(&self, f: DeclKey) -> LambdaLastStatement {
        self.last_statement.get(&f).copied().unwrap_or(LambdaLastStatement::None)
    }
    fn return_result(&self, _ret: ExprRef) -> Option<ExprRef> {
        None
    }
    fn invocation_kind(&self, f: DeclKey) -> Option<EventOccurrencesRange> {
        self.invocation.get(&f).copied().flatten()
    }
    fn inline_status(&self, f: DeclKey) -> InlineStatus {
        // Lambdas called in place are arguments of inline functions (`run`) in these tests.
        if self.invocation.get(&f).copied().flatten().is_some() {
            InlineStatus::Inline
        } else {
            InlineStatus::NoInline
        }
    }
    fn lambda_argument_parent(&self, f: DeclKey) -> Option<ExprRef> {
        self.lambda_parent.get(&f).copied()
    }
    fn implicit_values(&self) -> Vec<(DfaSymbol, TypeId)> {
        Vec::new()
    }
    fn implicit_updated(&mut self, _symbol: DfaSymbol, _ty: TypeId) {}
}

impl CfgRenderHost for Host {
    fn hir_file(&self) -> &HirFile {
        &self.file
    }
    fn file_name(&self, _file: FileId) -> String {
        "test.kt".into()
    }
    fn render_element(&self, e: ExprRef) -> String {
        self.exprs[e.0 as usize].label.clone()
    }
    fn render_callee_reference(&self, e: ExprRef) -> Option<String> {
        Some(self.exprs[e.0 as usize].label.clone())
    }
    fn render(&self, e: ExprRef) -> String {
        self.exprs[e.0 as usize].label.clone()
    }
    fn render_callable_declaration(&self, d: DeclKey) -> String {
        self.decl_labels.get(&d).cloned().unwrap_or_else(|| format!("lval {}: R|kotlin/Nothing|", super::cfg::builder::hir_decl(&self.file, d).name))
    }
    fn resolved_qualifier_class_id(&self, _e: ExprRef) -> Option<ClassId> {
        None
    }
    fn operator_token(&self, e: ExprRef) -> String {
        self.exprs[e.0 as usize].label.clone()
    }
    fn loop_label(&self, _l: LoopRef) -> Option<String> {
        None
    }
    fn render_callable_id(&self, function: DeclKey) -> String {
        format!("/{}", super::cfg::builder::hir_decl(&self.file, function).name)
    }
}

// ------------------------------------------------------------------------------ fixture

struct T {
    h: Host,
    a: DataFlowAnalyzer,
    /// Root function and its body arena.
    f: DeclKey,
    body: BodyId,
    blocks: Vec<ExprRef>,
}

/// The flows of every node of a graph arena, order independent (sorted per node): the Go port
/// compares its flows with these (`go/internal/resolve/dfa/testdata/flows`, written when
/// `KTRS_DFA_FLOW_DUMP_DIR` is set).
fn flow_dump(cfg: &super::cfg::Cfg, h: &Host) -> String {
    use super::cfg::NodeId;
    use super::statements::Statement;
    use super::variables::DataFlowVariable;
    let name = |v: &DataFlowVariable| match v {
        DataFlowVariable::Real(r) => format!("{:?}", r),
        DataFlowVariable::Synthetic(e) => format!("#{}", e.0),
    };
    let mut out = String::new();
    for i in 0..cfg.nodes.len() {
        let n = NodeId(i as u32);
        out.push_str(&format!("{} {}{}\n", i, super::cfg::render::render_node(cfg, h, n), if cfg.is_dead(n) { " (dead)" } else { "" }));
        if !cfg.flow_initialized(n) {
            continue;
        }
        let flow = cfg.flow(n);
        let mut lines = Vec::new();
        for v in flow.all_variables_for_debug() {
            let vn = name(&v);
            if let DataFlowVariable::Real(r) = &v {
                let aliased = flow.unwrap_real_variable(r);
                if &aliased != r {
                    lines.push(format!("{} = {:?}", vn, aliased));
                }
            }
            if let Some(s) = flow.get_type_statement(&v) {
                lines.push(format!("{}: {}", vn, s.render_type()));
            }
            if let Some(imps) = flow.get_implications(&v) {
                for i in imps.iter() {
                    let effect = match &i.effect {
                        Statement::Operation(o) => format!("{} {}", name(&o.variable), o.operation.render()),
                        Statement::Type(t) => format!("{}: {}", name(&t.variable), t.render_type()),
                    };
                    lines.push(format!("{} {} => {}", vn, i.condition.operation.render(), effect));
                }
            }
        }
        lines.sort();
        lines.dedup();
        for l in lines {
            out.push_str("  ");
            out.push_str(&l);
            out.push('\n');
        }
    }
    out
}

impl Drop for T {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let Some(dir) = std::env::var_os("KTRS_DFA_FLOW_DUMP_DIR") else { return };
        // The scaling test is too large to keep as a golden file.
        if self.a.cfg().nodes.len() > 20_000 {
            return;
        }
        let test = std::thread::current().name().unwrap_or("unnamed").rsplit("::").next().unwrap_or("unnamed").to_string();
        let path = std::path::Path::new(&dir).join(format!("{}.txt", test));
        std::fs::write(&path, flow_dump(self.a.cfg(), &self.h)).unwrap_or_else(|e| panic!("writing {}: {}", path.display(), e));
    }
}

fn local_symbol(name: &str, kind: CallableKind, ty: TypeId) -> CallableSymbol {
    let d = CallableData::new(kind, CallableId::top_level(FqName::parse(""), Name::new(name)), Origin::Source { session: SessionId(0), file: FileId::new(0), decl: DeclId::new(0) });
    d.return_type.set(ty).unwrap();
    CallableSymbol::alloc(d)
}

impl T {
    fn new(src: &str) -> T {
        Self::with_function(src, 0)
    }

    /// Fixture for the `index`-th top-level declaration (a function).
    fn with_function(src: &str, index: usize) -> T {
        let tree = ktrs_syntax::parse_file(src);
        let file = ktrs_hir_builder::build_file(&tree, FileId::new(0));
        let f_id = file.declarations[index];
        let DeclKind::Function(fd) = &file.decl(f_id).kind else { panic!("expected a function") };
        let body = fd.body.expect("body").body;
        let env = ENV.get_or_init(env);
        let h = Host {
            file,
            env,
            exprs: Vec::new(),
            vars: FxHashMap::default(),
            local_syms: FxHashMap::default(),
            calls: FxHashMap::default(),
            invocation: FxHashMap::default(),
            lambda_parent: FxHashMap::default(),
            last_statement: FxHashMap::default(),
            decl_labels: FxHashMap::default(),
        };
        T { h, a: DataFlowAnalyzer::new(), f: DeclKey { body: None, decl: f_id }, body, blocks: Vec::new() }
    }

    /// A local declaration of the body arena by name.
    fn decl(&self, name: &str) -> DeclKey {
        let b = self.h.file.body(self.body);
        let i = b.decls.iter().position(|d| d.name.as_str() == name).unwrap_or_else(|| panic!("no declaration {}", name));
        DeclKey { body: Some(self.body), decl: DeclId::new(i as u32) }
    }

    /// The `n`-th anonymous function of the body arena.
    fn lambda(&self, n: usize) -> DeclKey {
        let b = self.h.file.body(self.body);
        let i = b.decls.iter().enumerate().filter(|(_, d)| matches!(d.kind, DeclKind::AnonymousFunction(_))).nth(n).expect("lambda").0;
        DeclKey { body: Some(self.body), decl: DeclId::new(i as u32) }
    }

    /// The `n`-th loop of the body arena.
    fn loop_key(&self, n: usize) -> LoopKey {
        let b = self.h.file.body(self.body);
        let i = b.exprs.iter().enumerate().filter(|(_, e)| matches!(e.kind, ExprKind::While { .. } | ExprKind::DoWhile { .. })).nth(n).expect("loop").0;
        LoopKey { body: self.body, expr: hir::ExprId::new(i as u32) }
    }

    fn expr(&mut self, shape: ExprShape, ty: Option<TypeId>, label: &str) -> ExprRef {
        self.h.exprs.push(ExprData { shape, ty, label: label.into() });
        ExprRef(self.h.exprs.len() as u32 - 1)
    }

    fn param(&mut self, name: &str, ty: TypeId) -> CallableSymbol {
        let s = local_symbol(name, CallableKind::ValueParameter, ty);
        self.h.vars.insert(s, VariableDeclInfo::ValueParameter);
        s
    }

    /// Declares the local property `name` (a decl of the body arena).
    fn local(&mut self, name: &str, ty: TypeId, is_var: bool) -> CallableSymbol {
        let d = self.decl(name);
        self.local_with_info(d, name, ty, PropertyInfo { is_local: true, is_var, is_effectively_local: true, is_final: true, ..Default::default() })
    }

    fn local_with_info(&mut self, d: DeclKey, name: &str, ty: TypeId, info: PropertyInfo) -> CallableSymbol {
        let s = local_symbol(name, CallableKind::LocalVariable, ty);
        self.h.vars.insert(s, VariableDeclInfo::Property(info));
        self.h.local_syms.insert(d, s);
        s
    }

    fn callee(s: CallableSymbol) -> Callee {
        Callee { symbol: DfaSymbol::Callable(s), is_variable: true, is_context_parameter: false, is_singleton: false }
    }

    // ---- transformer emulation

    fn start(&mut self) {
        let f = self.f;
        self.a.enter_function(&mut self.h, f);
        let b = self.expr(ExprShape::Other, None, "block");
        self.a.enter_block(&mut self.h, b);
        self.blocks.push(b);
    }

    fn finish(&mut self) {
        let b = self.blocks.pop().unwrap();
        self.a.exit_block(&mut self.h, b);
        let f = self.f;
        self.a.exit_function(&mut self.h, f);
    }

    /// `x` (property access of a variable), with smart cast wrapping as body resolution does.
    fn access(&mut self, s: CallableSymbol) -> ExprRef {
        let ty = *s.data().return_type.get().unwrap();
        let e = self.expr(ExprShape::Resolvable { callee: Some(Self::callee(s)), dispatch_receiver: None, extension_receiver: None, is_property_access: true }, Some(ty), "R|x|");
        self.a.exit_qualified_access_expression(&mut self.h, e);
        e
    }

    /// The smart cast body resolution would apply to an access (`None` when there is none).
    fn smartcast(&self, e: ExprRef) -> Option<SmartCastStatement> {
        self.a.get_type_using_smartcast_info(&self.h, e)
    }

    /// Accesses `s` and returns the smart cast upper types if stable.
    fn stable_types(&mut self, s: CallableSymbol) -> Vec<TypeId> {
        let e = self.access(s);
        match self.smartcast(e) {
            Some(sc) if sc.upper_types_stability == SmartcastStability::StableValue => sc.upper_types,
            _ => Vec::new(),
        }
    }

    /// The smart cast type of a stable access (`smartcastType`: upper types intersected with the
    /// original type), `None` without a stable smart cast.
    fn smart_type(&mut self, s: CallableSymbol) -> Option<TypeId> {
        let original = *s.data().return_type.get().unwrap();
        let types = self.stable_types(s);
        if types.is_empty() {
            return None;
        }
        let mut all = types;
        all.push(original);
        Some(self.h.type_context().intersect_types(&all))
    }

    fn stability(&mut self, s: CallableSymbol) -> Option<SmartcastStability> {
        let e = self.access(s);
        self.smartcast(e).filter(|sc| !sc.upper_types.is_empty()).map(|sc| sc.upper_types_stability)
    }

    fn null(&mut self) -> ExprRef {
        let e = self.expr(ExprShape::Literal(LiteralConst::Null), Some(standard_types().nullable_nothing), "Null(null)");
        self.a.exit_literal_expression(&mut self.h, e);
        e
    }

    fn bool_lit(&mut self, v: bool) -> ExprRef {
        let e = self.expr(ExprShape::Literal(LiteralConst::Bool(v)), Some(standard_types().boolean), "Boolean");
        self.a.exit_literal_expression(&mut self.h, e);
        e
    }

    fn opaque_bool(&mut self) -> ExprRef {
        let e = self.expr(ExprShape::Other, Some(standard_types().boolean), "cond()");
        self.a.exit_qualified_access_expression(&mut self.h, e);
        e
    }

    /// `x != null` / `x == null`.
    fn eq_null(&mut self, s: CallableSymbol, is_eq: bool) -> ExprRef {
        self.a.enter_equality_operator_call();
        let l = self.access(s);
        self.a.exit_equality_operator_lhs();
        let r = self.null();
        let e = self.expr(ExprShape::Other, Some(standard_types().boolean), if is_eq { "==" } else { "!=" });
        self.a.exit_equality_operator_call(&mut self.h, e, if is_eq { EqualityOperator::Eq } else { EqualityOperator::NotEq }, l, r, true);
        e
    }

    /// `x is T` / `x !is T`.
    fn is_check(&mut self, s: CallableSymbol, t: TypeId, negated: bool) -> ExprRef {
        let arg = self.access(s);
        self.type_op_on(arg, t, if negated { TypeOperator::NotIs } else { TypeOperator::Is })
    }

    fn type_op_on(&mut self, arg: ExprRef, t: TypeId, op: TypeOperator) -> ExprRef {
        let ty = match op {
            TypeOperator::Is | TypeOperator::NotIs => standard_types().boolean,
            TypeOperator::As => t,
            TypeOperator::SafeAs => nullable(t),
        };
        let e = self.expr(ExprShape::Other, Some(ty), "is");
        self.a.exit_type_operator_call(&mut self.h, e, op, arg, t);
        e
    }

    /// `if (cond) { then } [else { otherwise }]`.
    fn if_(&mut self, cond: impl FnOnce(&mut T) -> ExprRef, then: impl FnOnce(&mut T), otherwise: Option<Box<dyn FnOnce(&mut T) + '_>>) {
        let w = self.expr(ExprShape::Other, Some(standard_types().unit), "when");
        self.a.enter_when_expression(&mut self.h, w);
        let b0 = BranchRef { when_expr: w, index: 0 };
        self.a.enter_when_branch_condition(&mut self.h, b0, false);
        let c = cond(self);
        self.a.exit_when_branch_condition(&mut self.h, b0, c);
        self.block(then);
        self.a.exit_when_branch_result(&mut self.h, b0);
        let exhaustive = otherwise.is_some();
        if let Some(o) = otherwise {
            let b1 = BranchRef { when_expr: w, index: 1 };
            self.a.enter_when_branch_condition(&mut self.h, b1, true);
            let c = self.expr(ExprShape::Other, Some(standard_types().boolean), "else");
            self.a.exit_when_branch_condition(&mut self.h, b1, c);
            self.block(o);
            self.a.exit_when_branch_result(&mut self.h, b1);
        }
        self.a.exit_when_expression(&mut self.h, w, exhaustive, true);
    }

    fn block(&mut self, f: impl FnOnce(&mut T)) {
        let b = self.expr(ExprShape::Other, None, "block");
        self.a.enter_block(&mut self.h, b);
        f(self);
        self.a.exit_block(&mut self.h, b);
    }

    fn return_(&mut self) {
        let f = self.f;
        let target = JumpTarget::Return { function: f, is_anonymous: false };
        self.a.enter_jump(target);
        let e = self.expr(ExprShape::Other, Some(standard_types().nothing), "return");
        self.a.exit_jump(&mut self.h, e, target);
    }

    /// `x = value` for a local or parameter.
    fn assign(&mut self, s: CallableSymbol, value: impl FnOnce(&mut T) -> ExprRef) {
        let rvalue = value(self);
        let lvalue = self.expr(ExprShape::Resolvable { callee: Some(Self::callee(s)), dispatch_receiver: None, extension_receiver: None, is_property_access: true }, s.data().return_type.get().copied(), "x");
        let e = self.expr(ExprShape::Other, None, "x = ...");
        self.a.exit_variable_assignment(&mut self.h, e, lvalue, rvalue, Some(DfaSymbol::Callable(s)));
    }

    fn some(&mut self, ty: TypeId) -> ExprRef {
        let e = self.expr(ExprShape::Other, Some(ty), "value()");
        self.a.exit_qualified_access_expression(&mut self.h, e);
        e
    }

    /// `val/var name = init`.
    fn declare(&mut self, s: CallableSymbol, name: &str, init: impl FnOnce(&mut T) -> ExprRef) {
        let d = self.decl(name);
        self.a.enter_local_variable_declaration(&mut self.h, d);
        let i = init(self);
        self.a.exit_local_variable_declaration(&mut self.h, d, s, Some(i), false);
    }

    /// `callee(lambda)` where the lambda is the `n`-th anonymous function with `invocation` kind.
    fn call_with_lambda(&mut self, n: usize, invocation: Option<EventOccurrencesRange>, body: impl FnOnce(&mut T)) {
        let l = self.lambda(n);
        let call = self.expr(ExprShape::Other, Some(standard_types().unit), "call");
        self.a.enter_call_arguments(&mut self.h, call, true, &[l]);
        let le = self.expr(ExprShape::AnonymousFunction(l), None, "lambda");
        self.a.enter_anonymous_function_expression(&mut self.h, le, l);
        self.a.exit_call_arguments(&mut self.h);
        self.a.enter_function_call(&mut self.h, call);
        // Lambda analysis after candidate selection; the contract sets the invocation kind.
        self.h.invocation.insert(l, invocation);
        self.a.enter_function(&mut self.h, l);
        self.block(body);
        self.a.exit_function(&mut self.h, l);
        self.a.exit_function_call(&mut self.h, call, true, true);
    }

    /// `callee(args)` with a contract.
    fn contract_call(&mut self, contract: ResolvedContract, args: Vec<ExprRef>) -> ExprRef {
        let call = self.expr(ExprShape::Other, Some(standard_types().unit), "call");
        self.a.enter_call_arguments(&mut self.h, call, true, &[]);
        self.a.exit_call_arguments(&mut self.h);
        self.a.enter_function_call(&mut self.h, call);
        let mut ordered = vec![None];
        ordered.extend(args.into_iter().map(Some));
        self.h.calls.insert(call, CallInfo { contract: Some(Arc::new(contract)), arguments: ordered });
        self.a.exit_function_call(&mut self.h, call, true, true);
        call
    }
}

fn st() -> &'static ktrs_sema::typesystem::type_utils::StandardTypes {
    standard_types()
}

fn ns() -> TypeId {
    nullable(st().string)
}

// ------------------------------------------------------------------------------ tests

#[test]
fn if_not_null_smart_cast() {
    // fun f(x: String?) { if (x != null) x.length; x }
    let mut t = T::new("fun f(x: String?) { if (x != null) x.length; x }");
    let x = t.param("x", ns());
    t.start();
    t.if_(|t| t.eq_null(x, false), |t| assert_eq!(t.stable_types(x), vec![st().any]), None);
    assert!(t.stable_types(x).is_empty());
    t.finish();
}

#[test]
fn if_null_else_branch() {
    let mut t = T::new("fun f(x: String?) { if (x == null) {} else { x.length } }");
    let x = t.param("x", ns());
    t.start();
    t.if_(|t| t.eq_null(x, true), |t| assert_eq!(t.stable_types(x), vec![st().nullable_nothing]), Some(Box::new(move |t: &mut T| assert_eq!(t.stable_types(x), vec![st().any]))));
    t.finish();
}

#[test]
fn elvis_return() {
    // fun f(x: String?) { x ?: return; x.length }
    let mut t = T::new("fun f(x: String?) { x ?: return; x.length }");
    let x = t.param("x", ns());
    t.start();
    let elvis = t.expr(ExprShape::Other, Some(st().string), "elvis");
    // The lhs expression is resolved after `enterElvis`; its identity is needed upfront only for safe calls.
    let lhs_id = ExprRef(t.h.exprs.len() as u32);
    t.a.enter_elvis(elvis, lhs_id);
    let lhs = t.access(x);
    assert_eq!(lhs, lhs_id);
    t.a.exit_elvis_lhs(&mut t.h, elvis, lhs);
    let f = t.f;
    let target = JumpTarget::Return { function: f, is_anonymous: false };
    t.a.enter_jump(target);
    let rhs = t.expr(ExprShape::Other, Some(st().nothing), "return");
    t.a.exit_jump(&mut t.h, rhs, target);
    t.a.exit_elvis(&mut t.h, elvis, lhs, rhs, false, true);
    assert_eq!(t.stable_types(x), vec![st().any]);
    t.finish();
}

#[test]
fn when_subject_is_check() {
    // fun f(x: Any) { when (val s = x) { is String -> x.length } }
    let mut t = T::new("fun f(x: Any) { when (val s = x) { is String -> x.length } }");
    let x = t.param("x", st().any);
    let s_decl = t.decl("s");
    let s = t.local_with_info(s_decl, "s", st().any, PropertyInfo { is_local: true, is_effectively_local: true, is_final: true, ..Default::default() });
    t.start();
    let w = t.expr(ExprShape::Other, Some(st().unit), "when");
    t.a.enter_when_expression(&mut t.h, w);
    t.declare(s, "s", |t| t.access(x));
    let b0 = BranchRef { when_expr: w, index: 0 };
    t.a.enter_when_branch_condition(&mut t.h, b0, false);
    let c = t.is_check(s, st().string, false);
    t.a.exit_when_branch_condition(&mut t.h, b0, c);
    t.block(|t| {
        // `s` aliases the stable `x`: both are smart cast.
        assert_eq!(t.smart_type(x), Some(st().string));
        assert_eq!(t.smart_type(s), Some(st().string));
    });
    t.a.exit_when_branch_result(&mut t.h, b0);
    t.a.exit_when_expression(&mut t.h, w, false, true);
    assert!(t.stable_types(x).is_empty());
    t.finish();
}

#[test]
fn and_or_implications() {
    let mut t = T::new("fun f(x: Any, y: String?) { if (x is String && y != null) {}; if (x !is String || y == null) return; }");
    let x = t.param("x", st().any);
    let y = t.param("y", ns());
    t.start();
    let and = |t: &mut T, is_and: bool, l: &dyn Fn(&mut T) -> ExprRef, r: &dyn Fn(&mut T) -> ExprRef| -> ExprRef {
        let e = t.expr(ExprShape::Other, Some(st().boolean), "&&");
        t.a.enter_boolean_operator_expression(&mut t.h, e, is_and);
        let le = l(t);
        t.a.exit_left_boolean_operator_expression_argument(&mut t.h, e, is_and, le, None);
        let re = r(t);
        t.a.exit_boolean_operator_expression(&mut t.h, e, is_and, le, re, None, None);
        e
    };
    t.if_(
        |t| and(t, true, &|t| t.is_check(x, st().string, false), &|t| t.eq_null(y, false)),
        |t| {
            assert_eq!(t.smart_type(x), Some(st().string));
            assert_eq!(t.stable_types(y), vec![st().any]);
        },
        None,
    );
    assert!(t.stable_types(x).is_empty());
    t.if_(|t| and(t, false, &|t| t.is_check(x, st().string, true), &|t| t.eq_null(y, true)), |t| t.return_(), None);
    assert_eq!(t.smart_type(x), Some(st().string));
    assert_eq!(t.stable_types(y), vec![st().any]);
    t.finish();
}

#[test]
fn check_not_null() {
    let mut t = T::new("fun f(x: String?) { x!!; x.length }");
    let x = t.param("x", ns());
    t.start();
    t.a.enter_check_not_null_call();
    let arg = t.access(x);
    let e = t.expr(ExprShape::CheckNotNull { argument: arg }, Some(st().string), "x!!");
    t.a.exit_check_not_null_call(&mut t.h, e, arg, true);
    assert_eq!(t.stable_types(x), vec![st().any]);
    t.finish();
}

#[test]
fn assignment_invalidates_smart_cast() {
    let mut t = T::new("fun f() { var x: Any = 1; if (x is String) { x = 1; x } }");
    let x = t.local("x", st().any, true);
    t.start();
    t.declare(x, "x", |t| t.some(st().int));
    t.if_(
        |t| t.is_check(x, st().string, false),
        |t| {
            assert_eq!(t.smart_type(x), Some(st().string));
            t.assign(x, |t| t.some(st().int));
            assert_eq!(t.stable_types(x), vec![st().int]);
        },
        None,
    );
    t.finish();
}

#[test]
fn loop_invalidates_reassigned_variable() {
    // fun f(c: Boolean) { var x: String? = ""; if (x != null) { while (c) { x.length; x = null } } }
    let mut t = T::new("fun f() { var x: String? = \"\"; if (x != null) { while (c) { x.length; x = null } } }");
    let x = t.local("x", ns(), true);
    let lk = t.loop_key(0);
    t.start();
    t.declare(x, "x", |t| t.some(st().string));
    t.if_(
        |t| t.eq_null(x, false),
        |t| {
            assert_eq!(t.stable_types(x), vec![st().any]);
            let l = t.expr(ExprShape::Other, None, "while");
            let lr = LoopRef { expr: l, is_do_while: false };
            let cond_placeholder = ExprRef(t.h.exprs.len() as u32);
            t.a.enter_while_loop(&mut t.h, lr, lk, cond_placeholder);
            let c = t.opaque_bool();
            t.a.exit_while_loop_condition(&mut t.h, lr, c, None);
            t.block(|t| {
                // Reassigned in the loop: the smart cast from before the loop is erased.
                assert!(t.stable_types(x).is_empty());
                t.assign(x, |t| t.null());
            });
            t.a.exit_while_loop(&mut t.h, lr);
        },
        None,
    );
    t.finish();
}

#[test]
fn while_true_with_break() {
    // fun f(x: String?) { while (true) { if (x != null) break }; x.length }
    let mut t = T::new("fun f(x: String?) { while (true) { if (x != null) break }; x.length }");
    let x = t.param("x", ns());
    let lk = t.loop_key(0);
    t.start();
    let l = t.expr(ExprShape::Other, None, "while");
    let lr = LoopRef { expr: l, is_do_while: false };
    let cond_id = ExprRef(t.h.exprs.len() as u32);
    t.a.enter_while_loop(&mut t.h, lr, lk, cond_id);
    let c = t.bool_lit(true);
    assert_eq!(c, cond_id);
    t.a.exit_while_loop_condition(&mut t.h, lr, c, Some(true));
    t.block(|t| {
        t.if_(
            |t| t.eq_null(x, false),
            |t| {
                let target = JumpTarget::Break(lr);
                t.a.enter_jump(target);
                let e = t.expr(ExprShape::Other, Some(st().nothing), "break");
                t.a.exit_jump(&mut t.h, e, target);
            },
            None,
        );
    });
    t.a.exit_while_loop(&mut t.h, lr);
    assert_eq!(t.stable_types(x), vec![st().any]);
    t.finish();
}

#[test]
fn continue_in_loop_keeps_loop_entry_flow() {
    // fun f(x: String?) { while (c) { if (x == null) continue; x.length } }
    let mut t = T::new("fun f(x: String?) { while (c) { if (x == null) continue; x.length } }");
    let x = t.param("x", ns());
    let lk = t.loop_key(0);
    t.start();
    let l = t.expr(ExprShape::Other, None, "while");
    let lr = LoopRef { expr: l, is_do_while: false };
    let cond_id = ExprRef(t.h.exprs.len() as u32);
    t.a.enter_while_loop(&mut t.h, lr, lk, cond_id);
    let c = t.opaque_bool();
    t.a.exit_while_loop_condition(&mut t.h, lr, c, None);
    t.block(|t| {
        t.if_(
            |t| t.eq_null(x, true),
            |t| {
                let target = JumpTarget::Continue(lr);
                t.a.enter_jump(target);
                let e = t.expr(ExprShape::Other, Some(st().nothing), "continue");
                t.a.exit_jump(&mut t.h, e, target);
            },
            None,
        );
        assert_eq!(t.stable_types(x), vec![st().any]);
    });
    t.a.exit_while_loop(&mut t.h, lr);
    assert!(t.stable_types(x).is_empty());
    t.finish();
}

#[test]
fn captured_variable_in_concurrent_lambda_is_unstable() {
    // A lambda not called in place that reassigns `x` makes it unstable after its creation.
    let mut t = T::new("fun f() { var x: String? = \"\"; if (x != null) { foo { x = null }; x.length } }");
    let x = t.local("x", ns(), true);
    t.start();
    t.declare(x, "x", |t| t.some(st().string));
    t.if_(
        |t| t.eq_null(x, false),
        |t| {
            assert_eq!(t.stability(x), Some(SmartcastStability::StableValue));
            t.call_with_lambda(0, None, |t| t.assign(x, |t| t.null()));
            assert_eq!(t.stability(x), Some(SmartcastStability::CapturedVariable));
        },
        None,
    );
    t.finish();
}

#[test]
fn run_exactly_once_lambda_keeps_stability() {
    // `run { x.length }` with EXACTLY_ONCE: no capture instability, smart cast flows into the lambda.
    let mut t = T::new("fun f() { var x: String? = \"\"; if (x != null) { run { x.length }; x.length } }");
    let x = t.local("x", ns(), true);
    t.start();
    t.declare(x, "x", |t| t.some(st().string));
    t.if_(
        |t| t.eq_null(x, false),
        |t| {
            t.call_with_lambda(0, Some(EventOccurrencesRange::ExactlyOnce), |t| {
                assert_eq!(t.stability(x), Some(SmartcastStability::StableValue));
                assert_eq!(t.stable_types(x), vec![st().any]);
            });
            assert_eq!(t.stable_types(x), vec![st().any]);
        },
        None,
    );
    t.finish();
}

#[test]
fn exactly_once_lambda_assignment_flows_out() {
    // `run { x = null }`: after the call, the assignment is known (x: Nothing?), no stale smart cast.
    let mut t = T::new("fun f() { var x: String? = \"\"; if (x != null) { run { x = null }; x } }");
    let x = t.local("x", ns(), true);
    t.start();
    t.declare(x, "x", |t| t.some(st().string));
    t.if_(
        |t| t.eq_null(x, false),
        |t| {
            t.call_with_lambda(0, Some(EventOccurrencesRange::ExactlyOnce), |t| t.assign(x, |t| t.null()));
            // The reassignment in the lambda erases `x != null`; statements made in a postponed
            // lambda do not flow into the call (`PostponedPath` edges only carry assignments).
            assert!(t.stable_types(x).is_empty());
        },
        None,
    );
    t.finish();
}

#[test]
fn require_not_null_and_check_contracts() {
    let mut t = T::new("fun f(x: String?, y: Any) { requireNotNull(x); check(y is String); x.length; y.length }");
    let x = t.param("x", ns());
    let y = t.param("y", st().any);
    t.start();
    // requireNotNull: returns() implies (value != null)
    let a = t.access(x);
    let returns_implies = |condition: BooleanExpression| ResolvedContract {
        effects: vec![EffectDeclaration::Conditional { effect: Box::new(EffectDeclaration::Returns(ConstantReference::Wildcard)), condition }],
    };
    t.contract_call(returns_implies(BooleanExpression::IsNull { parameter_index: 0, is_negated: true }), vec![a]);
    assert_eq!(t.stable_types(x), vec![st().any]);
    // check: returns() implies value
    let c = t.is_check(y, st().string, false);
    t.contract_call(returns_implies(BooleanExpression::BooleanParameter { parameter_index: 0 }), vec![c]);
    assert_eq!(t.smart_type(y), Some(st().string));
    t.finish();
}

#[test]
fn try_finally_assignment() {
    // var x: Any = ""; if (x is String) { try { x = 1 } finally { x } ; x }
    let mut t = T::new("fun f() { var x: Any = \"\"; try { x = 1 } finally { x } }");
    let x = t.local("x", st().any, true);
    t.start();
    t.declare(x, "x", |t| t.some(st().string));
    // An explicitly typed `var` is not smart cast by its initializer.
    assert!(t.stable_types(x).is_empty());
    let tr = t.expr(ExprShape::Other, Some(st().unit), "try");
    t.a.enter_try_expression(&mut t.h, tr, 0, true);
    t.block(|t| t.assign(x, |t| t.some(st().int)));
    t.a.exit_try_main_block(&mut t.h);
    t.a.enter_finally_block(&mut t.h);
    t.block(|t| {
        // Either the assignment happened or not: String | Int = Any (no useful smart cast).
        assert!(t.stable_types(x).is_empty() || t.stable_types(x) == vec![st().any]);
    });
    t.a.exit_finally_block(&mut t.h);
    t.a.exit_try_expression(&mut t.h, true);
    // Normal completion: the try block completed, so x: Int.
    assert_eq!(t.stable_types(x), vec![st().int]);
    t.finish();
}

#[test]
fn safe_call_chain() {
    // fun f(a: String?) { if (a?.length != null) a.length }
    let mut t = T::new("fun f(a: String?) { if (a?.length != null) a.length }");
    let a = t.param("a", ns());
    let length = {
        let s = local_symbol("length", CallableKind::Property, st().int);
        t.h.vars.insert(s, VariableDeclInfo::Property(PropertyInfo { is_final: true, ..Default::default() }));
        s
    };
    t.start();
    t.if_(
        |t| {
            t.a.enter_equality_operator_call();
            let recv = t.access(a);
            let sc = t.expr(ExprShape::Other, Some(nullable(st().int)), "a?.length");
            let subj = t.expr(ExprShape::CheckedSafeCallSubject { original_receiver: recv }, Some(st().string), "subj");
            let sel = t.expr(
                ExprShape::Resolvable { callee: Some(T::callee(length)), dispatch_receiver: Some(subj), extension_receiver: None, is_property_access: true },
                Some(st().int),
                "length",
            );
            t.h.exprs[sc.0 as usize].shape = ExprShape::SafeCall { receiver: recv, selector: Some(sel), kind: SafeCallKind::NullSafe };
            t.a.enter_safe_call_after_null_check(&mut t.h, sc, recv, SafeCallKind::NullSafe);
            t.a.exit_qualified_access_expression(&mut t.h, sel);
            t.a.exit_safe_call(&mut t.h, sc, SafeCallKind::NullSafe);
            t.a.exit_equality_operator_lhs();
            let n = t.null();
            let e = t.expr(ExprShape::Other, Some(st().boolean), "!=");
            t.a.exit_equality_operator_call(&mut t.h, e, EqualityOperator::NotEq, sc, n, true);
            e
        },
        |t| assert_eq!(t.stable_types(a), vec![st().any]),
        None,
    );
    t.finish();
}

#[test]
fn as_and_safe_as() {
    let mut t = T::new("fun f(x: Any, y: Any) { x as String; x.length; if ((y as? String) != null) y.length }");
    let x = t.param("x", st().any);
    let y = t.param("y", st().any);
    t.start();
    let arg = t.access(x);
    t.type_op_on(arg, st().string, TypeOperator::As);
    assert_eq!(t.smart_type(x), Some(st().string));
    t.if_(
        |t| {
            t.a.enter_equality_operator_call();
            let arg = t.access(y);
            let sa = t.type_op_on(arg, st().string, TypeOperator::SafeAs);
            t.a.exit_equality_operator_lhs();
            let n = t.null();
            let e = t.expr(ExprShape::Other, Some(st().boolean), "!=");
            t.a.exit_equality_operator_call(&mut t.h, e, EqualityOperator::NotEq, sa, n, true);
            e
        },
        |t| assert_eq!(t.smart_type(y), Some(st().string)),
        None,
    );
    t.finish();
}

#[test]
fn val_alias_shares_smart_casts() {
    let mut t = T::new("fun f(x: String?) { val y = x; if (y != null) x.length }");
    let x = t.param("x", ns());
    let y = t.local("y", ns(), false);
    t.start();
    t.declare(y, "y", |t| t.access(x));
    t.if_(|t| t.eq_null(y, false), |t| assert_eq!(t.stable_types(x), vec![st().any]), None);
    t.finish();
}

#[test]
fn boolean_variable_implications() {
    let mut t = T::new("fun f(x: Any) { val b = x is String; if (b) x.length }");
    let x = t.param("x", st().any);
    let b = t.local("b", st().boolean, false);
    t.start();
    t.declare(b, "b", |t| t.is_check(x, st().string, false));
    t.if_(|t| t.access(b), |t| assert_eq!(t.smart_type(x), Some(st().string)), None);
    t.finish();
}

// ------------------------------------------------------------------------------ CFG dump

fn kotlin_repo() -> std::path::PathBuf {
    std::env::var_os("KOTLIN_REPO")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/kotlin"))
}

/// compiler/testData/diagnostics/tests/elvisReturnSimple.kt, emulating the transformer calls.
#[test]
fn dump_elvis_return_simple() {
    let src = "fun stringReturnInLeftLen(s : String?) : Int {\n    val s1 = (if (s != null) { return s.length } else { null }) ?: return 0\n}\n";
    let mut t = T::new(src);
    let s = t.param("s", ns());
    let s1 = t.local("s1", st().nothing, false);
    let length = local_symbol("length", CallableKind::Property, st().int);
    t.h.vars.insert(length, VariableDeclInfo::Property(PropertyInfo { is_final: true, ..Default::default() }));
    t.a.enter_file(&mut t.h, true);
    t.start();
    let s1_decl = t.decl("s1");
    t.a.enter_local_variable_declaration(&mut t.h, s1_decl);
    let elvis = t.expr(ExprShape::Other, Some(st().nothing), "elvis");
    let when_id = ExprRef(t.h.exprs.len() as u32);
    t.a.enter_elvis(elvis, when_id);
    let w = t.expr(ExprShape::Other, Some(st().nullable_nothing), "when");
    assert_eq!(w, when_id);
    t.a.enter_when_expression(&mut t.h, w);
    let b0 = BranchRef { when_expr: w, index: 0 };
    t.a.enter_when_branch_condition(&mut t.h, b0, false);
    let label_access = |t: &mut T, e: ExprRef, l: &str| t.h.exprs[e.0 as usize].label = l.into();
    t.a.enter_equality_operator_call();
    let l = t.access(s);
    label_access(&mut t, l, "R|<local>/s|");
    t.a.exit_equality_operator_lhs();
    let r = t.null();
    let eq = t.expr(ExprShape::Other, Some(st().boolean), "!=");
    t.a.exit_equality_operator_call(&mut t.h, eq, EqualityOperator::NotEq, l, r, true);
    t.a.exit_when_branch_condition(&mut t.h, b0, eq);
    t.block(|t| {
        let f = t.f;
        let target = JumpTarget::Return { function: f, is_anonymous: false };
        t.a.enter_jump(target);
        let recv = t.access(s);
        t.h.exprs[recv.0 as usize].label = "R|<local>/s|".into();
        let sc = t.expr(ExprShape::SmartCast { original: recv }, Some(st().string), "R|<local>/s|");
        t.a.exit_smart_cast_expression(&mut t.h, sc);
        let len = t.expr(
            ExprShape::Resolvable { callee: Some(T::callee(length)), dispatch_receiver: Some(sc), extension_receiver: None, is_property_access: true },
            Some(st().int),
            "R|kotlin/String.length|",
        );
        t.a.exit_qualified_access_expression(&mut t.h, len);
        let ret = t.expr(ExprShape::Other, Some(st().nothing), "^stringReturnInLeftLen R|<local>/s|.R|kotlin/String.length|");
        t.a.exit_jump(&mut t.h, ret, target);
    });
    t.a.exit_when_branch_result(&mut t.h, b0);
    let b1 = BranchRef { when_expr: w, index: 1 };
    t.a.enter_when_branch_condition(&mut t.h, b1, true);
    let c = t.expr(ExprShape::Other, Some(st().boolean), "else");
    t.a.exit_when_branch_condition(&mut t.h, b1, c);
    t.block(|t| {
        t.null();
    });
    t.a.exit_when_branch_result(&mut t.h, b1);
    t.a.exit_when_expression(&mut t.h, w, true, true);
    t.a.exit_elvis_lhs(&mut t.h, elvis, w);
    let f = t.f;
    let target = JumpTarget::Return { function: f, is_anonymous: false };
    t.a.enter_jump(target);
    let zero = t.expr(ExprShape::Literal(LiteralConst::Other), Some(st().int), "Int(0)");
    t.a.exit_literal_expression(&mut t.h, zero);
    let ret = t.expr(ExprShape::Other, Some(st().nothing), "^stringReturnInLeftLen Int(0)");
    t.a.exit_jump(&mut t.h, ret, target);
    t.a.exit_elvis(&mut t.h, elvis, w, ret, false, true);
    t.a.exit_local_variable_declaration(&mut t.h, s1_decl, s1, Some(elvis), false);
    t.finish();
    t.a.exit_file(&mut t.h);

    let roots = root_graphs(t.a.cfg());
    let out = render_graphs(t.a.cfg(), &t.h, "elvisReturnSimple.kt", &roots, &RenderOptions::default());
    let out = out.replace("test.kt", "elvisReturnSimple.kt");
    let expected = std::fs::read_to_string(kotlin_repo().join("compiler/testData/diagnostics/tests/elvisReturnSimple.dot")).expect("Kotlin checkout with test data");
    assert_eq!(out.trim_end(), expected.trim_end());
}

/// compiler/testData/diagnostics/tests/cfg/postponedLambdas.kt: a lambda argument that is not
/// called in place.
#[test]
fn dump_postponed_lambdas() {
    let src = "inline fun foo(vararg x: Any) {}\n\nfun test(a: Any, b: Any, c: Any) {\n    foo(a, { \"\" }, b)\n}\n";
    let mut t = T::with_function(src, 1);
    let a = t.param("a", st().any);
    let b = t.param("b", st().any);
    let foo = DeclKey { body: None, decl: t.h.file.declarations[0] };
    t.a.enter_file(&mut t.h, true);
    // fun foo(vararg x: Any) {}
    t.a.enter_function(&mut t.h, foo);
    t.block(|_| {});
    t.a.exit_function(&mut t.h, foo);
    // fun test(...) { foo(a, { "" }, b) }
    t.start();
    let l = t.lambda(0);
    let call = t.expr(ExprShape::Other, Some(st().unit), "R|/foo|(...)");
    t.a.enter_call_arguments(&mut t.h, call, true, &[l]);
    let ae = t.access(a);
    t.h.exprs[ae.0 as usize].label = "R|<local>/a|".into();
    let le = t.expr(ExprShape::AnonymousFunction(l), None, "lambda");
    t.a.enter_anonymous_function_expression(&mut t.h, le, l);
    let be = t.access(b);
    t.h.exprs[be.0 as usize].label = "R|<local>/b|".into();
    t.a.exit_call_arguments(&mut t.h);
    t.a.enter_function_call(&mut t.h, call);
    t.h.invocation.insert(l, None);
    t.a.enter_function(&mut t.h, l);
    t.block(|t| {
        let s = t.expr(ExprShape::Literal(LiteralConst::Other), Some(st().string), "String()");
        t.a.exit_literal_expression(&mut t.h, s);
    });
    t.a.exit_function(&mut t.h, l);
    t.a.exit_function_call(&mut t.h, call, true, true);
    t.finish();
    t.a.exit_file(&mut t.h);

    let roots = root_graphs(t.a.cfg());
    let out = render_graphs(t.a.cfg(), &t.h, "postponedLambdas.kt", &roots, &RenderOptions::default()).replace("test.kt", "postponedLambdas.kt");
    let expected = std::fs::read_to_string(kotlin_repo().join("compiler/testData/diagnostics/tests/cfg/postponedLambdas.dot")).expect("Kotlin checkout with test data");
    assert_eq!(out.trim_end(), expected.trim_end());
}

impl T {
    /// Switches the fixture to the `index`-th top-level function.
    fn switch_to(&mut self, index: usize) {
        let f_id = self.h.file.declarations[index];
        let DeclKind::Function(fd) = &self.h.file.decl(f_id).kind else { panic!("expected a function") };
        self.body = fd.body.expect("body").body;
        self.f = DeclKey { body: None, decl: f_id };
    }

    /// The `n`-th declaration named `name` in the current body arena.
    fn nth_decl(&self, name: &str, n: usize) -> DeclKey {
        let b = self.h.file.body(self.body);
        let i = b.decls.iter().enumerate().filter(|(_, d)| d.name.as_str() == name).nth(n).unwrap_or_else(|| panic!("no declaration {}", name)).0;
        DeclKey { body: Some(self.body), decl: DeclId::new(i as u32) }
    }

    fn labeled_access(&mut self, s: CallableSymbol, label: &str) -> ExprRef {
        let e = self.access(s);
        self.h.exprs[e.0 as usize].label = label.into();
        e
    }

    fn int(&mut self, v: u32) -> ExprRef {
        let e = self.expr(ExprShape::Literal(LiteralConst::Other), Some(st().int), &format!("Int({})", v));
        self.a.exit_literal_expression(&mut self.h, e);
        e
    }

    /// `val name = <init>` (the `n`-th declaration with that name) rendered as `lval name: R|kotlin/Int|`.
    fn val_int(&mut self, name: &str, n: usize, v: u32) {
        let d = self.nth_decl(name, n);
        self.h.decl_labels.insert(d, format!("lval {}: R|kotlin/Int|", name));
        let s = self.local_with_info(d, name, st().int, PropertyInfo { is_local: true, is_effectively_local: true, is_final: true, ..Default::default() });
        self.a.enter_local_variable_declaration(&mut self.h, d);
        let i = self.int(v);
        self.a.exit_local_variable_declaration(&mut self.h, d, s, Some(i), false);
    }

    /// `catch (e: T) { body }` of the `index`-th catch (catch parameters are the `n`-th `e`).
    fn catch_clause(&mut self, try_expr: ExprRef, index: u32, n: usize, ty: &str, body: impl FnOnce(&mut T)) {
        let c = CatchRef { try_expr, index };
        self.a.enter_catch_clause(&mut self.h, c);
        let d = self.nth_decl("e", n);
        self.h.decl_labels.insert(d, format!("e: R|{{kotlin/{0}=}} java/lang/{0}|", ty));
        let s = self.local_with_info(d, "e", st().any, PropertyInfo { is_local: true, is_effectively_local: true, is_final: true, ..Default::default() });
        self.a.enter_local_variable_declaration(&mut self.h, d);
        self.a.exit_local_variable_declaration(&mut self.h, d, s, None, true);
        self.block(body);
        self.a.exit_catch_clause(&mut self.h, c);
    }

    fn jump(&mut self, target: JumpTarget, label: &str) {
        self.a.enter_jump(target);
        let e = self.expr(ExprShape::Other, Some(st().nothing), label);
        self.a.exit_jump(&mut self.h, e, target);
    }
}

/// compiler/testData/diagnostics/tests/cfg/tryCatch.kt: try/catch, loops, break/continue/return.
#[test]
fn dump_try_catch() {
    let src = std::fs::read_to_string(kotlin_repo().join("compiler/testData/diagnostics/tests/cfg/tryCatch.kt")).expect("Kotlin checkout with test data");
    let mut t = T::new(&src);
    t.a.enter_file(&mut t.h, true);

    // test_1
    t.start();
    let tr = t.expr(ExprShape::Other, Some(st().unit), "try");
    t.a.enter_try_expression(&mut t.h, tr, 2, false);
    t.block(|t| t.val_int("x", 0, 1));
    t.a.exit_try_main_block(&mut t.h);
    t.catch_clause(tr, 0, 0, "RuntimeException", |t| t.val_int("y", 0, 2));
    t.catch_clause(tr, 1, 1, "Exception", |t| t.val_int("z", 0, 3));
    t.a.exit_try_expression(&mut t.h, true);
    t.finish();

    // test_2
    t.switch_to(1);
    t.start();
    let x = t.nth_decl("x", 0);
    t.h.decl_labels.insert(x, "lval x: R|kotlin/Int|".into());
    let xs = t.local_with_info(x, "x", st().int, PropertyInfo { is_local: true, is_effectively_local: true, is_final: true, ..Default::default() });
    t.a.enter_local_variable_declaration(&mut t.h, x);
    let tr = t.expr(ExprShape::Other, Some(st().int), "try");
    t.a.enter_try_expression(&mut t.h, tr, 1, false);
    t.block(|t| {
        t.int(1);
    });
    t.a.exit_try_main_block(&mut t.h);
    t.catch_clause(tr, 0, 0, "Exception", |t| {
        t.int(2);
    });
    t.a.exit_try_expression(&mut t.h, true);
    t.a.exit_local_variable_declaration(&mut t.h, x, xs, Some(tr), false);
    t.finish();

    // test_3
    t.switch_to(2);
    let b = t.param("b", st().boolean);
    let lk = t.loop_key(0);
    t.start();
    let l = t.expr(ExprShape::Other, None, "while");
    let lr = LoopRef { expr: l, is_do_while: false };
    let cond_id = ExprRef(t.h.exprs.len() as u32);
    t.a.enter_while_loop(&mut t.h, lr, lk, cond_id);
    let c = t.expr(ExprShape::Literal(LiteralConst::Bool(true)), Some(st().boolean), "Boolean(true)");
    assert_eq!(c, cond_id);
    t.a.exit_literal_expression(&mut t.h, c);
    t.a.exit_while_loop_condition(&mut t.h, lr, c, Some(true));
    t.block(|t| {
        let tr = t.expr(ExprShape::Other, Some(st().unit), "try");
        t.a.enter_try_expression(&mut t.h, tr, 2, false);
        t.block(|t| {
            let f = t.f;
            t.if_(|t| t.labeled_access(b, "R|<local>/b|"), |t| t.jump(JumpTarget::Return { function: f, is_anonymous: false }, "^test_3 Unit"), None);
            t.val_int("x", 0, 1);
            t.if_(
                |t| {
                    let call = t.expr(ExprShape::Other, Some(st().boolean), "R|<local>/b|.R|kotlin/Boolean.not|()");
                    t.a.enter_call_arguments(&mut t.h, call, true, &[]);
                    t.labeled_access(b, "R|<local>/b|");
                    t.a.exit_call_explicit_receiver();
                    t.a.exit_call_arguments(&mut t.h);
                    t.a.enter_function_call(&mut t.h, call);
                    t.a.exit_function_call(&mut t.h, call, true, true);
                    call
                },
                |t| t.jump(JumpTarget::Break(lr), "break@@@[Boolean(true)] "),
                None,
            );
        });
        t.a.exit_try_main_block(&mut t.h);
        t.catch_clause(tr, 0, 0, "Exception", |t| t.jump(JumpTarget::Continue(lr), "continue@@@[Boolean(true)] "));
        t.catch_clause(tr, 1, 1, "RuntimeException", |t| t.jump(JumpTarget::Break(lr), "break@@@[Boolean(true)] "));
        t.a.exit_try_expression(&mut t.h, true);
        t.val_int("y", 0, 2);
    });
    t.a.exit_while_loop(&mut t.h, lr);
    t.val_int("z", 0, 3);
    t.finish();
    t.a.exit_file(&mut t.h);

    let roots = root_graphs(t.a.cfg());
    let out = render_graphs(t.a.cfg(), &t.h, "tryCatch.kt", &roots, &RenderOptions::default()).replace("test.kt", "tryCatch.kt");
    let expected = std::fs::read_to_string(kotlin_repo().join("compiler/testData/diagnostics/tests/cfg/tryCatch.dot")).expect("Kotlin checkout with test data");
    assert_eq!(out.trim_end(), expected.trim_end());
}

impl T {
    /// `callee(args)` without contracts: `args` resolves the arguments.
    fn plain_call(&mut self, label: &str, ty: TypeId, args: impl FnOnce(&mut T)) -> ExprRef {
        let call = self.expr(ExprShape::Other, Some(ty), label);
        self.a.enter_call_arguments(&mut self.h, call, true, &[]);
        args(self);
        self.a.exit_call_arguments(&mut self.h);
        self.a.enter_function_call(&mut self.h, call);
        self.a.exit_function_call(&mut self.h, call, true, true);
        call
    }

    fn label_decl(&mut self, name: &str, label: &str, ty: TypeId) -> (DeclKey, CallableSymbol) {
        let d = self.nth_decl(name, 0);
        self.h.decl_labels.insert(d, label.into());
        let s = self.local_with_info(d, name, ty, PropertyInfo { is_local: true, is_effectively_local: true, is_final: true, ..Default::default() });
        (d, s)
    }
}

/// compiler/testData/diagnostics/tests/cfg/variableInitializedInTryBlock.kt: `return` through `finally`.
#[test]
fn dump_variable_initialized_in_try_block() {
    let src = std::fs::read_to_string(kotlin_repo().join("compiler/testData/diagnostics/tests/cfg/variableInitializedInTryBlock.kt")).expect("Kotlin checkout with test data");
    let mut t = T::new(&src);
    let length = local_symbol("length", CallableKind::Property, st().int);
    t.h.vars.insert(length, VariableDeclInfo::Property(PropertyInfo { is_final: true, ..Default::default() }));
    t.a.enter_file(&mut t.h, true);

    // fun test()
    t.start();
    let (bd, bs) = t.label_decl("b", "lval b: R|kotlin/Boolean|", st().boolean);
    t.a.enter_local_variable_declaration(&mut t.h, bd);
    t.a.exit_local_variable_declaration(&mut t.h, bd, bs, None, true);
    let tr = t.expr(ExprShape::Other, Some(st().unit), "try");
    t.a.enter_try_expression(&mut t.h, tr, 0, true);
    t.block(|t| {
        let (sd, ss) = t.label_decl("s", "lval s: R|kotlin/String|", st().string);
        t.a.enter_local_variable_declaration(&mut t.h, sd);
        let elvis = t.expr(ExprShape::Other, Some(st().string), "elvis");
        let lhs_id = ExprRef(t.h.exprs.len() as u32);
        t.a.enter_elvis(elvis, lhs_id);
        let lhs = t.plain_call("R|/getStringOrNull|()", ns(), |_| {});
        assert_eq!(lhs, lhs_id);
        t.a.exit_elvis_lhs(&mut t.h, elvis, lhs);
        let f = t.f;
        t.jump(JumpTarget::Return { function: f, is_anonymous: false }, "^test Unit");
        let rhs = ExprRef(t.h.exprs.len() as u32 - 1);
        t.a.exit_elvis(&mut t.h, elvis, lhs, rhs, false, true);
        t.a.exit_local_variable_declaration(&mut t.h, sd, ss, Some(elvis), false);
        // b = s.length != 0
        t.a.enter_equality_operator_call();
        let recv = t.labeled_access(ss, "R|<local>/s|");
        let len = t.expr(
            ExprShape::Resolvable { callee: Some(T::callee(length)), dispatch_receiver: Some(recv), extension_receiver: None, is_property_access: true },
            Some(st().int),
            "R|kotlin/String.length|",
        );
        t.a.exit_qualified_access_expression(&mut t.h, len);
        t.a.exit_equality_operator_lhs();
        let zero = t.int(0);
        let ne = t.expr(ExprShape::Other, Some(st().boolean), "!=");
        t.a.exit_equality_operator_call(&mut t.h, ne, EqualityOperator::NotEq, len, zero, true);
        let lvalue = t.expr(ExprShape::Resolvable { callee: Some(T::callee(bs)), dispatch_receiver: None, extension_receiver: None, is_property_access: true }, Some(st().boolean), "b");
        let assign = t.expr(ExprShape::Other, None, "R|<local>/b|");
        t.a.exit_variable_assignment(&mut t.h, assign, lvalue, ne, Some(DfaSymbol::Callable(bs)));
    });
    t.a.exit_try_main_block(&mut t.h);
    t.a.enter_finally_block(&mut t.h);
    t.block(|t| {
        t.plain_call("R|/test|()", st().unit, |_| {});
    });
    t.a.exit_finally_block(&mut t.h);
    t.a.exit_try_expression(&mut t.h, true);
    t.plain_call("R|/takeBoolean|(...)", st().unit, |t| {
        t.labeled_access(bs, "R|<local>/b|");
    });
    t.finish();

    // fun takeBoolean(b: Boolean) {}
    t.switch_to(1);
    t.start();
    t.finish();

    // fun getStringOrNull(): String? { return "hello" }
    t.switch_to(2);
    t.start();
    let f = t.f;
    let target = JumpTarget::Return { function: f, is_anonymous: false };
    t.a.enter_jump(target);
    let hello = t.expr(ExprShape::Literal(LiteralConst::Other), Some(st().string), "String(hello)");
    t.a.exit_literal_expression(&mut t.h, hello);
    let ret = t.expr(ExprShape::Other, Some(st().nothing), "^getStringOrNull String(hello)");
    t.a.exit_jump(&mut t.h, ret, target);
    t.finish();
    t.a.exit_file(&mut t.h);

    let roots = root_graphs(t.a.cfg());
    let out = render_graphs(t.a.cfg(), &t.h, "variableInitializedInTryBlock.kt", &roots, &RenderOptions::default()).replace("test.kt", "variableInitializedInTryBlock.kt");
    let expected = std::fs::read_to_string(kotlin_repo().join("compiler/testData/diagnostics/tests/cfg/variableInitializedInTryBlock.dot")).expect("Kotlin checkout with test data");
    assert_eq!(out.trim_end(), expected.trim_end());
}

/// Joins cost O(changes): a long function with many smart-cast variables and branches.
#[test]
fn long_function_scales() {
    let mut t = T::new("fun f() {}");
    let n = 2000;
    let vars: Vec<CallableSymbol> = (0..n).map(|i| t.param(&format!("p{}", i), ns())).collect();
    t.start();
    let start = std::time::Instant::now();
    for v in &vars {
        let v = *v;
        // if (v != null) { v } else { v = ... }-like branching: two-way joins over a growing flow.
        t.if_(|t| t.eq_null(v, false), |t| assert_eq!(t.stable_types(v), vec![st().any]), Some(Box::new(|_: &mut T| {})));
        t.if_(|t| t.eq_null(v, true), |t| t.return_(), None);
    }
    assert_eq!(t.stable_types(vars[0]), vec![st().any]);
    assert_eq!(t.stable_types(vars[n - 1]), vec![st().any]);
    let elapsed = start.elapsed();
    // The function exit joins all `return` flows (quadratic upstream too); only the body is timed.
    t.finish();
    assert!(elapsed < std::time::Duration::from_secs(10), "took {:?}", elapsed);
}

/// The workload of `long_function_scales`, the whole function (with its exit join) included.
fn long_function_workload(n: usize) {
    let mut t = T::new("fun f() {}");
    let vars: Vec<CallableSymbol> = (0..n).map(|i| t.param(&format!("p{}", i), ns())).collect();
    t.start();
    for v in &vars {
        let v = *v;
        t.if_(|t| t.eq_null(v, false), |t| assert_eq!(t.stable_types(v), vec![st().any]), Some(Box::new(|_: &mut T| {})));
        t.if_(|t| t.eq_null(v, true), |t| t.return_(), None);
    }
    assert_eq!(t.stable_types(vars[n - 1]), vec![st().any]);
    t.finish();
}

/// Benchmark compared with the Go port's `BenchmarkLongFunction`:
/// `cargo test --release -p ktrs_resolve --lib dfa::tests::bench_long_function -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_long_function() {
    let iters: u32 = std::env::var("KTRS_DFA_BENCH_ITERS").ok().and_then(|s| s.parse().ok()).unwrap_or(10);
    long_function_workload(2000);
    let start = std::time::Instant::now();
    for _ in 0..iters {
        long_function_workload(2000);
    }
    println!("dfa long_function(2000): {:.3} ms/iter", start.elapsed().as_secs_f64() * 1e3 / iters as f64);
}
