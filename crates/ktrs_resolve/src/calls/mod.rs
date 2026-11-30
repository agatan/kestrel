//! Call resolution: a port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/**
//! (tower resolution, candidates, resolution stages, argument mapping, overload conflict
//! resolution), of the call-completion part of .../fir/resolve/inference/** (`FirCallCompleter`,
//! `PostponedArgumentsAnalyzer`, `CompletionModeCalculator`) and of
//! `FirCallCompletionResultsWriterTransformer` from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! # Module map (upstream → module)
//!
//! - ResolutionMode.kt → [`ResolutionMode`] (this module)
//! - BodyResolveComponents (the parts calls use) → [`ResolutionHost`], [`CallResolutionSession`]
//! - candidate/CallInfo.kt, candidate/CallKind.kt → [`call_info`]
//! - ConeResolutionAtoms.kt → [`atoms`]
//! - candidate/Candidate.kt, candidate/CandidateCollector.kt, candidate/CheckerSink.kt,
//!   semantics.api ResolutionDiagnostic.kt → [`candidate`]
//! - candidate/CandidateFactory.kt → [`candidate_factory`]
//! - stages/** → [`stages`]
//! - tower/** → [`tower`]
//! - overloads/** → [`overloads`]
//! - FirCallResolver.kt, QualifierReceiver.kt, FirQualifierResolver.kt (subset) → [`call_resolver`]
//! - inference/FirCallCompleter.kt, PostponedArgumentsAnalyzer.kt, CompletionModeCalculator.kt,
//!   transformers/FirCallCompletionResultsWriterTransformer.kt → [`completion`]
//! - ConeResolutionDiagnostics / `createConeDiagnosticForCandidateWithError` → [`diagnostics`]
//!
//! # Boundary with body resolution
//!
//! FIR mutates one tree; in ktrs body resolution owns the resolved expressions, so expressions
//! are opaque [`ExprRef`]s (shared with DFA) and the resolver queries them through
//! [`ResolutionHost`]. Results flow back as values: a [`call_resolver::CallResolutionResult`]
//! (the `FirNamedReferenceWithCandidate` / error reference upstream would store in the callee) and,
//! after completion, [`completion::results_writer`] callbacks that write inferred types, resolved
//! references and type arguments into body resolution's side tables.

pub mod atoms;
pub mod call_info;
pub mod call_resolver;
pub mod candidate;
pub mod candidate_factory;
pub mod completion;
pub mod diagnostics;
pub mod integer_operators;
pub mod overloads;
pub mod sam_constructor;
pub mod stages;
pub mod symbol_utils;
pub mod tower;
pub mod typealias_constructors;
pub mod visibility;

#[cfg(test)]
mod tests;
pub mod script;

use std::rc::Rc;

use ktrs_sema::hir::{FileId, Source};
use ktrs_sema::name::Name;
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, SessionId};
use ktrs_sema::typesystem::approximator::ConeTypeApproximator;
use ktrs_sema::typesystem::{LanguageFeature, TypeContext};
use ktrs_sema::types::TypeId;

pub use crate::dfa::host::ExprRef;
use crate::inference::InferenceComponents;
use crate::member_scopes::concurrent::{leak, ShardedMap};
use crate::member_scopes::ScopeSession;
use crate::session::Resolver;
use crate::tower_data::{FirTowerDataContext, ImplicitValueRef};

pub use call_info::CallSite;

use self::candidate::CandidateRef;

// ----------------------------------------------------------------------------- session

/// The session-wide components call resolution uses (`FirSession` + `ScopeSession` +
/// `InferenceComponents` + `typeApproximator`). One per resolve session, process lifetime.
pub struct CallResolutionSession {
    pub resolver: &'static Resolver,
    pub session: SessionId,
    pub scope_session: &'static ScopeSession,
    pub ctx: TypeContext<'static>,
    pub approximator: &'static ConeTypeApproximator<'static>,
    pub inference: &'static InferenceComponents<'static>,
    /// `isTypeMismatchDueToNullability` by (actual, expected) type, for types it is a function
    /// of (see `argument_checking::is_type_mismatch_due_to_nullability`).
    pub nullability_mismatches: ShardedMap<(TypeId, TypeId), bool>,
}

