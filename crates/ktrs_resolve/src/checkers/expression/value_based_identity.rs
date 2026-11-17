//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! expression/{FirJvmIdentityEqualsOnJavaValueBasedClass,FirJvmIdentitySensitiveCallWithValueTypeObjectChecker,
//! firJavaValueBasedClassUtils}.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust. The warnings are on: `DisableWarningsForValueBasedJavaClasses` and
//! `DisableWarningsForIdentitySensitiveOperationsOnValueClassesAndPrimitives` are never enabled
//! by default.
//!
//! Business concept: instances of value-based classes (`java.time.LocalDate`, `Optional`, value
//! classes, primitives) have no stable identity: `===`, identity hash codes, weak references and
//! locks on them misbehave.

use ktrs_sema::hir::{EqualityOperator, ExprKind, TypeProjectionRef};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::status_flags as sf;
use ktrs_sema::types::{TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};
use crate::checkers::helpers::resolved_callable;
use crate::checkers::renderers::TypeRenderer;

fn render(t: TypeId) -> String {
    TypeRenderer::new(&[t]).render(t)
}

/// `isJavaValueBasedClass`: the class is annotated with `@jdk.internal.ValueBased`.
fn is_java_value_based_class(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    let Some(class) = t.lower_bound_if_flexible().class_id().and_then(|c| ctx.r.class_like(ctx.session, c)) else { return false };
    class.data().annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id.as_string() == "jdk/internal/ValueBased"))
}

fn is_primitive_or_nullable_primitive(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { class, .. } if standard_class_ids().is_primitive_type(*class))
}

/// `isFlexiblePrimitive`.
fn is_flexible_primitive(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Flexible { lower, upper } if is_primitive_or_nullable_primitive(*lower) && is_primitive_or_nullable_primitive(*upper))
}

/// `isValueClass(session)`.
fn is_value_class(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    t.class_id().and_then(|c| ctx.r.class_like(ctx.session, c)).is_some_and(|c| ctx.r.class_status(c).has(sf::VALUE_CLASS))
}

/// `isValueTypeAndWarningsEnabled`.
fn is_value_type(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    is_primitive_or_nullable_primitive(t) || is_value_class(ctx, t) || is_flexible_primitive(t) || is_java_value_based_class(ctx, t)
}

/// `FirJvmIdentityEqualsOnJavaValueBasedClass`.
pub fn identity_equals_on_java_value_based_class_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Equality { op: EqualityOperator::Identity | EqualityOperator::NotIdentity, left, right } = &e.expr.kind else { return };
    let arguments = [e.at(*left), e.at(*right)];
    let nullable_nothing = |t: TypeId| matches!(t.kind(), TypeKind::Class { class, nullable: true, .. } if *class == standard_class_ids().nothing);
    if arguments.iter().any(|a| a.ty().is_some_and(nullable_nothing)) {
        return;
    }
    for a in arguments {
        let Some(t) = a.ty() else { continue };
        if is_java_value_based_class(ctx, t) {
            reporter.report(a.expr.source, "IDENTITY_SENSITIVE_OPERATIONS_WITH_VALUE_TYPE", vec![render(t)]);
        }
    }
}

