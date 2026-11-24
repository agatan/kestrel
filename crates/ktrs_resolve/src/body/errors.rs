//! Diagnostics of resolved bodies: the error-node part of compiler/fir/checkers/checkers.common/
//! src/org/jetbrains/kotlin/fir/analysis/collectors/components/
//! ErrorNodeDiagnosticCollectorComponent.kt and the body-resolution `ConeDiagnostic`s of
//! compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/diagnostics/
//! coneDiagnosticToFirDiagnostic.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust.
//!
//! Error references, error resolved qualifiers, `this` references with a diagnostic and error
//! type refs of resolved bodies are reported. Diagnostics of call resolution arrive as
//! [`ConeDiagnostic::Call`] with their factory computed by the calls module.

use ktrs_sema::hir::{ConeDiagnosticId, ExprId, ExprKind, FileId, Reference, Source};
use ktrs_sema::types::{ErrorKind, TypeKind};

use crate::diagnostics::{Diagnostic, Positioning, Severity};

use super::cone::{ConeDiagnostic, DiagnosticKind};
use super::model::walk;
use super::ResolvedBody;

/// `ConeSimpleDiagnostic.getFactory`.
fn simple_factory(kind: DiagnosticKind) -> Option<&'static str> {
    Some(match kind {
        DiagnosticKind::ReturnNotAllowed => "RETURN_NOT_ALLOWED",
        DiagnosticKind::NotAFunctionLabel => "NOT_A_FUNCTION_LABEL",
        DiagnosticKind::UnresolvedLabel => "UNRESOLVED_LABEL",
        DiagnosticKind::AmbiguousLabel => "AMBIGUOUS_LABEL",
        DiagnosticKind::LabelNameClash => "LABEL_NAME_CLASH",
        DiagnosticKind::NoThis => "NO_THIS",
        DiagnosticKind::IllegalConstExpression => "ILLEGAL_CONST_EXPRESSION",
        DiagnosticKind::IllegalUnderscore => "ILLEGAL_UNDERSCORE",
        DiagnosticKind::DeserializationError => "DESERIALIZATION_ERROR",
        DiagnosticKind::InferenceError => "INFERENCE_ERROR",
        DiagnosticKind::RecursionInImplicitTypes => "RECURSION_IN_IMPLICIT_TYPES",
        DiagnosticKind::Java => "ERROR_FROM_JAVA_RESOLUTION",
        DiagnosticKind::SuperNotAllowed => "SUPER_IS_NOT_AN_EXPRESSION",
        DiagnosticKind::ExpressionExpected => "EXPRESSION_EXPECTED",
        DiagnosticKind::JumpOutsideLoop => "BREAK_OR_CONTINUE_OUTSIDE_A_LOOP",
        DiagnosticKind::NotLoopLabel => "NOT_A_LOOP_LABEL",
        DiagnosticKind::VariableExpected => "VARIABLE_EXPECTED",
        DiagnosticKind::ValueParameterWithNoTypeAnnotation => "VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE",
        DiagnosticKind::IllegalProjectionUsage => "ILLEGAL_PROJECTION_USAGE",
        DiagnosticKind::MissingStdlibClass => "MISSING_STDLIB_CLASS",
        DiagnosticKind::LoopInSupertype => "CYCLIC_INHERITANCE_HIERARCHY",
        DiagnosticKind::IllegalSelector => "ILLEGAL_SELECTOR",
        DiagnosticKind::NoReceiverAllowed => "NO_RECEIVER_ALLOWED",
        DiagnosticKind::IsEnumEntry => "IS_ENUM_ENTRY",
        DiagnosticKind::EnumEntryAsType => "ENUM_ENTRY_AS_TYPE",
        DiagnosticKind::NotASupertype => "NOT_A_SUPERTYPE",
        DiagnosticKind::SuperNotAvailable => "SUPER_NOT_AVAILABLE",
        DiagnosticKind::UnresolvedSupertype | DiagnosticKind::UnresolvedExpandedType | DiagnosticKind::Other => "OTHER_ERROR",
    })
}

