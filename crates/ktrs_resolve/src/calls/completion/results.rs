//! Port of the core of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/
//! FirCallCompletionResultsWriterTransformer.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! Instead of transforming the call tree, the writer produces [`CompletionWrite`]s for body
//! resolution to apply, in visiting order (a call before its arguments, a lambda before the
//! calls of its return expressions).
//!
//! Not ported yet: `updateSubstitutedMemberIfReceiverContainsTypeVariable`, PCLA tasks, wrapping
//! arguments in SAM/function-kind conversion expressions (the conversions are reported in the
//! write instead), collection literals.

use std::rc::Rc;

use ktrs_sema::typesystem::approximator::TypeApproximatorConfiguration;
use ktrs_sema::typesystem::substitution::ConeSubstitutor;
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::types::{attr_flags, Projection, TypeId, TypeKind};

use crate::tower_data::ImplicitValueRef;

use super::super::atoms::{AtomExpr, AtomKind, AtomRef, PostponedAtom};
use super::super::call_resolver::NamedReference;
use super::super::candidate::{CandidateRef, CandidateSymbol, FunctionConversionDescription, ParamRef, SamConversionInfo, TypeArgumentMapping};
use super::super::diagnostics::{create_cone_diagnostic_for_candidate_with_error, ConeCallDiagnostic};
use super::super::{ExprRef, ResolutionHost};

/// A receiver or context argument of a resolved call.
#[derive(Clone, Debug)]
pub enum ReceiverWrite {
    Expr(ExprRef),
    /// An implicit receiver / context parameter value (`this@...` to materialize).
    Implicit(ImplicitValueRef),
    /// A stub (callable reference LHS type).
    Stub(Option<TypeId>),
}

fn receiver_of(a: &AtomRef) -> ReceiverWrite {
    match &a.expr {
        AtomExpr::Expr(e) => ReceiverWrite::Expr(*e),
        AtomExpr::Implicit { value, .. } => ReceiverWrite::Implicit(value.clone()),
        AtomExpr::Stub { ty, .. } => ReceiverWrite::Stub(*ty),
    }
}

/// The resolved callee written into a call (`FirResolvedNamedReference` / error reference).
#[derive(Clone, Debug)]
pub enum CalleeWrite {
    Resolved(CandidateSymbol),
    /// `FirResolvedErrorReference` (`toResolvedReference` of an unsuccessful candidate).
    Error { symbol: CandidateSymbol, diagnostic: ConeCallDiagnostic },
}

/// The results for one call (`transformFunctionCall` / `transformQualifiedAccessExpression` /
/// `transformDelegatedConstructorCall`).
#[derive(Clone, Debug)]
pub struct ResolvedCallWrite {
    pub expr: ExprRef,
    pub candidate: CandidateRef,
    pub callee: CalleeWrite,
    /// `resultType` (substituted, approximated).
    pub result_type: TypeId,
    /// Inferred type arguments (one per type parameter of the callee).
    pub type_arguments: Vec<TypeId>,
    pub dispatch_receiver: Option<ReceiverWrite>,
    pub extension_receiver: Option<ReceiverWrite>,
    pub context_arguments: Vec<ReceiverWrite>,
    /// Argument expressions (unwrapped from named/spread wrappers) to their parameter, in
    /// argument order (`FirResolvedArgumentList.mapping`).
    pub argument_mapping: Vec<(ExprRef, ParamRef)>,
    /// Substituted expected type of each argument (for the writer's argument transformations).
    pub argument_expected_types: Vec<(ExprRef, TypeId)>,
    /// SAM conversions of arguments.
    pub sam_conversions: Vec<(ExprRef, SamConversionInfo)>,
    /// Function kind / unit conversions of arguments.
    pub function_conversions: Vec<(ExprRef, FunctionConversionDescription)>,
}

/// The results for a lambda (`transformAnonymousFunction`).
#[derive(Clone, Debug)]
pub struct LambdaWrite {
    pub expr: ExprRef,
    pub receiver_type: Option<TypeId>,
    pub context_parameter_types: Vec<TypeId>,
    pub parameter_types: Vec<TypeId>,
    pub return_type: TypeId,
    /// The type of the anonymous function expression (a function type).
    pub function_type: TypeId,
}

