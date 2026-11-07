//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirExposedVisibilityDeclarationChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. Header types come from the symbols (ktrs keeps header type refs
//! unresolved); type refs only provide the sources.

use std::collections::HashSet;

use ktrs_sema::hir::{ClassKind, DeclId, DeclKind, Source, ValueParameterKind};
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol};
use ktrs_sema::types::{Projection, TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::effective_visibility::{compare_visibility, EffectiveVisibility as EV, Permissiveness, Visibilities};
use crate::checkers::features::{self, supports};
use crate::checkers::helpers::fully_expanded;

/// `RelationToType`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RelationToType {
    Constructor,
    Container,
    Argument,
    ArgumentContainer,
}

impl RelationToType {
    fn container_relation(self) -> Self {
        match self {
            Self::Constructor | Self::Container => Self::Container,
            Self::Argument | Self::ArgumentContainer => Self::ArgumentContainer,
        }
    }
    fn description(self) -> &'static str {
        match self {
            Self::Constructor => "",
            Self::Container => " containing declaration",
            Self::Argument => " argument",
            Self::ArgumentContainer => " argument containing declaration",
        }
    }
}

/// `SymbolWithRelation`.
struct Exposure {
    symbol: ClassSymbol,
    symbol_visibility: EV,
    relation: RelationToType,
    base_visibility: EV,
}

impl Exposure {
    fn report(&self, reporter: &mut Reporter<'_>, factory: &'static str, source: Source) {
        reporter.report(
            source,
            factory,
            vec![
                self.base_visibility.render(),
                self.symbol.class_id().short_name().to_string(),
                self.relation.description().into(),
                self.symbol_visibility.render(),
            ],
        );
    }
}

/// `FirExposedVisibilityDeclarationChecker`.
pub fn exposed_visibility_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let checker = Checker { ctx, vis: Visibilities::new(ctx), d };
    match &d.decl.kind {
        DeclKind::TypeAlias { type_parameters, .. } => checker.check_type_alias(type_parameters, reporter),
        DeclKind::Property(_) => checker.check_property(reporter),
        DeclKind::Function(_) | DeclKind::Constructor(_) => checker.check_function(reporter),
        DeclKind::Class(_) => checker.check_class(reporter),
        _ => {}
    }
}

struct Checker<'c, 'a> {
    ctx: &'c CheckerContext<'a>,
    vis: Visibilities<'c, 'a>,
    d: &'c DeclNode<'a>,
}

impl Checker<'_, '_> {
    fn type_ref_source(&self, id: ktrs_sema::hir::TypeRefId) -> Source {
        self.d.arena.type_ref(id).source
    }

    fn check_class(&self, reporter: &mut Reporter<'_>) {
        let DeclKind::Class(c) = &self.d.decl.kind else { return };
        let Some(class) = self.d.class() else { return };
        let Some(visibility) = self.vis.of_class(class) else { return };
        self.check_supertypes(c, class, visibility, reporter);
        self.check_parameter_bounds(&c.type_parameters, visibility, true, reporter);
    }

    fn check_supertypes(&self, c: &ktrs_sema::hir::ClassDecl, class: ClassSymbol, visibility: EV, reporter: &mut Reporter<'_>) {
        if visibility == EV::Local {
            return;
        }
        let Some(supertypes) = class.data().supertypes.get() else { return };
        if supertypes.len() != c.super_types.len() {
            return;
        }
        let is_interface = c.class_kind == ClassKind::Interface;
        for (&r, &supertype) in c.super_types.iter().zip(supertypes.iter()) {
            let source = self.type_ref_source(r);
            // `EnumSuperTypeRef` and the other implicit supertypes have no real source.
            if !source.is_real() {
                continue;
            }
            let Some(class_symbol) = regular_class(self.ctx, supertype) else { continue };
            let super_is_interface = class_symbol.data().like == ClassLikeKind::Class(ClassKind::Interface);
            if super_is_interface != is_interface {
                continue;
            }
            if let Some(e) = self.find_exposure(supertype, visibility, false) {
                e.report(reporter, if is_interface { "EXPOSED_SUPER_INTERFACE" } else { "EXPOSED_SUPER_CLASS" }, source);
            }
        }
    }

