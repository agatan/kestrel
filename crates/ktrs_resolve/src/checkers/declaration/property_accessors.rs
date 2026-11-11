//! Port of FirPropertyAccessorsTypesChecker from compiler/fir/checkers/checkers.common/src/
//! org/jetbrains/kotlin/fir/analysis/checkers/declaration of the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License
//! 2.0). Modified: translated to Rust; resolved accessor symbols provide explicit types.
use ktrs_sema::hir::{ClassKind, DeclKind, Modality, Modifiers, Visibility};
use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::effective_visibility::compare_visibility;
use crate::checkers::renderers::TypeRenderer;

pub fn property_accessors_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    let Some(property) = d.callable() else { return };
    let Some(status) = property.data().status.get() else { return };
    let Some(&ty) = property.data().return_type.get() else { return };
    let member = property.data().dispatch_class.is_some();
    let abstract_allowed = ctx.containing_class().is_some_and(|c| matches!(c.symbol, Some(Sym::Class(c)) if matches!(ctx.r.class_status(c).modality, Modality::Abstract | Modality::Sealed) || matches!(ctx.r.class_kind(c), Some(ClassKind::Interface | ClassKind::EnumClass))));
    let effectively_final = status.modality == Modality::Final || ctx.containing_class().is_none_or(|c| match c.symbol {
        Some(Sym::Class(c)) => ctx.r.class_kind(c) != Some(ClassKind::EnumClass) && ctx.r.class_status(c).modality == Modality::Final,
        _ => true,
    });
    let legally_abstract = status.modality == Modality::Abstract && abstract_allowed;
    for id in p.getter.iter().chain(&p.setter) {
        let decl = d.arena.decl(*id);
        let DeclKind::PropertyAccessor(a) = &decl.kind else { continue };
        // Generated delegated accessors have bodies but are not explicit source accessors.
        if !decl.source.is_real() { continue; }
        let Some(Sym::Callable(accessor)) = ctx.symbol_of(d.arena, *id) else { continue };
        let Some(accessor_status) = accessor.data().status.get() else { continue };
        if p.delegate.is_some() && a.body.is_some() { reporter.report(decl.source, "ACCESSOR_FOR_DELEGATED_PROPERTY", vec![]); }
        if a.is_getter {
            if accessor_status.visibility != status.visibility { reporter.report(decl.source, "GETTER_VISIBILITY_DIFFERS_FROM_PROPERTY_VISIBILITY", vec![]); }
            if member && a.body.is_some() && p.delegate.is_none() && legally_abstract { reporter.report(decl.source, "ABSTRACT_PROPERTY_WITH_GETTER", vec![]); }
            let source = d.arena.type_ref(a.return_type).source;
            if source.is_real() {
                if let Some(&actual) = accessor.data().return_type.get() {
                    if !ty.is_error() && !actual.is_error() && actual != ty {
                        let renderer = TypeRenderer::new(&[ty, actual]);
                        reporter.report(source, "WRONG_GETTER_RETURN_TYPE", vec![renderer.render(ty), renderer.render(actual)]);
                    }
                }
            }
        } else {
            if !p.is_var && !d.decl.modifiers.has(Modifiers::LATEINIT) { reporter.report(decl.source, "VAL_WITH_SETTER", vec![]); }
            if compare_visibility(accessor_status.visibility, status.visibility).is_none_or(|c| c > 0) { reporter.report(decl.source, "SETTER_VISIBILITY_INCONSISTENT_WITH_PROPERTY_VISIBILITY", vec![]); }
            if member {
                if accessor_status.visibility == Visibility::Private && status.visibility != Visibility::Private {
                    if legally_abstract { reporter.report(decl.source, "PRIVATE_SETTER_FOR_ABSTRACT_PROPERTY", vec![]); }
                    else if !effectively_final { reporter.report(decl.source, "PRIVATE_SETTER_FOR_OPEN_PROPERTY", vec![]); }
                }
                if legally_abstract && a.body.is_some() { reporter.report(decl.source, "ABSTRACT_PROPERTY_WITH_SETTER", vec![]); }
            }
            if let Some(&pid) = a.value_parameters.first() {
                let DeclKind::ValueParameter(parameter) = &d.arena.decl(pid).kind else { continue };
                if parameter.is_vararg { continue; }
                if let Some(actual) = accessor.data().signature.get().and_then(|s| s.value_parameters.first()).map(|p| p.ty) {
                    if !ty.is_error() && !actual.is_error() && ty.with_attrs(Default::default()) != actual.with_attrs(Default::default()) {
                        let renderer = TypeRenderer::new(&[ty, actual]);
                        reporter.report(d.arena.type_ref(parameter.type_ref).source, "WRONG_SETTER_PARAMETER_TYPE", vec![renderer.render(ty), renderer.render(actual)]);
                    }
                }
            }
            if accessor.data().return_type.get().is_some_and(|t| !t.is_error() && crate::checkers::helpers::fully_expanded(ctx, *t).class_id() != Some(ktrs_sema::standard::standard_class_ids().unit)) {
                reporter.report(d.arena.type_ref(a.return_type).source, "WRONG_SETTER_RETURN_TYPE", vec![]);
            }
        }
    }
}
