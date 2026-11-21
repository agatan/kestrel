//! Contracts of callees as seen by body resolution: the resolved contract description of a
//! callable (deserialized, or resolved from source by [`source`]), the inputs of
//! `FirDataFlowAnalyzer.processConditionalContract` (`orderedArguments`, `getSubstitutor`) and
//! `FirCallCompleter.replaceLambdaArgumentEffects` (invocation kinds and inline status of lambda
//! arguments).
//!
//! Port of parts of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/dfa/
//! FirDataFlowAnalyzer.kt (`orderedArguments`, `getSubstitutor`, the callee selection of
//! `processConditionalContract`), compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/
//! inference/FirCallCompleter.kt (`replaceLambdaArgumentEffects`), compiler/fir/resolve/src/org/
//! jetbrains/kotlin/fir/resolve/transformers/TransformUtils.kt (`transformInlineStatus`) and
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/impl/
//! TypeAliasConstructorsSubstitutingScope.kt (`contractOwner`) from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

pub mod source;

use std::sync::Arc;

use smallvec::SmallVec;

use ktrs_sema::hir::{DeclKind, ExprKind, InlineStatus, InvocationKind, Reference, ResolvedAnonymousFunction, ResolvedSymbol};
use ktrs_sema::name::{CallableId, FqName, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, Origin};
use ktrs_sema::typesystem::substitution::substitutor_by_map;
use ktrs_sema::types::{TypeId, TypeParamId};

use crate::body::{BodyPhase, BodyResolver};
use crate::calls::candidate::{CandidateRef, ParamRef};
use crate::dfa::contracts::{EffectDeclaration, EventOccurrencesRange, ResolvedContract};
use crate::dfa::host::{CallContractInfo, ExprRef};
use crate::member_scopes::unwrap_fake_overrides;

/// `symbol.resolvedContractDescription` (`None` when the callable has no contract or no
/// effects could be loaded).
pub fn resolved_contract(phase: &'static BodyPhase, symbol: CallableSymbol) -> Option<Arc<ResolvedContract>> {
    if let Some(c) = crate::library::extras::contract(symbol) {
        return Some(c.clone());
    }
    match symbol.data().origin {
        Origin::Source { .. } => source::source_contract(phase, symbol),
        _ => None,
    }
}

/// `FirContractDescriptionOwner.contractDescription != null`.
pub fn has_contract_description(phase: &'static BodyPhase, symbol: CallableSymbol) -> bool {
    match symbol.data().origin {
        Origin::Source { file, decl, .. } => match &phase.r.hir_file(file).decl(decl).kind {
            DeclKind::Function(f) => f.contract.is_some(),
            DeclKind::Constructor(c) => c.contract.is_some(),
            DeclKind::PropertyAccessor(a) => a.contract.is_some(),
            _ => false,
        },
        _ => crate::library::extras::contract(symbol).is_some(),
    }
}

/// `FirFunction.contractOwner()`: the class constructor of a type alias constructor, and the
/// declaration behind fake overrides.
fn contract_owner(symbol: CallableSymbol) -> CallableSymbol {
    let is_type_alias_constructor = symbol.kind() == CallableKind::Constructor
        && matches!(symbol.data().origin, Origin::Synthetic { .. })
        && crate::calls::typealias_constructors::type_alias_of_constructor(symbol).is_some();
    let function = if is_type_alias_constructor { symbol.data().original.unwrap_or(symbol) } else { symbol };
    unwrap_fake_overrides(function)
}

fn boolean_not_id() -> CallableId {
    CallableId::member(ktrs_sema::standard::standard_class_ids().boolean, Name::new("not"))
}

