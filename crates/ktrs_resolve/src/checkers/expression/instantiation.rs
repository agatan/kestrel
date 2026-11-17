//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/{FirAbstractClassInstantiationChecker,FirConstructorCallChecker,
//! FirSealedClassConstructorCallChecker,FirProtectedConstructorNotInSuperCallChecker,
//! FirAbstractSuperCallChecker,FirSuperCallWithDefaultsChecker}.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! Not ported: the Kotlin/Native `initInstance` exception of the abstract class check, code
//! fragments, `AllowCallingJavaOpenSealedClassConstructor` (constructors of Java sealed classes
//! are not checked), expect/actual matching of super calls with defaults.

use ktrs_sema::hir::{ClassKind, ExprKind, Modality, Reference, ResolvedSymbol, Source, Visibility};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassSymbol, Origin, SyntheticKind};
use ktrs_sema::types::{Projection, TypeId};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter, Sym};
use crate::checkers::helpers::class_symbol;
use crate::checkers::symbol_renderer;
use crate::member_scopes::{any_overridden_of, prewarm, unwrap_fake_overrides, OverriddenKind};

fn callee_of(kind: &ExprKind) -> Option<&Reference> {
    match kind {
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } | ExprKind::ComponentCall { callee, .. } => Some(callee),
        _ => None,
    }
}

fn callee_source(callee: &Reference) -> Source {
    match callee {
        Reference::ResolvedNamed { source, .. } => *source,
        Reference::ResolvedError(r) => r.source,
        _ => Source::NONE,
    }
}

/// `calleeReference.toResolvedConstructorSymbol(discardErrorReference)`.
fn resolved_constructor(callee: &Reference, discard_error_reference: bool) -> Option<CallableSymbol> {
    let symbol = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => *c,
        Reference::ResolvedError(r) if !discard_error_reference => r.symbol.callable()?,
        _ => return None,
    };
    (symbol.kind() == CallableKind::Constructor).then_some(symbol)
}

/// `constructorSymbol.resolvedReturnTypeRef.coneType.toRegularClassSymbol()` (type aliases
/// expanded).
fn constructed_class(ctx: &CheckerContext<'_>, constructor: CallableSymbol) -> Option<ClassSymbol> {
    class_symbol(ctx, *constructor.data().return_type.get()?)
}

/// `explicitReceiver is FirSuperReceiverExpression`.
fn explicit_receiver_is_super(e: &ExprNode<'_>) -> bool {
    let receiver = match &e.expr.kind {
        ExprKind::QualifiedAccess { explicit_receiver, .. } | ExprKind::Call { explicit_receiver, .. } | ExprKind::CallableReference { explicit_receiver, .. } => *explicit_receiver,
        _ => None,
    };
    receiver.is_some_and(|r| matches!(&e.at(r).expr.kind, ExprKind::QualifiedAccess { callee: Reference::Super { .. }, .. }))
}

/// `FirAbstractClassInstantiationChecker` and `FirSealedClassConstructorCallChecker`.
pub fn class_instantiation_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(callee) = callee_of(&e.expr.kind) else { return };
    let Some(constructor) = resolved_constructor(callee, false) else { return };
    let Some(class) = constructed_class(ctx, constructor) else { return };
    let modality = ctx.r.class_status(class).modality;
    if modality == Modality::Abstract && ctx.r.class_kind(class) == Some(ClassKind::Class) {
        let source = if matches!(e.expr.kind, ExprKind::CallableReference { .. }) { callee_source(callee) } else { e.expr.source };
        reporter.report(source, "CREATING_AN_INSTANCE_OF_ABSTRACT_CLASS", vec![]);
    }
    // `toResolvedConstructorSymbol(discardErrorReference = true)`; Java sealed classes that are
    // not abstract may be instantiated (`isJavaNonAbstractSealed`): Java classes are not checked.
    let is_java = matches!(class.data().origin, Origin::Java { .. } | Origin::JavaSource { .. });
    if modality == Modality::Sealed && !is_java && resolved_constructor(callee, true).is_some() {
        reporter.report(e.expr.source, "SEALED_CLASS_CONSTRUCTOR_CALL", vec![]);
    }
}

