//! The cone type system: a port of FIR's `ConeTypeContext`/`ConeInferenceContext`, the
//! `AbstractTypeChecker`, substitution, capturing, intersection, common supertype calculation
//! and type approximation.
//!
//! Module map (upstream file → module):
//! - fir/semantics.api .../types/ConeTypeContext.kt, ConeInferenceContext.kt,
//!   core/compiler.common .../types/model/TypeSystemContext.kt → `context`
//! - fir/semantics.api .../types/TypeUtils.kt, fir/cones .../types/ConeTypeUtils.kt,
//!   ConeBuiltinTypeUtils.kt, resolve/TypeExpansionUtils.kt → `type_utils`
//! - fir/cones .../types/ConeAttributes.kt, CompilerConeAttributes.kt → `attrs`
//! - core/compiler.common .../types/AbstractTypeChecker.kt, fir .../ConeTypePreparator.kt → `checker`
//! - core/compiler.common .../types/AbstractStrictEqualityTypeChecker.kt → `strict_equality`
//! - fir .../resolve/substitution/*.kt, fir/cones .../ConeSubstitutor.kt → `substitution`
//! - fir/semantics.api .../types/TypeUtils.kt (capturing part) → `capturing`
//! - fir/semantics.api .../types/ConeTypeIntersector.kt → `intersector`
//! - fir/tree .../types/ConeIntegerLiteralTypeImpl.kt, ConeIntegerLiteralIntersector.kt → `integer_literals`
//! - fir/semantics.api .../types/FirCorrespondingSupertypesCache.kt → `supertypes_cache`
//! - resolution.common .../resolve/calls/NewCommonSuperTypeCalculator.kt → `common_supertype`
//! - resolution.common .../types/AbstractTypeApproximator.kt, TypeApproximatorConfiguration.kt,
//!   fir/semantics.api .../types/ConeTypeApproximator.kt → `approximator`
//! - core/compiler.common .../resolve/checkers/EmptyIntersectionTypeChecker.kt,
//!   .../types/EmptyIntersectionTypeKind.kt → `empty_intersection`
//! - fir/semantics.api .../types/ConeInferenceContext.kt (inference-only members, erasure for the
//!   empty intersection check) → `inference_context`
//!
//! Classifier facts come from the symbol layer through `env::TypeEnv`.

pub mod approximator;
pub mod attrs;
pub mod capturing;
pub mod checker;
pub mod common_supertype;
pub mod context;
pub mod empty_intersection;
pub mod env;
pub mod inference_context;
pub mod integer_literals;
pub mod intersector;
pub mod strict_equality;
pub mod substitution;
pub mod supertypes_cache;
pub mod type_utils;

#[cfg(test)]
mod tests;

pub use checker::{AbstractNullabilityChecker, AbstractTypeChecker, NoHooks, TypeCheckerHooks, TypeCheckerState};
pub use context::{TypeConstructor, TypeContext};
pub use env::{ClassInfo, LanguageFeature, LanguageVersion, TypeEnv};