/// The arguments of a call as `orderedArguments` collects them, with the callee.
struct CallShape {
    /// The function, getter or setter.
    callee: CallableSymbol,
    /// `callee.contractOwner()` and its type parameters (the property's for accessors).
    owner: CallableSymbol,
    owner_type_parameters: Vec<TypeParamId>,
    /// Type parameters of the callee (`propertySymbol.fir.typeParameters` for accessors).
    type_parameters: Vec<TypeParamId>,
    /// Arguments of `typeArguments` (resolved), in type parameter order.
    type_arguments: Vec<Option<TypeId>>,
    receiver: Option<ExprRef>,
    dispatch_receiver: Option<ExprRef>,
    /// `None`: no argument mapping (`orderedArguments` returns `null`).
    value_arguments: Option<Vec<Option<ExprRef>>>,
    context_arguments: Vec<ExprRef>,
    rvalue: Option<ExprRef>,
}

impl BodyResolver {
    /// [`crate::dfa::host::DfaHost::call_contract_info`].
    pub(crate) fn contract_info_of_call(&self, call: ExprRef) -> Option<CallContractInfo> {
        // Contracts are resolved before IMPLICIT_TYPES_BODY_RESOLVE and apply there too; they have
        // no effect inside contract descriptions.
        if self.inside_contract_description {
            return None;
        }
        let shape = self.call_shape(call)?;
        if shape.callee.data().id == boolean_not_id() {
            return Some(CallContractInfo {
                boolean_not_receiver: shape.dispatch_receiver,
                direct_equals: None,
                contract: None,
                ordered_arguments: None,
                substitution: Vec::new(),
            });
        }
        let contract = resolved_contract(self.phase, shape.owner)?;
        let ordered_arguments = shape.value_arguments.clone().map(|values| {
            let mut v = Vec::with_capacity(values.len() + shape.context_arguments.len() + 2);
            v.push(shape.receiver);
            v.extend(values);
            v.extend(shape.context_arguments.iter().map(|a| Some(*a)));
            if shape.rvalue.is_some() {
                v.push(shape.rvalue);
            }
            v
        });
        Some(CallContractInfo {
            boolean_not_receiver: None,
            direct_equals: None,
            contract: Some(contract),
            ordered_arguments,
            substitution: self.contract_substitution(&shape),
        })
    }

    /// `getSubstitutor(callee, qualifiedAccess, originalFunction)` as one map.
    fn contract_substitution(&self, shape: &CallShape) -> Vec<(TypeParamId, TypeId)> {
        let type_arguments: SmallVec<[(TypeParamId, TypeId); 4]> =
            shape.type_parameters.iter().zip(&shape.type_arguments).filter_map(|(p, a)| a.map(|a| (*p, a))).collect();
        if shape.owner == shape.callee {
            return type_arguments.into_vec();
        }
        // `substitutorByMap(original -> callee type parameters).chain(typeArgumentsSubstitutor)`.
        let by_arguments = substitutor_by_map(type_arguments.clone(), false);
        let mut map: Vec<(TypeParamId, TypeId)> = shape
            .owner_type_parameters
            .iter()
            .zip(&shape.type_parameters)
            .map(|(o, c)| (*o, by_arguments.substitute_or_self(self.ctx, TypeId::type_parameter(*c, false))))
            .collect();
        map.extend(type_arguments);
        map
    }

