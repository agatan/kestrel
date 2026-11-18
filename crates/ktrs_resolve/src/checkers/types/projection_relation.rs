//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! type/FirProjectionRelationChecker.kt and ProjectionRelationCheckerImpl.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust; the parameter substitutors of type alias
//! expansions (`createParametersSubstitutor(...).chain(previous)`) are lists of argument maps
//! applied in order (`session::substitute_alias_argument`).

use smallvec::SmallVec;

use ktrs_sema::hir::{Source, TypeProjectionRef, TypeRefKind};
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId, Variance};
use ktrs_sema::typesystem::TypeContext;

use crate::checkers::context::{CheckerContext, Reporter, TypeRefNode};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::renderers::TypeRenderer;
use crate::session::{substitute_alias_argument, substitute_alias_arguments};

/// `TypeArgumentData`.
struct TypeArgumentData {
    constructor: TypeId,
    index: usize,
    projection: Projection,
    source: Source,
}

/// `createParametersSubstitutor(m1).chain(...).chain(mN)`: `maps[0]` is applied first.
#[derive(Clone, Default)]
struct AliasSubstitutor {
    maps: Vec<SmallVec<[(TypeParamId, Projection); 4]>>,
}

impl AliasSubstitutor {
    fn then(&self, next_first: SmallVec<[(TypeParamId, Projection); 4]>) -> AliasSubstitutor {
        let mut maps = vec![next_first];
        maps.extend(self.maps.iter().cloned());
        AliasSubstitutor { maps }
    }

    fn substitute_or_self(&self, ctx: TypeContext<'_>, t: TypeId) -> TypeId {
        self.maps.iter().fold(t, |t, m| substitute_alias_arguments(ctx, m, t).unwrap_or(t))
    }

    /// `ChainedSubstitutor.substituteArgument`: `None` when no map changed the argument.
    fn substitute_argument(&self, ctx: TypeContext<'_>, projection: Projection) -> Option<Projection> {
        let mut current: Option<Projection> = None;
        for m in &self.maps {
            if let Some(r) = substitute_alias_argument(ctx, m, current.unwrap_or(projection)) {
                current = Some(r);
            }
        }
        current
    }
}

/// `FirProjectionRelationChecker`.
pub fn projection_relation_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    if !t.type_ref.source.is_real() {
        return;
    }
    let Some(ty) = t.ty else { return };
    // `extractArgumentsTypeRefAndSource`: argument sources, the last qualifier part first.
    let sources: Vec<Source> = match &t.type_ref.kind {
        TypeRefKind::User { qualifier, .. } => qualifier
            .iter()
            .rev()
            .flat_map(|p| p.type_arguments.iter())
            .map(|a| match a {
                TypeProjectionRef::Star(s) | TypeProjectionRef::Placeholder(s) | TypeProjectionRef::Invariant(_, s) | TypeProjectionRef::In(_, s) | TypeProjectionRef::Out(_, s) => *s,
            })
            .collect(),
        TypeRefKind::Function { receiver, context_parameters, parameters, return_type, .. } => {
            let arena = t.arena;
            let mut refs: Vec<_> = context_parameters.to_vec();
            refs.extend(receiver.iter().copied());
            refs.extend(parameters.iter().map(|p| p.type_ref));
            refs.push(*return_type);
            refs.into_iter().map(|r| arena.type_ref(r).source).collect()
        }
        _ => return,
    };
    let abbreviated = ty.attrs().abbreviation.unwrap_or(ty);
    do_check(ctx, &sources, abbreviated, None, reporter);
}

fn regular_class(ctx: &CheckerContext<'_>, t: TypeId) -> Option<ClassSymbol> {
    let id = t.lower_bound_if_flexible().class_id()?;
    let s = ctx.r.class_like(ctx.session, id)?;
    matches!(s.data().like, ClassLikeKind::Class(_)).then_some(s)
}

/// `ProjectionRelationCheckerImpl.doCheck`. `deprecation_warning`: the factory of a conflicting
/// projection while the `Deprecation` feature is disabled.
pub fn do_check(ctx: &CheckerContext<'_>, sources: &[Source], abbreviated: TypeId, deprecation_warning: Option<&'static str>, reporter: &mut Reporter<'_>) {
    let problematic = collect_from_type_ref(ctx, sources, abbreviated);
    let expanded = fully_expanded(ctx, abbreviated);
    for data in problematic {
        let Some(class) = regular_class(ctx, data.constructor) else { continue };
        let Some(proto) = class.data().type_parameters.get(data.index) else { continue };
        let proto_variance = proto.data().variance;
        let conflicting = matches!(data.projection, Projection::Conflicting(_))
            || matches!(data.projection, Projection::In(_)) && proto_variance == Variance::Out
            || matches!(data.projection, Projection::Out(_)) && proto_variance == Variance::In;
        let redundant = matches!(data.projection, Projection::In(_)) && proto_variance == Variance::In
            || matches!(data.projection, Projection::Out(_)) && proto_variance == Variance::Out;
        let factory = if conflicting {
            if let Some(warning) = deprecation_warning {
                warning
            } else if abbreviated != expanded {
                "CONFLICTING_PROJECTION_IN_TYPEALIAS_EXPANSION"
            } else {
                "CONFLICTING_PROJECTION"
            }
        } else if redundant {
            "REDUNDANT_PROJECTION"
        } else {
            continue;
        };
        reporter.report(data.source, factory, vec![TypeRenderer::new(&[expanded]).render(expanded)]);
    }
}