/// `ErrorNodeDiagnosticCollectorComponent.visitErrorExpression` for the diagnostics of raw FIR
/// error expressions (`ConeSyntaxDiagnostic` is reported by the parser). Not reported: kinds
/// whose error expressions ktrs creates elsewhere or whose factory depends on the element type
/// (`ExpressionExpected`), `ConeNotAnnotationContainer` (FirAnnotationExpressionChecker) and
/// ktrs-internal `Other` nodes.
fn error_expression_factory(kind: ktrs_sema::hir::DiagnosticKind) -> Option<&'static str> {
    use ktrs_sema::hir::DiagnosticKind as K;
    Some(match kind {
        K::UnderscoreIsReserved => "UNDERSCORE_IS_RESERVED",
        K::MultipleLabelsAreForbidden => "MULTIPLE_LABELS_ARE_FORBIDDEN",
        K::IntLiteralOutOfRange => "INT_LITERAL_OUT_OF_RANGE",
        K::IntLiteralWithLeadingZeros => "INT_LITERAL_WITH_LEADING_ZEROS",
        K::FloatLiteralOutOfRange => "FLOAT_LITERAL_OUT_OF_RANGE",
        K::WrongLongSuffix => "WRONG_LONG_SUFFIX",
        K::UnsignedNumbersAreNotPresent => "UNSIGNED_LITERAL_WITHOUT_DECLARATIONS_ON_CLASSPATH",
        K::IllegalConstExpression => "ILLEGAL_CONST_EXPRESSION",
        K::IllegalUnderscore => "ILLEGAL_UNDERSCORE",
        K::IncorrectCharacterLiteral => "INCORRECT_CHARACTER_LITERAL",
        K::EmptyCharacterLiteral => "EMPTY_CHARACTER_LITERAL",
        K::TooManyCharactersInCharacterLiteral => "TOO_MANY_CHARACTERS_IN_CHARACTER_LITERAL",
        K::IllegalEscape => "ILLEGAL_ESCAPE",
        K::UnsupportedClassLiteralsWithEmptyLhs => "UNSUPPORTED_CLASS_LITERALS_WITH_EMPTY_LHS",
        // `checkSelectorInvariant`: a selector that is neither a name nor a call.
        K::IllegalSelector => "ILLEGAL_SELECTOR",
        K::NoReceiverAllowed => "NO_RECEIVER_ALLOWED",
        _ => return None,
    })
}

/// The positioning strategy of a factory (`KtDiagnosticFactory.positioningStrategy`) when the
/// diagnostic was created with the default one.
fn with_factory_positioning(mut d: Diagnostic) -> Diagnostic {
    if d.positioning == Positioning::Default {
        if let Some(f) = crate::checkers::factory::find(d.factory) {
            d.positioning = Positioning::Strategy(f.positioning);
        }
    }
    d
}

/// `ConeDiagnostic.toFirDiagnostics(session, source)` for the diagnostics body resolution
/// creates; `None` for diagnostics that are not reported (or reported by checkers).
pub fn cone_to_diagnostic(file: FileId, source: Source, d: &ConeDiagnostic) -> Option<Diagnostic> {
    // `reportFirDiagnostic`: nothing on the implicit `super()` call of a secondary constructor
    // (FirCommonConstructorDelegationIssuesChecker reports EXPLICIT_DELEGATION_CALL_REQUIRED).
    if source.kind == ktrs_sema::hir::SrcKind::Desugared(ktrs_sema::hir::Desugaring::ImplicitConstructor) {
        return None;
    }
    cone_to_diagnostic_default_positioning(file, source, d).map(with_factory_positioning)
}

