//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/types/AbstractTypeApproximator.kt,
//! TypeApproximatorConfiguration.kt and compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/
//! types/ConeTypeApproximator.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! K1-only parts (`TO_UPPER_BOUND_IF_SUPERTYPE`, `IntegerLiteralsTypesApproximation`,
//! `UpperBoundAwareIntersectionTypeApproximator`, `isProjectionNotNull`) are omitted.

use std::collections::VecDeque;

use parking_lot::Mutex;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::types::{CaptureStatus, CapturedConstructorId, Projection, TypeId, TypeKind, TypeParamId, TypeVarId, Variance};

use super::checker::{effective_variance, AbstractTypeChecker};
use super::common_supertype;
use super::context::{TypeConstructor, TypeContext};
use super::env::LanguageFeature;
use super::type_utils::{self as tu, flexible_bounds};

/// `TypeApproximatorConfiguration.IntersectionStrategy` (K2 values).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IntersectionStrategy {
    Allowed,
    ToCommonSupertype,
}

/// `TypeApproximatorConfiguration`: the configurations FIR uses.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TypeApproximatorConfiguration {
    LocalDeclaration,
    /// `PublicDeclaration.SaveAnonymousTypes` (false, false), `ApproximateAnonymousTypes`
    /// (false, true), `ApproximateLocalAndAnonymousTypes` (true, true).
    PublicDeclaration { approximate_local_types: bool, approximate_anonymous: bool },
    IncorporationConfiguration,
    /// `VariableReadinessCalculator.StubTypesAwareIncorporationConfiguration`: an
    /// `AbstractIncorporationConfiguration` with `stubTypesEqualToAnything = false`.
    StubTypesAwareIncorporation,
    SubtypeCapturedTypesApproximation,
    TopLevelIntegerLiteralTypeApproximationWithExpectedType { expected_type_for_integer_literal_type: Option<TypeId> },
    InternalTypesApproximation,
    FinalApproximationAfterResolutionAndInference,
    IntermediateApproximationToSupertypeAfterCompletionInK2,
    TypeArgumentApproximationAfterCompletionInK2,
    FrontendToBackendTypesApproximation,
}

use TypeApproximatorConfiguration as Conf;

impl TypeApproximatorConfiguration {
    pub const SAVE_ANONYMOUS_TYPES: Conf = Conf::PublicDeclaration { approximate_local_types: false, approximate_anonymous: false };
    pub const APPROXIMATE_ANONYMOUS_TYPES: Conf = Conf::PublicDeclaration { approximate_local_types: false, approximate_anonymous: true };
    pub const APPROXIMATE_LOCAL_AND_ANONYMOUS_TYPES: Conf = Conf::PublicDeclaration { approximate_local_types: true, approximate_anonymous: true };

    /// `AbstractCapturedTypesAndILTApproximation.approximatedCapturedStatus`; `None` for
    /// configurations that are not of that kind.
    fn captured_types_and_ilt_approximation(self) -> Option<Option<CaptureStatus>> {
        match self {
            Conf::IncorporationConfiguration | Conf::StubTypesAwareIncorporation => Some(Some(CaptureStatus::ForIncorporation)),
            Conf::SubtypeCapturedTypesApproximation => Some(Some(CaptureStatus::ForSubtyping)),
            Conf::InternalTypesApproximation | Conf::FinalApproximationAfterResolutionAndInference => Some(Some(CaptureStatus::FromExpression)),
            Conf::IntermediateApproximationToSupertypeAfterCompletionInK2 | Conf::TypeArgumentApproximationAfterCompletionInK2 => Some(None),
            _ => None,
        }
    }

    /// `this is AbstractCapturedTypesAndILTApproximation`.
    pub fn is_captured_types_and_ilt_approximation(self) -> bool {
        self.captured_types_and_ilt_approximation().is_some()
    }

    /// `approximateAllFlexible`: false for every FIR configuration.
    pub fn approximate_all_flexible(self) -> bool {
        false
    }
    pub fn approximate_flexible(self) -> bool {
        self.approximate_all_flexible()
    }
    pub fn approximate_dynamic(self) -> bool {
        self.approximate_all_flexible()
    }
    pub fn approximate_raw_types(self) -> bool {
        self.approximate_all_flexible()
    }

    pub fn approximate_error_types(self) -> bool {
        !matches!(self, Conf::LocalDeclaration | Conf::PublicDeclaration { .. } | Conf::FrontendToBackendTypesApproximation)
            && !self.is_captured_types_and_ilt_approximation()
    }

    pub fn stub_types_equal_to_anything(self) -> bool {
        self != Conf::StubTypesAwareIncorporation
    }

    pub fn approximate_integer_literal_constant_types(self) -> bool {
        matches!(
            self,
            Conf::LocalDeclaration
                | Conf::PublicDeclaration { .. }
                | Conf::TopLevelIntegerLiteralTypeApproximationWithExpectedType { .. }
                | Conf::InternalTypesApproximation
                | Conf::FinalApproximationAfterResolutionAndInference
                | Conf::IntermediateApproximationToSupertypeAfterCompletionInK2
                | Conf::TypeArgumentApproximationAfterCompletionInK2
                | Conf::FrontendToBackendTypesApproximation
        )
    }

    pub fn approximate_integer_constant_operator_types(self) -> bool {
        matches!(
            self,
            Conf::TopLevelIntegerLiteralTypeApproximationWithExpectedType { .. }
                | Conf::InternalTypesApproximation
                | Conf::FinalApproximationAfterResolutionAndInference
                | Conf::IntermediateApproximationToSupertypeAfterCompletionInK2
                | Conf::TypeArgumentApproximationAfterCompletionInK2
                | Conf::FrontendToBackendTypesApproximation
        )
    }

    pub fn expected_type_for_integer_literal_type(self) -> Option<TypeId> {
        match self {
            Conf::TopLevelIntegerLiteralTypeApproximationWithExpectedType { expected_type_for_integer_literal_type } => expected_type_for_integer_literal_type,
            _ => None,
        }
    }

