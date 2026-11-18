//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/contracts/
//! {FirAbstractContractResolveTransformerDispatcher, ConeEffectExtractor}.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! The CONTRACTS phase of source functions, computed on demand (any thread, cached per symbol)
//! instead of as a separate pass: the legacy `contract { ... }` call (first statement of the
//! body) is resolved with the function's body context on a private clone of the body arena
//! (nothing is published: BODY_RESOLVE resolves the body again), then its lambda is converted to
//! effects by the `ConeEffectExtractor`.
//!
//! Erroneous effects (`unresolvedEffects`) are kept beside the resolved contract with the reason
//! `FirContractChecker` reports for them ([`SourceContractDescription`]).
//!
//! Not ported: contracts of property accessors, local functions and anonymous functions, and
//! the `contract [...]` syntax (`FirRawContractDescription`).

use std::sync::{Arc, LazyLock};

use ktrs_sema::hir::{
    ArgumentKind, Code, ContractDescription, DeclId, DeclKind, DeclRef, Desugaring, EqualityOperator, ExprId, ExprKind, LiteralValue, Reference,
    ResolvedSymbol, SrcKind, Stmt, ThisOwner, TypeOperator,
};
use ktrs_sema::name::{CallableId, ClassId, FqName, Name};
use ktrs_sema::hir::Source;
use ktrs_sema::symbols::{CallableKind, CallableSymbol, Origin};
use ktrs_sema::types::{TypeId, TypeKind};

use crate::body::context::{CallableContainerKind, Container};
use crate::body::mode::ResolutionMode;
use crate::body::{BodyPhase, BodyResolver};
use crate::checkers::features::{self, supports, Feature};
use crate::dfa::contracts::{BooleanExpression, ConstantReference, EffectDeclaration, EventOccurrencesRange, LogicOperationKind, ResolvedContract};
use crate::dfa::host::DeclKey;
use crate::library::cache::MemoMap;
use crate::member_scopes::unwrap_fake_overrides;


static SOURCE_CONTRACTS: LazyLock<MemoMap<CallableSymbol, Arc<SourceContractDescription>>> = LazyLock::new(MemoMap::new);

/// A statement of a contract block that is no valid effect (`unresolvedEffects`).
#[derive(Debug)]
pub struct UnresolvedEffect {
    pub source: Source,
    /// The reason of the diagnostic `FirContractChecker.DiagnosticExtractor` finds in the
    /// element; `None` when it finds none (nothing is reported then).
    pub reason: Option<String>,
}

/// What the CONTRACTS phase makes of the description of a source function.
#[derive(Debug)]
pub enum SourceContractDescription {
    /// The `contract` call is not `kotlin.contracts.contract`: the function has no description.
    Dropped,
    /// `FirErrorContractDescription`: the call's argument is not a lambda with a body.
    Error,
    /// `FirResolvedContractDescription`; `effect_sources` are the statements of
    /// `contract.effects`, `ignored_effects` counts the valid effects left out of them.
    Resolved { contract: Arc<ResolvedContract>, effect_sources: Vec<Source>, ignored_effects: usize, unresolved: Vec<UnresolvedEffect> },
}

/// The resolved contract of a source function or secondary constructor (`None`: no contract
/// description, the `contract` call is not `kotlin.contracts.contract`, or an error contract).
pub fn source_contract(phase: &'static BodyPhase, symbol: CallableSymbol) -> Option<Arc<ResolvedContract>> {
    match &*source_contract_description(phase, symbol)? {
        SourceContractDescription::Resolved { contract, .. } => Some(contract.clone()),
        SourceContractDescription::Dropped | SourceContractDescription::Error => None,
    }
}

