//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/JavaTypeConversion.kt,
//! MutableJavaTypeParameterStack.kt and the raw-type erasure of compiler/fir/semantics.api/src/
//! org/jetbrains/kotlin/fir/types/TypeUtils.kt (`getProjectionsForRawType`, `eraseToUpperBound`)
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Java types become flexible cone types: `T!` (`T..T?`), `(Mutable)List<T!>!`
//! (`MutableList<T!>..List<T!>?`), raw types (`C<Erased>..C<*>?` with the `RAW` attribute),
//! `Array<(out) T!>!` and primitives. Type-use annotations are kept in `Attrs::annotations`
//! (`CustomAnnotationTypeAttribute`), by class id.

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_java::model::{JavaAnnotation, JavaArrayType, JavaClassifier, JavaClassifierType, JavaType, JavaTypeParameterRef, PrimitiveType};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol};
use ktrs_sema::types::{Args, Attrs, ErrorKind, Projection, TypeId, TypeKind, TypeParamId, Variance};
use ktrs_sema::typesystem::type_utils::{flexible_bounds, new_flexible, new_raw, standard_types, with_arguments};
use ktrs_sema::typesystem::TypeContext;

use super::annotations::mapped_annotation_class_id;
use super::class_map::java_to_kotlin_class_map;
use super::facade::{self, JavaFacade};
use super::session::{JavaAwareEnv, JavaSession};

/// `FirJavaTypeConversionMode`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ConversionMode {
    Default,
    AnnotationMember,
    AnnotationConstructorParameter,
    Supertype,
    TypeParameterBoundFirstRound,
    TypeParameterBoundAfterFirstRound,
}

impl ConversionMode {
    pub fn inside_annotation(self) -> bool {
        matches!(self, ConversionMode::AnnotationMember | ConversionMode::AnnotationConstructorParameter)
    }
}

/// `JavaTypeParameterStack`: Java type parameter (owner + name) -> symbol. A member's stack is
/// its own parameters on top of its class's stack (which includes the outer classes').
#[derive(Default, Debug)]
pub struct TypeParameterStack<'a> {
    pub own: SmallVec<[(JavaTypeParameterRef, TypeParamId); 2]>,
    pub parent: Option<&'a TypeParameterStack<'a>>,
}

impl<'a> TypeParameterStack<'a> {
    pub fn child(parent: &'a TypeParameterStack<'a>) -> TypeParameterStack<'a> {
        TypeParameterStack {
            own: SmallVec::new(),
            parent: Some(parent),
        }
    }

    pub fn get(&self, r: JavaTypeParameterRef) -> Option<TypeParamId> {
        // Later entries win (`addParameter` overwrites), inner stacks shadow outer ones.
        if let Some((_, p)) = self.own.iter().rev().find(|(k, _)| *k == r) {
            return Some(*p);
        }
        self.parent?.get(r)
    }
}

/// Converts Java types of one declaration (`toConeKotlinTypeProbablyFlexible`).
pub struct JavaTypeConverter<'a> {
    pub facade: &'a JavaFacade,
    pub session: &'a dyn JavaSession,
    pub stack: &'a TypeParameterStack<'a>,
}

impl<'a> JavaTypeConverter<'a> {
    pub fn new(facade: &'a JavaFacade, stack: &'a TypeParameterStack<'a>) -> JavaTypeConverter<'a> {
        JavaTypeConverter {
            facade,
            session: facade.session(),
            stack,
        }
    }

    fn env(&self) -> JavaAwareEnv<'a> {
        JavaAwareEnv::new(self.session)
    }

    /// `toFirResolvedTypeRef(...).coneType`: `SUPERTYPE` mode takes the lower bound.
    pub fn to_resolved_type(&self, ty: &JavaType, mode: ConversionMode) -> TypeId {
        let t = self.to_cone_type(Some(ty), mode, &[]);
        if mode == ConversionMode::Supertype {
            t.lower_bound_if_flexible()
        } else {
            t
        }
    }

    /// `JavaType?.toConeKotlinType`: `null` (an unknown type) is `Any!`.
    pub fn to_cone_type(&self, ty: Option<&JavaType>, mode: ConversionMode, additional_annotations: &[&JavaAnnotation]) -> TypeId {
        self.to_projection(ty, Variance::Invariant, mode, additional_annotations)
            .type_or_none()
            .unwrap_or_else(any_flexible)
    }

