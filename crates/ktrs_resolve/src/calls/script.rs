//! Call resolution scripts (`ktrs-oracle calls <script> <classpath>...`): Kotlin declarations
//! and expressions in a tiny s-expression syntax resolved by the test driver of `tests.rs`
//! (a body resolution stand-in), one output line per resolved node. The Go side
//! (`go/internal/oracle/callscript.go`) runs the same scripts; outputs must match.
//!
//! Script: `language <major>.<minor>`, the Kotlin source, a line `%%`, then one expression per
//! line: `1`, `1L`, `"s"`, `null`, `kprop`, a name, `(. RECV NAME)`, `(c NAME ARG...)`,
//! `(m RECV NAME ARG...)` (`c!` / `m!`: the last argument is a trailing lambda),
//! `(ct TYPE NAME ARG...)`, `(fn (PARAM...) STMT...)`, `(ref RECV|_ NAME)`.

#![allow(dead_code)]

use std::rc::Rc;

use ktrs_sema::hir::{ArgumentKind, BodyId, CallOrigin, DeclId, FileId, Source};
use ktrs_sema::name::{CallableId, FqName, Name};
use ktrs_sema::symbols::{CallableData, CallableKind, CallableSymbol, Origin, SessionId};
use ktrs_sema::typesystem::{integer_literals, LanguageVersion};
use ktrs_sema::types::TypeId;

use crate::harness::{build, MemoryModule};
use crate::member_scopes::concurrent::leak;
use crate::member_scopes::resolver_env::{run_status, scope_sessions};
use crate::scopes::Scope;
use crate::session::{LanguageVersionSettings, Resolver};
use crate::tower_data::{FirLocalScope, FirTowerDataContext, FirTowerDataElement, ImplicitValue, ImplicitValueRef, TowerScope};

use super::call_info::{CallArgument, CallInfoInit, CallKind, CallSite, ExplicitReceiver, ImplicitInvokeMode, TypeArgument};
use super::call_resolver::{resolve_call_and_select_candidate, resolve_variable_access_and_select_candidate, NamedReference, VariableAccessResult};
use super::candidate::{CandidateRef, CandidateSymbol};
use super::completion::{complete_call, CompletionWrite, InvokeReceiverRequest, LambdaAnalysisRequest, LambdaAnalysisResult};
use super::{AnonymousFunctionInfo, CallResolutionSession, CallableReferenceInfo, ContainingDeclaration, ExprKind, ExprRef, ResolutionHost, ResolutionMode, ResolvedQualifier};

// ----------------------------------------------------------------------------- expressions