/// The contract description of a source function, secondary constructor or accessor after the
/// CONTRACTS phase; `None` when it has no legacy `contract { }` call, or while it is computed
/// on this thread.
pub fn source_contract_description(phase: &'static BodyPhase, symbol: CallableSymbol) -> Option<Arc<SourceContractDescription>> {
    let Origin::Source { session, file, decl } = symbol.data().origin else { return None };
    let (contract, body) = match &phase.r.hir_file(file).decl(decl).kind {
        DeclKind::Function(f) => (f.contract.as_deref(), f.body),
        DeclKind::Constructor(c) => (c.contract.as_deref(), c.body),
        // AllowContractsOnPropertyAccessors (2.3).
        DeclKind::PropertyAccessor(a) => (a.contract.as_deref(), a.body),
        _ => return None,
    };
    let Some(ContractDescription::LegacyRaw { contract_call, .. }) = contract else { return None };
    let body = body?;
    // A contract whose resolution needs itself on this thread (through implicit types of
    // declarations calling the function with lambda arguments) is not available yet.
    if COMPUTING.with(|c| c.borrow().contains(&symbol)) {
        return None;
    }
    Some(SOURCE_CONTRACTS.get_or_compute(symbol, || {
        let _guard = ComputingGuard::enter(symbol);
        Arc::new(resolve_function_contract(phase, session, file, decl, symbol, body, *contract_call))
    }))
}

/// Membership of a symbol in [`COMPUTING`] (removed on unwind too).
struct ComputingGuard(CallableSymbol);

impl ComputingGuard {
    fn enter(symbol: CallableSymbol) -> ComputingGuard {
        COMPUTING.with(|c| c.borrow_mut().insert(symbol));
        ComputingGuard(symbol)
    }
}

impl Drop for ComputingGuard {
    fn drop(&mut self) {
        COMPUTING.with(|c| c.borrow_mut().remove(&self.0));
    }
}

thread_local! {
    /// Source contracts being resolved on this thread.
    static COMPUTING: std::cell::RefCell<rustc_hash::FxHashSet<CallableSymbol>> = Default::default();
}

/// `transformNamedFunction` / `transformConstructor` of
/// `FirDeclarationsContractResolveTransformer` along the designation file → outer classes →
/// function.
fn resolve_function_contract(
    phase: &'static BodyPhase,
    session: ktrs_sema::symbols::SessionId,
    file: ktrs_sema::hir::FileId,
    decl: DeclId,
    symbol: CallableSymbol,
    body: Code,
    contract_call: ExprId,
) -> SourceContractDescription {
    let r = phase.r;
    let (_, file_idx) = r.file_loc(file);
    let parents = &r.session(session).parents[file_idx as usize];
    let hir = r.hir_file(file);
    // `parents` has no entries for accessors: their designation is the property's.
    let property = match hir.decl(decl).kind {
        DeclKind::PropertyAccessor(_) => Some(DeclId::new(
            hir.decls.iter().position(|d| matches!(&d.kind, DeclKind::Property(p) if p.getter == Some(decl) || p.setter == Some(decl))).expect("accessor without its property") as u32,
        )),
        _ => None,
    };
    let mut path = Vec::new();
    let mut cur = parents[property.unwrap_or(decl).idx()];
    while let Some(p) = cur {
        path.push(p);
        cur = parents[p.idx()];
    }
    path.reverse();
    let mut t = BodyResolver::new(phase, session, file_idx, false);
    t.enter_file();
    let mut result = None;
    if let Some(property) = property {
        t.with_designation(&path, &mut |t| {
            // `owner.valueParameters + owner.propertySymbol.fir.contextParameters`.
            let property_symbol = t.file_callable(property);
            result = t.with_property_accessor_for_contract(property, decl, |t| t.resolve_legacy_contract(symbol, property_symbol, body, contract_call));
        });
    } else {
        t.with_designation(&path, &mut |t| result = t.resolve_contract_of_function(decl, symbol, body, contract_call));
    }
    result.unwrap_or(SourceContractDescription::Dropped)
}

impl BodyResolver {
    /// Enters the classes of `path` (outermost first) like `resolve_along_designation`.
    fn with_designation(&mut self, path: &[DeclId], f: &mut dyn FnMut(&mut Self)) {
        match path.split_first() {
            None => f(self),
            Some((&class, rest)) => {
                let sym = self.file_class(class);
                let label = self.file.decl(class).name;
                let key = DeclKey { body: None, decl: class };
                self.with_containing_class(sym, |this| {
                    this.with_switched_tower_data_mode_for_static_nested_class(sym, |this| {
                        this.with_scopes_for_class(sym, Some(label), None, |this| {
                            this.with_container(Container::Class { symbol: sym, decl: key, is_anonymous_object: false }, |this| this.with_designation(rest, f))
                        })
                    })
                });
            }
        }
    }