/// [`cone_to_diagnostic`] and the `extra_diagnostics` of a call's diagnostic: everything
/// `toFirDiagnostics` reports for an error node.
pub fn cone_to_diagnostics(file: FileId, source: Source, d: &ConeDiagnostic, out: &mut Vec<Diagnostic>) {
    out.extend(cone_to_diagnostic(file, source, d));
    if let ConeDiagnostic::Call(c) = d {
        out.extend(c.extra_diagnostics.iter().cloned());
    }
}

fn cone_to_diagnostic_default_positioning(file: FileId, source: Source, d: &ConeDiagnostic) -> Option<Diagnostic> {
    let mk = |factory: &'static str, args: Vec<String>, severity: Severity| Some(Diagnostic { file, source, positioning: Positioning::Default, factory, args, severity });
    match d {
        ConeDiagnostic::Simple { kind, .. } => {
            let f = simple_factory(*kind)?;
            let severity = if *kind == DiagnosticKind::LabelNameClash { Severity::Warning } else { Severity::Error };
            mk(f, Vec::new(), severity)
        }
        ConeDiagnostic::AmbiguousSuper(types) => mk("AMBIGUOUS_SUPER", types.iter().map(|t| ktrs_sema::render::render_type(*t)).collect(), Severity::Error),
        ConeDiagnostic::InstanceAccessBeforeSuperCall { target } => mk("INSTANCE_ACCESS_BEFORE_SUPER_CALL", vec![target.to_string()], Severity::Error),
        ConeDiagnostic::InaccessibleOuterClass(c) => mk("INACCESSIBLE_OUTER_CLASS_RECEIVER", vec![c.class_id().to_string()], Severity::Error),
        ConeDiagnostic::LocalVariableNoTypeOrInitializer(s) => match s.kind() {
            ktrs_sema::symbols::CallableKind::LocalVariable => mk("VARIABLE_WITH_NO_TYPE_NO_INITIALIZER", Vec::new(), Severity::Error),
            _ => None,
        },
        ConeDiagnostic::Call(c) => Some(Diagnostic {
            file,
            source: c.source.unwrap_or(source),
            positioning: c.positioning,
            factory: c.factory,
            args: c.args.clone(),
            severity: c.severity,
        }),
        ConeDiagnostic::NoTypeArgumentsOnRhs { expected, star_projected_class } => mk("NO_TYPE_ARGUMENTS_ON_RHS", vec![expected.to_string(), star_projected_class.to_string()], Severity::Error),
        // `ConeUnsupported` created by ktrs for constructs whose resolution is not ported.
        ConeDiagnostic::Unsupported { .. } => None,
        _ => None,
    }
}