impl CallResolutionSession {
    pub fn new(resolver: &'static Resolver, scope_session: &'static ScopeSession) -> &'static CallResolutionSession {
        let env = scope_session.env;
        let ctx = TypeContext::new(env);
        let approximator: &'static ConeTypeApproximator<'static> = leak(ConeTypeApproximator::new(ctx));
        let inference: &'static InferenceComponents<'static> = leak(InferenceComponents::new(ctx, approximator));
        leak(CallResolutionSession { resolver, session: env.session_id(), scope_session, ctx, approximator, inference, nullability_mismatches: ShardedMap::new() })
    }

    /// `LanguageFeature.X.isEnabled()`.
    #[inline]
    pub fn supports(&self, feature: LanguageFeature) -> bool {
        self.ctx.supports(feature)
    }
}

// ----------------------------------------------------------------------------- resolution mode

/// `ResolutionMode`.
#[derive(Clone, Debug, PartialEq)]
pub enum ResolutionMode {
    /// `ContextDependent` (with `hintForContextSensitiveResolution`).
    ContextDependent { hint_for_context_sensitive_resolution: Option<TypeId> },
    /// `Delegate`.
    Delegate,
    /// `ContextIndependent`.
    ContextIndependent,
    /// `ReceiverResolution` / `ReceiverResolution.ForCallableReference`.
    ReceiverResolution { for_callable_reference: bool },
    /// `WithExpectedType`.
    WithExpected(WithExpectedType),
    /// `WithStatus`.
    WithStatus,
    /// `UpdateImplicitTypeRef`.
    UpdateImplicitTypeRef(TypeId),
    /// `AssignmentLValue`.
    AssignmentLValue,
}

/// `ResolutionMode.WithExpectedType`.
#[derive(Clone, Debug, PartialEq)]
pub struct WithExpectedType {
    pub expected_type: TypeId,
    /// Source of `expectedTypeRef` (for diagnostics on the expected type).
    pub expected_type_source: Source,
    pub last_statement_in_block: bool,
    pub from_cast: bool,
    /// `arrayLiteralPosition != null` (annotation arguments/parameters).
    pub array_literal_position: Option<ArrayLiteralPosition>,
    pub hint_for_context_sensitive_resolution: Option<TypeId>,
    pub force_full_completion: bool,
}

/// `ResolutionMode.ArrayLiteralPosition`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrayLiteralPosition {
    AnnotationArgument,
    AnnotationParameter,
}

impl ResolutionMode {
    pub const CONTEXT_DEPENDENT: ResolutionMode = ResolutionMode::ContextDependent { hint_for_context_sensitive_resolution: None };
    pub const RECEIVER_RESOLUTION: ResolutionMode = ResolutionMode::ReceiverResolution { for_callable_reference: false };

    /// `WithExpectedType(expectedTypeRef)` with defaults.
    pub fn with_expected_type(expected_type: TypeId) -> ResolutionMode {
        ResolutionMode::WithExpected(WithExpectedType {
            expected_type,
            expected_type_source: Source::NONE,
            last_statement_in_block: false,
            from_cast: false,
            array_literal_position: None,
            hint_for_context_sensitive_resolution: None,
            force_full_completion: true,
        })
    }

    /// `forceFullCompletion`.
    pub fn force_full_completion(&self) -> bool {
        match self {
            ResolutionMode::ContextDependent { .. } | ResolutionMode::Delegate | ResolutionMode::WithStatus | ResolutionMode::UpdateImplicitTypeRef(_) => false,
            ResolutionMode::ContextIndependent | ResolutionMode::ReceiverResolution { .. } | ResolutionMode::AssignmentLValue => true,
            ResolutionMode::WithExpected(w) => w.force_full_completion,
        }
    }

