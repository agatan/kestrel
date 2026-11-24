//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/stages/
//! FirArgumentsToParametersMapper.kt and the `MapArguments` stage of ResolutionStages.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Dynamic scopes (JS) are not supported. `declaresDefaultValue` uses `ValueParam::has_default`
//! (filled with the inherited defaults of overrides by the symbol layer).

use std::rc::Rc;

use ktrs_sema::hir::CallOrigin;
use ktrs_sema::name::{known, Name};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, Signature};
use ktrs_sema::typesystem::LanguageFeature;

use crate::member_scopes::{self, ProcessorAction, ScopeRef, ScopeSubstitutor};

use super::super::atoms::{create_raw_atom, is_trailing_lambda_atom, AtomExpr, AtomRef, ConeResolutionAtom};
use super::super::call_info::CallSite;
use super::super::candidate::{Candidate, CandidateSymbol, CheckerSink, ForbiddenNamedArgumentsTarget, OriginScope, ParamRef, ResolutionDiagnostic, StageResult};
use super::super::symbol_utils as su;
use super::super::ResolutionHost;

/// `ResolvedCallArgument`.
#[derive(Clone, Debug)]
pub enum ResolvedCallArgument {
    DefaultArgument,
    SimpleArgument(AtomRef),
    VarargArgument(Vec<AtomRef>),
}

/// `ArgumentMapping`.
pub struct ArgumentMapping {
    /// `parameterToCallArgumentMap` (insertion ordered).
    pub parameter_to_call_argument_map: Vec<(ParamRef, ResolvedCallArgument)>,
    pub diagnostics: Vec<ResolutionDiagnostic>,
}

impl ArgumentMapping {
    /// `toArgumentToParameterMapping()`.
    pub fn to_argument_to_parameter_mapping(&self) -> Vec<(AtomRef, ParamRef)> {
        let mut result = Vec::new();
        for (p, a) in &self.parameter_to_call_argument_map {
            match a {
                ResolvedCallArgument::SimpleArgument(a) => result.push((a.clone(), *p)),
                ResolvedCallArgument::VarargArgument(args) => result.extend(args.iter().map(|a| (a.clone(), *p))),
                ResolvedCallArgument::DefaultArgument => {}
            }
        }
        result
    }

    /// `numDefaults()`.
    pub fn num_defaults(&self) -> usize {
        self.parameter_to_call_argument_map.iter().filter(|(_, a)| matches!(a, ResolvedCallArgument::DefaultArgument)).count()
    }
}

/// `MapArguments` stage.
pub fn map_arguments_stage(host: &mut dyn ResolutionHost, candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    let function = match candidate.symbol() {
        CandidateSymbol::Callable(function) => function,
        // A `FirErrorFunction` has no value parameters: every argument is too many (and is still
        // resolved by CheckArguments, without an expected type).
        CandidateSymbol::ErrorFunction => {
            let arguments: Vec<AtomRef> = candidate.call_info.arguments.iter().map(|a| create_raw_atom(host, a)).collect();
            candidate.initialize_argument_mapping(arguments, Vec::new());
            return Ok(());
        }
        _ => {
            sink.report_diagnostic(ResolutionDiagnostic::HiddenCandidate);
            return Ok(());
        }
    };
    if !matches!(function.kind(), CallableKind::Function | CallableKind::Constructor | CallableKind::PropertyAccessor | CallableKind::AnonymousFunction) {
        sink.report_diagnostic(ResolutionDiagnostic::HiddenCandidate);
        return Ok(());
    }
    let mut arguments: Vec<AtomRef> = Vec::new();
    if let Some(expected_context_types) = expected_context_parameter_types_for_invoke(host, candidate, function, sink) {
        for _ in &expected_context_types {
            arguments.push(ConeResolutionAtom::leaf(AtomExpr::Stub { ty: None, source: ktrs_sema::hir::Source::NONE }));
        }
        candidate.expected_context_parameter_count_for_invoke.set(Some(expected_context_types.len()));
    }
    // Atoms are re-created for each candidate (postponed sub atoms are per candidate).
    for a in candidate.call_info.arguments.iter() {
        arguments.push(create_raw_atom(host, a));
    }
    let call_site_is_operator_call = candidate.call_info.call_site.function_call_origin() == Some(CallOrigin::Operator);
    let mapping = map_arguments(
        host,
        &arguments,
        function,
        candidate.origin_scope,
        call_site_is_operator_call,
        host.session().supports(LanguageFeature::ExplicitContextArguments),
    );
    candidate.initialize_argument_mapping(arguments, mapping.to_argument_to_parameter_mapping());
    candidate.num_defaults.set(mapping.num_defaults());
    for d in mapping.diagnostics {
        sink.report_diagnostic(d);
    }
    sink.yield_if_need()
}