/// The results for a callable reference (`transformCallableReferenceAccess`).
#[derive(Clone, Debug)]
pub struct CallableReferenceWrite {
    pub expr: ExprRef,
    pub reference: Option<NamedReference>,
    pub resolved_type: TypeId,
    pub call: Option<ResolvedCallWrite>,
}

/// The final substitutor of a completed call tree.
#[derive(Clone)]
pub struct FinalSubstitutor(pub Rc<dyn ConeSubstitutor>);

impl std::fmt::Debug for FinalSubstitutor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FinalSubstitutor")
    }
}

/// One write of the completion results writer.
#[derive(Clone, Debug)]
pub enum CompletionWrite {
    Call(ResolvedCallWrite),
    Lambda(LambdaWrite),
    CallableReference(CallableReferenceWrite),
    /// `FirTypeVariablesAfterPCLATransformer`: substitute the final types into every expression
    /// type and type reference of a lambda analyzed with PCLA.
    SubstituteAfterPcla { lambda: ExprRef, substitutor: FinalSubstitutor },
    /// The final type of an argument expression (integer literals approximated to the expected
    /// type).
    ExpressionType { expr: ExprRef, ty: TypeId },
}

impl CompletionWrite {
    /// The expression the write applies to.
    pub fn expr(&self) -> ExprRef {
        match self {
            CompletionWrite::Call(c) => c.expr,
            CompletionWrite::Lambda(l) => l.expr,
            CompletionWrite::CallableReference(c) => c.expr,
            CompletionWrite::SubstituteAfterPcla { lambda, .. } => *lambda,
            CompletionWrite::ExpressionType { expr, .. } => *expr,
        }
    }
}

/// `FirCallCompletionResultsWriterTransformer` with its final substitutor.
pub struct ResultsWriter {
    substitutor: Rc<dyn ConeSubstitutor>,
    writes: Vec<CompletionWrite>,
}

impl ResultsWriter {
    pub fn new(_host: &dyn ResolutionHost, substitutor: Box<dyn ConeSubstitutor>) -> ResultsWriter {
        ResultsWriter { substitutor: Rc::from(substitutor), writes: Vec::new() }
    }

    pub fn with_substitutor(substitutor: Rc<dyn ConeSubstitutor>) -> ResultsWriter {
        ResultsWriter { substitutor, writes: Vec::new() }
    }

    pub fn into_writes(self) -> Vec<CompletionWrite> {
        self.writes
    }

    /// `finallySubstituteOrSelf` (lambda signatures, callable reference types): the final
    /// substitution with integer literal types approximated.
    fn finally_substitute(&self, host: &dyn ResolutionHost, t: TypeId) -> TypeId {
        let s = self.substitutor.substitute_or_self(host.session().ctx, t);
        ktrs_sema::typesystem::integer_literals::approximate_integer_literal_type(s, None)
    }

    /// `substituteType` (result types of calls and accesses): the final substitution,
    /// approximated with `IntermediateApproximationToSupertypeAfterCompletionInK2`, which keeps
    /// captured types (`a.get(0)` of `a: Array<*>` is `CapturedType(*)`), without `@Exact`.
    fn substitute_result_type(&self, host: &dyn ResolutionHost, t: TypeId) -> TypeId {
        let s = self.finally_substitute(host, t);
        let s = host.session().approximator.approximate_to_super_type(s, TypeApproximatorConfiguration::IntermediateApproximationToSupertypeAfterCompletionInK2).unwrap_or(s);
        remove_exact_attribute(s)
    }

    /// The final result type of the top-level call (`resultType` after the writer).
    pub fn final_type_of_call(&self, host: &dyn ResolutionHost, candidate: &CandidateRef, initial_type: TypeId) -> TypeId {
        self.substitute_call_result_type(host, candidate, initial_type)
    }

