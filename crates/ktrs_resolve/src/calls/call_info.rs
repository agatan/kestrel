//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/candidate/CallInfo.kt and
//! candidate/CallKind.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use std::rc::Rc;

use ktrs_sema::hir::{ArgumentKind, CallOrigin, Source};
use ktrs_sema::name::Name;
use ktrs_sema::types::TypeId;

use super::atoms::{create_raw_atom, AtomRef};
use super::candidate::CandidateRef;
use super::stages::Stage;
use super::{ExprRef, ResolutionHost, ResolutionMode};

/// `ImplicitInvokeMode`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImplicitInvokeMode {
    None,
    Regular,
    ReceiverAsArgument,
}

/// The call site of a call (`callSite: FirElement`): what stages check with `is`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallSite {
    /// `FirFunctionCall` (`is_implicit_invoke`: `FirImplicitInvokeCall`, `has_explicit_receiver`:
    /// `isCallWithExplicitReceiver` of the implicit invoke call).
    FunctionCall { expr: ExprRef, origin: CallOrigin, is_implicit_invoke: bool, is_call_with_explicit_receiver: bool },
    /// `FirPropertyAccessExpression` (or another qualified access in variable position).
    PropertyAccess { expr: ExprRef },
    /// The lhs of `FirVariableAssignment`.
    VariableAssignment { expr: ExprRef },
    /// `FirCallableReferenceAccess`.
    CallableReference { expr: ExprRef },
    /// `FirDelegatedConstructorCall`.
    DelegatedConstructorCall { expr: ExprRef },
    /// `FirAnnotationCall`.
    AnnotationCall { expr: ExprRef },
    /// Synthetic calls (`when`, `try`, elvis, `!!`, ...): `FirWhenExpression` etc. used as call site.
    Synthetic { expr: ExprRef },
}

impl CallSite {
    pub fn expr(self) -> ExprRef {
        match self {
            CallSite::FunctionCall { expr, .. }
            | CallSite::PropertyAccess { expr }
            | CallSite::VariableAssignment { expr }
            | CallSite::CallableReference { expr }
            | CallSite::DelegatedConstructorCall { expr }
            | CallSite::AnnotationCall { expr }
            | CallSite::Synthetic { expr } => expr,
        }
    }

    /// `callSite is FirFunctionCall && callSite.origin == ...`.
    pub fn function_call_origin(self) -> Option<CallOrigin> {
        match self {
            CallSite::FunctionCall { origin, .. } => Some(origin),
            _ => None,
        }
    }
}

/// An argument of the call as written (`FirArgumentList` element): the expression and its
/// `FirNamedArgumentExpression` / `FirSpreadArgumentExpression` wrapper.
#[derive(Clone, Debug)]
pub struct CallArgument {
    pub expr: ExprRef,
    pub kind: ArgumentKind,
    /// Source of the wrapper (or of the expression for positional arguments).
    pub source: Source,
}

impl CallArgument {
    pub fn positional(expr: ExprRef, source: Source) -> CallArgument {
        CallArgument { expr, kind: ArgumentKind::Positional, source }
    }

    /// `FirNamedArgumentExpression.name`.
    pub fn name(&self) -> Option<Name> {
        match &self.kind {
            ArgumentKind::Named(n) | ArgumentKind::NamedSpread(n) => Some(*n),
            _ => None,
        }
    }

    /// `FirWrappedArgumentExpression.isSpread`.
    pub fn is_spread(&self) -> bool {
        matches!(self.kind, ArgumentKind::Spread | ArgumentKind::NamedSpread(_))
    }
}

/// `CallKind` (each with its `resolutionSequence`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CallKind {
    VariableAccess,
    SyntheticSelect,
    Function,
    CollectionLiteral,
    DelegatingConstructorCall,
    CallableReference,
    SyntheticIdForCallableReferencesResolution,
    /// `CustomForIde` built by `buildCallKindWithCustomResolutionSequence` (index into
    /// [`custom_sequences`]); not used by the compiler.
    CustomForIde(&'static [Stage]),
}

