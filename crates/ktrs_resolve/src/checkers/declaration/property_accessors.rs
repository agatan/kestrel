//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirPropertyAccessorsTypesChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust.
//!
//! Business concept: the accessors of a property must agree with the property: a getter is as
//! visible as its property and returns its type; a setter exists only for a `var`, is not more
//! visible than its property, takes a value of the property type and returns `Unit`; abstract
//! and delegated properties have no accessor bodies of their own.

use ktrs_sema::hir::{ClassKind, Decl, DeclId, DeclKind, Desugaring, ExprKind, Modality, SrcKind, Stmt, Visibility};
use ktrs_sema::symbols::CallableSymbol;
use ktrs_sema::typesystem::type_utils;

use crate::checkers::context::{Arena, CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::renderers::TypeRenderer;
use crate::checkers::symbol_renderer::callable_status;

/// `FirPropertyAccessorsTypesChecker`.
pub fn property_accessors_types_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    let Some(symbol) = d.callable() else { return };
    let Some(property_type) = symbol.data().return_type.get().copied() else { return };
    let accessors = symbol.data().accessors.get().copied().unwrap_or_default();
    let property = Property { ctx, d, p, symbol, property_type };
    if let (Some(getter), Some(getter_symbol)) = (p.getter, accessors.getter) {
        property.check_getter(getter, getter_symbol, reporter);
    }
    if let (Some(setter), Some(setter_symbol)) = (p.setter, accessors.setter) {
        property.check_setter(setter, setter_symbol, reporter);
    }
}

struct Property<'a, 'c> {
    ctx: &'a CheckerContext<'c>,
    d: &'a DeclNode<'c>,
    p: &'a ktrs_sema::hir::PropertyDecl,
    symbol: CallableSymbol,
    property_type: ktrs_sema::types::TypeId,
}

impl Property<'_, '_> {
    fn accessor(&self, id: DeclId) -> Option<(&Decl, &ktrs_sema::hir::AccessorDecl)> {
        let decl = self.d.arena.decl(id);
        match &decl.kind {
            DeclKind::PropertyAccessor(a) => Some((decl, a)),
            _ => None,
        }
    }

    fn visibility(&self, symbol: CallableSymbol) -> Visibility {
        crate::visibility::callable_visibility(self.ctx.r, symbol)
    }

    /// `property.symbol.callableId?.classId != null`.
    fn is_member(&self) -> bool {
        !self.p.is_local && self.symbol.data().id.class.is_some()
    }