    /// `withNamedFunction` + `forFunctionBody`, or `withConstructor` + `forConstructorBody`,
    /// around `transformContractDescriptionOwner`.
    fn resolve_contract_of_function(&mut self, decl: DeclId, symbol: CallableSymbol, body: Code, contract_call: ExprId) -> Option<SourceContractDescription> {
        let r = DeclRef::File(decl);
        let key = DeclKey { body: None, decl };
        match self.file.decl(decl).kind.clone() {
            DeclKind::Function(f) => {
                let tps: Vec<_> = symbol.data().type_parameters.to_vec();
                self.with_type_parameters_of(&tps, |this| {
                    this.with_container(Container::Callable { symbol, decl: key, kind: CallableContainerKind::Function }, |this| {
                        this.for_function_body(r, symbol, &f.context_parameters, &f.value_parameters, |this| Some(this.resolve_legacy_contract(symbol, symbol, body, contract_call)))
                    })
                })
            }
            DeclKind::Constructor(c) => self.with_container(Container::Callable { symbol, decl: key, kind: CallableContainerKind::Constructor }, |this| {
                this.for_secondary_constructor_body(r, &c.value_parameters, |this| Some(this.resolve_legacy_contract(symbol, symbol, body, contract_call)))
            }),
            _ => None,
        }
    }

    /// `transformLegacyRawContractDescriptionOwner`: the `contract { ... }` call of `body`,
    /// resolved privately in the current body context of `owner`; the context parameters are
    /// those of `context_owner` (the property of an accessor, else `owner`).
    fn resolve_legacy_contract(&mut self, owner: CallableSymbol, context_owner: CallableSymbol, body: Code, contract_call: ExprId) -> SourceContractDescription {
        self.with_dfa(|d, h| d.enter_contract_description(h));
        let was_inside = std::mem::replace(&mut self.inside_contract_description, true);
        let (contract, _) = self.with_private_body(body, |this, _| {
            let call = this.transform_expr(contract_call, ResolutionMode::ContextIndependent);
            this.extract_legacy_contract(call, owner, context_owner)
        });
        self.inside_contract_description = was_inside;
        self.dfa.exit_contract_description();
        contract
    }

    /// The effects of a resolved `contract { ... }` call (`buildResolvedContractDescription`).
    fn extract_legacy_contract(&self, call: ExprId, owner: CallableSymbol, context_owner: CallableSymbol) -> SourceContractDescription {
        use SourceContractDescription::{Dropped, Error};
        let ExprKind::Call { callee, arguments, resolved, .. } = &self.arena.expr(call).kind else { return Dropped };
        if resolved_callable_id(callee) != Some(contracts_id(None, "contract")) {
            // A user-defined `contract`: the description is dropped.
            return Dropped;
        }
        // `arguments.singleOrNull() as? FirAnonymousFunctionExpression`, a lambda with a body.
        let argument = match resolved.as_ref().and_then(|r| r.argument_mapping.as_ref()) {
            Some(m) if m.len() == 1 => m[0].expr,
            Some(_) => return Error,
            None => match arguments.as_slice() {
                [a] => a.expr,
                _ => return Error,
            },
        };
        let ExprKind::AnonymousFunction(lambda) = self.arena.expr(argument).kind else { return Error };
        let DeclKind::AnonymousFunction(af) = &self.arena.decl(lambda).kind else { return Error };
        if !af.is_lambda {
            return Error;
        }
        let Some(body) = af.body else { return Error };
        let ExprKind::Block { statements } = &self.arena.expr(body.root).kind else { return Error };
        let (Some(signature), Some(context_signature)) = (owner.data().signature.get(), context_owner.data().signature.get()) else { return Dropped };
        let extractor = ConeEffectExtractor {
            t: self,
            owner,
            parameters: signature.value_parameters.iter().chain(context_signature.context_parameters.iter()).map(|p| p.symbol).collect(),
            owner_has_receiver: signature.receiver.is_some(),
        };
        let mut effects = Vec::new();
        let mut effect_sources = Vec::new();
        let mut unresolved = Vec::new();
        let mut ignored_effects = 0;
        for s in statements {
            let (element, source) = match s {
                Stmt::Expr(e) => {
                    let source = self.arena.expr(*e).source;
                    if source.kind == SrcKind::Desugared(Desugaring::ImplicitReturnFromExpressionBody) {
                        continue;
                    }
                    (extractor.visit(*e), source)
                }
                // `visitElement`.
                Stmt::Decl(d) => (illegal_element(), self.arena.decl(*d).source),
            };
            match element {
                Element::Effect(effect) => {
                    effects.push(effect);
                    effect_sources.push(source);
                }
                Element::IgnoredEffect => ignored_effects += 1,
                Element::Erroneous { reason, .. } => unresolved.push(UnresolvedEffect { source, reason }),
                // Not an effect: `DiagnosticExtractor` finds no diagnostic in a valid element.
                Element::Boolean(_) | Element::Parameter { .. } | Element::Constant(_) => unresolved.push(UnresolvedEffect { source, reason: None }),
            }
        }
        SourceContractDescription::Resolved { contract: Arc::new(ResolvedContract { effects }), effect_sources, ignored_effects, unresolved }
    }
}

