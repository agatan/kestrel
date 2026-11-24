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
use ktrs_sema::types::{Projection, TypeId, TypeKind};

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

    /// `ConeUnresolvedNameError`.
    pub fn is_unresolved_name(&self) -> bool {
        matches!(self, ConeCallDiagnostic::UnresolvedName { .. })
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
    /// The symbol and types among the parameters: diagnostics are equal when their parameters
    /// are (`noneApplicable` groups them), and two symbols or types can render alike.
    pub identity: (Option<CandidateSymbol>, Vec<TypeId>),
}

impl CallFirDiagnostic {
    fn of(mut self, symbol: CandidateSymbol) -> Self {
        self.identity.0 = Some(symbol);
        self
    }

    fn of_types(mut self, types: Vec<TypeId>) -> Self {
        self.identity.1 = types;
        self
    }
}

fn d(factory: &'static str, source: Source, args: Vec<String>) -> CallFirDiagnostic {
    CallFirDiagnostic { factory, args, positioning: Positioning::Default, source: Some(source), severity: Severity::Error, identity: (None, Vec::new()) }
}

use crate::checkers::renderers::{render_type, render_types};

/// `FirDiagnosticRenderers.SYMBOL` of a candidate.
pub(crate) fn render_symbol(host: &dyn ResolutionHost, s: CandidateSymbol) -> String {
    let session = host.session();
    let sym = match s {
        CandidateSymbol::Callable(c) => crate::checkers::context::Sym::Callable(c),
        CandidateSymbol::Class(c) => crate::checkers::context::Sym::Class(c),
        CandidateSymbol::TypeParameter(p) => crate::checkers::context::Sym::TypeParameter(p),
        // Error candidates are `FirErrorFunction` / `FirErrorProperty` symbols.
        CandidateSymbol::ErrorFunction | CandidateSymbol::ErrorProperty => return "???".into(),
    };
    crate::checkers::symbol_renderer::symbol(session.resolver, session.session, sym)
}

/// `FirDiagnosticRenderers.SYMBOL` of a context parameter.
fn context_parameter_symbol(host: &dyn ResolutionHost, p: &ktrs_sema::symbols::ValueParam) -> String {
    let session = host.session();
    crate::checkers::symbol_renderer::value_parameter(session.resolver, session.session, p)
}

/// `FirDiagnosticRenderers.SYMBOLS_ON_NEXT_LINES`.
fn render_symbols_on_next_lines(host: &dyn ResolutionHost, symbols: impl Iterator<Item = CandidateSymbol>) -> String {
    symbols.map(|s| format!("\n{}", render_symbol(host, s))).collect()
}

/// `AbstractConeResolutionAtom.containsErrorTypeForSuppressingAmbiguityError`.
/// The expression of a named or spread argument is its `FirWrappedArgumentExpression`, never one
/// of the excluded kinds: the type of the wrapped expression counts.
fn contains_error_type_for_suppressing_ambiguity_error(host: &dyn ResolutionHost, a: &super::atoms::AtomRef) -> bool {
    if let (AtomExpr::Expr(e), None) = (&a.expr, &a.wrapper) {
        // An analyzed lambda is no `ExprKind::AnonymousFunction` for call resolution any more.
        if matches!(host.expr_kind(*e), ExprKind::CollectionLiteral { .. } | ExprKind::CallableReference { .. } | ExprKind::AnonymousFunction(_))
            || host.anonymous_function_value_parameters(*e).is_some()
        {
            return false;
        }
    }
    ktrs_sema::typesystem::type_utils::has_error(a.resolved_type(host))
}

/// `unexpectedTrailingLambdaOnNewLineOrNull`: the argument is a lambda written as a trailing
/// lambda on a new line.
fn is_trailing_lambda_on_new_line(host: &dyn ResolutionHost, a: &super::atoms::ConeResolutionAtom) -> bool {
    matches!(&a.expr, AtomExpr::Expr(e) if host.is_trailing_lambda_on_new_line(*e))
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
                vec![d("OVERLOAD_RESOLUTION_AMBIGUITY", source, vec![render_symbols_on_next_lines(host, candidates.iter().map(|(c, _)| c.symbol()))])]
            } else if *applicability == CandidateApplicability::UnsafeCall {
                // The unsafe call of the first candidate with a nullable receiver; candidates that
                // only differ from applicable ones by the nullability of an argument are listed.
                let nullable_receiver = candidates.iter().find_map(|(c, _)| {
                    c.diagnostics().iter().find_map(|x| match x {
                        ResolutionDiagnostic::InapplicableUnsafeReceiver { actual_type } => Some((c.clone(), *actual_type)),
                        _ => None,
                    })
                });
                match nullable_receiver {
                    Some((c, actual_type)) => vec![inapplicable_nullable_receiver(&c, actual_type, source, call_or_assignment_source.unwrap_or(source))],
                    None => none_applicable(host, candidates, source),
                }
            } else {
                let _ = name;
                none_applicable(host, candidates, source)
            }
        }
        ConeCallDiagnostic::FunctionCallExpected { name, has_value_parameters, original } => {
            // `FUNCTION_PARAMETERS`: `...` when the function has value parameters.
            let parameters = if *has_value_parameters { "..." } else { "" };
            let mut v = vec![d("FUNCTION_CALL_EXPECTED", source, vec![name.as_str().to_string(), parameters.to_string()])];
            if let Some(o) = original {
                v.extend(to_fir_diagnostics(host, o, source, call_or_assignment_source));
            }
            v
        }
        ConeCallDiagnostic::NoConstructor => vec![d("NO_CONSTRUCTOR", call_or_assignment_source.unwrap_or(source), vec![])],
        other => map_other(host, other, source).into_iter().collect(),
    }
}