/// `getExpectedContextParameterTypesForInvoke`.
fn expected_context_parameter_types_for_invoke(
    host: &dyn ResolutionHost,
    candidate: &Candidate,
    function: CallableSymbol,
    sink: &CheckerSink<'_>,
) -> Option<Vec<ktrs_sema::types::TypeId>> {
    if !candidate.call_info.is_implicit_invoke() {
        return None;
    }
    let ctx = host.session().ctx;
    let dispatch = candidate.dispatch_receiver()?;
    let t = ctx.fully_expanded_type(dispatch.resolved_type(host));
    let context_types = super::function_types::context_parameter_types(ctx, t);
    if context_types.is_empty() {
        return None;
    }
    if context_types.len() + candidate.call_info.arguments.len() > su::signature(function).value_parameters.len() {
        if candidate.call_info.implicit_invoke_mode == super::super::call_info::ImplicitInvokeMode::ReceiverAsArgument {
            sink.report_diagnostic(ResolutionDiagnostic::UnsupportedContextualDeclarationCall);
        }
        return None;
    }
    let s = host.session();
    (s.supports(LanguageFeature::ContextParameters) || s.supports(LanguageFeature::ContextReceivers)).then_some(context_types)
}

/// `BodyResolveComponents.mapArguments(arguments, function, originScope, callSiteIsOperatorCall, lookInContextParameters)`.
pub fn map_arguments(
    host: &dyn ResolutionHost,
    arguments: &[AtomRef],
    function: CallableSymbol,
    origin_scope: Option<OriginScope>,
    call_site_is_operator_call: bool,
    look_in_context_parameters: bool,
) -> ArgumentMapping {
    let signature = su::signature(function);
    if arguments.is_empty() && signature.value_parameters.is_empty() {
        return ArgumentMapping { parameter_to_call_argument_map: Vec::new(), diagnostics: Vec::new() };
    }
    let mut non_lambda_arguments: Vec<AtomRef> = Vec::new();
    let mut excess_lambda_arguments: Vec<AtomRef> = Vec::new();
    let mut external_argument: Option<AtomRef> = None;
    for a in arguments {
        if is_trailing_lambda_atom(host, a) {
            if external_argument.is_none() {
                external_argument = Some(a.clone());
            } else {
                excess_lambda_arguments.push(a.clone());
            }
        } else {
            non_lambda_arguments.push(a.clone());
        }
    }
    let is_indexed_set_operator = call_site_is_operator_call && function.kind() == CallableKind::Function && su::is_operator(function) && function.name() == known::SET;
    let default_value_scope = default_value_scope(host, function, origin_scope);
    let mut p = Processor {
        function,
        signature,
        origin_scope,
        default_value_scope,
        is_indexed_set_operator,
        look_in_context_parameters,
        state: State::PositionArguments,
        current_positioned_parameter_index: 0,
        vararg_arguments: None,
        name_to_parameter: None,
        diagnostics: Vec::new(),
        result: Vec::with_capacity(signature.value_parameters.len()),
        forbidden_named_arguments_target: None,
        forbidden_computed: false,
    };
    p.process_non_lambda_arguments(&non_lambda_arguments);
    if let Some(e) = external_argument {
        p.process_external_argument(e);
    }
    for a in excess_lambda_arguments {
        p.add_diagnostic(ResolutionDiagnostic::ManyLambdaExpressionArguments { argument: a });
    }
    p.process_defaults_and_run_checks();
    ArgumentMapping { parameter_to_call_argument_map: p.result, diagnostics: p.diagnostics }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    PositionArguments,
    VarargPosition,
    NamedOnlyArguments,
}

