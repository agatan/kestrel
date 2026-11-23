//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/candidate/{Candidate,
//! CandidateCollector, CheckerSink}.kt and compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/
//! resolve/calls/ResolutionDiagnostic.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.
//!
//! A candidate is shared (`Rc`): atoms of outer calls and postponed atoms refer to it, and its
//! state is updated by resolution stages and completion through `&Candidate` (interior
//! mutability), like the mutable upstream object.

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::rc::Rc;

use ktrs_sema::name::Name;
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassSymbol, Signature, ValueParam};
use ktrs_sema::typesystem::empty_intersection::EmptyIntersectionTypeKind;
use ktrs_sema::typesystem::substitution::ConeSubstitutor;
use ktrs_sema::types::{TypeId, TypeParamId, TypeVarId};

use crate::inference::model::position::{CandidateApplicability, ConstraintSystemError};
use crate::inference::model::system::NewConstraintSystemImpl;
use crate::member_scopes::ScopeRef;

use super::atoms::{AtomRef, PostponedAtom};
use super::call_info::CallInfo;
use super::tower::group::TowerGroup;
use super::ExprRef;

pub type CandidateRef = Rc<Candidate>;

/// The symbol of a candidate (`FirBasedSymbol<*>`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CandidateSymbol {
    Callable(CallableSymbol),
    /// Classifiers found by name in variable position (objects, companions, classes).
    Class(ClassSymbol),
    TypeParameter(TypeParamId),
    /// `FirErrorFunctionSymbol` of an error candidate.
    ErrorFunction,
    /// `FirErrorPropertySymbol` of an error candidate.
    ErrorProperty,
}

impl CandidateSymbol {
    pub fn callable(self) -> Option<CallableSymbol> {
        match self {
            CandidateSymbol::Callable(c) => Some(c),
            _ => None,
        }
    }

    /// `symbol is FirFunctionSymbol` (functions, constructors, accessors, anonymous functions).
    pub fn is_function(self) -> bool {
        matches!(self, CandidateSymbol::Callable(c) if matches!(c.kind(), CallableKind::Function | CallableKind::Constructor | CallableKind::PropertyAccessor | CallableKind::AnonymousFunction))
            || self == CandidateSymbol::ErrorFunction
    }

    /// `symbol is FirVariableSymbol`.
    pub fn is_variable(self) -> bool {
        matches!(self, CandidateSymbol::Callable(c) if matches!(c.kind(), CallableKind::Property | CallableKind::Field | CallableKind::EnumEntry | CallableKind::LocalVariable | CallableKind::ValueParameter | CallableKind::SyntheticProperty))
            || self == CandidateSymbol::ErrorProperty
    }
}

/// `ExplicitReceiverKind`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ExplicitReceiverKind {
    NoExplicitReceiver,
    DispatchReceiver,
    ExtensionReceiver,
    BothReceivers,
}

/// A parameter of the candidate's function (`FirValueParameter`): an index into
/// `Signature::value_parameters` or `Signature::context_parameters`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ParamRef {
    Value(u32),
    Context(u32),
}

impl ParamRef {
    pub fn get(self, signature: &Signature) -> &ValueParam {
        match self {
            ParamRef::Value(i) => &signature.value_parameters[i as usize],
            ParamRef::Context(i) => &signature.context_parameters[i as usize],
        }
    }
}

/// The scope a candidate came from (`originScope`).
#[derive(Clone, Copy)]
pub enum OriginScope {
    /// A `FirTypeScope` (member scopes of receivers): overridden members are known.
    Type(ScopeRef),
    /// A local scope.
    Local,
    /// An importing/package scope (`FirDefaultStarImportingScope` for `is_default_star`).
    Importing { is_default_star: bool },
    /// Static / nested classifier / other scopes.
    Other,
}

impl OriginScope {
    pub fn type_scope(self) -> Option<ScopeRef> {
        match self {
            OriginScope::Type(s) => Some(s),
            _ => None,
        }
    }
}

/// `TypeArgumentMapping`.
#[derive(Clone, Debug, Default)]
pub enum TypeArgumentMapping {
    #[default]
    NoExplicitArguments,
    /// `Mapped(arguments)`: the explicit type arguments (`None` for placeholders).
    Mapped(Vec<super::call_info::TypeArgument>),
}

/// `SamConversionInfo` of an argument.
#[derive(Clone, Copy, Debug)]
pub struct SamConversionInfo {
    pub function_type: TypeId,
    pub sam_type: TypeId,
}

/// `Candidate.FunctionConversionDescription`.
#[derive(Clone, Copy, Debug)]
pub struct FunctionConversionDescription {
    pub is_from_simple_to_custom: bool,
    pub is_for_unit_coercion: bool,
    pub expected_type: TypeId,
    pub original_argument_as_function_type: TypeId,
}