    /// `checkParameterBounds`.
    fn check_parameter_bounds(&self, type_parameters: &[DeclId], visibility: EV, is_class: bool, reporter: &mut Reporter<'_>) {
        if visibility == EV::Local || matches!(self.d.decl.kind, DeclKind::Constructor(_)) {
            return;
        }
        let language = self.ctx.language();
        let factory = |feature| {
            if supports(language, feature) || is_class {
                "EXPOSED_TYPE_PARAMETER_BOUND"
            } else {
                "EXPOSED_TYPE_PARAMETER_BOUND_DEPRECATION_WARNING"
            }
        };
        let for_non_internal = factory(features::ReportExposedTypeForMoreCasesOfTypeParameterBounds);
        let for_internal = factory(features::ReportExposedTypeForInternalTypeParameterBounds);
        for &tp in type_parameters {
            let DeclKind::TypeParameter(decl) = &self.d.arena.decl(tp).kind else { continue };
            let Some(Sym::TypeParameter(param)) = self.ctx.symbol_of(self.d.arena, tp) else { continue };
            let Some(bounds) = param.data().bounds.get() else { continue };
            // `resolvedBounds` pair with the declared bound refs.
            if bounds.len() != decl.bounds.len() {
                continue;
            }
            for (&r, &bound) in decl.bounds.iter().zip(bounds.iter()) {
                // An exposure due to a private type overtakes one due to an internal type.
                let found = self
                    .find_exposure(bound, visibility, true)
                    .map(|e| (e, for_non_internal))
                    .or_else(|| self.find_exposure(bound, visibility, false).map(|e| (e, for_internal)));
                if let Some((e, factory)) = found {
                    e.report(reporter, factory, self.type_ref_source(r));
                }
            }
        }
    }

    fn check_type_alias(&self, type_parameters: &[DeclId], reporter: &mut Reporter<'_>) {
        let Some(alias) = self.d.class() else { return };
        let Some(visibility) = self.vis.of_class(alias) else { return };
        if visibility == EV::Local {
            return;
        }
        self.check_parameter_bounds(type_parameters, visibility, false, reporter);
        if let Some(&expanded) = alias.data().alias_expansion.get() {
            if let Some(e) = self.find_exposure(expanded, visibility, false) {
                e.report(reporter, "EXPOSED_TYPEALIAS_EXPANDED_TYPE", self.d.decl.source);
            }
        }
    }

