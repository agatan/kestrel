//! `ConeDiagnostic`s created by body resolution.
//!
//! Port of the body-resolution part of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/
//! resolve/diagnostics/ConeDiagnostics.kt and compiler/fir/tree/src/org/jetbrains/kotlin/fir/
//! diagnostics/ConeSimpleDiagnostic.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust. Diagnostics of call resolution (candidates, applicability) are created by the calls
//! module and wrapped here.

use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol};
use ktrs_sema::types::{TypeId, TypeParamId};

/// `DiagnosticKind` of `ConeSimpleDiagnostic`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DiagnosticKind {
    ExpressionExpected,
    NotLoopLabel,
    JumpOutsideLoop,
    VariableExpected,
    ReturnNotAllowed,
    UnresolvedLabel,
    AmbiguousLabel,
    LabelNameClash,
    NotAFunctionLabel,
    NoThis,
    IllegalConstExpression,
    IllegalSelector,
    NoReceiverAllowed,
    IllegalUnderscore,
    DeserializationError,
    InferenceError,
    RecursionInImplicitTypes,
    Java,
    SuperNotAllowed,
    ValueParameterWithNoTypeAnnotation,
    IllegalProjectionUsage,
    MissingStdlibClass,
    NotASupertype,
    SuperNotAvailable,
    LoopInSupertype,
    UnresolvedSupertype,
    UnresolvedExpandedType,
    IsEnumEntry,
    EnumEntryAsType,
    Other,
}

/// `ConeDiagnostic`.
#[derive(Clone, Debug)]
pub enum ConeDiagnostic {
    /// `ConeSimpleDiagnostic(reason, kind)`.
    Simple { reason: Box<str>, kind: DiagnosticKind },
    /// `ConeUnresolvedReferenceError`.
    UnresolvedReference(Name),
    /// `ConeUnresolvedSymbolError`.
    UnresolvedSymbol(ClassId),
    /// `ConeUnresolvedNameError` (`operatorToken` for operator calls).
    UnresolvedName { name: Name, operator_token: Option<Box<str>> },
    /// `ConeVariableExpectedError`.
    VariableExpected,
    /// `ConeInstanceAccessBeforeSuperCall`.
    InstanceAccessBeforeSuperCall { target: Box<str> },
    /// `ConeInaccessibleOuterClass`.
    InaccessibleOuterClass(ClassSymbol),
    /// `ConeTypeParameterInQualifiedAccess`.
    TypeParameterInQualifiedAccess(TypeParamId),
    /// `ConeNoCompanionObject`.
    NoCompanionObject(ClassSymbol),
    /// `ConeLocalVariableNoTypeOrInitializer`.
    LocalVariableNoTypeOrInitializer(CallableSymbol),
    /// `ConeUnknownLambdaParameterTypeDiagnostic`.
    UnknownLambdaParameterType { is_return_type: bool },
    /// `ConeNotFunctionAsOperator`: a property or object used as an operator (through its
    /// `invoke`), on the receiver of the `invoke` call.
    NotFunctionAsOperator(ktrs_sema::hir::ResolvedSymbol),
    /// `ConeTypeMismatch`.
    TypeMismatch { lower: TypeId, upper: TypeId },
    /// `ConeFunctionExpectedError`.
    FunctionExpected { expression: Box<str>, ty: TypeId },
    /// `ConeUnsupported`.
    Unsupported { reason: Box<str> },
    /// `ConeNoTypeArgumentsOnRhsError`: a bare type on the right of `is`/`as` whose arguments
    /// cannot be inferred from the left operand.
    NoTypeArgumentsOnRhs { expected: usize, star_projected_class: Box<str> },
    /// `ConeContractDescriptionError` (contract resolution is reported by checkers).
    ContractDescription { reason: Box<str> },
    /// `ConeAmbiguousSuper`: an unqualified `super` whose member is declared by several
    /// supertypes.
    AmbiguousSuper(Vec<TypeId>),
    /// `ConeCallToDeprecatedOverrideOfHidden` (a non-fatal diagnostic reported as DEPRECATION by
    /// the deprecation checker).
    CallToDeprecatedOverrideOfHidden,
    /// The setter of the property an assignment writes is not visible with the dispatch receiver
    /// of the assignment (decided by resolution, which has the receiver and the scopes; reported
    /// as INVISIBLE_SETTER by FirReassignmentAndInvisibleSetterChecker).
    InvisibleSetter,
    /// `ConeResolvedToCompanionObjectWasRecentlyFixed` (a non-fatal diagnostic of a qualifier
    /// receiver: deprecations of its companion are reported in a migration period).
    ResolvedToCompanionObjectWasRecentlyFixed,
    /// A diagnostic of call resolution (candidates, inapplicability, ambiguity, ...), converted
    /// by the calls module.
    Call(crate::body::cone::CallDiagnostic),
}