    /// `resolvedType.substituteType(candidate, prepareCustomReturnTypeSubstitutorForFunctionCall() ?: finalSubstitutor)`.
    fn substitute_call_result_type(&self, host: &dyn ResolutionHost, candidate: &CandidateRef, t: TypeId) -> TypeId {
        let Some(overrides) = custom_return_type_overrides(host, &*self.substitutor, candidate) else {
            return self.substitute_result_type(host, t);
        };
        // The call's type before completion (`candidate.substitutor` applied, its variables not
        // fixed yet): the overrides replace the variables themselves.
        let ctx = host.session().ctx;
        let CandidateSymbol::Callable(s) = candidate.symbol() else { unreachable!("overrides are made for constructors only") };
        let initial = candidate.substitutor().substitute_or_self(ctx, host.return_type(s));
        // `ChainedSubstitutor(overrides, finalSubstitutor)`: the overriding values are final types.
        self.substitute_result_type(host, overrides.substitute_or_self(ctx, initial))
    }

    /// Writes a completed call and its argument tree.
    pub fn write_call(&mut self, host: &dyn ResolutionHost, candidate: &CandidateRef) {
        let ctx = host.session().ctx;
        let initial = super::initial_type_of_candidate(host, candidate);
        let result_type = self.substitute_call_result_type(host, candidate, initial);
        // `hasAdditionalResolutionErrors`: an empty intersection inferred at completion turns the
        // reference into an error reference even when it is only a warning.
        let has_additional_resolution_errors = candidate.system_initialized() && candidate.errors().iter().any(|e| e.is_inferred_empty_intersection());
        let callee = if candidate.is_successful() && !has_additional_resolution_errors {
            CalleeWrite::Resolved(candidate.symbol())
        } else {
            CalleeWrite::Error { symbol: candidate.symbol(), diagnostic: create_cone_diagnostic_for_candidate_with_error(candidate.lowest_applicability(), candidate) }
        };
        let type_arguments = self.compute_type_arguments(host, candidate);
        // `integerOperatorApproximator` on the receivers of calls to non-wrapped declarations.
        let is_wrapped = candidate.symbol().callable().is_some_and(super::super::integer_operators::is_wrapped_integer_operator);
        if !is_wrapped {
            let receivers = [
                (candidate.dispatch_receiver(), candidate.symbol().callable().and_then(|s| crate::member_scopes::dispatch_receiver_type(host.session().scope_session.env, s))),
                (candidate.chosen_extension_receiver(), if candidate.is_successful() { candidate.symbol().callable().and_then(super::super::symbol_utils::receiver_type) } else { None }),
            ];
            for (r, expected) in receivers {
                if let Some(AtomExpr::Expr(e)) = r.as_ref().map(|r| &r.expr) {
                    let t = host.resolved_type(*e);
                    if matches!(t.kind(), TypeKind::IntegerLiteral { .. }) {
                        let approximated = ctx.get_approximated_integer_literal_type(ctx.type_constructor(t), expected);
                        self.writes.push(CompletionWrite::ExpressionType { expr: *e, ty: approximated });
                    }
                }
            }
        }
        let mut argument_mapping = Vec::new();
        let mut argument_expected_types = Vec::new();
        let mut nested: Vec<AtomRef> = Vec::new();
        if candidate.argument_mapping_initialized() {
            let sig = candidate.signature();
            for (a, p) in candidate.argument_mapping().iter() {
                if let Some(e) = unwrapped_expr(a) {
                    argument_mapping.push((e, *p));
                    if let Some(sig) = sig {
                        let param = p.get(sig);
                        let t = match (param.vararg_element, a.wrapper.is_some()) {
                            (Some(el), false) => el,
                            _ => param.ty,
                        };
                        // Candidates that failed before their fresh variables were created (argument
                        // mapping errors) have no substitutor.
                        let t = if candidate.substitutor_initialized() { candidate.substitutor().substitute_or_self(ctx, t) } else { t };
                        let substituted = self.substitutor.substitute_or_self(ctx, t);
                        argument_expected_types.push((e, substituted));
                    }
                }
            }
            nested.extend(candidate.arguments().iter().cloned());
        }
        self.writes.push(CompletionWrite::Call(ResolvedCallWrite {
            expr: candidate.call_info.call_site.expr(),
            candidate: candidate.clone(),
            callee,
            result_type,
            type_arguments,
            dispatch_receiver: candidate.dispatch_receiver().as_ref().map(receiver_of),
            extension_receiver: candidate.chosen_extension_receiver().as_ref().map(receiver_of),
            context_arguments: candidate.context_arguments().unwrap_or_default().iter().map(receiver_of).collect(),
            argument_mapping,
            argument_expected_types: argument_expected_types.clone(),
            sam_conversions: candidate.sam_conversion_infos_of_arguments.borrow().clone(),
            function_conversions: candidate.arguments_with_function_kind_conversion.borrow().clone(),
        }));
        for a in &nested {
            let expected = unwrapped_expr(a).and_then(|e| argument_expected_types.iter().find(|(x, _)| *x == e).map(|(_, t)| *t));
            self.write_atom(host, a, expected);
        }
        // `runPCLARelatedTasksForCandidate`
        let pcla_calls = candidate.postponed_pcla_calls.borrow().clone();
        for a in &pcla_calls {
            self.write_atom(host, a, None);
        }
        for l in candidate.lambdas_analyzed_with_pcla.borrow().iter() {
            self.writes.push(CompletionWrite::SubstituteAfterPcla { lambda: *l, substitutor: FinalSubstitutor(self.substitutor.clone()) });
        }
    }