/// `CallableReferenceAdaptation`.
#[derive(Clone, Debug)]
pub struct CallableReferenceAdaptation {
    pub argument_types: Vec<TypeId>,
    pub coercion_strategy_is_coerce_to_unit: bool,
    pub defaults: usize,
    /// `mappedArguments` as (parameter, kind).
    pub mapped_arguments: Vec<(ParamRef, ResolvedCallArgumentKind)>,
    /// `CallableReferenceConversionStrategy.CustomConversion(kind)`: the function kind a
    /// non-suspend reference is converted to.
    pub suspend_conversion: Option<ktrs_sema::standard::FunctionTypeKind>,
}

/// `ResolvedCallArgument` kinds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResolvedCallArgumentKind {
    Default,
    Simple,
    Vararg(usize),
}

/// `ResolutionDiagnostic` subclasses.
#[derive(Clone, Debug)]
pub enum ResolutionDiagnostic {
    MixingNamedAndPositionArguments { argument: AtomRef },
    InferredEmptyIntersection { incompatible_types: Vec<TypeId>, causing_types: Vec<TypeId>, type_variable: TypeVarId, kind: EmptyIntersectionTypeKind, is_error: bool },
    TooManyArguments { argument: AtomRef, function: CallableSymbol },
    NamedArgumentNotAllowed { argument: AtomRef, function: CallableSymbol, forbidden_target: ForbiddenNamedArgumentsTarget },
    ArgumentPassedTwice { argument: AtomRef },
    VarargArgumentOutsideParentheses { argument: AtomRef, parameter: ParamRef },
    NonVarargSpread { argument: AtomRef },
    NoValueForParameter { parameter: ParamRef, function: CallableSymbol },
    NameNotFound { argument: AtomRef, function: CallableSymbol },
    NameForAmbiguousParameter { argument: AtomRef },
    InapplicableCandidate,
    WrongNumberOfTypeArguments { desired_count: usize, symbol: CandidateSymbol },
    UnsuccessfulCallableReferenceArgument,
    ErrorTypeInArguments,
    HiddenCandidate,
    VisibilityError,
    ResolvedWithLowPriority,
    ResolvedWithSynthetic,
    InapplicableWrongReceiver { expected_type: Option<TypeId>, actual_type: Option<TypeId> },
    InapplicableCompanionExtensionReceiver { expected_type: TypeId, actual_type: TypeId },
    ReceiverIsNotAClass,
    NoCompanionObject,
    InvokeReceiverNoCompanionObject,
    InvokeOnHiddenCompanionObject,
    InapplicableUnsafeReceiver { actual_type: TypeId },
    LowerPriorityToPreserveCompatibility,
    LowerPriorityForDynamic,
    LowerPriorityForNumericClassConversion,
    CandidateChosenUsingOverloadResolutionByLambdaAnnotation,
    UnstableSmartCast { argument: ExprRef, target_type: TypeId, is_cast_to_not_null: bool, is_implicit_invoke_receiver: bool },
    ArgumentTypeMismatch {
        expected_type: TypeId,
        actual_type: TypeId,
        argument: AtomRef,
        is_mismatch_due_to_nullability: bool,
        anonymous_function_if_return_expression: Option<ExprRef>,
        system_had_contradiction: bool,
    },
    /// `lambda_type`: the lambda's `typeRef` after completion (its function type returning Unit).
    UnitReturnTypeLambdaContradictsExpectedType { lambda: ExprRef, lambda_type: TypeId, whole_lambda_expected_type: TypeId },
    NullForNotNullType { argument: AtomRef, expected_type: TypeId },
    ManyLambdaExpressionArguments { argument: AtomRef },
    InfixCallOfNonInfixFunction { function: CallableSymbol },
    OperatorCallOfNonOperatorFunction { function: CallableSymbol },
    OperatorCallOfConstructor { constructor: CallableSymbol },
    InferenceError(Rc<ConstraintSystemError>),
    Unsupported { message: String },
    NotFunctionAsOperator { symbol: CandidateSymbol },
    DslScopeViolation { callee: CandidateSymbol },
    ReceiverShadowedByContextParameter { callee: CandidateSymbol, is_dispatch_of_member_extension: bool, compatible_context_parameters: Vec<CallableSymbol> },
    NoReceiverAllowed,
    NoContextArgument { parameter: ParamRef },
    UnsupportedContextualDeclarationCall,
    AmbiguousContextArgument { parameter: ParamRef },
    ResolutionResultOverridesOtherToPreserveCompatibility,
    AdaptedCallableReferenceIsUsedWithReflection,
    TypeParameterAsExpression,
    TypeVariableAsExplicitReceiver { explicit_receiver: ExprRef, type_parameter: TypeParamId },
    CallToDeprecatedOverrideOfHidden,
    MissingInnerClassConstructorReceiver { class: ClassSymbol },
    ImplicitPropertyTypeMakesBehaviorOrderDependant { symbol: CallableSymbol },
    InaccessibleOuterClassReceiver { class: ClassSymbol },
    InaccessibleFromClassHeader,
    UnsupportedCompanionBlockMemberCall,
}