struct Processor {
    function: CallableSymbol,
    signature: &'static Signature,
    origin_scope: Option<OriginScope>,
    /// The scope `declaresDefaultValue` looks for overridden functions in.
    default_value_scope: Option<ScopeRef>,
    is_indexed_set_operator: bool,
    look_in_context_parameters: bool,
    state: State,
    current_positioned_parameter_index: usize,
    vararg_arguments: Option<Vec<AtomRef>>,
    name_to_parameter: Option<Vec<(Name, ParamRef)>>,
    diagnostics: Vec<ResolutionDiagnostic>,
    result: Vec<(ParamRef, ResolvedCallArgument)>,
    forbidden_named_arguments_target: Option<ForbiddenNamedArgumentsTarget>,
    forbidden_computed: bool,
}

impl Processor {
    fn get(&self, p: ParamRef) -> Option<&ResolvedCallArgument> {
        self.result.iter().find(|(q, _)| *q == p).map(|(_, a)| a)
    }

    fn put(&mut self, p: ParamRef, a: ResolvedCallArgument) {
        match self.result.iter_mut().find(|(q, _)| *q == p) {
            Some(slot) => slot.1 = a,
            None => self.result.push((p, a)),
        }
    }

    fn add_diagnostic(&mut self, d: ResolutionDiagnostic) {
        self.diagnostics.push(d);
    }

    fn value_parameter_count(&self) -> usize {
        self.signature.value_parameters.len()
    }

    fn is_vararg(&self, index: usize) -> bool {
        self.signature.value_parameters[index].vararg_element.is_some()
    }

    /// `forbiddenNamedArgumentsTargetOrNull(originScope)`.
    fn forbidden_named_arguments_target(&mut self) -> Option<ForbiddenNamedArgumentsTarget> {
        if !self.forbidden_computed {
            self.forbidden_computed = true;
            self.forbidden_named_arguments_target = forbidden_named_arguments_target(self.function, self.origin_scope);
        }
        self.forbidden_named_arguments_target
    }

    fn process_non_lambda_arguments(&mut self, arguments: &[AtomRef]) {
        let last = arguments.len().wrapping_sub(1);
        for (i, a) in arguments.iter().enumerate() {
            self.process_non_lambda_argument(a.clone(), i == last);
        }
        if self.state == State::VarargPosition {
            self.complete_vararg_position_arguments();
        }
    }

    fn process_non_lambda_argument(&mut self, atom: AtomRef, is_last_argument: bool) {
        let named = atom.wrapper.as_ref().and_then(|w| w.name);
        let Some(name) = named else {
            if self.state == State::VarargPosition && self.is_indexed_set_operator && is_last_argument {
                self.complete_vararg_position_arguments();
            }
            self.process_position_argument(atom, is_last_argument);
            return;
        };
        if self.state == State::VarargPosition {
            self.complete_vararg_position_arguments();
        }
        self.process_named_argument(atom, name);
    }

    fn process_position_argument(&mut self, argument: AtomRef, is_last_argument: bool) {
        if self.state == State::NamedOnlyArguments {
            self.add_diagnostic(ResolutionDiagnostic::MixingNamedAndPositionArguments { argument });
            return;
        }
        let assigned_parameter_index: isize = if self.is_indexed_set_operator {
            let last_parameter_index = self.value_parameter_count() as isize - 1;
            if is_last_argument {
                last_parameter_index
            } else if self.current_positioned_parameter_index as isize >= last_parameter_index {
                -1
            } else {
                self.current_positioned_parameter_index as isize
            }
        } else {
            self.current_positioned_parameter_index as isize
        };
        if assigned_parameter_index < 0 || assigned_parameter_index as usize >= self.value_parameter_count() {
            self.add_diagnostic(ResolutionDiagnostic::TooManyArguments { argument, function: self.function });
            return;
        }
        let index = assigned_parameter_index as usize;
        if !self.is_vararg(index) {
            self.current_positioned_parameter_index += 1;
            self.put(ParamRef::Value(index as u32), ResolvedCallArgument::SimpleArgument(argument));
            self.state = State::PositionArguments;
        } else {
            self.vararg_arguments.get_or_insert_with(Vec::new).push(argument);
            self.state = State::VarargPosition;
        }
    }

