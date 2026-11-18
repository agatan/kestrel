//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirTypeParameterBoundsChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. Not ported: DYNAMIC_UPPER_BOUND (no `dynamic` on the JVM).

use ktrs_sema::hir::{ClassKind, DeclKind, Modifiers, Source};
use ktrs_sema::types::{attr_flags, TypeId, TypeKind};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::helpers::{can_have_subtypes_according_to_k1, fully_expanded, is_subtype_of};
use crate::checkers::renderers::TypeRenderer;

/// `FirTypeParameterBoundsChecker.Regular` / `.ForExpectClass`.
pub fn type_parameter_bounds_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::TypeParameter(tp) = &d.decl.kind else { return };
    let Some(container) = ctx.containing_declarations.last() else { return };
    if matches!(container.decl.kind, DeclKind::Constructor(_)) {
        return;
    }
    let Some(Sym::TypeParameter(param)) = d.symbol else { return };
    let Some(bounds) = param.data().bounds.get() else { return };
    // `resolvedBounds` pair with the declared bound refs (an undeclared bound is the implicit
    // `Any?`, which has no source).
    if bounds.len() != tp.bounds.len() {
        return;
    }
    check_final_upper_bounds(ctx, container, &tp.bounds, bounds, d, reporter);
    let source_of = |i: usize| d.arena.type_ref(tp.bounds[i]).source;
    check_extension_or_context_function_type_bound(ctx, bounds, &source_of, reporter);
    let inline_only = match container.symbol {
        Some(Sym::Callable(c)) => is_inline_only(c),
        _ => false,
    };
    if !inline_only {
        check_only_one_type_parameter_bound(ctx, &tp.bounds, bounds, d, reporter);
    }
    check_bound_uniqueness(ctx, bounds, &source_of, reporter);
    check_conflicting_bounds(ctx, bounds, param, d, reporter);
    check_inconsistent_type_parameter_bounds(ctx, bounds, d, reporter);
    if matches!(container.decl.kind, DeclKind::TypeAlias { .. }) {
        // `checkTypeAliasBound`: the declared bounds.
        for i in 0..tp.bounds.len() {
            if source_of(i).kind == ktrs_sema::hir::SrcKind::Real {
                reporter.report(source_of(i), "BOUND_ON_TYPE_ALIAS_PARAMETER_NOT_ALLOWED", vec![]);
            }
        }
    }
}

/// `isInlineOnly`: `@kotlin.internal.InlineOnly`.
fn is_inline_only(c: ktrs_sema::symbols::CallableSymbol) -> bool {
    let id = ktrs_sema::name::ClassId::from_string("kotlin/internal/InlineOnly");
    c.data().annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id == id))
}

/// `checkExtensionOrContextFunctionTypeBound`.
fn check_extension_or_context_function_type_bound(ctx: &CheckerContext<'_>, bounds: &[TypeId], source_of: &dyn Fn(usize) -> Source, reporter: &mut Reporter<'_>) {
    for (i, b) in bounds.iter().enumerate() {
        let t = fully_expanded(ctx, *b).lower_bound_if_flexible();
        let attrs = t.attrs();
        if attrs.flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0 || attrs.context_function_type_params > 0 {
            reporter.report(source_of(i), "UPPER_BOUND_IS_EXTENSION_OR_CONTEXT_FUNCTION_TYPE", vec![]);
        }
    }
}

/// `checkOnlyOneTypeParameterBound`.
fn check_only_one_type_parameter_bound(ctx: &CheckerContext<'_>, bound_refs: &[ktrs_sema::hir::TypeRefId], bounds: &[TypeId], d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    // `distinctBy { it.coneType }`, keeping the first bound ref of each type.
    let mut distinct: Vec<usize> = Vec::new();
    for (i, b) in bounds.iter().enumerate() {
        if !distinct.iter().any(|j| bounds[*j] == *b) {
            distinct.push(i);
        }
    }
    let (with_param, other): (Vec<usize>, Vec<usize>) = distinct.iter().partition(|i| matches!(bounds[**i].kind(), TypeKind::TypeParameter { .. }));
    if !(with_param.len() > 1 || with_param.len() == 1 && !other.is_empty()) {
        return;
    }
    // Reported on the bound when there are two, and it is in a `where` clause (as K1).
    let in_type_constraint = |i: usize| {
        let node = d.arena.type_ref(bound_refs[i]).source.node;
        !node.is_none() && ctx.tree.parent(ktrs_syntax::NodeId(node.0)).is_some_and(|p| ctx.tree.kind(p) == ktrs_syntax::kind::SyntaxKind::TYPE_CONSTRAINT)
    };
    let source = if distinct.len() == 2 {
        let bound = other.first().copied().unwrap_or(*with_param.last().expect("a type parameter bound"));
        if in_type_constraint(bound) { d.arena.type_ref(bound_refs[bound]).source } else { d.decl.source }
    } else {
        d.decl.source
    };
    reporter.report(source, "BOUNDS_NOT_ALLOWED_IF_BOUNDED_BY_TYPE_PARAMETER", vec![]);
}

