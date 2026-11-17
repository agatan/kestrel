//! Port of the target check (`checkAnnotationTarget`) of compiler/fir/checkers/checkers.common/
//! src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/FirAnnotationChecker.kt and
//! `getAllowedAnnotationTargets` of FirAnnotationHelpers.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. Also type/FirTypeAnnotationChecker.kt and the target check of
//! expression/FirExpressionAnnotationChecker.kt. Only annotations without a use-site target are
//! checked for their target; of `checkAnnotationUseSiteTarget` only the `CONSTRUCTOR_PARAMETER`
//! branch is ported, the distribution of use-site targeted annotations to accessors and fields
//! is not.

use ktrs_sema::hir::{DeclKind, ExprKind};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{ClassSymbol, ConstValue};

use crate::checkers::context::{Arena, CheckerContext, DeclNode, ExprNode, Reporter, TypeRefNode};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::targets::{actual_target_list, DeclPosition, KotlinTarget};

/// `FirAnnotationChecker` (WRONG_ANNOTATION_TARGET for annotations without a use-site target).
pub fn annotation_target_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if matches!(d.decl.kind, DeclKind::DanglingModifierList { .. }) {
        return;
    }
    // Parameters of generated `copy` functions carry the annotations of the constructor
    // parameters; upstream keeps only those applicable to them.
    let generated = |o: ktrs_sema::hir::DeclOrigin| o == ktrs_sema::hir::DeclOrigin::DataClassMember;
    if generated(d.decl.origin) || ctx.containing_declarations.last().is_some_and(|c| generated(c.decl.origin)) {
        return;
    }
    // `moveOrDeleteIrrelevantAnnotations` leaves an annotation without use-site target of a
    // `val` parameter on exactly one of the parameter, its property and the backing field, and
    // both the parameter and the property have `T_VALUE_PARAMETER_WITH_VAL`: checking it on the
    // parameter reports it once, as upstream.
    if d.decl.source.kind == ktrs_sema::hir::SrcKind::Desugared(ktrs_sema::hir::Desugaring::PropertyFromParameter) {
        return;
    }
    check_constructor_parameter_targets(ctx, d, reporter);
    let mut with_correct_target = Vec::with_capacity(d.decl.annotations.len());
    if !d.decl.annotations.is_empty() {
        let owner = ctx.containing_declarations.last();
        let class_kind = owner.and_then(|c| match &c.decl.kind {
            DeclKind::Class(k) | DeclKind::AnonymousObject(k) => Some(k.class_kind),
            _ => None,
        });
        let pos = DeclPosition { is_member: class_kind.is_some(), in_annotation_class: class_kind == Some(ktrs_sema::hir::ClassKind::AnnotationClass) };
        let actual = actual_target_list(ctx.tree, ctx.language(), d.arena, d.decl, &pos);
        for &a in &d.decl.annotations {
            let call = d.arena.expr(a);
            let ExprKind::AnnotationCall { use_site_target: None, .. } = &call.kind else { continue };
            let Some(applicable) = allowed_targets_of_call(ctx, d.arena, a) else { continue };
            let fits = |targets: &[KotlinTarget]| targets.iter().any(|t| applicable.contains(t));
            if fits(&actual.default_targets) || fits(&actual.can_be_substituted) {
                with_correct_target.push(a);
                continue;
            }
            let description = actual.default_targets.first().map_or("unidentified target", |t| t.description());
            report_wrong_target(reporter, call, description, &applicable);
        }
    }
    // `checkRepeatedAnnotation(annotations - annotationsWithIncorrectTarget)`. Annotations with
    // a use-site target are left out: their distribution to accessors, fields and parameters
    // (`moveOrDeleteIrrelevantAnnotations`) is not ported.
    check_repeated_annotations(ctx, d.arena, &with_correct_target, true, reporter);
    if matches!(&d.decl.kind, DeclKind::ValueParameter(p) if p.val_or_var.is_some()) {
        check_possible_migration_to_property_or_field(ctx, d, reporter);
    }
    // `checkAllRepeatedAnnotations(returnTypeRef)` (the annotations written on the type ref).
    if d.decl.source.is_real() {
        let return_type = match &d.decl.kind {
            DeclKind::Function(f) => Some(f.return_type),
            DeclKind::Property(p) => Some(p.return_type),
            DeclKind::PropertyAccessor(a) => Some(a.return_type),
            DeclKind::ValueParameter(p) => Some(p.type_ref),
            DeclKind::TypeAlias { expanded, .. } => Some(*expanded),
            _ => None,
        };
        if let Some(t) = return_type.map(|t| d.arena.type_ref(t)).filter(|t| t.source.is_real()) {
            let annotations: Vec<ktrs_sema::hir::ExprId> =
                t.annotations.iter().copied().filter(|&a| matches!(d.arena.expr(a).kind, ExprKind::AnnotationCall { use_site_target: None, .. })).collect();
            check_repeated_annotations(ctx, d.arena, &annotations, true, reporter);
        }
    }
}

