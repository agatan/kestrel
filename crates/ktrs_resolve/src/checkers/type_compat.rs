//! Type compatibility helpers of cast and equality checkers.
//!
//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {FirTypeCompatibilityHelpers,FirCastDiagnosticsHelpers}.kt, `collectUpperBounds`
//! (compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/TypeUtils.kt) and `doUnify`
//! (compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/types/TypeUnification.kt) from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_sema::hir::{ClassKind, ExprKind, Modality, SmartcastStability};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags, ClassSymbol};
use ktrs_sema::typesystem::approximator::{ConeTypeApproximator, TypeApproximatorConfiguration};
use ktrs_sema::typesystem::checker::TypeCheckerState;
use ktrs_sema::typesystem::substitution::substitutor_by_map;
use ktrs_sema::typesystem::type_utils::{is_marked_or_flexibly_nullable, replace_arguments_with_star_projections, standard_types};
use ktrs_sema::typesystem::{AbstractTypeChecker, NoHooks};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};

use super::context::{CheckerContext, ExprNode};
use super::helpers::{can_have_subtypes_according_to_k1, class_symbol, fully_expanded};
use crate::java::class_map::java_to_kotlin_class_map;

/// `TypeInfo`.
#[derive(Clone, Debug)]
pub struct TypeInfo {
    pub ty: TypeId,
    pub not_null_type: TypeId,
    pub direct_type: TypeId,
    pub is_enum_class: bool,
    pub is_primitive: bool,
    pub is_builtin: bool,
    pub is_inline_value_class: bool,
    pub is_annotation_class: bool,
    pub is_data_class_or_object: bool,
    pub is_final: bool,
    pub is_class: bool,
    pub can_have_subtypes_according_to_k1: bool,
}

impl TypeInfo {
    pub fn is_value_class(&self) -> bool {
        // `isFullValueClassOrObject` needs `FullValueClasses` (not enabled by default).
        self.is_inline_value_class
    }
    pub fn is_structural_class(&self) -> bool {
        self.is_value_class() || self.is_data_class_or_object || self.is_enum_class || self.is_annotation_class
    }
    /// `isNullableEnum`.
    pub fn is_nullable_enum(&self) -> bool {
        self.is_enum_class && is_marked_or_flexibly_nullable(self.ty)
    }
    /// `isIdentityLess` (`FirIdentityLessPlatformDeterminer.Default`: primitives).
    pub fn is_identity_less(&self) -> bool {
        self.is_primitive || self.is_value_class()
    }
    pub fn is_not_null_primitive(&self) -> bool {
        self.is_primitive && !is_marked_or_flexibly_nullable(self.ty)
    }
}

/// `collectUpperBounds`: the class-like upper bounds of a type.
pub fn collect_upper_bounds(ctx: &CheckerContext<'_>, t: TypeId) -> Vec<TypeId> {
    let mut out: Vec<TypeId> = Vec::new();
    let mut seen: Vec<TypeId> = Vec::new();
    fn collect(ctx: &CheckerContext<'_>, t: TypeId, out: &mut Vec<TypeId>, seen: &mut Vec<TypeId>) {
        if seen.contains(&t) {
            return;
        }
        seen.push(t);
        match t.kind() {
            TypeKind::Error { .. } => {}
            TypeKind::Class { .. } => {
                if !out.contains(&t) {
                    out.push(t);
                }
            }
            TypeKind::TypeParameter { param, nullable } => {
                for b in ctx.with_types(|c| c.get_upper_bounds(*param)) {
                    let nb = ctx.with_types(|c| c.with_nullability(*b, c.is_nullable_type(*b) || *nullable));
                    collect(ctx, nb, out, seen);
                }
            }
            TypeKind::TypeVariable { var, .. } => {
                if let Some(p) = var.data().original_type_parameter {
                    for b in ctx.with_types(|c| c.get_upper_bounds(p)) {
                        collect(ctx, *b, out, seen);
                    }
                }
            }
            TypeKind::DefinitelyNotNull { original } => collect(ctx, *original, out, seen),
            TypeKind::Intersection { types, .. } => types.iter().for_each(|x| collect(ctx, *x, out, seen)),
            TypeKind::Flexible { upper, .. } | TypeKind::Dynamic { upper, .. } => collect(ctx, *upper, out, seen),
            TypeKind::Captured { constructor, .. } => constructor.supertypes().iter().for_each(|x| collect(ctx, *x, out, seen)),
            TypeKind::IntegerLiteral { .. } => {
                // `ConeIntegerConstantOperatorType.getApproximatedType()`.
                let approximated = final_approximation_or_self(ctx, t);
                if approximated != t {
                    collect(ctx, approximated, out, seen);
                }
            }
            TypeKind::Stub { .. } => panic!("{t:?} should not reach collectUpperBounds"),
        }
    }
    collect(ctx, t, &mut out, &mut seen);
    out
}