/// `ForbiddenNamedArgumentsTarget`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ForbiddenNamedArgumentsTarget {
    NonKotlinFunction,
    InvokeOnFunctionType,
    ExpectedClassMember,
    InteropFunction,
}

impl ForbiddenNamedArgumentsTarget {
    /// `toString()`: the description used in `NAMED_ARGUMENTS_NOT_ALLOWED`.
    pub fn description(self) -> &'static str {
        match self {
            ForbiddenNamedArgumentsTarget::NonKotlinFunction => "non-Kotlin functions",
            ForbiddenNamedArgumentsTarget::InvokeOnFunctionType => "function types",
            ForbiddenNamedArgumentsTarget::ExpectedClassMember => "members of expected classes",
            ForbiddenNamedArgumentsTarget::InteropFunction => "interop functions with ambiguous parameter names",
        }
    }
}

impl ResolutionDiagnostic {
    /// `FirInaccessibleReceiverExpression.toInaccessibleReceiverDiagnostic()` of an implicit
    /// receiver that produces an inapplicable candidate.
    pub fn of_inaccessible_receiver(value: &crate::tower_data::ImplicitValueRef) -> ResolutionDiagnostic {
        use crate::tower_data::{ImplicitBoundSymbol, ImplicitValueKind, InaccessibleReceiverKind};
        match (value.kind, value.bound_symbol) {
            (ImplicitValueKind::Inaccessible(InaccessibleReceiverKind::OuterClassOfNonInner), ImplicitBoundSymbol::Class(class)) => {
                ResolutionDiagnostic::InaccessibleOuterClassReceiver { class }
            }
            (ImplicitValueKind::Inaccessible(InaccessibleReceiverKind::ClassHeader), _) => ResolutionDiagnostic::InaccessibleFromClassHeader,
            (kind, bound) => panic!("not an inapplicable inaccessible receiver: {kind:?} {bound:?}"),
        }
    }

    /// `applicability`.
    pub fn applicability(&self) -> CandidateApplicability {
        use CandidateApplicability as A;
        use ResolutionDiagnostic as D;
        match self {
            D::MixingNamedAndPositionArguments { .. }
            | D::NamedArgumentNotAllowed { .. }
            | D::ArgumentPassedTwice { .. }
            | D::VarargArgumentOutsideParentheses { .. }
            | D::NonVarargSpread { .. }
            | D::InapplicableCandidate
            | D::WrongNumberOfTypeArguments { .. }
            | D::UnsuccessfulCallableReferenceArgument
            | D::ErrorTypeInArguments
            | D::UnitReturnTypeLambdaContradictsExpectedType { .. }
            | D::NullForNotNullType { .. }
            | D::NoReceiverAllowed
            | D::NoContextArgument { .. }
            | D::UnsupportedContextualDeclarationCall
            | D::AmbiguousContextArgument { .. }
            | D::TypeParameterAsExpression
            | D::MissingInnerClassConstructorReceiver { .. }
            | D::InaccessibleOuterClassReceiver { .. }
            | D::InaccessibleFromClassHeader
            | D::UnsupportedCompanionBlockMemberCall
            | D::InferredEmptyIntersection { .. } => A::Inapplicable,
            D::TooManyArguments { .. } | D::NoValueForParameter { .. } | D::NameNotFound { .. } | D::NameForAmbiguousParameter { .. } | D::ManyLambdaExpressionArguments { .. } => {
                A::InapplicableArgumentsMappingError
            }
            D::HiddenCandidate | D::InvokeOnHiddenCompanionObject => A::Hidden,
            D::VisibilityError => A::K2VisibilityError,
            D::ResolvedWithLowPriority | D::LowerPriorityForDynamic | D::LowerPriorityForNumericClassConversion => A::ResolvedLowPriority,
            D::ResolvedWithSynthetic => A::K2SyntheticResolved,
            D::InapplicableWrongReceiver { .. } | D::InapplicableCompanionExtensionReceiver { .. } | D::ReceiverIsNotAClass => A::InapplicableWrongReceiver,
            D::NoCompanionObject => A::K2NoCompanionObject,
            D::InvokeReceiverNoCompanionObject
            | D::CandidateChosenUsingOverloadResolutionByLambdaAnnotation
            | D::ResolutionResultOverridesOtherToPreserveCompatibility
            | D::CallToDeprecatedOverrideOfHidden
            | D::ImplicitPropertyTypeMakesBehaviorOrderDependant { .. } => A::Resolved,
            D::InapplicableUnsafeReceiver { .. } => A::UnsafeCall,
            D::LowerPriorityToPreserveCompatibility => A::ResolvedNeedPreserveCompatibility,
            D::UnstableSmartCast { .. } => A::UnstableSmartcast,
            D::ArgumentTypeMismatch { is_mismatch_due_to_nullability, .. } => {
                if *is_mismatch_due_to_nullability {
                    A::UnsafeCall
                } else {
                    A::Inapplicable
                }
            }
            D::InfixCallOfNonInfixFunction { .. } | D::OperatorCallOfNonOperatorFunction { .. } | D::OperatorCallOfConstructor { .. } => A::ConventionError,
            D::InferenceError(e) => e.applicability(),
            D::Unsupported { .. } => A::K2Unsupported,
            D::NotFunctionAsOperator { .. } => A::K2NotFunctionAsOperator,
            D::DslScopeViolation { .. } | D::ReceiverShadowedByContextParameter { .. } | D::AdaptedCallableReferenceIsUsedWithReflection | D::TypeVariableAsExplicitReceiver { .. } => {
                A::ResolvedWithError
            }
        }
    }

