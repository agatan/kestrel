//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! type/PlatformClassMappedToKotlinTypeRefChecker.kt and `FirJavaClassMapper.
//! getCorrespondingKotlinClass` (compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/resolve/
//! FirJavaClassMapper.kt) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{ExprKind, Reference, TypeProjectionRef};
use ktrs_sema::types::TypeKind;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, TypeRefNode};
use crate::checkers::renderers;
use crate::java::class_map::java_to_kotlin_class_map;

/// `PlatformClassMappedToKotlinTypeRefChecker` (with the JVM class mapper).
pub fn platform_class_mapped_to_kotlin_type_ref_checker(_ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(ty) = t.ty else { return };
    let Some(class) = ty.lower_bound_if_flexible().class_id() else { return };
    if let Some(kotlin) = java_to_kotlin_class_map().map_java_to_kotlin(class.as_fq_name()) {
        reporter.report(t.type_ref.source, "PLATFORM_CLASS_MAPPED_TO_KOTLIN", vec![renderers::class_id(kotlin)]);
    }
}

/// `PlatformClassMappedToKotlinTypeRefChecker` on the type arguments the completion results
/// writer adds to a call (`computeTypeArguments`): an inferred or `_` type argument is a resolved
/// type ref too, with the callee's (fake `ImplicitTypeArgument`) or the placeholder's source.
/// `ConeKotlinType.classId` is that of the lower bound, so a flexible argument (`T := Integer!`
/// of a Java method `<T> T get(Class<T>)` called with `Integer::class.java`) is reported too.
pub fn platform_class_mapped_to_kotlin_implicit_type_argument_checker(_ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (callee, written, resolved) = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, type_arguments, resolved, .. } | ExprKind::Call { callee, type_arguments, resolved, .. } | ExprKind::CallableReference { callee, type_arguments, resolved, .. } => {
            (callee, &type_arguments[..], resolved.as_deref())
        }
        _ => return,
    };
    let Some(access) = resolved else { return };
    let callee_source = match callee {
        Reference::ResolvedNamed { source, .. } => *source,
        Reference::ResolvedError(r) => r.source,
        _ => return,
    };
    for (index, argument) in access.type_arguments.iter().enumerate() {
        let source = match written.get(index) {
            None => callee_source,
            Some(TypeProjectionRef::Placeholder(s)) => *s,
            Some(_) => continue,
        };
        let Some(TypeKind::Class { class, .. }) = argument.type_or_none().map(|t| t.lower_bound_if_flexible().kind()) else { continue };
        if source.node.is_none() {
            continue;
        }
        if let Some(kotlin) = java_to_kotlin_class_map().map_java_to_kotlin(class.as_fq_name()) {
            reporter.report(source, "PLATFORM_CLASS_MAPPED_TO_KOTLIN", vec![renderers::class_id(kotlin)]);
        }
    }
}
