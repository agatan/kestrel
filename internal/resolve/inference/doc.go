// Package inference ports the type inference of crates/kestrel_resolve/src/inference: the
// constraint system and its completion (compiler/resolution.common .../calls/inference/** plus
// FIR's concrete pieces of compiler/fir/resolve .../resolve/inference, Kotlin project,
// Apache-2.0).
//
// # Module map (upstream file → Go file)
//
//   - model/ConstraintStorage.kt (Constraint, ConstraintKind, InitialConstraint,
//     checkConstraint) → constraint.go
//   - model/ConstraintPositionAndErrors.kt, FirConstraintPositionAndErrors.kt,
//     CandidateApplicability.kt → position.go
//   - model/MutableConstraintStorage.kt → storage.go
//   - model/NewConstraintSystemImpl.kt, ConstraintSystemBuilder.kt → system.go
//   - components/ConstraintInjector.kt, TypeCheckerStateForConstraintSystem.kt → injector.go
//   - components/ConstraintIncorporator.kt → incorporator.go
//   - components/TrivialConstraintTypeInferenceOracle.kt → oracle.go
//   - InferenceUtils.kt (+ top-level functions of VariableFixationFinder.kt) → utils.go
//   - InferenceComponents.kt, ConeConstraintSystemUtilContext.kt (type variables) → components.go
//   - components/ResultTypeResolver.kt, TypeVariableDirectionCalculator.kt → resulttype.go
//   - components/TypeVariableDependencyInformationProvider.kt → dependencies.go
//   - components/VariableFixationFinder.kt → fixation.go
//   - PostponedResolvedAtomMarker.kt → postponed.go
//   - components/PostponedArgumentInputTypesResolver.kt → postponedinput.go
//   - ConstraintSystemCompletionContext.kt, ConstraintSystemCompletionMode.kt,
//     ConstraintSystemCompleter.kt → completer.go
//
// Identity: upstream compares constraints, initial constraints and errors by reference in
// several places; here they are pointers compared with ==.
package inference