/// `ConeKotlinType.toTypeInfo(session)`.
pub fn to_type_info(ctx: &CheckerContext<'_>, t: TypeId) -> TypeInfo {
    let bounds: Vec<TypeId> = collect_upper_bounds(ctx, t).into_iter().map(replace_arguments_with_star_projections).collect();
    let ty = if bounds.is_empty() { standard_types().nullable_any } else { fully_expanded(ctx, ctx.with_types(|c| c.intersect_types(&bounds))) };
    let not_null_type = ctx.with_types(|c| c.with_nullability(ty, false));
    let symbols: Vec<ClassSymbol> = bounds.iter().filter_map(|b| class_symbol(ctx, *b)).collect();
    let ids = standard_class_ids();
    let kind = |s: ClassSymbol| ctx.r.class_kind(s);
    let status = |s: ClassSymbol| ctx.r.class_status(s);
    let is_enum = |s: ClassSymbol| kind(s) == Some(ClassKind::EnumClass);
    let is_class = |s: ClassSymbol| kind(s) != Some(ClassKind::Interface);
    TypeInfo {
        ty,
        not_null_type,
        direct_type: t,
        is_enum_class: symbols.iter().any(|s| is_enum(*s)),
        is_primitive: bounds.iter().any(|b| b.class_id().is_some_and(|c| ids.is_primitive_type(c))),
        is_builtin: symbols.iter().any(|s| ids.is_primitive_type(s.class_id()) || s.class_id() == ids.string || is_enum(*s)),
        is_inline_value_class: symbols.iter().any(|s| status(*s).has(status_flags::VALUE_CLASS)),
        is_annotation_class: symbols.iter().any(|s| kind(*s) == Some(ClassKind::AnnotationClass)),
        is_data_class_or_object: symbols.iter().any(|s| status(*s).has(status_flags::DATA)),
        is_final: symbols.iter().any(|s| is_class(*s) && status(*s).modality == Modality::Final),
        is_class: symbols.iter().any(|s| is_class(*s)),
        can_have_subtypes_according_to_k1: can_have_subtypes_according_to_k1(ctx, ctx.with_types(|c| c.with_nullability(t, false))),
    }
}

/// `finalApproximationOrSelf`.
pub fn final_approximation_or_self(ctx: &CheckerContext<'_>, t: TypeId) -> TypeId {
    ctx.with_types(|c| ConeTypeApproximator::new(c).approximate_to_super_type(t, TypeApproximatorConfiguration::FinalApproximationAfterResolutionAndInference))
        .unwrap_or(t)
}

/// `ArgumentInfo`.
pub struct ArgumentInfo<'a> {
    /// The argument with a stable type (an unstable smart cast is unwrapped).
    pub argument: ExprNode<'a>,
    pub user_type: TypeId,
    pub original_type: TypeId,
    pub smart_cast_type: TypeId,
}

