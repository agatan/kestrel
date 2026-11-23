//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {FirMissingDependencySupertypeUtils, expression/FirMissingDependencySupertypeInQualifiedAccessExpressionsChecker,
//! declaration/FirMissingDependencySupertypeInDeclarationsChecker}.kt, the data class part of
//! declaration/FirMissingDependencyClassForParameterChecker.kt and of
//! compiler/fir/providers/src/org/jetbrains/kotlin/fir/types/FirMissingDependencyStorage.kt from
//! the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; type parameter bounds are
//! checked on each type parameter (same source).
//!
//! A class whose supertypes (transitively) name a class the use-site session cannot see (a
//! dependency of a dependency that is not on the classpath): MISSING_DEPENDENCY_SUPERCLASS.

use ktrs_sema::hir::{DeclKind, ExprKind, Reference, ResolvedSymbol, Source};
use ktrs_sema::symbols::{CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol};
use ktrs_sema::types::{TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, DeclNode, ExprNode, Reporter, Sym};
use crate::checkers::features::{supports, AllowEagerSupertypeAccessibilityChecks};

/// `FirMissingDependencyStorage.getMissingSuperTypes`: the supertypes, transitively, whose
/// classes the use-site session cannot find (error types excluded).
fn missing_super_types(ctx: &CheckerContext<'_>, class: ClassSymbol) -> Vec<TypeId> {
    let mut seen: Vec<TypeId> = Vec::new();
    let mut missing = Vec::new();
    let mut stack = vec![class];
    let mut visited = vec![class];
    while let Some(k) = stack.pop() {
        if k.data().like == ClassLikeKind::TypeAlias {
            continue;
        }
        for &t in ctx.r.supertypes(k) {
            let lower = match t.kind() {
                TypeKind::Flexible { lower, .. } => *lower,
                _ => t,
            };
            let TypeKind::Class { class, .. } = lower.kind() else { continue };
            if *class == ktrs_sema::standard::standard_class_ids().any || seen.contains(&t) {
                continue;
            }
            seen.push(t);
            match ctx.r.class_like(ctx.session, *class) {
                None => missing.push(lower),
                Some(s) if !visited.contains(&s) => {
                    visited.push(s);
                    stack.push(s);
                }
                Some(_) => {}
            }
        }
    }
    missing
}

/// `checkMissingDependencySuperTypes(declaration, source, isEagerCheck)`.
fn check_class(ctx: &CheckerContext<'_>, class: Option<ClassSymbol>, source: Source, is_eager_check: bool, reporter: &mut Reporter<'_>) -> bool {
    let Some(class) = class.filter(|k| k.data().like != ClassLikeKind::TypeAlias) else { return false };
    let missing = missing_super_types(ctx, class);
    let factory = if is_eager_check && !supports(ctx.language(), AllowEagerSupertypeAccessibilityChecks) {
        "MISSING_DEPENDENCY_SUPERCLASS_WARNING"
    } else {
        "MISSING_DEPENDENCY_SUPERCLASS"
    };
    for t in &missing {
        let Some(id) = t.class_id() else { continue };
        reporter.report(source, factory, vec![id.as_fq_name().as_string(), class.class_id().as_fq_name().as_string()]);
    }
    !missing.is_empty()
}

/// `ConeKotlinType.toSymbol()` as a class.
fn class_of_type(ctx: &CheckerContext<'_>, t: TypeId) -> Option<ClassSymbol> {
    let t = match t.kind() {
        TypeKind::Flexible { lower, .. } => *lower,
        TypeKind::DefinitelyNotNull { original } => *original,
        _ => t,
    };
    t.class_id().and_then(|id| ctx.r.class_like(ctx.session, id))
}

