//! Call resolution tests over small snippets and the real kotlin-stdlib 2.3.21 (skipped when
//! the jar is not in the local Gradle cache).
//!
//! The declarations are Kotlin sources run through the header phases and STATUS; the
//! expressions being resolved are built with a tiny expression model ([`E`]) and resolved by a
//! thin test driver ([`TestHost`]) that plays the role of the expressions transformer: it
//! resolves receivers and arguments (arguments in dependent mode), calls
//! `resolve_call_and_select_candidate` / `resolve_variable_access_and_select_candidate`, then
//! `complete_call`, and applies the completion writes.

use std::rc::Rc;
use std::sync::OnceLock;

use ktrs_sema::hir::{ArgumentKind, BodyId, CallOrigin, DeclId, FileId, Source};
use ktrs_sema::name::{CallableId, FqName, Name};
use ktrs_sema::symbols::{CallableData, CallableKind, CallableSymbol, Origin, SessionId};
use ktrs_sema::typesystem::{integer_literals, LanguageVersion};
use ktrs_sema::types::TypeId;

use crate::harness::{build, gradle_cache_jar, MemoryModule};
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

fn stdlib() -> Option<std::path::PathBuf> {
    gradle_cache_jar("org.jetbrains.kotlin", "kotlin-stdlib", "2.3.21")
}

fn env(source: &str) -> Option<Env> {
    env_with(source, LanguageVersion::KOTLIN_2_3)
}