    /// `toConeTypeProjection`.
    fn to_projection(
        &self,
        ty: Option<&JavaType>,
        parameter_variance: Variance,
        mode: ConversionMode,
        additional_annotations: &[&JavaAnnotation],
    ) -> Projection {
        let Some(ty) = ty else { return Projection::Star };
        let attrs = type_annotation_attrs(ty.annotations().iter().chain(additional_annotations.iter().copied()));
        match ty {
            JavaType::Classifier(ct) => {
                let lower = self.for_flexible_bound(ct, mode, &attrs, None);
                if mode.inside_annotation() {
                    return Projection::Invariant(lower);
                }
                if !ct.is_raw && is_trivially_flexible(ct.classifier) {
                    let env = self.env();
                    let ctx = TypeContext::new(&env);
                    return Projection::Invariant(ctx.to_trivial_flexible_type(lower));
                }
                let upper = self.for_flexible_bound(ct, mode, &attrs, Some(lower));
                Projection::Invariant(if ct.is_raw { new_raw(lower, upper) } else { new_flexible(lower, upper) })
            }
            JavaType::Array(at) => Projection::Invariant(self.array_type(at, mode, attrs)),
            JavaType::Primitive(p) => {
                let id = match p.ty {
                    Some(p) => primitive_class_id(p),
                    None => standard_class_ids().unit,
                };
                Projection::Invariant(TypeId::class_with_attrs(id, Args::new(), false, attrs))
            }
            JavaType::Wildcard(w) => {
                let argument_variance = if w.is_extends { Variance::Out } else { Variance::In };
                let Some(bound) = w.bound.as_deref() else { return Projection::Star };
                if parameter_variance != Variance::Invariant && parameter_variance != argument_variance {
                    return Projection::Star;
                }
                let on_wildcard = extract_nullability_annotation_on_bounded_wildcard(&w.annotations);
                let bound_type = self.to_cone_type(Some(bound), mode, on_wildcard.as_slice());
                if w.is_extends {
                    Projection::Out(bound_type)
                } else {
                    Projection::In(bound_type)
                }
            }
        }
    }

    fn array_type(&self, at: &JavaArrayType, mode: ConversionMode, attrs: Attrs) -> TypeId {
        let ids = standard_class_ids();
        let (class_id, argument) = match &*at.component_type {
            JavaType::Primitive(JavaPrimitiveTypeRef { ty: Some(p), .. }) => {
                (ids.primitive_array_type_by_element_type[&primitive_class_id(*p)], None)
            }
            component => (ids.array, Some(self.to_cone_type(Some(component), mode, &[]))),
        };
        let invariant: Args = argument.into_iter().map(Projection::Invariant).collect();
        let out: Args = argument.into_iter().map(Projection::Out).collect();
        match mode {
            ConversionMode::AnnotationConstructorParameter => TypeId::class_with_attrs(class_id, out, false, attrs),
            ConversionMode::AnnotationMember => TypeId::class_with_attrs(class_id, invariant, false, attrs),
            _ => new_flexible(
                TypeId::class_with_attrs(class_id, invariant, false, attrs.clone()),
                TypeId::class_with_attrs(class_id, out, true, attrs),
            ),
        }
    }

