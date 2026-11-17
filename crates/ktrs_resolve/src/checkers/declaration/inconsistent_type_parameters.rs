//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {FirInconsistentTypeParameterHelpers,FE10LikeConeSubstitutor}.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust. `FE10LikeConeSubstitutor` keeps the projection a
//! type parameter was replaced with in a type attribute; here the replacement of a type argument
//! that is a type parameter is computed directly, which is where the attribute is read.

use ktrs_sema::hir::Source;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::ClassSymbol;
use ktrs_sema::typesystem::AbstractTypeChecker;
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};

use crate::checkers::context::{CheckerContext, Reporter, Sym};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::renderers::TypeRenderer;
use crate::checkers::symbol_renderer as sr;

/// `ClassSymbolAndProjections` by type parameter, in insertion order.
type Multimap = Vec<(TypeParamId, ClassSymbol, Vec<Projection>)>;

/// `checkInconsistentTypeParameters`: INCONSISTENT_TYPE_PARAMETER_VALUES (`is_values`) or
/// INCONSISTENT_TYPE_PARAMETER_BOUNDS.
pub fn check_inconsistent_type_parameters(ctx: &CheckerContext<'_>, classes: &[(Option<TypeId>, ClassSymbol)], source: Source, is_values: bool, reporter: &mut Reporter<'_>) {
    let mut builder = Builder { ctx, result: Vec::new(), substitution: Vec::new(), visited_supertypes: Vec::new() };
    for (ty, class) in classes {
        let arguments = ty.map(|t| fully_expanded(ctx, t).type_arguments());
        builder.fill_in_deep_substitutor(arguments, *class);
    }
    let any = TypeId::class(standard_class_ids().any, ktrs_sema::types::Args::new(), true);
    for (parameter, class, projections) in builder.result {
        if projections.len() <= 1 {
            continue;
        }
        // `Any?` for star projections, as K1.
        let types: Vec<TypeId> = projections.iter().map(|p| p.type_or_none().unwrap_or(any)).collect();
        let renderer = TypeRenderer::new(&types);
        let rendered = types.iter().map(|t| renderer.render(*t)).collect::<Vec<_>>().join(", ");
        let factory = if is_values { "INCONSISTENT_TYPE_PARAMETER_VALUES" } else { "INCONSISTENT_TYPE_PARAMETER_BOUNDS" };
        reporter.report(source, factory, vec![sr::symbol(ctx.r, ctx.session, Sym::TypeParameter(parameter)), sr::class(ctx.r, ctx.session, class), rendered]);
    }
}

/// `buildDeepSubstitutionMultimap`.
struct Builder<'a, 'c> {
    ctx: &'c CheckerContext<'a>,
    result: Multimap,
    substitution: Vec<(TypeParamId, Projection)>,
    visited_supertypes: Vec<TypeId>,
}

impl Builder<'_, '_> {
    fn fill_in_deep_substitutor(&mut self, arguments: Option<&[Projection]>, class: ClassSymbol) {
        let ctx = self.ctx;
        if let Some(arguments) = arguments {
            let parameters = &class.data().type_parameters;
            for (argument, parameter) in arguments.iter().zip(parameters.iter()) {
                let substituted = self.substitute_argument(*argument);
                match self.substitution.iter_mut().find(|(p, _)| p == parameter) {
                    Some(entry) => entry.1 = substituted,
                    None => self.substitution.push((*parameter, substituted)),
                }
                let index = match self.result.iter().position(|(p, _, _)| p == parameter) {
                    Some(i) => i,
                    None => {
                        self.result.push((*parameter, class, Vec::new()));
                        self.result.len() - 1
                    }
                };
                let projections = &mut self.result[index].2;
                let known = projections.iter().any(|p| match (p.type_or_none(), substituted.type_or_none()) {
                    (Some(a), Some(b)) => ctx.with_types(|c| AbstractTypeChecker::equal_types_ctx(c, a, b, false, false)),
                    // One of them is a star projection (`===`).
                    (None, None) => true,
                    _ => false,
                });
                if !known {
                    projections.push(substituted);
                }
            }
        }
        let env = ctx.env();
        let supertypes: &[TypeId] = ktrs_sema::typesystem::TypeEnv::class_supertypes(&env, class.class_id()).unwrap_or(&[]);
        for supertype in supertypes {
            let expanded = fully_expanded(ctx, *supertype);
            if self.visited_supertypes.contains(&expanded) {
                continue;
            }
            self.visited_supertypes.push(expanded);
            let Some(super_class) = super::supertypes::regular_class(ctx, expanded) else { continue };
            if expanded.class_id() == Some(standard_class_ids().enum_) {
                continue;
            }
            self.fill_in_deep_substitutor(Some(expanded.type_arguments()), super_class);
        }
    }