fn env_with(source: &str, version: LanguageVersion) -> Option<Env> {
    let jar = stdlib()?;
    let language = LanguageVersionSettings { language_version: version, ..LanguageVersionSettings::default() };
    let module = MemoryModule { name: "main".into(), files: vec![("test.kt".into(), source.to_string())], dependencies: vec![], friends: vec![], language };
    let mut classpath = vec![jar];
    classpath.extend(crate::harness::jdk_image());
    let project = build(&[module], &classpath);
    let diagnostics = project.run_header_phases();
    assert!(diagnostics.is_empty(), "header diagnostics: {diagnostics:?}");
    let resolver: &'static Resolver = leak(project.resolver);
    let sessions = scope_sessions(resolver);
    run_status(resolver, &sessions);
    let session = CallResolutionSession::new(resolver, sessions[0]);
    let file_scopes = crate::scopes::file_scopes(resolver, SessionId(0), 0).scopes.clone();
    Some(Env { resolver, session, file: FileId::new(0), file_scopes })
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
                        self.nodes[e.0 as usize].ty = Some(s.ctx.create_error_type(&format!("{diagnostic:?}"), None));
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

static ENV: OnceLock<Option<Env>> = OnceLock::new();
static ENV_24: OnceLock<Option<Env>> = OnceLock::new();
static ENV_25: OnceLock<Option<Env>> = OnceLock::new();

const SOURCE: &str = r#"
package test

import test.Registry.lookup

fun foo(x: Int): String = ""
fun foo(x: Any): Int = 0
open class Base { fun member(): Int = 1 }
class Derived : Base()
fun Base.member(): String = ""
fun Base.ext(): Long = 1L
fun <T> id(x: T): T = x
class Box<T>(val value: T)
fun withReceiver(block: String.() -> Int): Int = 0
val fn: (Int) -> String = { "" }
val extFn: Int.(String) -> Boolean = { true }
@DslMarker annotation class Html
@Html class Table { fun tr(block: Tr.() -> Unit) {} }
@Html class Tr { fun td() {} }
fun table(block: Table.() -> Unit) {}
typealias IntBox = Box<Int>
typealias Pair2<X> = Pair<X, String>
object Registry { fun lookup(key: String): Int = 0 }
fun takesRunnable(r: java.lang.Runnable): Int = 0
fun named(a: Int, b: String = "", vararg rest: Long): Int = a
fun bar(x: Int) = 1
@Deprecated("gone", level = DeprecationLevel.HIDDEN) fun hidden(x: Int): String = ""
fun hidden(x: Any): Int = 0
const val BASE = 40
object Consts { const val TWO = 2; const val NAME = "n" + BASE }
const val ANSWER = BASE + Consts.TWO
const val NEG = -ANSWER * 2L
annotation class Tagged(val name: String, vararg val ids: Int, val k: kotlin.reflect.KClass<*> = Any::class)
@Tagged("x${ANSWER}", 1, 2, k = String::class) class TaggedClass
class Outer { private open class PBase { fun inherited(): Int = 0 }; class Pub : PBase() }
val pub: Outer.Pub = Outer.Pub()
open class ProtBase { protected fun prot(): Int = 1 }
class ProtSub : ProtBase()
"#;

fn with_env(f: impl FnOnce(&Env)) {
    let env = ENV.get_or_init(|| env(SOURCE));
    match env {
        Some(e) => f(e),
        None => eprintln!("kotlin-stdlib 2.3.21 not found in the Gradle cache; skipping"),
    }
}

fn check(e: E, expected_type: &str, expected_callee: &str) {
    with_env(|env| {
        let mut h = TestHost::new(env);
        let r = h.resolve(&e, ResolutionMode::ContextIndependent);
        let errors = std::mem::take(&mut h.errors);
        assert!(errors.is_empty(), "errors: {errors:?}");
        assert_eq!(h.render(r), expected_type, "type of {e:?}");
        assert_eq!(h.callee(r), expected_callee, "callee of {e:?}");
    });
}

#[test]
fn overloads_by_argument_type() {
    check(call("foo", vec![E::Int(1)]), "kotlin.String", "test.foo(kotlin.Int)");
    check(call("foo", vec![E::Str]), "kotlin.Int", "test.foo(kotlin.Any)");
}

#[test]
fn list_of_infers_type_argument() {
    check(call("listOf", vec![E::Int(1), E::Int(2)]), "kotlin.collections.List<kotlin.Int>", "kotlin.collections.listOf(kotlin.Array<out T>)");
    check(call("listOf", vec![E::Str]), "kotlin.collections.List<kotlin.String>", "kotlin.collections.listOf(T)");
    check(call("listOf", vec![call("listOf", vec![E::Int(1)])]), "kotlin.collections.List<kotlin.collections.List<kotlin.Int>>", "kotlin.collections.listOf(T)");
}

#[test]
fn generic_identity_and_constructor() {
    check(call("id", vec![E::Str]), "kotlin.String", "test.id(T)");
    check(call("Box", vec![E::Int(1)]), "test.Box<kotlin.Int>", "test.Box.<init>(T)");
}

#[test]
fn member_wins_over_extension() {
    check(mcall(call("Derived", vec![]), "member", vec![]), "kotlin.Int", "test.Base.member()");
    check(mcall(call("Derived", vec![]), "ext", vec![]), "kotlin.Long", "test.test.Base.ext()");
}

#[test]
fn println_overloads() {
    check(call("println", vec![E::Str]), "kotlin.Unit", "kotlin.io.println(kotlin.Any?)");
    check(call("println", vec![E::Int(1)]), "kotlin.Unit", "kotlin.io.println(kotlin.Int)");
    check(call("println", vec![E::Null]), "kotlin.Unit", "kotlin.io.println(kotlin.Any?)");
}

#[test]
fn max_of() {
    check(call("maxOf", vec![E::Int(1), E::Int(2)]), "kotlin.Int", "kotlin.comparisons.maxOf(kotlin.Int, kotlin.Int)");
}

#[test]
fn let_and_run_with_lambdas() {
    check(mcall(E::Str, "let", vec![]).with_trailing(lambda(vec![], vec![E::Int(1)])), "kotlin.Int", "kotlin.T.let(kotlin.Function1<T, R>)");
    check(tcall(Some(E::Str), "run", vec![lambda(vec![], vec![E::Name("length")])]), "kotlin.Int", "kotlin.T.run(kotlin.Function1<T, R>)");
}

#[test]
fn map_over_list() {
    check(
        tcall(Some(call("listOf", vec![E::Int(1)])), "map", vec![lambda(vec![], vec![E::Str])]),
        "kotlin.collections.List<kotlin.String>",
        "kotlin.collections.kotlin.collections.Iterable<T>.map(kotlin.Function1<T, R>)",
    );
}

#[test]
fn invoke_on_property_of_function_type() {
    check(call("fn", vec![E::Int(1)]), "kotlin.String", "kotlin.Function1.invoke(kotlin.Int)");
}

#[test]
fn callable_references() {
    // `listOf("").map(String::length)`
    check(
        mcall(call("listOf", vec![E::Str]), "map", vec![E::Ref { recv: Some(Box::new(E::Name("String"))), name: "length" }]),
        "kotlin.collections.List<kotlin.Int>",
        "kotlin.collections.kotlin.collections.Iterable<T>.map(kotlin.Function1<T, R>)",
    );
    // `listOf(1).map(::foo)` picks `foo(Int): String`.
    check(
        mcall(call("listOf", vec![E::Int(1)]), "map", vec![E::Ref { recv: None, name: "foo" }]),
        "kotlin.collections.List<kotlin.String>",
        "kotlin.collections.kotlin.collections.Iterable<T>.map(kotlin.Function1<T, R>)",
    );
}

#[test]
fn unresolved_reference() {
    with_env(|env| {
        let mut h = TestHost::new(env);
        h.resolve(&call("doesNotExist", vec![]), ResolutionMode::ContextIndependent);
        assert_eq!(h.errors, vec!["UnresolvedName".to_string()]);
    });
}

#[test]
fn local_variable_access() {
    with_env(|env| {
        let mut h = TestHost::new(env);
        let int = env.session.ctx.class_type(ktrs_sema::standard::standard_class_ids().int, false);
        h.local("x", int);
        let r = h.resolve(&call("foo", vec![E::Name("x")]), ResolutionMode::ContextIndependent);
        assert!(h.errors.is_empty(), "{:?}", h.errors);
        assert_eq!(h.callee(r), "test.foo(kotlin.Int)");
    });
}

impl E {
    fn with_trailing(self, l: E) -> E {
        match self {
            E::Call { recv, name, mut args, type_args, .. } => {
                args.push(l);
                E::Call { recv, name, args, type_args, trailing_lambda: true }
            }
            other => other,
        }
    }
}

#[test]
fn plus_on_collections() {
    check(mcall(call("listOf", vec![E::Int(1)]), "plus", vec![call("listOf", vec![E::Int(2)])]), "kotlin.collections.List<kotlin.Int>", "kotlin.collections.kotlin.collections.Collection<T>.plus(kotlin.collections.Iterable<T>)");
}

#[test]
fn apply_returns_receiver() {
    check(tcall(Some(E::Str), "apply", vec![lambda(vec![], vec![E::Name("length")])]), "kotlin.String", "kotlin.T.apply(kotlin.Function1<T, kotlin.Unit>)");
}

#[test]
fn explicit_type_arguments() {
    check(E::Call { recv: None, name: "id", args: vec![E::Int(1)], type_args: vec!["Any"], trailing_lambda: false }, "kotlin.Any", "test.id(T)");
}

#[test]
fn defaults_and_varargs() {
    check(call("named", vec![E::Int(1)]), "kotlin.Int", "test.named(kotlin.Int, kotlin.String, kotlin.LongArray)");
    check(call("named", vec![E::Int(1), E::Str, E::Int(2), E::Int(3)]), "kotlin.Int", "test.named(kotlin.Int, kotlin.String, kotlin.LongArray)");
}

#[test]
fn for_each_on_iterable_and_lambda_parameter() {
    check(tcall(Some(call("listOf", vec![E::Str])), "forEach", vec![lambda(vec!["s"], vec![mcall(E::Name("s"), "length", vec![]).as_prop()])]), "kotlin.Unit", "kotlin.collections.kotlin.collections.Iterable<T>.forEach(kotlin.Function1<T, kotlin.Unit>)");
}

#[test]
fn argument_type_mismatch_is_inapplicable() {
    with_env(|env| {
        let mut h = TestHost::new(env);
        h.resolve(&call("bar", vec![E::Str]), ResolutionMode::ContextIndependent);
        assert_eq!(h.errors, vec!["InapplicableCandidate(ArgumentTypeMismatch)".to_string()]);
    });
}

impl E {
    /// `recv.name()` written as a property access `recv.name`.
    fn as_prop(self) -> E {
        match self {
            E::Call { recv: Some(r), name, .. } => E::Prop(r, name),
            other => other,
        }
    }
}

#[test]
fn flat_map_overload_by_lambda_return_type() {
    with_env(|env| {
        let mut h = TestHost::new(env);
        let r = h.resolve(&tcall(Some(call("listOf", vec![E::Int(1)])), "flatMap", vec![lambda(vec![], vec![call("listOf", vec![E::Str])])]), ResolutionMode::ContextIndependent);
        assert!(h.errors.is_empty(), "{:?}", h.errors);
        assert_eq!(h.render(r), "kotlin.collections.List<kotlin.String>");
    });
}

#[test]
fn build_list_with_pcla() {
    check(call("buildList", vec![lambda(vec![], vec![call("add", vec![E::Int(1)])])]).with_trailing_last(), "kotlin.collections.List<kotlin.Int>", "kotlin.collections.buildList(kotlin.Function1<kotlin.collections.MutableList<E>, kotlin.Unit>)");
}

#[test]
fn build_map_with_pcla() {
    check(call("buildMap", vec![lambda(vec![], vec![call("put", vec![E::Str, E::Int(1)])])]).with_trailing_last(), "kotlin.collections.Map<kotlin.String, kotlin.Int>", "kotlin.collections.buildMap(kotlin.Function1<kotlin.collections.MutableMap<K, V>, kotlin.Unit>)");
}

#[test]
fn sequence_builder_with_pcla() {
    check(call("sequence", vec![lambda(vec![], vec![call("yield", vec![E::Str])])]).with_trailing_last(), "kotlin.sequences.Sequence<kotlin.String>", "kotlin.sequences.sequence(kotlin.coroutines.SuspendFunction1<kotlin.sequences.SequenceScope<T>, kotlin.Unit>)");
}

impl E {
    fn with_trailing_last(self) -> E {
        match self {
            E::Call { recv, name, args, type_args, .. } => E::Call { recv, name, args, type_args, trailing_lambda: true },
            other => other,
        }
    }
}

#[test]
fn delegate_inference_by_lazy() {
    // `val x by lazy { 1 }`: the delegate in `Delegate` mode, then `getValue` in the session.
    with_env(|env| {
        let mut h = TestHost::new(env);
        let lazy_call = h.resolve(&call("lazy", vec![lambda(vec![], vec![E::Int(1)])]).with_trailing_last(), ResolutionMode::Delegate);
        let session = super::completion::delegate::DelegateSession::new(&h, Some(lazy_call));
        h.delegate = Some(session.clone());
        let get_value = E::Call { recv: None, name: "getValue", args: vec![E::Null, E::KPropertyStub], type_args: vec![], trailing_lambda: false };
        // The receiver is the delegate expression already resolved: resolve `getValue` on it.
        let g = {
            let recv = lazy_call;
            let E::Call { args, .. } = get_value else { unreachable!() };
            let a0 = h.resolve(&args[0], ResolutionMode::CONTEXT_DEPENDENT);
            let a1 = h.resolve(&args[1], ResolutionMode::CONTEXT_DEPENDENT);
            let e = h.alloc(ExprKind::Other { candidate: None }, None);
            let init = CallInfoInit {
                call_site: CallSite::FunctionCall { expr: e, origin: CallOrigin::Operator, is_implicit_invoke: false, is_call_with_explicit_receiver: true },
                call_kind: CallKind::Function,
                name: Name::identifier("getValue"),
                explicit_receiver: Some(ExplicitReceiver::Expr(recv)),
                arguments: vec![CallArgument::positional(a0, Source::NONE), CallArgument::positional(a1, Source::NONE)].into(),
                type_arguments: Rc::new([]),
                resolution_mode: ResolutionMode::ContextIndependent,
                origin: CallOrigin::Operator,
                implicit_invoke_mode: ImplicitInvokeMode::None,
                is_used_as_get_class_receiver: false,
            };
            match resolve_call_and_select_candidate(&mut h, init, Source::NONE).reference {
                NamedReference::WithCandidate(c) => h.complete(e, &c, &ResolutionMode::ContextIndependent),
                other => panic!("getValue: {:?}", other.diagnostic()),
            }
            e
        };
        h.delegate = None;
        match session.complete_session_or_postpone_if_non_root(&mut h) {
            super::completion::delegate::DelegateCompletion::Completed { writes, .. } => h.apply(writes),
            _ => panic!("root session"),
        }
        assert!(h.errors.is_empty(), "{:?}", h.errors);
        assert_eq!(h.render(g), "kotlin.Int");
        assert_eq!(h.render(lazy_call), "kotlin.Lazy<kotlin.Int>");
    });
}

#[test]
fn sam_conversion_of_lambda_argument() {
    check(call("Thread", vec![lambda(vec![], vec![E::Int(1)])]).with_trailing_last(), "java.lang.Thread", "java.lang.Thread.Thread(ft<java.lang.Runnable, java.lang.Runnable?>)");
    check(call("takesRunnable", vec![lambda(vec![], vec![E::Int(1)])]), "kotlin.Int", "test.takesRunnable(java.lang.Runnable)");
}

#[test]
fn sam_constructor() {
    check(call("Runnable", vec![lambda(vec![], vec![E::Int(1)])]).with_trailing_last(), "java.lang.Runnable", "java.lang.Runnable(kotlin.Function0<kotlin.Unit>)");
}

#[test]
fn java_static_via_qualifier() {
    check(mcall(E::Prop(Box::new(E::Prop(Box::new(E::Name("java")), "time")), "LocalDate"), "now", vec![]), "ft<java.time.LocalDate, java.time.LocalDate?>", "java.time.LocalDate.now()");
}

#[test]
fn integer_literal_operators() {
    // `1 + 2L`: the wrapped `plus(Int)` does not apply to a Long argument.
    check(mcall(E::Int(1), "plus", vec![E::LongLit(2)]), "kotlin.Long", "kotlin.Int.plus(kotlin.Long)");
    // `0xFF.toByte()`
    check(mcall(E::Int(255), "toByte", vec![]), "kotlin.Byte", "kotlin.Int.toByte()");
    // `1 + 2` resolves to the wrapped `Int.plus(Int)`.
    with_env(|env| {
        let mut h = TestHost::new(env);
        let r = h.resolve(&mcall(E::Int(1), "plus", vec![E::Int(2)]), ResolutionMode::CONTEXT_DEPENDENT);
        assert!(h.errors.is_empty(), "{:?}", h.errors);
        // The writer approximates the operator type of a completed top-level call.
        assert_eq!(h.render(r), "kotlin.Int");
        let CandidateSymbol::Callable(c) = h.nodes[r.0 as usize].callee.expect("callee") else { panic!() };
        assert!(super::integer_operators::is_wrapped_integer_operator(c));
    });
}

#[test]
fn dsl_scope_violation() {
    with_env(|env| {
        let mut h = TestHost::new(env);
        h.resolve(&tcall(None, "table", vec![lambda(vec![], vec![tcall(None, "tr", vec![lambda(vec![], vec![call("td", vec![])])])])]), ResolutionMode::ContextIndependent);
        assert!(h.errors.is_empty(), "{:?}", h.errors);
        // `tr` of the outer `Table` receiver inside `Tr.()` violates the source `@Html` DSL marker.
        let mut h = TestHost::new(env);
        h.resolve(&tcall(None, "table", vec![lambda(vec![], vec![tcall(None, "tr", vec![lambda(vec![], vec![tcall(None, "tr", vec![lambda(vec![], vec![])])])])])]), ResolutionMode::ContextIndependent);
        assert!(h.errors.iter().any(|e| e == "InapplicableCandidate(DslScopeViolation)"), "{:?}", h.errors);
    });
}

#[test]
fn source_deprecated_hidden() {
    check(call("hidden", vec![E::Int(1)]), "kotlin.Int", "test.hidden(kotlin.Any)");
}

#[test]
fn source_constants_and_annotation_arguments() {
    use ktrs_sema::symbols::ConstValue as C;
    with_env(|env| {
        let r = env.resolver;
        let top = |name: &str| {
            let mut out = crate::providers::Callables::new();
            r.top_level_callables(SessionId(0), FqName::parse("test"), Name::identifier(name), &mut out);
            out[0]
        };
        let value = |name: &str| crate::phases::annotations::const_value(r, top(name));
        assert_eq!(value("BASE"), Some(C::Int(40)));
        assert_eq!(value("ANSWER"), Some(C::Int(42)));
        assert_eq!(value("NEG"), Some(C::Long(-84)));
        let class = r.class_like(SessionId(0), ktrs_sema::name::ClassId::top_level(FqName::parse("test"), Name::identifier("TaggedClass"))).expect("TaggedClass");
        let annotations = class.data().annotations.get().expect("published");
        assert_eq!(annotations.len(), 1);
        let a = &annotations[0];
        assert_eq!(a.class_id.short_name().as_str(), "Tagged");
        let arg = |n: &str| a.arguments.iter().find(|(k, _)| k.as_str() == n).map(|(_, v)| v.clone());
        assert_eq!(arg("name"), Some(C::String("x42".into())));
        assert_eq!(arg("ids"), Some(C::Array(vec![C::Int(1), C::Int(2)])));
        assert!(matches!(arg("k"), Some(C::Class(_))));
    });
}

#[test]
fn visibility_through_receiver() {
    // A public member inherited from a private class is visible through a public subclass
    // (`parentDeclarationSequence` starts from the receiver's class representation).
    check(mcall(E::Name("pub"), "inherited", vec![]), "kotlin.Int", "test.Outer.PBase.inherited()");
    with_env(|env| {
        let mut h = TestHost::new(env);
        h.resolve(&mcall(call("ProtSub", vec![]), "prot", vec![]), ResolutionMode::ContextIndependent);
        assert_eq!(h.errors, vec!["Visibility".to_string()]);
    });
}

#[test]
fn imported_object_member() {
    check(call("lookup", vec![E::Str]), "kotlin.Int", "test.Registry.lookup(kotlin.String)");
}

#[test]
fn type_alias_constructors() {
    check(call("IntBox", vec![E::Int(1)]), "test.Box<kotlin.Int>", "test.Box.<init>(kotlin.Int)");
    check(call("Pair2", vec![E::Int(1), E::Str]), "kotlin.Pair<kotlin.Int, kotlin.String>", "kotlin.Pair.Pair(X, kotlin.String)");
}

#[test]
fn language_version_2_4_lexicographic_readiness() {
    let env = ENV_24.get_or_init(|| env_with(SOURCE, LanguageVersion::KOTLIN_2_4));
    let Some(env) = env else { return };
    let cases: Vec<(E, &str)> = vec![
        (call("listOf", vec![call("listOf", vec![E::Int(1)])]), "kotlin.collections.List<kotlin.collections.List<kotlin.Int>>"),
        (tcall(Some(call("listOf", vec![E::Int(1)])), "map", vec![lambda(vec![], vec![E::Str])]), "kotlin.collections.List<kotlin.String>"),
        (call("buildList", vec![lambda(vec![], vec![call("add", vec![E::Int(1)])])]).with_trailing_last(), "kotlin.collections.List<kotlin.Int>"),
        (tcall(Some(call("listOf", vec![E::Int(1)])), "flatMap", vec![lambda(vec![], vec![call("listOf", vec![E::Str])])]), "kotlin.collections.List<kotlin.String>"),
    ];
    for (e, expected) in cases {
        let mut h = TestHost::new(env);
        let r = h.resolve(&e, ResolutionMode::ContextIndependent);
        assert!(h.errors.is_empty(), "{e:?}: {:?}", h.errors);
        assert_eq!(h.render(r), expected, "{e:?}");
    }
}

#[test]
fn language_version_2_5_inference() {
    let env = ENV_25.get_or_init(|| env_with(SOURCE, LanguageVersion::KOTLIN_2_5));
    let Some(env) = env else { return };
    let cases: Vec<(E, &str)> = vec![
        (call("listOf", vec![call("listOf", vec![E::Int(1)])]), "kotlin.collections.List<kotlin.collections.List<kotlin.Int>>"),
        (tcall(Some(call("listOf", vec![E::Int(1)])), "map", vec![lambda(vec![], vec![E::Str])]), "kotlin.collections.List<kotlin.String>"),
        (call("buildList", vec![lambda(vec![], vec![call("add", vec![E::Int(1)])])]).with_trailing_last(), "kotlin.collections.List<kotlin.Int>"),
        (call("maxOf", vec![E::Int(1), E::Int(2)]), "kotlin.Int"),
        (mcall(call("listOf", vec![E::Str]), "sorted", vec![]), "kotlin.collections.List<kotlin.String>"),
        (mcall(call("listOf", vec![E::Str]), "maxOrNull", vec![]), "kotlin.String?"),
    ];
    for (e, expected) in cases {
        let mut h = TestHost::new(env);
        let r = h.resolve(&e, ResolutionMode::ContextIndependent);
        assert!(h.errors.is_empty(), "{e:?}: {:?}", h.errors);
        assert_eq!(h.render(r), expected, "{e:?}");
    }
}