/// The `CONSTRUCTOR_PARAMETER` branch of `checkAnnotationUseSiteTarget` (`@param:`): redundant
/// on a primary constructor parameter without `val`/`var`, inapplicable anywhere else but on a
/// primary constructor parameter. Annotations copied from a use-site target are not checked.
fn check_constructor_parameter_targets(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_sema::hir::AnnotationUseSiteTarget;
    for &a in &d.decl.annotations {
        let call = d.arena.expr(a);
        let ExprKind::AnnotationCall { use_site_target: Some(AnnotationUseSiteTarget::ConstructorParameter), .. } = &call.kind else { continue };
        if !call.source.is_real() {
            continue;
        }
        match &d.decl.kind {
            DeclKind::ValueParameter(p) => {
                let in_primary_constructor = ctx.containing_declarations.last().is_some_and(|c| matches!(&c.decl.kind, DeclKind::Constructor(k) if k.is_primary));
                if !in_primary_constructor {
                    reporter.report(call.source, "INAPPLICABLE_PARAM_TARGET", vec![]);
                } else if p.val_or_var.is_none() {
                    reporter.report(call.source, "REDUNDANT_ANNOTATION_TARGET", vec!["param".into()]);
                }
            }
            _ => reporter.report(call.source, "INAPPLICABLE_PARAM_TARGET", vec![]),
        }
    }
}

/// `checkRepeatedAnnotation(annotations, sources)`: REPEATED_ANNOTATION on every annotation of
/// a type already applied before it, when that annotation class is not repeatable. Unresolved
/// annotation types are skipped (their error types are never equal).
fn check_repeated_annotations(ctx: &CheckerContext<'_>, arena: Arena<'_>, annotations: &[ktrs_sema::hir::ExprId], expand: bool, reporter: &mut Reporter<'_>) {
    if annotations.len() <= 1 {
        return;
    }
    let mut seen: Vec<ktrs_sema::types::TypeId> = Vec::with_capacity(annotations.len());
    for &a in annotations {
        let Some(ty) = annotation_class(ctx, arena, a).filter(|t| !t.is_error()) else { continue };
        let ty = if expand { fully_expanded(ctx, ty) } else { ty };
        if seen.contains(&ty) {
            if !is_repeatable(ctx, ty) {
                reporter.report(arena.expr(a).source, "REPEATED_ANNOTATION", vec![]);
            }
        } else {
            seen.push(ty);
        }
    }
}

/// `FirAnnotation.isRepeatable` (JVM: `@kotlin.annotation.Repeatable` or
/// `@java.lang.annotation.Repeatable`; a local annotation class is not repeatable). An
/// annotation class whose annotations are not loaded counts as repeatable.
fn is_repeatable(ctx: &CheckerContext<'_>, ty: ktrs_sema::types::TypeId) -> bool {
    let Some(class) = fully_expanded(ctx, ty).class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { return true };
    if class.class_id().is_local() {
        return false;
    }
    let Some(annotations) = class.data().annotations.get() else { return true };
    let kotlin = standard_class_ids().annotations.repeatable;
    annotations.iter().any(|a| a.class_id == kotlin || a.class_id.as_string() == "java/lang/annotation/Repeatable")
}

/// The annotation type: resolved by body resolution in body arenas, by the TYPES phase
/// (`annotation_classes`) for non-local declarations; `None` when unresolved.
pub(crate) fn annotation_class(ctx: &CheckerContext<'_>, arena: Arena<'_>, a: ktrs_sema::hir::ExprId) -> Option<ktrs_sema::types::TypeId> {
    let call = arena.expr(a);
    if let ExprKind::AnnotationCall { resolved: Some(r), .. } = &call.kind {
        return Some(r.ty);
    }
    if !arena.is_file() {
        // `annotationTypeRef.coneType` of an annotation without arguments to resolve.
        return call.ty;
    }
    let class = *ctx.r.session(ctx.session).annotation_classes[ctx.file_idx as usize].get()?.get(&a)?;
    Some(ktrs_sema::types::TypeId::class(class, ktrs_sema::types::Args::new(), false))
}

/// The targets an annotation call of `arena` allows (`None`: unresolved, all targets).
pub(crate) fn allowed_targets_of_call(ctx: &CheckerContext<'_>, arena: Arena<'_>, a: ktrs_sema::hir::ExprId) -> Option<Vec<KotlinTarget>> {
    annotation_class(ctx, arena, a).and_then(|t| allowed_targets(ctx, t))
}