impl CallKind {
    /// `resolutionSequence`.
    pub fn resolution_sequence(self) -> &'static [Stage] {
        use Stage::*;
        match self {
            CallKind::VariableAccess => &[
                CheckHiddenDeclaration,
                CheckVisibility,
                DiscriminateSyntheticAndForbiddenProperties,
                NoTypeArguments,
                InitializeEmptyArgumentMap,
                CreateFreshTypeVariableSubstitutorStage,
                CollectTypeVariableUsagesInfo,
                CheckDispatchReceiver,
                CheckExtensionReceiver,
                CheckContextArguments,
                CheckShadowedImplicits,
                CheckLowPriorityInOverloadResolution,
                ProcessDynamicExtensionAnnotation,
                LowerPriorityIfDynamic,
                ConstraintSystemForks,
                CheckIncompatibleTypeVariableUpperBounds,
                TypeParameterAsCallable,
                TypeVariablesInExplicitReceivers,
            ],
            CallKind::SyntheticSelect => &[
                MapArguments,
                NoTypeArguments,
                CreateFreshTypeVariableSubstitutorStage,
                CollectTypeVariableUsagesInfo,
                CheckArguments,
                EagerResolveOfCallableReferences,
                ConstraintSystemForks,
                CheckIncompatibleTypeVariableUpperBounds,
            ],
            CallKind::Function => &[
                CheckHiddenDeclaration,
                CheckVisibility,
                DiscriminateSyntheticAndForbiddenProperties,
                MapArguments,
                MapTypeArguments,
                CreateFreshTypeVariableSubstitutorStage,
                CollectTypeVariableUsagesInfo,
                CheckDispatchReceiver,
                CheckExtensionReceiver,
                CheckArguments,
                CheckContextArguments,
                CheckShadowedImplicits,
                CheckCallModifiers,
                EagerResolveOfCallableReferences,
                EagerResolveOfCollectionLiteral,
                EagerResolveOfContextSensitiveSimpleName,
                CheckLowPriorityInOverloadResolution,
                ProcessDynamicExtensionAnnotation,
                LowerPriorityIfDynamic,
                ConstraintSystemForks,
                CheckIncompatibleTypeVariableUpperBounds,
                TypeParameterAsCallable,
                TypeVariablesInExplicitReceivers,
                InferThrowableTypeParameterToUpperBound,
                CheckLambdaAgainstTypeVariableContradiction,
            ],
            CallKind::CollectionLiteral => &[
                CheckHiddenDeclaration,
                MapArguments,
                MapTypeArguments,
                CreateFreshTypeVariableSubstitutorStage,
                CollectTypeVariableUsagesInfo,
                CheckCallModifiers,
                CheckLowPriorityInOverloadResolution,
            ],
            CallKind::DelegatingConstructorCall => &[
                CheckHiddenDeclaration,
                CheckVisibility,
                MapArguments,
                MapTypeArguments,
                CreateFreshTypeVariableSubstitutorStage,
                CollectTypeVariableUsagesInfo,
                CheckDispatchReceiver,
                CheckExtensionReceiver,
                CheckArguments,
                CheckContextArguments,
                CheckShadowedImplicits,
                EagerResolveOfCallableReferences,
                EagerResolveOfCollectionLiteral,
                EagerResolveOfContextSensitiveSimpleName,
                ConstraintSystemForks,
                CheckIncompatibleTypeVariableUpperBounds,
                CheckLambdaAgainstTypeVariableContradiction,
            ],
            CallKind::CallableReference => &[
                CheckHiddenDeclaration,
                CheckVisibility,
                DiscriminateSyntheticAndForbiddenProperties,
                NoTypeArguments,
                InitializeEmptyArgumentMap,
                CreateFreshTypeVariableSubstitutorStage,
                CollectTypeVariableUsagesInfo,
                CheckDispatchReceiver,
                CheckExtensionReceiver,
                CheckContextArguments,
                CheckShadowedImplicits,
                CheckCallableReferenceExpectedType,
                CheckLowPriorityInOverloadResolution,
                CheckIncompatibleTypeVariableUpperBounds,
                ProcessDynamicExtensionAnnotation,
                LowerPriorityIfDynamic,
                TypeVariablesInExplicitReceivers,
            ],
            CallKind::SyntheticIdForCallableReferencesResolution => &[
                MapArguments,
                MapTypeArguments,
                CreateFreshTypeVariableSubstitutorStage,
                CollectTypeVariableUsagesInfo,
                CheckArguments,
                EagerResolveOfCallableReferences,
                ConstraintSystemForks,
                CheckIncompatibleTypeVariableUpperBounds,
            ],
            CallKind::CustomForIde(stages) => stages,
        }
    }

    /// `resolutionSequenceWithAdditionalStages`.
    pub fn resolution_sequence_with_additional_stages(self) -> &'static [Stage] {
        use Stage::*;
        match self {
            CallKind::CollectionLiteral => &[
                CheckHiddenDeclaration,
                MapArguments,
                MapTypeArguments,
                CreateFreshTypeVariableSubstitutorStage,
                CollectTypeVariableUsagesInfo,
                CheckCallModifiers,
                CheckLowPriorityInOverloadResolution,
                CheckVisibility,
                CheckArguments,
                CheckDispatchReceiver,
                CheckExtensionReceiver,
                CheckContextArguments,
                CheckShadowedImplicits,
                EagerResolveOfCollectionLiteral,
                EagerResolveOfContextSensitiveSimpleName,
                EagerResolveOfCallableReferences,
                CheckLambdaAgainstTypeVariableContradiction,
                InferThrowableTypeParameterToUpperBound,
                CheckIncompatibleTypeVariableUpperBounds,
            ],
            other => other.resolution_sequence(),
        }
    }
}

