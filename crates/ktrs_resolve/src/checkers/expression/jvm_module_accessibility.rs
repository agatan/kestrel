//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! {expression/FirJvmModuleAccessibilityQualifiedAccessChecker,
//! expression/FirJvmModuleAccessibilityResolvedQualifierChecker,
//! type/FirJvmModuleAccessibilityTypeChecker}.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. Of `CliJavaModuleResolver.checkAccessibility` the access to a
//! class of a JDK image module is ported: JAVA_MODULE_DOES_NOT_EXPORT_PACKAGE. The CLI analyses
//! light trees, whose files are no virtual files, so "our" module is always unknown: a named
//! source module is checked like the unnamed one (no `reads` check, qualified exports do not
//! apply; measured with kotlinc 2.4.21). Modules of jars on the module path are not modeled.

use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol, Source};
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol, Origin};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, TypeRefNode};

/// `checkClassAccess` + `checkPackageAccess`.
fn check_class_access(ctx: &CheckerContext<'_>, class: ClassSymbol, source: Source, reporter: &mut Reporter<'_>) {
    let (Origin::Java { root } | Origin::Library { root }) = class.data().origin else { return };
    let session = ctx.r.session(ctx.session);
    let Some(library) = &session.providers.library else { return };
    let package = class.class_id().package();
    let internal = package.as_string().replace('.', "/");
    if let Some((module, false)) = library.jdk_module_of_package(root, &internal) {
        reporter.report(source, "JAVA_MODULE_DOES_NOT_EXPORT_PACKAGE", vec![module, package.as_string()]);
    }
}

/// `FirJvmModuleAccessibilityTypeChecker`.
pub fn jvm_module_accessibility_type_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(class) = t.ty.and_then(|ty| crate::checkers::helpers::class_symbol(ctx, ty)) else { return };
    check_class_access(ctx, class, t.type_ref.source, reporter);
}

/// `FirJvmModuleAccessibilityQualifiedAccessChecker` (members of classes; top-level callables
/// of Kotlin binaries are never in a JDK module).
pub fn jvm_module_accessibility_qualified_access_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let callee = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } | ExprKind::ComponentCall { callee, .. } => callee,
        _ => return,
    };
    let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(callable), source, .. } = callee else { return };
    if callable.data().origin.is_source() {
        return;
    }
    let Some(class) = crate::member_scopes::containing_class_lookup_tag(*callable).and_then(|id| ctx.r.class_like(ctx.session, id)) else { return };
    if !matches!(class.data().like, ClassLikeKind::Class(_)) {
        return;
    }
    check_class_access(ctx, class, if source.node.is_none() { e.expr.source } else { *source }, reporter);
}

/// `FirJvmModuleAccessibilityResolvedQualifierChecker`.
pub fn jvm_module_accessibility_resolved_qualifier_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::ResolvedQualifier(q) = &e.expr.kind else { return };
    let Some(class) = q.symbol.filter(|c| matches!(c.data().like, ClassLikeKind::Class(_))) else { return };
    check_class_access(ctx, class, e.expr.source, reporter);
}
