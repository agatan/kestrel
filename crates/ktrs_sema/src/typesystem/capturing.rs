//! Port of the type capturing functions of
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/types/TypeUtils.kt
//! (`captureFromArgumentsInternal`, `captureArguments`, `captureFromExpressionInternal`,
//! `captureCapturedType`, `captureArgumentsForIntersectionType`, `CapturedArguments`) and
//! ConeFlexibleTypeBoundsChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use smallvec::SmallVec;

use crate::name::ClassId;
use crate::standard::standard_class_ids;
use crate::types::{CaptureStatus, CapturedConstructorData, CapturedConstructorId, Projection, TypeData, TypeId, TypeKind, TypeParamId};

use super::context::TypeContext;
use super::env::LanguageFeature;
use super::intersector::intersect_types;
use super::substitution::{wrap_projection, ConeSubstitutor, ConeSubstitutorByMap};
use super::type_utils::{self as tu, flexible_bounds};

/// `ConeCapturedTypeConstructor(...)`.
pub fn new_captured_constructor(data: CapturedConstructorData) -> CapturedConstructorId {
    CapturedConstructorId::alloc(data)
}

/// `ConeFlexibleTypeBoundsChecker.areTypesMayBeLowerAndUpperBoundsOfSameFlexibleTypeByMutability`.
pub fn are_types_may_be_lower_and_upper_bounds_of_same_flexible_type_by_mutability(a: TypeId, b: TypeId) -> bool {
    let Some(class_id) = tu::class_id(a) else { return false };
    let c = &standard_class_ids().collections;
    let Some(possible_pair_bound) =
        c.base_collection_to_mutable_equivalent.get(&class_id).or_else(|| c.mutable_collection_to_base_collection.get(&class_id))
    else {
        return false;
    };
    Some(*possible_pair_bound) == tu::class_id(b)
}

/// `ConeFlexibleTypeBoundsChecker.getBaseBoundFqNameByMutability`.
pub fn get_base_bound_fq_name_by_mutability(a: TypeId) -> Option<ClassId> {
    let class_id = tu::class_id(a)?;
    let c = &standard_class_ids().collections;
    if c.base_collection_to_mutable_equivalent.contains_key(&class_id) {
        return Some(class_id);
    }
    c.mutable_collection_to_base_collection.get(&class_id).copied()
}

