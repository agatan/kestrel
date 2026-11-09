//! Call resolution diagnostics: the call-related `ConeDiagnostic`s of compiler/fir/semantics.api/
//! src/org/jetbrains/kotlin/fir/resolve/diagnostics/ConeDiagnostics.kt, `createConeDiagnosticForCandidateWithError`
//! of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/candidate/errorCandidateUtils.kt,
//! and their conversion to `FirErrors` of compiler/fir/checkers/checkers.common/src/org/jetbrains/
//! kotlin/fir/analysis/diagnostics/coneDiagnosticToFirDiagnostic.kt (call part) from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! Rendering of diagnostic arguments follows `FirDiagnosticRenderers` only approximately
//! (fully qualified types, symbol names); conformance tests compare factory names and ranges.

use ktrs_sema::hir::{CallOrigin, Source};
use ktrs_sema::name::Name;
use ktrs_sema::types::TypeId;

use crate::diagnostics::{Positioning, Severity};
use crate::inference::model::position::{CandidateApplicability, ConstraintPosition, ConstraintSystemError};

use super::atoms::AtomExpr;
use super::call_info::CallSite;
use super::candidate::{CandidateRef, CandidateSymbol, ResolutionDiagnostic};
use super::{ExprKind, ResolutionHost};

/// The call-related `ConeDiagnostic`s.
#[derive(Clone, Debug)]
pub enum ConeCallDiagnostic {
    /// `ConeUnresolvedNameError` (`UNRESOLVED_REFERENCE`).
    UnresolvedName { name: Name, operator_token: Option<&'static str>, receiver_type: Option<TypeId> },
    /// `ConeHiddenCandidateError`.
    HiddenCandidate { candidate: CandidateRef },
    /// `ConeVisibilityError` (`INVISIBLE_REFERENCE`).
    Visibility { candidate: CandidateRef },
    /// `ConeInapplicableWrongReceiver`.
    InapplicableWrongReceiver { candidates: Vec<CandidateRef> },
    /// `ConeNoCompanionObject`.
    NoCompanionObject { candidate: CandidateRef },
    /// `ConeTypeParameterInQualifiedAccess`: a type parameter used as an expression (reported by
    /// checkers as `TYPE_PARAMETER_IS_NOT_AN_EXPRESSION` / `TYPE_PARAMETER_ON_LHS_OF_DOT`).
    TypeParameterInQualifiedAccess { candidate: CandidateRef },
    /// `ConeInapplicableCandidateError`.
    InapplicableCandidate { applicability: CandidateApplicability, candidate: CandidateRef },
    /// `ConeAmbiguityError` (candidates with their individual errors).
    Ambiguity { name: Name, applicability: CandidateApplicability, candidates: Vec<(CandidateRef, Option<Box<ConeCallDiagnostic>>)> },
    /// `ConeFunctionCallExpectedError`.
    FunctionCallExpected { name: Name, has_value_parameters: bool, original: Option<Box<ConeCallDiagnostic>> },
    /// `ConeFunctionExpectedError`.
    FunctionExpected { expression: String, ty: TypeId },
    /// `ConeResolutionToClassifierError`.
    ResolutionToClassifier { candidate: CandidateRef, class: ktrs_sema::symbols::ClassSymbol },
    /// `ConeNoConstructorError`.
    NoConstructor,
    /// `ConeUnsupported`.
    Unsupported { message: String },
    /// `ConeIllegalAnnotationError`.
    IllegalAnnotation { name: Name },
    /// `ConeSimpleDiagnostic("Erroneous delegated constructor call", UnresolvedSupertype)`.
    ErroneousDelegatedConstructorCall,
}

impl ConeCallDiagnostic {
    /// `ConeUnresolvedError` (unresolved names and hidden candidates get an error candidate).
    pub fn is_unresolved_or_hidden(&self) -> bool {
        matches!(self, ConeCallDiagnostic::UnresolvedName { .. } | ConeCallDiagnostic::HiddenCandidate { .. })
    }
}

/// `createConeDiagnosticForCandidateWithError(applicability, candidate)`.
pub fn create_cone_diagnostic_for_candidate_with_error(applicability: CandidateApplicability, candidate: &CandidateRef) -> ConeCallDiagnostic {
    match applicability {
        CandidateApplicability::Hidden => ConeCallDiagnostic::HiddenCandidate { candidate: candidate.clone() },
        CandidateApplicability::K2VisibilityError => ConeCallDiagnostic::Visibility { candidate: candidate.clone() },
        CandidateApplicability::InapplicableWrongReceiver => ConeCallDiagnostic::InapplicableWrongReceiver { candidates: vec![candidate.clone()] },
        CandidateApplicability::K2NoCompanionObject => ConeCallDiagnostic::NoCompanionObject { candidate: candidate.clone() },
        CandidateApplicability::K2Unsupported => {
            let message = candidate
                .diagnostics()
                .iter()
                .find_map(|d| match d {
                    ResolutionDiagnostic::Unsupported { message } => Some(message.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            ConeCallDiagnostic::Unsupported { message }
        }
        _ if candidate.diagnostics().iter().any(|d| matches!(d, ResolutionDiagnostic::TypeParameterAsExpression)) => {
            ConeCallDiagnostic::TypeParameterInQualifiedAccess { candidate: candidate.clone() }
        }
        a => ConeCallDiagnostic::InapplicableCandidate { applicability: a, candidate: candidate.clone() },
    }
}

/// A FIR diagnostic produced from a call diagnostic (shape of `body::cone::CallDiagnostic`).
#[derive(Clone, Debug)]
pub struct CallFirDiagnostic {
    pub factory: &'static str,
    pub args: Vec<String>,
    pub positioning: Positioning,
    pub source: Option<Source>,
    pub severity: Severity,
}

fn d(factory: &'static str, source: Source, args: Vec<String>) -> CallFirDiagnostic {
    CallFirDiagnostic { factory, args, positioning: Positioning::Default, source: Some(source), severity: Severity::Error }
}

fn render_type(t: TypeId) -> String {
    ktrs_sema::render::render_type(t)
}

fn render_symbol(s: CandidateSymbol) -> String {
    match s {
        CandidateSymbol::Callable(c) => {
            let id = c.data().id;
            match id.class {
                Some(cl) => format!("{}.{}", cl.as_string().replace('/', "."), id.name.as_str()),
                None if id.package.is_root() => id.name.as_str().to_string(),
                None => format!("{}.{}", id.package.as_string(), id.name.as_str()),
            }
        }
        CandidateSymbol::Class(c) => c.class_id().as_string().replace('/', "."),
        CandidateSymbol::TypeParameter(p) => p.name().as_str().to_string(),
        CandidateSymbol::ErrorFunction | CandidateSymbol::ErrorProperty => "<error>".into(),
    }
}

/// `AbstractConeResolutionAtom.containsErrorTypeForSuppressingAmbiguityError`.
fn contains_error_type_for_suppressing_ambiguity_error(host: &dyn ResolutionHost, a: &super::atoms::AtomRef) -> bool {
    if let AtomExpr::Expr(e) = &a.expr {
        if matches!(host.expr_kind(*e), ExprKind::CollectionLiteral { .. } | ExprKind::CallableReference { .. } | ExprKind::AnonymousFunction(_)) {
            return false;
        }
    }
    ktrs_sema::typesystem::type_utils::has_error(a.resolved_type(host))
}

fn atom_source(host: &dyn ResolutionHost, a: &super::atoms::ConeResolutionAtom, fallback: Source) -> Source {
    let s = a.source(host);
    if s.node.is_none() {
        fallback
    } else {
        s
    }
}

/// `ConeDiagnostic.toFirDiagnostics(session, source, callOrAssignmentSource)` for call diagnostics.
pub fn to_fir_diagnostics(host: &dyn ResolutionHost, diagnostic: &ConeCallDiagnostic, source: Source, call_or_assignment_source: Option<Source>) -> Vec<CallFirDiagnostic> {
    match diagnostic {
        ConeCallDiagnostic::InapplicableCandidate { candidate, .. } => map_inapplicable_candidate_error(host, candidate, source, call_or_assignment_source),
        ConeCallDiagnostic::Ambiguity { name, applicability, candidates } => {
            // Don't report ambiguity when some non-lambda, non-callable-reference,
            // non-collection-literal argument has an error type.
            let suppressed = candidates.iter().all(|(c, _)| {
                if !c.argument_mapping_initialized() {
                    return false;
                }
                let error_atom = |a: &super::atoms::AtomRef| contains_error_type_for_suppressing_ambiguity_error(host, a);
                c.argument_mapping().iter().any(|(a, _)| error_atom(a))
                    || c.context_arguments().is_some_and(|args| args.iter().any(error_atom))
                    || c.chosen_extension_receiver().is_some_and(|a| error_atom(&a))
            });
            if suppressed {
                vec![]
            } else if applicability.is_success() {
                vec![d("OVERLOAD_RESOLUTION_AMBIGUITY", source, vec![candidates.iter().map(|(c, _)| render_symbol(c.symbol())).collect::<Vec<_>>().join(", ")])]
            } else if *applicability == CandidateApplicability::UnsafeCall {
                let first = &candidates[0].0;
                map_inapplicable_candidate_error(host, first, source, call_or_assignment_source)
            } else {
                let _ = name;
                vec![d("NONE_APPLICABLE", source, vec![candidates.iter().map(|(c, _)| render_symbol(c.symbol())).collect::<Vec<_>>().join(", ")])]
            }
        }
        ConeCallDiagnostic::FunctionCallExpected { name, has_value_parameters, original } => {
            let mut v = vec![d("FUNCTION_CALL_EXPECTED", source, vec![name.as_str().to_string(), has_value_parameters.to_string()])];
            if let Some(o) = original {
                v.extend(to_fir_diagnostics(host, o, source, call_or_assignment_source));
            }
            v
        }
        ConeCallDiagnostic::NoConstructor => vec![d("NO_CONSTRUCTOR", call_or_assignment_source.unwrap_or(source), vec![])],
        other => map_other(host, other, source).into_iter().collect(),
    }
}

fn map_other(_host: &dyn ResolutionHost, diagnostic: &ConeCallDiagnostic, source: Source) -> Option<CallFirDiagnostic> {
    Some(match diagnostic {
        ConeCallDiagnostic::UnresolvedName { name, operator_token, .. } => match operator_token {
            Some(t) => d("UNRESOLVED_REFERENCE", source, vec![name.as_str().to_string(), t.to_string()]),
            None => d("UNRESOLVED_REFERENCE", source, vec![name.as_str().to_string()]),
        },
        ConeCallDiagnostic::HiddenCandidate { candidate } => d("UNRESOLVED_REFERENCE", source, vec![render_symbol(candidate.symbol())]),
        ConeCallDiagnostic::Visibility { candidate } => d("INVISIBLE_REFERENCE", source, vec![render_symbol(candidate.symbol())]),
        ConeCallDiagnostic::InapplicableWrongReceiver { candidates } => d("UNRESOLVED_REFERENCE_WRONG_RECEIVER", source, candidates.iter().map(|c| render_symbol(c.symbol())).collect()),
        ConeCallDiagnostic::NoCompanionObject { candidate } => d("NO_COMPANION_OBJECT", source, vec![render_symbol(candidate.symbol())]),
        ConeCallDiagnostic::FunctionExpected { expression, ty } => d("FUNCTION_EXPECTED", source, vec![expression.clone(), render_type(*ty)]),
        ConeCallDiagnostic::ResolutionToClassifier { class, .. } => d("RESOLUTION_TO_CLASSIFIER", source, vec![class.class_id().as_string()]),
        ConeCallDiagnostic::Unsupported { message } => d("UNSUPPORTED", source, vec![message.clone()]),
        ConeCallDiagnostic::IllegalAnnotation { name } => d("NOT_AN_ANNOTATION_CLASS", source, vec![name.as_str().to_string()]),
        ConeCallDiagnostic::ErroneousDelegatedConstructorCall => return None,
        // Reported by checkers when not for `NONE_APPLICABLE`.
        ConeCallDiagnostic::TypeParameterInQualifiedAccess { .. } => return None,
        ConeCallDiagnostic::InapplicableCandidate { .. } | ConeCallDiagnostic::Ambiguity { .. } | ConeCallDiagnostic::FunctionCallExpected { .. } | ConeCallDiagnostic::NoConstructor => unreachable!(),
    })
}

/// `ConeInapplicableCandidateError.mapInapplicableCandidateError`.
fn map_inapplicable_candidate_error(host: &dyn ResolutionHost, candidate: &CandidateRef, source: Source, qualified_access_source: Option<Source>) -> Vec<CallFirDiagnostic> {
    let generic = d("INAPPLICABLE_CANDIDATE", source, vec![render_symbol(candidate.symbol())]);
    let mut diagnostics: Vec<CallFirDiagnostic> = Vec::new();
    let qs = qualified_access_source.unwrap_or(source);
    let ctx = host.session().ctx;
    let substitute = |t: TypeId| -> TypeId {
        use ktrs_sema::typesystem::substitution::ConeSubstitutor;
        candidate.system_ref().build_current_substitutor().substitute_or_self(ctx, t)
    };
    for root in candidate.diagnostics().iter().filter(|x| !x.is_success()) {
        let produced = match root {
            ResolutionDiagnostic::VarargArgumentOutsideParentheses { argument, .. } => Some(d("VARARG_OUTSIDE_PARENTHESES", atom_source(host, argument, qs), vec![])),
            ResolutionDiagnostic::NamedArgumentNotAllowed { argument, forbidden_target, .. } => Some(d("NAMED_ARGUMENTS_NOT_ALLOWED", atom_source(host, argument, source), vec![format!("{forbidden_target:?}")])),
            ResolutionDiagnostic::MixingNamedAndPositionArguments { argument } => Some(d("MIXING_NAMED_AND_POSITIONAL_ARGUMENTS", atom_source(host, argument, source), vec![])),
            ResolutionDiagnostic::ArgumentTypeMismatch { expected_type, actual_type, argument, is_mismatch_due_to_nullability, anonymous_function_if_return_expression, system_had_contradiction } => {
                if !candidate.used_outer_cs() && *system_had_contradiction {
                    continue;
                }
                let expected = substitute(*expected_type);
                let actual = match &argument.expr {
                    AtomExpr::Expr(e) if matches!(host.expr_kind(*e), ExprKind::AnonymousFunction(_)) && !host.resolved_type(*e).is_error() => host.resolved_type(*e),
                    _ => substitute(*actual_type),
                };
                Some(argument_type_mismatch(atom_source(host, argument, source), expected, actual, *is_mismatch_due_to_nullability, anonymous_function_if_return_expression.is_some()))
            }
            ResolutionDiagnostic::UnitReturnTypeLambdaContradictsExpectedType { lambda, whole_lambda_expected_type } => {
                Some(d("ARGUMENT_TYPE_MISMATCH", host.expr_source(*lambda), vec![render_type(substitute(host.resolved_type(*lambda))), render_type(substitute(*whole_lambda_expected_type)), "false".into()]))
            }
            ResolutionDiagnostic::ErrorTypeInArguments | ResolutionDiagnostic::UnsuccessfulCallableReferenceArgument => None,
            ResolutionDiagnostic::NoReceiverAllowed => Some(d("NO_RECEIVER_ALLOWED", qs, vec![])),
            ResolutionDiagnostic::NoContextArgument { parameter } => {
                let name = candidate.signature().map(|s| parameter.get(s).name.as_str().to_string()).unwrap_or_default();
                Some(d("NO_CONTEXT_ARGUMENT", qs, vec![name]))
            }
            ResolutionDiagnostic::UnsupportedContextualDeclarationCall => Some(d("UNSUPPORTED_CONTEXTUAL_DECLARATION_CALL", source, vec![])),
            ResolutionDiagnostic::AmbiguousContextArgument { parameter } => {
                let name = candidate.signature().map(|s| parameter.get(s).name.as_str().to_string()).unwrap_or_default();
                Some(d("AMBIGUOUS_CONTEXT_ARGUMENT", qs, vec![name]))
            }
            ResolutionDiagnostic::TypeVariableAsExplicitReceiver { explicit_receiver, type_parameter } => Some(d("BUILDER_INFERENCE_STUB_RECEIVER", host.expr_source(*explicit_receiver), vec![type_parameter.name().as_str().to_string()])),
            ResolutionDiagnostic::NullForNotNullType { argument, expected_type } => Some(d("NULL_FOR_NONNULL_TYPE", atom_source(host, argument, source), vec![render_type(substitute(*expected_type))])),
            ResolutionDiagnostic::NonVarargSpread { argument } => Some(d("NON_VARARG_SPREAD", atom_source(host, argument, source), vec![])),
            ResolutionDiagnostic::ArgumentPassedTwice { argument } => Some(d("ARGUMENT_PASSED_TWICE", atom_source(host, argument, source), vec![])),
            ResolutionDiagnostic::TooManyArguments { argument, function } => Some(d("TOO_MANY_ARGUMENTS", atom_source(host, argument, source), vec![render_symbol(CandidateSymbol::Callable(*function))])),
            ResolutionDiagnostic::NoValueForParameter { parameter, function } => {
                let p = parameter.get(super::symbol_utils::signature(*function));
                let name = p.ty.attrs().parameter_name.unwrap_or(p.name);
                Some(d("NO_VALUE_FOR_PARAMETER", qs, vec![name.as_str().to_string()]))
            }
            ResolutionDiagnostic::NameNotFound { argument, .. } => {
                let name = argument.wrapper.as_ref().and_then(|w| w.name).map(|n| n.as_str().to_string()).unwrap_or_default();
                Some(d("NAMED_PARAMETER_NOT_FOUND", atom_source(host, argument, source), vec![name]))
            }
            ResolutionDiagnostic::NameForAmbiguousParameter { argument } => Some(d("NAME_FOR_AMBIGUOUS_PARAMETER", atom_source(host, argument, source), vec![])),
            ResolutionDiagnostic::InapplicableUnsafeReceiver { actual_type } => Some(inapplicable_nullable_receiver(candidate, *actual_type, source, qs)),
            ResolutionDiagnostic::ManyLambdaExpressionArguments { argument } => Some(d("MANY_LAMBDA_EXPRESSION_ARGUMENTS", atom_source(host, argument, source), vec![])),
            ResolutionDiagnostic::InfixCallOfNonInfixFunction { function } => Some(d("INFIX_MODIFIER_REQUIRED", source, vec![render_symbol(CandidateSymbol::Callable(*function))])),
            ResolutionDiagnostic::OperatorCallOfNonOperatorFunction { function } => Some(d("OPERATOR_MODIFIER_REQUIRED", source, vec![render_symbol(CandidateSymbol::Callable(*function))])),
            ResolutionDiagnostic::OperatorCallOfConstructor { constructor } => Some(d("OPERATOR_CALL_ON_CONSTRUCTOR", source, vec![constructor.name().as_str().to_string()])),
            ResolutionDiagnostic::UnstableSmartCast { argument, target_type, is_cast_to_not_null, is_implicit_invoke_receiver } => {
                // `SMARTCAST_IMPOSSIBLE(targetType, argument, argument.smartcastStability.description, isCastToNotNull)`.
                let (name, stability) = match host.expr_kind(*argument) {
                    ExprKind::SmartCast { callee_name, stability, .. } => (callee_name.unwrap_or("???"), stability),
                    other => panic!("unstable smart cast argument is not a smart cast: {other:?}"),
                };
                let factory = if *is_implicit_invoke_receiver { "SMARTCAST_IMPOSSIBLE_ON_IMPLICIT_INVOKE_RECEIVER" } else { "SMARTCAST_IMPOSSIBLE" };
                Some(d(
                    factory,
                    host.expr_source(*argument),
                    vec![crate::checkers::renderers::TypeRenderer::new(&[*target_type]).render(*target_type), name.to_string(), crate::checkers::expression::type_mismatch::stability_description(stability).to_string(), is_cast_to_not_null.to_string()],
                ))
            }
            ResolutionDiagnostic::DslScopeViolation { callee } => Some(d("DSL_SCOPE_VIOLATION", source, vec![render_symbol(*callee)])),
            ResolutionDiagnostic::InferenceError(e) => {
                diagnostics.extend(map_constraint_system_error(host, e, source, qualified_access_source, &substitute));
                continue;
            }
            ResolutionDiagnostic::InferredEmptyIntersection { incompatible_types, is_error, .. } => {
                let factory = if *is_error { "INFERRED_TYPE_VARIABLE_INTO_EMPTY_INTERSECTION_ERROR" } else { "INFERRED_TYPE_VARIABLE_INTO_EMPTY_INTERSECTION_WARNING" };
                Some(d(factory, source, incompatible_types.iter().map(|t| render_type(*t)).collect()))
            }
            ResolutionDiagnostic::AdaptedCallableReferenceIsUsedWithReflection => Some(d("ADAPTED_CALLABLE_REFERENCE_AGAINST_REFLECTION_TYPE", source, vec![])),
            ResolutionDiagnostic::WrongNumberOfTypeArguments { desired_count, symbol } => {
                Some(d("WRONG_NUMBER_OF_TYPE_ARGUMENTS", qs, vec![desired_count.to_string(), render_symbol(*symbol)]))
            }
            ResolutionDiagnostic::MissingInnerClassConstructorReceiver { .. } => Some(d("INNER_CLASS_CONSTRUCTOR_NO_RECEIVER", qs, vec![render_symbol(candidate.symbol())])),
            ResolutionDiagnostic::InaccessibleOuterClassReceiver { class } => Some(d("INACCESSIBLE_OUTER_CLASS_RECEIVER", qs, vec![class.class_id().as_string()])),
            ResolutionDiagnostic::InaccessibleFromClassHeader => Some(d("INSTANCE_ACCESS_BEFORE_SUPER_CALL", qs, vec!["<this>".into()])),
            // `genericDiagnostic.takeIf { candidate.symbol !is FirSyntheticFunctionSymbol }`
            _ if candidate.symbol().callable().is_some_and(crate::body::synthetic_calls::is_fake_function) => None,
            _ => Some(generic.clone()),
        };
        if let Some(p) = produced {
            if !diagnostics.iter().any(|x| x.factory == p.factory && x.source == p.source && x.args == p.args) {
                diagnostics.push(p);
            }
        }
    }
    if diagnostics.len() > 1 {
        // More specific diagnostics replace the generic one.
        diagnostics.into_iter().filter(|x| !(x.factory == generic.factory && x.source == generic.source && x.args == generic.args)).collect()
    } else {
        diagnostics
    }
}

/// `inapplicableNullableReceiver`: `UNSAFE_CALL` / `UNSAFE_CALLABLE_REFERENCE` / `UNSAFE_INFIX_CALL` / `UNSAFE_OPERATOR_CALL` /
/// `UNSAFE_IMPLICIT_INVOKE_CALL`.
fn inapplicable_nullable_receiver(candidate: &CandidateRef, actual_type: TypeId, source: Source, qualified_access_source: Source) -> CallFirDiagnostic {
    if candidate.call_info.is_implicit_invoke() {
        return d("UNSAFE_IMPLICIT_INVOKE_CALL", source, vec![render_type(actual_type)]);
    }
    match candidate.call_info.call_site {
        CallSite::FunctionCall { origin: CallOrigin::Infix, .. } => d("UNSAFE_INFIX_CALL", source, vec![render_type(actual_type), candidate.call_info.name.as_str().to_string()]),
        CallSite::FunctionCall { origin: CallOrigin::Operator, .. } => d("UNSAFE_OPERATOR_CALL", source, vec![render_type(actual_type), candidate.call_info.name.as_str().to_string()]),
        _ => {
            let factory = if matches!(candidate.call_info.call_site, CallSite::CallableReference { .. }) { "UNSAFE_CALLABLE_REFERENCE" } else { "UNSAFE_CALL" };
            let mut x = d(factory, qualified_access_source, vec![render_type(actual_type)]);
            x.positioning = Positioning::Default;
            x
        }
    }
}

/// `argumentTypeMismatch` (without the MEMBER_PROJECTED_OUT and EXPECTED_PARAMETER_TYPE_MISMATCH
/// refinements): RETURN_TYPE_MISMATCH for a lambda's return expression.
fn argument_type_mismatch(source: Source, expected: TypeId, actual: TypeId, is_mismatch_due_to_nullability: bool, is_return_expression: bool) -> CallFirDiagnostic {
    if is_return_expression {
        d("RETURN_TYPE_MISMATCH", source, vec![render_type(expected), render_type(actual), String::new(), is_mismatch_due_to_nullability.to_string()])
    } else {
        d("ARGUMENT_TYPE_MISMATCH", source, vec![render_type(actual), render_type(expected), is_mismatch_due_to_nullability.to_string()])
    }
}

/// `ConstraintSystemError.mapConstraintSystemError` (subset).
fn map_constraint_system_error(
    host: &dyn ResolutionHost,
    e: &ConstraintSystemError,
    source: Source,
    qualified_access_source: Option<Source>,
    substitute: &dyn Fn(TypeId) -> TypeId,
) -> Vec<CallFirDiagnostic> {
    match e {
        // Argument positions are argument type mismatches; an explicit type argument outside its
        // bounds is UPPER_BOUND_VIOLATED of the qualified access checker, other positions are
        // reported by the contradiction of the completed call.
        ConstraintSystemError::NewConstraintError { lower_type, upper_type, position } => {
            let element_source = |e: super::super::inference::model::position::ElementRef| super::atoms::expr_of_element(e).map(|x| host.expr_source(x));
            let (argument, report_on, is_return_expression) = match position.from() {
                ConstraintPosition::RegularArgument { argument } => (element_source(*argument), None, false),
                ConstraintPosition::LambdaArgument { anonymous_function, return_expression, .. } => (element_source(*anonymous_function), return_expression.and_then(element_source), true),
                ConstraintPosition::Receiver { receiver } => {
                    let s = element_source(*receiver);
                    (s, s.filter(|s| s.kind == ktrs_sema::hir::SrcKind::Real).or(Some(source)), false)
                }
                ConstraintPosition::ExpectedType => {
                    let ctx = host.session().ctx;
                    let inferred = if ktrs_sema::typesystem::type_utils::is_nullable_nothing(*lower_type) { ctx.with_nullability(*upper_type, true) } else { *lower_type };
                    let due_to_nullability = super::stages::argument_checking::is_type_mismatch_due_to_nullability(host, *lower_type, *upper_type);
                    return vec![d("TYPE_MISMATCH", qualified_access_source.unwrap_or(source), vec![render_type(substitute(*upper_type)), render_type(substitute(inferred)), due_to_nullability.to_string()])];
                }
                _ => return Vec::new(),
            };
            let Some(argument) = argument else { return Vec::new() };
            let due_to_nullability = super::stages::argument_checking::is_type_mismatch_due_to_nullability(host, *lower_type, *upper_type);
            vec![argument_type_mismatch(report_on.unwrap_or(argument), substitute(*upper_type), substitute(*lower_type), due_to_nullability, is_return_expression)]
        }
        ConstraintSystemError::NotEnoughInformationForTypeParameter { type_variable, .. } => {
            vec![d("CANNOT_INFER_PARAMETER_TYPE", source, vec![type_variable.data().debug_name.as_str().to_string()])]
        }
        ConstraintSystemError::InferredEmptyIntersection { incompatible_types, is_error, .. } => {
            let factory = if *is_error { "INFERRED_TYPE_VARIABLE_INTO_EMPTY_INTERSECTION_ERROR" } else { "INFERRED_TYPE_VARIABLE_INTO_EMPTY_INTERSECTION_WARNING" };
            vec![d(factory, source, incompatible_types.iter().map(|t| render_type(*t)).collect())]
        }
        _ => Vec::new(),
    }
}