/// The diagnostics of one resolved body (error nodes reachable from its root).
pub fn body_diagnostics(file: FileId, b: &ResolvedBody, out: &mut Vec<Diagnostic>) {
    out.extend(b.diagnostics.iter().cloned());
    let report = |out: &mut Vec<Diagnostic>, source: Source, id: ConeDiagnosticId| cone_to_diagnostics(file, source, b.cone(id), out);
    for (tr, d) in &b.type_ref_errors {
        report(out, b.arena.type_ref(*tr).source, *d);
    }
    let mut visit = |e: ExprId| {
        let expr = b.arena.expr(e);
        let callee = match &expr.kind {
            ExprKind::QualifiedAccess { callee, .. }
            | ExprKind::Call { callee, .. }
            | ExprKind::CallableReference { callee, .. }
            | ExprKind::ComponentCall { callee, .. }
            | ExprKind::DelegatedConstructorCall { callee, .. } => Some(callee),
            ExprKind::AnnotationCall { resolved: Some(r), .. } => Some(&r.callee),
            ExprKind::ResolvedQualifier(q) => {
                if let Some(d) = q.error {
                    report(out, expr.source, d);
                }
                for d in &q.non_fatal_diagnostics {
                    report(out, expr.source, *d);
                }
                None
            }
            _ => b.synthetic_callees.get(&e),
        };
        // If the receiver cannot be resolved, no further problems are reported for the call.
        let callee = callee.filter(|_| !receivers(&expr.kind).any(|r| cannot_be_resolved(b, r)));
        match callee {
            Some(Reference::ConeError { diagnostic, source, .. }) | Some(Reference::WithCandidate { error: Some(diagnostic), source, .. }) => {
                if !reported_by_checker(b.cone(*diagnostic), *source) {
                    let s = if source.node.is_none() { expr.source } else { *source };
                    report(out, s, *diagnostic);
                }
            }
            Some(Reference::ResolvedError(r)) => {
                if !reported_by_checker(b.cone(r.diagnostic), r.source) {
                    let s = if r.source.node.is_none() { expr.source } else { r.source };
                    report(out, s, r.diagnostic);
                }
            }
            // `visitErrorNamedReference` on the raw builder's error callee of `super()`.
            Some(Reference::Error { diagnostic, source, .. }) if diagnostic.kind == ktrs_sema::hir::DiagnosticKind::SuperNotAllowed => {
                let s = if source.node.is_none() { expr.source } else { *source };
                out.push(with_factory_positioning(Diagnostic { file, source: s, positioning: Positioning::Default, factory: "SUPER_IS_NOT_AN_EXPRESSION", args: Vec::new(), severity: Severity::Error }));
            }
            Some(Reference::BoundThis(t)) if t.diagnostic.is_some() => {
                let s = if t.source.node.is_none() { expr.source } else { t.source };
                report(out, s, t.diagnostic.expect("checked"));
            }
            _ => {}
        }
        match &expr.kind {
            ExprKind::AnonymousFunction(d) => lambda_parameter_types(file, b, *d, out),
            ExprKind::Try { catches, .. } => {
                for c in catches.iter() {
                    catch_parameter_type(file, b, c.parameter, out);
                }
            }
            _ => {}
        }
        if let ExprKind::Error { diagnostic, .. } = &expr.kind {
            // `reportFirDiagnostic`: nothing on a desugared `for` (FirForLoopChecker), so labels of
            // a `for` loop are not checked.
            let for_loop = expr.source.kind == ktrs_sema::hir::SrcKind::Desugared(ktrs_sema::hir::Desugaring::DesugaredForLoop);
            if let Some(factory) = error_expression_factory(diagnostic.kind).filter(|_| !for_loop) {
                // `ConeDiagnosticWithSource` is reported on its own source.
                let source = if diagnostic.source.node.is_none() { expr.source } else { diagnostic.source };
                out.push(with_factory_positioning(Diagnostic { file, source, positioning: Positioning::Default, factory, args: Vec::new(), severity: Severity::Error }));
            }
        }
        if let ExprKind::QualifiedAccess { resolved: Some(a), .. } | ExprKind::Call { resolved: Some(a), .. } = &expr.kind {
            for d in &a.non_fatal_diagnostics {
                report(out, expr.source, *d);
            }
            uninferred_type_arguments(file, expr, a, out);
        }
        // `FirCallableReferenceAccess` is a qualified access: its uninferred type arguments too.
        if let ExprKind::CallableReference { resolved: Some(a), .. } = &expr.kind {
            uninferred_type_arguments(file, expr, a, out);
        }
    };
    walk(&b.arena, b.root, &mut visit);
    // The annotation calls of this arena (annotations of local declarations, of expressions and
    // of type refs) and their arguments: `walk` stops at an annotation call.
    for (i, e) in b.arena.exprs.iter().enumerate() {
        let ExprKind::AnnotationCall { arguments, arguments_body, resolved, .. } = &e.kind else { continue };
        if *arguments_body != b.body || resolved.is_none() || b.annotation_call == Some(ExprId::new(i as u32)) {
            continue;
        }
        visit(ExprId::new(i as u32));
        for a in arguments {
            walk(&b.arena, a.expr, &mut visit);
        }
    }
    // The resolved copy of an annotation call and its arguments after the first (the root).
    if let Some(call) = b.annotation_call {
        visit(call);
        if let ExprKind::AnnotationCall { arguments, .. } = &b.arena.expr(call).kind {
            for a in arguments.iter().skip(1) {
                walk(&b.arena, a.expr, &mut visit);
            }
        }
    }
}