/// `noneApplicable`: `NONE_APPLICABLE` with every candidate and its nested diagnostics
/// (`CANDIDATES_WITH_DIAGNOSTIC_MESSAGES`) except those shared by all candidates, followed by the
/// shared diagnostics themselves, once each in order of first appearance.
fn none_applicable(host: &dyn ResolutionHost, candidates: &[(CandidateRef, Option<Box<ConeCallDiagnostic>>)], source: Source) -> Vec<CallFirDiagnostic> {
    let with_diagnostics: Vec<(CandidateSymbol, Vec<CallFirDiagnostic>)> = candidates
        .iter()
        .map(|(c, diagnostic)| {
            let nested = match diagnostic.as_deref() {
                // `forNoneApplicable`: a type parameter used as an expression.
                Some(ConeCallDiagnostic::TypeParameterInQualifiedAccess { candidate }) => vec![d("TYPE_PARAMETER_IS_NOT_AN_EXPRESSION", source, vec![render_symbol(host, candidate.symbol())]).of(candidate.symbol())],
                Some(nested) => to_fir_diagnostics(host, nested, source, None),
                None => Vec::new(),
            };
            (c.symbol(), nested)
        })
        .collect();
    let same = |a: &CallFirDiagnostic, b: &CallFirDiagnostic| a.factory == b.factory && a.source == b.source && a.args == b.args && a.positioning == b.positioning && a.identity == b.identity;
    // `groupBy { diagnostic }.filter { it.value.size == candidates.size }`: a diagnostic occurs
    // in the candidates' lists as often as there are candidates.
    let mut groups: Vec<(&CallFirDiagnostic, usize)> = Vec::new();
    for x in with_diagnostics.iter().flat_map(|(_, ds)| ds) {
        match groups.iter_mut().find(|(y, _)| same(x, y)) {
            Some((_, n)) => *n += 1,
            None => groups.push((x, 1)),
        }
    }
    let shared_diagnostics: Vec<&CallFirDiagnostic> = groups.into_iter().filter(|(_, n)| *n == with_diagnostics.len()).map(|(x, _)| x).collect();
    let shared = |x: &CallFirDiagnostic| shared_diagnostics.iter().any(|y| same(x, y));
    let mut message = String::new();
    for (symbol, nested) in &with_diagnostics {
        message.push_str(&render_symbol(host, *symbol));
        let own: Vec<&CallFirDiagnostic> = nested.iter().filter(|x| !shared(x)).collect();
        if !own.is_empty() {
            message.push_str(":\n");
            for x in own {
                message.push_str("  ");
                message.push_str(&crate::checkers::messages::render_or_raw(x.factory, &x.args));
                message.push('\n');
            }
        }
        message.push('\n');
    }
    let mut out = vec![d("NONE_APPLICABLE", source, vec![message.trim().to_string()])];
    out.extend(shared_diagnostics.into_iter().cloned());
    out
}

/// `UNRESOLVED_REFERENCE(name, operator, receiverType)` arguments: `FOR_OPTIONAL_OPERATOR` and
/// `FOR_OPTIONAL_RECEIVER` (a class-like receiver without errors).
pub fn unresolved_reference_args(name: &str, operator_token: Option<&str>, receiver_type: Option<TypeId>) -> Vec<String> {
    let operator = operator_token.filter(|t| !t.trim().is_empty()).map(|t| format!(" for operator '{t}'")).unwrap_or_default();
    // `unwrapToSimpleTypeUsingLowerBound() as? ConeClassLikeType`.
    let receiver = receiver_type
        .map(|t| t.lower_bound_if_flexible())
        .filter(|t| matches!(t.kind(), ktrs_sema::types::TypeKind::Class { .. }) && !ktrs_sema::typesystem::type_utils::has_error(*t))
        .map(|t| format!(" on receiver of type '{}'", render_type(t)))
        .unwrap_or_default();
    vec![name.to_string(), operator, receiver]
}

/// `toInvisibleReferenceDiagnostic`: `INVISIBLE_REFERENCE(symbol, visibility, containing class)`.
pub fn invisible_reference_args(r: &crate::session::Resolver, session: ktrs_sema::symbols::SessionId, s: crate::checkers::context::Sym) -> Vec<String> {
    use crate::checkers::context::Sym;
    let (visibility, containing) = match s {
        Sym::Callable(c) => (crate::checkers::symbol_renderer::callable_status(r, c).visibility, c.data().id.class),
        Sym::Class(c) => (r.class_status(c).visibility, c.class_id().outer()),
        Sym::TypeParameter(_) => panic!("INVISIBLE_REFERENCE of a type parameter"),
    };
    vec![
        crate::checkers::symbol_renderer::symbol(r, session, s),
        crate::checkers::renderers::visibility(visibility).to_string(),
        crate::checkers::symbol_renderer::name_of_declaration_or_file(containing),
    ]
}

