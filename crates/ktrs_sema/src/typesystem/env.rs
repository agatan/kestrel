//! The boundary between the type system and the symbol layer.
//!
//! Upstream, `ConeTypeContext` reaches classifier facts through `FirSession`
//! (`lookupTag.toSymbol(session)`, `symbol.fir.typeParameters`, `superConeTypes`,
//! `resolvedBounds`, `fullyExpandedType`, `languageVersionSettings`, the
//! `correspondingSupertypesCache` session component). `TypeEnv` is exactly that surface and
//! nothing more, so the symbol layer can implement it with lazy phase resolution.

use crate::hir::{ClassKind, Modality};
use crate::name::ClassId;
use crate::symbols::{ClassLikeKind, Status};
use crate::types::{TypeId, TypeParamId};

use super::supertypes_cache::CorrespondingSupertypesCache;

/// Classifier facts the type system needs about a class-like symbol.
#[derive(Clone, Copy, Debug)]
pub struct ClassInfo {
    pub like: ClassLikeKind,
    /// Resolved status (modality, `inner`, `value`, `expect`, ...).
    pub status: Status,
}

impl ClassInfo {
    pub fn class_kind(&self) -> Option<ClassKind> {
        match self.like {
            ClassLikeKind::Class(k) => Some(k),
            _ => None,
        }
    }
    pub fn modality(&self) -> Modality {
        self.status.modality
    }
}

/// Language features consulted by the ported algorithms (`LanguageVersionSettings`
/// `supportsFeature` calls). Only the features this module branches on are listed.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LanguageFeature {
    /// `ConeInferenceContext.supportsImprovedVarianceInCst` (NewCommonSuperTypeCalculator).
    ImprovedVarianceInCst,
    /// Intersection type fixes (`makeConeTypeDefinitelyNotNullOrNotNull`, capturing).
    FixesForIntersectionTypesIn25,
    /// `ConeTypeIntersector.removeIfNonSingleErrorOrInRelation`.
    ChangedIntersectionWithRecursiveCapturedType,
    /// `AbstractTypeApproximator.capturedTypeApproximationReworked`.
    CapturedTypeApproximationReworked,
    /// `ConeTypeApproximator.fastPathSkipApproximation`.
    AvoidApproximationOfRecursiveCapturedTypesWithNoReason,
    /// `ConeInferenceContext.lexicographicVariableReadinessCalculation`.
    LexicographicVariableReadinessCalculation,
}

/// Classifier lookups for the type system (the `FirSession` side of `ConeTypeContext`).
///
/// All returned slices live for the whole process (symbol data is arena-allocated).
/// Implementations resolve lazily: a call may trigger the SUPERTYPES / TYPES phase for the
/// requested declaration, exactly where upstream calls `lazyResolveToPhase`.
pub trait TypeEnv: Sync {
    /// `ConeClassLikeLookupTag.toSymbol(session)` (regular class, anonymous object, type
    /// alias); `None` if the classifier cannot be resolved. Replaces `toClassLikeSymbol()`,
    /// `toFirRegularClass()`, `isInterface`, `isFinalClassConstructor`,
    /// `isCommonFinalClassConstructor`, `isInnerClass`, `isInlineClass` checks.
    fn class_info(&self, class: ClassId) -> Option<ClassInfo>;

    /// `symbol.fir.typeParameters` of a class-like symbol (for inner classes this includes
    /// the outer classes' parameters, as in FIR). Empty when unresolved
    /// (`parametersCount()`/`getParameter(i)`/`getParameters()`).
    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId];

    /// `TypeConstructorMarker.supertypes()` for a class-like lookup tag: `superConeTypes` of a
    /// class (after SUPERTYPES), `[expandedConeType]` for a type alias. `None` when the
    /// classifier is unresolved (upstream then uses `[kotlin.Any]`).
    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]>;

    /// `ConeClassLikeType.fullyExpandedType(session)` for a class-like type whose classifier
    /// is a type alias: the recursively expanded type with nullability/attributes applied and
    /// the abbreviation attribute set. `None` when the classifier is not a type alias.
    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId>;

    /// `typeParameterSymbol.resolvedBounds` (after TYPES; `kotlin.Any?` when undeclared).
    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId];

    /// `session.languageVersionSettings.supportsFeature(feature)`.
    fn supports_feature(&self, feature: LanguageFeature) -> bool;

    /// `session.correspondingSupertypesCache`.
    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache;
}
