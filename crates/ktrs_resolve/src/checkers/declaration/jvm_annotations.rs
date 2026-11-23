//! FirJvmFieldApplicabilityChecker and FirJvmStaticChecker.
//!
//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! declaration/{FirJvmFieldApplicabilityChecker,FirJvmStaticChecker}.kt,
//! `isInlineClassThatRequiresMangling` of ValueClassUtils.kt and the messages of
//! core/compiler.common.jvm/.../JvmFieldApplicabilityProblem.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust. FIR moves `@JvmField` to the backing field and
//! `@get:`/`@set:` annotations to the accessors; here they are found on the property among the
//! annotations without a use-site target or with the matching one. Not ported: the explicit
//! backing field (`field = ...`, experimental) case of `@JvmField`.

use ktrs_sema::hir::{AnnotationUseSiteTarget as U, ClassKind, Decl, DeclKind, ExprId, ExprKind, Modality, Source, SrcKind, Visibility};
use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, CallableSymbol, Status};

use crate::checkers::context::{Arena, CheckerContext, Containing, DeclNode, Reporter, Sym};
use crate::checkers::declaration::annotation_target::annotation_class;
use crate::checkers::declaration::supertypes::regular_class;
use crate::checkers::features;
use crate::checkers::helpers::{fully_expanded, has_backing_field};

fn jvm_field() -> &'static str {
    "kotlin/jvm/JvmField"
}

/// The first annotation of `annotations` whose fully expanded class is `class_id` and whose
/// use-site target is one of `targets` (`None`: no target).
pub(crate) fn find_annotation(ctx: &CheckerContext<'_>, arena: Arena<'_>, annotations: &[ExprId], class_id: &str, targets: &[Option<U>]) -> Option<ExprId> {
    annotations.iter().copied().find(|&a| {
        let ExprKind::AnnotationCall { use_site_target, .. } = &arena.expr(a).kind else { return false };
        targets.contains(use_site_target) && annotation_class(ctx, arena, a).is_some_and(|t| fully_expanded(ctx, t).class_id().is_some_and(|c| c.as_string() == class_id))
    })
}

fn status_of(ctx: &CheckerContext<'_>, arena: Arena<'_>, d: ktrs_sema::hir::DeclId) -> Option<Status> {
    match ctx.symbol_of(arena, d)? {
        Sym::Callable(c) => c.data().status.get().copied(),
        _ => None,
    }
}

/// The containing regular class (`containingClassLookupTag()?.toRegularClassSymbol()`).
fn containing_regular_class<'a>(ctx: &CheckerContext<'a>) -> Option<Containing<'a>> {
    ctx.containing_declarations.last().copied().filter(|c| matches!(c.decl.kind, DeclKind::Class(_)))
}

fn is_companion(c: &Containing<'_>) -> bool {
    matches!(&c.decl.kind, DeclKind::Class(k) if k.class_kind == ClassKind::Object) && c.decl.modifiers.has(ktrs_sema::hir::Modifiers::COMPANION)
}

/// `FirJvmFieldApplicabilityChecker`.
pub fn jvm_field_applicability_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    // Local properties have no backing field.
    if p.is_local {
        return;
    }
    let Some(annotation) = find_annotation(ctx, d.arena, &d.decl.annotations, jvm_field(), &[None, Some(U::Field)]) else { return };
    let Some(symbol) = d.callable() else { return };
    let Some(status) = symbol.data().status.get().copied() else { return };
    let class = containing_regular_class(ctx);
    let class_status = class.and_then(|c| match c.symbol {
        Some(Sym::Class(k)) => Some(ctx.r.class_status(k)),
        _ => None,
    });
    let problem = if p.delegate.is_some() {
        "JvmField cannot be applied to delegated property"
    } else if !has_backing_field(ctx, d.arena, p, symbol, &status) {
        return;
    } else if status.visibility != Visibility::Private && status.modality != Modality::Final && class_status.is_none_or(|s| s.modality != Modality::Final) {
        "JvmField can only be applied to final property"
    } else if status.visibility == Visibility::Private {
        "JvmField has no effect on a private property"
    } else if has_custom_accessor(d.arena, p) {
        "JvmField cannot be applied to a property with a custom accessor"
    } else if status.has(sf::OVERRIDE) {
        "JvmField cannot be applied to a property that overrides some other property"
    } else if status.has(sf::LATEINIT) {
        "JvmField cannot be applied to lateinit property"
    } else if status.has(sf::CONST) {
        "JvmField cannot be applied to const property"
    } else if let Some(companion) = class.filter(|c| is_companion(c) && is_inside_interface_or_annotation_class(ctx)) {
        if interface_companion_with_public_jvm_field_properties(ctx, &companion) {
            return;
        }
        "JvmField could be applied only if all interface companion properties are 'public final val' with '@JvmField' annotation"
    } else if class.is_none() && ctx.containing_declarations.is_empty() && file_is_jvm_multifile_class(ctx) {
        "JvmField cannot be applied to top level property of a file annotated with JvmMultifileClass"
    } else if is_inline_class_that_requires_mangling(ctx, symbol) {
        "JvmField cannot be applied to a property of a value class type"
    } else if matches!(class.map(|c| &c.decl.kind), Some(DeclKind::Class(k)) if k.class_kind == ClassKind::AnnotationClass) {
        let language = ctx.language();
        let message = "JvmField has no effect on an annotation property";
        if !features::supports(language, features::ForbidJvmAnnotationsOnAnnotationParameters) {
            reporter.report(d.arena.expr(annotation).source, "INAPPLICABLE_JVM_FIELD_WARNING", vec![message.into()]);
            return;
        }
        if features::supports(language, features::ForbidFieldAnnotationsOnAnnotationParameters) {
            return;
        }
        message
    } else if p.backing_field.is_some_and(|f| matches!(d.arena.decl(f).kind, DeclKind::BackingField { is_default: false, .. })) {
        // `hasExplicitBackingField` (the message as kotlinc 2.4.21 prints it).
        "@JvmField cannot be applied to a property with an explicit backing fields"
    } else {
        return;
    };
    reporter.report(d.arena.expr(annotation).source, "INAPPLICABLE_JVM_FIELD", vec![problem.into()]);
}