impl ArgumentInfo<'_> {
    pub fn is_smart_cast(&self) -> bool {
        matches!(self.argument.expr.kind, ExprKind::SmartCast { .. })
    }
}

/// `FirExpression.toArgumentInfo()`; `None` when the expression has no type.
pub fn to_argument_info<'a>(ctx: &CheckerContext<'_>, e: ExprNode<'a>) -> Option<ArgumentInfo<'a>> {
    let stable = match &e.expr.kind {
        ExprKind::SmartCast { original, stability, .. } if *stability != SmartcastStability::StableValue => e.at(*original),
        _ => e,
    };
    let user_type = final_approximation_or_self(ctx, stable.ty()?);
    let mut most_original = stable;
    while let ExprKind::SmartCast { original, .. } = &most_original.expr.kind {
        most_original = most_original.at(*original);
    }
    let original_type = final_approximation_or_self(ctx, fully_expanded(ctx, most_original.ty()?));
    let smart_cast_type = fully_expanded(ctx, user_type);
    Some(ArgumentInfo { argument: stable, user_type, original_type, smart_cast_type })
}

/// `getCounterpartRelativelyToPlatform`: the Kotlin class of a mapped Java class or the Java class
/// of a mapped Kotlin class, with the same arguments and nullability.
fn counterpart(t: TypeId) -> Option<TypeId> {
    let TypeKind::Class { class, args, nullable } = t.kind() else { return None };
    let map = java_to_kotlin_class_map();
    let other = map.map_java_to_kotlin(class.as_fq_name()).or_else(|| map.map_kotlin_to_java(class.as_fq_name()))?;
    Some(TypeId::class_with_attrs(other, args.clone(), *nullable, t.attrs().clone()))
}

/// `ConeKotlinType.isSubtypeOf(superType, session)` (stub types equal to anything).
pub fn is_subtype_of_session(ctx: &CheckerContext<'_>, sub: TypeId, sup: TypeId) -> bool {
    ctx.with_types(|c| AbstractTypeChecker::is_subtype_of_ctx(c, sub, sup, true))
}

/// `TypeInfo.isSubtypeOf(other)`.
fn info_is_subtype_of(ctx: &CheckerContext<'_>, a: &TypeInfo, b: &TypeInfo) -> bool {
    is_subtype_of_session(ctx, a.not_null_type, b.not_null_type) || counterpart(b.not_null_type).is_some_and(|c| is_subtype_of_session(ctx, a.not_null_type, c))
}

pub fn are_unrelated(ctx: &CheckerContext<'_>, a: &TypeInfo, b: &TypeInfo) -> bool {
    !info_is_subtype_of(ctx, a, b) && !info_is_subtype_of(ctx, b, a)
}

pub fn are_related(ctx: &CheckerContext<'_>, a: &TypeInfo, b: &TypeInfo) -> bool {
    !are_unrelated(ctx, a, b)
}

/// `shouldReportAsPerRules1`.
pub fn should_report_as_per_rules1(ctx: &CheckerContext<'_>, l: &TypeInfo, r: &TypeInfo) -> bool {
    let one_is_final = l.is_final || r.is_final;
    let both_are_concrete = matches!(l.ty.kind(), TypeKind::Class { .. }) && matches!(r.ty.kind(), TypeKind::Class { .. });
    let both_are_classes = l.is_class && r.is_class;
    if one_is_final || (both_are_concrete && both_are_classes) {
        are_unrelated(ctx, l, r)
    } else {
        false
    }
}

/// `isCaseMissedByK1Intersector`.
pub fn is_case_missed_by_k1_intersector(a: &TypeInfo, b: &TypeInfo) -> bool {
    a.can_have_subtypes_according_to_k1 && b.can_have_subtypes_according_to_k1
}