/// Opaque handle to a call-resolution diagnostic stored by the calls module.
#[derive(Clone, Debug)]
pub struct CallDiagnostic {
    /// The FIR factory and its rendered arguments, computed when the diagnostic was created
    /// (`coneDiagnosticToFirDiagnostic` for candidate diagnostics needs the candidate, which
    /// does not outlive call resolution).
    pub factory: &'static str,
    pub args: Vec<String>,
    pub positioning: crate::diagnostics::Positioning,
    /// The source the diagnostic is reported on, when it differs from the error node's.
    pub source: Option<ktrs_sema::hir::Source>,
    pub severity: crate::diagnostics::Severity,
    /// Created from a `ConeUnresolvedNameError` (receivers with it cannot be resolved:
    /// `ErrorNodeDiagnosticCollectorComponent.cannotBeResolved`).
    pub is_unresolved_name: bool,
    /// What FirDelegatedPropertyChecker reports instead, for the `getValue` / `setValue` /
    /// `provideDelegate` calls of delegated property accessors (`None` for other calls and other
    /// diagnostics).
    pub delegate: Option<DelegateCallError>,
    /// The kind of the diagnostic for the checkers of desugared convention calls (the calls of
    /// a `for` loop and `componentN` calls), which report these calls' diagnostics instead of
    /// ErrorNodeDiagnosticCollectorComponent (`None` for other calls).
    pub convention: Option<Box<ConventionCallError>>,
    /// `ConeDiagnostic.toFirDiagnostics` of a convention call's diagnostic, for the checker
    /// that reports it (`reportDefaultDiagnostics`); the fields above are then not reported.
    /// Empty for other calls.
    pub default_diagnostics: Vec<crate::diagnostics::Diagnostic>,
    /// The other diagnostics of `ConeDiagnostic.toFirDiagnostics` (e.g. one ARGUMENT_TYPE_MISMATCH
    /// per mismatched argument), reported with this one: only if its error node stays in the
    /// tree (an unchosen option of `a[i] += b` reports nothing).
    pub extra_diagnostics: Vec<crate::diagnostics::Diagnostic>,
}

/// The kind of the `ConeDiagnostic` of an `iterator()` / `hasNext()` / `next()` / `componentN()`
/// call and what FirForLoopChecker and FirDestructuringDeclarationChecker render of its
/// candidates, recorded when the diagnostic is created (candidates do not outlive call
/// resolution).
#[derive(Clone, Debug)]
pub enum ConventionCallError {
    /// `ConeUnresolvedNameError`.
    UnresolvedName,
    /// `ConeHiddenCandidateError`.
    HiddenCandidate,
    /// `ConeInapplicableWrongReceiver` with its candidate symbols (`SYMBOLS_ON_NEXT_LINES`).
    InapplicableWrongReceiver { candidates: String },
    /// `ConeAmbiguityError`: `applicability.isSuccess` and its candidate symbols
    /// (`SYMBOLS_ON_NEXT_LINES`).
    Ambiguity { is_success: bool, candidates: String },
    /// `ConeInapplicableCandidateError`: the candidate symbol (`SYMBOLS_ON_NEXT_LINES`) and the
    /// diagnostics of the candidate at the error's applicability that FirForLoopChecker
    /// dispatches on, in order.
    /// `system_has_contradiction`: upstream's `ConeConstraintSystemHasContradiction`, the error of
    /// a candidate that is applicable but whose constraint system failed in completion.
    InapplicableCandidate { candidate: String, problems: Vec<InapplicableCandidateProblem>, system_has_contradiction: bool },
    /// `ConeVisibilityError` with the arguments of INVISIBLE_REFERENCE.
    Visibility { args: Vec<String> },
    /// Any other diagnostic.
    Other,
}

/// A diagnostic of an inapplicable candidate of a `for` loop convention call.
#[derive(Clone, Debug)]
pub enum InapplicableCandidateProblem {
    /// `InapplicableUnsafeReceiver(actualType)`.
    UnsafeReceiver(TypeId),
    /// `OperatorCallOfNonOperatorFunction(function)`, rendered with
    /// `SYMBOL_WITH_CONTAINING_DECLARATION`.
    NonOperator(String),
}

/// The source of a call whose diagnostics FirForLoopChecker or
/// FirDestructuringDeclarationChecker report (`reportFirDiagnostic` returns early for
/// `KtFakeSourceElementKind.DesugaredForLoop` and for positional destructuring entries).
pub fn is_convention_call_source(source: ktrs_sema::hir::Source) -> bool {
    use ktrs_sema::hir::Desugaring as D;
    matches!(source.kind, ktrs_sema::hir::SrcKind::Desugared(D::DesugaredForLoop | D::DesugaredComponentFunctionCall))
}

/// The diagnostics of `getValue` / `setValue` calls that FirDelegatedPropertyChecker reports on the
/// delegate (ErrorNodeDiagnosticCollectorComponent skips them).
#[derive(Clone, Debug)]
pub enum DelegateCallError {
    /// `ConeUnresolvedNameError`, `ConeInapplicableWrongReceiver`: DELEGATE_SPECIAL_FUNCTION_MISSING.
    Missing,
    /// A successful `ConeAmbiguityError`: DELEGATE_SPECIAL_FUNCTION_AMBIGUITY with the rendered
    /// candidates (`SYMBOLS_ON_NEXT_LINES`).
    Ambiguity(String),
    /// An inapplicable `ConeAmbiguityError` or `ConeInapplicableCandidateError`:
    /// DELEGATE_SPECIAL_FUNCTION_NONE_APPLICABLE with the rendered candidates.
    NoneApplicable(String),
}

