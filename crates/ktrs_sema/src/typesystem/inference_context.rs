//! Port of the inference-only members of
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/types/ConeInferenceContext.kt and
//! ConeTypeContext.kt (`unwrapStubTypeVariableConstructor`, stub types for subtyping,
//! function-type helpers, `eraseContainingTypeParameters`, `extractTypeVariables`, ...),
//! core/compiler.common/src/org/jetbrains/kotlin/types/model/TypeSystemContext.kt
//! (`extractTypeOf`, `anySuperTypeConstructor`) and the erasure part of
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/types/TypeUtils.kt
//! (`eraseToUpperBoundsAssociated`, mode `FOR_EMPTY_INTERSECTION_CHECK`) from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.

use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::standard::FunctionTypeKind;
use crate::types::{ErrorKind, Projection, TypeId, TypeKind, TypeParamId, TypeVarId};

use super::checker::SupertypesPolicy;
use super::context::{TypeConstructor, TypeContext};
use super::substitution::{ConeSubstitutor, ConeSubstitutorByMap};
use super::type_utils::{self as tu, standard_types};

impl TypeContext<'_> {
    /// `TypeConstructorMarker.unwrapStubTypeVariableConstructor()`: the type variable behind a
    /// stub type that is neither a stub for subtyping nor a stub for fixation.
    #[inline]
    pub fn unwrap_stub_type_variable_constructor(self, c: TypeConstructor) -> TypeConstructor {
        match c {
            TypeConstructor::Stub { var, for_subtyping: false } => TypeConstructor::TypeVariable(var),
            _ => c,
        }
    }

    /// `TypeVariableMarker.defaultType()`.
    #[inline]
    pub fn type_variable_default_type(self, var: TypeVarId) -> TypeId {
        TypeId::of(TypeKind::TypeVariable { var, nullable: false })
    }

    /// `createStubTypeForTypeVariablesInSubtyping(typeVariable)`.
    pub fn create_stub_type_for_type_variables_in_subtyping(self, var: TypeVarId) -> TypeId {
        TypeId::of(TypeKind::Stub { var, nullable: false, for_subtyping: true })
    }

    /// `StubTypeMarker.getOriginalTypeVariable()`.
    pub fn get_original_type_variable(self, stub: TypeId) -> TypeVarId {
        match *stub.kind() {
            TypeKind::Stub { var, .. } => var,
            _ => panic!("not a stub type: {:?}", stub),
        }
    }

    /// `RigidTypeMarker.isStubTypeForVariableInSubtypingOrCaptured()` (`ConeTypeContext`):
    /// a stub type for subtyping, or a captured type whose projection is one (recursively).
    pub fn is_stub_type_for_variable_in_subtyping_or_captured(self, t: TypeId) -> bool {
        match *t.kind() {
            TypeKind::Stub { for_subtyping: true, .. } => true,
            TypeKind::Captured { constructor, .. } => match constructor.data().projection.type_or_none() {
                Some(p) => self.as_rigid_type(p).is_some_and(|r| self.is_stub_type_for_variable_in_subtyping_or_captured(r)),
                None => false,
            },
            _ => false,
        }
    }

    /// `KotlinTypeMarker.anySuperTypeConstructor(predicate)`.
    pub fn any_super_type_constructor(self, t: TypeId, mut predicate: impl FnMut(TypeId) -> bool) -> bool {
        let mut state = self.new_type_checker_state(false, true);
        state.any_supertype(self.lower_bound_if_flexible(t), &mut predicate, |_| SupertypesPolicy::LowerIfFlexible)
    }

    /// `KotlinTypeMarker.contextParameterCount()`.
    pub fn context_parameter_count(self, t: TypeId) -> usize {
        let simple = tu::unwrap_to_simple_type_using_lower_bound(t);
        // `contextParameterTypes(session)`
        if !self.is_some_function_type(simple) {
            return 0;
        }
        let expanded = self.fully_expanded_type(simple);
        let n = tu::attributes(expanded).context_function_type_params as usize;
        n.min(expanded.type_arguments().len())
    }

    /// `KotlinTypeMarker.getFunctionTypeFromSupertypes()`.
    pub fn get_function_type_from_supertypes(self, t: TypeId) -> TypeId {
        assert!(self.is_builtin_function_type_or_subtype(t), "Not a function type or subtype: {:?}", t);
        let rigid_type = self.lower_bound_if_flexible(self.fully_expanded_type(t));
        let result = if self.is_some_function_type(rigid_type) {
            Some(t)
        } else {
            match rigid_type.kind() {
                TypeKind::Captured { constructor, .. } => {
                    constructor.supertypes().iter().find_map(|s| self.get_function_type_from_supertypes_or_null(*s))
                }
                TypeKind::TypeParameter { param, .. } => {
                    self.get_upper_bounds(*param).iter().find_map(|s| self.get_function_type_from_supertypes_or_null(*s))
                }
                TypeKind::Intersection { types, .. } => types.iter().find_map(|s| self.get_function_type_from_supertypes_or_null(*s)),
                _ => {
                    let mut functional_supertype = None;
                    self.any_super_type_constructor(rigid_type, |x| {
                        let Some(supers) = self.fast_corresponding_supertypes(rigid_type, self.type_constructor_rigid(x)) else {
                            return false;
                        };
                        supers.iter().any(|&super_type| {
                            let is_function = self.is_some_function_type(super_type);
                            if is_function {
                                functional_supertype = Some(super_type);
                            }
                            is_function
                        })
                    });
                    functional_supertype
                }
            }
        };
        result.unwrap_or_else(|| panic!("Failed to find functional supertype for {:?}", rigid_type))
    }

    fn get_function_type_from_supertypes_or_null(self, t: TypeId) -> Option<TypeId> {
        if self.is_builtin_function_type_or_subtype(t) {
            Some(self.get_function_type_from_supertypes(t))
        } else {
            None
        }
    }

    /// `KotlinTypeMarker.extractArgumentsForFunctionTypeOrSubtype()` (without the return type).
    pub fn extract_arguments_for_function_type_or_subtype(self, t: TypeId) -> SmallVec<[TypeId; 4]> {
        let built_in_function_type = self.get_function_type_from_supertypes(t);
        let n = self.arguments_count(built_in_function_type);
        (0..n.saturating_sub(1))
            .map(|index| match self.get_argument(built_in_function_type, index).type_or_none() {
                Some(x) => x,
                None => standard_types().nullable_any,
            })
            .collect()
    }

    /// `KotlinTypeMarker.functionTypeKind()` (lower bound, no expansion beyond `functionTypeKind(session)`).
    pub fn function_type_kind_of(self, t: TypeId) -> Option<FunctionTypeKind> {
        self.function_type_kind(self.lower_bound_if_flexible(t))
    }

    /// `extractTypeOf(to, getIfApplicable)`: walks type arguments (not the type itself).
    fn extract_type_of<T: PartialEq>(self, t: TypeId, to: &mut Vec<T>, get_if_applicable: &mut dyn FnMut(TypeConstructor) -> Option<T>) {
        for i in 0..self.arguments_count(t) {
            let Some(argument_type) = self.get_argument(t, i).type_or_none() else { continue };
            match get_if_applicable(self.type_constructor(argument_type)) {
                Some(x) => {
                    if !to.contains(&x) {
                        to.push(x);
                    }
                }
                None => {
                    if self.arguments_count(argument_type) != 0 {
                        self.extract_type_of(argument_type, to, get_if_applicable);
                    }
                }
            }
        }
    }

    /// `KotlinTypeMarker.extractTypeVariables()` (insertion-ordered set; the type itself is
    /// not included, only nested arguments).
    pub fn extract_type_variables(self, t: TypeId) -> Vec<TypeVarId> {
        let mut result = Vec::new();
        self.extract_type_of(t, &mut result, &mut |c| match c {
            TypeConstructor::TypeVariable(v) => Some(v),
            _ => None,
        });
        result
    }

    /// `KotlinTypeMarker.extractTypeParameters()`.
    pub fn extract_type_parameters(self, t: TypeId) -> Vec<TypeParamId> {
        let mut result = Vec::new();
        if let Some(p) = self.get_type_parameter_classifier(self.type_constructor(t)) {
            result.push(p);
        }
        self.extract_type_of(t, &mut result, &mut |c| self.get_type_parameter_classifier(c));
        result
    }

    /// `KotlinTypeMarker.eraseContainingTypeParameters()`.
    pub fn erase_containing_type_parameters(self, t: TypeId) -> TypeId {
        let mut eraser = UpperBoundEraser { ctx: self, cache: FxHashMap::default(), recursion_markers: FxHashSet::default() };
        let type_parameter_erasure_map: SmallVec<[(TypeParamId, TypeId); 4]> =
            self.extract_type_parameters(t).into_iter().map(|p| (p, eraser.erase_to_upper_bound(p))).collect();
        let substitutor = ConeSubstitutorByMap::create(type_parameter_erasure_map, false);
        let substitute = |x: TypeId| match &substitutor {
            Some(s) => s.substitute_or_self(self, x),
            None => x,
        };
        if self.arguments_count(t) != 0 {
            self.replace_arguments_deeply(t, &mut |arg| {
                let Some(ty) = arg.type_or_none() else { return arg };
                if self.get_type_parameter_classifier(self.type_constructor(ty)).is_some() {
                    Projection::Out(substitute(ty))
                } else {
                    arg
                }
            })
        } else if self.is_type_parameter_type_constructor(self.type_constructor(t)) {
            substitute(t)
        } else {
            t
        }
    }
}