/// `isCaseMissedByAdditionalK1IncompatibleEnumsCheck`.
pub fn is_case_missed_by_additional_k1_incompatible_enums_check(ctx: &CheckerContext<'_>, a: TypeId, b: TypeId) -> bool {
    let is_enum = |t: TypeId| class_symbol(ctx, t).is_some_and(|s| ctx.r.class_kind(s) == Some(ClassKind::EnumClass));
    let is_class = |t: TypeId| class_symbol(ctx, t).is_some();
    let is_nothing_or_nullable_nothing = |t: TypeId| t.class_id() == Some(standard_class_ids().nothing);
    if !is_enum(a) && !is_enum(b) {
        true
    } else if is_marked_or_flexibly_nullable(a) && is_marked_or_flexibly_nullable(b) {
        true
    } else if is_nothing_or_nullable_nothing(a) || is_nothing_or_nullable_nothing(b) {
        true
    } else {
        !is_class(a) || !is_class(b)
    }
}

/// `isNonReifiedTypeParameter`.
fn is_non_reified_type_parameter(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::TypeParameter { param, .. } if !param.data().is_reified)
}

/// `isUpcast`.
pub fn is_upcast(ctx: &CheckerContext<'_>, candidate: TypeId, target: TypeId) -> bool {
    ctx.with_types(|c| AbstractTypeChecker::is_subtype_of_ctx(c, candidate, target, false))
}

/// `isCastErased(supertype, subtype)`.
pub fn is_cast_erased(ctx: &CheckerContext<'_>, supertype: TypeId, subtype: TypeId) -> bool {
    let non_reified = is_non_reified_type_parameter(subtype);
    let upcast = is_upcast(ctx, supertype, subtype);
    if non_reified && !upcast {
        let can_be_null = ctx.with_types(|c| c.can_be_null(subtype, false));
        let nullable_to_dnn = !can_be_null && ctx.with_types(|c| c.with_nullability(supertype, false)) == subtype;
        if !nullable_to_dnn {
            return true;
        }
    }
    if (!supertype.is_error() && supertype.is_marked_nullable()) || (!subtype.is_error() && subtype.is_marked_nullable()) {
        let (a, b) = ctx.with_types(|c| (c.with_nullability(supertype, false), c.with_nullability(subtype, false)));
        return is_cast_erased(ctx, a, b);
    }
    if upcast {
        return false;
    }
    if non_reified {
        return true;
    }
    if matches!(subtype.kind(), TypeKind::TypeParameter { .. }) {
        return false;
    }
    let Some(class) = class_symbol(ctx, subtype) else { return true };
    if class.data().like == ktrs_sema::symbols::ClassLikeKind::AnonymousObject {
        return true;
    }
    if class.class_id().is_local() {
        // Type parameters captured from a containing function make the type unknowable at
        // runtime (`getClassAndItsOuterClassesWhenLocal`).
        let outer: Vec<ClassSymbol> = std::iter::successors(Some(class), |c| ctx.r.containing_class(ctx.session, *c)).collect();
        let captured = class.data().type_parameters.iter().any(|p| match p.data().owner.get() {
            Some(ktrs_sema::symbols::TypeParamOwner::Class(c)) => !outer.contains(c),
            _ => true,
        });
        if captured {
            return true;
        }
    }
    let known = find_statically_known_subtype(ctx, supertype, class);
    !ctx.with_types(|c| {
        let mut state = TypeCheckerState::new(c, true, false, false, NoHooks);
        AbstractTypeChecker::is_subtype_of(&mut state, known, subtype)
    })
}