    /// `computeTypeArguments`: the fixed types of the candidate's fresh variables.
    fn compute_type_arguments(&self, host: &dyn ResolutionHost, candidate: &CandidateRef) -> Vec<TypeId> {
        let ctx = host.session().ctx;
        let explicit = candidate.type_argument_mapping.borrow().clone();
        candidate
            .fresh_variables()
            .iter()
            .enumerate()
            .map(|(i, v)| {
                // A written argument whose type is an error keeps it (`computeTypeArguments`:
                // `if (typeRef.coneType.fullyExpandedType() is ConeErrorType) typeRef`).
                if let TypeArgumentMapping::Mapped(args) = &explicit {
                    if let Some(super::super::call_info::TypeArgument::Type { ty, .. }) = args.get(i) {
                        if ctx.fully_expanded_type(*ty).is_error() {
                            return *ty;
                        }
                    }
                }
                let t = TypeId::of(TypeKind::TypeVariable { var: *v, nullable: false });
                let s = self.substitutor.substitute_or_self(ctx, t);
                remove_exact_attribute(host.session().approximator.approximate_to_super_type(s, TypeApproximatorConfiguration::TypeArgumentApproximationAfterCompletionInK2).unwrap_or(s))
            })
            .collect()
    }

    fn write_atom(&mut self, host: &dyn ResolutionHost, a: &AtomRef, expected: Option<TypeId>) {
        match &a.kind {
            AtomKind::WithCandidate { candidate } => self.write_call(host, candidate),
            AtomKind::WithSingleChild { sub_atom } => {
                if let Some(s) = sub_atom {
                    self.write_atom(host, s, expected);
                }
            }
            AtomKind::WithPostponedChild { sub_atom, .. } => {
                if let Some(s) = sub_atom.borrow().clone() {
                    self.write_atom(host, &s, expected);
                }
            }
            AtomKind::Postponed(p) => self.write_postponed(host, p),
            AtomKind::SimpleLeaf => {
                if let AtomExpr::Expr(e) = &a.expr {
                    let t = host.resolved_type(*e);
                    if let TypeKind::IntegerLiteral { .. } = t.kind() {
                        let ctx = host.session().ctx;
                        let approximated = ctx.get_approximated_integer_literal_type(ctx.type_constructor(t), expected);
                        self.writes.push(CompletionWrite::ExpressionType { expr: *e, ty: approximated });
                    }
                }
            }
        }
    }