fn map_other(host: &dyn ResolutionHost, diagnostic: &ConeCallDiagnostic, source: Source) -> Option<CallFirDiagnostic> {
    let session = host.session();
    Some(match diagnostic {
        ConeCallDiagnostic::UnresolvedName { name, operator_token, receiver_type } => d("UNRESOLVED_REFERENCE", source, unresolved_reference_args(name.as_str(), *operator_token, *receiver_type)),
        // Hidden callables look like unresolved references.
        ConeCallDiagnostic::HiddenCandidate { candidate } => {
            let name = candidate.symbol().callable().map(|c| c.name().as_str().to_string()).unwrap_or_else(|| "<no name provided>".into());
            d("UNRESOLVED_REFERENCE", source, unresolved_reference_args(&name, None, None))
        }
        ConeCallDiagnostic::Visibility { candidate } => {
            let sym = match candidate.symbol() {
                CandidateSymbol::Callable(c) => super::visibility::invisible_symbol(host, c, candidate),
                CandidateSymbol::Class(c) => crate::checkers::context::Sym::Class(c),
                other => panic!("invisible candidate {other:?}"),
            };
            d("INVISIBLE_REFERENCE", source, invisible_reference_args(session.resolver, session.session, sym)).of(candidate.symbol())
        }
        ConeCallDiagnostic::InapplicableWrongReceiver { candidates } => d("UNRESOLVED_REFERENCE_WRONG_RECEIVER", source, vec![render_symbol(host, candidates[0].symbol())]).of(candidates[0].symbol()),
        ConeCallDiagnostic::NoCompanionObject { candidate } => d("NO_COMPANION_OBJECT", source, vec![render_symbol(host, candidate.symbol())]).of(candidate.symbol()),
        ConeCallDiagnostic::FunctionExpected { expression, ty } => d("FUNCTION_EXPECTED", source, vec![expression.clone(), render_type(*ty)]),
        ConeCallDiagnostic::ResolutionToClassifier { class, .. } => {
            let st = session.resolver.class_status(*class);
            let factory = match class.data().like {
                ktrs_sema::symbols::ClassLikeKind::Class(ktrs_sema::hir::ClassKind::Interface) => "INTERFACE_AS_FUNCTION",
                ktrs_sema::symbols::ClassLikeKind::Class(ktrs_sema::hir::ClassKind::Class) if st.has(ktrs_sema::symbols::status_flags::INNER) => "INNER_CLASS_CONSTRUCTOR_NO_RECEIVER",
                ktrs_sema::symbols::ClassLikeKind::Class(ktrs_sema::hir::ClassKind::Class) if st.has(ktrs_sema::symbols::status_flags::EXPECT) => "EXPECT_CLASS_AS_FUNCTION",
                _ => "RESOLUTION_TO_CLASSIFIER",
            };
            d(factory, source, vec![render_symbol(host, CandidateSymbol::Class(*class))]).of(CandidateSymbol::Class(*class))
        }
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
    let generic = d("INAPPLICABLE_CANDIDATE", source, vec![render_symbol(host, candidate.symbol())]).of(candidate.symbol());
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
            ResolutionDiagnostic::NamedArgumentNotAllowed { argument, forbidden_target, .. } => Some(d("NAMED_ARGUMENTS_NOT_ALLOWED", atom_source(host, argument, source), vec![forbidden_target.description().to_string()])),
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
                let source = atom_source(host, argument, source);
                match member_projected_out(host, candidate, expected) {
                    Some(projected_out) if anonymous_function_if_return_expression.is_none() => Some(d("MEMBER_PROJECTED_OUT", source, projected_out)),
                    _ if anonymous_function_if_return_expression.is_none() => {
                        let parameters = match &argument.expr {
                            AtomExpr::Expr(e) => expected_parameter_type_mismatches(host, *e, expected, actual),
                            _ => Vec::new(),
                        };
                        if parameters.is_empty() {
                            Some(argument_type_mismatch(source, expected, actual, *is_mismatch_due_to_nullability, false))
                        } else {
                            for p in parameters {
                                if !diagnostics.iter().any(|x| x.factory == p.factory && x.source == p.source && x.args == p.args) {
                                    diagnostics.push(p);
                                }
                            }
                            None
                        }
                    }
                    _ => Some(argument_type_mismatch(source, expected, actual, *is_mismatch_due_to_nullability, true)),
                }
            }
            ResolutionDiagnostic::UnitReturnTypeLambdaContradictsExpectedType { lambda, lambda_type, whole_lambda_expected_type } => {
                let [a, e] = render_types([substitute(*lambda_type), substitute(*whole_lambda_expected_type)]);
                Some(d("ARGUMENT_TYPE_MISMATCH", host.expr_source(*lambda), vec![a, e, "false".into()]))
            }
            ResolutionDiagnostic::ErrorTypeInArguments | ResolutionDiagnostic::UnsuccessfulCallableReferenceArgument => None,
            ResolutionDiagnostic::NoReceiverAllowed => Some(d("NO_RECEIVER_ALLOWED", qs, vec![])),
            ResolutionDiagnostic::NoContextArgument { parameter } => {
                let name = candidate.signature().map(|s| context_parameter_symbol(host, parameter.get(s))).unwrap_or_default();
                Some(d("NO_CONTEXT_ARGUMENT", qs, vec![name]))
            }
            ResolutionDiagnostic::UnsupportedContextualDeclarationCall => Some(d("UNSUPPORTED_CONTEXTUAL_DECLARATION_CALL", source, vec![])),
            ResolutionDiagnostic::AmbiguousContextArgument { parameter } => {
                let name = candidate.signature().map(|s| context_parameter_symbol(host, parameter.get(s))).unwrap_or_default();
                Some(d("AMBIGUOUS_CONTEXT_ARGUMENT", qs, vec![name]))
            }
            ResolutionDiagnostic::TypeVariableAsExplicitReceiver { explicit_receiver, type_parameter } => Some(d("BUILDER_INFERENCE_STUB_RECEIVER", host.expr_source(*explicit_receiver), vec![type_parameter.name().as_str().to_string(), type_parameter_owner_name(*type_parameter)])),
            ResolutionDiagnostic::NullForNotNullType { argument, expected_type } => Some(d("NULL_FOR_NONNULL_TYPE", atom_source(host, argument, source), vec![render_type(substitute(*expected_type))])),
            // `argument.source.getChild(KtTokens.MUL, depth = 1)`: the `*` of the value argument.
            ResolutionDiagnostic::NonVarargSpread { argument } => Some(CallFirDiagnostic {
                positioning: Positioning::Strategy(crate::checkers::positioning::Strategy::SpreadOperator),
                ..d("NON_VARARG_SPREAD", atom_source(host, argument, source), vec![])
            }),
            ResolutionDiagnostic::ArgumentPassedTwice { argument } => Some(d("ARGUMENT_PASSED_TWICE", atom_source(host, argument, source), vec![])),
            ResolutionDiagnostic::TooManyArguments { argument, .. } | ResolutionDiagnostic::ManyLambdaExpressionArguments { argument } if is_trailing_lambda_on_new_line(host, argument) => {
                Some(d("UNEXPECTED_TRAILING_LAMBDA_ON_A_NEW_LINE", atom_source(host, argument, source), vec![]))
            }
            ResolutionDiagnostic::TooManyArguments { argument, function } => Some(d("TOO_MANY_ARGUMENTS", atom_source(host, argument, source), vec![render_symbol(host, CandidateSymbol::Callable(*function))]).of(CandidateSymbol::Callable(*function))),
            ResolutionDiagnostic::NoValueForParameter { parameter, function } => {
                let p = parameter.get(super::symbol_utils::signature(*function));
                let name = p.ty.attrs().parameter_name.unwrap_or(p.name);
                Some(d("NO_VALUE_FOR_PARAMETER", qs, vec![name.as_str().to_string()]))
            }
            ResolutionDiagnostic::NameNotFound { argument, function } => {
                let argument_name = argument.wrapper.as_ref().and_then(|w| w.name);
                // The name of a context parameter while explicit context arguments are off.
                let feature = ktrs_sema::typesystem::LanguageFeature::ExplicitContextArguments;
                if !host.session().supports(feature)
                    && argument_name.is_some_and(|n| super::symbol_utils::signature(*function).context_parameters.iter().any(|p| p.name == n))
                {
                    let message = crate::checkers::declaration::operator_modifier::unsupported_feature_message(feature);
                    Some(d("UNSUPPORTED_FEATURE", atom_source(host, argument, source), vec![message]))
                } else {
                    let name = argument_name.map(|n| n.as_str().to_string()).unwrap_or_default();
                    Some(d("NAMED_PARAMETER_NOT_FOUND", atom_source(host, argument, source), vec![name]))
                }
            }
            ResolutionDiagnostic::NameForAmbiguousParameter { argument } => Some(d("NAME_FOR_AMBIGUOUS_PARAMETER", atom_source(host, argument, source), vec![])),
            ResolutionDiagnostic::InapplicableUnsafeReceiver { actual_type } => Some(inapplicable_nullable_receiver(candidate, *actual_type, source, qs)),
            ResolutionDiagnostic::ManyLambdaExpressionArguments { argument } => Some(d("MANY_LAMBDA_EXPRESSION_ARGUMENTS", atom_source(host, argument, source), vec![])),
            ResolutionDiagnostic::InfixCallOfNonInfixFunction { function } => Some(d("INFIX_MODIFIER_REQUIRED", source, vec![render_symbol(host, CandidateSymbol::Callable(*function))]).of(CandidateSymbol::Callable(*function))),
            ResolutionDiagnostic::OperatorCallOfNonOperatorFunction { function } => Some(d("OPERATOR_MODIFIER_REQUIRED", source, vec![crate::checkers::symbol_renderer::symbol_with_containing_declaration(host.session().resolver, host.session().session, crate::checkers::context::Sym::Callable(*function))]).of(CandidateSymbol::Callable(*function))),
            ResolutionDiagnostic::OperatorCallOfConstructor { constructor } => Some(d("OPERATOR_CALL_ON_CONSTRUCTOR", source, vec![constructor.name().as_str().to_string()])),
            ResolutionDiagnostic::UnstableSmartCast { argument, target_type, is_cast_to_not_null, is_implicit_invoke_receiver } => {
                // `SMARTCAST_IMPOSSIBLE(targetType, argument, argument.smartcastStability.description, isCastToNotNull)`.
                let (name, stability) = match host.expr_kind(*argument) {
                    ExprKind::SmartCast { callee_name, stability, .. } => (callee_name.unwrap_or("???"), stability),
                    other => panic!("unstable smart cast argument is not a smart cast: {other:?}"),
                };
                let factory = if *is_implicit_invoke_receiver { "SMARTCAST_IMPOSSIBLE_ON_IMPLICIT_INVOKE_RECEIVER" } else { "SMARTCAST_IMPOSSIBLE" };
                // `argument.source`: the receiver of an implicit invoke call is the callee reference
                // of the call (`f` of `f()`, `b` of `a.b()`), whose expression here carries the
                // source of the whole call.
                let positioning = if *is_implicit_invoke_receiver { Positioning::ReferencedNameByQualified } else { Positioning::Default };
                Some(CallFirDiagnostic {
                    positioning,
                    ..d(
                        factory,
                        host.expr_source(*argument),
                        vec![crate::checkers::renderers::TypeRenderer::new(&[*target_type]).render(*target_type), name.to_string(), crate::checkers::expression::type_mismatch::stability_description(stability).to_string(), is_cast_to_not_null.to_string()],
                    )
                })
            }
            ResolutionDiagnostic::DslScopeViolation { callee } => Some(d("DSL_SCOPE_VIOLATION", source, vec![render_symbol(host, *callee)]).of(*callee)),
            ResolutionDiagnostic::ReceiverShadowedByContextParameter { callee, is_dispatch_of_member_extension, compatible_context_parameters } => {
                // The renderer of the second argument: how to name the receiver or the context
                // parameters explicitly (an unnamed one as `contextOf<Type>()`).
                let mut names: Vec<String> = Vec::new();
                for p in compatible_context_parameters {
                    // An unnamed context parameter (`_`, or the one a lambda gets) has a special name upstream.
                    let name = if p.name().is_special() || p.name().as_str() == "_" {
                        let t = p.data().return_type.get().copied();
                        format!("contextOf<{}>()", t.map(|t| crate::checkers::renderers::TypeRenderer::new(&[t]).render(t)).unwrap_or_default())
                    } else {
                        p.name().as_str().to_string()
                    };
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                let hint = if *is_dispatch_of_member_extension {
                    let options: Vec<String> = names.iter().map(|n| format!("'with({n}) {{ ... }}'")).collect();
                    format!("Disambiguate the receiver by wrapping the call in 'with(this) {{ ... }}' or {}.", options.join(" / "))
                } else {
                    let options: Vec<String> = names.iter().map(|n| format!("'{n}'")).collect();
                    format!("Make the receiver explicit using 'this' or {}.", options.join(" / "))
                };
                let rendered = match callee {
                    CandidateSymbol::Callable(c) => crate::checkers::symbol_renderer::symbol_with_containing_declaration(host.session().resolver, host.session().session, crate::checkers::context::Sym::Callable(*c)),
                    other => render_symbol(host, *other),
                };
                Some(d("RECEIVER_SHADOWED_BY_CONTEXT_PARAMETER", source, vec![rendered, hint, String::new()]).of(*callee))
            }
            ResolutionDiagnostic::InferenceError(e) => {
                diagnostics.extend(map_constraint_system_error(host, e, candidate.call_info.call_site.expr(), source, qualified_access_source, &substitute));
                continue;
            }
            ResolutionDiagnostic::InferredEmptyIntersection { incompatible_types, causing_types, type_variable, kind, is_error, .. } => {
                Some(inferred_into_empty_intersection(source, *type_variable, incompatible_types, causing_types, *kind, *is_error))
            }
            ResolutionDiagnostic::AdaptedCallableReferenceIsUsedWithReflection => {
                // `qualifiedAccessSource`: the whole callable reference (`::f`, `a::f`).
                Some(d("ADAPTED_CALLABLE_REFERENCE_AGAINST_REFLECTION_TYPE", host.expr_source(candidate.call_info.call_site.expr()), vec![]))
            }
            ResolutionDiagnostic::WrongNumberOfTypeArguments { desired_count, symbol } => {
                Some(d("WRONG_NUMBER_OF_TYPE_ARGUMENTS", qs, vec![desired_count.to_string(), render_symbol(host, *symbol)]).of(*symbol))
            }
            ResolutionDiagnostic::MissingInnerClassConstructorReceiver { .. } => Some(d("INNER_CLASS_CONSTRUCTOR_NO_RECEIVER", qs, vec![render_symbol(host, candidate.symbol())]).of(candidate.symbol())),
            ResolutionDiagnostic::InaccessibleOuterClassReceiver { class } => Some(d("INACCESSIBLE_OUTER_CLASS_RECEIVER", qs, vec![render_symbol(host, CandidateSymbol::Class(*class))]).of(CandidateSymbol::Class(*class))),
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
    // `ConeConstraintSystemHasContradiction.mapSystemHasContradictionError` of a candidate made
    // unsuccessful by its completion (or with `hasAdditionalResolutionErrors`): only the
    // `@OnlyInputTypes` check and empty intersections are mapped here (the other errors of
    // completion are reported by their own paths or not ported).
    if candidate.lowest_applicability().is_success() && candidate.system_initialized() {
        let errors = candidate.system_ref().errors().to_vec();
        for e in errors.iter().filter(|e| matches!(***e, ConstraintSystemError::OnlyInputTypesDiagnostic { .. })) {
            diagnostics.extend(map_constraint_system_error(host, e, candidate.call_info.call_site.expr(), source, qualified_access_source, &substitute));
        }
        // An argument the completion found incompatible (a lambda whose parameters do not fit the
        // function type a type variable was fixed to): ARGUMENT_TYPE_MISMATCH on the argument.
        // Likewise a receiver (`ConeReceiverConstraintPosition`): the receiver of a call inside
        // a PCLA lambda that contradicts what the builder's variable already is, reported on the
        // receiver expression with the builder call.
        // A lambda's return expression likewise (`ConeLambdaArgumentConstraintPosition`), but only
        // a lambda that was never analyzed (its type keeps an uninferred return or parameter type)
        // against a type that is not a SAM type: `run { { } }` where a String is expected,
        // RETURN_TYPE_MISMATCH (KT-78942). Other contradictions at this position are not reported:
        // ktrs does not analyze a lambda returned from a lambda against a SAM type the outer type
        // variable is fixed to (`add(x?.let { { s: String -> } })` with a Java SAM parameter), and
        // records a contradiction kotlinc does not have.
        let sam = crate::java::sam::SamResolver { ss: host.session().scope_session };
        let unanalyzed_lambda_result = |lower: TypeId, upper: TypeId| {
            let lower = substitute(lower);
            ktrs_sema::typesystem::type_utils::has_error(lower) && host.session().ctx.is_some_function_type(lower) && sam.sam_info_for_possible_sam_type(substitute(upper)).is_none()
        };
        for e in errors.iter().filter(|e| match &***e {
            ConstraintSystemError::NewConstraintError { position, lower_type, upper_type } => match position.from() {
                ConstraintPosition::RegularArgument { .. } | ConstraintPosition::Receiver { .. } => true,
                ConstraintPosition::LambdaArgument { .. } => unanalyzed_lambda_result(*lower_type, *upper_type),
                _ => false,
            },
            _ => false,
        }) {
            for p in map_constraint_system_error(host, e, candidate.call_info.call_site.expr(), source, qualified_access_source, &substitute) {
                if !diagnostics.iter().any(|x| x.factory == p.factory && x.source == p.source && x.args == p.args) {
                    diagnostics.push(p);
                }
            }
        }
        // `candidate.errors`: those of the system and of a delegate inference session.
        for e in candidate.errors().iter().filter(|e| e.is_inferred_empty_intersection()) {
            for p in map_constraint_system_error(host, e, candidate.call_info.call_site.expr(), source, qualified_access_source, &substitute) {
                if !diagnostics.iter().any(|x| x.factory == p.factory && x.source == p.source && x.args == p.args) {
                    diagnostics.push(p);
                }
            }
        }
        // The `ifEmpty` part of `mapSystemHasContradictionError`: when no error of the candidate
        // maps to a diagnostic of its own (`mapConstraintSystemError`: argument, lambda,
        // receiver and expected type positions do), the first constraint error is a
        // TYPE_MISMATCH on the call, unless an error type or an uninferred type parameter is
        // reported elsewhere. E.g. the constraint of a `@NoInfer` argument that the fixed
        // variable violates (`Incorporate ... from Fix variable T`).
        let all_errors = candidate.errors();
        let has_own_diagnostic = |e: &ConstraintSystemError| match e {
            ConstraintSystemError::NewConstraintError { position, .. } => {
                matches!(position.from(), ConstraintPosition::RegularArgument { .. } | ConstraintPosition::LambdaArgument { .. } | ConstraintPosition::Receiver { .. } | ConstraintPosition::ExpectedType)
            }
            // `NotEnoughInformationForTypeParameter` is reported by other paths here (upstream:
            // on the error type, for type-parameter-based variables and lambdas with error types).
            ConstraintSystemError::ConstrainingTypeIsError { .. } | ConstraintSystemError::NotEnoughInformationForTypeParameter { .. } => true,
            ConstraintSystemError::OnlyInputTypesDiagnostic { .. } | ConstraintSystemError::InferredEmptyIntersection { .. } => true,
            _ => false,
        };
        // Not for a call inside a PCLA lambda (`usedOuterCs`): its system is the outer call's,
        // whose errors belong to other calls (as for ARGUMENT_TYPE_MISMATCH above). Without this
        // `add(4)` of inference/nothingType/returnAsLastStatementInLambda.kt gets a TYPE_MISMATCH
        // where kotlinc reports ARGUMENT_TYPE_MISMATCH on the argument.
        if diagnostics.is_empty() && !candidate.used_outer_cs() && !all_errors.iter().any(|e| has_own_diagnostic(e)) {
            let is_fix_variable = |e: &ConstraintSystemError| matches!(e, ConstraintSystemError::NewConstraintError { position, .. } if matches!(position.from(), ConstraintPosition::FixVariable { .. }));
            let more_precise_exists = all_errors.iter().any(|e| matches!(**e, ConstraintSystemError::NewConstraintError { .. }) && !is_fix_variable(e));
            // `firstNotNullOfOrNull`: a non-constraint error first would be NEW_INFERENCE_ERROR
            // ("probably dead" upstream), which is not reported here.
            for e in all_errors.iter() {
                let ConstraintSystemError::NewConstraintError { lower_type, upper_type, .. } = &**e else { break };
                if is_fix_variable(e) && more_precise_exists {
                    continue;
                }
                let [expected, actual] = render_types([substitute(*upper_type), substitute(*lower_type)]);
                diagnostics.push(d("TYPE_MISMATCH", qs, vec![expected, actual, false.to_string()]));
                break;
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
    // A call written with a binary operator or as an augmented assignment (`source.elementType`
    // is OPERATION_REFERENCE or BINARY_EXPRESSION) with its single argument, of an operator or
    // infix function. Unary operators and `++` have no argument; array accesses, `for` loops,
    // destructuring and delegates have the fake sources of other elements.
    let function = candidate.symbol().callable().filter(|c| c.kind() == ktrs_sema::symbols::CallableKind::Function);
    let is_operator_or_infix = function.is_some_and(|f| {
        super::symbol_utils::has_flag(f, ktrs_sema::symbols::status_flags::OPERATOR) || super::symbol_utils::has_flag(f, ktrs_sema::symbols::status_flags::INFIX)
    });
    let written_as_binary_operation = !is_source_of_desugared_convention(source);
    let binary = candidate.call_info.explicit_receiver.is_some() && candidate.call_info.arguments.len() == 1 && written_as_binary_operation && is_operator_or_infix;
    match candidate.call_info.call_site {
        CallSite::FunctionCall { origin: CallOrigin::Infix, .. } if binary => d("UNSAFE_INFIX_CALL", source, vec![render_type(actual_type), String::new(), candidate.call_info.name.as_str().to_string(), String::new()]),
        CallSite::FunctionCall { origin: CallOrigin::Operator, .. } if binary => d("UNSAFE_OPERATOR_CALL", source, vec![render_type(actual_type), String::new(), candidate.call_info.name.as_str().to_string(), String::new()]),
        CallSite::CallableReference { .. } => d("UNSAFE_CALLABLE_REFERENCE", qualified_access_source, vec![render_type(actual_type)]),
        // `source.kind == ArrayAccessNameReference`: on the array access itself.
        _ if source.kind == ktrs_sema::hir::SrcKind::Desugared(ktrs_sema::hir::Desugaring::ArrayAccessNameReference) => d("UNSAFE_CALL", source, vec![render_type(actual_type)]),
        _ => d("UNSAFE_CALL", qualified_access_source, vec![render_type(actual_type)]),
    }
}

/// Whether `source` is the fake source of a desugared convention call that is not written with a
/// binary operator: its element is not an OPERATION_REFERENCE or BINARY_EXPRESSION.
fn is_source_of_desugared_convention(source: Source) -> bool {
    use ktrs_sema::hir::Desugaring as D;
    matches!(
        source.kind,
        ktrs_sema::hir::SrcKind::Desugared(
            D::ArrayAccessNameReference
                | D::ArrayIndexExpressionReference
                | D::DesugaredForLoop
                | D::DesugaredComponentFunctionCall
                | D::DesugaredIncrementOrDecrement { .. }
                | D::DelegatedPropertyGetter
                | D::DelegatedPropertySetter
                | D::DelegatedPropertySetterValueParameter
                | D::DelegatedPropertyDelegateExpression
        )
    )
}

/// The MEMBER_PROJECTED_OUT case of `argumentTypeMismatch` (arguments: receiver type, projection
/// kind, callable): the expected type is a type captured from an `out` / star projection of the
/// candidate's receiver (`A<out T>.foo(x: T)`).
fn member_projected_out(host: &dyn ResolutionHost, candidate: &CandidateRef, expected: TypeId) -> Option<Vec<String>> {
    let TypeKind::Captured { constructor, .. } = *expected.kind() else { return None };
    let kind = match constructor.data().projection {
        Projection::Out(_) => "out",
        Projection::Star => "star",
        _ => return None,
    };
    let receiver = candidate.chosen_extension_receiver().or_else(|| candidate.dispatch_receiver())?;
    let receiver_type = match &receiver.expr {
        AtomExpr::Expr(e) => host.resolved_type(*e),
        AtomExpr::Implicit { ty, .. } => *ty,
        AtomExpr::Stub { ty, .. } => (*ty)?,
    };
    let symbol = match candidate.symbol() {
        CandidateSymbol::Callable(c) => CandidateSymbol::Callable(crate::member_scopes::original_or_self(c)),
        other => other,
    };
    Some(vec![render_type(receiver_type), kind.to_string(), render_symbol(host, symbol)])
}

/// The EXPECTED_PARAMETER_TYPE_MISMATCH refinement of `argumentTypeMismatch` for a lambda
/// argument whose function type has as many type arguments as the expected one: the declared
/// parameter types that are not subtypes of the expected type argument at the same index.
fn expected_parameter_type_mismatches(host: &dyn ResolutionHost, lambda: super::ExprRef, expected: TypeId, actual: TypeId) -> Vec<CallFirDiagnostic> {
    let ctx = host.session().ctx;
    let (e, a) = (expected.lower_bound_if_flexible(), actual.lower_bound_if_flexible());
    if !ctx.is_some_function_type(e) || !ctx.is_some_function_type(a) || e.type_arguments().len() != a.type_arguments().len() {
        return Vec::new();
    }
    let Some(parameters) = host.anonymous_function_value_parameters(lambda) else { return Vec::new() };
    parameters
        .into_iter()
        .enumerate()
        .filter_map(|(i, (declared, source))| {
            // An implicit parameter type is the expected one.
            let declared = declared?;
            let expected_argument = e.type_arguments().get(i)?.type_or_none()?;
            if ktrs_sema::typesystem::checker::AbstractTypeChecker::is_subtype_of_ctx(ctx, declared, expected_argument, true) {
                return None;
            }
            let [a, e] = render_types([declared, expected_argument]);
            Some(d("EXPECTED_PARAMETER_TYPE_MISMATCH", source, vec![a, e]))
        })
        .collect()
}

/// `argumentTypeMismatch` (EXPECTED_PARAMETER_TYPE_MISMATCH: `expected_parameter_type_mismatches`):
/// RETURN_TYPE_MISMATCH for a lambda's return expression.
fn argument_type_mismatch(source: Source, expected: TypeId, actual: TypeId, is_mismatch_due_to_nullability: bool, is_return_expression: bool) -> CallFirDiagnostic {
    // One adaptive `RENDER_TYPE` context over both types.
    if is_return_expression {
        let [e, a] = render_types([expected, actual]);
        d("RETURN_TYPE_MISMATCH", source, vec![e, a, String::new(), is_mismatch_due_to_nullability.to_string()]).of_types(vec![expected, actual])
    } else {
        let [a, e] = render_types([actual, expected]);
        d("ARGUMENT_TYPE_MISMATCH", source, vec![a, e, is_mismatch_due_to_nullability.to_string()]).of_types(vec![actual, expected])
    }
}

/// `ConstraintSystemError.mapConstraintSystemError` (subset).
fn map_constraint_system_error(
    host: &dyn ResolutionHost,
    e: &ConstraintSystemError,
    call_site: super::ExprRef,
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
                    return vec![d("TYPE_MISMATCH", qualified_access_source.unwrap_or(source), {
                        let [expected, inferred] = render_types([substitute(*upper_type), substitute(inferred)]);
                        vec![expected, inferred, due_to_nullability.to_string()]
                    })];
                }
                _ => return Vec::new(),
            };
            let Some(argument) = argument else { return Vec::new() };
            if let ConstraintPosition::RegularArgument { argument: element } = position.from() {
                if let Some(e) = super::atoms::expr_of_element(*element) {
                    let parameters = expected_parameter_type_mismatches(host, e, substitute(*upper_type), substitute(*lower_type));
                    if !parameters.is_empty() {
                        return parameters;
                    }
                }
            }
            let due_to_nullability = super::stages::argument_checking::is_type_mismatch_due_to_nullability(host, *lower_type, *upper_type);
            vec![argument_type_mismatch(report_on.unwrap_or(argument), substitute(*upper_type), substitute(*lower_type), due_to_nullability, is_return_expression)]
        }
        ConstraintSystemError::OnlyInputTypesDiagnostic { type_variable } => {
            let Some(parameter) = type_variable.data().original_type_parameter else { return Vec::new() };
            vec![d("TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR", source, vec![parameter.name().as_str().to_string()])]
        }
        ConstraintSystemError::NotEnoughInformationForTypeParameter { type_variable, .. } => {
            vec![d("CANNOT_INFER_PARAMETER_TYPE", source, vec![type_variable.data().debug_name.as_str().to_string()])]
        }
        ConstraintSystemError::InferredEmptyIntersection { incompatible_types, causing_types, type_variable, kind, is_error } => {
            // `sourceOfCallToSymbolWith(typeVariable)` (type-parameter-based variables only).
            let narrowed = type_variable.data().original_type_parameter.and_then(|p| host.callee_source_of_call_with(call_site, p));
            vec![inferred_into_empty_intersection(narrowed.unwrap_or(source), *type_variable, incompatible_types, causing_types, *kind, *is_error)]
        }
        _ => Vec::new(),
    }
}

/// `inferredIntoEmptyIntersection`: `(typeVariable, incompatibleTypes, kind.description,
/// causingTypesText)`.
fn inferred_into_empty_intersection(
    source: Source,
    type_variable: ktrs_sema::types::TypeVarId,
    incompatible: &[TypeId],
    causing: &[TypeId],
    kind: ktrs_sema::typesystem::empty_intersection::EmptyIntersectionTypeKind,
    is_error: bool,
) -> CallFirDiagnostic {
    let factory = if !kind.is_definitely_empty() {
        "INFERRED_TYPE_VARIABLE_INTO_POSSIBLE_EMPTY_INTERSECTION"
    } else if is_error {
        "INFERRED_TYPE_VARIABLE_INTO_EMPTY_INTERSECTION_ERROR"
    } else {
        "INFERRED_TYPE_VARIABLE_INTO_EMPTY_INTERSECTION_WARNING"
    };
    let data = type_variable.data();
    let name = data.original_type_parameter.map(|p| p.name()).unwrap_or(data.debug_name);
    // `RENDER_COLLECTION_OF_TYPES`: one adaptive context over the collection.
    let renderer = crate::checkers::renderers::TypeRenderer::new(incompatible);
    let incompatible_text = incompatible.iter().map(|t| renderer.render(*t)).collect::<Vec<_>>().join(", ");
    // `causingTypes.joinToString()` (`ConeKotlinType.toString`, the debug rendering).
    let causing_text = if incompatible == causing { String::new() } else { format!(": {}", causing.iter().map(|t| ktrs_sema::render::render_type(*t)).collect::<Vec<_>>().join(", ")) };
    d(factory, source, vec![name.as_str().to_string(), incompatible_text, kind.description().to_string(), causing_text])
}

/// `containingDeclarationSymbol.memberDeclarationNameOrNull` of a type parameter.
fn type_parameter_owner_name(p: ktrs_sema::types::TypeParamId) -> String {
    use ktrs_sema::symbols::TypeParamOwner;
    match p.data().owner.get() {
        Some(TypeParamOwner::Class(c) | TypeParamOwner::TypeAlias(c)) => c.class_id().short_name().as_str().to_string(),
        Some(TypeParamOwner::Callable(c)) => c.name().as_str().to_string(),
        Some(TypeParamOwner::None) | None => panic!("type parameter {} without a member declaration", p.name().as_str()),
    }
}