/// `findStaticallyKnownSubtype`.
fn find_statically_known_subtype(ctx: &CheckerContext<'_>, supertype: TypeId, sub_class: ClassSymbol) -> TypeId {
    if supertype.class_id() == Some(sub_class.class_id()) && matches!(supertype.kind(), TypeKind::Class { .. }) {
        return supertype;
    }
    let params: &[TypeParamId] = &sub_class.data().type_parameters;
    let with_variables = TypeId::class(sub_class.class_id(), params.iter().map(|p| Projection::Invariant(TypeId::type_parameter(*p, false))).collect::<SmallVec<_>>(), false);
    let normalized: Vec<TypeId> = match supertype.kind() {
        TypeKind::Intersection { types, .. } => types.to_vec(),
        _ => vec![supertype],
    };
    let mut result: FxHashMap<TypeParamId, TypeId> = FxHashMap::default();
    for n in normalized {
        let corresponding = ctx.with_types(|c| {
            let mut state = TypeCheckerState::new(c, false, false, false, NoHooks);
            AbstractTypeChecker::find_corresponding_supertypes(&mut state, with_variables, c.type_constructor(n)).first().copied()
        });
        let mut substitution: FxHashMap<TypeParamId, Projection> = FxHashMap::default();
        if let Some(sw) = corresponding {
            if !do_unify(ctx, Projection::Invariant(supertype), Projection::Invariant(sw), params, &mut substitution) {
                substitution.clear();
            }
        }
        for p in params {
            let value = match substitution.get(p) {
                None => None,
                Some(Projection::Star) => Some(stub_type_for_subtyping()),
                Some(v) => v.type_or_none(),
            };
            if let Some(v) = value {
                result.insert(*p, v);
            }
        }
    }
    let map: SmallVec<[(TypeParamId, TypeId); 4]> = params.iter().filter_map(|p| result.get(p).map(|t| (*p, *t))).collect();
    let substitutor = substitutor_by_map(map, false);
    ctx.with_types(|c| substitutor.substitute_or_self(c, with_variables))
}

/// `ConeStubTypeForTypeVariableInSubtyping(ConeTypeVariable(""), isMarkedNullable = true)`.
fn stub_type_for_subtyping() -> TypeId {
    use ktrs_sema::types::{TypeVarData, TypeVarId, TypeVarKind};
    let var = TypeVarId::alloc(TypeVarData {
        debug_name: ktrs_sema::name::Name::new(""),
        original_type_parameter: None,
        contained_in_invariant_or_contravariant_positions: std::sync::atomic::AtomicBool::new(false),
        kind: TypeVarKind::Plain,
    });
    TypeId::of(TypeKind::Stub { var, nullable: true, for_subtyping: true })
}

fn projection_kind_eq(a: Projection, b: Projection) -> bool {
    std::mem::discriminant(&normalize(a)) == std::mem::discriminant(&normalize(b))
}

fn normalize(p: Projection) -> Projection {
    match p {
        Projection::Conflicting(t) => Projection::Invariant(t),
        p => p,
    }
}

fn replace_type(p: Projection, t: TypeId) -> Projection {
    match normalize(p) {
        Projection::Invariant(_) => Projection::Invariant(t),
        Projection::In(_) => Projection::In(t),
        Projection::Out(_) => Projection::Out(t),
        Projection::Star | Projection::Conflicting(_) => panic!("should not be a star projection"),
    }
}

