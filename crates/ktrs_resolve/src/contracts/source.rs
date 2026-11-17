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
//! Erroneous effects (`unresolvedEffects`) are dropped: they are only used by checkers
//! (`ERROR_IN_CONTRACT_DESCRIPTION`), which read the description themselves.
//!
//! Not ported: contracts of property accessors, local functions and anonymous functions, and
//! the `contract [...]` syntax (`FirRawContractDescription`).

use std::sync::{Arc, LazyLock};

use ktrs_sema::hir::{
    ArgumentKind, Code, ContractDescription, DeclId, DeclKind, DeclRef, Desugaring, EqualityOperator, ExprId, ExprKind, LiteralValue, Reference,
    ResolvedSymbol, SrcKind, Stmt, ThisOwner, TypeOperator,
};
use ktrs_sema::name::{CallableId, ClassId, FqName, Name};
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


static SOURCE_CONTRACTS: LazyLock<MemoMap<CallableSymbol, Option<Arc<ResolvedContract>>>> = LazyLock::new(MemoMap::new);

/// The resolved contract of a source function or secondary constructor (`None`: no contract
/// description, the `contract` call is not `kotlin.contracts.contract`, or an error contract).
pub fn source_contract(phase: &'static BodyPhase, symbol: CallableSymbol) -> Option<Arc<ResolvedContract>> {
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
    SOURCE_CONTRACTS.get_or_compute(symbol, || {
        let _guard = ComputingGuard::enter(symbol);
        resolve_function_contract(phase, session, file, decl, symbol, body, *contract_call).map(Arc::new)
    })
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
) -> Option<ResolvedContract> {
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
            result = t.with_property_accessor_for_contract(property, decl, |t| t.resolve_legacy_contract(symbol, property_symbol, body, contract_call)).flatten();
        });
        return result;
    }
    t.with_designation(&path, &mut |t| result = t.resolve_contract_of_function(decl, symbol, body, contract_call));
    result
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
    fn resolve_contract_of_function(&mut self, decl: DeclId, symbol: CallableSymbol, body: Code, contract_call: ExprId) -> Option<ResolvedContract> {
        let r = DeclRef::File(decl);
        let key = DeclKey { body: None, decl };
        match self.file.decl(decl).kind.clone() {
            DeclKind::Function(f) => {
                let tps: Vec<_> = symbol.data().type_parameters.to_vec();
                self.with_type_parameters_of(&tps, |this| {
                    this.with_container(Container::Callable { symbol, decl: key, kind: CallableContainerKind::Function }, |this| {
                        this.for_function_body(r, symbol, &f.context_parameters, &f.value_parameters, |this| this.resolve_legacy_contract(symbol, symbol, body, contract_call))
                    })
                })
            }
            DeclKind::Constructor(c) => self.with_container(Container::Callable { symbol, decl: key, kind: CallableContainerKind::Constructor }, |this| {
                this.for_secondary_constructor_body(r, &c.value_parameters, |this| this.resolve_legacy_contract(symbol, symbol, body, contract_call))
            }),
            _ => None,
        }
    }

    /// `transformLegacyRawContractDescriptionOwner`: the `contract { ... }` call of `body`,
    /// resolved privately in the current body context of `owner`; the context parameters are
    /// those of `context_owner` (the property of an accessor, else `owner`).
    fn resolve_legacy_contract(&mut self, owner: CallableSymbol, context_owner: CallableSymbol, body: Code, contract_call: ExprId) -> Option<ResolvedContract> {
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
    fn extract_legacy_contract(&self, call: ExprId, owner: CallableSymbol, context_owner: CallableSymbol) -> Option<ResolvedContract> {
        let ExprKind::Call { callee, arguments, resolved, .. } = &self.arena.expr(call).kind else { return None };
        if resolved_callable_id(callee) != Some(contracts_id(None, "contract")) {
            // A user-defined `contract`: the description is dropped.
            return None;
        }
        let argument = match resolved.as_ref().and_then(|r| r.argument_mapping.as_ref()) {
            Some(m) if m.len() == 1 => m[0].expr,
            Some(_) => return None,
            None => match arguments.as_slice() {
                [a] => a.expr,
                _ => return None,
            },
        };
        let ExprKind::AnonymousFunction(lambda) = self.arena.expr(argument).kind else { return None };
        let DeclKind::AnonymousFunction(af) = &self.arena.decl(lambda).kind else { return None };
        if !af.is_lambda {
            return None;
        }
        let body = af.body?;
        let ExprKind::Block { statements } = &self.arena.expr(body.root).kind else { return None };
        let signature = owner.data().signature.get()?;
        let context_parameters = &context_owner.data().signature.get()?.context_parameters;
        let extractor = ConeEffectExtractor {
            t: self,
            owner,
            parameters: signature.value_parameters.iter().chain(context_parameters.iter()).map(|p| p.symbol).collect(),
            owner_has_receiver: signature.receiver.is_some(),
        };
        let mut effects = Vec::new();
        for s in statements {
            let Stmt::Expr(e) = s else { continue };
            if self.arena.expr(*e).source.kind == SrcKind::Desugared(Desugaring::ImplicitReturnFromExpressionBody) {
                continue;
            }
            if let Some(Element::Effect(effect)) = extractor.visit(*e) {
                effects.push(effect);
            }
        }
        Some(ResolvedContract { effects })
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
        _ => None,
    }
}

