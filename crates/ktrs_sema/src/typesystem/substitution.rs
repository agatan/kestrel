//! Port of compiler/fir/cones/src/org/jetbrains/kotlin/fir/resolve/substitution/ConeSubstitutor.kt
//! and compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/substitution/
//! {AbstractConeSubstitutor, ConeSubstitutorByMap, ChainedSubstitutor,
//! ConeTypeSubstitutorByTypeConstructor, SubstitutionUtilities}.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! `ConeSubstitutor.Empty` is `EmptySubstitutor`; factories that may return `Empty` upstream
//! return `Option` here (`None` = `Empty`) where the concrete type matters for performance.

use smallvec::SmallVec;

use crate::types::{CapturedConstructorData, Projection, TypeId, TypeKind, TypeParamId};

use super::attrs;
use super::context::{TypeConstructor, TypeContext};
use super::type_utils::{self as tu, attributes, flexible_bounds};

/// `ConeSubstitutor`.
pub trait ConeSubstitutor {
    /// `substituteOrNull(type)`: `None` when nothing changed.
    fn substitute_or_null(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId>;

    /// `substituteArgument(projection, index)`.
    fn substitute_argument(&self, ctx: TypeContext<'_>, projection: Projection, index: usize) -> Option<Projection>;

    /// `substituteOrSelf(type)`.
    fn substitute_or_self(&self, ctx: TypeContext<'_>, t: TypeId) -> TypeId {
        self.substitute_or_null(ctx, t).unwrap_or(t)
    }

    /// `this == ConeSubstitutor.Empty`.
    fn is_empty(&self) -> bool {
        false
    }
}

/// `ConeSubstitutor.Empty`.
pub struct EmptySubstitutor;

impl ConeSubstitutor for EmptySubstitutor {
    fn substitute_or_null(&self, _ctx: TypeContext<'_>, _t: TypeId) -> Option<TypeId> {
        None
    }
    fn substitute_argument(&self, _ctx: TypeContext<'_>, _projection: Projection, _index: usize) -> Option<Projection> {
        None
    }
    fn substitute_or_self(&self, _ctx: TypeContext<'_>, t: TypeId) -> TypeId {
        t
    }
    fn is_empty(&self) -> bool {
        true
    }
}

/// `AbstractConeSubstitutor`: implementors provide `substituteType`; the recursive structure
/// walk is shared (blanket `ConeSubstitutor` impl).
pub trait AbstractConeSubstitutor {
    /// `substituteType(type)`: the substitution of this exact type, or `None` to recurse.
    fn substitute_type(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId>;
}

impl<S: AbstractConeSubstitutor> ConeSubstitutor for S {
    fn substitute_argument(&self, ctx: TypeContext<'_>, projection: Projection, _index: usize) -> Option<Projection> {
        let t = projection.type_or_none()?;
        let new_type = self.substitute_or_null(ctx, t)?;
        Some(wrap_projection(projection, new_type))
    }

    fn substitute_or_null(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        let new_type = self.substitute_type(ctx, t);

        if let (Some(new), TypeKind::DefinitelyNotNull { .. }) = (new_type, t.kind()) {
            return Some(ctx.make_cone_type_definitely_not_null_or_not_null(new, false, false));
        }

        let substituted_type = new_type.or_else(|| substitute_recursive(self, ctx, t));

        // Don't substitute attributes of flexible types because their bounds will be processed individually.
        let substituted_attributes_of_unsubstituted_type =
            if flexible_bounds(t).is_none() { attrs::transform_types_with(&attributes(t), |x| self.substitute_or_null(ctx, x)) } else { None };
        let substituted_attributes = substituted_attributes_of_unsubstituted_type.map(|it| match substituted_type {
            // ConeAttribute.add favors the RHS, so the substituted attributes go there.
            Some(s) => attrs::add(&attributes(s), &it),
            None => it,
        });

        if substituted_type.is_none() && substituted_attributes.is_none() {
            return None;
        }
        let mut result = substituted_type.unwrap_or(t);
        if let Some(a) = substituted_attributes {
            result = tu::with_attributes(result, a);
        }
        Some(result)
    }
}

fn substitute_recursive<S: ConeSubstitutor + ?Sized>(s: &S, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
    match t.kind() {
        TypeKind::Class { .. } | TypeKind::Error { .. } => substitute_arguments(s, ctx, t),
        TypeKind::TypeParameter { .. } | TypeKind::TypeVariable { .. } => None,
        TypeKind::Flexible { .. } | TypeKind::Dynamic { .. } => ctx.map_types_or_null(t, false, |b| s.substitute_or_null(ctx, b)),
        TypeKind::Captured { .. } => substitute_captured(t, &mut |x| s.substitute_or_null(ctx, x)),
        TypeKind::DefinitelyNotNull { original } => substitute_original(s, ctx, *original),
        TypeKind::Intersection { types, upper_bound_for_approximation } => {
            // `substituteIntersectedTypes`
            let mut something_is_substituted = false;
            let substituted_types: SmallVec<[TypeId; 4]> = types
                .iter()
                .map(|x| match s.substitute_or_null(ctx, *x) {
                    Some(n) => {
                        something_is_substituted = true;
                        n
                    }
                    None => *x,
                })
                .collect();
            let substituted_upper_bound = upper_bound_for_approximation.and_then(|u| s.substitute_or_null(ctx, u));
            if !something_is_substituted && substituted_upper_bound.is_none() {
                return None;
            }
            Some(super::intersector::intersect_types(ctx, &substituted_types, substituted_upper_bound.or(*upper_bound_for_approximation)))
        }
        TypeKind::Stub { .. } | TypeKind::IntegerLiteral { .. } => None,
    }
}

/// `ConeDefinitelyNotNullType.substituteOriginal()`.
fn substitute_original<S: ConeSubstitutor + ?Sized>(s: &S, ctx: TypeContext<'_>, original: TypeId) -> Option<TypeId> {
    let substituted_original = s.substitute_or_null(ctx, original)?;
    let substituted = ctx.with_nullability_full(
        substituted_original,
        false,
        Some(attrs::add(&attributes(substituted_original), &attributes(original))),
        true,
    );
    Some(ctx.create_definitely_not_null(substituted, true).unwrap_or(substituted))
}

/// `ConeSimpleKotlinType.substituteArguments()`.
fn substitute_arguments<S: ConeSubstitutor + ?Sized>(s: &S, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
    let args = t.type_arguments();
    let mut new_arguments: Option<SmallVec<[Projection; 4]>> = None;
    for (index, arg) in args.iter().enumerate() {
        if let Some(n) = s.substitute_argument(ctx, *arg, index) {
            new_arguments.get_or_insert_with(|| args.iter().copied().collect())[index] = n;
        }
    }
    let new_arguments = new_arguments?;
    Some(tu::with_arguments(t, &new_arguments))
}

/// `wrapProjection(old, newType)`.
#[inline]
pub fn wrap_projection(old: Projection, new_type: TypeId) -> Projection {
    tu::replace_projection_type(old, new_type)
}

/// `ConeCapturedType.substitute(f)` (SubstitutionUtilities.kt).
pub fn substitute_captured(t: TypeId, f: &mut dyn FnMut(TypeId) -> Option<TypeId>) -> Option<TypeId> {
    let TypeKind::Captured { constructor, nullable } = *t.kind() else { panic!("substitute_captured on {:?}", t) };
    let data = constructor.data();
    let inner_type = data.lower_type.or(data.projection.type_or_none());
    // TODO(KT-64024) upstream: this early return ignores potential substitution in supertypes.
    let substituted_inner_type = f(inner_type?)?;
    if matches!(substituted_inner_type.kind(), TypeKind::Captured { .. }) {
        return Some(substituted_inner_type);
    }
    let substituted_super_types: Option<Box<[TypeId]>> = data.supertypes.get().map(|s| s.iter().map(|x| f(*x).unwrap_or(*x)).collect());

    let new = super::capturing::new_captured_constructor(CapturedConstructorData {
        projection: wrap_projection(data.projection, substituted_inner_type),
        lower_type: if data.lower_type.is_some() { Some(substituted_inner_type) } else { None },
        capture_status: data.capture_status,
        supertypes: match substituted_super_types {
            Some(s) => std::sync::OnceLock::from(s),
            None => std::sync::OnceLock::new(),
        },
        type_parameter: data.type_parameter,
    });
    Some(TypeId::intern(crate::types::TypeData { kind: TypeKind::Captured { constructor: new, nullable }, attrs: t.attrs().clone() }))
}

/// `AbstractConeSubstitutor.updateNullabilityIfNeeded(originalType)`.
pub fn update_nullability_if_needed(ctx: TypeContext<'_>, t: TypeId, original: TypeId) -> TypeId {
    if matches!(original.kind(), TypeKind::DefinitelyNotNull { .. }) {
        ctx.with_nullability(t, false)
    } else if tu::is_marked_nullable(original) {
        ctx.with_nullability(t, true)
    } else {
        t
    }
}

/// `ConeSubstitutorByMap`: substitution of type parameters. Lookups are linear: maps are
/// small (the type parameters of one declaration).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConeSubstitutorByMap {
    pub substitution: SmallVec<[(TypeParamId, TypeId); 4]>,
}

impl ConeSubstitutorByMap {
    /// `ConeSubstitutorByMap.create(substitution, session, allowIdenticalSubstitution)`;
    /// `None` is `ConeSubstitutor.Empty`.
    pub fn create(substitution: SmallVec<[(TypeParamId, TypeId); 4]>, allow_identical_substitution: bool) -> Option<ConeSubstitutorByMap> {
        if substitution.is_empty() {
            return None;
        }
        if !allow_identical_substitution {
            // If all arguments match parameters, then substitutor isn't needed
            let substitution_is_identical = substitution
                .iter()
                .all(|(p, a)| matches!(a.kind(), TypeKind::TypeParameter { param, nullable: false } if param == p));
            if substitution_is_identical {
                return None;
            }
        }
        Some(ConeSubstitutorByMap { substitution })
    }

    pub fn get(&self, p: TypeParamId) -> Option<TypeId> {
        self.substitution.iter().find(|(q, _)| *q == p).map(|(_, t)| *t)
    }
}

impl AbstractConeSubstitutor for ConeSubstitutorByMap {
    fn substitute_type(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        let TypeKind::TypeParameter { param, .. } = t.kind() else { return None };
        let new = self.get(*param)?;
        Some(tu::with_combined_attributes_from(update_nullability_if_needed(ctx, new, t), t))
    }
}

/// `substitutorByMap(substitution, session, allowIdenticalSubstitution)` as a boxed substitutor.
pub fn substitutor_by_map(substitution: SmallVec<[(TypeParamId, TypeId); 4]>, allow_identical_substitution: bool) -> Box<dyn ConeSubstitutor> {
    match ConeSubstitutorByMap::create(substitution, allow_identical_substitution) {
        Some(s) => Box::new(s),
        None => Box::new(EmptySubstitutor),
    }
}

/// `ChainedSubstitutor`.
pub struct ChainedSubstitutor {
    pub first: Box<dyn ConeSubstitutor>,
    pub second: Box<dyn ConeSubstitutor>,
}

impl ChainedSubstitutor {
    /// `ChainedSubstitutor(first, second)` / `first.chain(second)`.
    pub fn chain(first: Box<dyn ConeSubstitutor>, second: Box<dyn ConeSubstitutor>) -> Box<dyn ConeSubstitutor> {
        if first.is_empty() {
            return second;
        }
        if second.is_empty() {
            return first;
        }
        Box::new(ChainedSubstitutor { first, second })
    }
}

impl ConeSubstitutor for ChainedSubstitutor {
    fn substitute_or_null(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        if let Some(r) = self.first.substitute_or_null(ctx, t) {
            return Some(self.second.substitute_or_self(ctx, r));
        }
        self.second.substitute_or_null(ctx, t)
    }

    fn substitute_argument(&self, ctx: TypeContext<'_>, projection: Projection, index: usize) -> Option<Projection> {
        let first_result = self.first.substitute_argument(ctx, projection, index);
        self.second.substitute_argument(ctx, first_result.unwrap_or(projection), index).or(first_result)
    }
}

/// `ConeTypeSubstitutorByTypeConstructor` (`createTypeSubstitutorByTypeConstructor`).
#[derive(Clone, Debug)]
pub struct ConeTypeSubstitutorByTypeConstructor {
    map: Vec<(TypeConstructor, TypeId)>,
    approximate_integer_literals: bool,
}

impl ConeTypeSubstitutorByTypeConstructor {
    pub fn new(map: Vec<(TypeConstructor, TypeId)>, approximate_integer_literals: bool) -> Self {
        ConeTypeSubstitutorByTypeConstructor { map, approximate_integer_literals }
    }

    /// `createTypeSubstitutorByTypeConstructor(map, context, approximateIntegerLiterals)`.
    pub fn create(map: Vec<(TypeConstructor, TypeId)>, approximate_integer_literals: bool) -> Box<dyn ConeSubstitutor> {
        if map.is_empty() {
            return Box::new(EmptySubstitutor);
        }
        Box::new(Self::new(map, approximate_integer_literals))
    }
}

impl AbstractConeSubstitutor for ConeTypeSubstitutorByTypeConstructor {
    fn substitute_type(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        if !tu::is_lookup_tag_based(t) && !matches!(t.kind(), TypeKind::Stub { .. } | TypeKind::TypeVariable { .. }) {
            return None;
        }
        // Only class and error keys can match the constructor of an expanded type alias.
        let class_keys = self.map.iter().any(|(k, _)| matches!(k, TypeConstructor::Class(_) | TypeConstructor::Error(_)));
        let c = if class_keys { ctx.type_constructor(t) } else { ctx.non_class_type_constructor(t) };
        let new = self.map.iter().find(|(k, _)| *k == c).map(|(_, v)| *v)?;
        let approximated = if self.approximate_integer_literals { super::integer_literals::approximate_integer_literal_type(new, None) } else { new };
        Some(tu::with_combined_attributes_from(update_nullability_if_needed(ctx, approximated, t), t))
    }
}

/// `createSubstitutionFromSubtypingStubTypesToTypeVariables()`.
pub struct StubTypesToTypeVariablesSubstitutor;

impl AbstractConeSubstitutor for StubTypesToTypeVariablesSubstitutor {
    fn substitute_type(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        match *t.kind() {
            TypeKind::Stub { var, for_subtyping: true, .. } => {
                Some(ctx.with_nullability_of(TypeId::of(TypeKind::TypeVariable { var, nullable: false }), t))
            }
            _ => None,
        }
    }
}

/// `removeTypeVariableTypes(typeContext, TypeVariableReplacement.TypeParameter)`
/// (fir/semantics.api .../resolve/calls/TypeVariableTypeRemovingSubstitutor.kt): type variables
/// become their original type parameters, other type variables error types.
pub fn remove_type_variable_types_to_type_parameters(ctx: TypeContext<'_>, t: TypeId) -> TypeId {
    TypeVariableTypeRemovingSubstitutor.substitute_or_self(ctx, t)
}

/// `removeTypeVariableTypes(typeContext, TypeVariableReplacement.ErrorType, skipped)`: type
/// variables of type parameters become uninferred error types of their type parameter, other
/// type variables error types of an unknown lambda parameter or return type (by the name of the
/// variable: `return_type_variable_name`); variables in `skipped` stay.
pub fn remove_type_variable_types_to_errors(ctx: TypeContext<'_>, t: TypeId, return_type_variable_name: &str, skipped: &[crate::types::TypeVarId]) -> TypeId {
    TypeVariableTypeToErrorSubstitutor { return_type_variable_name, skipped }.substitute_or_self(ctx, t)
}

struct TypeVariableTypeToErrorSubstitutor<'a> {
    return_type_variable_name: &'a str,
    skipped: &'a [crate::types::TypeVarId],
}

impl AbstractConeSubstitutor for TypeVariableTypeToErrorSubstitutor<'_> {
    fn substitute_type(&self, ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        match *t.kind() {
            TypeKind::TypeVariable { var, nullable } if !self.skipped.contains(&var) => Some(match var.data().original_type_parameter {
                // `ConeCannotInferTypeParameterType`, `isUninferredParameter = true`
                Some(p) => {
                    let delegated = tu::with_attributes(TypeId::type_parameter(p, nullable), attributes(t).into_owned());
                    TypeId::error_with(crate::types::ErrorKind::Uninferred(Some(p)), Some(delegated), None)
                }
                None => {
                    let is_return_type = var.data().debug_name.as_str() == self.return_type_variable_name;
                    // `ConeUnknownLambdaParameterTypeDiagnostic(isReturnType)`
                    let reason = if is_return_type { "Unknown lambda return type" } else { "Unknown lambda parameter type" };
                    TypeId::error(crate::types::ErrorKind::Other(reason.into()))
                }
            }),
            // `Tv & Any` with `Tv` replaced by an uninferred type parameter stays definitely not null.
            TypeKind::DefinitelyNotNull { original } => {
                let substituted = self.substitute_or_self(ctx, original);
                matches!(substituted.kind(), TypeKind::Error { kind, .. } if matches!(**kind, crate::types::ErrorKind::Uninferred(_)))
                    .then(|| TypeId::of(TypeKind::DefinitelyNotNull { original: substituted }))
            }
            _ => None,
        }
    }
}

struct TypeVariableTypeRemovingSubstitutor;

impl AbstractConeSubstitutor for TypeVariableTypeRemovingSubstitutor {
    fn substitute_type(&self, _ctx: TypeContext<'_>, t: TypeId) -> Option<TypeId> {
        let TypeKind::TypeVariable { var, nullable } = *t.kind() else { return None };
        Some(match var.data().original_type_parameter {
            Some(p) => tu::with_attributes(TypeId::type_parameter(p, nullable), attributes(t).into_owned()),
            // `ConeUnknownLambdaParameterTypeDiagnostic`
            None => TypeId::error(crate::types::ErrorKind::Other("Unknown lambda parameter type".into())),
        })
    }
}