/// `FirSession.doUnify`.
fn do_unify(ctx: &CheckerContext<'_>, original: Projection, with_params: Projection, targets: &[TypeParamId], result: &mut FxHashMap<TypeParamId, Projection>) -> bool {
    let expand = |p: Projection| p.type_or_none().map(|t| fully_expanded(ctx, t.lower_bound_if_flexible()));
    let original_type = expand(original);
    let with_params_type = expand(with_params);
    if with_params_type.is_some_and(|t| t.is_error()) {
        return true;
    }
    if let Some(TypeKind::Intersection { types, .. }) = original_type.map(|t| t.kind()) {
        let mut intersection_result: FxHashMap<TypeParamId, Projection> = FxHashMap::default();
        for x in types {
            let mut local = FxHashMap::default();
            if !do_unify(ctx, Projection::Invariant(*x), with_params, targets, &mut local) {
                return false;
            }
            let mut keys: Vec<_> = local.keys().copied().collect();
            keys.sort();
            for k in keys {
                let v = local[&k];
                let replace = match (intersection_result.get(&k), v.type_or_none()) {
                    (None, _) => true,
                    (Some(existing), Some(t)) => existing.type_or_none().is_some_and(|e| ctx.with_types(|c| AbstractTypeChecker::is_subtype_of_ctx(c, t, e, true))),
                    _ => false,
                };
                if replace {
                    intersection_result.insert(k, v);
                }
            }
        }
        result.extend(intersection_result);
        return true;
    }
    let (on, wn) = (normalize(original), normalize(with_params));
    if projection_kind_eq(on, wn) && matches!(on, Projection::In(_) | Projection::Out(_)) {
        return do_unify(ctx, Projection::Invariant(original_type.unwrap()), Projection::Invariant(with_params_type.unwrap()), targets, result);
    }
    if original_type.is_some_and(|t| t.is_marked_nullable()) && with_params_type.is_some_and(|t| t.is_marked_nullable()) {
        let o = replace_type(on, ctx.with_types(|c| c.with_nullability(original_type.unwrap(), false)));
        let w = replace_type(wn, ctx.with_types(|c| c.with_nullability(with_params_type.unwrap(), false)));
        return do_unify(ctx, o, w, targets, result);
    }
    if !projection_kind_eq(on, wn) && !matches!(wn, Projection::Invariant(_)) {
        return true;
    }
    if let Some(TypeKind::DefinitelyNotNull { original: inner }) = with_params_type.map(|t| t.kind()) {
        return do_unify(ctx, original, replace_type(wn, *inner), targets, result);
    }
    if !matches!(on, Projection::Star) && !original_type.is_some_and(|t| t.is_marked_nullable()) && with_params_type.is_some_and(|t| t.is_marked_nullable()) {
        return true;
    }
    if let Some(TypeKind::TypeParameter { param, .. }) = with_params_type.map(|t| t.kind()) {
        if targets.contains(param) {
            if let Some(existing) = result.get(param) {
                if *existing != original {
                    return false;
                }
            }
            result.insert(*param, original);
            return true;
        }
    }
    let (Some(ot), Some(wt)) = (original_type, with_params_type) else { return true };
    if ot.is_marked_nullable() != wt.is_marked_nullable() || !projection_kind_eq(on, wn) || ot.class_id() != wt.class_id() || ot.class_id().is_none() {
        return true;
    }
    let (oa, wa) = (ot.type_arguments(), wt.type_arguments());
    if oa.len() != wa.len() || oa.is_empty() {
        return true;
    }
    for (a, b) in oa.iter().zip(wa) {
        if !do_unify(ctx, *a, *b, targets, result) {
            return false;
        }
    }
    true
}

/// `FirExpression.hasIntegerLiteralTypeAmbiguity()`.
pub fn has_integer_literal_type_ambiguity(e: ExprNode<'_>) -> bool {
    let mut cur = e;
    loop {
        match &cur.expr.kind {
            // Integer literals without suffix get `Int`/`UInt` kinds after completion (`Int`
            // has no suffix, so an `Int` literal was written without one).
            ExprKind::Literal { kind, .. } => {
                use ktrs_sema::hir::LiteralKind::*;
                return matches!(kind, Int | UnsignedInt | IntegerLiteral | UnsignedIntegerLiteral);
            }
            ExprKind::IntegerLiteralOperatorCall { call } => {
                let call = cur.at(*call);
                let receiver = match &call.expr.kind {
                    ExprKind::Call { resolved: Some(r), explicit_receiver, .. } => r.dispatch_receiver.or(*explicit_receiver),
                    ExprKind::Call { explicit_receiver, .. } => *explicit_receiver,
                    _ => None,
                };
                match receiver {
                    Some(r) => cur = cur.at(r),
                    None => return false,
                }
            }
            _ => return false,
        }
    }
}
