//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirClassVarianceChecker.kt and `extractArgumentsTypeRefAndSource` of FirHelpers.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust. Header type refs are not
//! resolved in ktrs: the resolved type of a ref comes from its symbol and the written type refs
//! only give the sources of the arguments.

use ktrs_sema::hir::{DeclId, DeclKind, Source, TypeProjectionRef, TypeRefId, TypeRefKind, Visibility};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, ClassLikeKind};
use ktrs_sema::types::{attr_flags, Projection, TypeId, TypeKind, TypeParamId, Variance};
use ktrs_sema::typesystem::LanguageFeature;

use crate::checkers::context::{Arena, CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::renderers::TypeRenderer;
use crate::checkers::symbol_renderer as sr;

struct Checker<'c, 'a, 'r, 's> {
    ctx: &'c CheckerContext<'a>,
    arena: Arena<'a>,
    reporter: &'r mut Reporter<'s>,
}

/// `FirClassVarianceChecker`.
pub fn class_variance_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(class) | DeclKind::AnonymousObject(class)) = &d.decl.kind else { return };
    let Some(class_symbol) = d.class() else { return };
    let mut c = Checker { ctx, arena: d.arena, reporter };
    c.check_type_parameters(&class.type_parameters, Variance::Out);
    if let Some(supertypes) = class_symbol.data().supertypes.get() {
        // `superTypeRefs` pair with the resolved supertypes (the implicit `Any` has no source).
        if supertypes.len() == class.super_types.len() {
            for (r, t) in class.super_types.iter().zip(supertypes.iter()) {
                c.check_type_ref(Some(*r), *t, Variance::Out, None);
            }
        }
    }
    for &m in &class.declarations {
        let member = d.arena.decl(m);
        match ctx.symbol_of(d.arena, m) {
            Some(Sym::Callable(callable)) => {
                if callable.data().status.get().is_some_and(|s| s.visibility == Visibility::Private) {
                    continue;
                }
                match &member.kind {
                    DeclKind::Function(f) => {
                        c.check_type_parameters(&f.type_parameters, Variance::In);
                        c.check_callable(m, callable);
                    }
                    DeclKind::Property(p) => {
                        c.check_type_parameters(&p.type_parameters, Variance::In);
                        c.check_callable(m, callable);
                    }
                    // Constructors return the class type, enum entries the enum type: the class's
                    // own parameters are always allowed there.
                    _ => {}
                }
            }
            Some(Sym::Class(nested)) => {
                if nested.data().status.get().is_some_and(|s| s.visibility == Visibility::Private) {
                    continue;
                }
                if let (ClassLikeKind::TypeAlias, DeclKind::TypeAlias { type_parameters, .. }) = (nested.data().like, &member.kind) {
                    c.check_type_parameters(type_parameters, Variance::In);
                }
            }
            _ => {}
        }
    }
}

/// `EnrichedProjectionKind.getEffectiveProjectionKind` (`None`: STAR).
fn effective_projection_kind(parameter: Variance, argument: Variance) -> Option<Variance> {
    let (a, b) = if argument == Variance::Invariant { (argument, parameter) } else { (parameter, argument) };
    match (a, b) {
        (Variance::In, Variance::Out) | (Variance::Out, Variance::In) => None,
        _ => Some(b),
    }
}

fn opposite(v: Variance) -> Variance {
    match v {
        Variance::In => Variance::Out,
        Variance::Out => Variance::In,
        Variance::Invariant => Variance::Invariant,
    }
}

/// `Variance.allowsPosition`.
fn allows_position(declared: Variance, position: Variance) -> bool {
    match position {
        Variance::In => declared != Variance::Out,
        Variance::Out => declared != Variance::In,
        Variance::Invariant => declared == Variance::Invariant,
    }
}

/// `FirDiagnosticRenderers.RENDER_POSITION_VARIANCE`.
fn render_variance(v: Variance) -> &'static str {
    match v {
        Variance::In => "in",
        Variance::Out => "out",
        Variance::Invariant => "invariant",
    }
}