/// `hasCustomAccessor`: an accessor with a real source.
fn has_custom_accessor(arena: Arena<'_>, p: &ktrs_sema::hir::PropertyDecl) -> bool {
    p.getter.iter().chain(&p.setter).any(|&a| arena.decl(a).source.kind == SrcKind::Real && !arena.decl(a).source.node.is_none())
}

/// `isInsideCompanionObjectOfInterface`: the class containing the companion is an interface or
/// an annotation class.
fn is_inside_interface_or_annotation_class(ctx: &CheckerContext<'_>) -> bool {
    let n = ctx.containing_declarations.len();
    n >= 2 && matches!(&ctx.containing_declarations[n - 2].decl.kind, DeclKind::Class(k) if matches!(k.class_kind, ClassKind::Interface | ClassKind::AnnotationClass))
}

/// `isInterfaceCompanionWithPublicJvmFieldProperties`.
fn interface_companion_with_public_jvm_field_properties(ctx: &CheckerContext<'_>, companion: &Containing<'_>) -> bool {
    let DeclKind::Class(k) = &companion.decl.kind else { return false };
    k.declarations.iter().all(|&m| {
        let member: &Decl = companion.arena.decl(m);
        let DeclKind::Property(_) = &member.kind else { return true };
        let Some(status) = status_of(ctx, companion.arena, m) else { return false };
        status.visibility == Visibility::Public
            && !status.has(sf::IS_VAR)
            && status.modality == Modality::Final
            && find_annotation(ctx, companion.arena, &member.annotations, jvm_field(), &[None, Some(U::Field)]).is_some()
    })
}

fn file_is_jvm_multifile_class(ctx: &CheckerContext<'_>) -> bool {
    find_annotation(ctx, Arena::File(ctx.file), &ctx.file.file_annotations, "kotlin/jvm/JvmMultifileClass", &[None, Some(U::File)]).is_some()
}

/// `returnTypeRef.isInlineClassThatRequiresMangling`: a value class other than `Result`.
fn is_inline_class_that_requires_mangling(ctx: &CheckerContext<'_>, symbol: CallableSymbol) -> bool {
    let Some(&t) = symbol.data().return_type.get() else { return false };
    let Some(class) = regular_class(ctx, fully_expanded(ctx, t)) else { return false };
    ctx.r.class_status(class).has(sf::VALUE_CLASS) && class.class_id() != ClassId::from_string("kotlin/Result")
}

/// `FirJvmStaticChecker`.
pub fn jvm_static_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if matches!(d.decl.kind, DeclKind::Constructor(_) | DeclKind::PropertyAccessor(_)) {
        return;
    }
    let jvm_static = standard_class_ids().annotations.jvm_static.as_string();
    let property = match &d.decl.kind {
        DeclKind::Property(p) => Some(p),
        _ => None,
    };
    // `checkIfAnnotated(declaration)`, then the getter and the setter of a property.
    let own_targets: &[Option<U>] = if property.is_some() { &[None, Some(U::Property)] } else { &[None] };
    if let Some(a) = find_annotation(ctx, d.arena, &d.decl.annotations, &jvm_static, own_targets) {
        check_annotated(ctx, d, d.arena.expr(a).source, false, reporter);
    }
    if property.is_some() && d.decl.source.kind == SrcKind::Real {
        for target in [U::PropertyGetter, U::PropertySetter] {
            if let Some(a) = find_annotation(ctx, d.arena, &d.decl.annotations, &jvm_static, &[Some(target)]) {
                check_annotated(ctx, d, d.arena.expr(a).source, true, reporter);
            }
        }
    }
}