    pub fn intersection_strategy(self) -> IntersectionStrategy {
        if matches!(self, Conf::LocalDeclaration) || self.is_captured_types_and_ilt_approximation() {
            IntersectionStrategy::Allowed
        } else {
            IntersectionStrategy::ToCommonSupertype
        }
    }

    pub fn approximate_intersection_types_in_contravariant_positions(self) -> bool {
        matches!(
            self,
            Conf::LocalDeclaration
                | Conf::PublicDeclaration { .. }
                | Conf::InternalTypesApproximation
                | Conf::FinalApproximationAfterResolutionAndInference
                | Conf::IntermediateApproximationToSupertypeAfterCompletionInK2
                | Conf::TypeArgumentApproximationAfterCompletionInK2
                | Conf::FrontendToBackendTypesApproximation
        )
    }

    pub fn approximate_local_types(self) -> bool {
        matches!(self, Conf::PublicDeclaration { approximate_local_types: true, .. })
    }

    pub fn approximate_anonymous(self) -> bool {
        matches!(self, Conf::PublicDeclaration { approximate_anonymous: true, .. })
    }

    /// `shouldApproximateLocalType(ctx, type)`: no FIR configuration overrides it.
    pub fn should_approximate_local_type(self, _ctx: TypeContext<'_>, _t: TypeId) -> bool {
        true
    }

    pub fn convert_to_non_raw_version_after_approximation_in_k2(self) -> bool {
        matches!(self, Conf::FinalApproximationAfterResolutionAndInference | Conf::IntermediateApproximationToSupertypeAfterCompletionInK2)
    }

    /// `shouldApproximateTypeVariableBasedType(marker, isK2 = true)`.
    pub fn should_approximate_type_variable_based_type(self, _var: TypeVarId) -> bool {
        !(matches!(self, Conf::LocalDeclaration | Conf::PublicDeclaration { .. }) || self.is_captured_types_and_ilt_approximation())
    }

    /// `shouldApproximateCapturedType(ctx, type)`.
    pub fn should_approximate_captured_type(self, ctx: TypeContext<'_>, captured: TypeId) -> bool {
        let Some(cc) = ctx.as_captured_type(captured) else { panic!("captured type expected: {:?}", captured) };
        match self {
            Conf::IntermediateApproximationToSupertypeAfterCompletionInK2 => {
                // Only approximate captured types when they contain a raw supertype (K1 compatibility).
                ctx.capture_status(cc) == CaptureStatus::FromExpression && ctx.has_raw_super_type_recursive(cc)
            }
            Conf::IncorporationConfiguration | Conf::StubTypesAwareIncorporation => {
                let base = |c: CapturedConstructorId| ctx.capture_status(c) == CaptureStatus::ForIncorporation;
                if base(cc) {
                    return true;
                }
                // isK2
                ctx.contains(captured, &mut |nested| matches!(*nested.kind(), TypeKind::Captured { constructor, .. } if base(constructor)))
            }
            _ => match self.captured_types_and_ilt_approximation() {
                Some(status) => status.is_some_and(|s| ctx.capture_status(cc) == s),
                None => true,
            },
        }
    }
}

/// `AbstractTypeApproximator.Cache` (per configuration).
#[derive(Default)]
pub struct Cache {
    results_for_supertype: FxHashMap<TypeId, Option<TypeId>>,
    results_for_subtype: FxHashMap<TypeId, Option<TypeId>>,
    /// Captured types with recursive bounds and recursive local types are the known sources
    /// of approximation cycles.
    types_being_approximated_to_supertype: FxHashSet<TypeId>,
    /// Assertions only.
    types_being_approximated_to_subtype: FxHashSet<TypeId>,
}

impl Cache {
    /// `Cache.plusAssign(other)`.
    pub fn merge_from(&mut self, other: &Cache) {
        self.results_for_supertype.extend(other.results_for_supertype.iter().map(|(k, v)| (*k, *v)));
        self.results_for_subtype.extend(other.results_for_subtype.iter().map(|(k, v)| (*k, *v)));
        assert!(
            other.types_being_approximated_to_supertype.is_empty() && other.types_being_approximated_to_subtype.is_empty(),
            "Combination of caches/Constraint storages is not expected to happen during type approximation"
        );
    }
}

/// `TypeApproximatorCachesPerConfiguration`.
pub type TypeApproximatorCachesPerConfiguration = FxHashMap<TypeApproximatorConfiguration, Cache>;

/// `CACHE_FOR_INCORPORATION_MAX_SIZE` (only without `CapturedTypeApproximationReworked`).
const CACHE_FOR_INCORPORATION_MAX_SIZE: usize = 500;

/// `ConeTypeApproximator` (`AbstractTypeApproximator` over the cone context).
pub struct ConeTypeApproximator<'a> {
    ctx: TypeContext<'a>,
    captured_type_approximation_reworked: bool,
    cache_for_incorporation_config_to_super_direction: Mutex<FxHashMap<TypeId, Option<TypeId>>>,
    cache_for_incorporation_config_to_subtype_direction: Mutex<FxHashMap<TypeId, Option<TypeId>>>,
}

impl<'a> ConeTypeApproximator<'a> {
    pub fn new(ctx: TypeContext<'a>) -> Self {
        ConeTypeApproximator {
            ctx,
            captured_type_approximation_reworked: ctx.supports(LanguageFeature::CapturedTypeApproximationReworked),
            cache_for_incorporation_config_to_super_direction: Mutex::new(FxHashMap::default()),
            cache_for_incorporation_config_to_subtype_direction: Mutex::new(FxHashMap::default()),
        }
    }

    /// `ConeTypeApproximator.approximateToSuperType(type, conf)`: `None` means the type itself
    /// is the result (it contains no not-allowed kinds of types). `type <: result`.
    pub fn approximate_to_super_type(&self, t: TypeId, conf: Conf) -> Option<TypeId> {
        if self.fast_path_skip_approximation(t, conf) {
            return None;
        }
        self.approximate_to_super_type_with_caches(t, conf, None)
    }