    pub fn is_success(&self) -> bool {
        self.applicability().is_success()
    }
}

/// `Collection<ResolutionDiagnostic>.allSuccessful`.
pub fn all_successful(diagnostics: &[ResolutionDiagnostic]) -> bool {
    diagnostics.iter().all(|d| d.is_success())
}

/// `Candidate`.
pub struct Candidate {
    symbol: Cell<CandidateSymbol>,
    dispatch_receiver: RefCell<Option<AtomRef>>,
    pub given_extension_receiver: Option<AtomRef>,
    pub explicit_receiver_kind: ExplicitReceiverKind,
    base_system: Rc<NewConstraintSystemImpl<'static>>,
    /// Boxed: the system is large and the candidate is moved around before it exists.
    system: RefCell<Option<Box<NewConstraintSystemImpl<'static>>>>,
    /// Shared with the other candidates of the call.
    pub call_info: Rc<CallInfo>,
    pub origin_scope: Option<OriginScope>,
    pub is_from_companion_object_type_scope: bool,
    pub is_from_original_type_in_presence_of_smart_cast: bool,
    pub session: &'static super::CallResolutionSession,

    substitutor: RefCell<Option<Rc<dyn ConeSubstitutor>>>,
    fresh_variables: RefCell<Vec<TypeVarId>>,

    pub resulting_type_for_callable_reference: Cell<Option<TypeId>>,
    /// The return type of the `FirErrorFunction` / `FirErrorProperty` of an error candidate
    /// (`createErrorCandidate`): `ConeErrorType(diagnostic)`.
    pub error_symbol_type: Cell<Option<TypeId>>,
    pub callable_reference_adaptation: RefCell<Option<CallableReferenceAdaptation>>,
    pub arguments_with_function_kind_conversion: RefCell<Vec<(ExprRef, FunctionConversionDescription)>>,
    pub sam_conversion_infos_of_arguments: RefCell<Vec<(ExprRef, SamConversionInfo)>>,
    pub arguments_with_numeric_class_conversion: RefCell<Vec<(ExprRef, TypeId)>>,

    arguments: RefCell<Option<Vec<AtomRef>>>,
    argument_mapping: RefCell<Option<Vec<(AtomRef, ParamRef)>>>,
    pub uses_coercion_to_unit_in_lambda: Cell<bool>,
    pub num_defaults: Cell<usize>,
    pub type_argument_mapping: RefCell<TypeArgumentMapping>,

    pub postponed_atoms: RefCell<Vec<Rc<PostponedAtom>>>,
    /// `postponedPCLACalls`.
    pub postponed_pcla_calls: RefCell<Vec<AtomRef>>,
    /// `lambdasAnalyzedWithPCLA`.
    pub lambdas_analyzed_with_pcla: RefCell<Vec<super::ExprRef>>,

    lowest_applicability: Cell<CandidateApplicability>,
    diagnostics: RefCell<Vec<ResolutionDiagnostic>>,

    chosen_extension_receiver: RefCell<Option<AtomRef>>,
    context_arguments: RefCell<Option<Vec<AtomRef>>>,
    pub expected_context_parameter_count_for_invoke: Cell<Option<usize>>,

    pub was_expected_type_added_as_equality_for_synthetic_call: Cell<bool>,
    pub has_visible_backing_field: Cell<bool>,
    pub passed_stages: Cell<usize>,
    sources_were_updated: Cell<bool>,
}

/// The constructor arguments of a [`Candidate`].
pub struct CandidateInit {
    pub symbol: CandidateSymbol,
    pub dispatch_receiver: Option<AtomRef>,
    pub given_extension_receiver: Option<AtomRef>,
    pub explicit_receiver_kind: ExplicitReceiverKind,
    pub base_system: Rc<NewConstraintSystemImpl<'static>>,
    /// Shared with the other candidates of the call.
    pub call_info: Rc<CallInfo>,
    pub origin_scope: Option<OriginScope>,
    pub is_from_companion_object_type_scope: bool,
    pub is_from_original_type_in_presence_of_smart_cast: bool,
    pub session: &'static super::CallResolutionSession,
}

