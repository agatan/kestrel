//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/model/ConstraintPositionAndErrors.kt,
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/inference/model/FirConstraintPositionAndErrors.kt,
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/inference/AnonymousFunctionBasedMultiLambdaBuilderInferenceRestriction.kt
//! and compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/tower/CandidateApplicability.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! The abstract upstream positions are only ever instantiated with FIR elements
//! (`ConeArgumentConstraintPosition(argument: FirElement)` etc.). Here they carry an
//! `ElementRef`, an opaque handle whose meaning (expression, type argument, anonymous
//! function, ...) is defined by body resolution.

use std::fmt;

use ktrs_sema::typesystem::empty_intersection::EmptyIntersectionTypeKind;
use ktrs_sema::types::{TypeId, TypeParamId, TypeVarId};

use super::constraint::InitialConstraintRef;

/// Opaque reference to a FIR-like element of the body being resolved (argument expression,
/// explicit type argument, anonymous function, receiver, call). Defined by body resolution.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct ElementRef(pub u32);

/// `ConstraintPosition` with its FIR subclasses.
#[derive(Clone)]
pub enum ConstraintPosition {
    /// `ConeExplicitTypeParameterConstraintPosition` (only input type).
    ExplicitTypeParameter { type_argument: ElementRef },
    /// `InjectedAnotherStubTypeConstraintPosition` (only input type).
    InjectedAnotherStubType { builder_inference_lambda: ElementRef },
    /// `BuilderInferenceSubstitutionConstraintPosition` (only input type).
    BuilderInferenceSubstitution {
        builder_inference_lambda: ElementRef,
        initial_constraint: InitialConstraintRef,
        is_from_not_substituted_declared_upper_bound: bool,
    },
    /// `ConeExpectedTypeConstraintPosition` (only input type).
    ExpectedType,
    /// `ConeDeclaredUpperBoundConstraintPosition`.
    DeclaredUpperBound,
    /// `CallableReferenceConstraintPosition` (only input type).
    CallableReference { call: ElementRef },
    /// `ConeReceiverConstraintPosition` (only input type).
    Receiver { receiver: ElementRef },
    /// `ConeSemiFixVariableConstraintPosition`.
    SemiFixVariable { variable: TypeVarId },
    /// `ConeFixVariableConstraintPosition`.
    FixVariable { variable: TypeVarId },
    /// `KnownTypeParameterConstraintPosition`.
    KnownTypeParameter { type_argument: TypeId },
    /// `ConeArgumentConstraintPosition` (a `RegularArgumentConstraintPosition`, only input type).
    RegularArgument { argument: ElementRef },
    /// `ConeRegularLambdaArgumentConstraintPosition` (only input type) when
    /// `with_coercion_to_unit` is false, `ConeLambdaArgumentConstraintPositionWithCoercionToUnit`
    /// otherwise (then `return_expression` may be absent).
    LambdaArgument { anonymous_function: ElementRef, return_expression: Option<ElementRef>, with_coercion_to_unit: bool },
    /// `DelegatedPropertyConstraintPosition`.
    DelegatedProperty { top_level_call: ElementRef },
    /// `IncorporationConstraintPosition`.
    Incorporation(IncorporationConstraintPosition),
    /// `BuilderInferencePosition`.
    BuilderInference,
    /// `ProvideDelegateFixationPosition`.
    ProvideDelegateFixation,
    /// `ThrowableUpperBoundAllowingToFixIntoIt`.
    ThrowableUpperBoundAllowingToFixIntoIt,
    /// `SimpleConstraintSystemConstraintPosition`.
    SimpleConstraintSystem,
}

impl ConstraintPosition {
    /// `this is OnlyInputTypeConstraintPosition`.
    pub fn is_only_input_type(&self) -> bool {
        match self {
            ConstraintPosition::ExplicitTypeParameter { .. }
            | ConstraintPosition::InjectedAnotherStubType { .. }
            | ConstraintPosition::BuilderInferenceSubstitution { .. }
            | ConstraintPosition::ExpectedType
            | ConstraintPosition::CallableReference { .. }
            | ConstraintPosition::Receiver { .. }
            | ConstraintPosition::RegularArgument { .. } => true,
            ConstraintPosition::LambdaArgument { with_coercion_to_unit, .. } => !with_coercion_to_unit,
            _ => false,
        }
    }

    /// `this is DeclaredUpperBoundConstraintPosition<*>`.
    #[inline]
    pub fn is_declared_upper_bound(&self) -> bool {
        matches!(self, ConstraintPosition::DeclaredUpperBound)
    }