fn contracts_id(class: Option<&str>, name: &str) -> CallableId {
    let package = FqName::parse("kotlin.contracts");
    match class {
        Some(c) => CallableId::member(ClassId::top_level(package, Name::new(c)), Name::new(name)),
        None => CallableId::top_level(package, Name::new(name)),
    }
}

fn boolean_id(name: &str) -> CallableId {
    CallableId::member(ktrs_sema::standard::standard_class_ids().boolean, Name::new(name))
}

/// `toResolvedCallableSymbol()?.callableId` (of the declaration, through fake overrides).
fn resolved_callable_id(callee: &Reference) -> Option<CallableId> {
    match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => Some(unwrap_fake_overrides(*c).data().id),
        // `FirResolvedErrorReference` is a resolved reference too.
        Reference::ResolvedError(e) => match e.symbol {
            ResolvedSymbol::Callable(c) => Some(unwrap_fake_overrides(c).data().id),
            _ => None,
        },
        _ => None,
    }
}

/// `ConeContractDescriptionElement`.
enum Element {
    Effect(EffectDeclaration),
    /// A valid effect data flow analysis does not use (`ConeReturnsResultOfDeclaration`).
    IgnoredEffect,
    Boolean(BooleanExpression),
    /// `ConeValueParameterReference` / `ConeBooleanValueParameterReference`.
    Parameter { index: i32, is_boolean: bool },
    /// `ConeConstantReference` (`TRUE`/`FALSE` are also boolean expressions).
    Constant(ConstantReference),
    /// An element with `erroneous == true`: the element classes it is an instance of, and the
    /// reason of the diagnostic `FirContractChecker.DiagnosticExtractor` returns for it.
    Erroneous { class: ErroneousClass, reason: Option<String> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ErroneousClass {
    /// `KtErroneousContractElement`: an effect declaration and a boolean expression.
    Element,
    /// An effect declaration with an erroneous part, `KtErroneousCallsEffectDeclaration`.
    Effect,
    /// A boolean expression with an erroneous part, `KtErroneousIsInstancePredicate`.
    Boolean,
    /// `KtErroneousValueParameterReference`.
    Parameter,
}

/// A part of an element: the valid part, or the reason found in the erroneous one.
type Part<T> = Result<T, Option<String>>;

/// `ConeContractDescriptionError.asElement()`.
fn erroneous(reason: String) -> Element {
    Element::Erroneous { class: ErroneousClass::Element, reason: Some(reason) }
}

/// `ConeContractDescriptionError.IllegalElement`.
fn illegal_element() -> Element {
    erroneous("illegal element in contract description".into())
}

/// The element built from two parts, or the erroneous element of class `class` whose
/// diagnostic is the first one found in the parts.
fn combine<A, B>(class: ErroneousClass, a: Part<A>, b: Part<B>, build: impl FnOnce(A, B) -> Element) -> Element {
    match (a, b) {
        (Ok(a), Ok(b)) => build(a, b),
        (a, b) => Element::Erroneous { class, reason: a.err().flatten().or(b.err().flatten()) },
    }
}

/// [`combine`] of one part.
fn wrap<A>(class: ErroneousClass, a: Part<A>, build: impl FnOnce(A) -> Element) -> Element {
    match a {
        Ok(a) => build(a),
        Err(reason) => Element::Erroneous { class, reason },
    }
}

impl Element {
    /// `as? ConeEffectDeclaration`; `None` for a valid effect data flow analysis does not use.
    fn into_effect(self) -> Option<Part<Option<EffectDeclaration>>> {
        match self {
            Element::Effect(e) => Some(Ok(Some(e))),
            Element::IgnoredEffect => Some(Ok(None)),
            Element::Erroneous { class: ErroneousClass::Element | ErroneousClass::Effect, reason } => Some(Err(reason)),
            _ => None,
        }
    }
    /// `as? ConeBooleanExpression`.
    fn into_boolean(self) -> Option<Part<BooleanExpression>> {
        match self {
            Element::Boolean(b) => Some(Ok(b)),
            Element::Parameter { index, is_boolean: true } => Some(Ok(BooleanExpression::BooleanParameter { parameter_index: index })),
            Element::Constant(ConstantReference::True) => Some(Ok(BooleanExpression::Constant(true))),
            Element::Constant(ConstantReference::False) => Some(Ok(BooleanExpression::Constant(false))),
            Element::Erroneous { class: ErroneousClass::Element | ErroneousClass::Boolean, reason } => Some(Err(reason)),
            _ => None,
        }
    }
}

/// `CallableId.toString()`.
fn render_callable_id(id: CallableId) -> String {
    let package = id.package.as_string().replace('.', "/");
    match id.class {
        Some(class) => format!("{package}/{}.{}", class.relative().as_string(), id.name),
        None => format!("{package}/{}", id.name),
    }
}

/// `FirLiteralExpression.render()`.
fn render_literal(value: &LiteralValue) -> String {
    match value {
        LiteralValue::Null => "Null(null)".into(),
        LiteralValue::Bool(b) => format!("Boolean({b})"),
        LiteralValue::Char(c) => format!("Char({})", char::from_u32(*c).unwrap_or(char::REPLACEMENT_CHARACTER)),
        LiteralValue::Integer(i) => format!("Int({i})"),
        LiteralValue::Float(f) => format!("Float({f})"),
        LiteralValue::Double(d) => format!("Double({d})"),
        LiteralValue::String(s) => format!("String({s})"),
    }
}

/// The text kotlinc prints for an element or expression whose class has no `toString`
/// (`ClassName@identityHash`, different in every run).
const OPAQUE: &str = "<element>";

/// `ConeEffectExtractor` over the resolved contract lambda.
struct ConeEffectExtractor<'a> {
    t: &'a BodyResolver,
    owner: CallableSymbol,
    /// `valueAndContextParameters`.
    parameters: Vec<Option<CallableSymbol>>,
    owner_has_receiver: bool,
}

impl ConeEffectExtractor<'_> {
    fn feature(&self, f: Feature) -> bool {
        supports(self.t.r.language(self.t.session), f)
    }