/// `source.kind is KtFakeSourceElementKind.DelegatedPropertyAccessor`.
pub fn is_delegated_property_accessor(source: ktrs_sema::hir::Source) -> bool {
    use ktrs_sema::hir::Desugaring as D;
    matches!(
        source.kind,
        ktrs_sema::hir::SrcKind::Desugared(D::DelegatedPropertyGetter | D::DelegatedPropertySetter | D::DelegatedPropertySetterValueParameter | D::DelegatedPropertyDelegateExpression)
    )
}

impl ConeDiagnostic {
    pub fn simple(reason: impl Into<Box<str>>, kind: DiagnosticKind) -> ConeDiagnostic {
        ConeDiagnostic::Simple { reason: reason.into(), kind }
    }

    /// `ConeDiagnostic.reason` (for error type rendering and debugging).
    pub fn reason(&self) -> String {
        match self {
            ConeDiagnostic::Simple { reason, .. } => reason.to_string(),
            ConeDiagnostic::UnresolvedReference(n) => format!("Unresolved reference: {n}"),
            ConeDiagnostic::UnresolvedSymbol(c) => format!("Symbol not found for {c}"),
            ConeDiagnostic::UnresolvedName { name, .. } => format!("Unresolved name: {name}"),
            ConeDiagnostic::VariableExpected => "Variable expected".into(),
            ConeDiagnostic::InstanceAccessBeforeSuperCall { target } => format!("Cannot access ''{target}'' before the instance has been initialized"),
            ConeDiagnostic::InaccessibleOuterClass(c) => format!("Cannot access outer class ''{}'' of non-inner class", c.class_id()),
            ConeDiagnostic::TypeParameterInQualifiedAccess(p) => format!("Type parameter ${} in qualified access", p.name()),
            ConeDiagnostic::NoCompanionObject(c) => format!("Classifier ''{}'' does not have a companion object", c.class_id()),
            ConeDiagnostic::LocalVariableNoTypeOrInitializer(s) => format!("Cannot infer variable type without initializer / getter / delegate: {}", s.name()),
            ConeDiagnostic::UnknownLambdaParameterType { is_return_type } => {
                if *is_return_type { "Cannot infer lambda return type".into() } else { "Cannot infer lambda parameter type".into() }
            }
            ConeDiagnostic::NotFunctionAsOperator(s) => format!(
                "Function is expected as operator: {}",
                match s {
                    ktrs_sema::hir::ResolvedSymbol::Callable(c) => c.name().as_str().to_string(),
                    ktrs_sema::hir::ResolvedSymbol::Class(c) => c.class_id().short_name().as_str().to_string(),
                    other => format!("{other:?}"),
                }
            ),
            ConeDiagnostic::TypeMismatch { lower, upper } => format!("Type mismatch: {lower:?} </: {upper:?}"),
            ConeDiagnostic::FunctionExpected { expression, ty } => format!("Expression ''{expression}'' of type {ty:?} cannot be invoked as a function"),
            ConeDiagnostic::Unsupported { reason } | ConeDiagnostic::ContractDescription { reason } => reason.to_string(),
            ConeDiagnostic::NoTypeArgumentsOnRhs { expected, .. } => format!("{expected} type arguments expected"),
            ConeDiagnostic::AmbiguousSuper(_) => "Ambiguous supertype".into(),
            ConeDiagnostic::Call(c) => format!("{} {:?}", c.factory, c.args),
            ConeDiagnostic::CallToDeprecatedOverrideOfHidden => "Call to deprecated override of hidden".into(),
            ConeDiagnostic::InvisibleSetter => "Invisible setter".into(),
            ConeDiagnostic::ResolvedToCompanionObjectWasRecentlyFixed => "Resolved to companion object was recently fixed".into(),
        }
    }

    /// The diagnostics `ErrorNodeDiagnosticCollectorComponent.cannotBeResolved` looks for on the
    /// error type of a receiver: nothing more is reported for a call on such a receiver.
    pub fn makes_receiver_unresolvable(&self) -> bool {
        match self {
            ConeDiagnostic::Call(c) => c.is_unresolved_name,
            ConeDiagnostic::UnresolvedName { .. } | ConeDiagnostic::InstanceAccessBeforeSuperCall { .. } | ConeDiagnostic::AmbiguousSuper(_) => true,
            ConeDiagnostic::Simple { kind, .. } => {
                matches!(kind, DiagnosticKind::NotASupertype | DiagnosticKind::SuperNotAvailable | DiagnosticKind::UnresolvedLabel | DiagnosticKind::AmbiguousLabel)
            }
            _ => false,
        }
    }

    /// `ConeSimpleDiagnostic.kind` if this is one.
    pub fn simple_kind(&self) -> Option<DiagnosticKind> {
        match self {
            ConeDiagnostic::Simple { kind, .. } => Some(*kind),
            _ => None,
        }
    }
}