/// `FirMissingDependencySupertypeInQualifiedAccessExpressionsChecker`.
pub fn missing_dependency_supertype_in_qualified_access_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let (callee, explicit_receiver, resolved) = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, explicit_receiver, resolved, .. }
        | ExprKind::Call { callee, explicit_receiver, resolved, .. }
        | ExprKind::CallableReference { callee, explicit_receiver, resolved, .. } => (callee, *explicit_receiver, resolved.as_deref()),
        _ => return,
    };
    let source = e.expr.source;
    let symbol: Option<CallableSymbol> = match callee {
        Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } => Some(*c),
        _ => None,
    };
    let Some(symbol) = symbol else {
        // An unresolved callee: the explicit receiver's type, fully expanded; for a qualifier
        // `resolvedLhsTypeForCallableReferenceOrNull` first (not recorded here: the class the
        // qualifier names, which is that type's class).
        let receiver = explicit_receiver.map(|r| e.at(r));
        let lhs_class = receiver.and_then(|r| match &r.expr.kind {
            ExprKind::ResolvedQualifier(q) => q
                .resolved_lhs_type_for_callable_reference
                .and_then(|t| class_of_type(ctx, t))
                .or_else(|| q.symbol.filter(|k| matches!(e.expr.kind, ExprKind::CallableReference { .. }) && k.data().like != ClassLikeKind::TypeAlias)),
            _ => None,
        });
        let receiver_class = lhs_class.or_else(|| receiver.and_then(|r| r.ty()).map(|t| crate::checkers::helpers::fully_expanded(ctx, t)).and_then(|t| class_of_type(ctx, t)));
        check_class(ctx, receiver_class, source, false, reporter);
        return;
    };
    let mut checked: Vec<ClassSymbol> = Vec::new();
    let dispatch_receiver_class = resolved.and_then(|r| r.dispatch_receiver).and_then(|r| e.at(r).ty()).and_then(|t| class_of_type(ctx, t));
    let missing = check_class(ctx, dispatch_receiver_class, source, false, reporter);
    checked.extend(dispatch_receiver_class);
    let lazy_supertypes_unresolved_by_default = matches!(symbol.kind(), CallableKind::Constructor);
    let is_eager_check = lazy_supertypes_unresolved_by_default || missing;
    // `getOwnerLookupTag()`: the class of a member or constructor.
    let owner = match symbol.kind() {
        CallableKind::Constructor => symbol.data().id.class,
        _ => symbol.data().dispatch_class,
    }
    .and_then(|id| ctx.r.class_like(ctx.session, id));
    if let Some(owner) = owner.filter(|o| !checked.contains(o)) {
        checked.push(owner);
        check_class(ctx, Some(owner), source, is_eager_check, reporter);
    }
    let receiver = symbol.data().signature.get().and_then(|s| s.receiver).and_then(|t| class_of_type(ctx, t));
    if let Some(receiver) = receiver.filter(|r| !checked.contains(r)) {
        check_class(ctx, Some(receiver), source, is_eager_check, reporter);
    }
}

/// `FirMissingDependencySupertypeInDeclarationsChecker` (classes), and the data class part of
/// `FirMissingDependencyClassForParameterChecker`.
pub fn missing_dependency_supertype_in_declarations_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    match &d.decl.kind {
        DeclKind::Class(_) | DeclKind::AnonymousObject(_) => {
            check_class(ctx, d.class(), d.decl.source, false, reporter);
        }
        DeclKind::TypeParameter(_) => {
            let Some(Sym::TypeParameter(p)) = d.symbol else { return };
            for bound in collect_upper_bounds(p) {
                check_class(ctx, class_of_type(ctx, bound), d.decl.source, false, reporter);
            }
        }
        DeclKind::ValueParameter(vp) if vp.val_or_var.is_some() => {
            let data_class = ctx.containing_declarations.iter().rev().nth(1).is_some_and(|c| c.decl.modifiers.has(ktrs_sema::hir::Modifiers::DATA) && matches!(c.decl.kind, DeclKind::Class(_)));
            let is_primary_constructor = ctx.containing_declarations.last().is_some_and(|c| matches!(&c.decl.kind, DeclKind::Constructor(k) if k.is_primary));
            if !(data_class && is_primary_constructor) {
                return;
            }
            let Some(Sym::Callable(p)) = d.symbol else { return };
            let Some(&t) = p.data().return_type.get() else { return };
            check_class(ctx, class_of_type(ctx, t), d.decl.source, false, reporter);
        }
        _ => {}
    }
}

/// `collectUpperBounds`: the bounds of a type parameter, through type parameter bounds.
fn collect_upper_bounds(p: ktrs_sema::types::TypeParamId) -> Vec<TypeId> {
    let mut out = Vec::new();
    let mut stack = vec![p];
    let mut visited = vec![p];
    while let Some(p) = stack.pop() {
        for &b in p.data().bounds.get().map_or(&[][..], |b| &b[..]) {
            match b.kind() {
                TypeKind::TypeParameter { param, .. } => {
                    if !visited.contains(param) {
                        visited.push(*param);
                        stack.push(*param);
                    }
                }
                _ => out.push(b),
            }
        }
    }
    out
}