    /// `ResolutionMode.expectedType` (null for casts).
    pub fn expected_type(&self) -> Option<TypeId> {
        match self {
            ResolutionMode::WithExpected(w) if !w.from_cast => Some(w.expected_type),
            _ => None,
        }
    }

    /// `hintForContextSensitiveResolution`.
    pub fn hint_for_context_sensitive_resolution(&self) -> Option<TypeId> {
        match self {
            ResolutionMode::ContextDependent { hint_for_context_sensitive_resolution } => *hint_for_context_sensitive_resolution,
            ResolutionMode::WithExpected(w) => w.hint_for_context_sensitive_resolution,
            _ => None,
        }
    }

    /// `this is ResolutionMode.ContextDependent`.
    pub fn is_context_dependent(&self) -> bool {
        matches!(self, ResolutionMode::ContextDependent { .. })
    }
}

// ----------------------------------------------------------------------------- expressions

/// What an anonymous function expression looks like before its body is analyzed (the parts of
/// `FirAnonymousFunction` that `preprocessLambdaArgument` and the lambda atoms read). Filled by
/// body resolution; declared types are already resolved type references.
#[derive(Clone, Debug)]
pub struct AnonymousFunctionInfo {
    /// The anonymous function declaration (identity for `ConeLambdaArgumentConstraintPosition`).
    pub expr: ExprRef,
    pub source: Source,
    /// `isLambda` (false for `fun() {}` expressions).
    pub is_lambda: bool,
    /// `hasExplicitParameterList`.
    pub has_explicit_parameter_list: bool,
    /// `isTrailingLambda` of the enclosing `FirAnonymousFunctionExpression`.
    pub is_trailing_lambda: bool,
    /// Declared value parameter types (`None`: implicit type), in order.
    pub value_parameter_types: Vec<Option<TypeId>>,
    /// The names of the declared value parameters, in order.
    pub value_parameter_names: Vec<Name>,
    /// Declared receiver type of a function expression `fun T.() {}`.
    pub receiver_type: Option<TypeId>,
    /// Declared context parameter types of a function expression.
    pub context_parameter_types: Vec<TypeId>,
    /// Declared return type of a function expression (`None`: implicit / lambda).
    pub return_type: Option<TypeId>,
    /// `fun` expression marked `suspend` (not expressible for lambdas).
    pub is_suspend: bool,
    /// The label of the lambda (`label@{ }`), for `return@label`.
    pub label: Option<Name>,
}

pub type AnonymousFunctionRef = Rc<AnonymousFunctionInfo>;

/// What the resolver reads from a `FirCallableReferenceAccess`.
#[derive(Clone, Debug)]
pub struct CallableReferenceInfo {
    pub expr: ExprRef,
    pub name: Name,
    /// `calleeReference.source`.
    pub callee_source: Source,
    /// The LHS (already resolved, possibly a `FirResolvedQualifier`).
    pub explicit_receiver: Option<ExprRef>,
    pub has_question_mark_at_lhs: bool,
    /// The reference already has a resolved type (`hasResolvedType`).
    pub has_resolved_type: bool,
}