/// `FirJvmIdentitySensitiveCallWithValueTypeObjectChecker`.
pub fn identity_sensitive_call_with_value_type_object_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { type_arguments, resolved: Some(resolved), .. } = &e.expr.kind else { return };
    let Some(function) = resolved_callable(e) else { return };
    let id = function.data().id;
    let class = id.class.map(|c| c.as_string());
    let package = id.package.as_string();
    let name = id.name.as_str();
    let Some(mapping) = &resolved.argument_mapping else { return };
    if class.is_none() && package == "kotlin" && name == "synchronized" {
        // `checkSynchronizedCall`.
        let Some(signature) = function.data().signature.get() else { return };
        for m in mapping {
            if signature.value_parameters.get(m.parameter as usize).is_none_or(|p| p.name.as_str() != "lock") {
                continue;
            }
            let argument = e.at(m.expr);
            let Some(t) = argument.ty() else { continue };
            if ktrs_sema::typesystem::type_utils::is_primitive(t) || is_value_class(ctx, t) {
                reporter.report_deprecation(argument.expr.source, "SYNCHRONIZED_BLOCK_ON_VALUE_CLASS_OR_PRIMITIVE", vec![render(t)], ctx.language());
            }
            if is_java_value_based_class(ctx, t) {
                reporter.report(argument.expr.source, "SYNCHRONIZED_BLOCK_ON_JAVA_VALUE_BASED_CLASS", vec![render(t)]);
            }
            if is_flexible_primitive(t) {
                reporter.report(argument.expr.source, "IDENTITY_SENSITIVE_OPERATIONS_WITH_VALUE_TYPE", vec![render(t)]);
            }
        }
        return;
    }
    let first_arg = matches!(
        (package.as_str(), class.as_deref(), name),
        ("java.lang", Some("java/lang/System"), "identityHashCode")
            | ("java.lang.ref", Some("java/lang/ref/Cleaner"), "register")
            | ("java.lang.ref", Some("java/lang/ref/PhantomReference"), "<init>" | "PhantomReference")
            | ("java.lang.ref", Some("java/lang/ref/SoftReference"), "<init>" | "SoftReference")
            | ("java.lang.ref", Some("java/lang/ref/WeakReference"), "<init>" | "WeakReference")
    );
    if first_arg {
        let Some(first) = mapping.first() else { return };
        let argument = e.at(first.expr);
        if let Some(t) = argument.ty().filter(|t| is_value_type(ctx, *t)) {
            reporter.report(argument.expr.source, "IDENTITY_SENSITIVE_OPERATIONS_WITH_VALUE_TYPE", vec![render(t)]);
        }
        return;
    }
    let first_type_arg = matches!((package.as_str(), class.as_deref(), name), ("java.util", Some("java/util/IdentityHashMap"), "<init>" | "IdentityHashMap") | ("java.util", Some("java/util/WeakHashMap"), "<init>" | "WeakHashMap"));
    if first_type_arg {
        // An explicit type argument; an inferred one (or `_`) is reported on the callee or the
        // placeholder (FIR completes `typeArguments` with fake sources).
        let inferred = || match resolved.type_arguments.first() {
            Some(ktrs_sema::types::Projection::Invariant(t) | ktrs_sema::types::Projection::Out(t) | ktrs_sema::types::Projection::In(t)) => Some(*t),
            _ => None,
        };
        let (t, source, explicit) = match type_arguments.first() {
            Some(TypeProjectionRef::Invariant(r, source) | TypeProjectionRef::In(r, source) | TypeProjectionRef::Out(r, source)) => match e.arena.type_ref(*r).ty {
                Some(t) => (t, *source, true),
                None => return,
            },
            Some(TypeProjectionRef::Placeholder(source)) => match inferred() {
                Some(t) => (t, *source, false),
                None => return,
            },
            Some(TypeProjectionRef::Star(_)) => return,
            None => match (inferred(), callee_source(e)) {
                (Some(t), Some(source)) => (t, source, false),
                _ => return,
            },
        };
        // `upperBoundIfFlexible()`: type arguments of these Java constructors are flexible in FIR
        // (`Int..Int?`), here they keep the written type.
        let t = match t.kind() {
            TypeKind::Flexible { upper, .. } => *upper,
            _ if explicit => ctx.with_types(|c| c.with_nullability(t, true)),
            _ => t,
        };
        if is_value_type(ctx, t) {
            reporter.report(source, "IDENTITY_SENSITIVE_OPERATIONS_WITH_VALUE_TYPE", vec![render(t)]);
        }
    }
}

fn callee_source(e: &ExprNode<'_>) -> Option<ktrs_sema::hir::Source> {
    match &e.expr.kind {
        ExprKind::Call { callee: ktrs_sema::hir::Reference::ResolvedNamed { source, .. }, .. } => Some(*source),
        _ => None,
    }
}