    /// `ConeTypeApproximator.approximateToSubType(type, conf)`. `result <: type`.
    pub fn approximate_to_sub_type(&self, t: TypeId, conf: Conf) -> Option<TypeId> {
        if self.fast_path_skip_approximation(t, conf) {
            return None;
        }
        self.approximate_to_sub_type_with_caches(t, conf, None)
    }

    /// `AbstractTypeApproximator.approximateToSuperType(type, conf)` as the inference code of
    /// `compiler/resolution.common` calls it (ResultTypeResolver, ConstraintInjector,
    /// NewConstraintSystemImpl): their types are `KotlinTypeMarker`s, so the call binds to the base
    /// method and never to `ConeTypeApproximator`'s overload with `fastPathSkipApproximation`. The
    /// difference shows on types without captured types or ILTs that still change, e.g. an
    /// intersection in a contravariant position (`Comparable<String & Int>` becomes `Comparable<*>`
    /// when a type variable is fixed).
    pub fn approximate_to_super_type_in_inference(&self, t: TypeId, conf: Conf) -> Option<TypeId> {
        self.approximate_to_super_type_with_caches(t, conf, None)
    }

    /// `AbstractTypeApproximator.approximateToSubType(type, conf)`, see
    /// [`Self::approximate_to_super_type_in_inference`].
    pub fn approximate_to_sub_type_in_inference(&self, t: TypeId, conf: Conf) -> Option<TypeId> {
        self.approximate_to_sub_type_with_caches(t, conf, None)
    }

    /// `AbstractTypeApproximator.approximateToSuperType(type, conf, caches)`.
    pub fn approximate_to_super_type_with_caches(&self, t: TypeId, conf: Conf, caches: Option<&mut TypeApproximatorCachesPerConfiguration>) -> Option<TypeId> {
        let depth = -(self.ctx.type_depth_for_approximation(t) as i64);
        match caches {
            Some(c) => self.approximate_to_super_type_impl(t, depth, conf, c.entry(conf).or_default()),
            None => self.approximate_to_super_type_impl(t, depth, conf, &mut Cache::default()),
        }
    }

    /// `AbstractTypeApproximator.approximateToSubType(type, conf, caches)`.
    pub fn approximate_to_sub_type_with_caches(&self, t: TypeId, conf: Conf, caches: Option<&mut TypeApproximatorCachesPerConfiguration>) -> Option<TypeId> {
        let depth = -(self.ctx.type_depth_for_approximation(t) as i64);
        match caches {
            Some(c) => self.approximate_to_sub_type_impl(t, depth, conf, c.entry(conf).or_default()),
            None => self.approximate_to_sub_type_impl(t, depth, conf, &mut Cache::default()),
        }
    }

    /// `clearCache()`.
    pub fn clear_cache(&self) {
        self.cache_for_incorporation_config_to_subtype_direction.lock().clear();
        self.cache_for_incorporation_config_to_super_direction.lock().clear();
    }

    /// `ConeTypeApproximator.fastPathSkipApproximation`.
    fn fast_path_skip_approximation(&self, t: TypeId, conf: Conf) -> bool {
        let c = self.ctx;
        if tu::is_class_like(t) && t.type_arguments().is_empty() {
            let tc = c.type_constructor_rigid(t);
            if !c.is_local_type(tc) && !c.is_anonymous(tc) {
                return true;
            }
        }
        if !c.supports(LanguageFeature::AvoidApproximationOfRecursiveCapturedTypesWithNoReason) {
            return false;
        }
        // If the configuration is designed to approximate something besides ILT/captured types, let it do that.
        if !conf.is_captured_types_and_ilt_approximation() {
            return false;
        }
        !c.contains(t, &mut |x| match x.kind() {
            TypeKind::IntegerLiteral { .. } => true,
            TypeKind::Captured { .. } => conf.should_approximate_captured_type(c, x),
            _ => false,
        })
    }

    /// `checkExceptionalCases`: `Some(result)` short-circuits.
    fn check_exceptional_cases(&self, t: TypeId, depth: i64, to_super: bool, conf: Conf) -> Option<Option<TypeId>> {
        if self.ctx.is_error(t) {
            return Some(if !conf.approximate_error_types() { None } else { Some(self.default_result(t, to_super)) });
        }
        // Limiting approximation depth is obsolete
        if !self.captured_type_approximation_reworked && depth > 3 {
            return Some(Some(self.default_result(t, to_super)));
        }
        None
    }

    fn cached_value(&self, t: TypeId, to_super: bool, conf: Conf, approximate: impl FnOnce() -> Option<TypeId>) -> Option<TypeId> {
        if self.captured_type_approximation_reworked || conf != Conf::IncorporationConfiguration {
            return approximate();
        }
        let cache = if to_super { &self.cache_for_incorporation_config_to_super_direction } else { &self.cache_for_incorporation_config_to_subtype_direction };
        if cache.lock().len() > CACHE_FOR_INCORPORATION_MAX_SIZE {
            return approximate();
        }
        if let Some(r) = cache.lock().get(&t) {
            return *r;
        }
        let r = approximate();
        *cache.lock().entry(t).or_insert(r)
    }

    fn approximate_to_super_type_impl(&self, t: TypeId, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        if let Some(r) = self.check_exceptional_cases(t, depth, true, conf) {
            return r;
        }
        self.cached_value(t, true, conf, || self.approximate_to(AbstractTypeChecker::prepare_type(self.ctx, t), true, depth, conf, cache))
    }

    fn approximate_to_sub_type_impl(&self, t: TypeId, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        if let Some(r) = self.check_exceptional_cases(t, depth, false, conf) {
            return r;
        }
        self.cached_value(t, false, conf, || self.approximate_to(AbstractTypeChecker::prepare_type(self.ctx, t), false, depth, conf, cache))
    }