/// `ProjectionKind.canBeProblematic`.
fn can_be_problematic(p: Projection) -> bool {
    matches!(p, Projection::In(_) | Projection::Out(_))
}

/// `collectPotentiallyProblematicArguments(argumentsWithSources, abbreviatedType)`.
fn collect_from_type_ref(ctx: &CheckerContext<'_>, sources: &[Source], abbreviated: TypeId) -> Vec<TypeArgumentData> {
    let args = abbreviated.type_arguments();
    let shallow: Vec<TypeArgumentData> = args
        .iter()
        .zip(sources)
        .enumerate()
        .filter(|(_, (p, _))| can_be_problematic(**p))
        .map(|(index, (p, s))| TypeArgumentData { constructor: abbreviated, index, projection: *p, source: *s })
        .collect();
    let Some(alias) = type_alias(ctx, abbreviated) else { return shallow };
    // `projectionToSource`: by projection value (equal projections keep the last source).
    let source_of = |p: Projection| shallow.iter().rev().find(|d| d.projection == p).map(|d| d.source);
    let mut result = Vec::new();
    ctx.with_types(|t| {
        from_type_alias_expansion(ctx, t, alias, abbreviated, &AliasSubstitutor::default(), &mut result, &|i| args.get(i).and_then(|p| source_of(*p)));
    });
    result
}

fn type_alias(ctx: &CheckerContext<'_>, t: TypeId) -> Option<ClassSymbol> {
    let id = t.class_id()?;
    let s = ctx.r.class_like(ctx.session, id)?;
    (s.data().like == ClassLikeKind::TypeAlias).then_some(s)
}

/// `collectPotentiallyProblematicArgumentsFromTypeAliasExpansion`.
fn from_type_alias_expansion(
    ctx: &CheckerContext<'_>,
    t: TypeContext<'_>,
    alias: ClassSymbol,
    ty: TypeId,
    previous: &AliasSubstitutor,
    result: &mut Vec<TypeArgumentData>,
    argument_index_to_source: &dyn Fn(usize) -> Option<Source>,
) {
    // Resolves the alias header (`lazyResolveToPhase(SUPER_TYPES)`).
    let Some(expansion) = ctx.r.alias_expansion(alias) else { return };
    // `mapParametersToArgumentsOf`.
    let map: Vec<(TypeParamId, Projection)> = alias.data().type_parameters.iter().copied().zip(ty.type_arguments().iter().copied()).collect();
    let sources: Vec<Option<Source>> = (0..map.len()).map(argument_index_to_source).collect();
    let interesting: Vec<usize> = (0..map.len()).filter(|i| sources[*i].is_some()).collect();
    if interesting.is_empty() {
        return;
    }
    let next = previous.then(interesting.iter().map(|i| map[*i]).collect());
    let parameters_to_sources: Vec<(TypeParamId, Source)> = interesting.iter().map(|i| (map[*i].0, sources[*i].expect("interesting"))).collect();
    let rhs = expansion.attrs().abbreviation.unwrap_or(expansion);
    collect_from_expansion(ctx, t, rhs, &next, &parameters_to_sources, result);
}

/// `collectPotentiallyProblematicArguments(type, previousSubstitutor, parametersToSources, ...)`.
fn collect_from_expansion(
    ctx: &CheckerContext<'_>,
    t: TypeContext<'_>,
    ty: TypeId,
    previous: &AliasSubstitutor,
    parameters_to_sources: &[(TypeParamId, Source)],
    result: &mut Vec<TypeArgumentData>,
) {
    if !matches!(ty.kind(), TypeKind::Class { .. } | TypeKind::Error { .. }) {
        return;
    }
    let source_of_parameter = |p: Projection| match p.type_or_none().map(|x| x.kind()) {
        Some(TypeKind::TypeParameter { param, .. }) => parameters_to_sources.iter().find(|(q, _)| q == param).map(|(_, s)| *s),
        _ => None,
    };
    if let Some(alias) = type_alias(ctx, ty) {
        let args = ty.type_arguments();
        return from_type_alias_expansion(ctx, t, alias, ty, previous, result, &|i| args.get(i).and_then(|p| source_of_parameter(*p)));
    }
    let substituted = previous.substitute_or_self(t, ty);
    for (index, argument) in ty.type_arguments().iter().enumerate() {
        let Some(unsubstituted) = argument.type_or_none() else { continue };
        collect_from_expansion(ctx, t, unsubstituted, previous, parameters_to_sources, result);
        if !matches!(unsubstituted.kind(), TypeKind::TypeParameter { .. }) {
            continue;
        }
        let Some(substituted_argument) = previous.substitute_argument(t, *argument) else { continue };
        let Some(source) = source_of_parameter(*argument) else { panic!("no source of the type alias parameter {unsubstituted:?}") };
        result.push(TypeArgumentData { constructor: substituted, index, projection: substituted_argument, source });
    }
}