    /// `this is ExpectedTypeConstraintPosition<*>`.
    #[inline]
    pub fn is_expected_type(&self) -> bool {
        matches!(self, ConstraintPosition::ExpectedType)
    }

    /// `this is ReceiverConstraintPosition<*>`.
    #[inline]
    pub fn is_receiver(&self) -> bool {
        matches!(self, ConstraintPosition::Receiver { .. })
    }

    /// `(this as? FixVariableConstraintPosition<*>)?.variable`.
    #[inline]
    pub fn fix_variable(&self) -> Option<TypeVarId> {
        match self {
            ConstraintPosition::FixVariable { variable } => Some(*variable),
            _ => None,
        }
    }

    /// `this is ArgumentConstraintPosition<*>`.
    pub fn is_argument(&self) -> bool {
        matches!(self, ConstraintPosition::RegularArgument { .. } | ConstraintPosition::LambdaArgument { .. })
    }
}

impl fmt::Debug for ConstraintPosition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConstraintPosition::ExplicitTypeParameter { type_argument } => write!(f, "TypeParameter {:?}", type_argument),
            ConstraintPosition::InjectedAnotherStubType { builder_inference_lambda } => {
                write!(f, "Injected from {:?} builder inference call", builder_inference_lambda)
            }
            ConstraintPosition::BuilderInferenceSubstitution { builder_inference_lambda, initial_constraint, .. } => {
                write!(f, "Incorporated builder inference constraint {:?} into {:?} call", initial_constraint, builder_inference_lambda)
            }
            ConstraintPosition::ExpectedType => write!(f, "ExpectedType for some call"),
            ConstraintPosition::DeclaredUpperBound => write!(f, "DeclaredUpperBound"),
            ConstraintPosition::CallableReference { call } => write!(f, "Callable reference {:?}", call),
            ConstraintPosition::Receiver { receiver } => write!(f, "Receiver {:?}", receiver),
            ConstraintPosition::SemiFixVariable { variable } => write!(f, "Fix variable {}", variable.data().debug_name.as_str()),
            ConstraintPosition::FixVariable { variable } => write!(f, "Fix variable {}", variable.data().debug_name.as_str()),
            ConstraintPosition::KnownTypeParameter { type_argument } => write!(f, "TypeArgument {:?}", type_argument),
            ConstraintPosition::RegularArgument { argument } => write!(f, "Argument {:?}", argument),
            ConstraintPosition::LambdaArgument { .. } => write!(f, "LambdaArgument"),
            ConstraintPosition::DelegatedProperty { top_level_call } => {
                write!(f, "Constraint from call {:?} for delegated property", top_level_call)
            }
            ConstraintPosition::Incorporation(p) => write!(f, "{:?}", p),
            ConstraintPosition::BuilderInference => write!(f, "For builder inference call"),
            ConstraintPosition::ProvideDelegateFixation => write!(f, "ProvideDelegateFixationPosition"),
            ConstraintPosition::ThrowableUpperBoundAllowingToFixIntoIt => write!(f, "ThrowableUpperBoundAllowingToFixIntoIt"),
            ConstraintPosition::SimpleConstraintSystem => write!(f, "SimpleConstraintSystemConstraintPosition"),
        }
    }
}

/// `IncorporationConstraintPosition` (a data class whose `initialConstraint` compares by
/// identity).
#[derive(Clone)]
pub struct IncorporationConstraintPosition {
    pub initial_constraint: InitialConstraintRef,
    pub is_from_declared_upper_bound: bool,
}

impl IncorporationConstraintPosition {
    pub fn new(initial_constraint: InitialConstraintRef) -> Self {
        IncorporationConstraintPosition { initial_constraint, is_from_declared_upper_bound: false }
    }

    /// `from`: the position of the initial constraint.
    #[inline]
    pub fn from(&self) -> &ConstraintPosition {
        &self.initial_constraint.position
    }
}

impl PartialEq for IncorporationConstraintPosition {
    fn eq(&self, other: &Self) -> bool {
        std::rc::Rc::ptr_eq(&self.initial_constraint, &other.initial_constraint) && self.is_from_declared_upper_bound == other.is_from_declared_upper_bound
    }
}

impl fmt::Debug for IncorporationConstraintPosition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Incorporate {:?} from position {:?}", self.initial_constraint, self.from())
    }
}

// ------------------------------------------------ Errors ------------------------------------------------