/// `FirResolvedQualifier` (built by [`call_resolver`] and materialized as an expression by body
/// resolution).
#[derive(Clone, Debug)]
pub struct ResolvedQualifier {
    pub source: Source,
    pub package: ktrs_sema::name::FqName,
    pub relative_class_name: Option<ktrs_sema::name::FqName>,
    /// `symbol` (class or type alias).
    pub symbol: Option<ClassSymbol>,
    /// The expanded class when `symbol` is a type alias, otherwise `symbol`.
    pub expanded_class: Option<ClassSymbol>,
    /// Explicit type arguments of the qualifier (`A<Int>::foo`, `A<in T>::foo`, `A<*>::foo`); a
    /// placeholder `_` is an invariant error type (`ConePlaceholderProjectionInQualifierResolution`).
    pub type_arguments: Vec<ktrs_sema::types::Projection>,
    /// The resolved type: the object type, the companion type, `Unit` for packages and
    /// classes without companion (with `isUsedAsExpression` semantics left to body resolution).
    pub resolved_type: TypeId,
    /// `accessedObjectSymbol`: object or companion that the qualifier can be used as a value of.
    pub accessed_object_symbol: Option<ClassSymbol>,
    /// `resolvedToCompanionObject`: `accessed_object_symbol` is the companion of a class.
    pub resolved_to_companion_object: bool,
    /// `explicitParent` qualifier.
    pub explicit_parent: Option<ExprRef>,
    /// `isFullyQualified`.
    pub is_fully_qualified: bool,
    /// `canBeValue` (an object, enum entry class or class with companion).
    pub can_be_value: bool,
    /// `FirErrorResolvedQualifier` with `ConeVisibilityError(symbol)`: the class is invisible.
    pub visibility_error: bool,
    /// `FirErrorResolvedQualifier` with `ConeNestedClassAccessedViaInstanceReference(symbol)`:
    /// a nested classifier selected on a qualifier with type arguments (`Outer<Int>.Nested`),
    /// with the source of its name.
    pub nested_class_accessed_via_instance_reference: Option<Source>,
    /// `ConeTypeArgumentsForOuterClass` among the non-fatal diagnostics: the qualifier continues
    /// one with type arguments (FirQualifierWithTypeArgumentsChecker).
    pub type_arguments_for_outer_class: bool,
}

/// The kind of an expression as far as call resolution is concerned (the `is` checks the
/// resolver performs on `FirExpression`s).
#[derive(Clone, Debug)]
pub enum ExprKind {
    /// `FirAnonymousFunctionExpression`.
    AnonymousFunction(AnonymousFunctionRef),
    /// `FirCallableReferenceAccess` (`has_resolved_type`: already resolved, e.g. reused).
    CallableReference(Rc<CallableReferenceInfo>),
    /// `FirResolvedQualifier`.
    ResolvedQualifier(Rc<ResolvedQualifier>),
    /// `FirSafeCallExpression` (`selector?.unwrapSmartcastExpression()`).
    SafeCall { selector: Option<ExprRef> },
    /// `FirBlock` (`lastExpression`).
    Block { last_expression: Option<ExprRef> },
    /// `FirErrorExpression` (`expression`).
    ErrorExpression { expression: Option<ExprRef> },
    /// `FirQualifiedErrorAccessExpression` (`selector`).
    QualifiedErrorAccess { selector: ExprRef },
    /// `FirCollectionLiteral`.
    CollectionLiteral,
    /// `FirSmartCastExpression`.
    SmartCast {
        original: ExprRef,
        is_stable: bool,
        smartcast_type: TypeId,
        /// `smartcastTypeWithoutNullableNothing`.
        smartcast_type_without_nullable_nothing: Option<TypeId>,
        /// `smartcastStability` (rendered by SMARTCAST_IMPOSSIBLE).
        stability: ktrs_sema::hir::SmartcastStability,
        /// The callee name of `original` (the `CALLEE_NAME` of SMARTCAST_IMPOSSIBLE); `None`
        /// for expressions without a named callee.
        callee_name: Option<&'static str>,
    },
    /// `FirCheckNotNullCall` (`x!!`); `candidate` of its not yet completed synthetic call.
    CheckNotNull { argument: ExprRef, candidate: Option<CandidateRef> },
    /// `FirCheckedSafeCallSubject`.
    CheckedSafeCallSubject { original_receiver: ExprRef },
    /// `FirThisReceiverExpression` (explicit `this`, or an implicit receiver materialized by
    /// body resolution).
    ThisReceiver { implicit_value: Option<ImplicitValueRef>, is_implicit: bool, bound: Option<ktrs_sema::hir::ThisOwner> },
    /// `FirSuperReceiverExpression`.
    SuperReceiver,
    /// `FirLiteralExpression` (`value?.toString()` for `ConeFunctionExpectedError`).
    Literal { rendered_value: String, is_null: bool },
    /// `FirIntegerLiteralOperatorCall` (`isIntegerLiteralOrOperatorCall`).
    IntegerLiteralOperatorCall,
    /// Any other expression; `candidate` is the not yet completed candidate of a
    /// `FirResolvable` (`FirNamedReferenceWithCandidate` callee), if any.
    Other { candidate: Option<CandidateRef> },
}

