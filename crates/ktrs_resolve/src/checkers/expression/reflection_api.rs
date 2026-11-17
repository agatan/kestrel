//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/expression/
//! AbstractFirReflectionApiCallChecker.kt and compiler/fir/checkers/checkers.jvm/.../expression/
//! FirJvmReflectionApiCallChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//!
//! Rust. `AnalysisFlags.allowFullyQualifiedNameInKClass` is on (JVM).
//!
//! Business concept: without kotlin-reflect on the classpath only a small part of the
//! `kotlin.reflect` API works at run time.

use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol};
use ktrs_sema::name::ClassId;
use ktrs_sema::types::{TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};

/// `FirJvmReflectionApiCallChecker` (`AbstractFirReflectionApiCallChecker.check`).
pub fn reflection_api_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (callee, resolved) = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, resolved, .. } | ExprKind::Call { callee, resolved, .. } | ExprKind::CallableReference { callee, resolved, .. } => (callee, resolved),
        _ => return,
    };
    let (name, source) = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), source, .. } => (c.name(), *source),
        Reference::ResolvedError(r) => match r.symbol {
            ResolvedSymbol::Callable(c) => (c.name(), r.source),
            _ => return,
        },
        _ => return,
    };
    let Some(receiver) = resolved.as_ref().and_then(|r| r.dispatch_receiver) else { return };
    let Some(receiver_type) = e.at(receiver).ty() else { return };
    // `isWholeReflectionApiAvailable` (checked after the cheap filters above).
    if whole_reflection_api_available(ctx) {
        return;
    }
    // Not on kotlin-reflect sources.
    if is_in_reflect_package(&ctx.file.package.as_string()) {
        return;
    }
    let source = if source.node.is_none() { e.expr.source } else { source };
    for_each_class_id(receiver_type, &|t| crate::checkers::helpers::fully_expanded(ctx, t), &mut |class| {
        if class.package().as_string() == "kotlin.reflect" && !is_allowed_reflection_api(name.as_str(), class) {
            reporter.report(source, "NO_REFLECTION_IN_CLASS_PATH", vec![]);
        }
    });
}

fn is_in_reflect_package(package: &str) -> bool {
    package == "kotlin.reflect" || package.starts_with("kotlin.reflect.")
}

/// `context.session.symbolProvider.getClassLikeSymbolByClassId(JvmAbi.REFLECTION_FACTORY_IMPL)`.
fn whole_reflection_api_available(ctx: &CheckerContext<'_>) -> bool {
    ctx.r.class_like(ctx.session, ClassId::from_string("kotlin/reflect/jvm/internal/ReflectionFactoryImpl")).is_some()
}

/// `ConeKotlinType.forEachClassId`.
fn for_each_class_id(t: TypeId, expand: &dyn Fn(TypeId) -> TypeId, f: &mut dyn FnMut(ClassId)) {
    match t.kind() {
        TypeKind::Flexible { lower, .. } => for_each_class_id(*lower, expand, f),
        TypeKind::Intersection { types, .. } => types.iter().for_each(|x| for_each_class_id(*x, expand, f)),
        TypeKind::DefinitelyNotNull { original } => for_each_class_id(*original, expand, f),
        TypeKind::Captured { constructor, .. } => {
            for t in constructor.data().supertypes.get().into_iter().flatten() {
                for_each_class_id(*t, expand, f);
            }
        }
        TypeKind::TypeVariable { .. } | TypeKind::Stub { .. } | TypeKind::IntegerLiteral { .. } => {}
        TypeKind::TypeParameter { param, .. } => {
            for b in param.data().bounds.get().into_iter().flatten() {
                for_each_class_id(*b, expand, f);
            }
        }
        // `fullyExpandedType().classId`.
        _ => {
            if let Some(c) = expand(t).class_id() {
                f(c)
            }
        }
    }
}

/// `isAllowedReflectionApi` / `isAllowedKClassMember`.
fn is_allowed_reflection_api(name: &str, class: ClassId) -> bool {
    let class_name = class.relative().as_string();
    matches!(name, "equals" | "hashCode" | "toString" | "invoke" | "name")
        || class_name == "KClass" && matches!(name, "simpleName" | "isInstance" | "qualifiedName")
        || matches!(name, "get" | "set") && matches!(class_name.as_str(), "KProperty0" | "KProperty1" | "KProperty2" | "KMutableProperty0" | "KMutableProperty1" | "KMutableProperty2")
        || matches!(class_name.as_str(), "KType" | "KTypeParameter" | "KTypeProjection" | "KTypeProjection.Companion" | "KVariance")
}