    fn write_postponed(&mut self, host: &dyn ResolutionHost, p: &Rc<PostponedAtom>) {
        let ctx = host.session().ctx;
        if let Some(l) = p.as_lambda() {
            let sub = |t: TypeId| self.finally_substitute(host, t);
            let receiver_type = if l.coerce_first_parameter_to_extension_receiver { None } else { l.receiver_type.map(sub) };
            let mut parameter_types: Vec<TypeId> = l.parameter_types.iter().map(|t| sub(*t)).collect();
            if l.coerce_first_parameter_to_extension_receiver {
                if let Some(r) = l.receiver_type {
                    parameter_types.insert(0, sub(r));
                }
            }
            let context_parameter_types: Vec<TypeId> = l.context_parameter_types.iter().map(|t| sub(*t)).collect();
            // `expectedReturnType` of transformAnonymousFunction, then `computeReturnType` for a lambda
            // with a bare `return@label`: the lambda's resolved `returnTypeRef` when its body was
            // analyzed with an expected return type, else Unit (`ImplicitUnit.Return`). So
            // `analyze { if (c) return@analyze; x?.let { } }` is a `() -> Unit` lambda although the
            // call's `R` is `Unit?`, and the bare return is not a RETURN_TYPE_MISMATCH.
            let has_bare_return = l.anonymous_function.is_lambda
                && l.return_statements.borrow().iter().any(|a| matches!(&a.expr, AtomExpr::Expr(e) if host.is_implicit_unit_of_bare_return(*e)));
            let return_type = match l.anonymous_function.return_type.or(l.analyzed_return_type_ref.get()) {
                Some(t) if has_bare_return => sub(t),
                None if has_bare_return => tu::standard_types().unit,
                _ => {
                    let expected = sub(l.return_type());
                    // `computeReturnType(isPassedAsFunctionArgument = true)` of a lambda: the common
                    // supertype of its return expressions when it is Unit (`{ count += 1 }` where an
                    // Int is expected is a `() -> Unit`), else the expected return type.
                    let is_unit_or_flexible_unit = |t: TypeId| tu::is_unit(ctx.fully_expanded_type(t).lower_bound_if_flexible());
                    if l.anonymous_function.is_lambda && l.anonymous_function.return_type.is_none() && !is_unit_or_flexible_unit(expected) {
                        let types: Vec<TypeId> = l
                            .return_statements
                            .borrow()
                            .iter()
                            .filter_map(|a| match &a.expr {
                                AtomExpr::Expr(e) => Some(sub(host.resolved_type(*e))),
                                _ => None,
                            })
                            .collect();
                        let common = if types.is_empty() { tu::standard_types().unit } else { ktrs_sema::typesystem::common_supertype::common_super_type(ctx, &types) };
                        if tu::is_unit(ctx.fully_expanded_type(common)) { common } else { expected }
                    } else {
                        expected
                    }
                }
            };
            let kind = if l.anonymous_function.is_suspend {
                ktrs_sema::standard::FunctionTypeKind::SuspendFunction
            } else {
                l.expected_function_type_kind.map(|k| k.non_reflect_kind()).unwrap_or(ktrs_sema::standard::FunctionTypeKind::Function)
            };
            let declared_parameters: Vec<TypeId> = if l.coerce_first_parameter_to_extension_receiver { parameter_types[1..].to_vec() } else { parameter_types.clone() };
            let function_type = super::super::stages::function_types::create_function_type(
                kind,
                &declared_parameters,
                if l.coerce_first_parameter_to_extension_receiver { parameter_types.first().copied() } else { receiver_type },
                return_type,
                &context_parameter_types,
                false,
            );
            self.writes.push(CompletionWrite::Lambda(LambdaWrite {
                expr: l.anonymous_function.expr,
                receiver_type,
                context_parameter_types,
                parameter_types,
                return_type,
                function_type,
            }));
            let returns = l.return_statements.borrow().clone();
            for r in &returns {
                self.write_atom(host, r, Some(return_type));
            }
        } else if let Some(l) = p.as_lambda_with_tv() {
            if let Some(sub) = l.sub_atom.borrow().clone() {
                self.write_postponed(host, &sub);
            }
        } else if let Some(r) = p.as_callable_reference() {
            let reference = r.resulting_reference.borrow().clone();
            let resolved_type = match r.resulting_type_for_callable_reference.get() {
                Some(t) => self.finally_substitute(host, t),
                None => ctx.create_error_type("Unresolved callable reference", None),
            };
            let call = match &reference {
                Some(NamedReference::WithCandidate(c)) => {
                    let before = self.writes.len();
                    self.write_call(host, c);
                    match self.writes.remove(before) {
                        CompletionWrite::Call(w) => Some(w),
                        _ => None,
                    }
                }
                _ => None,
            };
            self.writes.push(CompletionWrite::CallableReference(CallableReferenceWrite { expr: p.expr, reference, resolved_type, call }));
        }
    }
}