    #[inline]
    fn approximate_direction(&self, t: TypeId, to_super: bool, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        if to_super {
            self.approximate_to_super_type_impl(t, depth, conf, cache)
        } else {
            self.approximate_to_sub_type_impl(t, depth, conf, cache)
        }
    }

    /// `approximateTo(type: KotlinTypeMarker, bound, approximateTo, depth)`.
    fn approximate_to(&self, t: TypeId, to_super: bool, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        let c = self.ctx;
        let Some((lower_bound, upper_bound)) = flexible_bounds(t) else {
            return self.approximate_rigid(t, to_super, depth, conf, cache);
        };
        let bound = if to_super { upper_bound } else { lower_bound };
        if c.is_dynamic(t) {
            return if !conf.approximate_dynamic() { None } else { Some(bound) };
        } else if c.is_raw_type(t) {
            return if !conf.approximate_raw_types() { None } else { Some(bound) };
        }

        if !conf.approximate_flexible() {
            // inputType = L_1..U_1, resultType = L_2..U_2 with inputType <: resultType requires
            // U_1 <: U_2 and L_1 <: L_2.
            let lower_result = self.approximate_rigid(lower_bound, to_super, depth, conf, cache);

            if c.is_trivially_flexible(t) {
                return lower_result.map(|it| c.create_trivial_flexible_type_or_self(it));
            }

            let upper_result = if !c.is_raw_type(t) && !self.should_approximate_upper_bound_separately(lower_bound, upper_bound, conf) {
                // We skip approximating the upper bound if the type constructors match as an optimization.
                lower_result.map(|lr| c.with_nullability(lr, c.is_marked_nullable(upper_bound)))
            } else {
                self.approximate_rigid(upper_bound, to_super, depth, conf, cache)
            };
            if lower_result.is_none() && upper_result.is_none() {
                return None;
            }
            // If C <: L..U then C <: L; if U_1 <: U_2.lower .. U_2.upper we only know U_1 <: U_2.upper.
            Some(c.create_flexible_type(
                lower_result.map(|x| c.lower_bound_if_flexible(x)).unwrap_or(lower_bound),
                upper_result.map(|x| c.upper_bound_if_flexible(x)).unwrap_or(upper_bound),
            ))
        } else {
            Some(self.approximate_rigid(bound, to_super, depth, conf, cache).unwrap_or(bound))
        }
    }

    fn should_approximate_upper_bound_separately(&self, lower_bound: TypeId, upper_bound: TypeId, conf: Conf) -> bool {
        let c = self.ctx;
        let upper_bound_constructor = c.type_constructor_rigid(upper_bound);
        if c.type_constructor_rigid(lower_bound) != upper_bound_constructor {
            return true;
        }
        // Flexible arrays `Array<X>..Array<out X>?` captured to `Array<X>..Array<Captured(out X)>?`.
        // Upstream checks `getArgumentOrNull(0) is CapturedTypeMarker`: a type argument (a
        // projection or a type) that is itself a captured type.
        c.is_array_constructor(upper_bound_constructor)
            && matches!(c.get_argument_or_null(upper_bound, 0), Some(Projection::Invariant(a)) if matches!(a.kind(), TypeKind::Captured { .. }) && conf.should_approximate_captured_type(c, a))
    }

    fn requires_local_or_anonymous_approximation(&self, t: TypeId, constructor: TypeConstructor, conf: Conf) -> bool {
        let c = self.ctx;
        (conf.approximate_local_types() && conf.should_approximate_local_type(c, t) && c.is_local_type(constructor))
            || (conf.approximate_anonymous() && c.is_anonymous(constructor))
    }

    fn approximate_local_types(&self, t: TypeId, to_super: bool, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        let c = self.ctx;
        if !to_super {
            return None;
        }
        if !conf.approximate_local_types() && !conf.approximate_anonymous() {
            return None;
        }
        let constructor = c.type_constructor_rigid(t);
        if !self.requires_local_or_anonymous_approximation(t, constructor, conf) {
            return None;
        }
        let mut type_checker_context = c.new_type_checker_state(false, false);

        // isK2: BFS for a non-local/anonymous supertype, ignoring `Any`; fall back to `Any`.
        let mut result: Option<TypeId> = None;
        let mut visited: FxHashSet<TypeId> = FxHashSet::default();
        let mut queue: VecDeque<TypeId> = VecDeque::new();
        queue.push_back(t);
        while let Some(current_type) = queue.pop_front() {
            if !visited.insert(current_type) {
                continue;
            }
            let current_constructor = c.type_constructor_rigid(current_type);
            if !self.requires_local_or_anonymous_approximation(current_type, current_constructor, conf) {
                result = Some(c.with_nullability_rigid(current_type, c.is_marked_nullable(t)));
                break;
            }
            for s in c.supertypes(current_constructor).iter() {
                for found in AbstractTypeChecker::find_corresponding_supertypes(&mut type_checker_context, t, c.type_constructor(*s)) {
                    if !c.is_any_constructor(c.type_constructor_rigid(found)) {
                        queue.push_back(found);
                    }
                }
            }
        }
        let mut result = result.unwrap_or_else(|| c.with_nullability_rigid(c.any_type(), c.is_marked_nullable(t)));

        // AbstractTypeChecker captures projections in the supertype, which may leave a public
        // type with a captured (from subtyping) argument: approximate it again.
        cache.types_being_approximated_to_supertype.insert(t);
        if let Some(r) = self.approximate_rigid(result, true, depth, conf, cache) {
            if c.is_rigid_type(r) {
                result = r;
            }
        }
        cache.types_being_approximated_to_supertype.remove(&t);
        Some(result)
    }

    /// `isIntersectionTypeEffectivelyNothing`: one of the components is a primitive number type.
    fn is_intersection_type_effectively_nothing(&self, constructor: TypeConstructor) -> bool {
        let c = self.ctx;
        c.supertypes(constructor).iter().any(|it| !c.is_marked_nullable(*it) && c.is_signed_or_unsigned_number_type(*it))
    }