fn report_wrong_target(reporter: &mut Reporter<'_>, call: &ktrs_sema::hir::Expr, target: &str, applicable: &[KotlinTarget]) {
    let rendered: Vec<&str> = applicable.iter().map(|t| t.description()).collect();
    reporter.report(call.source, "WRONG_ANNOTATION_TARGET", vec![target.into(), rendered.join(", ")]);
}

/// `FirTypeAnnotationChecker`.
pub fn type_annotation_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    for &a in &t.type_ref.annotations {
        let call = t.arena.expr(a);
        let ExprKind::AnnotationCall { use_site_target, .. } = &call.kind else { continue };
        if !call.source.is_real() {
            continue;
        }
        let annotation_type = annotation_class(ctx, t.arena, a);
        // `getAllowedAnnotationTargets`: all targets for an unresolved annotation type.
        let applicable = annotation_type.and_then(|t| allowed_targets(ctx, t)).unwrap_or_else(|| KotlinTarget::ALL.to_vec());
        // Annotations like `@receiver:` go into the receiver parameter, not the type ref.
        if let Some(target) = use_site_target {
            let rendered: Vec<&str> = applicable.iter().map(|t| t.description()).collect();
            reporter.report(call.source, "WRONG_ANNOTATION_TARGET_WITH_USE_SITE_TARGET", vec![KotlinTarget::Type.description().into(), use_site_target_render_name(*target).into(), rendered.join(", ")]);
        } else if !applicable.contains(&KotlinTarget::Type) {
            report_wrong_target(reporter, call, KotlinTarget::Type.description(), &applicable);
        }
        let is_extension_function_type = annotation_type.and_then(|x| fully_expanded(ctx, x).class_id()) == Some(ktrs_sema::class_id!("kotlin/ExtensionFunctionType"));
        if is_extension_function_type {
            let ty = t.ty.map(|x| fully_expanded(ctx, x));
            let is_function_type = ty.and_then(|x| x.class_id()).and_then(ktrs_sema::standard::FunctionTypeKind::of_class_id).is_some();
            if !is_function_type || ty.is_some_and(|x| x.type_arguments().len() <= 1) {
                reporter.report(call.source, "WRONG_EXTENSION_FUNCTION_TYPE", vec![]);
            }
        }
    }
}

/// `AnnotationUseSiteTarget.renderName`.
fn use_site_target_render_name(t: ktrs_sema::hir::AnnotationUseSiteTarget) -> &'static str {
    use ktrs_sema::hir::AnnotationUseSiteTarget as T;
    match t {
        T::Field => "field",
        T::File => "file",
        T::Property => "property",
        T::PropertyGetter => "get",
        T::PropertySetter => "set",
        T::Receiver => "receiver",
        T::ConstructorParameter => "param",
        T::SetterParameter => "setparam",
        T::PropertyDelegateField => "delegate",
        T::All => "all",
    }
}

/// `FirExpressionAnnotationChecker` (WRONG_ANNOTATION_TARGET and REPEATED_ANNOTATION; the
/// use-site target check is not ported).
pub fn expression_annotation_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let annotations = e.arena.expr_annotations(e.id);
    if annotations.is_empty() || matches!(e.expr.kind, ExprKind::Error { .. }) {
        return;
    }
    // No WRONG_ANNOTATION_TARGET on a block (KT-52175).
    let in_real_block = matches!(e.expr.kind, ExprKind::Block { .. }) && e.expr.source.is_real();
    let mut checked = Vec::with_capacity(annotations.len());
    for &a in annotations {
        let call = e.arena.expr(a);
        let ExprKind::AnnotationCall { use_site_target, .. } = &call.kind else { continue };
        if use_site_target.is_none() {
            checked.push(a);
        }
        if in_real_block {
            continue;
        }
        let Some(applicable) = allowed_targets_of_call(ctx, e.arena, a) else { continue };
        if !applicable.contains(&KotlinTarget::Expression) {
            report_wrong_target(reporter, call, KotlinTarget::Expression.description(), &applicable);
        }
    }
    let expand = crate::checkers::features::supports(ctx.language(), crate::checkers::features::ForbidAliasedRepeatedAnnotationsOnExpressionsInMultiplatform);
    check_repeated_annotations(ctx, e.arena, &checked, expand, reporter);
}

/// `FirAnnotation.getAllowedAnnotationTargets`: `None` for an unresolved annotation type (all
/// targets).
pub(crate) fn allowed_targets(ctx: &CheckerContext<'_>, ty: ktrs_sema::types::TypeId) -> Option<Vec<KotlinTarget>> {
    if ty.is_error() {
        return None;
    }
    let defaults = || KotlinTarget::ALL.into_iter().filter(|t| t.is_default()).collect();
    let Some(class) = fully_expanded(ctx, ty).class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { return Some(defaults()) };
    Some(class_allowed_targets(class, defaults))
}