/// `checkBoundUniqueness`.
fn check_bound_uniqueness(ctx: &CheckerContext<'_>, bounds: &[TypeId], source_of: &dyn Fn(usize) -> Source, reporter: &mut Reporter<'_>) {
    let non_error: Vec<usize> = (0..bounds.len()).filter(|i| !bounds[*i].is_error()).collect();
    // `distinctBy { fullyExpandedClassId ?: coneType }`.
    let key = |i: usize| -> Result<ktrs_sema::name::ClassId, TypeId> { fully_expanded(ctx, bounds[i]).class_id().ok_or(bounds[i]) };
    let mut unique: Vec<usize> = Vec::new();
    for &i in &non_error {
        if !unique.iter().any(|j| key(*j) == key(i)) {
            unique.push(i);
        }
    }
    let mut seen: Vec<ktrs_sema::symbols::ClassSymbol> = Vec::new();
    for &i in &unique {
        let Some(class) = fully_expanded(ctx, bounds[i]).class_id().and_then(|c| ctx.r.class_like(ctx.session, c)) else { continue };
        if matches!(ctx.r.class_kind(class), Some(ClassKind::Class | ClassKind::EnumClass | ClassKind::Object)) && !seen.contains(&class) {
            seen.push(class);
            if seen.len() > 1 {
                reporter.report(source_of(i), "ONLY_ONE_CLASS_BOUND_ALLOWED", vec![]);
            }
        }
    }
    // `allNonErrorBounds.minus(uniqueBounds)`: list minus removes every occurrence of the unique
    // bound refs, which are distinct objects, so the repeated refs remain.
    for &i in &non_error {
        if !unique.contains(&i) {
            reporter.report(source_of(i), "REPEATED_BOUND", vec![]);
        }
    }
}

/// `checkConflictingBounds`.
fn check_conflicting_bounds(ctx: &CheckerContext<'_>, bounds: &[TypeId], param: ktrs_sema::types::TypeParamId, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if bounds.len() < 2 {
        return;
    }
    let related = |a: TypeId, b: TypeId| is_subtype_of(ctx, a, b) || is_subtype_of(ctx, b, a);
    let conflicting = bounds.iter().any(|t| !can_have_subtypes_according_to_k1(ctx, *t) && bounds.iter().any(|o| t != o && !related(*t, *o)));
    if conflicting {
        reporter.report(d.decl.source, "CONFLICTING_UPPER_BOUNDS", vec![crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, Sym::TypeParameter(param))]);
    }
}

/// `checkFinalUpperBounds`.
fn check_final_upper_bounds(
    ctx: &CheckerContext<'_>,
    container: &crate::checkers::context::Containing<'_>,
    bound_refs: &[ktrs_sema::hir::TypeRefId],
    bounds: &[ktrs_sema::types::TypeId],
    d: &DeclNode<'_>,
    reporter: &mut Reporter<'_>,
) {
    let is_override = match container.symbol {
        Some(Sym::Callable(c)) => c.data().status.get().map(|s| s.has(ktrs_sema::symbols::status_flags::OVERRIDE)).unwrap_or(container.decl.modifiers.has(Modifiers::OVERRIDE)),
        _ => false,
    };
    if is_override && matches!(container.decl.kind, DeclKind::Function(_) | DeclKind::Property(_)) {
        return;
    }
    for (r, b) in bound_refs.iter().zip(bounds) {
        if matches!(b.kind(), TypeKind::Dynamic { .. }) {
            continue;
        }
        if !can_have_subtypes_according_to_k1(ctx, *b) {
            let source = d.arena.type_ref(*r).source;
            reporter.report(source, "FINAL_UPPER_BOUND", vec![TypeRenderer::new(&[*b]).render(*b)]);
        }
    }
}

/// `checkInconsistentTypeParameterBounds`.
fn check_inconsistent_type_parameter_bounds(ctx: &CheckerContext<'_>, bounds: &[TypeId], d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if bounds.len() <= 1 {
        return;
    }
    let mut classes: Vec<(Option<TypeId>, ktrs_sema::symbols::ClassSymbol)> = Vec::new();
    for bound in bounds {
        let Some(class) = super::supertypes::regular_class(ctx, fully_expanded(ctx, *bound)) else { continue };
        if classes.iter().any(|(_, c)| *c == class) {
            // REPEATED_BOUND has been reported.
            return;
        }
        classes.push((Some(*bound), class));
    }
    super::inconsistent_type_parameters::check_inconsistent_type_parameters(ctx, &classes, d.decl.source, false, reporter);
}