    fn approximate_intersection_type(&self, t: TypeId, to_super: bool, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        let c = self.ctx;
        let type_constructor = c.type_constructor_rigid(t);
        debug_assert!(c.is_intersection(type_constructor), "Should be intersection type: {:?}", t);
        let supertypes = c.supertypes(type_constructor);
        assert!(!supertypes.is_empty(), "Supertypes for intersection type should not be empty: {:?}", t);

        let upper_bound_for_approximation = c.get_upper_bound_for_approximation_of_intersection_type(t);

        if to_super && conf.intersection_strategy() == IntersectionStrategy::ToCommonSupertype {
            if let Some(ub) = upper_bound_for_approximation {
                return Some(self.approximate_to_super_type_impl(ub, depth, conf, cache).unwrap_or(ub));
            }
        }

        let mut there_is_approximation = false;
        let new_types: SmallVec<[TypeId; 4]> = supertypes
            .iter()
            .map(|&it| match self.approximate_direction(it, to_super, depth, conf, cache) {
                Some(n) => {
                    there_is_approximation = true;
                    n
                }
                None => it,
            })
            .collect();

        // ALLOWED: A <: A', B <: B' => A & B <: A' & B'. Otherwise only Nothing is a subtype of an intersection.
        let base_result = match conf.intersection_strategy() {
            IntersectionStrategy::Allowed => {
                if !there_is_approximation {
                    return None;
                }
                self.intersect_types(&new_types, upper_bound_for_approximation, to_super, depth, conf, cache)
            }
            IntersectionStrategy::ToCommonSupertype => {
                if !to_super {
                    return Some(self.default_result(t, false));
                }
                let result_type = common_supertype::common_super_type(c, &new_types);
                self.approximate_to_super_type_impl(result_type, depth, conf, cache).unwrap_or(result_type)
            }
        };

        Some(if c.is_marked_nullable(t) { c.with_nullability(base_result, true) } else { base_result })
    }

    fn intersect_types(&self, new_types: &[TypeId], upper_bound_for_approximation: Option<TypeId>, to_super: bool, depth: i64, conf: Conf, cache: &mut Cache) -> TypeId {
        let c = self.ctx;
        let intersection_type = c.intersect_types(new_types);
        let Some(ub) = upper_bound_for_approximation else { return intersection_type };
        let alternative_type_approximated = self.approximate_direction(ub, to_super, depth, conf, cache).unwrap_or(ub);
        c.create_type_with_upper_bound_for_intersection_result(intersection_type, alternative_type_approximated)
    }

    fn approximate_captured_type(&self, captured_type: TypeId, to_super: bool, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        let computed = if to_super { &cache.results_for_supertype } else { &cache.results_for_subtype };
        if let Some(r) = computed.get(&captured_type) {
            return *r;
        }

        if self.captured_type_approximation_reworked {
            let currently_being_approximated =
                if to_super { &mut cache.types_being_approximated_to_supertype } else { &mut cache.types_being_approximated_to_subtype };
            if !currently_being_approximated.insert(captured_type) {
                return Some(self.ctx.create_error_type("Captured types loop should be handled at approximateParametrizedType", Some(captured_type)));
            }
        }

        let result = self.do_approximate_captured_type(captured_type, to_super, depth, conf, cache);

        if self.captured_type_approximation_reworked {
            let currently_being_approximated =
                if to_super { &mut cache.types_being_approximated_to_supertype } else { &mut cache.types_being_approximated_to_subtype };
            currently_being_approximated.remove(&captured_type);
        }

        if !self.captured_type_approximation_reworked {
            return result;
        }
        // There's no much sense to store something besides FROM_EXPRESSION.
        let cc = self.ctx.as_captured_type(captured_type).expect("captured");
        if self.ctx.capture_status(cc) != CaptureStatus::FromExpression {
            return result;
        }
        let computed = if to_super { &mut cache.results_for_supertype } else { &mut cache.results_for_subtype };
        computed.insert(captured_type, result);
        result
    }

    fn do_approximate_captured_type(&self, captured_type: TypeId, to_super: bool, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        let c = self.ctx;
        let cc = c.as_captured_type(captured_type).expect("captured");
        let supertypes = c.supertypes(TypeConstructor::Captured(cc));
        let base_super_type = match supertypes.len() {
            0 => c.nullable_any_type(), // Let C = in Int, then superType for C and C? is Any?
            1 => self.replace_recursion_with_star_projection(supertypes[0], captured_type),
            // Approximate e.g. KClass<Cap<out A!>> (supertypes Any and A..A?) to KClass<out A!>
            // to reduce differences with K1.
            _ => {
                let projection = c.projection(cc);
                match projection.type_or_none() {
                    None => {
                        let replaced: SmallVec<[TypeId; 4]> = supertypes.iter().map(|s| self.replace_recursion_with_star_projection(*s, captured_type)).collect();
                        c.intersect_types(&replaced)
                    }
                    Some(t) => t,
                }
            }
        };
        let base_sub_type = c.lower_type(cc).unwrap_or_else(|| c.nothing_type());

        let mut approximated_super_type: Option<Option<TypeId>> = None;
        let mut approximated_sub_type: Option<Option<TypeId>> = None;

        if !conf.should_approximate_captured_type(c, captured_type) {
            // If the bounds contain unauthorized types we cannot leave the captured type as is,
            // and creating a new captured type has unclear meaning: approximate (KT-65228).
            if self.captured_type_approximation_reworked {
                return None;
            }
            let sup = *approximated_super_type.get_or_insert_with(|| self.approximate_to_super_type_impl(base_super_type, depth, conf, cache));
            let sub = *approximated_sub_type.get_or_insert_with(|| self.approximate_to_sub_type_impl(base_sub_type, depth, conf, cache));
            if sup.is_none() && sub.is_none() {
                return None;
            }
        }
        let base_result = if to_super {
            approximated_super_type.unwrap_or_else(|| self.approximate_to_super_type_impl(base_super_type, depth, conf, cache)).unwrap_or(base_super_type)
        } else {
            approximated_sub_type.unwrap_or_else(|| self.approximate_to_sub_type_impl(base_sub_type, depth, conf, cache)).unwrap_or(base_sub_type)
        };

        // C = in Int, Int <: C => Int? <: C?; C = out Number, C <: Number => C? <: Number?
        let r = if c.is_marked_nullable(captured_type) { c.with_nullability(base_result, true) } else { base_result };
        // K1 compatibility: captured types with RAW supertypes approximate to non-raw flexible types.
        Some(if conf.convert_to_non_raw_version_after_approximation_in_k2() && c.is_raw_type(r) { c.convert_to_non_raw(r) } else { r })
    }