/// `distinctBy` key of `captureArgumentsForIntersectionType`.
type CaptureKey = (Result<ClassId, super::context::TypeConstructor>, &'static [Projection]);

/// `CapturedArguments`.
struct CapturedArguments {
    captured_arguments: SmallVec<[Projection; 4]>,
    original_type: TypeId,
}

impl CapturedArguments {
    fn is_suitable_for_type(&self, ctx: TypeContext<'_>, t: TypeId) -> bool {
        let original_args = self.original_type.type_arguments();
        let are_arguments_matched = t.type_arguments().iter().enumerate().all(|(i, a)| original_args.len() > i && *a == original_args[i]);
        if !are_arguments_matched {
            return false;
        }
        ctx.type_constructor(self.original_type) == ctx.type_constructor(t)
            || are_types_may_be_lower_and_upper_bounds_of_same_flexible_type_by_mutability(self.original_type, t)
    }
}

impl TypeContext<'_> {
    /// `captureFromArguments(type, status)` (`captureFromArgumentsInternal`).
    pub fn capture_from_arguments(self, t: TypeId, status: CaptureStatus) -> Option<TypeId> {
        let captured_arguments = self.capture_arguments(t, status)?;
        Some(tu::with_arguments(t, &captured_arguments))
    }

    /// `captureArguments(type, status)`: the new arguments are all invariant.
    pub fn capture_arguments(self, t: TypeId, status: CaptureStatus) -> Option<SmallVec<[Projection; 4]>> {
        let args = t.type_arguments();
        let arguments_count = args.len();
        if arguments_count == 0 {
            return None;
        }
        let type_constructor = self.type_constructor(t);
        if arguments_count != self.parameters_count(type_constructor) {
            return None;
        }
        if args.iter().all(|a| a.kind() == Some(crate::types::Variance::Invariant)) {
            return None;
        }

        let new_arguments: SmallVec<[TypeId; 4]> = args
            .iter()
            .enumerate()
            .map(|(index, argument)| {
                if argument.kind() == Some(crate::types::Variance::Invariant) {
                    return argument.type_or_none().unwrap();
                }
                let lower_type = match argument {
                    Projection::In(t) => Some(*t),
                    _ => None,
                };
                TypeId::new_captured(CapturedConstructorData {
                    projection: *argument,
                    lower_type,
                    capture_status: status,
                    supertypes: std::sync::OnceLock::new(), // will be initialized below
                    type_parameter: Some(self.get_parameter(type_constructor, index)),
                })
            })
            .collect();

        let substitution: SmallVec<[(TypeParamId, TypeId); 4]> =
            (0..arguments_count).map(|index| (self.get_parameter(type_constructor, index), new_arguments[index])).collect();
        let substitutor = ConeSubstitutorByMap::create(substitution, false);

        for index in 0..arguments_count {
            let old_argument = args[index];
            let new_argument = new_arguments[index];
            if old_argument.kind() == Some(crate::types::Variance::Invariant) {
                continue;
            }
            let parameter = self.get_parameter(type_constructor, index);
            let mut upper_bounds: SmallVec<[TypeId; 4]> = SmallVec::new();
            for &bound in self.get_upper_bounds(parameter) {
                let b = match &substitutor {
                    Some(s) => s.substitute_or_self(self, bound),
                    None => bound,
                };
                if !upper_bounds.contains(&b) {
                    upper_bounds.push(b);
                }
            }
            if let Projection::Out(t) = old_argument {
                if !upper_bounds.contains(&t) {
                    upper_bounds.push(t);
                }
            }

            let supertypes: Box<[TypeId]> = if status == CaptureStatus::FromExpression {
                // By intersecting the bounds and the projection type, we eliminate "redundant" super types.
                // We only run it for FROM_EXPRESSION to prevent infinite loops with recursive types.
                let intersected = intersect_types(self, &upper_bounds, None);
                match intersected.kind() {
                    TypeKind::Intersection { types, .. } => types.iter().copied().collect(),
                    _ => Box::new([intersected]),
                }
            } else {
                upper_bounds.into_iter().collect()
            };
            self.as_captured_type(new_argument).expect("captured").init_supertypes(supertypes);
        }
        Some(new_arguments.into_iter().map(Projection::Invariant).collect())
    }

    /// `captureFromExpression(type)` (`captureFromExpressionInternal`).
    pub fn capture_from_expression(self, t: TypeId) -> Option<TypeId> {
        match t.kind() {
            TypeKind::Captured { .. } => self.capture_captured_type(t),
            TypeKind::DefinitelyNotNull { original } => {
                self.capture_from_expression(*original).map(|x| self.make_cone_type_definitely_not_null_or_not_null(x, false, false))
            }
            TypeKind::Flexible { .. } | TypeKind::Dynamic { .. } => match tu::unwrap_to_simple_type_using_lower_bound(t).kind() {
                TypeKind::Captured { .. } => self.map_types_or_null(t, false, |b| self.capture_from_expression(b)),
                TypeKind::Class { .. } | TypeKind::Error { .. } | TypeKind::TypeParameter { .. } | TypeKind::Intersection { .. } => {
                    let by_components = self.capture_arguments_for_intersection_type(t)?;
                    // Return null if nothing was captured for either bound.
                    let mut failed = false;
                    let r = self.map_types_or_null(t, false, |b| {
                        let x = self.replace_arguments_with_captured_arguments_by_intersection_components(&by_components, b);
                        if x.is_none() {
                            failed = true;
                        }
                        x
                    });
                    if failed {
                        None
                    } else {
                        r
                    }
                }
                // None of these types have arguments that could be captured.
                _ => None,
            },
            TypeKind::Intersection { .. } => {
                let by_components = self.capture_arguments_for_intersection_type(t)?;
                self.replace_arguments_with_captured_arguments_by_intersection_components(&by_components, t)
            }
            _ => self.capture_from_arguments(t, CaptureStatus::FromExpression),
        }
    }

    fn find_corresponding_captured_arguments_for_type(self, by_components: &[CapturedArguments], t: TypeId) -> Option<&[Projection]> {
        by_components.iter().find(|c| c.is_suitable_for_type(self, t)).map(|c| &c.captured_arguments[..])
    }

    fn replace_arguments_with_captured_arguments_by_intersection_components(self, by_components: &[CapturedArguments], type_to_replace: TypeId) -> Option<TypeId> {
        match type_to_replace.kind() {
            TypeKind::Intersection { types, upper_bound_for_approximation } => {
                let mut was_component_changed = false;
                let components: SmallVec<[TypeId; 4]> = types
                    .iter()
                    .map(|&component| match self.find_corresponding_captured_arguments_for_type(by_components, component) {
                        None => component,
                        Some(args) => {
                            was_component_changed = true;
                            tu::with_arguments(component, args)
                        }
                    })
                    .collect();
                let upper_bound_for_approximation =
                    upper_bound_for_approximation.filter(|_| self.supports(LanguageFeature::FixesForIntersectionTypesIn25));
                let captured_upper_bound_arguments =
                    upper_bound_for_approximation.and_then(|u| self.find_corresponding_captured_arguments_for_type(by_components, u));
                if !was_component_changed && captured_upper_bound_arguments.is_none() {
                    return None;
                }
                let upper = match (captured_upper_bound_arguments, upper_bound_for_approximation) {
                    (Some(args), Some(u)) => Some(tu::with_arguments(u, args)),
                    (_, u) => u,
                };
                let nullable = self.can_be_null(type_to_replace, true);
                Some(self.with_nullability(intersect_types(self, &components, upper), nullable))
            }
            _ => {
                let args = self.find_corresponding_captured_arguments_for_type(by_components, type_to_replace)?;
                Some(tu::with_arguments(type_to_replace, args))
            }
        }
    }

    /// `ConeCapturedType.captureCapturedType()`.
    fn capture_captured_type(self, t: TypeId) -> Option<TypeId> {
        let TypeKind::Captured { constructor, nullable } = *t.kind() else { unreachable!() };
        let data = constructor.data();
        let captured_projection =
            data.projection.type_or_none().and_then(|x| self.capture_from_expression(x)).map(|x| wrap_projection(data.projection, x));
        let captured_super_types: Option<Box<[TypeId]>> =
            data.supertypes.get().map(|s| s.iter().map(|x| self.capture_from_expression(*x).unwrap_or(*x)).collect());
        let captured_lower_type = data.lower_type.and_then(|x| self.capture_from_expression(x));

        if captured_projection.is_none() && captured_lower_type.is_none() && captured_super_types.as_deref() == data.supertypes.get().map(|s| &s[..]) {
            return None;
        }
        let c = new_captured_constructor(CapturedConstructorData {
            projection: captured_projection.unwrap_or(data.projection),
            lower_type: captured_lower_type.or(data.lower_type),
            capture_status: data.capture_status,
            supertypes: match captured_super_types {
                Some(s) => std::sync::OnceLock::from(s),
                None => std::sync::OnceLock::new(),
            },
            type_parameter: data.type_parameter,
        });
        Some(TypeId::intern(TypeData { kind: TypeKind::Captured { constructor: c, nullable }, attrs: t.attrs().clone() }))
    }

    /// `captureArgumentsForIntersectionType()`.
    fn capture_arguments_for_intersection_type(self, t: TypeId) -> Option<Vec<CapturedArguments>> {
        let get_types_to_capture = |x: TypeId| -> SmallVec<[TypeId; 4]> {
            match x.kind() {
                TypeKind::Intersection { types, .. } => types.iter().copied().collect(),
                _ => smallvec::smallvec![x],
            }
        };
        let filtered_types_to_capture: SmallVec<[TypeId; 4]> = match (flexible_bounds(t), t.kind()) {
            (Some((lower, upper)), _) => {
                let mut all = get_types_to_capture(lower);
                all.extend(get_types_to_capture(upper));
                // distinctBy { (baseBoundByMutability ?: typeConstructor) to typeArguments }
                let mut keys: SmallVec<[CaptureKey; 4]> = SmallVec::new();
                let mut out = SmallVec::new();
                for x in all {
                    let k = (get_base_bound_fq_name_by_mutability(x).ok_or_else(|| self.type_constructor(x)), x.type_arguments());
                    if !keys.contains(&k) {
                        keys.push(k);
                        out.push(x);
                    }
                }
                out
            }
            (None, TypeKind::Intersection { types, upper_bound_for_approximation }) => {
                let mut v: SmallVec<[TypeId; 4]> = types.iter().copied().collect();
                if let Some(u) = upper_bound_for_approximation {
                    v.push(*u);
                }
                v
            }
            _ => panic!("Should not be here"),
        };

        let mut changed = false;
        let mut result = Vec::new();
        for type_to_capture in filtered_types_to_capture {
            if let Some(captured_arguments) = self.capture_arguments(type_to_capture, CaptureStatus::FromExpression) {
                changed = true;
                result.push(CapturedArguments { captured_arguments, original_type: type_to_capture });
            }
        }
        if !changed {
            return None;
        }
        Some(result)
    }
}
