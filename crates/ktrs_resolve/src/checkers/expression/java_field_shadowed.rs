//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! expression/FirFieldAccessShadowedByInvisibleKotlinProperty.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust. `hasBackingField` is known for properties of
//! source files (not for members of local classes nor for library properties, which are taken
//! to have none); visibility is checked without the dispatch receiver.

use ktrs_sema::hir::{DeclKind, ExprKind};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, Origin};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::helpers::{fully_expanded, is_member_visible, resolved_callable};
use crate::member_scopes::copy_type::CallableCopyTypeCalculator;

/// `FirFieldAccessShadowedByInvisibleKotlinProperty` and
/// `FirFieldReferenceShadowedByInvisibleKotlinProperty`.
pub fn field_access_shadowed_by_invisible_kotlin_property_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    use crate::checkers::features::{supports, ProperFieldAccessGenerationForFieldAccessShadowedByKotlinProperty};
    let access = match &e.expr.kind {
        ExprKind::QualifiedAccess { resolved, .. } | ExprKind::CallableReference { resolved, .. } => resolved.as_deref(),
        _ => return,
    };
    let Some(field) = resolved_callable(e).filter(|c| c.kind() == CallableKind::Field && c.data().origin.is_java()) else { return };
    if supports(ctx.language(), ProperFieldAccessGenerationForFieldAccessShadowedByKotlinProperty) {
        return;
    }
    let Some(receiver_type) = access.and_then(|a| a.dispatch_receiver).and_then(|r| e.at(r).ty()) else { return };
    let Some(phase) = ctx.bodies.phase() else { return };
    let scopes = phase.scope_session(ctx.session);
    let name = field.name();
    let report = |reporter: &mut Reporter<'_>, property: CallableSymbol| {
        reporter.report(e.expr.source, "JAVA_FIELD_SHADOWED_BY_KOTLIN_PROPERTY", vec![crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, Sym::Callable(property))]);
    };
    // `checkClashWithInvisibleProperty`.
    if let Some(scope) = scopes.type_scope(receiver_type, CallableCopyTypeCalculator::CalculateDeferredForceLazyResolution) {
        let mut properties = Vec::new();
        scope.process_properties_by_name(name, &mut |p| properties.push(p));
        if let Some(property) = properties.into_iter().find(|p| p.kind() == CallableKind::Property && has_backing_field(ctx, *p) && !is_member_visible(ctx, *p)) {
            report(reporter, property);
        }
    }
    // `checkClashWithCompanionProperty`.
    let Some(class) = crate::checkers::declaration::supertypes::regular_class(ctx, fully_expanded(ctx, receiver_type)) else { return };
    let Some(companion) = class.data().companion.and_then(|n| ctx.r.class_like(ctx.session, class.class_id().nested(n))) else { return };
    let scope = scopes.unsubstituted_scope(companion);
    let mut properties = Vec::new();
    scope.process_properties_by_name(name, &mut |p| properties.push(p));
    if let Some(property) = properties.into_iter().find(|p| p.kind() == CallableKind::Property && has_backing_field(ctx, *p)) {
        report(reporter, property);
    }
}

/// `FirPropertySymbol.hasBackingField` of a property of a source file.
fn has_backing_field(ctx: &CheckerContext<'_>, property: CallableSymbol) -> bool {
    let property = crate::member_scopes::unwrap_fake_overrides(property);
    let Origin::Source { file, decl, .. } = property.data().origin else { return false };
    let hir = ctx.r.hir_file(file);
    let DeclKind::Property(p) = &hir.decl(decl).kind else { return false };
    let Some(status) = property.data().status.get() else { return false };
    let field = property.data().accessors.get().and_then(|a| a.backing_field);
    let phase = ctx.bodies.phase();
    crate::body::cfa::has_backing_field(p, status, |d| hir.decl(d), |code| match (field, phase.and_then(|ph| ph.resolved(file, code.body))) {
        (Some(field), Some(body)) => crate::body::cfa::arena_refers_to(&body.arena, field),
        _ => false,
    })
}