/// `CallableReferenceLhsAsType` (`FirCallableReferenceLhsResolver` result when the LHS denotes a
/// type).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CallableReferenceLhsAsType {
    pub ty: TypeId,
}

/// The additional data of a `CallableReferenceInfo`.
#[derive(Clone, Debug)]
pub struct CallableReferenceData {
    pub expected_type: Option<TypeId>,
    pub lhs_as_type: Option<CallableReferenceLhsAsType>,
    pub has_synthetic_outer_call: bool,
}

/// `CallInfo` (and `CallableReferenceInfo` when `callable_reference` is set).
#[derive(Clone)]
pub struct CallInfo {
    pub call_site: CallSite,
    pub call_kind: CallKind,
    pub name: Name,
    /// `explicitReceiver` (`FirResolvedQualifier`s and `super` included).
    pub explicit_receiver: Option<ExplicitReceiver>,
    pub arguments: Rc<[CallArgument]>,
    pub is_used_as_get_class_receiver: bool,
    /// Explicit type arguments as written; `None` for `_` placeholders and error types.
    pub type_arguments: Rc<[TypeArgument]>,
    pub candidate_for_common_invoke_receiver: Option<CandidateRef>,
    pub resolution_mode: ResolutionMode,
    pub origin: CallOrigin,
    pub implicit_invoke_mode: ImplicitInvokeMode,
    pub containing_candidate_for_collection_literal: Option<CandidateRef>,
    pub is_implicit_invoke_receiver: bool,
    /// `argumentAtoms`.
    pub argument_atoms: Rc<[AtomRef]>,
    pub callable_reference: Option<Rc<CallableReferenceData>>,
}

/// An explicit receiver of a call: an expression (incl. qualifiers, `super`) or a stub of a
/// given type (`buildExpressionStub` for callable reference LHS types).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExplicitReceiver {
    Expr(ExprRef),
    /// `FirExpressionStub` with `coneTypeOrNull = ty`.
    Stub { ty: TypeId, source: Source },
}

/// An explicit type argument (`FirTypeProjection`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TypeArgument {
    /// `FirTypeProjectionWithVariance` (variance is meaningless for call type arguments and
    /// reported by checkers).
    Type { ty: TypeId, variance: ktrs_sema::types::Variance, source: Source },
    /// `FirPlaceholderProjection` (`_`).
    Placeholder { source: Source },
    /// `FirStarProjection`.
    Star { source: Source },
}

impl TypeArgument {
    pub fn source(self) -> Source {
        match self {
            TypeArgument::Type { source, .. } | TypeArgument::Placeholder { source } | TypeArgument::Star { source } => source,
        }
    }
}

/// Parameters of [`CallInfo::new`] that callers usually leave at their defaults.
pub struct CallInfoInit {
    pub call_site: CallSite,
    pub call_kind: CallKind,
    pub name: Name,
    pub explicit_receiver: Option<ExplicitReceiver>,
    pub arguments: Rc<[CallArgument]>,
    pub type_arguments: Rc<[TypeArgument]>,
    pub resolution_mode: ResolutionMode,
    pub origin: CallOrigin,
    pub implicit_invoke_mode: ImplicitInvokeMode,
    pub is_used_as_get_class_receiver: bool,
}