// ----------------------------------------------------------------------------- host

/// The parts of `BodyResolveComponents` / `BodyResolveContext` / the expressions transformer that
/// call resolution reads or calls back into. Implemented by body resolution.
pub trait ResolutionHost {
    fn session(&self) -> &'static CallResolutionSession;

    /// `components.file`.
    fn file(&self) -> FileId;

    /// `containingDeclarations` (innermost last): the symbols visibility checks and
    /// `isHiddenForThisCallSite` look at. Classes and callables (functions, accessors, lambdas).
    fn containing_declarations(&self) -> &[ContainingDeclaration];

    /// `BodyResolveContext.towerDataContext`.
    fn tower_data_context(&self) -> &FirTowerDataContext;

    /// `fileImportsScope`: the importing scopes of the file, innermost first.
    fn file_imports_scope(&self) -> &[crate::scopes::Scope];

    // ------------------------------------------------------------ expressions

    fn expr_kind(&self, e: ExprRef) -> ExprKind;
    /// `resolvedType` (body resolution guarantees arguments are resolved before atoms are made).
    fn resolved_type(&self, e: ExprRef) -> TypeId;
    fn expr_source(&self, e: ExprRef) -> Source;
    /// `sourceOfCallToSymbolWith(typeVariable)`: the callee source of the first qualified access
    /// in the tree of `call_site` (pre-order, lambda bodies included) resolved to a callable
    /// declaring `type_parameter`.
    fn callee_source_of_call_with(&self, _call_site: ExprRef, _type_parameter: ktrs_sema::types::TypeParamId) -> Option<Source> {
        None
    }
    /// The declared types (`None`: implicit) and sources of the value parameters of an anonymous
    /// function expression, analyzed or not; `None` for other expressions.
    fn anonymous_function_value_parameters(&self, _e: ExprRef) -> Option<Vec<(Option<TypeId>, Source)>> {
        None
    }
    /// `KtLambdaExpression.isTrailingLambdaOnNewLine` of a lambda expression.
    fn is_trailing_lambda_on_new_line(&self, _e: ExprRef) -> bool {
        false
    }
    /// `it is FirUnitExpression && it.source?.kind == KtFakeSourceElementKind.ImplicitUnit.Return`:
    /// the result of a `return` without value.
    fn is_implicit_unit_of_bare_return(&self, e: ExprRef) -> bool;
    /// `FirExpression.isImplicitUnitForEmptyLambda`.
    fn is_implicit_unit_for_empty_lambda(&self, e: ExprRef) -> bool;

    /// `returnTypeCalculator.tryCalculateReturnType(symbol)`: the (possibly implicit) return type
    /// of a declaration, computing implicit types on demand.
    fn return_type(&self, symbol: CallableSymbol) -> TypeId;

    /// Computes the implicit return type of `symbol` now if that needs the host's own state
    /// (members of the local classes being resolved: the jump of `ReturnTypeCalculatorWithJump`
    /// along `designationMapForLocalClasses`). Called for every candidate symbol before its
    /// candidate is created, so that [`Self::return_type`] finds the type.
    fn prepare_return_type(&mut self, _symbol: CallableSymbol) {}

    /// `withCallableReferenceTowerDataContext(access) { f }`: runs `f` in the tower data context
    /// saved when the callable reference `e` was postponed (`storeCallableReferenceContext`), so
    /// that smart casts of implicit receivers at the reference apply.
    fn with_callable_reference_tower_data_context(&mut self, e: ExprRef, f: &mut dyn FnMut(&mut dyn ResolutionHost));