    /// `toConeKotlinTypeForFlexibleBound`: the lower bound when `lower_bound` is `None`, the
    /// upper bound otherwise.
    fn for_flexible_bound(&self, ct: &JavaClassifierType, mode: ConversionMode, attrs: &Attrs, lower_bound: Option<TypeId>) -> TypeId {
        let nullable = lower_bound.is_some();
        match ct.classifier {
            JavaClassifier::Class(java_id) => {
                let map = java_to_kotlin_class_map();
                let fq = java_id.as_fq_name();
                let mapped = if mode.inside_annotation() {
                    map.map_java_to_kotlin_including_class_mapping(fq)
                } else {
                    map.map_java_to_kotlin(fq)
                };
                let mut class_id = mapped.unwrap_or(java_id);
                if lower_bound.is_none() || self.arguments_make_sense_only_for_mutable_container(ct, class_id) {
                    class_id = map.read_only_to_mutable(class_id).unwrap_or(class_id);
                }
                let lower_class = lower_bound.and_then(|l| match l.kind() {
                    TypeKind::Class { class, .. } => Some(*class),
                    _ => None,
                });
                let args: Args = if ct.is_raw {
                    let type_parameters = if lower_bound.is_none() && mode != ConversionMode::TypeParameterBoundFirstRound {
                        self.regular_class(class_id).map(|c| &c.data().type_parameters[..])
                    } else {
                        None
                    };
                    match type_parameters {
                        Some(params) if !mode.inside_annotation() => projections_for_raw_type(self.env(), params)
                            .into_iter()
                            .map(Projection::Invariant)
                            .collect(),
                        _ => (0..self.all_type_parameters_number(java_id)).map(|_| Projection::Star).collect(),
                    }
                } else if lower_class != Some(class_id) && !ct.type_arguments.is_empty() {
                    self.build_type_projections(class_id, ct, mode)
                } else {
                    match lower_bound {
                        Some(l) => l.type_arguments().iter().copied().collect(),
                        None => Args::new(),
                    }
                };
                TypeId::class_with_attrs(class_id, args, nullable, attrs.clone())
            }
            JavaClassifier::TypeParameter(r) => match self.stack.get(r) {
                Some(p) => {
                    let t = TypeId::type_parameter(p, nullable);
                    if attrs.is_empty() {
                        t
                    } else {
                        t.with_attrs(attrs.clone())
                    }
                }
                None => TypeId::error(ErrorKind::UnresolvedType(r.name.as_str().into())),
            },
            JavaClassifier::Unresolved(fq) => {
                // `ClassId.topLevel(FqName(classifierQualifiedName))`.
                let class_id = match fq.parent() {
                    Some(parent) => ClassId::top_level(parent, fq.short_name()),
                    None => ClassId::top_level(FqName::ROOT, Name::new(&fq.as_string())),
                };
                TypeId::class_with_attrs(class_id, Args::new(), nullable, attrs.clone())
            }
        }
    }

    fn build_type_projections(&self, class_id: ClassId, ct: &JavaClassifierType, mode: ConversionMode) -> Args {
        let type_parameters = if mode != ConversionMode::TypeParameterBoundFirstRound {
            self.regular_class(class_id).map(|c| &c.data().type_parameters[..])
        } else {
            None
        };
        // Truncate to the class's type parameter count for wrong-arity references in sources.
        let count = match type_parameters {
            Some(params) => ct.type_arguments.len().min(params.len()),
            None => ct.type_arguments.len(),
        };
        let new_mode = if mode.inside_annotation() { ConversionMode::Default } else { mode };
        (0..count)
            .map(|i| {
                let variance = type_parameters.and_then(|p| p.get(i)).map_or(Variance::Invariant, |p| p.variance());
                self.to_projection(Some(&ct.type_arguments[i]), variance, new_mode, &[])
            })
            .collect()
    }

    /// `argumentsMakeSenseOnlyForMutableContainer`: `List<in A>` only makes sense as `MutableList`.
    fn arguments_make_sense_only_for_mutable_container(&self, ct: &JavaClassifierType, class_id: ClassId) -> bool {
        let map = java_to_kotlin_class_map();
        if !map.is_read_only(class_id.as_fq_name()) {
            return false;
        }
        let Some(mutable) = map.read_only_to_mutable(class_id) else {
            return false;
        };
        if !ct.type_arguments.last().is_some_and(|a| a.is_super_wildcard()) {
            return false;
        }
        let Some(last) = self.regular_class(mutable).and_then(|c| c.data().type_parameters.last().copied()) else {
            return false;
        };
        last.variance() != Variance::Out
    }