/// `visitErrorTypeRef` on the implicit type refs of a lambda's receiver and value parameters:
/// types that could not be inferred before the lambda was analyzed
/// (`ConeCannotInferValueParameterType`) and variables of type parameters fixed without
/// information (`ConeCannotInferTypeParameterType`), converted by `toFirDiagnostics`.
fn lambda_parameter_types(file: FileId, b: &ResolvedBody, lambda: ktrs_sema::hir::DeclId, out: &mut Vec<Diagnostic>) {
    use ktrs_sema::hir::{DeclKind, TypeRefKind};
    use ktrs_sema::types::{ErrorKind, TypeKind};
    let decl = b.arena.decl(lambda);
    let DeclKind::AnonymousFunction(f) = &decl.kind else { return };
    // `toFirResolvedTypeRef`: a type is an error type ref by its lower bound.
    let uninferred = |t: ktrs_sema::types::TypeId| match t.lower_bound_if_flexible().kind() {
        TypeKind::Error { kind, .. } => match kind.as_ref() {
            ErrorKind::Uninferred(Some(p)) | ErrorKind::CannotInferTypeParameterType { parameter: p, .. } => Some(p.name().as_str().to_string()),
            _ => None,
        },
        _ => None,
    };
    // The receiver of a lambda is never declared; its type ref has the lambda's source. It is the
    // receiver of the lambda's (extension) function type.
    if let (true, Some(r)) = (f.is_lambda, f.resolved.as_ref()) {
        let function_type = r.function_type.lower_bound_if_flexible();
        let is_extension = function_type.attrs().flags & ktrs_sema::types::attr_flags::EXTENSION_FUNCTION_TYPE != 0;
        let receiver = function_type.type_arguments().first().and_then(|p| p.type_or_none()).filter(|_| is_extension);
        if let Some(name) = receiver.and_then(uninferred) {
            out.push(with_factory_positioning(Diagnostic { file, source: decl.source, positioning: Positioning::Default, factory: "CANNOT_INFER_PARAMETER_TYPE", args: vec![name], severity: Severity::Error }));
        }
    }
    for &p in f.value_parameters.iter() {
        let parameter = b.arena.decl(p);
        let DeclKind::ValueParameter(vp) = &parameter.kind else { continue };
        // A declared type is reported where it is resolved.
        if !matches!(b.arena.type_ref(vp.type_ref).kind, TypeRefKind::Implicit | TypeRefKind::Resolved(_)) {
            continue;
        }
        let Some(Some(super::LocalSymbol::Callable(symbol))) = b.decl_symbols.get(p.idx()) else { continue };
        let Some(t) = symbol.data().return_type.get().copied() else { continue };
        if let Some(name) = uninferred(t) {
            out.push(with_factory_positioning(Diagnostic { file, source: parameter.source, positioning: Positioning::Default, factory: "CANNOT_INFER_PARAMETER_TYPE", args: vec![name], severity: Severity::Error }));
            continue;
        }
        let TypeKind::Error { kind, .. } = t.lower_bound_if_flexible().kind() else { continue };
        let ErrorKind::CannotInferValueParameterType { parameter: name, top_level_lambda } = kind.as_ref() else { continue };
        let (factory, args) = if *top_level_lambda {
            ("VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE", Vec::new())
        } else {
            // `this.valueParameter ?: valueParameter?.symbol`: the parameter of the diagnostic,
            // else the one that has the type.
            match name.unwrap_or(parameter.name) {
                n if n.is_special() => ("CANNOT_INFER_IT_PARAMETER_TYPE", Vec::new()),
                n => ("CANNOT_INFER_VALUE_PARAMETER_TYPE", vec![n.as_str().to_string()]),
            }
        };
        out.push(with_factory_positioning(Diagnostic { file, source: parameter.source, positioning: Positioning::Default, factory, args, severity: Severity::Error }));
    }
}