/// `FirTypeParameter.eraseToUpperBound(session, cache, FOR_EMPTY_INTERSECTION_CHECK)` with its
/// cache. Upstream marks a parameter being erased with a `ConeErrorType` carrying
/// `ConeRecursiveTypeParameterDuringErasureError`; here the marker error types are remembered
/// by their error id.
struct UpperBoundEraser<'a> {
    ctx: TypeContext<'a>,
    cache: FxHashMap<TypeParamId, TypeId>,
    recursion_markers: FxHashSet<u32>,
}

impl UpperBoundEraser<'_> {
    fn erase_to_upper_bound(&mut self, p: TypeParamId) -> TypeId {
        if let Some(t) = self.cache.get(&p) {
            return *t;
        }
        // Mark to avoid loops.
        let marker = TypeId::error(ErrorKind::Other(format!("Recursive type parameter during erasure: {}", p.name().as_str()).into()));
        let TypeKind::Error { id, .. } = *marker.kind() else { unreachable!() };
        self.recursion_markers.insert(id);
        self.cache.insert(p, marker);
        let bounds = self.ctx.get_upper_bounds(p);
        let erased: SmallVec<[TypeId; 2]> = bounds.iter().map(|b| self.erase_as_upper_bound(*b)).collect();
        let result = self.ctx.intersect_types(&erased);
        self.cache.insert(p, result);
        result
    }

    fn is_recursion_marker(&self, t: TypeId) -> bool {
        matches!(*t.kind(), TypeKind::Error { id, .. } if self.recursion_markers.contains(&id))
    }

    fn erase_as_upper_bound(&mut self, t: TypeId) -> TypeId {
        let ctx = self.ctx;
        match *t.kind() {
            TypeKind::Class { .. } | TypeKind::Error { .. } => self.erase_arguments_deeply(t),
            TypeKind::Flexible { lower, upper } => {
                let l = self.erase_as_upper_bound(lower);
                let u = self.erase_as_upper_bound(upper);
                ctx.cone_flexible_or_simple_type(l, u, false)
            }
            TypeKind::TypeParameter { param, nullable } => {
                let erased = self.erase_to_upper_bound(param);
                if nullable {
                    ctx.with_nullability(erased, true)
                } else {
                    erased
                }
            }
            TypeKind::DefinitelyNotNull { original } => {
                let erased = self.erase_as_upper_bound(original);
                ctx.make_cone_type_definitely_not_null_or_not_null(erased, false, false)
            }
            _ => panic!("unexpected Java type parameter upper bound kind: {:?}", t),
        }
    }

    fn erase_arguments_deeply(&mut self, t: TypeId) -> TypeId {
        let ctx = self.ctx;
        ctx.replace_arguments_deeply(t, &mut |arg| {
            let Some(ty) = arg.type_or_none() else { return arg };
            let Some(p) = ctx.get_type_parameter_classifier(ctx.type_constructor(ty)) else { return arg };
            let erased = self.erase_to_upper_bound(p);
            if self.is_recursion_marker(erased) {
                return Projection::Star;
            }
            Projection::Out(erased)
        })
    }
}