    /// `toRegularClassSymbol(session)`.
    fn regular_class(&self, id: ClassId) -> Option<ClassSymbol> {
        self.session.class_symbol(id).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_)))
    }

    /// `JavaClass.allTypeParametersNumber()`: own type parameters plus those of non-static outer
    /// classes, from the Java model (no symbol is loaded).
    fn all_type_parameters_number(&self, id: ClassId) -> usize {
        let mut result = 0;
        let mut current = Some(id);
        while let Some(c) = current {
            let Some(model) = self.facade.model_class(c) else {
                // A class that is not Java (a Kotlin class named by a Java source) is a
                // `JavaClass` upstream too, with the type parameters of the Kotlin class, its
                // outer classes' included for an inner class: raw `C` is `C<X>..C<*>?`.
                result += self.regular_class(c).map_or(0, |class| class.data().type_parameters.len());
                break;
            };
            result += model.type_parameters.len();
            current = if model.modifiers.is_static { None } else { c.outer() };
        }
        result
    }
}

use ktrs_java::model::JavaPrimitiveType as JavaPrimitiveTypeRef;

/// `Any!` (`ConeFlexibleType(Any, Any?, isTrivial = true)`).
pub fn any_flexible() -> TypeId {
    let st = standard_types();
    new_flexible(st.any, st.nullable_any)
}

/// `JavaClassifier.isTriviallyFlexible()`: a class that is not one of the read-only collection
/// interfaces, or a type parameter.
fn is_trivially_flexible(classifier: JavaClassifier) -> bool {
    match classifier {
        JavaClassifier::Class(id) => !java_to_kotlin_class_map().is_read_only_as_java(id),
        JavaClassifier::TypeParameter(_) => true,
        JavaClassifier::Unresolved(_) => false,
    }
}

/// `StandardClassIds.byName(primitiveType.typeName)`.
pub fn primitive_class_id(p: PrimitiveType) -> ClassId {
    let ids = standard_class_ids();
    match p {
        PrimitiveType::Boolean => ids.boolean,
        PrimitiveType::Char => ids.char,
        PrimitiveType::Byte => ids.byte,
        PrimitiveType::Short => ids.short,
        PrimitiveType::Int => ids.int,
        PrimitiveType::Float => ids.float,
        PrimitiveType::Long => ids.long,
        PrimitiveType::Double => ids.double,
    }
}

/// `CustomAnnotationTypeAttribute` of converted type-use annotations (resolved ones only).
fn type_annotation_attrs<'x>(annotations: impl Iterator<Item = &'x JavaAnnotation>) -> Attrs {
    let mut attrs = Attrs::default();
    for a in annotations {
        if let Some(id) = a.class_id {
            attrs.annotations.push(mapped_annotation_class_id(id));
        }
    }
    attrs
}

/// `extractNullabilityAnnotationOnBoundedWildcard`: RxJava 3 annotations only (KT-53041).
fn extract_nullability_annotation_on_bounded_wildcard(annotations: &[JavaAnnotation]) -> SmallVec<[&JavaAnnotation; 1]> {
    annotations
        .iter()
        .filter(|a| {
            a.class_id.is_some_and(|id| {
                let s = id.as_fq_name().as_string();
                s == "io.reactivex.rxjava3.annotations.Nullable" || s == "io.reactivex.rxjava3.annotations.NonNull"
            })
        })
        .take(1)
        .collect()
}

// ----------------------------------------------------------------------------- raw types

/// `List<FirTypeParameterSymbol>.getProjectionsForRawType(session, nullabilities = null)`.
pub fn projections_for_raw_type(env: JavaAwareEnv<'_>, params: &[TypeParamId]) -> SmallVec<[TypeId; 2]> {
    projections_for_raw_type_with_nullabilities(TypeContext::new(&env), params, |_| false)
}

/// `getProjectionsForRawType(session, nullabilities)`: the erasures, nullable where
/// `nullable(index)`.
pub fn projections_for_raw_type_with_nullabilities(ctx: TypeContext<'_>, params: &[TypeParamId], nullable: impl Fn(usize) -> bool) -> SmallVec<[TypeId; 2]> {
    let mut cache = FxHashMap::default();
    params
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let erased = erase_to_upper_bound(ctx, *p, &mut cache);
            if nullable(i) {
                ctx.with_nullability(erased, true)
            } else {
                erased
            }
        })
        .collect()
}

/// Marker for a type parameter whose erasure is in progress
/// (`ConeRecursiveTypeParameterDuringErasureError`).
#[derive(Clone, Copy)]
enum Erasure {
    InProgress,
    Done(TypeId),
}