impl Candidate {
    pub fn new(init: CandidateInit) -> CandidateRef {
        Rc::new(Candidate {
            symbol: Cell::new(init.symbol),
            chosen_extension_receiver: RefCell::new(init.given_extension_receiver.clone()),
            dispatch_receiver: RefCell::new(init.dispatch_receiver),
            given_extension_receiver: init.given_extension_receiver,
            explicit_receiver_kind: init.explicit_receiver_kind,
            base_system: init.base_system,
            system: RefCell::new(None),
            call_info: init.call_info,
            origin_scope: init.origin_scope,
            is_from_companion_object_type_scope: init.is_from_companion_object_type_scope,
            is_from_original_type_in_presence_of_smart_cast: init.is_from_original_type_in_presence_of_smart_cast,
            session: init.session,
            substitutor: RefCell::new(None),
            fresh_variables: RefCell::new(Vec::new()),
            resulting_type_for_callable_reference: Cell::new(None),
            error_symbol_type: Cell::new(None),
            callable_reference_adaptation: RefCell::new(None),
            arguments_with_function_kind_conversion: RefCell::new(Vec::new()),
            sam_conversion_infos_of_arguments: RefCell::new(Vec::new()),
            arguments_with_numeric_class_conversion: RefCell::new(Vec::new()),
            arguments: RefCell::new(None),
            argument_mapping: RefCell::new(None),
            uses_coercion_to_unit_in_lambda: Cell::new(false),
            num_defaults: Cell::new(0),
            type_argument_mapping: RefCell::new(TypeArgumentMapping::NoExplicitArguments),
            postponed_atoms: RefCell::new(Vec::new()),
            postponed_pcla_calls: RefCell::new(Vec::new()),
            lambdas_analyzed_with_pcla: RefCell::new(Vec::new()),
            lowest_applicability: Cell::new(CandidateApplicability::Resolved),
            diagnostics: RefCell::new(Vec::new()),
            context_arguments: RefCell::new(None),
            expected_context_parameter_count_for_invoke: Cell::new(None),
            was_expected_type_added_as_equality_for_synthetic_call: Cell::new(false),
            has_visible_backing_field: Cell::new(false),
            passed_stages: Cell::new(0),
            sources_were_updated: Cell::new(false),
        })
    }

    // -------------------------------------------------------------------- symbol

    #[inline]
    pub fn symbol(&self) -> CandidateSymbol {
        self.symbol.get()
    }

    /// `updateSymbol` (`@UpdatingCandidateInvariants`).
    pub fn update_symbol(&self, symbol: CandidateSymbol) {
        self.symbol.set(symbol);
    }

    // -------------------------------------------------------------------- constraint system

    fn ensure_system(&self) {
        if self.system.borrow().is_some() {
            return;
        }
        let mut system = self.session.inference.create_constraint_system();
        // Inference sessions (PCLA, delegates) do not provide a base system yet.
        system.set_base_system(self.base_system.storage());
        *self.system.borrow_mut() = Some(Box::new(system));
    }

    /// `system` (created lazily from the base system).
    pub fn system(&self) -> RefMut<'_, NewConstraintSystemImpl<'static>> {
        self.ensure_system();
        RefMut::map(self.system.borrow_mut(), |s| &mut **s.as_mut().expect("system"))
    }

    /// Read access to `system`.
    pub fn system_ref(&self) -> Ref<'_, NewConstraintSystemImpl<'static>> {
        self.ensure_system();
        Ref::map(self.system.borrow(), |s| &**s.as_ref().expect("system"))
    }

    /// Creates the system with the storage of an inference session as base
    /// (`baseConstraintStorageForCandidate` != null): `setBaseSystem(sessionBase)` +
    /// `addOtherSystem(baseSystem)`.
    pub fn init_system_with_session_base(&self, session_base: &crate::inference::MutableConstraintStorage) {
        assert!(self.system.borrow().is_none(), "system already created");
        let mut system = self.session.inference.create_constraint_system();
        system.set_base_system(session_base);
        system.add_other_system(self.base_system.storage());
        *self.system.borrow_mut() = Some(Box::new(system));
    }