    /// `replaceRecursionWithStarProjection`.
    fn replace_recursion_with_star_projection(&self, t: TypeId, captured_type: TypeId) -> TypeId {
        // Recursion is being handled via approximateParametrizedType
        if self.captured_type_approximation_reworked {
            return t;
        }
        let c = self.ctx;
        let unwrap_for_comparison = |p: Projection| -> Option<TypeId> {
            let x = c.lower_bound_if_flexible(p.type_or_none()?);
            c.as_captured_type_unwrapping_dnn(x).map(|_| c.original_if_definitely_not_nullable(x))
        };
        if t.type_arguments().iter().any(|a| unwrap_for_comparison(*a) == Some(captured_type)) {
            c.replace_arguments_by(t, |a| if unwrap_for_comparison(a) != Some(captured_type) { a } else { Projection::Star })
        } else {
            t
        }
    }

    /// `approximateTo(type: RigidTypeMarker, toSuper, depth)`.
    fn approximate_rigid(&self, t: TypeId, to_super: bool, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        let c = self.ctx;
        if c.arguments_count(t) != 0 {
            return self.approximate_parametrized_type(t, to_super, depth + 1, conf, cache);
        }

        if let Some(original) = c.as_definitely_not_null_type(t) {
            return self.approximate_definitely_not_null_type(original, to_super, depth, conf, cache);
        }

        let type_constructor = c.type_constructor_rigid(t);

        if c.is_captured_type_constructor(type_constructor) {
            assert!(c.as_captured_type(t).is_some(), "Type is inconsistent -- somewhere we create type with typeConstructor = {:?}", type_constructor);
            return self.approximate_captured_type(t, to_super, depth, conf, cache);
        }

        if c.is_intersection(type_constructor) {
            return self.approximate_intersection_type(t, to_super, depth, conf, cache);
        }

        if let TypeConstructor::TypeVariable(var) = type_constructor {
            return if !conf.should_approximate_type_variable_based_type(var) { None } else { Some(self.default_result(t, to_super)) };
        }

        if c.is_integer_literal_constant_type_constructor(type_constructor) {
            if !conf.approximate_integer_literal_constant_types() {
                return None;
            }
            // expectedTypeForIntegerLiteralType is only used for top-level (possibly flexible) ILTs.
            assert!(conf.expected_type_for_integer_literal_type().is_none() || depth <= 0);
            return Some(c.with_nullability(
                c.get_approximated_integer_literal_type(type_constructor, conf.expected_type_for_integer_literal_type()),
                c.is_marked_nullable(t),
            ));
        }

        if c.is_integer_constant_operator_type_constructor(type_constructor) {
            if !conf.approximate_integer_constant_operator_types() {
                return None;
            }
            assert!(conf.expected_type_for_integer_literal_type().is_none() || depth <= 0);
            return Some(c.with_nullability(
                c.get_approximated_integer_literal_type(type_constructor, conf.expected_type_for_integer_literal_type()),
                c.is_marked_nullable(t),
            ));
        }

        self.approximate_local_types(t, to_super, depth, conf, cache) // simple classifier type
    }

    fn approximate_definitely_not_null_type(&self, original_type: TypeId, to_super: bool, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        let c = self.ctx;
        let approximated_original_type = self.approximate_direction(original_type, to_super, depth, conf, cache);
        let type_with_erased_nullability = c.with_nullability_rigid(original_type, false);

        // Approximate T!! into T if T is already not-null (has not-null upper bounds)
        if c.is_type_parameter_type_constructor(c.type_constructor_rigid(original_type)) && !c.is_nullable_type(type_with_erased_nullability) {
            return Some(type_with_erased_nullability);
        }

        approximated_original_type.map(|t| c.make_definitely_not_null_or_not_null(t, true))
    }

    fn is_approximate_direction_to_super(effective_variance: Variance, to_super: bool) -> bool {
        match effective_variance {
            Variance::Out => to_super,
            Variance::In => !to_super,
            Variance::Invariant => panic!("Incorrect variance {:?}", effective_variance),
        }
    }