/// A test expression.
#[derive(Clone, Debug)]
enum E {
    Int(i64),
    LongLit(i64),
    Str,
    Null,
    Name(&'static str),
    /// `recv.name` (property access on a receiver).
    Prop(Box<E>, &'static str),
    Call { recv: Option<Box<E>>, name: &'static str, args: Vec<E>, type_args: Vec<&'static str>, trailing_lambda: bool },
    /// `{ params -> body }` (`params` empty: no explicit parameter list).
    Lambda { params: Vec<&'static str>, body: Vec<E> },
    /// An expression of type `kotlin.reflect.KProperty<*>` (the property of a delegate call).
    KPropertyStub,
    /// `recv::name` / `::name` (`recv` is a qualifier name or expression).
    Ref { recv: Option<Box<E>>, name: &'static str },
}

fn call(name: &'static str, args: Vec<E>) -> E {
    E::Call { recv: None, name, args, type_args: vec![], trailing_lambda: false }
}
fn mcall(recv: E, name: &'static str, args: Vec<E>) -> E {
    E::Call { recv: Some(Box::new(recv)), name, args, type_args: vec![], trailing_lambda: false }
}
fn tcall(recv: Option<E>, name: &'static str, args: Vec<E>) -> E {
    E::Call { recv: recv.map(Box::new), name, args, type_args: vec![], trailing_lambda: true }
}
fn lambda(params: Vec<&'static str>, body: Vec<E>) -> E {
    E::Lambda { params, body }
}

/// A node of the resolved expression arena.
struct Node {
    kind: ExprKind,
    ty: Option<TypeId>,
    callee: Option<CandidateSymbol>,
    /// Unresolved lambda body and parameter names.
    lambda: Option<(Vec<&'static str>, Vec<E>)>,
}

// ----------------------------------------------------------------------------- environment

struct Env {
    resolver: &'static Resolver,
    session: &'static CallResolutionSession,
    file: FileId,
    file_scopes: Vec<Scope>,
}

fn build_env(source: &str, version: LanguageVersion, classpath: &[std::path::PathBuf]) -> Result<Env, String> {
    let language = LanguageVersionSettings { language_version: version, ..LanguageVersionSettings::default() };
    let module = MemoryModule { name: "main".into(), files: vec![("test.kt".into(), source.to_string())], dependencies: vec![], friends: vec![], language };
    let project = build(&[module], classpath);
    let diagnostics = project.run_header_phases();
    if !diagnostics.is_empty() {
        return Err(format!("header diagnostics: {diagnostics:?}"));
    }
    let resolver: &'static Resolver = leak(project.resolver);
    let sessions = scope_sessions(resolver);
    run_status(resolver, &sessions);
    let session = CallResolutionSession::new(resolver, sessions[0]);
    let file_scopes = crate::scopes::file_scopes(resolver, SessionId(0), 0).scopes.clone();
    Ok(Env { resolver, session, file: FileId::new(0), file_scopes })
}

/// The test driver (body resolution stand-in).
struct TestHost<'e> {
    env: &'e Env,
    nodes: Vec<Node>,
    tower: FirTowerDataContext,
    containing: Vec<ContainingDeclaration>,
    locals: Vec<(Name, CallableSymbol)>,
    errors: Vec<String>,
    pcla: Vec<super::completion::pcla::PclaSessionRef>,
    delegate: Option<super::completion::delegate::DelegateSessionRef>,
}

impl<'e> TestHost<'e> {
    fn new(env: &'e Env) -> TestHost<'e> {
        let mut tower = FirTowerDataContext::new();
        let elements: Vec<FirTowerDataElement> = env.file_scopes.iter().rev().map(|s| FirTowerDataElement::of_scope(TowerScope::Classifier(s.clone()), false)).collect();
        tower = tower.add_non_local_tower_data_elements(&elements);
        tower = tower.add_local_scope(FirLocalScope::new());
        TestHost { env, nodes: Vec::new(), tower, containing: Vec::new(), locals: Vec::new(), errors: Vec::new(), pcla: Vec::new(), delegate: None }
    }

    fn alloc(&mut self, kind: ExprKind, ty: Option<TypeId>) -> ExprRef {
        self.nodes.push(Node { kind, ty, callee: None, lambda: None });
        ExprRef(self.nodes.len() as u32 - 1)
    }

    fn local(&mut self, name: &str, ty: TypeId) -> CallableSymbol {
        let n = Name::identifier(name);
        let mut d = CallableData::new(CallableKind::LocalVariable, CallableId::top_level(FqName::ROOT, n), Origin::Local { session: SessionId(0), file: self.env.file, body: BodyId::new(0), decl: DeclId::new(0) });
        d.dispatch_class = None;
        let s = CallableSymbol::alloc(d);
        s.data().return_type.set(ty).expect("fresh");
        self.locals.push((n, s));
        self.tower = self.tower.add_local_variable(n, s);
        s
    }

    fn type_of(&self, e: ExprRef) -> TypeId {
        self.nodes[e.0 as usize].ty.expect("resolved expression")
    }

    fn apply(&mut self, writes: Vec<CompletionWrite>) {
        for w in writes {
            match w {
                CompletionWrite::Call(c) => {
                    let n = &mut self.nodes[c.expr.0 as usize];
                    n.ty = Some(c.result_type);
                    n.callee = Some(c.candidate.symbol());
                    if let ExprKind::Other { candidate } = &mut n.kind {
                        *candidate = None;
                    }
                }
                CompletionWrite::Lambda(l) => self.nodes[l.expr.0 as usize].ty = Some(l.function_type),
                CompletionWrite::CallableReference(r) => {
                    let n = &mut self.nodes[r.expr.0 as usize];
                    n.ty = Some(r.resolved_type);
                    n.callee = r.call.map(|c| c.candidate.symbol());
                }
                CompletionWrite::ExpressionType { expr, ty } => self.nodes[expr.0 as usize].ty = Some(ty),
                CompletionWrite::SubstituteAfterPcla { substitutor, .. } => {
                    let ctx = self.env.session.ctx;
                    for n in &mut self.nodes {
                        if let Some(t) = n.ty {
                            n.ty = Some(substitutor.0.substitute_or_self(ctx, t));
                        }
                    }
                }
            }
        }
    }

    /// Completes a call with a candidate and stores the result.
    fn complete(&mut self, e: ExprRef, candidate: &CandidateRef, mode: &ResolutionMode) {
        let result = complete_call(self, candidate, mode);
        self.nodes[e.0 as usize].ty = Some(result.result_type);
        self.nodes[e.0 as usize].callee = Some(candidate.symbol());
        if result.writes.is_empty() {
            self.nodes[e.0 as usize].kind = ExprKind::Other { candidate: Some(candidate.clone()) };
        } else {
            self.apply(result.writes);
        }
    }

    fn resolve(&mut self, e: &E, mode: ResolutionMode) -> ExprRef {
        let s = self.env.session;
        match e {
            E::Int(v) => {
                let t = integer_literals::create_constant(*v, false, |_| true);
                let t = if matches!(mode, ResolutionMode::ReceiverResolution { for_callable_reference: false }) {
                    integer_literals::create_operator(false, false)
                } else if mode.force_full_completion() {
                    integer_literals::approximate_integer_literal_type(t, mode.expected_type())
                } else {
                    t
                };
                self.alloc(ExprKind::Literal { rendered_value: v.to_string(), is_null: false }, Some(t))
            }
            E::LongLit(_) => self.alloc(ExprKind::Literal { rendered_value: "1L".into(), is_null: false }, Some(s.ctx.class_type(ktrs_sema::standard::standard_class_ids().long, false))),
            E::Str => self.alloc(ExprKind::Literal { rendered_value: "s".into(), is_null: false }, Some(s.ctx.class_type(ktrs_sema::standard::standard_class_ids().string, false))),
            E::Null => self.alloc(ExprKind::Literal { rendered_value: "null".into(), is_null: true }, Some(s.ctx.nullable_nothing_type())),
            E::Name(n) => self.resolve_access(None, n, mode),
            E::KPropertyStub => {
                let t = TypeId::class(ktrs_sema::class_id!("kotlin/reflect/KProperty"), smallvec::smallvec![ktrs_sema::types::Projection::Star], false);
                self.alloc(ExprKind::Other { candidate: None }, Some(t))
            }
            E::Prop(r, n) => {
                let recv = self.resolve(r, ResolutionMode::RECEIVER_RESOLUTION);
                self.resolve_access(Some(recv), n, mode)
            }
            E::Lambda { params, body } => {
                let info = Rc::new(AnonymousFunctionInfo {
                    expr: ExprRef(self.nodes.len() as u32),
                    source: Source::NONE,
                    is_lambda: true,
                    has_explicit_parameter_list: !params.is_empty(),
                    is_trailing_lambda: false,
                    value_parameter_types: params.iter().map(|_| None).collect(),
                    value_parameter_names: params.iter().map(|p| Name::identifier(p)).collect(),
                    receiver_type: None,
                    context_parameter_types: vec![],
                    return_type: None,
                    is_suspend: false,
                    label: None,
                });
                let r = self.alloc(ExprKind::AnonymousFunction(info), None);
                self.nodes[r.0 as usize].lambda = Some((params.clone(), body.clone()));
                r
            }
            E::Ref { recv, name } => {
                let recv = recv.as_ref().map(|r| self.resolve(r, ResolutionMode::ReceiverResolution { for_callable_reference: true }));
                let id = self.nodes.len() as u32;
                let info = Rc::new(CallableReferenceInfo {
                    expr: ExprRef(id),
                    name: Name::identifier(name),
                    callee_source: Source::NONE,
                    explicit_receiver: recv,
                    has_question_mark_at_lhs: false,
                    has_resolved_type: false,
                });
                self.alloc(ExprKind::CallableReference(info), None)
            }
            E::Call { recv, name, args, type_args, trailing_lambda } => {
                let recv = recv.as_ref().map(|r| self.resolve(r, ResolutionMode::RECEIVER_RESOLUTION));
                let mut arguments = Vec::new();
                for (i, a) in args.iter().enumerate() {
                    let ae = self.resolve(a, ResolutionMode::CONTEXT_DEPENDENT);
                    let is_trailing = *trailing_lambda && i == args.len() - 1;
                    if is_trailing {
                        if let ExprKind::AnonymousFunction(f) = &mut self.nodes[ae.0 as usize].kind {
                            let mut nf = (**f).clone();
                            nf.is_trailing_lambda = true;
                            *f = Rc::new(nf);
                        }
                    }
                    arguments.push(CallArgument { expr: ae, kind: if is_trailing { ArgumentKind::TrailingLambda } else { ArgumentKind::Positional }, source: Source::NONE });
                }
                let e = self.alloc(ExprKind::Other { candidate: None }, None);
                let type_arguments: Rc<[TypeArgument]> = type_args.iter().map(|t| TypeArgument::Type { ty: self.parse_type(t), variance: ktrs_sema::types::Variance::Invariant, source: Source::NONE }).collect();
                let origin = if matches!(*name, "getValue" | "setValue" | "provideDelegate") { CallOrigin::Operator } else { CallOrigin::Regular };
                let init = CallInfoInit {
                    call_site: CallSite::FunctionCall { expr: e, origin, is_implicit_invoke: false, is_call_with_explicit_receiver: recv.is_some() },
                    call_kind: CallKind::Function,
                    name: Name::identifier(name),
                    explicit_receiver: recv.map(ExplicitReceiver::Expr),
                    arguments: arguments.into(),
                    type_arguments,
                    resolution_mode: mode.clone(),
                    origin,
                    implicit_invoke_mode: ImplicitInvokeMode::None,
                    is_used_as_get_class_receiver: false,
                };
                let result = resolve_call_and_select_candidate(self, init, Source::NONE);
                match result.reference {
                    NamedReference::WithCandidate(c) => self.complete(e, &c, &mode),
                    NamedReference::Resolved { candidate, .. } => self.complete(e, &candidate, &mode),
                    NamedReference::Error { diagnostic, candidate, .. } => {
                        self.nodes[e.0 as usize].ty = Some(s.ctx.create_error_type("call error", None));
                        self.nodes[e.0 as usize].callee = Some(candidate.symbol());
                        self.errors.push(diag_name(&diagnostic));
                    }
                }
                e
            }
        }
    }

    fn parse_type(&self, t: &str) -> TypeId {
        let s = self.env.session;
        let id = match t {
            "Int" => ktrs_sema::standard::standard_class_ids().int,
            "String" => ktrs_sema::standard::standard_class_ids().string,
            "Any" => ktrs_sema::standard::standard_class_ids().any,
            other => panic!("type {other}"),
        };
        s.ctx.class_type(id, false)
    }

    fn resolve_access(&mut self, recv: Option<ExprRef>, name: &str, mode: ResolutionMode) -> ExprRef {
        let e = self.alloc(ExprKind::Other { candidate: None }, None);
        let init = CallInfoInit {
            call_site: CallSite::PropertyAccess { expr: e },
            call_kind: CallKind::VariableAccess,
            name: Name::identifier(name),
            explicit_receiver: recv.map(ExplicitReceiver::Expr),
            arguments: Rc::new([]),
            type_arguments: Rc::new([]),
            resolution_mode: mode.clone(),
            origin: CallOrigin::Regular,
            implicit_invoke_mode: ImplicitInvokeMode::None,
            is_used_as_get_class_receiver: false,
        };
        let is_receiver = matches!(mode, ResolutionMode::ReceiverResolution { .. });
        match resolve_variable_access_and_select_candidate(self, init, Source::NONE, is_receiver) {
            VariableAccessResult::Qualifier(q) => {
                let ty = q.resolved_type;
                self.nodes[e.0 as usize].kind = ExprKind::ResolvedQualifier(Rc::new(q));
                self.nodes[e.0 as usize].ty = Some(ty);
            }
            VariableAccessResult::ReifiedTypeParameter(_) => panic!("reified type parameter"),
            VariableAccessResult::Access(NamedReference::Resolved { symbol, .. }) => {
                let t = match symbol {
                    CandidateSymbol::Callable(c) => self.return_type(c),
                    _ => panic!("symbol {symbol:?}"),
                };
                self.nodes[e.0 as usize].ty = Some(t);
                self.nodes[e.0 as usize].callee = Some(symbol);
            }
            VariableAccessResult::Access(NamedReference::WithCandidate(c)) => self.complete(e, &c, &mode),
            VariableAccessResult::Access(NamedReference::Error { diagnostic, .. }) => {
                self.nodes[e.0 as usize].ty = Some(self.env.session.ctx.create_error_type("unresolved", None));
                self.errors.push(diag_name(&diagnostic));
            }
        }
        e
    }
}

fn diag_name(d: &super::diagnostics::ConeCallDiagnostic) -> String {
    if let super::diagnostics::ConeCallDiagnostic::InapplicableCandidate { candidate, .. } = d {
        let names: Vec<String> = candidate.diagnostics().iter().map(|x| format!("{x:?}").split([' ', '{', '(']).next().unwrap_or("").to_string()).collect();
        return format!("InapplicableCandidate({})", names.join(","));
    }
    format!("{d:?}").split([' ', '{', '(']).next().unwrap_or("").to_string()
}

impl ResolutionHost for TestHost<'_> {
    fn with_callable_reference_tower_data_context(&mut self, _e: ExprRef, f: &mut dyn FnMut(&mut dyn ResolutionHost)) {
        f(self)
    }

    fn session(&self) -> &'static CallResolutionSession {
        self.env.session
    }
    fn file(&self) -> FileId {
        self.env.file
    }
    fn containing_declarations(&self) -> &[ContainingDeclaration] {
        &self.containing
    }
    fn tower_data_context(&self) -> &FirTowerDataContext {
        &self.tower
    }
    fn file_imports_scope(&self) -> &[Scope] {
        &self.env.file_scopes
    }
    fn expr_kind(&self, e: ExprRef) -> ExprKind {
        self.nodes[e.0 as usize].kind.clone()
    }
    fn resolved_type(&self, e: ExprRef) -> TypeId {
        self.type_of(e)
    }
    fn expr_source(&self, _e: ExprRef) -> Source {
        Source::NONE
    }
    fn is_implicit_unit_of_bare_return(&self, _e: ExprRef) -> bool {
        false
    }
    fn is_implicit_unit_for_empty_lambda(&self, _e: ExprRef) -> bool {
        false
    }
    fn return_type(&self, symbol: CallableSymbol) -> TypeId {
        match symbol.data().return_type.get() {
            Some(t) => *t,
            None => crate::member_scopes::copy_type::CallableCopyTypeCalculator::CalculateDeferredForceLazyResolution
                .compute_return_type(self.env.session.scope_session.env, symbol)
                .unwrap_or_else(|| panic!("no return type for {:?}", symbol.data().id)),
        }
    }
    fn build_resolved_qualifier(&mut self, qualifier: ResolvedQualifier) -> ExprRef {
        let ty = qualifier.resolved_type;
        self.alloc(ExprKind::ResolvedQualifier(Rc::new(qualifier)), Some(ty))
    }
    fn mark_qualifier_not_used_as_expression(&mut self, qualifier: ExprRef) {
        if let ExprKind::ResolvedQualifier(q) = &mut self.nodes[qualifier.0 as usize].kind {
            let q = Rc::make_mut(q);
            q.accessed_object_symbol = None;
            q.resolved_to_companion_object = false;
        }
    }
    fn mark_qualifier_resolved_to_companion_recently_fixed(&mut self, _qualifier: ExprRef) {}
    fn implicit_receiver_expression(&mut self, value: &ImplicitValueRef) -> ExprRef {
        let ty = value.ty();
        self.alloc(ExprKind::ThisReceiver { implicit_value: Some(value.clone()), is_implicit: true, bound: None }, Some(ty))
    }
    fn build_invoke_receiver(&mut self, request: InvokeReceiverRequest) -> Option<ExprRef> {
        let e = self.alloc(ExprKind::Other { candidate: None }, None);
        let c = request.candidate;
        self.complete(e, &c, &ResolutionMode::RECEIVER_RESOLUTION);
        Some(e)
    }
    fn inference_session(&self) -> Option<super::completion::InferenceSession> {
        if let Some(p) = self.pcla.last() {
            return Some(super::completion::InferenceSession::Pcla(p.clone()));
        }
        self.delegate.clone().map(super::completion::InferenceSession::Delegate)
    }
    fn matching_parameter_function_type(&self, _function: CallableSymbol) -> Option<TypeId> {
        None
    }
    fn analyze_lambda(&mut self, request: LambdaAnalysisRequest) -> LambdaAnalysisResult {
        let e = request.lambda.expr;
        let (params, body) = self.nodes[e.0 as usize].lambda.clone().expect("lambda");
        let saved = self.tower.clone();
        if let Some(p) = &request.pcla_session {
            self.pcla.push(p.clone());
        }
        self.tower = self.tower.add_local_scope(FirLocalScope::new());
        if let Some(r) = request.receiver_type {
            let owner = self.local("<anonymous>", r);
            let v: ImplicitValueRef = ImplicitValue::extension_receiver(owner, r, Source::NONE);
            self.tower = self.tower.add_receiver(None, v);
        }
        if request.need_it_parameter {
            self.local("it", request.parameters[0]);
        } else {
            for (p, t) in params.iter().zip(&request.parameters) {
                self.local(p, *t);
            }
        }
        let mut last = None;
        for (i, stmt) in body.iter().enumerate() {
            let is_last = i == body.len() - 1;
            let mode = match (is_last, request.expected_return_type) {
                (true, Some(t)) => ResolutionMode::with_expected_type(t),
                (true, None) => ResolutionMode::CONTEXT_DEPENDENT,
                (false, _) => ResolutionMode::ContextIndependent,
            };
            last = Some(self.resolve(stmt, mode));
        }
        self.tower = saved;
        if request.pcla_session.is_some() {
            self.pcla.pop();
        }
        LambdaAnalysisResult { return_expressions: last.into_iter().collect(), last_expression: last }
    }
}

// TestHost needs a list of reported errors.
impl TestHost<'_> {
    fn render(&self, e: ExprRef) -> String {
        format!("{:?}", self.type_of(e)).replace('/', ".")
    }

    fn callee(&self, e: ExprRef) -> String {
        match self.nodes[e.0 as usize].callee {
            Some(CandidateSymbol::Callable(c)) => {
                let id = c.data().id;
                let owner = id.class.map(|c| c.as_string()).unwrap_or_else(|| id.package.as_string());
                let receiver = crate::calls::symbol_utils::receiver_type(c).map(|t| format!("{t:?}.")).unwrap_or_default();
                let params: Vec<String> = crate::calls::symbol_utils::signature(c).value_parameters.iter().map(|p| format!("{:?}", p.ty)).collect();
                format!("{owner}/{receiver}{}({})", id.name.as_str(), params.join(", ")).replace('/', ".")
            }
            Some(CandidateSymbol::Class(c)) => c.class_id().as_string().replace('/', "."),
            other => format!("{other:?}"),
        }
    }
}


// ----------------------------------------------------------------------------- scripts

fn leak_str(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

struct SParser<'a> {
    s: &'a [u8],
    pos: usize,
}

impl SParser<'_> {
    fn skip(&mut self) {
        while self.pos < self.s.len() && self.s[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn atom(&mut self) -> Result<&str, String> {
        self.skip();
        let start = self.pos;
        while self.pos < self.s.len() && !self.s[self.pos].is_ascii_whitespace() && self.s[self.pos] != b'(' && self.s[self.pos] != b')' {
            self.pos += 1;
        }
        if start == self.pos {
            return Err(format!("atom expected at {}", self.pos));
        }
        std::str::from_utf8(&self.s[start..self.pos]).map_err(|e| e.to_string())
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip();
        self.s.get(self.pos).copied()
    }

    fn expect(&mut self, c: u8) -> Result<(), String> {
        if self.peek() != Some(c) {
            return Err(format!("'{}' expected at {}", c as char, self.pos));
        }
        self.pos += 1;
        Ok(())
    }

    fn exprs_until_close(&mut self) -> Result<Vec<E>, String> {
        let mut v = Vec::new();
        while self.peek() != Some(b')') {
            v.push(self.expr()?);
        }
        self.pos += 1;
        Ok(v)
    }

    fn expr(&mut self) -> Result<E, String> {
        if self.peek() != Some(b'(') {
            let a = self.atom()?;
            return Ok(match a {
                "null" => E::Null,
                "kprop" => E::KPropertyStub,
                "\"s\"" => E::Str,
                _ if a.ends_with('L') && a[..a.len() - 1].parse::<i64>().is_ok() => E::LongLit(a[..a.len() - 1].parse().expect("long")),
                _ if a.parse::<i64>().is_ok() => E::Int(a.parse().expect("int")),
                _ => E::Name(leak_str(a)),
            });
        }
        self.pos += 1;
        let head = self.atom()?.to_string();
        match head.as_str() {
            "." => {
                let r = self.expr()?;
                let n = leak_str(self.atom()?);
                self.expect(b')')?;
                Ok(E::Prop(Box::new(r), n))
            }
            "c" | "c!" | "m" | "m!" | "ct" => {
                let type_args = if head == "ct" { vec![leak_str(self.atom()?)] } else { vec![] };
                let recv = if head.starts_with('m') { Some(Box::new(self.expr()?)) } else { None };
                let name = leak_str(self.atom()?);
                let args = self.exprs_until_close()?;
                Ok(E::Call { recv, name, args, type_args, trailing_lambda: head.ends_with('!') })
            }
            "fn" => {
                self.expect(b'(')?;
                let mut params = Vec::new();
                while self.peek() != Some(b')') {
                    params.push(leak_str(self.atom()?));
                }
                self.pos += 1;
                let body = self.exprs_until_close()?;
                Ok(E::Lambda { params, body })
            }
            "ref" => {
                let recv = if self.peek() == Some(b'_') {
                    self.atom()?;
                    None
                } else {
                    Some(Box::new(self.expr()?))
                };
                let name = leak_str(self.atom()?);
                self.expect(b')')?;
                Ok(E::Ref { recv, name })
            }
            other => Err(format!("unknown form {other}")),
        }
    }
}

/// Runs a call resolution script.
pub fn run_script(script: &str, classpath: &[std::path::PathBuf]) -> Result<String, String> {
    let (head, exprs) = script.split_once("\n%%\n").ok_or("missing %% line")?;
    let (first, source) = head.split_once('\n').unwrap_or((head, ""));
    let version = match first.strip_prefix("language ").map(str::trim) {
        Some(v) => {
            let (a, b) = v.split_once('.').ok_or("language <major>.<minor>")?;
            LanguageVersion { major: a.parse().map_err(|_| "major")?, minor: b.parse().map_err(|_| "minor")? }
        }
        None => return Err("first line: language <major>.<minor>".into()),
    };
    let env = build_env(source, version, classpath)?;
    let mut out = String::new();
    for (i, line) in exprs.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let e = SParser { s: line.as_bytes(), pos: 0 }.expr()?;
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut h = TestHost::new(&env);
            let root = h.resolve(&e, ResolutionMode::ContextIndependent);
            let mut s = format!("{i} type={} callee={} errors=[{}]\n", h.render_opt(root), h.callee(root), h.errors.join(","));
            for (n, node) in h.nodes.iter().enumerate() {
                if n as u32 != root.0 && node.callee.is_some() {
                    s.push_str(&format!("{i}.{n} type={} callee={}\n", h.render_opt(ExprRef(n as u32)), h.callee(ExprRef(n as u32))));
                }
            }
            s
        }));
        match r {
            Ok(s) => out.push_str(&s),
            Err(_) => out.push_str(&format!("{i} panic\n")),
        }
    }
    Ok(out)
}