    /// Takes the system out of the candidate (completion works on it outside the `RefCell`).
    pub fn take_system(&self) -> Box<NewConstraintSystemImpl<'static>> {
        self.ensure_system();
        self.system.borrow_mut().take().expect("system")
    }

    /// Takes the system out if it was created.
    pub fn take_system_if_present(&self) -> Option<Box<NewConstraintSystemImpl<'static>>> {
        self.system.borrow_mut().take()
    }

    /// Puts back a system taken with [`Candidate::take_system`].
    pub fn put_system(&self, system: Box<NewConstraintSystemImpl<'static>>) {
        let mut slot = self.system.borrow_mut();
        assert!(slot.is_none(), "system of the candidate is already present");
        *slot = Some(system);
    }

    /// Whether `system` was created (`systemInitialized`).
    pub fn system_initialized(&self) -> bool {
        self.system.borrow().is_some()
    }

    /// `usedOuterCs`.
    pub fn used_outer_cs(&self) -> bool {
        self.system_ref().uses_outer_cs()
    }

    /// `errors`.
    pub fn errors(&self) -> Vec<Rc<ConstraintSystemError>> {
        let mut e: Vec<Rc<ConstraintSystemError>> = self.system_ref().errors().to_vec();
        for d in self.diagnostics.borrow().iter() {
            if let ResolutionDiagnostic::InferenceError(c) = d {
                e.push(c.clone());
            }
        }
        e
    }

    // -------------------------------------------------------------------- substitutor

    /// `substitutor` (from declared type parameters to the fresh type variables).
    pub fn substitutor(&self) -> Rc<dyn ConeSubstitutor> {
        self.substitutor.borrow().clone().expect("substitutor is not initialized yet")
    }

    pub fn substitutor_initialized(&self) -> bool {
        self.substitutor.borrow().is_some()
    }

    /// `freshVariables`.
    pub fn fresh_variables(&self) -> Ref<'_, Vec<TypeVarId>> {
        self.fresh_variables.borrow()
    }

    /// `initializeSubstitutorAndVariables`.
    pub fn initialize_substitutor_and_variables(&self, substitutor: Rc<dyn ConeSubstitutor>, fresh_variables: Vec<TypeVarId>) {
        *self.substitutor.borrow_mut() = Some(substitutor);
        *self.fresh_variables.borrow_mut() = fresh_variables;
    }

    /// `updateSubstitutor`.
    pub fn update_substitutor(&self, substitutor: Rc<dyn ConeSubstitutor>) {
        *self.substitutor.borrow_mut() = Some(substitutor);
    }

    // -------------------------------------------------------------------- conversions

    /// `initializeCallableReferenceAdaptation`.
    pub fn initialize_callable_reference_adaptation(&self, adaptation: Option<CallableReferenceAdaptation>, resulting_type: TypeId) {
        assert!(self.callable_reference_adaptation.borrow().is_none(), "callableReferenceAdaptation already initialized");
        if let Some(a) = &adaptation {
            self.num_defaults.set(a.defaults);
        }
        *self.callable_reference_adaptation.borrow_mut() = adaptation;
        self.resulting_type_for_callable_reference.set(Some(resulting_type));
    }

    pub fn add_function_kind_conversion_of_argument(&self, e: ExprRef, d: FunctionConversionDescription) {
        let mut m = self.arguments_with_function_kind_conversion.borrow_mut();
        match m.iter_mut().find(|(x, _)| *x == e) {
            Some(slot) => slot.1 = d,
            None => m.push((e, d)),
        }
    }

    pub fn set_sam_conversion_of_argument(&self, e: ExprRef, info: SamConversionInfo) {
        let mut m = self.sam_conversion_infos_of_arguments.borrow_mut();
        match m.iter_mut().find(|(x, _)| *x == e) {
            Some(slot) => slot.1 = info,
            None => m.push((e, info)),
        }
    }

    pub fn mark_use_of_numeric_class_conversion(&self, e: ExprRef, expected_type: TypeId) {
        let mut m = self.arguments_with_numeric_class_conversion.borrow_mut();
        match m.iter_mut().find(|(x, _)| *x == e) {
            Some(slot) => slot.1 = expected_type,
            None => m.push((e, expected_type)),
        }
    }

    /// `usesSamConversion`.
    pub fn uses_sam_conversion(&self) -> bool {
        !self.sam_conversion_infos_of_arguments.borrow().is_empty()
    }

    /// `usesFunctionKindConversion`.
    pub fn uses_function_kind_conversion(&self) -> bool {
        !self.arguments_with_function_kind_conversion.borrow().is_empty() || self.callable_reference_adaptation.borrow().as_ref().is_some_and(|a| a.suspend_conversion.is_some())
    }

    /// `usesNumericClassConversion`.
    pub fn uses_numeric_class_conversion(&self) -> bool {
        !self.arguments_with_numeric_class_conversion.borrow().is_empty()
    }

    // -------------------------------------------------------------------- argument mapping

    /// `arguments`.
    pub fn arguments(&self) -> Ref<'_, Vec<AtomRef>> {
        Ref::map(self.arguments.borrow(), |a| a.as_ref().expect("Argument list is not initialized yet"))
    }

    /// `argumentMappingInitialized`.
    pub fn argument_mapping_initialized(&self) -> bool {
        self.argument_mapping.borrow().is_some()
    }

    /// `argumentMapping` (ordered by arguments as written).
    pub fn argument_mapping(&self) -> Ref<'_, Vec<(AtomRef, ParamRef)>> {
        Ref::map(self.argument_mapping.borrow(), |a| a.as_ref().expect("Argument mapping is not initialized yet"))
    }

    /// `initializeArgumentMapping`.
    pub fn initialize_argument_mapping(&self, arguments: Vec<AtomRef>, mapping: Vec<(AtomRef, ParamRef)>) {
        assert!(self.argument_mapping.borrow().is_none(), "Argument mapping already initialized");
        *self.argument_mapping.borrow_mut() = Some(mapping);
        *self.arguments.borrow_mut() = Some(arguments);
    }

    /// `updateArgumentMapping`.
    pub fn update_argument_mapping(&self, mapping: Vec<(AtomRef, ParamRef)>) {
        *self.argument_mapping.borrow_mut() = Some(mapping);
    }

    /// `replaceArgumentPrefix(newArgumentPrefix)`.
    pub fn replace_argument_prefix(&self, new_argument_prefix: Vec<AtomRef>) {
        let arguments = self.arguments().clone();
        let mapping = self.argument_mapping().clone();
        let n = new_argument_prefix.len();
        let mut new_mapping = Vec::with_capacity(mapping.len());
        for (old, new) in arguments.iter().zip(new_argument_prefix.iter()) {
            let p = mapping.iter().find(|(a, _)| Rc::ptr_eq(a, old)).map(|(_, p)| *p).expect("mapped prefix argument");
            new_mapping.push((new.clone(), p));
        }
        for argument in &arguments[n..] {
            if let Some((_, p)) = mapping.iter().find(|(a, _)| Rc::ptr_eq(a, argument)) {
                new_mapping.push((argument.clone(), *p));
            }
        }
        let new_arguments: Vec<AtomRef> = new_argument_prefix.into_iter().chain(arguments[n..].iter().cloned()).collect();
        *self.arguments.borrow_mut() = Some(new_arguments);
        *self.argument_mapping.borrow_mut() = Some(new_mapping);
    }

    // -------------------------------------------------------------------- postponed atoms

    pub fn add_postponed_atom(&self, atom: Rc<PostponedAtom>) {
        self.postponed_atoms.borrow_mut().push(atom);
    }

    // -------------------------------------------------------------------- applicability

    /// `lowestApplicability` / `applicability`.
    pub fn lowest_applicability(&self) -> CandidateApplicability {
        self.lowest_applicability.get()
    }

    pub fn diagnostics(&self) -> Ref<'_, Vec<ResolutionDiagnostic>> {
        self.diagnostics.borrow()
    }

    /// `addDiagnostic`.
    pub fn add_diagnostic(&self, diagnostic: ResolutionDiagnostic) {
        let a = diagnostic.applicability();
        self.diagnostics.borrow_mut().push(diagnostic);
        if a < self.lowest_applicability.get() {
            self.lowest_applicability.set(a);
        }
    }

    /// `isSuccessful`.
    pub fn is_successful(&self) -> bool {
        all_successful(&self.diagnostics.borrow()) && (!self.system_initialized() || !self.system().has_contradiction())
    }

    // -------------------------------------------------------------------- receivers

    /// `dispatchReceiver`.
    pub fn dispatch_receiver(&self) -> Option<AtomRef> {
        self.dispatch_receiver.borrow().clone()
    }

    pub fn set_dispatch_receiver(&self, r: Option<AtomRef>) {
        *self.dispatch_receiver.borrow_mut() = r;
    }

    /// `chosenExtensionReceiver`.
    pub fn chosen_extension_receiver(&self) -> Option<AtomRef> {
        self.chosen_extension_receiver.borrow().clone()
    }

    pub fn set_chosen_extension_receiver(&self, r: Option<AtomRef>) {
        *self.chosen_extension_receiver.borrow_mut() = r;
    }

    /// `contextArguments`.
    pub fn context_arguments(&self) -> Option<Vec<AtomRef>> {
        self.context_arguments.borrow().clone()
    }

    pub fn set_context_arguments(&self, a: Option<Vec<AtomRef>>) {
        *self.context_arguments.borrow_mut() = a;
    }

    /// `updateSourcesOfReceivers()`: implicit receivers get the call site source when the
    /// results are written; here only the one-shot contract is checked.
    pub fn update_sources_of_receivers(&self) {
        assert!(!self.sources_were_updated.get(), "sources of receivers updated twice");
        self.sources_were_updated.set(true);
    }

    pub fn mark_was_expected_type_added_as_equality_for_synthetic_call(&self) {
        self.was_expected_type_added_as_equality_for_synthetic_call.set(true);
    }

    // -------------------------------------------------------------------- symbol data

    /// The signature of a callable candidate (`fir.valueParameters`, receiver, context
    /// parameters).
    pub fn signature(&self) -> Option<&'static Signature> {
        self.symbol().callable().and_then(|c| c.data().signature.get())
    }

    /// `doesResolutionResultOverrideOtherToPreserveCompatibility()`.
    pub fn does_resolution_result_override_other_to_preserve_compatibility(&self) -> bool {
        self.diagnostics.borrow().iter().any(|d| matches!(d, ResolutionDiagnostic::ResolutionResultOverridesOtherToPreserveCompatibility))
    }
}