    /// `isLegallyAbstract`: an abstract property of a class that can have abstract members.
    fn is_legally_abstract(&self) -> bool {
        if callable_status(self.ctx.r, self.symbol).modality != Modality::Abstract {
            return false;
        }
        // `findClosestClassOrObject()` that is a `FirRegularClassSymbol` with
        // `canHaveAbstractDeclaration`.
        let Some(containing) = self.ctx.containing_declarations.iter().rev().find(|c| matches!(c.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_))) else { return false };
        let (DeclKind::Class(class), Some(Sym::Class(class_symbol))) = (&containing.decl.kind, containing.symbol) else { return false };
        class.class_kind == ClassKind::Interface || class.class_kind == ClassKind::EnumClass || matches!(self.ctx.r.modality(class_symbol), Modality::Abstract | Modality::Sealed)
    }

    /// `checkAccessorForDelegatedProperty`.
    fn check_accessor_for_delegated_property(&self, decl: &Decl, accessor: &ktrs_sema::hir::AccessorDecl, reporter: &mut Reporter<'_>) {
        if self.p.delegate.is_none() {
            return;
        }
        let Some(body) = accessor.body else { return };
        if !self.has_generated_delegate_body(body) {
            reporter.report(decl.source, "ACCESSOR_FOR_DELEGATED_PROPERTY", Vec::new());
        }
    }

    /// `hasGeneratedDelegateBody`: the first statement of the body is generated for the delegate.
    fn has_generated_delegate_body(&self, body: ktrs_sema::hir::Code) -> bool {
        let (arena, root) = match self.d.arena {
            Arena::File(_) => match self.ctx.bodies.resolved(body.body) {
                Some(resolved) => resolved,
                // Without the resolved body nothing is known: no diagnostic.
                None => return true,
            },
            Arena::Body(_, arena) => (arena, body.root),
        };
        let ExprKind::Block { statements } = &arena.expr(root).kind else { return false };
        let source = match statements.first() {
            Some(Stmt::Expr(e)) => arena.expr(*e).source,
            Some(Stmt::Decl(d)) => arena.decl(*d).source,
            None => return false,
        };
        matches!(source.kind, SrcKind::Desugared(Desugaring::DelegatedPropertyGetter | Desugaring::DelegatedPropertySetter))
    }

    /// `checkGetter`.
    fn check_getter(&self, id: DeclId, getter: CallableSymbol, reporter: &mut Reporter<'_>) {
        let Some((decl, accessor)) = self.accessor(id) else { return };
        self.check_accessor_for_delegated_property(decl, accessor, reporter);
        if is_implicit_delegate_accessor(decl) {
            return;
        }
        if self.visibility(getter) != self.visibility(self.symbol) {
            reporter.report(decl.source, "GETTER_VISIBILITY_DIFFERS_FROM_PROPERTY_VISIBILITY", Vec::new());
        }
        if self.is_member() && accessor.body.is_some() && self.p.delegate.is_none() && self.is_legally_abstract() {
            reporter.report(decl.source, "ABSTRACT_PROPERTY_WITH_GETTER", Vec::new());
        }
        let return_type_ref = self.d.arena.type_ref(accessor.return_type);
        if !return_type_ref.source.is_real() {
            return;
        }
        let Some(getter_type) = getter.data().return_type.get().copied() else { return };
        if self.property_type.is_error() || getter_type.is_error() {
            return;
        }
        if !type_utils::cone_equals(getter_type, self.property_type) {
            let renderer = TypeRenderer::new(&[self.property_type, getter_type]);
            reporter.report(return_type_ref.source, "WRONG_GETTER_RETURN_TYPE", vec![renderer.render(self.property_type), renderer.render(getter_type)]);
        }
    }

    /// `checkSetter`.
    fn check_setter(&self, id: DeclId, setter: CallableSymbol, reporter: &mut Reporter<'_>) {
        let Some((decl, accessor)) = self.accessor(id) else { return };
        // Upstream excludes `lateinit val` (the experimental LateinitVals of 2.5); kotlinc 2.4.21
        // reports every `val`.
        if !self.p.is_var {
            reporter.report(decl.source, "VAL_WITH_SETTER", Vec::new());
        }
        self.check_accessor_for_delegated_property(decl, accessor, reporter);
        if is_implicit_delegate_accessor(decl) {
            return;
        }
        let (setter_visibility, property_visibility) = (self.visibility(setter), self.visibility(self.symbol));
        if compare_visibilities(setter_visibility, property_visibility).is_none_or(|c| c > 0) {
            reporter.report(decl.source, "SETTER_VISIBILITY_INCONSISTENT_WITH_PROPERTY_VISIBILITY", Vec::new());
        }
        if self.is_member() {
            let is_legally_abstract = self.is_legally_abstract();
            if setter_visibility == Visibility::Private && property_visibility != Visibility::Private {
                if is_legally_abstract {
                    reporter.report(decl.source, "PRIVATE_SETTER_FOR_ABSTRACT_PROPERTY", Vec::new());
                } else if !self.is_effectively_final() {
                    reporter.report(decl.source, "PRIVATE_SETTER_FOR_OPEN_PROPERTY", Vec::new());
                }
            }
            if is_legally_abstract && accessor.body.is_some() {
                reporter.report(decl.source, "ABSTRACT_PROPERTY_WITH_SETTER", Vec::new());
            }
        }
        let Some(parameter) = accessor.value_parameters.first().copied() else { return };
        let DeclKind::ValueParameter(parameter_decl) = &self.d.arena.decl(parameter).kind else { return };
        if parameter_decl.is_vararg {
            return;
        }
        let Some(parameter_type) = setter.data().signature.get().and_then(|s| s.value_parameters.first()).map(|p| p.ty) else { return };
        if self.property_type.is_error() || parameter_type.is_error() {
            return;
        }
        let bare = |t| type_utils::with_attributes(t, Default::default());
        if !type_utils::cone_equals(bare(parameter_type), bare(self.property_type)) && !type_utils::has_error(parameter_type) {
            let renderer = TypeRenderer::new(&[self.property_type, parameter_type]);
            reporter.report(
                self.d.arena.type_ref(parameter_decl.type_ref).source,
                "WRONG_SETTER_PARAMETER_TYPE",
                vec![renderer.render(self.property_type), renderer.render(parameter_type)],
            );
        }
        let Some(return_type) = setter.data().return_type.get().copied() else { return };
        if !type_utils::is_unit(fully_expanded(self.ctx, return_type)) {
            reporter.report(self.d.arena.type_ref(accessor.return_type).source, "WRONG_SETTER_RETURN_TYPE", Vec::new());
        }
    }

    /// `FirMemberDeclaration.isEffectivelyFinal()`.
    fn is_effectively_final(&self) -> bool {
        let status = callable_status(self.ctx.r, self.symbol);
        if status.modality == Modality::Final {
            return true;
        }
        let Some(class) = self.symbol.data().dispatch_class.and_then(|c| self.ctx.r.class_like(self.ctx.session, c)) else { return true };
        // An enum class has enum entries and hence is not considered final.
        if self.ctx.r.class_kind(class) == Some(ClassKind::EnumClass) {
            return false;
        }
        self.ctx.r.modality(class) == Modality::Final
    }
}

/// `isImplicitDelegateAccessor`: no accessor was written for the delegated property.
fn is_implicit_delegate_accessor(decl: &Decl) -> bool {
    matches!(decl.source.kind, SrcKind::Desugared(Desugaring::DelegatedPropertyGetter | Desugaring::DelegatedPropertySetter))
}

/// `Visibility.compareTo` (`Visibilities.compareLocal`): `None` for incomparable visibilities.
fn compare_visibilities(first: Visibility, second: Visibility) -> Option<i32> {
    if first == second {
        return Some(0);
    }
    let order = |v: Visibility| match v {
        Visibility::PrivateToThis | Visibility::Private => Some(0),
        Visibility::Internal | Visibility::Protected => Some(1),
        Visibility::Public => Some(2),
        _ => None,
    };
    match (order(first), order(second)) {
        (Some(a), Some(b)) if a != b => Some(a - b),
        _ => None,
    }
}