    /// `substitutor.substituteArgument(typeArgument, index) ?: typeArgument`.
    fn substitute_argument(&self, argument: Projection) -> Projection {
        let Some(ty) = argument.type_or_none() else { return argument };
        let new_type = self.substitute_type(ty);
        if new_type == ty {
            return argument;
        }
        // `originalProjection` of the substituted type: the projection a type parameter (or
        // its flexible type) was replaced with.
        if let TypeKind::TypeParameter { param, .. } = ty.lower_bound_if_flexible().kind() {
            if let Some((_, replacement)) = self.substitution.iter().find(|(p, _)| p == param) {
                return match (replacement, argument) {
                    (Projection::Star, _) => Projection::Star,
                    (Projection::Invariant(_), _) => wrap(argument, new_type),
                    (Projection::In(_), Projection::In(_)) | (Projection::Out(_), Projection::Out(_)) => wrap(argument, new_type),
                    (_, Projection::Invariant(_)) => wrap(*replacement, new_type),
                    _ => Projection::Star,
                };
            }
        }
        wrap(argument, new_type)
    }

    /// `substituteOrSelf`.
    fn substitute_type(&self, ty: TypeId) -> TypeId {
        if self.substitution.is_empty() {
            return ty;
        }
        match ty.kind() {
            TypeKind::TypeParameter { param, nullable } => {
                let Some((_, replacement)) = self.substitution.iter().find(|(p, _)| p == param) else { return ty };
                match replacement.type_or_none() {
                    // A star projection is replaced with `Any?`.
                    None => TypeId::class(standard_class_ids().any, ktrs_sema::types::Args::new(), true),
                    Some(t) if *nullable => self.ctx.with_types(|c| c.with_nullability(t, true)),
                    Some(t) => t,
                }
            }
            TypeKind::Flexible { lower, upper } => {
                let (new_lower, new_upper) = (self.substitute_type(*lower), self.substitute_type(*upper));
                if new_lower == *lower && new_upper == *upper {
                    return ty;
                }
                self.ctx.with_types(|c| c.create_flexible_type(new_lower.lower_bound_if_flexible(), new_upper.upper_bound_if_flexible()))
            }
            _ => {
                if ty.type_arguments().is_empty() {
                    return ty;
                }
                let arguments: Vec<Projection> = ty.type_arguments().iter().map(|a| self.substitute_argument(*a)).collect();
                if arguments.as_slice() == ty.type_arguments() {
                    return ty;
                }
                self.ctx.with_types(|c| c.replace_arguments(ty, &arguments))
            }
        }
    }
}

/// `wrapProjection(old, newType)`.
fn wrap(old: Projection, new_type: TypeId) -> Projection {
    match old {
        Projection::Star => Projection::Star,
        Projection::Invariant(_) => Projection::Invariant(new_type),
        Projection::In(_) => Projection::In(new_type),
        Projection::Out(_) => Projection::Out(new_type),
        Projection::Conflicting(_) => Projection::Conflicting(new_type),
    }
}
