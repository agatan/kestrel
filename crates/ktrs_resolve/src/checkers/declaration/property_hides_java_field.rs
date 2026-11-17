//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! declaration/FirPropertyHidesJavaFieldChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; `isVisibleForOverriding` of a private property against a field is the
//! package check of a package-private field.

use ktrs_sema::hir::{DeclKind, Visibility};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, Origin};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::expression::deprecation::{callable_deprecation, Level};
use crate::checkers::helpers::source_in_arena;
use crate::member_scopes;

/// `FirPropertyHidesJavaFieldChecker`.
pub fn property_hides_java_field_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if !matches!(d.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)) {
        return;
    }
    let Some(class) = d.class() else { return };
    let Some(phase) = ctx.bodies.phase() else { return };
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
    let mut names: Vec<_> = scope.callable_names().iter().copied().collect();
    names.sort_by_key(|n| n.as_str());
    for name in names {
        let mut properties: Vec<CallableSymbol> = Vec::new();
        let mut fields: Vec<CallableSymbol> = Vec::new();
        scope.process_properties_by_name(name, &mut |p| match p.kind() {
            CallableKind::Property => properties.push(p),
            CallableKind::Field => fields.push(p),
            _ => {}
        });
        for property in properties {
            if member_scopes::containing_class_lookup_tag(property) != Some(class.class_id()) || !matches!(property.data().origin, Origin::Source { .. } | Origin::Local { .. }) {
                continue;
            }
            let Some(signature) = property.data().signature.get() else { continue };
            if signature.receiver.is_some() || !signature.context_parameters.is_empty() {
                continue;
            }
            if callable_deprecation(ctx, property).is_some_and(|dep| dep.level == Level::Hidden) {
                continue;
            }
            let property_visibility = member_scopes::status(property).visibility;
            let hidden = fields.iter().copied().find(|f| {
                let field_visibility = member_scopes::status(*f).visibility;
                if !f.data().origin.is_java() || field_visibility == Visibility::Private {
                    return false;
                }
                // A private property is visible only inside its class: it hides only fields
                // visible there for overriding.
                !(matches!(property_visibility, Visibility::Private | Visibility::PrivateToThis) && !visible_for_overriding(class.class_id(), *f, field_visibility))
            });
            let Some(field) = hidden else { continue };
            if let Some(source) = source_in_arena(ctx, d.arena, property.data().origin) {
                reporter.report(source, "PROPERTY_HIDES_JAVA_FIELD", vec![crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, Sym::Callable(field))]);
            }
        }
    }
}

/// `isVisibleForOverriding` of a Java field from a member of `class`: package-private members
/// only in their package.
fn visible_for_overriding(class: ktrs_sema::name::ClassId, field: CallableSymbol, visibility: Visibility) -> bool {
    match visibility {
        Visibility::PackagePrivate => field.data().dispatch_class.is_some_and(|c| c.package() == class.package()),
        Visibility::Private => false,
        _ => true,
    }
}