    fn approximate_parametrized_type(&self, t: TypeId, to_super: bool, depth: i64, conf: Conf, cache: &mut Cache) -> Option<TypeId> {
        let c = self.ctx;
        let type_constructor = c.type_constructor_rigid(t);
        if c.parameters_count(type_constructor) != c.arguments_count(t) {
            return Some(if !conf.approximate_error_types() {
                c.create_error_type(
                    &format!(
                        "Inconsistent type: {:?} (parameters.size = {}, arguments.size = {})",
                        t,
                        c.parameters_count(type_constructor),
                        c.arguments_count(t)
                    ),
                    Some(t),
                )
            } else {
                self.default_result(t, to_super)
            });
        }

        let n = c.arguments_count(t);
        let mut new_arguments: SmallVec<[Option<Projection>; 4]> = SmallVec::from_elem(None, n);

        for index in 0..n {
            let parameter = c.get_parameter(type_constructor, index);
            let argument = c.get_argument(t, index);
            let Some(argument_type) = argument.type_or_none() else { continue };

            let Some(effective_variance) = effective_variance(c.parameter_variance(parameter), c.projection_variance(argument)) else {
                return Some(self.create_approximated_result_for_inconsistent_argument_variance(t, parameter, argument, index, to_super, conf));
            };

            let simple_argument_type = tu::unwrap_to_simple_type_using_lower_bound(argument_type);
            let captured_type = c.as_captured_type(simple_argument_type).map(|_| simple_argument_type);

            // `approximateToSuperTypeWithRecursionPrevention`: `None` = continue the loop.
            let approximate_to_super_type_with_recursion_prevention =
                |this: &Self, cache: &mut Cache, new_arguments: &mut SmallVec<[Option<Projection>; 4]>| -> Option<Option<TypeId>> {
                    if this.captured_type_approximation_reworked && cache.types_being_approximated_to_supertype.contains(&simple_argument_type) {
                        if captured_type.is_some_and(|ct| conf.should_approximate_captured_type(c, ct))
                            || this.requires_local_or_anonymous_approximation(simple_argument_type, c.type_constructor(simple_argument_type), conf)
                        {
                            new_arguments[index] = Some(Projection::Star);
                        }
                        // else: just leave the argument type as is
                        return None;
                    }
                    Some(
                        this.approximate_to_super_type_impl(argument_type, depth, conf, cache)
                            .map(|x| this.make_approximated_flexible_not_null_if_upper_bound_not_null(x, argument_type, parameter, conf)),
                    )
                };

            let mut approximated_to_sub_type: Option<Option<TypeId>> = None;

            if self.should_approximate_star_based_captured_type_argument_as_its_projection(captured_type, parameter, effective_variance, to_super, conf) {
                new_arguments[index] = captured_type.map(|ct| c.projection(c.as_captured_type(ct).unwrap()));
                continue;
            }

            match effective_variance {
                Variance::Out | Variance::In => {
                    if self.should_approximate_intersection_contravariantly_placed_argument_type_to_star(argument_type, effective_variance, conf) {
                        new_arguments[index] = Some(Projection::Star);
                        continue;
                    }

                    // Out<Foo> <: Out<superType(Foo)>, In<Foo> <: In<subType(Foo)>
                    let approximated_argument = if Self::is_approximate_direction_to_super(effective_variance, to_super) {
                        let Some(r) = approximate_to_super_type_with_recursion_prevention(self, cache, &mut new_arguments) else { continue };
                        match r {
                            Some(x) => x,
                            None => continue,
                        }
                    } else {
                        match *approximated_to_sub_type.get_or_insert_with(|| self.approximate_to_sub_type_impl(argument_type, depth, conf, cache)) {
                            Some(x) => x,
                            None => continue,
                        }
                    };

                    new_arguments[index] = Some(
                        if self.use_star_projection_in_case_intersection_approximated_with_upper_bound_violation(
                            effective_variance,
                            parameter,
                            argument_type,
                            approximated_argument,
                            conf,
                        ) {
                            Projection::Star
                        } else if c.parameter_variance(parameter) == Variance::Invariant {
                            c.create_type_argument(approximated_argument, effective_variance)
                        } else {
                            Projection::Invariant(approximated_argument)
                        },
                    );
                }
                Variance::Invariant => {
                    if !to_super {
                        // Inv<Foo> cannot be approximated to subType
                        let Some(to_sub_type) = *approximated_to_sub_type.get_or_insert_with(|| self.approximate_to_sub_type_impl(argument_type, depth, conf, cache))
                        else {
                            continue;
                        };
                        // Inv<Foo!> is supertype for Inv<Foo?>
                        if !AbstractTypeChecker::equal_types_ctx(c, argument_type, to_sub_type, conf.stub_types_equal_to_anything(), false) {
                            return Some(self.default_result(t, to_super));
                        }
                        // also Captured(out Nothing) = Nothing
                        new_arguments[index] = Some(Projection::Invariant(to_sub_type));
                        continue;
                    }

                    // Inv<C>, C = Captured(in Int): choose Inv<in Int> (Inv<C> <: Inv<in Int> as Int <: C).
                    if c.is_captured_type_constructor(c.type_constructor(argument_type)) {
                        let Some(sub_type) = self.approximate_to_sub_type_impl(argument_type, depth, conf, cache) else { continue };
                        if self.should_use_sub_type_for_captured_argument(sub_type, argument_type, depth, conf, cache) {
                            new_arguments[index] = Some(c.create_type_argument(sub_type, Variance::In));
                            continue;
                        }
                    }

                    // null means that this type we can leave as is
                    let Some(Some(approximated_to_super_type)) = approximate_to_super_type_with_recursion_prevention(self, cache, &mut new_arguments) else {
                        continue;
                    };

                    let is_trivial_super = self.is_trivial_super(approximated_to_super_type);
                    let sub = if is_trivial_super {
                        *approximated_to_sub_type.get_or_insert_with(|| self.approximate_to_sub_type_impl(argument_type, depth, conf, cache))
                    } else {
                        None
                    };
                    new_arguments[index] = Some(if is_trivial_super && sub.is_none() {
                        continue; // seems like this is never null
                    } else if is_trivial_super && sub.is_some_and(|s| !self.is_trivial_sub(s)) {
                        // Inv<In<C>>, C = Captured(in Int): both Inv<out In<Int>> and Inv<in In<Any?>>
                        // are possible; choose the former.
                        c.create_type_argument(sub.unwrap(), Variance::In)
                    } else if AbstractTypeChecker::equal_types_ctx(c, argument_type, approximated_to_super_type, conf.stub_types_equal_to_anything(), false) {
                        Projection::Invariant(approximated_to_super_type)
                    } else {
                        c.create_type_argument(approximated_to_super_type, Variance::Out)
                    });
                }
            }
        }

        if new_arguments.iter().all(|a| a.is_none()) {
            return self.approximate_local_types(t, to_super, depth, conf, cache);
        }

        let new_arguments_list: SmallVec<[Projection; 4]> = (0..n).map(|i| new_arguments[i].unwrap_or_else(|| c.get_argument(t, i))).collect();
        let approximated_type = c.replace_arguments(t, &new_arguments_list);
        Some(self.approximate_local_types(approximated_type, to_super, depth, conf, cache).unwrap_or(approximated_type))
    }