    fn process_named_argument(&mut self, atom: AtomRef, name: Name) {
        if let Some(t) = self.forbidden_named_arguments_target() {
            self.add_diagnostic(ResolutionDiagnostic::NamedArgumentNotAllowed { argument: atom.clone(), function: self.function, forbidden_target: t });
        }
        let state_allows_mixed = self.state != State::NamedOnlyArguments;
        self.state = State::NamedOnlyArguments;
        let Some(parameter) = self.find_parameter_by_name(&atom, name) else { return };
        if self.get(parameter).is_some() {
            self.add_diagnostic(ResolutionDiagnostic::ArgumentPassedTwice { argument: atom });
            return;
        }
        self.put(parameter, ResolvedCallArgument::SimpleArgument(atom));
        if state_allows_mixed && parameter == ParamRef::Value(self.current_positioned_parameter_index as u32) && self.current_positioned_parameter_index < self.value_parameter_count() {
            self.state = State::PositionArguments;
            self.current_positioned_parameter_index += 1;
        }
    }

    fn process_external_argument(&mut self, external: AtomRef) {
        let n = self.value_parameter_count();
        if n == 0 {
            self.add_diagnostic(ResolutionDiagnostic::TooManyArguments { argument: external, function: self.function });
            return;
        }
        let last = ParamRef::Value(n as u32 - 1);
        if self.is_vararg(n - 1) {
            self.add_diagnostic(ResolutionDiagnostic::VarargArgumentOutsideParentheses { argument: external, parameter: last });
            return;
        }
        if self.get(last).is_some() {
            self.add_diagnostic(ResolutionDiagnostic::TooManyArguments { argument: external, function: self.function });
            return;
        }
        self.put(last, ResolvedCallArgument::SimpleArgument(external));
    }

    fn process_defaults_and_run_checks(&mut self) {
        let mut spread_errors = Vec::new();
        for (p, a) in &self.result {
            let is_vararg = match p {
                ParamRef::Value(i) => self.is_vararg(*i as usize),
                ParamRef::Context(_) => false,
            };
            if !is_vararg {
                match a {
                    ResolvedCallArgument::SimpleArgument(arg) => {
                        if arg.wrapper.as_ref().is_some_and(|w| w.is_spread) {
                            spread_errors.push(arg.clone());
                        }
                    }
                    other => panic!("Incorrect resolved argument for parameter {p:?}: {other:?}"),
                }
            }
        }
        for a in spread_errors {
            self.add_diagnostic(ResolutionDiagnostic::NonVarargSpread { argument: a });
        }
        for index in 0..self.value_parameter_count() {
            let p = ParamRef::Value(index as u32);
            if self.get(p).is_some() {
                continue;
            }
            if declares_default_value(self.function, self.default_value_scope, index) {
                self.put(p, ResolvedCallArgument::DefaultArgument);
            } else if self.is_vararg(index) {
                self.put(p, ResolvedCallArgument::VarargArgument(Vec::new()));
            } else {
                self.add_diagnostic(ResolutionDiagnostic::NoValueForParameter { parameter: p, function: self.function });
            }
        }
    }

    fn complete_vararg_position_arguments(&mut self) {
        assert_eq!(self.state, State::VarargPosition, "Incorrect state");
        let p = ParamRef::Value(self.current_positioned_parameter_index as u32);
        let args = self.vararg_arguments.clone().expect("vararg arguments");
        self.put(p, ResolvedCallArgument::VarargArgument(args));
    }

    fn value_and_context_parameters(&self) -> Vec<ParamRef> {
        let mut v: Vec<ParamRef> = (0..self.value_parameter_count() as u32).map(ParamRef::Value).collect();
        if self.look_in_context_parameters {
            v.extend((0..self.signature.context_parameters.len() as u32).map(ParamRef::Context));
        }
        v
    }

    fn get_parameter_by_name(&mut self, name: Name) -> Option<ParamRef> {
        if self.name_to_parameter.is_none() {
            let mut map: Vec<(Name, ParamRef)> = Vec::new();
            if are_named_arguments_forbidden_ignoring_overridden(self.function) && self.forbidden_named_arguments_target().is_none() {
                if let Some(scope) = self.origin_scope.and_then(OriginScope::type_scope) {
                    let params = self.value_and_context_parameters();
                    let look_in_context = self.look_in_context_parameters;
                    member_scopes::process_all_overridden(scope, member_scopes::OverriddenKind::Function, self.function, &mut |o| {
                        if are_named_arguments_forbidden_ignoring_overridden(o) {
                            return ProcessorAction::Next;
                        }
                        let names = parameter_names(o, look_in_context);
                        for (i, p) in params.iter().enumerate() {
                            if let Some(n) = names.get(i) {
                                if !n.is_special() {
                                    map.push((*n, *p));
                                }
                            }
                        }
                        ProcessorAction::Stop
                    });
                }
            } else {
                for p in self.value_and_context_parameters() {
                    let vp = p.get(self.signature);
                    let n = vp.ty.attrs().parameter_name.unwrap_or(vp.name);
                    if n.is_special() {
                        continue;
                    }
                    map.push((n, p));
                }
            }
            self.name_to_parameter = Some(map);
        }
        self.name_to_parameter.as_ref().expect("initialized").iter().find(|(n, _)| *n == name).map(|(_, p)| *p)
    }