    /// `receiverExpression.toResolvedCallableSymbol()` (through smart casts): the variable a
    /// receiver expression reads, the key of `LocalVariableScopeStorage`.
    fn resolved_variable_of(&self, _e: ExprRef) -> Option<CallableSymbol> {
        None
    }

    /// `dataFlowAnalyzer.getOrCreateVariable(receiverExpression)`.
    fn data_flow_variable(&self, _e: ExprRef) -> Option<crate::dfa::variables::DataFlowVariable> {
        None
    }

    /// Materializes a `FirResolvedQualifier` (`buildResolvedQualifierForClass`,
    /// `toImplicitResolvedQualifierReceiver`) as an expression.
    fn build_resolved_qualifier(&mut self, qualifier: ResolvedQualifier) -> ExprRef;

    /// `FirResolvedQualifier.markNotUsedAsExpression()`: the qualifier is no value of its
    /// object or companion (`Owner.Nested`, `Owner.staticMember`).
    fn mark_qualifier_not_used_as_expression(&mut self, qualifier: ExprRef);

    /// `buildResolvedQualifierForClass(..., nonFatalDiagnostics = [ConeNotFunctionAsOperator])` of
    /// `createExplicitReceiverForInvoke`: an object used as an operator through its `invoke`.
    fn mark_qualifier_not_function_as_operator(&mut self, _qualifier: ExprRef, _symbol: ClassSymbol) {}

    /// `appendNonFatalDiagnostics(ConeResolvedToCompanionObjectWasRecentlyFixed)` on a
    /// qualifier receiver whose call was not resolved in its companion's scope.
    fn mark_qualifier_resolved_to_companion_recently_fixed(&mut self, qualifier: ExprRef);

    /// Materializes the implicit receiver expression of an implicit value
    /// (`ImplicitValue.computeExpression()`: `this` with the current, possibly smart cast type).
    fn implicit_receiver_expression(&mut self, value: &ImplicitValueRef) -> ExprRef;

    /// `createExplicitReceiverForInvokeByCallable`: builds the property access `f` for the
    /// candidate of the invoke receiver variable, completes it in `ReceiverResolution` mode and
    /// applies smart casts. `None` when no receiver can be built.
    fn build_invoke_receiver(&mut self, request: completion::InvokeReceiverRequest) -> Option<ExprRef>;

    /// `LambdaAnalyzer.analyzeAndGetLambdaReturnArguments`: assigns the parameter/receiver types
    /// of the request to the lambda (creating `it` when requested), resolves its body with the
    /// expected return type and returns its return expressions
    /// (`returnExpressionsOfAnonymousFunction`) and the last statement of the body.
    fn analyze_lambda(&mut self, request: completion::LambdaAnalysisRequest) -> completion::LambdaAnalysisResult;

    /// `PostponedArgumentsAnalyzer.processCallableReference`: the callable reference `reference`
    /// was analyzed and has the type `resolved_type` (final types are written with its call).
    fn callable_reference_analyzed(&mut self, _reference: ExprRef, _resolved_type: TypeId) {}

    /// `FirAnonymousFunction.matchingParameterFunctionType` of the anonymous function `function`:
    /// the expected type its lambda was analyzed with (the type of the parameter it is passed
    /// for), `None` before its analysis.
    fn matching_parameter_function_type(&self, function: ktrs_sema::symbols::CallableSymbol) -> Option<TypeId>;

    /// `BodyResolveContext.inferenceSession`: the PCLA session of the lambda being analyzed
    /// (`LambdaAnalysisRequest::pcla_session` while its body is resolved) or the delegate
    /// session of the delegated property being resolved; `None` for `FirInferenceSession.DEFAULT`.
    fn inference_session(&self) -> Option<completion::InferenceSession> {
        None
    }
}

/// A containing declaration (`containingDeclarations` element).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ContainingDeclaration {
    Class(ClassSymbol),
    Callable(CallableSymbol),
}