    fn use_star_projection_in_case_intersection_approximated_with_upper_bound_violation(
        &self,
        effective_variance: Variance,
        parameter: TypeParamId,
        argument_type: TypeId,
        approximated_argument: TypeId,
        conf: Conf,
    ) -> bool {
        let c = self.ctx;
        if conf.intersection_strategy() == IntersectionStrategy::Allowed {
            return false;
        }
        if effective_variance != Variance::Out {
            return false;
        }
        if !c.is_intersection(c.type_constructor(argument_type)) {
            return false;
        }
        (0..c.upper_bound_count(parameter))
            .any(|i| !AbstractTypeChecker::is_subtype_of_ctx(c, approximated_argument, c.get_upper_bound(parameter, i), true))
    }

    /// Whether `Captured(*)` may be approximated just as a star projection (`List<*>` is
    /// clearer than `List<out Any?>`).
    fn should_approximate_star_based_captured_type_argument_as_its_projection(
        &self,
        captured_type: Option<TypeId>,
        parameter: TypeParamId,
        effective_variance: Variance,
        to_super: bool,
        conf: Conf,
    ) -> bool {
        let c = self.ctx;
        let Some(captured_type) = captured_type else { return false };
        let cc = c.as_captured_type(captured_type).unwrap();
        if !matches!(c.projection(cc), Projection::Star) {
            return false;
        }
        // SomeClass<Captured(*)> cannot be approximated to subtype as SomeClass<*>
        if !to_super {
            return false;
        }
        // We should leave the captured type as is
        if !conf.should_approximate_captured_type(c, captured_type) {
            return false;
        }
        // In<Captured(*)> is nicer to approximate to In<*> than In<Nothing>
        if self.captured_type_approximation_reworked
            && c.lower_type(cc).is_none_or(|l| self.is_trivial_sub(l))
            && c.parameter_variance(parameter) == Variance::In
        {
            return true;
        }
        // `class A<T : CharSequence>`, C1 = Captured(*) from A<*>: List<C1> should be
        // approximated to List<out CharSequence> rather than List<*>.
        if c.captured_type_parameter(cc) != Some(parameter) {
            return false;
        }
        if effective_variance == Variance::Out || effective_variance == Variance::Invariant {
            return true;
        }
        self.captured_type_approximation_reworked
    }

    fn should_approximate_intersection_contravariantly_placed_argument_type_to_star(&self, argument_type: TypeId, effective_variance: Variance, conf: Conf) -> bool {
        let c = self.ctx;
        let tc = c.type_constructor(argument_type);
        conf.approximate_intersection_types_in_contravariant_positions()
            && effective_variance == Variance::In
            && c.is_intersection(tc)
            && self.is_intersection_type_effectively_nothing(tc)
    }

    fn create_approximated_result_for_inconsistent_argument_variance(
        &self,
        t: TypeId,
        parameter: TypeParamId,
        argument: Projection,
        index: usize,
        to_super: bool,
        conf: Conf,
    ) -> TypeId {
        if conf.approximate_error_types() {
            return self.default_result(t, to_super);
        }
        self.ctx.create_error_type(
            &format!(
                "Inconsistent type: {:?} ({} parameter has declared variance: {:?}, but argument variance is {:?})",
                t,
                index,
                self.ctx.parameter_variance(parameter),
                argument.kind()
            ),
            Some(t),
        )
    }

    fn make_approximated_flexible_not_null_if_upper_bound_not_null(&self, t: TypeId, non_approximated_type: TypeId, parameter: TypeParamId, conf: Conf) -> TypeId {
        let c = self.ctx;
        if !conf.approximate_flexible() {
            return t;
        }
        if self.is_flexible_or_captured_with_flexible_super_types(non_approximated_type)
            && c.get_upper_bounds(parameter).iter().any(|b| !c.is_nullable_type(*b))
        {
            c.with_nullability(t, false)
        } else {
            t
        }
    }

    fn is_flexible_or_captured_with_flexible_super_types(&self, t: TypeId) -> bool {
        let c = self.ctx;
        c.has_flexible_nullability(t)
            || c.as_rigid_type(t)
                .and_then(|r| c.as_captured_type_unwrapping_dnn(r))
                .is_some_and(|cc| c.supertypes(TypeConstructor::Captured(cc)).iter().all(|s| c.has_flexible_nullability(*s)))
    }

    fn should_use_sub_type_for_captured_argument(&self, sub_type: TypeId, captured_argument_type: TypeId, depth: i64, conf: Conf, cache: &mut Cache) -> bool {
        let c = self.ctx;
        if self.is_trivial_sub(sub_type) {
            return false;
        }
        // If it's not `Nothing?`, then the lower bound is indeed non-trivial
        if !c.is_nullable_nothing_marker(c.lower_bound_if_flexible(sub_type)) {
            return true;
        }
        // subType is `Nothing?`: trivial only if the nullability came from the captured type itself
        if !c.is_marked_nullable(captured_argument_type) {
            return true;
        }
        let not_marked_nullable_sub_type = self
            .approximate_to_sub_type_impl(c.with_nullability(captured_argument_type, false), depth, conf, cache)
            .expect("Not-marked-nullable version of captured type approximation should also return not-null");
        !self.is_trivial_sub(not_marked_nullable_sub_type)
    }

    fn default_result(&self, t: TypeId, to_super: bool) -> TypeId {
        let c = self.ctx;
        if to_super {
            c.nullable_any_type()
        } else if tu::is_simple(t) && c.is_marked_nullable(t) {
            c.nullable_nothing_type()
        } else {
            c.nothing_type()
        }
    }

    /// Any? or Any!
    fn is_trivial_super(&self, t: TypeId) -> bool {
        self.ctx.is_nullable_any_marker(self.ctx.upper_bound_if_flexible(t))
    }

    /// Nothing or Nothing!
    fn is_trivial_sub(&self, t: TypeId) -> bool {
        self.ctx.is_nothing_marker(self.ctx.lower_bound_if_flexible(t))
    }
}