/// `CandidateApplicability` (declaration order is the upstream `Comparable` order).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum CandidateApplicability {
    K1ResolvedToSamWithVararg,
    Hidden,
    K2Unsupported,
    InapplicableWrongReceiver,
    InapplicableArgumentsMappingError,
    Inapplicable,
    K2NoCompanionObject,
    K1ImpossibleToGenerate,
    K1RuntimeError,
    K2VisibilityError,
    UnsafeCall,
    UnstableSmartcast,
    ConventionError,
    ResolvedLowPriority,
    K2NotFunctionAsOperator,
    ResolvedNeedPreserveCompatibility,
    K2SyntheticResolved,
    ResolvedWithError,
    Resolved,
}

impl CandidateApplicability {
    /// `isSuccess`.
    pub fn is_success(self) -> bool {
        self >= CandidateApplicability::ResolvedLowPriority && self != CandidateApplicability::ResolvedWithError
    }

    /// `shouldStopResolve`.
    pub fn should_stop_resolve(self) -> bool {
        self >= CandidateApplicability::K2SyntheticResolved
    }
}

/// `ConstraintSystemError` subclasses used by K2.
#[derive(Clone, Debug)]
pub enum ConstraintSystemError {
    /// `NewConstraintError`.
    NewConstraintError { lower_type: TypeId, upper_type: TypeId, position: IncorporationConstraintPosition },
    /// `NewConstraintWarning`.
    NewConstraintWarning { lower_type: TypeId, upper_type: TypeId, position: IncorporationConstraintPosition },
    /// `CapturedTypeFromSubtyping`.
    CapturedTypeFromSubtyping { type_variable: TypeVarId, constraint_type: TypeId, position: ConstraintPosition },
    /// `NotEnoughInformationForTypeParameter` (`resolvedAtom` is a FIR statement).
    NotEnoughInformationForTypeParameter {
        type_variable: TypeVarId,
        resolved_atom: ElementRef,
        could_be_resolved_with_unrestricted_builder_inference: bool,
    },
    /// `InferredIntoDeclaredUpperBounds`.
    InferredIntoDeclaredUpperBounds { type_variable: TypeVarId },
    /// `ConstrainingTypeIsError`.
    ConstrainingTypeIsError { type_variable: TypeVarId, constraint_type: TypeId, position: IncorporationConstraintPosition },
    /// `InferredEmptyIntersectionError` (`is_error`) / `InferredEmptyIntersectionWarning`.
    InferredEmptyIntersection {
        is_error: bool,
        incompatible_types: Vec<TypeId>,
        causing_types: Vec<TypeId>,
        type_variable: TypeVarId,
        kind: EmptyIntersectionTypeKind,
    },
    /// `OnlyInputTypesDiagnostic`.
    OnlyInputTypesDiagnostic { type_variable: TypeVarId },
    /// `AnonymousFunctionBasedMultiLambdaBuilderInferenceRestriction`.
    MultiLambdaBuilderInferenceRestriction { anonymous: ElementRef, type_parameter: TypeParamId },
}

impl ConstraintSystemError {
    /// `ConstraintSystemError.applicability`.
    pub fn applicability(&self) -> CandidateApplicability {
        use CandidateApplicability as A;
        match self {
            ConstraintSystemError::NewConstraintError { position, .. } => {
                if position.from().is_receiver() {
                    A::InapplicableWrongReceiver
                } else {
                    A::Inapplicable
                }
            }
            ConstraintSystemError::NewConstraintWarning { .. } => A::Resolved,
            ConstraintSystemError::CapturedTypeFromSubtyping { .. } => A::Inapplicable,
            ConstraintSystemError::NotEnoughInformationForTypeParameter { .. } => A::Inapplicable,
            ConstraintSystemError::InferredIntoDeclaredUpperBounds { .. } => A::Resolved,
            ConstraintSystemError::ConstrainingTypeIsError { .. } => A::Inapplicable,
            ConstraintSystemError::InferredEmptyIntersection { is_error, .. } => {
                if *is_error {
                    A::Inapplicable
                } else {
                    A::Resolved
                }
            }
            ConstraintSystemError::OnlyInputTypesDiagnostic { .. } => A::Inapplicable,
            ConstraintSystemError::MultiLambdaBuilderInferenceRestriction { .. } => A::ResolvedWithError,
        }
    }

    /// `this is InferredEmptyIntersection`.
    pub fn is_inferred_empty_intersection(&self) -> bool {
        matches!(self, ConstraintSystemError::InferredEmptyIntersection { .. })
    }

    /// `NewConstraintError.transformToWarning()`.
    pub fn transform_to_warning(&self) -> Option<ConstraintSystemError> {
        match self {
            ConstraintSystemError::NewConstraintError { lower_type, upper_type, position } => {
                Some(ConstraintSystemError::NewConstraintWarning { lower_type: *lower_type, upper_type: *upper_type, position: position.clone() })
            }
            _ => None,
        }
    }
}
