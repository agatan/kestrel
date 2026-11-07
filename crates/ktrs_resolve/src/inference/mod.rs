//! Type inference: the constraint system and its completion.
//!
//! A port of the model-agnostic inference of compiler/resolution.common/src/org/jetbrains/kotlin/
//! resolve/calls/inference/** plus FIR's concrete pieces from compiler/fir/resolve/src/org/
//! jetbrains/kotlin/fir/resolve/inference/ (Kotlin project, Apache-2.0).
//!
//! Module map (upstream file → module):
//! - inference/model/ConstraintStorage.kt (`Constraint`, `ConstraintKind`, `InitialConstraint`,
//!   `checkConstraint`) → `model::constraint`
//! - inference/model/ConstraintPositionAndErrors.kt, fir .../inference/model/FirConstraintPositionAndErrors.kt,
//!   calls/tower/CandidateApplicability.kt → `model::position`
//! - inference/model/MutableConstraintStorage.kt (+ `ConstraintStorage`) → `model::storage`
//! - inference/model/NewConstraintSystemImpl.kt, inference/ConstraintSystemBuilder.kt,
//!   inference/NewConstraintSystem.kt → `model::system`
//! - inference/components/ConstraintInjector.kt, TypeCheckerStateForConstraintSystem.kt → `injector`
//! - inference/components/ConstraintIncorporator.kt → `incorporator`
//! - inference/components/TrivialConstraintTypeInferenceOracle.kt → `oracle`
//! - inference/InferenceUtils.kt (+ top-level functions of VariableFixationFinder.kt) → `utils`
//! - fir .../inference/InferenceComponents.kt, ConeConstraintSystemUtilContext.kt (type variable
//!   part), inference/components/ConstraintSystemUtilContext.kt, fir ConeTypeVariables.kt → `components`
//! - inference/components/ResultTypeResolver.kt, TypeVariableDirectionCalculator.kt → `result_type_resolver`
//! - inference/components/TypeVariableDependencyInformationProvider.kt → `dependency_provider`
//! - inference/components/VariableFixationFinder.kt, LegacyVariableReadinessCalculator.kt → `fixation_finder`
//! - calls/model/PostponedResolvedAtomMarker.kt, ConstraintSystemUtilContext.kt (atom part) → `postponed`
//! - inference/components/PostponedArgumentInputTypesResolver.kt → `postponed_input_types`
//! - inference/components/ConstraintSystemCompletionContext.kt, ConstraintSystemCompletionMode.kt → `completion`
//! - fir .../inference/ConstraintSystemCompleter.kt → `completer`
//!
//! `NewTypeSubstitutor` is FIR's `ConeTypeSubstitutorByTypeConstructor`
//! (`ktrs_sema::typesystem::substitution`); the empty intersection checker and the
//! inference-only type context members are in `ktrs_sema::typesystem::{empty_intersection,
//! inference_context}`.

pub mod completer;
pub mod completion;
pub mod components;
pub mod dependency_provider;
pub mod fixation_finder;
pub mod incorporator;
pub mod injector;
pub mod model;
pub mod oracle;
pub mod postponed;
pub mod postponed_input_types;
pub mod result_type_resolver;
pub mod utils;

#[cfg(test)]
mod tests;

pub use components::{InferenceComponents, InferenceFeatures};
pub use model::constraint::{Constraint, ConstraintKind, ConstraintRef, InitialConstraint};
pub use model::position::{CandidateApplicability, ConstraintPosition, ConstraintSystemError, ElementRef, IncorporationConstraintPosition};
pub use model::storage::{MutableConstraintStorage, MutableVariableWithConstraints};
pub use model::system::NewConstraintSystemImpl;