    /// The callee and arguments of a function call, property access or assignment
    /// (`processConditionalContract`'s `callee` and `orderedArguments`).
    fn call_shape(&self, call: ExprRef) -> Option<CallShape> {
        let (body, _) = self.deref_xref(call);
        let x = |e| self.xref_in(body, e);
        let e = self.expr_of(call)?;
        match &e.kind {
            // `FirComponentCall` is a `FirFunctionCall`.
            ExprKind::Call { callee, resolved, .. } | ExprKind::ComponentCall { callee, resolved, .. } => {
                let (symbol, candidate) = self.callee_symbol(callee)?;
                if symbol.kind() != CallableKind::Function {
                    return None;
                }
                let type_parameters = symbol.data().type_parameters.to_vec();
                if let Some(c) = candidate {
                    return Some(self.candidate_call_shape(symbol, type_parameters, c));
                }
                let r = resolved.as_deref();
                let n_values = symbol.data().signature.get().map_or(0, |s| s.value_parameters.len());
                let value_arguments = r.and_then(|r| r.argument_mapping.as_ref()).map(|mapping| {
                    (0..n_values as u32).map(|i| mapping.iter().find(|m| m.parameter == i).map(|m| x(m.expr))).collect()
                });
                let owner = contract_owner(symbol);
                Some(CallShape {
                    callee: symbol,
                    owner,
                    owner_type_parameters: owner.data().type_parameters.to_vec(),
                    type_arguments: r.map(|r| r.type_arguments.iter().map(|p| p.type_or_none()).collect()).unwrap_or_default(),
                    type_parameters,
                    receiver: r.and_then(|r| r.extension_receiver.or(r.dispatch_receiver)).map(x),
                    dispatch_receiver: r.and_then(|r| r.dispatch_receiver).map(x),
                    value_arguments,
                    context_arguments: r.map(|r| r.context_arguments.iter().map(|a| x(*a)).collect()).unwrap_or_default(),
                    rvalue: None,
                })
            }
            ExprKind::QualifiedAccess { callee, resolved, .. } => {
                let (symbol, _) = self.callee_symbol(callee)?;
                let getter = accessor_of(symbol, true)?;
                let property_owner = contract_owner(symbol);
                let r = resolved.as_deref();
                Some(CallShape {
                    callee: getter,
                    owner: if property_owner == symbol { getter } else { accessor_of(property_owner, true)? },
                    owner_type_parameters: property_owner.data().type_parameters.to_vec(),
                    type_parameters: symbol.data().type_parameters.to_vec(),
                    type_arguments: r.map(|r| r.type_arguments.iter().map(|p| p.type_or_none()).collect()).unwrap_or_default(),
                    receiver: r.and_then(|r| r.extension_receiver.or(r.dispatch_receiver)).map(x),
                    dispatch_receiver: r.and_then(|r| r.dispatch_receiver).map(x),
                    value_arguments: Some(Vec::new()),
                    context_arguments: r.map(|r| r.context_arguments.iter().map(|a| x(*a)).collect()).unwrap_or_default(),
                    rvalue: None,
                })
            }
            ExprKind::Assignment { lvalue, rvalue } => {
                let lvalue_ref = x(*lvalue);
                let ExprKind::QualifiedAccess { callee, resolved, .. } = &self.expr_of(lvalue_ref)?.kind else { return None };
                let (symbol, _) = self.callee_symbol(callee)?;
                let setter = accessor_of(symbol, false)?;
                let property_owner = contract_owner(symbol);
                let r = resolved.as_deref();
                Some(CallShape {
                    callee: setter,
                    owner: if property_owner == symbol { setter } else { accessor_of(property_owner, false)? },
                    owner_type_parameters: property_owner.data().type_parameters.to_vec(),
                    type_parameters: symbol.data().type_parameters.to_vec(),
                    type_arguments: r.map(|r| r.type_arguments.iter().map(|p| p.type_or_none()).collect()).unwrap_or_default(),
                    receiver: r.and_then(|r| r.extension_receiver.or(r.dispatch_receiver)).map(x),
                    dispatch_receiver: r.and_then(|r| r.dispatch_receiver).map(x),
                    value_arguments: Some(Vec::new()),
                    context_arguments: r.map(|r| r.context_arguments.iter().map(|a| x(*a)).collect()).unwrap_or_default(),
                    rvalue: Some(x(*rvalue)),
                })
            }
            _ => None,
        }
    }

    /// `calleeReference.symbol` (the candidate's symbol before completion).
    fn callee_symbol(&self, callee: &Reference) -> Option<(CallableSymbol, Option<CandidateRef>)> {
        match callee {
            Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => Some((*c, None)),
            Reference::ResolvedError(e) if e.symbol.callable().is_some() => Some((e.symbol.callable()?, None)),
            Reference::WithCandidate { candidate, .. } => {
                let c = self.calls.candidates.get(candidate.0 as usize)?.clone();
                Some((c.symbol().callable()?, Some(c)))
            }
            _ => None,
        }
    }