/// `ConeContractDescriptionElement`; erroneous elements are `None` in [`ConeEffectExtractor::visit`].
enum Element {
    Effect(EffectDeclaration),
    Boolean(BooleanExpression),
    /// `ConeValueParameterReference` / `ConeBooleanValueParameterReference`.
    Parameter { index: i32, is_boolean: bool },
    /// `ConeConstantReference` (`TRUE`/`FALSE` are also boolean expressions).
    Constant(ConstantReference),
}

impl Element {
    fn into_effect(self) -> Option<EffectDeclaration> {
        match self {
            Element::Effect(e) => Some(e),
            _ => None,
        }
    }
    /// `asContractBooleanExpression` / `as? ConeBooleanExpression`.
    fn into_boolean(self) -> Option<BooleanExpression> {
        match self {
            Element::Boolean(b) => Some(b),
            Element::Parameter { index, is_boolean: true } => Some(BooleanExpression::BooleanParameter { parameter_index: index }),
            Element::Constant(ConstantReference::True) => Some(BooleanExpression::Constant(true)),
            Element::Constant(ConstantReference::False) => Some(BooleanExpression::Constant(false)),
            _ => None,
        }
    }
    /// `asContractValueExpression`.
    fn into_parameter(self) -> Option<i32> {
        match self {
            Element::Parameter { index, .. } => Some(index),
            _ => None,
        }
    }
}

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

    fn visit_opt(&self, e: Option<ExprId>) -> Option<Element> {
        self.visit(e?)
    }

    fn parameter_of(&self, e: Option<ExprId>) -> Option<i32> {
        self.visit_opt(e)?.into_parameter()
    }

    fn boolean_of(&self, e: Option<ExprId>) -> Option<BooleanExpression> {
        self.visit_opt(e)?.into_boolean()
    }

    fn visit(&self, e: ExprId) -> Option<Element> {
        let arena = &self.t.arena;
        let expr = arena.expr(e);
        match &expr.kind {
            ExprKind::Call { callee, explicit_receiver, arguments, resolved, .. } => {
                let id = resolved_callable_id(callee)?;
                let args: Vec<ExprId> = match resolved.as_ref().and_then(|r| r.argument_mapping.as_ref()) {
                    Some(m) => m.iter().map(|a| a.expr).collect(),
                    None => arguments.iter().filter(|a| !matches!(a.kind, ArgumentKind::Spread)).map(|a| a.expr).collect(),
                };
                let receiver = *explicit_receiver;
                if id == contracts_id(Some("SimpleEffect"), "implies") {
                    let effect = self.visit_opt(receiver)?.into_effect()?;
                    let condition = self.boolean_of(args.first().copied())?;
                    Some(Element::Effect(EffectDeclaration::Conditional { effect: Box::new(effect), condition }))
                } else if id == contracts_id(Some("ContractBuilder"), "returns") {
                    let value = match args.first() {
                        None => ConstantReference::Wildcard,
                        Some(a) => match self.visit(*a)? {
                            Element::Constant(c) => c,
                            _ => return None,
                        },
                    };
                    Some(Element::Effect(EffectDeclaration::Returns(value)))
                } else if id == contracts_id(Some("ContractBuilder"), "returnsNotNull") {
                    Some(Element::Effect(EffectDeclaration::Returns(ConstantReference::NotNull)))
                } else if id == contracts_id(Some("ContractBuilder"), "callsInPlace") {
                    let parameter_index = self.parameter_of(args.first().copied())?;
                    let kind = match args.get(1) {
                        None => EventOccurrencesRange::Unknown,
                        Some(a) => self.parse_invocation_kind(*a)?,
                    };
                    Some(Element::Effect(EffectDeclaration::CallsInPlace { parameter_index, kind }))
                } else if id == contracts_id(Some("ContractBuilder"), "implies") {
                    if !self.feature(features::ConditionImpliesReturnsContracts) {
                        return None;
                    }
                    let condition = self.boolean_of(receiver)?;
                    let effect = self.visit_opt(args.first().copied())?.into_effect()?;
                    Some(Element::Effect(EffectDeclaration::ConditionalReturns { arguments_condition: condition, returns_effect: Box::new(effect) }))
                } else if id == contracts_id(Some("ContractBuilder"), "holdsIn") {
                    if !self.feature(features::HoldsInContracts) {
                        return None;
                    }
                    let condition = self.boolean_of(receiver)?;
                    let parameter_index = self.parameter_of(args.first().copied())?;
                    Some(Element::Effect(EffectDeclaration::HoldsIn { arguments_condition: condition, parameter_index }))
                } else if id == boolean_id("and") || id == boolean_id("or") {
                    let left = self.boolean_of(receiver)?;
                    let right = self.boolean_of(args.first().copied())?;
                    let kind = if id == boolean_id("and") { LogicOperationKind::And } else { LogicOperationKind::Or };
                    Some(Element::Boolean(BooleanExpression::Binary { left: Box::new(left), right: Box::new(right), kind }))
                } else if id == boolean_id("not") {
                    Some(Element::Boolean(BooleanExpression::Not(Box::new(self.boolean_of(receiver)?))))
                } else {
                    // `returnsResultOf`/`returnsParameter` (return value checker only) and
                    // anything else are errors as far as data flow analysis is concerned.
                    None
                }
            }
            ExprKind::BooleanOperator { is_and, left, right } => {
                let left = self.boolean_of(Some(*left))?;
                let right = self.boolean_of(Some(*right))?;
                let kind = if *is_and { LogicOperationKind::And } else { LogicOperationKind::Or };
                Some(Element::Boolean(BooleanExpression::Binary { left: Box::new(left), right: Box::new(right), kind }))
            }
            ExprKind::Equality { op, left, right } => {
                let is_negated = matches!(op, EqualityOperator::NotEq | EqualityOperator::NotIdentity);
                if !matches!(arena.expr(*right).kind, ExprKind::Literal { value: LiteralValue::Null, .. }) {
                    return None;
                }
                let parameter_index = self.parameter_of(Some(*left))?;
                Some(Element::Boolean(BooleanExpression::IsNull { parameter_index, is_negated }))
            }
            ExprKind::SmartCast { original, .. } => self.visit(*original),
            ExprKind::QualifiedAccess { callee: Reference::BoundThis(t), .. } => self.visit_this(t.bound, expr.ty?),
            ExprKind::QualifiedAccess { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. }, .. } => {
                if c.kind() != CallableKind::ValueParameter {
                    return None;
                }
                let index = self.parameters.iter().position(|p| *p == Some(*c))?;
                let ty = c.data().return_type.get().copied()?;
                Some(Element::Parameter { index: index as i32, is_boolean: ty == self.t.builtin_types().boolean })
            }
            ExprKind::Literal { value: LiteralValue::Null, .. } => Some(Element::Constant(ConstantReference::Null)),
            ExprKind::Literal { value: LiteralValue::Bool(b), .. } => Some(Element::Constant(if *b { ConstantReference::True } else { ConstantReference::False })),
            ExprKind::TypeOperator { op, argument, type_ref } => {
                let parameter_index = self.parameter_of(Some(*argument))?;
                let ty = self.t.fully_expanded_type(arena.type_ref(*type_ref).ty?);
                if let TypeKind::TypeParameter { param, .. } = ty.kind() {
                    if !self.owner.data().type_parameters.contains(param) {
                        return None;
                    }
                    if !param.data().is_reified && !self.feature(features::AllowCheckForErasedTypesInContracts) {
                        return None;
                    }
                }
                Some(Element::Boolean(BooleanExpression::IsInstance { parameter_index, ty, is_negated: *op == TypeOperator::NotIs }))
            }
            _ => None,
        }
    }

    /// `visitThisReceiverExpression`.
    fn visit_this(&self, bound: Option<ThisOwner>, ty: TypeId) -> Option<Element> {
        let allowed = match bound? {
            // `declaration == owner || owner.isAccessorOf(declaration)`
            ThisOwner::ExtensionReceiver(c) => c == self.owner || c.data().accessors.get().is_some_and(|a| a.getter == Some(self.owner) || a.setter == Some(self.owner)),
            ThisOwner::Class(c) => self.owner.data().dispatch_class == Some(c.data().class_id) && !self.owner_has_receiver,
            ThisOwner::ContextReceiver(..) => false,
        };
        allowed.then(|| Element::Parameter { index: -1, is_boolean: ty == self.t.builtin_types().boolean })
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