impl std::fmt::Debug for Candidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ok = if self.is_successful() { "OK" } else { "FAIL" };
        write!(f, "{ok}({}/{}): {:?}", self.passed_stages.get(), self.call_info.call_kind.resolution_sequence().len(), self.symbol())
    }
}

/// `CheckerSink` / `CheckerSinkImpl`: reports to the candidate; `yield_if_need` returns
/// `Err(Yield)` when the stage should stop (`stopOnFirstError && !candidate.isSuccessful`),
/// emulating the coroutine suspension of the stage runner.
pub struct CheckerSink<'c> {
    pub candidate: &'c Candidate,
    pub stop_on_first_error: bool,
}

/// The suspension of a resolution stage.
#[derive(Debug)]
pub struct Yield;

pub type StageResult = Result<(), Yield>;

impl CheckerSink<'_> {
    pub fn report_diagnostic(&self, d: ResolutionDiagnostic) {
        self.candidate.add_diagnostic(d);
    }

    /// `needYielding`.
    pub fn need_yielding(&self) -> bool {
        self.stop_on_first_error && !self.candidate.is_successful()
    }

    /// `yieldIfNeed()`.
    pub fn yield_if_need(&self) -> StageResult {
        if self.need_yielding() {
            Err(Yield)
        } else {
            Ok(())
        }
    }

    /// `yieldDiagnostic(d)`.
    pub fn yield_diagnostic(&self, d: ResolutionDiagnostic) -> StageResult {
        self.report_diagnostic(d);
        self.yield_if_need()
    }
}