/// `FirTypeParameter.eraseToUpperBound(mode = FOR_RAW_TYPE_ERASURE)`.
fn erase_to_upper_bound(ctx: TypeContext<'_>, p: TypeParamId, cache: &mut FxHashMap<TypeParamId, Erasure>) -> TypeId {
    match cache.get(&p) {
        Some(Erasure::Done(t)) => return *t,
        Some(Erasure::InProgress) => return recursion_marker(p),
        None => {}
    }
    cache.insert(p, Erasure::InProgress);
    // `bounds.first()`: unresolved (not yet converted) Java bounds erase to `Any`.
    let result = match facade::type_parameter_bounds_for_erasure(p).first() {
        Some(b) => erase_as_upper_bound(ctx, *b, cache),
        None => standard_types().any,
    };
    cache.insert(p, Erasure::Done(result));
    result
}

fn recursion_marker(p: TypeParamId) -> TypeId {
    TypeId::error(ErrorKind::Other(
        format!("RecursiveTypeParameterDuringErasure:{}", p.name().as_str()).into(),
    ))
}

fn is_recursion_marker(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Error { kind, .. } if matches!(&**kind, ErrorKind::Other(s) if s.starts_with("RecursiveTypeParameterDuringErasure:")))
}

/// `ConeKotlinType.eraseAsUpperBound`.
fn erase_as_upper_bound(ctx: TypeContext<'_>, t: TypeId, cache: &mut FxHashMap<TypeParamId, Erasure>) -> TypeId {
    match t.kind() {
        TypeKind::Class { .. } | TypeKind::Error { .. } => erase_arguments_deeply(ctx, t, cache),
        TypeKind::Flexible { lower, upper } => {
            let (lower, upper) = (*lower, *upper);
            let l = erase_as_upper_bound(ctx, lower, cache);
            let u = erase_as_upper_bound(ctx, upper, cache);
            ctx.cone_flexible_or_simple_type(l, u, false)
        }
        TypeKind::TypeParameter { param, nullable } => {
            let (param, nullable) = (*param, *nullable);
            let erased = erase_to_upper_bound(ctx, param, cache);
            if nullable {
                ctx.with_nullability(erased, true)
            } else {
                erased
            }
        }
        TypeKind::DefinitelyNotNull { original } => {
            let erased = erase_as_upper_bound(ctx, *original, cache);
            ctx.make_cone_type_definitely_not_null_or_not_null(erased, false, false)
        }
        other => panic!("unexpected Java type parameter upper bound kind: {other:?}"),
    }
}

/// `eraseArgumentsDeeply` (`replaceArgumentsDeeply` with the raw-erasure replacement).
fn erase_arguments_deeply(ctx: TypeContext<'_>, t: TypeId, cache: &mut FxHashMap<TypeParamId, Erasure>) -> TypeId {
    let args = t.type_arguments();
    if args.is_empty() {
        return t;
    }
    let new_args: SmallVec<[Projection; 4]> = args
        .iter()
        .map(|a| {
            let Some(ty) = a.type_or_none() else { return *a };
            let deep = if !ty.type_arguments().is_empty() {
                ktrs_sema::typesystem::type_utils::replace_projection_type(*a, replace_deeply(ctx, ty, cache))
            } else {
                *a
            };
            let Some(ty) = deep.type_or_none() else { return deep };
            let param = match ty.lower_bound_if_flexible().kind() {
                TypeKind::TypeParameter { param, .. } => *param,
                _ => return deep,
            };
            let erased = erase_to_upper_bound(ctx, param, cache);
            if is_recursion_marker(erased) {
                return Projection::Star;
            }
            Projection::Invariant(erased)
        })
        .collect();
    with_arguments(t, &new_args)
}

/// `KotlinTypeMarker.replaceArgumentsDeeply` for an argument type (flexible bounds separately).
fn replace_deeply(ctx: TypeContext<'_>, t: TypeId, cache: &mut FxHashMap<TypeParamId, Erasure>) -> TypeId {
    match flexible_bounds(t) {
        Some((lower, upper)) => {
            let l = erase_arguments_deeply(ctx, lower, cache);
            let u = erase_arguments_deeply(ctx, upper, cache);
            ctx.cone_flexible_or_simple_type(l, u, false)
        }
        None => erase_arguments_deeply(ctx, t, cache),
    }
}