    /// `orderedArguments` of a call that is not completed yet (from its candidate).
    fn candidate_call_shape(&self, callee: CallableSymbol, type_parameters: Vec<TypeParamId>, c: CandidateRef) -> CallShape {
        let atom_expr = |a: &crate::calls::atoms::AtomRef| a.expr.expr();
        let n_values = callee.data().signature.get().map_or(0, |s| s.value_parameters.len());
        let value_arguments = c.argument_mapping_initialized().then(|| {
            let mapping = c.argument_mapping();
            (0..n_values as u32).map(|i| mapping.iter().find(|(_, p)| *p == ParamRef::Value(i)).and_then(|(a, _)| atom_expr(a))).collect()
        });
        let dispatch_receiver = c.dispatch_receiver().as_ref().and_then(atom_expr);
        let owner = contract_owner(callee);
        // `qualifiedAccess.typeArguments` before completion: the written ones.
        let type_arguments = match &*c.type_argument_mapping.borrow() {
            crate::calls::candidate::TypeArgumentMapping::Mapped(arguments) => arguments
                .iter()
                .map(|a| match a {
                    crate::calls::call_info::TypeArgument::Type { ty, .. } => Some(*ty),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        CallShape {
            callee,
            owner,
            owner_type_parameters: owner.data().type_parameters.to_vec(),
            type_parameters,
            type_arguments,
            receiver: c.chosen_extension_receiver().as_ref().and_then(atom_expr).or(dispatch_receiver),
            dispatch_receiver,
            value_arguments,
            context_arguments: c.context_arguments().unwrap_or_default().iter().filter_map(atom_expr).collect(),
            rvalue: None,
        }
    }

    /// `FirCallCompleter.replaceLambdaArgumentEffects(call)`: the invocation kind (from
    /// `callsInPlace` effects, or `UNKNOWN` for inline functional parameters) and the inline
    /// status of the lambda arguments of a call about to be completed.
    pub(crate) fn replace_lambda_argument_effects(&mut self, call: ktrs_sema::hir::ExprId, candidate: &CandidateRef) {
        let Some(symbol) = candidate.symbol().callable() else { return };
        if !matches!(symbol.kind(), CallableKind::Function | CallableKind::Constructor) {
            return;
        }
        let Some(signature) = symbol.data().signature.get() else { return };
        let is_inline = symbol.data().status.get().is_some_and(|s| s.has(sf::INLINE)) || is_array_constructor_with_lambda(symbol);
        // Recursive contracts are prohibited: no contract is applied during contract resolution.
        let contract = if self.inside_contract_description { None } else { resolved_contract(self.phase, contract_owner(symbol)) };
        let mut kinds: Vec<(u32, EventOccurrencesRange)> = Vec::new();
        let mut parameters_with_holds_in_effect: Vec<u32> = Vec::new();
        for effect in contract.iter().flat_map(|c| c.effects.iter()) {
            // TODO upstream: callsInPlace contracts on receivers (KT-59681).
            match effect {
                EffectDeclaration::CallsInPlace { parameter_index, kind } if *parameter_index >= 0 && (*parameter_index as usize) < signature.value_parameters.len() => {
                    match kinds.iter_mut().find(|(i, _)| *i == *parameter_index as u32) {
                        Some(k) => k.1 = *kind,
                        None => kinds.push((*parameter_index as u32, *kind)),
                    }
                }
                EffectDeclaration::HoldsIn { parameter_index, .. } if *parameter_index >= 0 && (*parameter_index as usize) < signature.value_parameters.len() => {
                    parameters_with_holds_in_effect.push(*parameter_index as u32);
                }
                _ => {}
            }
        }
        if kinds.is_empty() && !is_inline {
            return;
        }
        if !candidate.argument_mapping_initialized() {
            return;
        }
        let mapping: Vec<(Option<ExprRef>, ParamRef)> = candidate.argument_mapping().iter().map(|(a, p)| (a.expr.expr(), *p)).collect();
        for (argument, parameter) in mapping {
            let ParamRef::Value(index) = parameter else { continue };
            let Some(argument) = argument else { continue };
            let (body, e) = self.deref_xref(argument);
            if body != self.body_id {
                continue;
            }
            let ExprKind::AnonymousFunction(lambda) = self.arena.exprs[e.idx()].kind else { continue };
            let p = &signature.value_parameters[index as usize];
            let inline_status = self.inline_status_for_parameter(symbol, index, is_inline);
            let function_kind = self.ctx.function_type_kind(p.ty);
            let kind = kinds.iter().find(|(i, _)| *i == index).map(|(_, k)| *k).or_else(|| {
                // Inline functional parameters have to be called in-place.
                (is_inline && !p.is_noinline && !p.is_crossinline && function_kind.is_some_and(|k| !k.is_reflect_type())).then_some(EventOccurrencesRange::Unknown)
            });
            let DeclKind::AnonymousFunction(af) = &mut self.arena.decls[lambda.idx()].kind else { continue };
            let resolved = af.resolved.get_or_insert_with(|| {
                Box::new(ResolvedAnonymousFunction {
                    invocation_kind: None,
                    lambda_argument_parent: None,
                    inline_status: InlineStatus::Unknown,
                    // Written by completion.
                    function_type: TypeId::error(ktrs_sema::types::ErrorKind::Other("lambda is not completed".into())),
                    implicit_it: None,
                })
            });
            resolved.inline_status = inline_status;
            if let Some(k) = kind {
                resolved.invocation_kind = Some(to_invocation_kind(k));
            }
            if parameters_with_holds_in_effect.contains(&index) {
                resolved.lambda_argument_parent = Some(call);
            }
        }
    }

    /// `FirAnonymousFunction.transformInlineStatus(parameter, functionIsInline, session)`.
    fn inline_status_for_parameter(&self, function: CallableSymbol, index: u32, function_is_inline: bool) -> InlineStatus {
        let signature = function.data().signature.get().expect("signature");
        let parameter = &signature.value_parameters[index as usize];
        let original = if function != unwrap_fake_overrides(function) {
            unwrap_fake_overrides(function).data().signature.get().and_then(|s| s.value_parameters.iter().find(|p| p.name == parameter.name)).unwrap_or(parameter)
        } else {
            parameter
        };
        match self.ctx.function_type_kind(original.ty) {
            None => InlineStatus::NoInline,
            Some(k) if !k.is_inlineable() => InlineStatus::NoInline,
            Some(_) if original.is_noinline => InlineStatus::NoInline,
            Some(_) if original.is_crossinline && function_is_inline => InlineStatus::CrossInline,
            Some(_) if function_is_inline => InlineStatus::Inline,
            Some(_) => InlineStatus::NoInline,
        }
    }
}

fn to_invocation_kind(k: EventOccurrencesRange) -> InvocationKind {
    match k {
        EventOccurrencesRange::AtMostOnce => InvocationKind::AtMostOnce,
        EventOccurrencesRange::ExactlyOnce => InvocationKind::ExactlyOnce,
        EventOccurrencesRange::AtLeastOnce => InvocationKind::AtLeastOnce,
        EventOccurrencesRange::Zero | EventOccurrencesRange::MoreThanOnce | EventOccurrencesRange::Unknown => InvocationKind::Unknown,
    }
}

/// `FirFunctionSymbol.isArrayConstructorWithLambda`: `Array(size) { init }` and the primitive
/// array constructors with an `init` parameter.
fn is_array_constructor_with_lambda(symbol: CallableSymbol) -> bool {
    if symbol.kind() != CallableKind::Constructor {
        return false;
    }
    let Some(class) = symbol.data().id.class else { return false };
    let kotlin = FqName::ROOT.child(ktrs_sema::name::known::KOTLIN);
    class.package() == kotlin
        && class.relative().as_string().ends_with("Array")
        && symbol.data().signature.get().is_some_and(|s| s.value_parameters.len() == 2)
}

/// The getter (`is_getter`) or setter of a property (`FirProperty.getter/setter`).
fn accessor_of(property: CallableSymbol, is_getter: bool) -> Option<CallableSymbol> {
    if property.kind() != CallableKind::Property {
        return None;
    }
    let a = property.data().accessors.get()?;
    if is_getter {
        a.getter
    } else {
        a.setter
    }
}