    fn find_parameter_by_name(&mut self, atom: &AtomRef, name: Name) -> Option<ParamRef> {
        let mut parameter = self.get_parameter_by_name(name);
        let is_override_or_java = self.function.kind() == CallableKind::Function && (member_scopes::is_from_supertypes(self.function) || su::is_java_or_enhancement(self.function));
        let scope = self.origin_scope.and_then(OriginScope::type_scope);
        let look_in_context = self.look_in_context_parameters;
        let mut ambiguous = false;
        if parameter.is_none() {
            if is_override_or_java {
                if let Some(scope) = scope {
                    let params = self.value_and_context_parameters();
                    let mut matched_index: Option<usize> = None;
                    let mut allowed: Option<Vec<Name>> = None;
                    member_scopes::process_all_overridden(scope, member_scopes::OverriddenKind::Function, self.function, &mut |o| {
                        if are_named_arguments_forbidden_ignoring_overridden(o) {
                            return ProcessorAction::Next;
                        }
                        let names = parameter_names(o, look_in_context);
                        if let Some(mi) = matched_index {
                            if let Some(some_name) = names.get(mi) {
                                if !some_name.is_special() && *some_name != name {
                                    ambiguous = true;
                                    return ProcessorAction::Stop;
                                }
                            }
                            ProcessorAction::Next
                        } else {
                            match names.iter().position(|n| !n.is_special() && *n == name) {
                                Some(mi) => {
                                    matched_index = Some(mi);
                                    parameter = params.get(mi).copied();
                                    if allowed.as_ref().and_then(|a| a.get(mi)).is_some() {
                                        ambiguous = true;
                                        ProcessorAction::Stop
                                    } else {
                                        ProcessorAction::Next
                                    }
                                }
                                None => {
                                    allowed = Some(names);
                                    ProcessorAction::Next
                                }
                            }
                        }
                    });
                }
            }
            if parameter.is_none() {
                self.add_diagnostic(ResolutionDiagnostic::NameNotFound { argument: atom.clone(), function: self.function });
            }
        } else if is_override_or_java {
            let matched_index = self.name_to_parameter.as_ref().expect("initialized").iter().position(|(n, _)| *n == name);
            if let (Some(mi), Some(scope)) = (matched_index, scope) {
                member_scopes::process_all_overridden(scope, member_scopes::OverriddenKind::Function, self.function, &mut |o| {
                    if are_named_arguments_forbidden_ignoring_overridden(o) {
                        return ProcessorAction::Next;
                    }
                    let names = parameter_names(o, look_in_context);
                    if let Some(some_name) = names.get(mi) {
                        if !some_name.is_special() && *some_name != name {
                            ambiguous = true;
                            return ProcessorAction::Stop;
                        }
                    }
                    ProcessorAction::Next
                });
            }
        }
        if ambiguous {
            self.add_diagnostic(ResolutionDiagnostic::NameForAmbiguousParameter { argument: atom.clone() });
        }
        parameter
    }
}

fn parameter_names(f: CallableSymbol, look_in_context: bool) -> Vec<Name> {
    let s = su::signature(f);
    let mut v: Vec<Name> = s.value_parameters.iter().map(|p| p.name).collect();
    if look_in_context {
        v.extend(s.context_parameters.iter().map(|p| p.name));
    }
    v
}

/// `areNamedArgumentsForbiddenIgnoringOverridden()`: functions without stable parameter names
/// (Java, `hasStableParameterNames == false`).
fn are_named_arguments_forbidden_ignoring_overridden(f: CallableSymbol) -> bool {
    forbidden_named_arguments_target_ignoring_overridden(f).is_some()
}