/// `visitErrorTypeRef` on the type ref of a catch parameter without a type (the raw builder's
/// `createNoTypeForParameterTypeRef`).
fn catch_parameter_type(file: FileId, b: &ResolvedBody, parameter: ktrs_sema::hir::DeclId, out: &mut Vec<Diagnostic>) {
    use ktrs_sema::hir::{DeclKind, TypeRefKind};
    let DeclKind::Property(p) = &b.arena.decl(parameter).kind else { return };
    let type_ref = b.arena.type_ref(p.return_type);
    if let TypeRefKind::Error { diagnostic, .. } = &type_ref.kind {
        if diagnostic.kind == ktrs_sema::hir::DiagnosticKind::ValueParameterWithNoTypeAnnotation {
            out.push(with_factory_positioning(Diagnostic { file, source: type_ref.source, positioning: Positioning::Default, factory: "VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE", args: Vec::new(), severity: Severity::Error }));
        }
    }
}

/// Whether a checker reports the diagnostic of an erroneous callee reference on `source` instead
/// of the error-node collector (`processErrorReference` / `reportFirDiagnostic`).
fn reported_by_checker(d: &ConeDiagnostic, source: Source) -> bool {
    use ktrs_sema::hir::{Desugaring as D, IncDecElement, SrcKind};
    let ConeDiagnostic::Call(c) = d else { return false };
    match source.kind {
        // FirDelegatedPropertyChecker.
        _ if c.delegate.is_some() && super::cone::is_delegated_property_accessor(source) => true,
        // FirForLoopChecker, FirDestructuringDeclarationChecker.
        _ if super::cone::is_convention_call_source(source) => true,
        // Already reported in FirConventionFunctionCallChecker (NO_GET_METHOD / NO_SET_METHOD).
        SrcKind::Desugared(D::ArrayAccessNameReference) => c.is_unresolved_name,
        // Prefix inc/dec on an array access has two calls to `get`: nothing for the second one.
        SrcKind::Desugared(D::DesugaredIncrementOrDecrement { element: IncDecElement::SecondGetReference, .. }) => true,
        _ => false,
    }
}

/// The explicit, dispatch and extension receivers of a qualified access.
fn receivers(kind: &ExprKind) -> impl Iterator<Item = ExprId> + '_ {
    let (explicit, resolved) = match kind {
        ExprKind::QualifiedAccess { explicit_receiver, resolved, .. } | ExprKind::Call { explicit_receiver, resolved, .. } => (*explicit_receiver, resolved.as_deref()),
        // `FirCallableReferenceAccess` is a `FirQualifiedAccessExpression` (`Unresolved::foo`).
        ExprKind::CallableReference { explicit_receiver, .. } => (*explicit_receiver, None),
        _ => (None, None),
    };
    explicit.into_iter().chain(resolved.into_iter().flat_map(|a| a.dispatch_receiver.into_iter().chain(a.extension_receiver)))
}