/// `FirConstructorCallChecker` and `FirProtectedConstructorNotInSuperCallChecker`.
pub fn constructor_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { callee, .. } = &e.expr.kind else { return };
    let Some(constructor) = resolved_constructor(callee, false) else { return };
    let Some(return_type) = constructor.data().return_type.get().copied() else { return };
    let is_type_alias_constructor = matches!(constructor.data().origin, Origin::Synthetic { kind: SyntheticKind::TypeAliasConstructor, .. });
    // `coneType.contains { it is ConeCapturedType }`: upstream takes the constructor from the
    // scope of the expanded type, which captures its projections; the copies here keep them.
    let captures = |t: TypeId| ktrs_sema::typesystem::type_utils::has_capture(t) || t.type_arguments().iter().any(|a| !matches!(a, Projection::Invariant(_)));
    if is_type_alias_constructor && captures(return_type) {
        reporter.report_deprecation(e.expr.source, "CONSTRUCTOR_OR_SUPERTYPE_ON_TYPEALIAS_WITH_TYPE_PROJECTION", vec![], ctx.language());
    }
    let class = class_symbol(ctx, return_type);
    if class.is_some_and(|c| ctx.r.class_kind(c) == Some(ClassKind::EnumClass)) {
        reporter.report(e.expr.source, "ENUM_CLASS_CONSTRUCTOR_CALL", vec![]);
    }
    // FirProtectedConstructorNotInSuperCallChecker: not for already invisible references.
    if !matches!(callee, Reference::ResolvedNamed { .. }) {
        return;
    }
    let visibility = crate::visibility::callable_visibility(ctx.r, constructor);
    if !matches!(visibility, Visibility::Protected | Visibility::ProtectedAndPackage) {
        return;
    }
    // `shouldAllowSuchCallNonetheless`: a Java constructor of the same package.
    let original = unwrap_fake_overrides(constructor);
    let is_java = matches!(original.data().origin, Origin::Java { .. } | Origin::JavaSource { .. });
    if is_java && original.data().id.package == ctx.file.package {
        return;
    }
    let Some(constructed) = class else { return };
    if ctx.containing_declarations.iter().any(|d| d.symbol == Some(Sym::Class(constructed))) {
        return;
    }
    reporter.report(callee_source(callee), "PROTECTED_CONSTRUCTOR_NOT_IN_SUPER_CALL", vec![symbol_renderer::symbol(ctx.r, ctx.session, Sym::Callable(constructor))]);
}

/// `FirAbstractSuperCallChecker`.
pub fn abstract_super_call_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    if !explicit_receiver_is_super(e) {
        return;
    }
    let Some(callee) = callee_of(&e.expr.kind) else { return };
    let Some(symbol) = crate::checkers::helpers::resolved_callable(e) else { return };
    let is_abstract = |s: CallableSymbol| symbol_renderer::callable_status(ctx.r, s).modality == Modality::Abstract;
    let abstract_call = is_abstract(symbol) || {
        // An intersection override: the member of the base class (not of an interface).
        let from_base_class = symbol.data().intersections.iter().copied().find(|i| {
            let class = i.data().dispatch_class.and_then(|c| ctx.r.class_like(ctx.session, c));
            class.and_then(|c| ctx.r.class_kind(c)) != Some(ClassKind::Interface)
        });
        from_base_class.is_some_and(is_abstract)
    };
    if abstract_call {
        reporter.report(callee_source(callee), "ABSTRACT_SUPER_CALL", vec![]);
    }
}

/// `FirSuperCallWithDefaultsChecker`.
pub fn super_call_with_defaults_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Call { callee, resolved, .. } = &e.expr.kind else { return };
    if !explicit_receiver_is_super(e) {
        return;
    }
    let Some(function) = crate::checkers::helpers::resolved_callable(e).filter(|c| c.kind() == CallableKind::Function) else { return };
    let function = unwrap_fake_overrides(function);
    let Some(containing_class) = function.data().dispatch_class.and_then(|c| ctx.r.class_like(ctx.session, c)) else { return };
    let Some(arguments) = resolved.as_ref().and_then(|r| r.argument_mapping.as_ref()) else { return };
    let Some(signature) = function.data().signature.get() else { return };
    if arguments.len() >= signature.value_parameters.len() {
        return;
    }
    let has_default_values = |f: CallableSymbol| {
        !symbol_renderer::callable_status(ctx.r, f).has(sf::OVERRIDE) && f.data().signature.get().is_some_and(|s| s.value_parameters.iter().any(|p| p.has_default))
    };
    let is_call_with_default_values = has_default_values(function) || {
        let Some(phase) = ctx.bodies.phase() else { return };
        let scope = phase.scope_session(ctx.session).unsubstituted_scope(containing_class);
        prewarm(scope, OverriddenKind::Function, function.name());
        any_overridden_of(scope, OverriddenKind::Function, function, has_default_values)
    };
    if is_call_with_default_values {
        reporter.report(callee_source(callee), "SUPER_CALL_WITH_DEFAULT_PARAMETERS", vec![function.name().as_str().to_string()]);
    }
}