impl TestHost<'_> {
    fn render_opt(&self, e: ExprRef) -> String {
        match self.nodes[e.0 as usize].ty {
            Some(t) => format!("{t:?}").replace('/', "."),
            None => "?".into(),
        }
    }
}

/// Resolves the expressions of a script `iters` times (after building its declarations once):
/// the time per iteration and the number of expressions resolved without panicking.
pub fn bench_script(script: &str, classpath: &[std::path::PathBuf], iters: usize) -> Result<(std::time::Duration, usize), String> {
    let (head, exprs) = script.split_once("\n%%\n").ok_or("missing %% line")?;
    let (first, source) = head.split_once('\n').unwrap_or((head, ""));
    let v = first.strip_prefix("language ").ok_or("language")?.trim();
    let (a, b) = v.split_once('.').ok_or("language <major>.<minor>")?;
    let version = LanguageVersion { major: a.parse().map_err(|_| "major")?, minor: b.parse().map_err(|_| "minor")? };
    let env = build_env(source, version, classpath)?;
    let parsed: Vec<E> = exprs.lines().filter(|l| !l.trim().is_empty()).map(|l| SParser { s: l.as_bytes(), pos: 0 }.expr()).collect::<Result<_, _>>()?;
    // Expressions the driver cannot handle panic; they are left out of the measurement.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let ok: Vec<&E> = parsed
        .iter()
        .filter(|e| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut h = TestHost::new(&env);
                h.resolve(e, ResolutionMode::ContextIndependent);
            }))
            .is_ok()
        })
        .collect();
    std::panic::set_hook(hook);
    let start = std::time::Instant::now();
    for _ in 0..iters {
        for e in &ok {
            let mut h = TestHost::new(&env);
            std::hint::black_box(h.resolve(e, ResolutionMode::ContextIndependent));
        }
    }
    Ok((start.elapsed() / iters.max(1) as u32, ok.len()))
}