impl Checker<'_, '_, '_, '_> {
    /// `checkTypeParameters`.
    fn check_type_parameters(&mut self, type_parameters: &[DeclId], variance: Variance) {
        for &tp in type_parameters {
            let DeclKind::TypeParameter(decl) = &self.arena.decl(tp).kind else { continue };
            let Some(Sym::TypeParameter(param)) = self.ctx.symbol_of(self.arena, tp) else { continue };
            let Some(bounds) = param.data().bounds.get() else { continue };
            // An undeclared bound is the implicit `Any?`, which has no source.
            if bounds.len() != decl.bounds.len() {
                continue;
            }
            for (r, b) in decl.bounds.iter().zip(bounds.iter()) {
                self.check_type_ref(Some(*r), *b, variance, None);
            }
        }
    }

    /// `checkCallableDeclaration`.
    fn check_callable(&mut self, member: DeclId, callable: ktrs_sema::symbols::CallableSymbol) {
        let decl = self.arena.decl(member);
        let Some(sig) = callable.data().signature.get() else { return };
        let (context_parameters, value_parameters, receiver, return_type_ref) = match &decl.kind {
            DeclKind::Function(f) => (&f.context_parameters[..], &f.value_parameters[..], f.receiver.as_ref(), f.return_type),
            DeclKind::Property(p) => (&p.context_parameters[..], &[][..], p.receiver.as_ref(), p.return_type),
            _ => return,
        };
        let arena = self.arena;
        let parameter_type_ref = move |p: DeclId| match &arena.decl(p).kind {
            DeclKind::ValueParameter(v) => Some(v.type_ref),
            _ => None,
        };
        if decl.source.is_real() {
            if context_parameters.len() == sig.context_parameters.len() {
                for (p, t) in context_parameters.iter().zip(sig.context_parameters.iter()) {
                    self.check_type_ref(parameter_type_ref(*p), t.ty, Variance::In, None);
                }
            }
            if callable.kind() == CallableKind::Function && value_parameters.len() == sig.value_parameters.len() {
                for (p, t) in value_parameters.iter().zip(sig.value_parameters.iter()) {
                    self.check_type_ref(parameter_type_ref(*p), t.ty, Variance::In, None);
                }
            }
        }
        let status = callable.data().status.get();
        let is_var_or_lateinit = callable.kind() == CallableKind::Property && status.is_some_and(|s| s.has(sf::IS_VAR) || s.has(sf::LATEINIT));
        let return_variance = if is_var_or_lateinit { Variance::Invariant } else { Variance::Out };
        if let Some(return_type) = callable.data().return_type.get().copied() {
            // An implicit return type (no source) or a generated one of a written member is
            // reported on the member.
            let r = self.arena.type_ref(return_type_ref);
            let source = (matches!(r.kind, TypeRefKind::Implicit) || (!r.source.is_real() && decl.source.is_real())).then_some(decl.source);
            self.check_type_ref(Some(return_type_ref), return_type, return_variance, source);
        }
        if let (Some(r), Some(t)) = (receiver, sig.receiver) {
            self.check_type_ref(Some(r.type_ref), t, Variance::In, None);
        }
    }

    /// `checkVarianceConflict(typeRef, variance, source)`.
    fn check_type_ref(&mut self, type_ref: Option<TypeRefId>, ty: TypeId, variance: Variance, source: Option<Source>) {
        let expanded = fully_expanded(self.ctx, ty);
        let source = source.or_else(|| type_ref.map(|r| self.arena.type_ref(r).source));
        self.check(expanded, variance, type_ref, expanded, source, false);
    }

    /// `extractArgumentsTypeRefAndSource`: the written type refs of the arguments (`None` for
    /// `*`), arguments of the last qualifier part first.
    fn argument_type_refs(&self, type_ref: Option<TypeRefId>) -> Option<Vec<Option<TypeRefId>>> {
        let r = self.arena.type_ref(type_ref?);
        Some(match &r.kind {
            TypeRefKind::User { qualifier, .. } => qualifier
                .iter()
                .rev()
                .flat_map(|p| p.type_arguments.iter())
                .map(|a| match a {
                    TypeProjectionRef::Invariant(t, _) | TypeProjectionRef::In(t, _) | TypeProjectionRef::Out(t, _) => Some(*t),
                    TypeProjectionRef::Star(_) | TypeProjectionRef::Placeholder(_) => None,
                })
                .collect(),
            TypeRefKind::Function { receiver, context_parameters, parameters, return_type, .. } => {
                let mut out: Vec<Option<TypeRefId>> = context_parameters.iter().map(|c| Some(*c)).collect();
                out.extend(receiver.map(Some));
                out.extend(parameters.iter().map(|p| Some(p.type_ref)));
                out.push(Some(*return_type));
                out
            }
            _ => return None,
        })
    }