impl CallInfo {
    pub fn new(host: &dyn ResolutionHost, init: CallInfoInit) -> CallInfo {
        let argument_atoms: Rc<[AtomRef]> = init.arguments.iter().map(|a| create_raw_atom(host, a)).collect();
        CallInfo {
            call_site: init.call_site,
            call_kind: init.call_kind,
            name: init.name,
            explicit_receiver: init.explicit_receiver,
            arguments: init.arguments,
            is_used_as_get_class_receiver: init.is_used_as_get_class_receiver,
            type_arguments: init.type_arguments,
            candidate_for_common_invoke_receiver: None,
            resolution_mode: init.resolution_mode,
            origin: init.origin,
            implicit_invoke_mode: init.implicit_invoke_mode,
            containing_candidate_for_collection_literal: None,
            is_implicit_invoke_receiver: false,
            argument_atoms,
            callable_reference: None,
        }
    }

    /// `isNonTrivialCollectionLiteralCall`.
    pub fn is_non_trivial_collection_literal_call(&self) -> bool {
        self.containing_candidate_for_collection_literal.is_some()
    }

    /// `isImplicitInvoke`.
    pub fn is_implicit_invoke(&self) -> bool {
        self.implicit_invoke_mode != ImplicitInvokeMode::None
    }

    /// `asImplicitInvokeReceiver()`.
    pub fn as_implicit_invoke_receiver(&self) -> CallInfo {
        CallInfo {
            call_kind: CallKind::VariableAccess,
            type_arguments: Rc::new([]),
            arguments: Rc::new([]),
            argument_atoms: Rc::new([]),
            is_implicit_invoke_receiver: true,
            ..self.clone()
        }
    }

    /// `replaceExplicitReceiver(explicitReceiver)`.
    pub fn replace_explicit_receiver(&self, explicit_receiver: Option<ExplicitReceiver>) -> CallInfo {
        CallInfo { explicit_receiver, ..self.clone() }
    }

    /// `withReceiverAsArgument(receiverExpression)`.
    pub fn with_receiver_as_argument(&self, host: &dyn ResolutionHost, receiver: CallArgument) -> CallInfo {
        let receiver_atom = create_raw_atom(host, &receiver);
        let arguments: Rc<[CallArgument]> = std::iter::once(receiver).chain(self.arguments.iter().cloned()).collect();
        let argument_atoms: Rc<[AtomRef]> = std::iter::once(receiver_atom).chain(self.argument_atoms.iter().cloned()).collect();
        CallInfo { arguments, argument_atoms, implicit_invoke_mode: ImplicitInvokeMode::ReceiverAsArgument, ..self.clone() }
    }

    /// `CallInfo.copy(...)` for the invoke function call of `x.f()`.
    pub fn for_invoke(&self, explicit_receiver: ExplicitReceiver, candidate_for_common_invoke_receiver: Option<CandidateRef>) -> CallInfo {
        CallInfo {
            explicit_receiver: Some(explicit_receiver),
            name: ktrs_sema::name::known::INVOKE,
            implicit_invoke_mode: ImplicitInvokeMode::Regular,
            candidate_for_common_invoke_receiver,
            ..self.clone()
        }
    }

    /// `info is CallableReferenceInfo && info.lhsAsType`.
    pub fn lhs_as_type(&self) -> Option<CallableReferenceLhsAsType> {
        self.callable_reference.as_ref().and_then(|c| c.lhs_as_type)
    }

    /// `callInfo.operatorToken()`: the operator token for operator-convention calls
    /// (`ConeUnresolvedNameError.operatorToken`).
    pub fn operator_token(&self) -> Option<&'static str> {
        if self.origin != CallOrigin::Operator {
            return None;
        }
        operator_token_by_name(self.name.as_str())
    }
}

/// `OperatorNameConventions.TOKENS_BY_OPERATOR_NAME` subset used for diagnostics.
pub fn operator_token_by_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "plus" => "+",
        "minus" => "-",
        "times" => "*",
        "div" => "/",
        "rem" => "%",
        "rangeTo" => "..",
        "rangeUntil" => "..<",
        "unaryPlus" => "+",
        "unaryMinus" => "-",
        "not" => "!",
        "inc" => "++",
        "dec" => "--",
        "plusAssign" => "+=",
        "minusAssign" => "-=",
        "timesAssign" => "*=",
        "divAssign" => "/=",
        "remAssign" => "%=",
        "contains" => "in",
        "compareTo" => "compareTo",
        "equals" => "==",
        _ => return None,
    })
}