    /// `asContractBooleanExpression`.
    fn boolean_of(&self, e: ExprId) -> Part<BooleanExpression> {
        self.visit(e).into_boolean().unwrap_or_else(|| Err(Some(format!("'{OPAQUE}' is not a boolean expression"))))
    }

    /// `asContractValueExpression(argumentName)`.
    fn parameter_of(&self, e: Option<ExprId>, argument_name: &str) -> Part<i32> {
        let Some(e) = e else { return Err(Some(format!("no argument for call '{argument_name}' found"))) };
        match self.visit(e) {
            Element::Parameter { index, .. } => Ok(index),
            Element::Erroneous { class: ErroneousClass::Parameter, reason } => Err(reason),
            // `NotAParameterReference(element)`.
            Element::Erroneous { class: ErroneousClass::Element, reason } => Err(reason),
            _ => Err(Some("element is not a parameter or receiver reference".into())),
        }
    }

    fn visit(&self, e: ExprId) -> Element {
        let arena = &self.t.arena;
        let expr = arena.expr(e);
        match &expr.kind {
            ExprKind::Call { callee, explicit_receiver, arguments, resolved, .. } => {
                let Some(id) = resolved_callable_id(callee) else {
                    return erroneous(format!("unresolved call '{}' in contract description", reference_name(callee)));
                };
                let args: Vec<ExprId> = match resolved.as_ref().and_then(|r| r.argument_mapping.as_ref()) {
                    Some(m) => m.iter().map(|a| a.expr).collect(),
                    None => arguments.iter().filter(|a| !matches!(a.kind, ArgumentKind::Spread)).map(|a| a.expr).collect(),
                };
                let receiver = *explicit_receiver;
                let no_receiver = || Some(format!("no receiver for call '{}' found", id.name));
                let no_argument = || Some(format!("no argument for call '{}' found", id.name));
                if id == contracts_id(Some("SimpleEffect"), "implies") {
                    let effect = receiver.and_then(|r| self.visit(r).into_effect()).unwrap_or_else(|| Err(no_receiver()));
                    let condition = args.first().and_then(|a| self.visit(*a).into_boolean()).unwrap_or_else(|| Err(no_argument()));
                    combine(ErroneousClass::Effect, effect, condition, |effect, condition| match effect {
                        Some(effect) => Element::Effect(EffectDeclaration::Conditional { effect: Box::new(effect), condition }),
                        None => Element::IgnoredEffect,
                    })
                } else if id == contracts_id(Some("ContractBuilder"), "returns") {
                    let value = match args.first() {
                        None => Ok(ConstantReference::Wildcard),
                        Some(a) => match self.visit(*a) {
                            Element::Constant(c) => Ok(c),
                            // `KtErroneousConstantReference(NotAConstant(value))`.
                            _ => Err(Some(format!("'{OPAQUE}' is not a constant reference"))),
                        },
                    };
                    wrap(ErroneousClass::Effect, value, |value| Element::Effect(EffectDeclaration::Returns(value)))
                } else if id == contracts_id(Some("ContractBuilder"), "returnsNotNull") {
                    Element::Effect(EffectDeclaration::Returns(ConstantReference::NotNull))
                } else if id == contracts_id(Some("ContractBuilder"), "callsInPlace") {
                    let reference = self.parameter_of(args.first().copied(), "lambda");
                    let kind = match args.get(1) {
                        None => EventOccurrencesRange::Unknown,
                        Some(a) => match self.parse_invocation_kind(*a) {
                            Some(kind) => kind,
                            // `KtErroneousCallsEffectDeclaration`: its diagnostic, whatever the reference is.
                            None => return Element::Erroneous { class: ErroneousClass::Effect, reason: Some(format!("'{OPAQUE}' is not a valid invocation kind")) },
                        },
                    };
                    wrap(ErroneousClass::Effect, reference, |parameter_index| Element::Effect(EffectDeclaration::CallsInPlace { parameter_index, kind }))
                } else if id == contracts_id(Some("ContractBuilder"), "implies") {
                    if !self.feature(features::ConditionImpliesReturnsContracts) {
                        return erroneous(format!("'{}' is not part of the contracts DSL", render_callable_id(id)));
                    }
                    let condition = receiver.and_then(|r| self.visit(r).into_boolean()).unwrap_or_else(|| Err(no_receiver()));
                    let Some(argument) = args.first() else { return Element::Erroneous { class: ErroneousClass::Element, reason: no_argument() } };
                    let Some(effect) = self.visit(*argument).into_effect() else { return illegal_element() };
                    combine(ErroneousClass::Effect, condition, effect, |condition, effect| match effect {
                        Some(effect) => Element::Effect(EffectDeclaration::ConditionalReturns { arguments_condition: condition, returns_effect: Box::new(effect) }),
                        None => Element::IgnoredEffect,
                    })
                } else if id == contracts_id(Some("ContractBuilder"), "holdsIn") {
                    if !self.feature(features::HoldsInContracts) {
                        return erroneous(format!("'{}' is not part of the contracts DSL", render_callable_id(id)));
                    }
                    let condition = receiver.and_then(|r| self.visit(r).into_boolean()).unwrap_or_else(|| Err(no_receiver()));
                    let reference = self.parameter_of(args.first().copied(), "lambda");
                    combine(ErroneousClass::Effect, condition, reference, |condition, parameter_index| {
                        Element::Effect(EffectDeclaration::HoldsIn { arguments_condition: condition, parameter_index })
                    })
                } else if id == contracts_id(Some("ContractBuilder"), "returnsResultOf") {
                    if !self.t.r.language(self.t.session).return_value_checker || !self.feature(features::AllowReturnsResultOfContract) {
                        return erroneous("requires language features '-Xallow-returns-result-of', '-Xreturn-value-checker' to be enabled".into());
                    }
                    // `ConeReturnsResultOfDeclaration`: `DiagnosticExtractor` does not look into it.
                    match self.parameter_of(args.first().copied(), "lambda") {
                        Ok(_) => Element::IgnoredEffect,
                        Err(_) => Element::Erroneous { class: ErroneousClass::Effect, reason: None },
                    }
                } else if id == boolean_id("and") || id == boolean_id("or") {
                    let left = receiver.map(|r| self.boolean_of(r)).unwrap_or_else(|| Err(no_receiver()));
                    let right = args.first().map(|a| self.boolean_of(*a)).unwrap_or_else(|| Err(no_argument()));
                    let kind = if id == boolean_id("and") { LogicOperationKind::And } else { LogicOperationKind::Or };
                    combine(ErroneousClass::Boolean, left, right, |left, right| Element::Boolean(BooleanExpression::Binary { left: Box::new(left), right: Box::new(right), kind }))
                } else if id == boolean_id("not") {
                    let argument = receiver.map(|r| self.boolean_of(r)).unwrap_or_else(|| Err(no_receiver()));
                    wrap(ErroneousClass::Boolean, argument, |argument| Element::Boolean(BooleanExpression::Not(Box::new(argument))))
                } else {
                    erroneous(format!("'{}' is not part of the contracts DSL", render_callable_id(id)))
                }
            }
            ExprKind::BooleanOperator { is_and, left, right } => {
                let kind = if *is_and { LogicOperationKind::And } else { LogicOperationKind::Or };
                combine(ErroneousClass::Boolean, self.boolean_of(*left), self.boolean_of(*right), |left, right| {
                    Element::Boolean(BooleanExpression::Binary { left: Box::new(left), right: Box::new(right), kind })
                })
            }
            ExprKind::Equality { op, left, right } => {
                let is_negated = matches!(op, EqualityOperator::NotEq | EqualityOperator::NotIdentity);
                let ExprKind::Literal { value, .. } = &arena.expr(*right).kind else {
                    return erroneous(format!("'{OPAQUE}' is not a constant reference"));
                };
                if !matches!(value, LiteralValue::Null) {
                    return erroneous(format!("{}is not a null", render_literal(value)));
                }
                wrap(ErroneousClass::Boolean, self.parameter_of(Some(*left), "other"), |parameter_index| Element::Boolean(BooleanExpression::IsNull { parameter_index, is_negated }))
            }
            ExprKind::SmartCast { original, .. } => self.visit(*original),
            ExprKind::QualifiedAccess { callee: Reference::BoundThis(t), .. } => match (t.bound, expr.ty) {
                (Some(bound), Some(ty)) => self.visit_this(bound, ty),
                _ => erroneous("can't resolve 'this' reference".into()),
            },
            ExprKind::QualifiedAccess { callee, .. } => {
                let c = match callee {
                    Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => *c,
                    _ => return erroneous(format!("unresolved call '{}' in contract description", reference_name(callee))),
                };
                let name = c.data().id.name;
                let illegal = |reason: String| Element::Erroneous { class: ErroneousClass::Parameter, reason: Some(reason) };
                if c.kind() != CallableKind::ValueParameter {
                    return illegal(format!("'{name}' is not a value parameter"));
                }
                let Some(index) = self.parameters.iter().position(|p| *p == Some(c)) else {
                    return illegal(format!("value parameter '{name}' is not found in parameters of outer function"));
                };
                let is_boolean = c.data().return_type.get().copied() == Some(self.t.builtin_types().boolean);
                Element::Parameter { index: index as i32, is_boolean }
            }
            ExprKind::Literal { value: LiteralValue::Null, .. } => Element::Constant(ConstantReference::Null),
            ExprKind::Literal { value: LiteralValue::Bool(b), .. } => Element::Constant(if *b { ConstantReference::True } else { ConstantReference::False }),
            ExprKind::Literal { value, .. } => erroneous(format!("{}is not a null, true or false", render_literal(value))),
            ExprKind::TypeOperator { op, argument, type_ref } => {
                let reference = self.parameter_of(Some(*argument), "target");
                let Some(ty) = arena.type_ref(*type_ref).ty.map(|t| self.t.fully_expanded_type(t)) else { return illegal_element() };
                if let TypeKind::TypeParameter { param, .. } = ty.kind() {
                    // `KtErroneousIsInstancePredicate`: its diagnostic, whatever the argument is.
                    let name = param.data().name;
                    if !self.owner.data().type_parameters.contains(param) {
                        return Element::Erroneous { class: ErroneousClass::Boolean, reason: Some(format!("type parameter '{name}' does not belong to contract owner")) };
                    }
                    if !param.data().is_reified && !self.feature(features::AllowCheckForErasedTypesInContracts) {
                        return Element::Erroneous { class: ErroneousClass::Boolean, reason: Some(format!("type parameter '{name}' is not reified")) };
                    }
                }
                wrap(ErroneousClass::Boolean, reference, |parameter_index| Element::Boolean(BooleanExpression::IsInstance { parameter_index, ty, is_negated: *op == TypeOperator::NotIs }))
            }
            _ => illegal_element(),
        }
    }