    /// `checkVarianceConflict(type, variance, typeRef, containingType, source, isInAbbreviation)`.
    fn check(&mut self, ty: TypeId, variance: Variance, type_ref: Option<TypeRefId>, containing: TypeId, source: Option<Source>, in_abbreviation: bool) {
        let report_dnn_and_flexible = self.ctx.language().supports(LanguageFeature::ReportTypeVarianceConflictsInDnnAndFlexible);
        match ty.kind() {
            TypeKind::TypeParameter { param, .. } => self.check_type_parameter(*param, ty, variance, containing, source, in_abbreviation),
            TypeKind::Class { .. } => {
                let expanded = fully_expanded(self.ctx, ty);
                let Some(class_id) = expanded.class_id() else { return };
                let Some(class) = self.ctx.r.class_like(self.ctx.session, class_id) else { return };
                if class.data().like == ClassLikeKind::TypeAlias {
                    return;
                }
                let parameters = &class.data().type_parameters;
                let argument_refs = self.argument_type_refs(type_ref);
                let is_typealias_expansion = ty.attrs().abbreviation.is_some();
                for (index, argument) in expanded.type_arguments().iter().enumerate() {
                    let Some(parameter) = parameters.get(index) else { continue };
                    let (argument_variance, argument_type) = match argument {
                        Projection::In(t) => (Variance::In, *t),
                        Projection::Out(t) => (Variance::Out, *t),
                        Projection::Invariant(t) | Projection::Conflicting(t) => (Variance::Invariant, *t),
                        Projection::Star => continue,
                    };
                    // STAR: CONFLICTING_PROJECTION is reported elsewhere.
                    let Some(effective) = effective_projection_kind(parameter.data().variance, argument_variance) else { continue };
                    let new_variance = match effective {
                        Variance::Out => variance,
                        Variance::In => opposite(variance),
                        Variance::Invariant => Variance::Invariant,
                    };
                    let sub = argument_refs.as_ref().and_then(|a| a.get(index).copied().flatten());
                    let sub_source = sub.map(|r| self.arena.type_ref(r).source).or(source);
                    self.check(argument_type, new_variance, sub, containing, sub_source, is_typealias_expansion);
                }
            }
            TypeKind::DefinitelyNotNull { original } => {
                if report_dnn_and_flexible {
                    self.check(*original, variance, type_ref, containing, source, in_abbreviation);
                }
            }
            TypeKind::Flexible { lower, .. } | TypeKind::Dynamic { lower, .. } => {
                if report_dnn_and_flexible {
                    self.check(*lower, variance, type_ref, containing, source, in_abbreviation);
                }
            }
            TypeKind::Intersection { types, .. } => {
                for t in types.iter() {
                    self.check(*t, variance, type_ref, containing, source, in_abbreviation);
                }
            }
            _ if ty.is_error() => {}
            other => panic!("unexpected type {other:?} in checkVarianceConflict"),
        }
    }

    fn check_type_parameter(&mut self, param: TypeParamId, ty: TypeId, variance: Variance, containing: TypeId, source: Option<Source>, in_abbreviation: bool) {
        let Some(source) = source else { return };
        let declared = param.data().variance;
        if allows_position(declared, variance) || fully_expanded(self.ctx, ty).attrs().flags & attr_flags::UNSAFE_VARIANCE != 0 {
            return;
        }
        let factory = if in_abbreviation { "TYPE_VARIANCE_CONFLICT_IN_EXPANDED_TYPE" } else { "TYPE_VARIANCE_CONFLICT_ERROR" };
        self.reporter.report(
            source,
            factory,
            vec![
                sr::symbol(self.ctx.r, self.ctx.session, Sym::TypeParameter(param)),
                render_variance(declared).into(),
                render_variance(variance).into(),
                TypeRenderer::new(&[containing]).render(containing),
            ],
        );
    }
}