/// `FirClassLikeSymbol.getAllowedAnnotationTargets` (Java annotations also allow `EXPRESSION`,
/// KT-67014).
pub(crate) fn class_allowed_targets(class: ClassSymbol, defaults: impl FnOnce() -> Vec<KotlinTarget>) -> Vec<KotlinTarget> {
    let is_java = class.data().origin.is_java();
    let target = standard_class_ids().annotations.target;
    let annotation = class.data().annotations.get().and_then(|a| a.iter().find(|x| x.class_id == target));
    let mut targets: Vec<KotlinTarget> = match annotation {
        None => defaults(),
        Some(a) => {
            let mut out = Vec::new();
            for (_, v) in &a.arguments {
                collect_enum_targets(v, &mut out);
            }
            out
        }
    };
    if is_java && !targets.contains(&KotlinTarget::Expression) {
        targets.push(KotlinTarget::Expression);
    }
    targets
}

fn collect_enum_targets(v: &ConstValue, out: &mut Vec<KotlinTarget>) {
    match v {
        ConstValue::Array(items) => items.iter().for_each(|i| collect_enum_targets(i, out)),
        ConstValue::Enum(_, entry) => {
            if let Some(t) = KotlinTarget::from_name(entry.as_str()) {
                if !out.contains(&t) {
                    out.push(t);
                }
            }
        }
        _ => {}
    }
}

/// `checkPossibleMigrationToPropertyOrField`: before `PropertyParamAnnotationDefaultTargetMode`
/// (2.4) an annotation without use-site target on a `val`/`var` constructor parameter applies to
/// the parameter only; `AnnotationDefaultTargetMigrationWarning` (2.2) warns where it will also
/// apply to the property or the backing field.
fn check_possible_migration_to_property_or_field(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use crate::checkers::features::{supports, AnnotationDefaultTargetMigrationWarning, PropertyParamAnnotationDefaultTargetMode};
    if !supports(ctx.language(), AnnotationDefaultTargetMigrationWarning) || supports(ctx.language(), PropertyParamAnnotationDefaultTargetMode) {
        return;
    }
    let in_annotation_class = ctx.containing_declarations.iter().rev().nth(1).is_some_and(|c| matches!(&c.decl.kind, DeclKind::Class(k) if k.class_kind == ktrs_sema::hir::ClassKind::AnnotationClass));
    for &a in &d.decl.annotations {
        let call = d.arena.expr(a);
        let ExprKind::AnnotationCall { use_site_target: None, .. } = &call.kind else { continue };
        let Some(ty) = annotation_class(ctx, d.arena, a) else { continue };
        let class = fully_expanded(ctx, ty).class_id().and_then(|id| ctx.r.class_like(ctx.session, id));
        if !requires_migration_to_property_or_field_warning(class) {
            continue;
        }
        let Some(allowed) = allowed_targets(ctx, ty) else { continue };
        // `moveOrDeleteIrrelevantAnnotations`: an annotation not applicable to the parameter
        // is moved to the property or field and is no longer among the parameter's annotations.
        if !allowed.contains(&KotlinTarget::ValueParameter) {
            continue;
        }
        if allowed.contains(&KotlinTarget::Property) {
            reporter.report(call.source, "ANNOTATION_WILL_BE_APPLIED_ALSO_TO_PROPERTY_OR_FIELD", vec!["property".into()]);
        } else if allowed.contains(&KotlinTarget::Field) && !in_annotation_class {
            reporter.report(call.source, "ANNOTATION_WILL_BE_APPLIED_ALSO_TO_PROPERTY_OR_FIELD", vec!["field".into()]);
        }
    }
}

/// `requiresMigrationToPropertyOrFieldWarning`: not for the standard annotations of
/// `STANDARD_ANNOTATION_IDS_WITHOUT_NECESSARY_MIGRATION` nor for opt-in markers.
fn requires_migration_to_property_or_field_warning(class: Option<ClassSymbol>) -> bool {
    let Some(class) = class else { return true };
    let ids = standard_class_ids();
    let id = class.class_id();
    let id_string = id.as_string();
    if id == ids.annotations.deprecated
        || id == ids.annotations.deprecated_since_kotlin
        || id == ids.annotations.suppress
        || matches!(id_string.as_str(), "kotlin/OptIn" | "java/lang/Deprecated" | "java/lang/SuppressWarnings")
    {
        return false;
    }
    !class.data().annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id.as_string() == "kotlin/RequiresOptIn"))
}