/// `getContainerAt(outerLevel)` (one level more inside a property).
fn container_at<'a>(ctx: &CheckerContext<'a>, outer_level: usize) -> Option<Containing<'a>> {
    let correction = usize::from(ctx.containing_declarations.last().is_some_and(|c| matches!(c.decl.kind, DeclKind::Property(_))));
    ctx.containing_declarations.iter().rev().nth(outer_level + correction).copied()
}

/// `checkAnnotated`; `accessor`: the annotation belongs to an accessor of the property `d`.
fn check_annotated(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, source: Source, accessor: bool, reporter: &mut Reporter<'_>) {
    // `declaration !is FirMemberDeclaration`.
    if !matches!(d.decl.kind, DeclKind::Function(_) | DeclKind::Property(_) | DeclKind::Class(_) | DeclKind::TypeAlias { .. } | DeclKind::EnumEntry { .. }) {
        return;
    }
    let Some(container) = container_at(ctx, 0) else { return };
    // A named object or a companion object (`classKind == OBJECT`; an anonymous object is not
    // one unless it is a companion).
    let in_object = matches!(&container.decl.kind, DeclKind::Class(k) if k.class_kind == ClassKind::Object);
    if !in_object {
        reporter.report(source, "JVM_STATIC_NOT_IN_OBJECT_OR_COMPANION", vec![]);
    } else if is_companion(&container) && container_at(ctx, 1).is_some_and(|c| matches!(&c.decl.kind, DeclKind::Class(k) if k.class_kind == ClassKind::Interface)) {
        check_for_interface(ctx, d, source, reporter);
    }
    let status = d.callable().and_then(|c| c.data().status.get().copied());
    // `checkOverrideCannotBeStatic` (`outerProperty?.isOverride ?: declaration.isOverride`).
    if status.is_some_and(|s| s.has(sf::OVERRIDE)) && in_object && !is_companion(&container) {
        reporter.report(source, "OVERRIDE_CANNOT_BE_STATIC", vec![]);
    }
    // `checkStaticOnConstOrJvmField` (the property itself, not its accessors).
    if !accessor {
        if let DeclKind::Property(_) = &d.decl.kind {
            let jvm_field = find_annotation(ctx, d.arena, &d.decl.annotations, jvm_field(), &[None, Some(U::Field)]).is_some();
            if status.is_some_and(|s| s.has(sf::CONST)) || jvm_field {
                reporter.report(source, "JVM_STATIC_ON_CONST_OR_JVM_FIELD", vec![]);
            }
        }
    }
}

/// `checkForInterface`.
fn check_for_interface(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, source: Source, reporter: &mut Reporter<'_>) {
    let Some(status) = d.callable().and_then(|c| c.data().status.get().copied()) else { return };
    let (visibility, external) = match &d.decl.kind {
        DeclKind::Property(p) => {
            let accessors: Vec<Status> = p.getter.iter().chain(&p.setter).filter_map(|&a| status_of(ctx, d.arena, a)).collect();
            let visibility = accessors.iter().fold(status.visibility, |v, a| most_specific(v, a.visibility));
            (visibility, status.has(sf::EXTERNAL) || accessors.iter().any(|a| a.has(sf::EXTERNAL)))
        }
        _ => (status.visibility, status.has(sf::EXTERNAL)),
    };
    if visibility != Visibility::Public {
        reporter.report(source, "JVM_STATIC_ON_NON_PUBLIC_MEMBER", vec![]);
    } else if external {
        reporter.report(source, "JVM_STATIC_ON_EXTERNAL_IN_INTERFACE", vec![]);
    }
}

/// `chooseMostSpecific`: the less visible of two comparable visibilities (`a` when they are
/// not comparable).
fn most_specific(a: Visibility, b: Visibility) -> Visibility {
    let rank = |v: Visibility| match v {
        Visibility::Public => Some(3),
        Visibility::Protected | Visibility::Internal => Some(2),
        Visibility::Private => Some(1),
        _ => None,
    };
    match (rank(a), rank(b), a == b) {
        (_, _, true) => a,
        // `protected` and `internal` are not comparable.
        (Some(2), Some(2), false) => a,
        (Some(x), Some(y), _) if y < x => b,
        _ => a,
    }
}