/// `CandidateCollector`.
pub struct CandidateCollector {
    group_numbers: Vec<TowerGroup>,
    candidates: Vec<CandidateRef>,
    pub current_applicability: CandidateApplicability,
    best_group: TowerGroup,
    pub met_inapplicable_candidate: bool,
    pub forwarded_diagnostics: Vec<ResolutionDiagnostic>,
}

impl Default for CandidateCollector {
    fn default() -> Self {
        CandidateCollector::new()
    }
}

impl CandidateCollector {
    pub fn new() -> CandidateCollector {
        CandidateCollector {
            group_numbers: Vec::new(),
            candidates: Vec::new(),
            current_applicability: CandidateApplicability::Hidden,
            best_group: TowerGroup::last(),
            met_inapplicable_candidate: false,
            forwarded_diagnostics: Vec::new(),
        }
    }

    pub fn add_forwarded_diagnostic(&mut self, d: ResolutionDiagnostic) {
        self.forwarded_diagnostics.push(d);
    }

    /// `newDataSet()`.
    pub fn new_data_set(&mut self) {
        self.group_numbers.clear();
        self.candidates.clear();
        self.current_applicability = CandidateApplicability::Hidden;
        self.best_group = TowerGroup::last();
        self.forwarded_diagnostics.clear();
        self.met_inapplicable_candidate = false;
    }

    /// `consumeCandidate(group, candidate, context)` after the candidate was processed by the
    /// stage runner (`applicability`).
    pub fn consume_processed_candidate(&mut self, group: TowerGroup, candidate: CandidateRef, applicability: CandidateApplicability) -> CandidateApplicability {
        if applicability == CandidateApplicability::Inapplicable {
            self.met_inapplicable_candidate = true;
        }
        if applicability > self.current_applicability || (applicability == self.current_applicability && group < self.best_group) {
            if applicability >= CandidateApplicability::ResolvedLowPriority {
                self.drop_old_candidates();
            }
            if self.current_applicability == CandidateApplicability::ResolvedNeedPreserveCompatibility && applicability > self.current_applicability {
                candidate.add_diagnostic(ResolutionDiagnostic::ResolutionResultOverridesOtherToPreserveCompatibility);
            }
            self.current_applicability = applicability;
            self.best_group = group;
        }
        if (applicability == self.current_applicability && group == self.best_group) || self.current_applicability < CandidateApplicability::ResolvedLowPriority {
            self.candidates.push(candidate);
        }
        applicability
    }

    /// `bestCandidates()`.
    pub fn best_candidates(&self) -> &[CandidateRef] {
        &self.candidates
    }

    /// `shouldStopAtTheGroup(group)`.
    pub fn should_stop_at_the_group(&self, group: TowerGroup) -> bool {
        self.should_stop_resolve() && self.best_group < group
    }

    /// `dropOldCandidates()`.
    pub fn drop_old_candidates(&mut self) {
        self.candidates.clear();
    }

    /// `shouldStopResolve`.
    pub fn should_stop_resolve(&self) -> bool {
        self.current_applicability.should_stop_resolve()
    }

    /// `isSuccess`.
    pub fn is_success(&self) -> bool {
        self.current_applicability.is_success()
    }
}

/// `Name` of the candidate's symbol (for diagnostics).
pub fn candidate_name(symbol: CandidateSymbol) -> Option<Name> {
    match symbol {
        CandidateSymbol::Callable(c) => Some(c.name()),
        CandidateSymbol::Class(c) => Some(c.class_id().short_name()),
        CandidateSymbol::TypeParameter(p) => Some(p.name()),
        _ => None,
    }
}
