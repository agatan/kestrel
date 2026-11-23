//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! declaration/FirJvmExposeBoxedChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; FIR moves `@get:`/`@set:` annotations to the accessors, here they are read on accessor
//! declarations (an accessor without a declaration is not checked).

use ktrs_sema::hir::{AnnotationUseSiteTarget as U, ClassKind, DeclKind, ExprKind, LiteralValue, Modality};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassSymbol, ConstValue};
use ktrs_sema::types::TypeId;

use crate::checkers::context::{CheckerContext, DeclNode, ExprNode, Reporter, Sym};
use crate::checkers::evaluator::{evaluate_expression, Evaluation, Value};
use crate::checkers::declaration::jvm_annotations::find_annotation;
use crate::checkers::declaration::jvm_declarations::{is_valid_identifier, name_argument_expr};
use crate::checkers::effective_visibility::{EffectiveVisibility as EV, Visibilities};
use crate::checkers::helpers::fully_expanded;

const JVM_EXPOSE_BOXED: &str = "kotlin/jvm/JvmExposeBoxed";

/// `FirJvmExposeBoxedChecker`.
pub fn jvm_expose_boxed_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    // The raw builder moves `@get:`/`@set:` annotations to accessor declarations.
    let own_targets: &[Option<U>] = match &d.decl.kind {
        DeclKind::PropertyAccessor(a) if a.is_getter => &[None, Some(U::PropertyGetter)],
        DeclKind::PropertyAccessor(_) => &[None, Some(U::PropertySetter)],
        _ => &[None],
    };
    let Some(annotation) = find_annotation(ctx, d.arena, &d.decl.annotations, JVM_EXPOSE_BOXED, own_targets) else { return };
    let annotation_source = d.arena.expr(annotation).source;
    let name = name_argument_expr(ctx, d.arena, annotation);
    let value = name.and_then(|e| string_literal(ctx, e));
    let name = name.map(|e| e.expr);
    let is_function = matches!(d.decl.kind, DeclKind::Function(_) | DeclKind::Constructor(_) | DeclKind::PropertyAccessor(_) | DeclKind::AnonymousFunction(_));

    if let Some(name) = name {
        // `cannotRename`: classes and constructors.
        if matches!(d.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_) | DeclKind::Constructor(_)) {
            reporter.report(name.source, "INAPPLICABLE_JVM_EXPOSE_BOXED_WITH_NAME", vec![]);
        }
        if value.as_deref().is_some_and(|v| !is_valid_identifier(v)) {
            reporter.report(name.source, "ILLEGAL_JVM_NAME", vec![]);
        }
        if is_function && value.is_some() && d.callable().map(|c| c.data().id.name.as_str().to_owned()) == value {
            reporter.report(name.source, "JVM_EXPOSE_BOXED_CANNOT_BE_THE_SAME", vec![]);
        }
    }

    let visibilities = Visibilities::new(ctx);
    let private_api = |v: Option<EV>| matches!(v, Some(EV::PrivateInClass | EV::PrivateInFile));

    if let Some(class) = d.class() {
        if ctx.r.class_kind(class) == Some(ClassKind::Interface) {
            reporter.report(annotation_source, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_OPEN_ABSTRACT", vec![]);
        }
        if private_api(visibilities.of_class(class)) {
            reporter.report(annotation_source, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_PRIVATE", vec![]);
        }
    }

    let Some(callable) = d.callable() else { return };
    // `propertyIfAccessor`.
    let property = match (&d.decl.kind, ctx.containing_declarations.last().and_then(|c| c.symbol)) {
        (DeclKind::PropertyAccessor(_), Some(Sym::Callable(p))) => p,
        _ => callable,
    };
    let containing_class = containing_class(ctx, callable).or_else(|| containing_class(ctx, property));
    let overloadable = can_be_overloaded_by_exposed(ctx, callable, containing_class);
    let returns_inline = callable.data().return_type.get().is_some_and(|t| is_inline(ctx, *t));
    if !(overloadable || returns_inline) {
        reporter.report(annotation_source, "USELESS_JVM_EXPOSE_BOXED", vec![]);
    } else if name.is_none() && is_function {
        // `isMangledOrWithResult`.
        let mangled = overloadable || containing_class.is_some() && returns_inline;
        if !mangled {
            reporter.report(annotation_source, "JVM_EXPOSE_BOXED_REQUIRES_NAME", vec![]);
        }
    }

    if find_annotation(ctx, d.arena, &d.decl.annotations, "kotlin/jvm/JvmSynthetic", own_targets).is_some() {
        reporter.report(annotation_source, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_SYNTHETIC", vec![]);
    }

    let status = callable.data().status.get().or_else(|| property.data().status.get());
    let is_final = status.is_some_and(|s| s.modality == Modality::Final);
    if !is_final && containing_class.is_some_and(|k| ctx.r.class_status(k).modality != Modality::Final) {
        reporter.report(annotation_source, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_OPEN_ABSTRACT", vec![]);
    }

    if !overloadable && value.is_some() && value == jvm_name_value(ctx, d, own_targets) {
        reporter.report(name.map_or(annotation_source, |n| n.source), "JVM_EXPOSE_BOXED_CANNOT_BE_THE_SAME_AS_JVM_NAME", vec![]);
    }

    if property.data().type_parameters.iter().any(|t| t.data().is_reified) {
        reporter.report(annotation_source, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_REIFIED", vec![]);
    }

    if is_function && status.is_some_and(|s| s.has(sf::SUSPEND)) {
        reporter.report(annotation_source, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_SUSPEND", vec![]);
    }

    // `isLocalDeclaredInBlock`.
    let local = match &d.decl.kind {
        DeclKind::Function(f) => f.is_local,
        DeclKind::Property(p) => p.is_local,
        DeclKind::Constructor(c) => c.is_local,
        _ => false,
    };
    if local {
        reporter.report(annotation_source, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_LOCALS", vec![]);
    }

    if private_api(visibilities.of_callable(callable).or_else(|| visibilities.of_callable(property))) {
        reporter.report(annotation_source, "JVM_EXPOSE_BOXED_CANNOT_EXPOSE_PRIVATE", vec![]);
    }
}

/// `containingClassLookupTag()?.toRegularClassSymbol()`.
fn containing_class(ctx: &CheckerContext<'_>, c: CallableSymbol) -> Option<ClassSymbol> {
    let id = match c.kind() {
        CallableKind::Constructor => c.data().id.class?,
        _ => c.data().dispatch_class?,
    };
    ctx.r.class_like(ctx.session, id)
}

/// `FirTypeRef.isInline`: the type's class is an inline (value) class.
fn is_inline(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    let t = fully_expanded(ctx, t);
    t.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)).is_some_and(|k| is_inline_class(ctx, k))
}

fn is_inline_class(ctx: &CheckerContext<'_>, k: ClassSymbol) -> bool {
    let status = ctx.r.class_status(k);
    status.has(sf::VALUE_CLASS) || status.has(sf::INLINE)
}

/// `canBeOverloadedByExposed`: an inline class among the receivers or parameters, or as the
/// dispatch receiver (the `-impl` suffix), so both versions can have the same name.
fn can_be_overloaded_by_exposed(ctx: &CheckerContext<'_>, c: CallableSymbol, containing_class: Option<ClassSymbol>) -> bool {
    if let Some(signature) = c.data().signature.get() {
        if signature.receiver.is_some_and(|t| is_inline(ctx, t)) || signature.context_parameters.iter().any(|p| is_inline(ctx, p.ty)) {
            return true;
        }
        if c.kind() != CallableKind::Property && signature.value_parameters.iter().any(|p| is_inline(ctx, p.ty)) {
            return true;
        }
    }
    c.kind() != CallableKind::Constructor && containing_class.is_some_and(|k| is_inline_class(ctx, k))
}

/// `findJvmNameValue()`: the literal `name` of the declaration's own `@JvmName`.
fn jvm_name_value(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, own_targets: &[Option<U>]) -> Option<String> {
    let annotation = find_annotation(ctx, d.arena, &d.decl.annotations, "kotlin/jvm/JvmName", own_targets)?;
    string_literal(ctx, name_argument_expr(ctx, d.arena, annotation)?)
}

/// `(it as? FirLiteralExpression)?.value as? String` of an annotation argument, which FIR has
/// already evaluated (`"foo" + "bar"` is the literal `"foobar"`).
fn string_literal(ctx: &CheckerContext<'_>, e: ExprNode<'_>) -> Option<String> {
    if let ExprKind::Literal { value: LiteralValue::String(s), .. } = &e.expr.kind {
        return Some(s.to_string());
    }
    match evaluate_expression(ctx, e)? {
        Evaluation::Evaluated(Value::Literal(Some(ConstValue::String(s)))) => Some(s.to_string()),
        _ => None,
    }
}