    fn check_function(&self, reporter: &mut Reporter<'_>) {
        if !self.d.decl.source.is_real() {
            return;
        }
        let Some(function) = self.d.callable() else { return };
        let Some(mut visibility) = self.vis.of_callable(function) else { return };
        let (type_parameters, value_parameters, context_parameters, receiver) = match &self.d.decl.kind {
            DeclKind::Function(f) => (&f.type_parameters[..], &f.value_parameters, &f.context_parameters, f.receiver.as_ref()),
            DeclKind::Constructor(c) => {
                if function.data().status.get().is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::FROM_SEALED)) {
                    visibility = EV::PrivateInClass;
                }
                (&c.type_parameters[..], &c.value_parameters, &c.context_parameters, None)
            }
            _ => return,
        };
        let is_non_local = visibility != EV::Local;
        let Some(signature) = function.data().signature.get() else { return };
        if is_non_local && matches!(self.d.decl.kind, DeclKind::Function(_)) {
            if let Some(&ret) = function.data().return_type.get() {
                if let Some(e) = self.find_exposure(ret, visibility, false) {
                    e.report(reporter, "EXPOSED_FUNCTION_RETURN_TYPE", self.d.decl.source);
                }
            }
        }
        if value_parameters.len() == signature.value_parameters.len() {
            for (&p, vp) in value_parameters.iter().zip(signature.value_parameters.iter()) {
                self.check_parameter_exposure(p, vp.ty, visibility, reporter);
            }
        }
        if context_parameters.len() == signature.context_parameters.len() {
            for (&p, vp) in context_parameters.iter().zip(signature.context_parameters.iter()) {
                self.check_parameter_exposure(p, vp.ty, visibility, reporter);
            }
        }
        if is_non_local {
            if let (Some(r), Some(ty)) = (receiver, signature.receiver) {
                if let Some(e) = self.find_exposure(ty, visibility, false) {
                    e.report(reporter, "EXPOSED_RECEIVER_TYPE", self.type_ref_source(r.type_ref));
                }
            }
        }
        self.check_parameter_bounds(type_parameters, visibility, false, reporter);
    }

    fn check_property(&self, reporter: &mut Reporter<'_>) {
        let DeclKind::Property(p) = &self.d.decl.kind else { return };
        // Primary constructor properties are checked with the parameters; enum generated
        // declarations have a fake source.
        if p.from_parameter.is_some() || p.is_local || !self.d.decl.source.is_real() {
            return;
        }
        let Some(property) = self.d.callable() else { return };
        let Some(visibility) = self.vis.of_callable(property) else { return };
        if visibility == EV::Local {
            return;
        }
        if let Some(&ty) = property.data().return_type.get() {
            if let Some(e) = self.find_exposure(ty, visibility, false) {
                e.report(reporter, "EXPOSED_PROPERTY_TYPE", self.d.decl.source);
            }
        }
        let signature = property.data().signature.get();
        if let (Some(r), Some(ty)) = (&p.receiver, signature.and_then(|s| s.receiver)) {
            if let Some(e) = self.find_exposure(ty, visibility, false) {
                e.report(reporter, "EXPOSED_RECEIVER_TYPE", self.type_ref_source(r.type_ref));
            }
        }
        self.check_parameter_bounds(&p.type_parameters, visibility, false, reporter);
        if let Some(signature) = signature {
            if p.context_parameters.len() == signature.context_parameters.len() {
                for (&c, vp) in p.context_parameters.iter().zip(signature.context_parameters.iter()) {
                    self.check_parameter_exposure(c, vp.ty, visibility, reporter);
                }
            }
        }
    }

    /// `FirValueParameter.checkExposure`.
    fn check_parameter_exposure(&self, parameter: DeclId, ty: TypeId, visibility: EV, reporter: &mut Reporter<'_>) {
        let decl = self.d.arena.decl(parameter);
        let DeclKind::ValueParameter(vp) = &decl.kind else { return };
        if visibility != EV::Local {
            if let Some(e) = self.find_exposure(ty, visibility, false) {
                let factory = if vp.kind == ValueParameterKind::LegacyContextReceiver { "EXPOSED_RECEIVER_TYPE" } else { "EXPOSED_PARAMETER_TYPE" };
                e.report(reporter, factory, decl.source);
                return;
            }
        }
        if vp.val_or_var.is_none() {
            return;
        }
        let Some(property) = self.corresponding_property(parameter) else { return };
        let Some(property_visibility) = self.vis.of_callable(property) else { return };
        if property_visibility == EV::Local {
            return;
        }
        let Some(&property_type) = property.data().return_type.get() else { return };
        if let Some(e) = self.find_exposure(property_type, property_visibility, false) {
            e.report(reporter, "EXPOSED_PROPERTY_TYPE_IN_CONSTRUCTOR_ERROR", decl.source);
        }
    }

    /// `correspondingProperty` of a primary constructor parameter: the class property generated
    /// from it.
    fn corresponding_property(&self, parameter: DeclId) -> Option<ktrs_sema::symbols::CallableSymbol> {
        let class = self.ctx.containing_declarations.last()?;
        let DeclKind::Class(c) = &class.decl.kind else { return None };
        let property = c.declarations.iter().copied().find(|&m| {
            matches!(&class.arena.decl(m).kind, DeclKind::Property(p) if p.from_parameter == Some(parameter))
        })?;
        match self.ctx.symbol_of(class.arena, property)? {
            Sym::Callable(c) => Some(c),
            _ => None,
        }
    }

    /// `ConeKotlinType.findVisibilityExposure`.
    fn find_exposure(&self, ty: TypeId, base: EV, ignore_internal: bool) -> Option<Exposure> {
        self.find_exposure_in(ty, base, ignore_internal, &mut HashSet::new())
    }

    fn find_exposure_in(&self, ty: TypeId, base: EV, ignore_internal: bool, visited: &mut HashSet<TypeId>) -> Option<Exposure> {
        if !visited.insert(ty) {
            return None;
        }
        let ty = match ty.kind() {
            TypeKind::Class { .. } => ty,
            TypeKind::Flexible { lower, .. } if matches!(lower.kind(), TypeKind::Class { .. }) => *lower,
            // Type parameter bounds are checked at the declaration site; captured and
            // intersection types are approximated away in public signatures.
            _ => return None,
        };
        let class_symbol = fully_expanded(self.ctx, ty).class_id().and_then(|id| self.ctx.r.class_like(self.ctx.session, id))?;
        let effective_visibility = match class_symbol.data().like {
            ClassLikeKind::AnonymousObject => None,
            _ => self.vis.of_class(class_symbol),
        };
        if ignore_internal && effective_visibility == Some(EV::Internal) {
            return None;
        }
        if let Some(ev) = effective_visibility {
            // Internal vs package private is skipped (KTLC-271 was declined).
            let mixed_internal_or_package = matches!(ev, EV::Internal | EV::PackagePrivate) && matches!(base, EV::Internal | EV::PackagePrivate) && ev != base;
            if !mixed_internal_or_package {
                let permissiveness = self.vis.relation(ev, base);
                if matches!(permissiveness, Permissiveness::Less | Permissiveness::Unknown) {
                    return Some(self.symbol_with_relation(class_symbol, ev, base, visited.len() > 1));
                }
            }
        }
        for (index, argument) in ty.type_arguments().iter().enumerate() {
            let found = match argument {
                Projection::Star => {
                    let bounds = regular_class(self.ctx, ty)
                        .and_then(|c| c.data().type_parameters.get(index).copied())
                        .and_then(|p| p.data().bounds.get());
                    bounds.and_then(|b| b.iter().find_map(|&b| self.find_exposure_in(b, base, ignore_internal, visited)))
                }
                p => p.type_or_none().and_then(|t| self.find_exposure_in(t, base, ignore_internal, visited)),
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// `symbolWithRelation`: the outermost container that is as invisible as the symbol.
    fn symbol_with_relation(&self, symbol: ClassSymbol, symbol_visibility: EV, base_visibility: EV, from_type_argument: bool) -> Exposure {
        let visibility = symbol_visibility.to_visibility();
        let visibility_of = |s: ClassSymbol| s.data().status.get().map(|st| st.visibility);
        let mut lowest_visibility = visibility_of(symbol);
        let mut lowest = symbol;
        let mut current = symbol.class_id().outer().and_then(|o| self.ctx.r.class_like(self.ctx.session, o));
        while let Some(c) = current {
            if lowest_visibility == Some(visibility) {
                break;
            }
            let current_visibility = visibility_of(c);
            if let (Some(cv), Some(lv)) = (current_visibility, lowest_visibility) {
                if compare_visibility(cv, lv).is_some_and(|r| r < 0) {
                    lowest = c;
                    lowest_visibility = Some(cv);
                }
            }
            current = c.class_id().outer().and_then(|o| self.ctx.r.class_like(self.ctx.session, o));
        }
        let default = if from_type_argument { RelationToType::Argument } else { RelationToType::Constructor };
        Exposure {
            symbol: lowest,
            symbol_visibility,
            relation: if lowest != symbol { default.container_relation() } else { default },
            base_visibility,
        }
    }
}

/// `ConeKotlinType.toRegularClassSymbol()`.
fn regular_class(ctx: &CheckerContext<'_>, t: TypeId) -> Option<ClassSymbol> {
    let sym = t.lower_bound_if_flexible().class_id().and_then(|id| ctx.r.class_like(ctx.session, id))?;
    (sym.data().like != ClassLikeKind::TypeAlias).then_some(sym)
}