/// `ErrorNodeDiagnosticCollectorComponent.cannotBeResolved`: the receiver has an error type
/// whose diagnostic is an unresolved name, an access before the super call, an ambiguous or
/// unavailable `super`, or an unresolved label. The type carries it ([`ErrorKind::CannotBeResolved`],
/// also through the variables it initializes); the error types of `this`, `super` and the subject
/// of a safe call do not, so the receiver's own reference is looked at for them.
fn cannot_be_resolved(b: &ResolvedBody, receiver: ExprId) -> bool {
    let e = b.arena.expr(receiver);
    let Some(ty) = e.ty.map(|t| t.lower_bound_if_flexible()) else { return false };
    match ty.kind() {
        TypeKind::Error { kind, .. } if matches!(**kind, ErrorKind::CannotBeResolved(_)) => return true,
        TypeKind::Error { .. } => {}
        _ => return false,
    }
    match &e.kind {
        // The subject of `a?.b` has the type of `a` made not-null, which keeps its diagnostic.
        ExprKind::CheckedSafeCallSubject { original_receiver } => cannot_be_resolved(b, *original_receiver),
        // The type of an erroneous access is the error type of its reference's diagnostic.
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } => match callee {
            Reference::ConeError { diagnostic, .. } | Reference::WithCandidate { error: Some(diagnostic), .. } => b.cone(*diagnostic).makes_receiver_unresolvable(),
            Reference::ResolvedError(r) => b.cone(r.diagnostic).makes_receiver_unresolvable(),
            Reference::BoundThis(t) => t.diagnostic.is_some_and(|d| b.cone(d).makes_receiver_unresolvable()),
            // The type of `super` carries the diagnostic of its super type ref.
            Reference::Super { super_type, .. } => b.type_ref_errors.iter().any(|(tr, d)| tr == super_type && b.cone(*d).makes_receiver_unresolvable()),
            _ => false,
        },
        _ => false,
    }
}

/// `CANNOT_INFER_PARAMETER_TYPE` on the type arguments the completion results writer stored as
/// error types (`computeTypeArguments`: `ConeCannotInferTypeParameterType` of type variables
/// fixed without information), on the explicit type argument or the callee (the fake
/// `ImplicitTypeArgument` source).
fn uninferred_type_arguments(file: FileId, expr: &ktrs_sema::hir::Expr, access: &ktrs_sema::hir::ResolvedAccess, out: &mut Vec<Diagnostic>) {
    let (callee, explicit) = match &expr.kind {
        ExprKind::QualifiedAccess { callee, type_arguments, .. } | ExprKind::Call { callee, type_arguments, .. } | ExprKind::CallableReference { callee, type_arguments, .. } => {
            (callee, type_arguments)
        }
        _ => return,
    };
    let (callee_source, symbol) = match callee {
        Reference::ResolvedNamed { source, symbol, .. } => (*source, match symbol {
            ktrs_sema::hir::ResolvedSymbol::Callable(c) => Some(*c),
            _ => None,
        }),
        Reference::ResolvedError(error) => (error.source, match &error.symbol {
            ktrs_sema::hir::ResolvedSymbol::Callable(c) => Some(*c),
            _ => None,
        }),
        Reference::WithCandidate { source, .. } => (*source, None),
        _ => return,
    };
    for (i, projection) in access.type_arguments.iter().enumerate() {
        let Some(t) = projection.type_or_none() else { continue };
        if !matches!(t.lower_bound_if_flexible().kind(), ktrs_sema::types::TypeKind::Error { kind, .. } if matches!(kind.as_ref(), ktrs_sema::types::ErrorKind::Uninferred(_))) {
            continue;
        }
        let source = match explicit.get(i) {
            Some(
                ktrs_sema::hir::TypeProjectionRef::Invariant(_, s)
                | ktrs_sema::hir::TypeProjectionRef::In(_, s)
                | ktrs_sema::hir::TypeProjectionRef::Out(_, s)
                | ktrs_sema::hir::TypeProjectionRef::Star(s)
                | ktrs_sema::hir::TypeProjectionRef::Placeholder(s),
            ) => *s,
            None => callee_source,
        };
        let name = symbol.and_then(|s| s.data().type_parameters.get(i).map(|p| p.name().to_string())).unwrap_or_default();
        out.push(Diagnostic { file, source, positioning: Positioning::Default, factory: "CANNOT_INFER_PARAMETER_TYPE", args: vec![name], severity: Severity::Error });
    }
}