/// `prepareCustomReturnTypeSubstitutorForFunctionCall`: a call of a Java constructor or SAM
/// constructor with explicit type arguments gets `J<T>` for `J<T>()`, not the `J<T!>` its
/// flexible explicit-argument constraints (`getTypePreservingFlexibilityWrtTypeVariable`) infer.
/// Returns the overriding part of the chained substitutor, `None` where `finalSubstitutor` is used.
fn custom_return_type_overrides(host: &dyn ResolutionHost, base: &dyn ConeSubstitutor, candidate: &CandidateRef) -> Option<Box<dyn ConeSubstitutor>> {
    let TypeArgumentMapping::Mapped(arguments) = candidate.type_argument_mapping.borrow().clone() else { return None };
    let CandidateSymbol::Callable(symbol) = candidate.symbol() else { return None };
    if !is_java_constructor(symbol) && !is_synthetic_sam_constructor(symbol) {
        return None;
    }
    let ctx = host.session().ctx;
    let mut overriding = Vec::new();
    for (index, v) in candidate.fresh_variables().iter().enumerate() {
        let Some(base_argument) = base.substitute_or_null(ctx, TypeId::of(TypeKind::TypeVariable { var: *v, nullable: false })) else { continue };
        if !matches!(base_argument.kind(), TypeKind::Flexible { .. }) {
            continue;
        }
        let Some(super::super::call_info::TypeArgument::Type { ty: explicit, .. }) = arguments.get(index) else { continue };
        overriding.push((ktrs_sema::typesystem::context::TypeConstructor::TypeVariable(*v), ctx.with_nullability_of(base_argument, *explicit)));
    }
    if overriding.is_empty() {
        return None;
    }
    Some(ktrs_sema::typesystem::substitution::ConeTypeSubstitutorByTypeConstructor::create(overriding, false))
}

/// `isJavaConstructor`: the unwrapped constructor has the `Enhancement` origin.
fn is_java_constructor(s: ktrs_sema::symbols::CallableSymbol) -> bool {
    let s = crate::member_scopes::unwrap_substitution_overrides(s);
    s.kind() == ktrs_sema::symbols::CallableKind::Constructor && crate::java::enhancement::signature::enhanced_member_info(s).is_some()
}

/// `isSyntheticSamConstructor`.
fn is_synthetic_sam_constructor(s: ktrs_sema::symbols::CallableSymbol) -> bool {
    matches!(s.data().origin, ktrs_sema::symbols::Origin::Synthetic { kind: ktrs_sema::symbols::SyntheticKind::SamConstructor, .. })
}

fn unwrapped_expr(a: &AtomRef) -> Option<ExprRef> {
    a.expr.expr()
}

/// `removeExactAttribute()`.
fn remove_exact_attribute(t: TypeId) -> TypeId {
    let a = tu::attributes(t);
    if a.flags & attr_flags::EXACT == 0 {
        return t;
    }
    let mut attrs = a.into_owned();
    attrs.flags &= !attr_flags::EXACT;
    t.with_attrs(attrs)
}

/// Star projections of a type's arguments (unused helper kept for rendering).
pub fn star_projected(t: TypeId) -> TypeId {
    tu::with_arguments(t, &t.type_arguments().iter().map(|_| Projection::Star).collect::<Vec<_>>())
}