fn forbidden_named_arguments_target_ignoring_overridden(f: CallableSymbol) -> Option<ForbiddenNamedArgumentsTarget> {
    // A substitution override (`Function1<String, Boolean>.invoke`, `ArrayList<String>.add`) has
    // the parameter names of its original.
    let mut f = member_scopes::unwrap_substitution_overrides(f);
    // `unwrapFakeOverridesOrDelegated()`: a member implemented by delegation (`class K : J by j`)
    // has the parameter names of the member it delegates to.
    while member_scopes::is_delegated(f) {
        let Some(original) = f.data().original else { break };
        f = member_scopes::unwrap_substitution_overrides(original);
    }
    let d = f.data();
    // `if (hasStableParameterNames) return null`: the constructor of a Java annotation class
    // (`buildConstructorForAnnotationClass`) has stable names, other Java members do not.
    if d.origin.is_java() {
        if d.status.get().is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::HAS_STABLE_PARAMETER_NAMES)) {
            return None;
        }
        return Some(ForbiddenNamedArgumentsTarget::NonKotlinFunction);
    }
    // Synthetic `invoke` of function types.
    if d.origin == ktrs_sema::symbols::Origin::BuiltIns && f.name() == known::INVOKE {
        if let Some(c) = d.dispatch_class {
            if ktrs_sema::standard::FunctionTypeKind::of_class_id(c).is_some() {
                return Some(ForbiddenNamedArgumentsTarget::InvokeOnFunctionType);
            }
        }
    }
    None
}

/// `forbiddenNamedArgumentsTargetOrNull(originScope)`: forbidden unless some overridden member
/// allows named arguments.
fn forbidden_named_arguments_target(f: CallableSymbol, origin_scope: Option<OriginScope>) -> Option<ForbiddenNamedArgumentsTarget> {
    let target = forbidden_named_arguments_target_ignoring_overridden(f)?;
    if target != ForbiddenNamedArgumentsTarget::NonKotlinFunction {
        return Some(target);
    }
    let Some(scope) = origin_scope.and_then(OriginScope::type_scope) else { return Some(target) };
    if f.kind() != CallableKind::Function {
        return Some(target);
    }
    let mut allowed = false;
    member_scopes::process_all_overridden(scope, member_scopes::OverriddenKind::Function, f, &mut |o| {
        if forbidden_named_arguments_target_ignoring_overridden(o).is_none() {
            allowed = true;
            ProcessorAction::Stop
        } else {
            ProcessorAction::Next
        }
    });
    if allowed {
        None
    } else {
        Some(target)
    }
}

/// The type scope of `FirDefaultParametersResolver.declaresDefaultValue`: the origin scope when it
/// is a type scope; for importing scopes (a member imported from an object) the scope of the
/// containing class (`scopeForClass(ConeSubstitutor.Empty, ...)`).
fn default_value_scope(host: &dyn ResolutionHost, f: CallableSymbol, origin_scope: Option<OriginScope>) -> Option<ScopeRef> {
    match origin_scope? {
        OriginScope::Type(s) => Some(s),
        OriginScope::Importing { .. } if f.kind() == CallableKind::Function => {
            let class_id = member_scopes::containing_class_lookup_tag(f)?;
            let session = host.session();
            let class = session.resolver.class_like(session.session, class_id)?;
            Some(session.scope_session.scope_for_class(class, ScopeSubstitutor::EMPTY, class_id))
        }
        _ => None,
    }
}

/// `FirDefaultParametersResolver.declaresDefaultValue(function, originScope, index)`: the parameter
/// or the corresponding parameter of an overridden function has a default value (`scope` is
/// [`default_value_scope`]).
fn declares_default_value(f: CallableSymbol, scope: Option<ScopeRef>, index: usize) -> bool {
    if su::signature(f).value_parameters[index].has_default {
        return true;
    }
    let Some(scope) = scope else { return false };
    if f.kind() != CallableKind::Function {
        return false;
    }
    let mut found = false;
    member_scopes::process_all_overridden(scope, member_scopes::OverriddenKind::Function, f, &mut |o| {
        if su::signature(o).value_parameters.get(index).is_some_and(|p| p.has_default) {
            found = true;
            ProcessorAction::Stop
        } else {
            ProcessorAction::Next
        }
    });
    found
}

/// Whether a call site is a function call (helpers for `callSiteIsOperatorCall`).
pub fn is_function_call(site: CallSite) -> bool {
    matches!(site, CallSite::FunctionCall { .. })
}

pub fn unused(_: Rc<()>) {}