    /// `visitThisReceiverExpression`.
    fn visit_this(&self, bound: ThisOwner, ty: TypeId) -> Element {
        let allowed = match bound {
            // `declaration == owner || owner.isAccessorOf(declaration)`
            ThisOwner::ExtensionReceiver(c) => c == self.owner || c.data().accessors.get().is_some_and(|a| a.getter == Some(self.owner) || a.setter == Some(self.owner)),
            ThisOwner::Class(c) => self.owner.data().dispatch_class == Some(c.data().class_id) && !self.owner_has_receiver,
            ThisOwner::ContextReceiver(..) => false,
        };
        if allowed {
            Element::Parameter { index: -1, is_boolean: ty == self.t.builtin_types().boolean }
        } else {
            erroneous("'this' can only be a qualified reference to the extension receiver of contract owner.".into())
        }
    }

    /// `parseInvocationKind`.
    fn parse_invocation_kind(&self, e: ExprId) -> Option<EventOccurrencesRange> {
        let ExprKind::QualifiedAccess { callee, .. } = &self.t.arena.expr(e).kind else { return None };
        let id = resolved_callable_id(callee)?;
        let kind = |name| contracts_id(Some("InvocationKind"), name);
        if id == kind("EXACTLY_ONCE") {
            Some(EventOccurrencesRange::ExactlyOnce)
        } else if id == kind("AT_LEAST_ONCE") {
            Some(EventOccurrencesRange::AtLeastOnce)
        } else if id == kind("AT_MOST_ONCE") {
            Some(EventOccurrencesRange::AtMostOnce)
        } else if id == kind("UNKNOWN") {
            Some(EventOccurrencesRange::Unknown)
        } else {
            None
        }
    }
}

/// `(calleeReference as? FirNamedReference)?.name`, else `<unresolved>`.
fn reference_name(callee: &Reference) -> String {
    match callee {
        Reference::Named { name, .. }
        | Reference::Resolved { name, .. }
        | Reference::WithCandidate { name, .. }
        | Reference::ResolvedNamed { name, .. }
        | Reference::ConeError { name, .. } => name.to_string(),
        Reference::ResolvedError(e) => e.name.to_string(),
        Reference::Error { name: Some(name), .. } => name.to_string(),
        _ => "<unresolved>".into(),
    }
}
