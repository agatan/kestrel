//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirAnnotationChecker.kt and `getAllowedAnnotationTargets` of
//! FirAnnotationHelpers.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//! Also type/FirTypeAnnotationChecker.kt and the target check of
//! expression/FirExpressionAnnotationChecker.kt.
//!
//! Not ported: `moveOrDeleteIrrelevantAnnotations` (an annotation without use-site target of a
//! `val`/`var` constructor parameter is checked on the parameter only; of the property made
//! from it only the annotations with a use-site target are checked, and not for repetition),
//! `checkRepeatedAnnotationsInProperty`.

use ktrs_sema::hir::{DeclKind, ExprKind};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{ClassSymbol, ConstValue};

use crate::checkers::context::{Arena, CheckerContext, DeclNode, ExprNode, Reporter, TypeRefNode};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::targets::{actual_target_list, DeclPosition, KotlinTarget};

/// The use-site targets and factories of one `checkAnnotationContainer` call.
struct Container<'a, 'c> {
    ctx: &'c CheckerContext<'a>,
    arena: Arena<'c>,
    /// The annotated declaration; `None` for a receiver parameter.
    decl: Option<&'c ktrs_sema::hir::Decl>,
    /// The resolved modality of `decl` is ABSTRACT.
    is_abstract: bool,
    actual: crate::checkers::targets::AnnotationTargetList,
    /// `actualTargets === T_MEMBER_PROPERTY_IN_ANNOTATION` of a backing field.
    backing_field_in_annotation: bool,
}

/// `FirAnnotationChecker`.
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
    let from_parameter = d.decl.source.kind == ktrs_sema::hir::SrcKind::Desugared(ktrs_sema::hir::Desugaring::PropertyFromParameter);
    let position_of = |owner: Option<&crate::checkers::context::Containing<'_>>, symbol| DeclPosition::of(ctx.r, owner.map(|c| c.decl), symbol);
    let mut with_correct_target = Vec::with_capacity(d.decl.annotations.len());
    if !d.decl.annotations.is_empty() {
        let owner = ctx.containing_declarations.last();
        let pos = position_of(owner, d.symbol);
        // `getActualTargetList`: a backing field that does not exist stands for its property.
        let n = ctx.containing_declarations.len();
        let property_pos = |property: &crate::checkers::context::Containing<'_>| position_of(n.checked_sub(2).and_then(|i| ctx.containing_declarations.get(i)), property.symbol);
        let property_without_field = match (&d.decl.kind, owner) {
            (DeclKind::BackingField { .. }, Some(property)) if !crate::checkers::targets::has_backing_field(ctx.tree, property.arena, property.decl, property_pos(property).is_abstract) => Some(property),
            _ => None,
        };
        let actual = match property_without_field {
            Some(property) => {
                let property_pos = property_pos(property);
                actual_target_list(ctx.tree, ctx.language(), property.arena, property.decl, &property_pos)
            }
            None => actual_target_list(ctx.tree, ctx.language(), d.arena, d.decl, &pos),
        };
        let backing_field_in_annotation = matches!(d.decl.kind, DeclKind::BackingField { .. }) && property_without_field.is_none() && pos.in_annotation_class;
        let container = Container { ctx, arena: d.arena, decl: Some(d.decl), is_abstract: pos.is_abstract, actual, backing_field_in_annotation };
        let is_annotation_property_parameter = matches!(&d.decl.kind, DeclKind::ValueParameter(p) if p.val_or_var.is_some())
            && ctx.containing_declarations.iter().rev().nth(1).is_some_and(|c| matches!(&c.decl.kind, DeclKind::Class(k) if k.class_kind == ktrs_sema::hir::ClassKind::AnnotationClass));
        for &a in &d.decl.annotations {
            let ExprKind::AnnotationCall { use_site_target, .. } = &d.arena.expr(a).kind else { continue };
            if from_parameter && use_site_target.is_none() {
                continue;
            }
            // `moveOrDeleteIrrelevantAnnotations` moves an annotation of a `val` parameter that
            // applies to fields only to the backing field, which in an annotation class is
            // `T_MEMBER_PROPERTY_IN_ANNOTATION`.
            if use_site_target.is_none() && is_annotation_property_parameter {
                let applicable = allowed_targets_of_call(ctx, d.arena, a).unwrap_or_else(|| KotlinTarget::ALL.to_vec());
                if !applicable.contains(&KotlinTarget::ValueParameter) && applicable.contains(&KotlinTarget::Field) && !applicable.contains(&KotlinTarget::Property) {
                    let field = Container { ctx, arena: d.arena, decl: None, is_abstract: false, actual: crate::checkers::targets::lists::member_property(false, false, false), backing_field_in_annotation: true };
                    field.check_annotation_target(a, reporter);
                    continue;
                }
            }
            if !container.check_annotation_target(a, reporter) {
                with_correct_target.push(a);
            }
        }
        check_deprecated_since_kotlin(ctx, d.arena, &d.decl.annotations, reporter);
    }
    // `declaration.receiverParameter?.let { checkAnnotationContainer(it) }`.
    let receiver = match &d.decl.kind {
        DeclKind::Function(f) => f.receiver.as_ref(),
        DeclKind::Property(p) => p.receiver.as_ref(),
        _ => None,
    };
    if let Some(receiver) = receiver.filter(|r| !r.annotations.is_empty()) {
        let container = Container { ctx, arena: d.arena, decl: None, is_abstract: false, actual: crate::checkers::targets::lists::type_reference(), backing_field_in_annotation: false };
        let correct: Vec<ktrs_sema::hir::ExprId> = receiver.annotations.iter().copied().filter(|&a| !container.check_annotation_target(a, reporter)).collect();
        check_repeated_annotations(ctx, d.arena, &correct, true, reporter);
    }
    // `checkRepeatedAnnotation(annotations - annotationsWithIncorrectTarget)`.
    if !from_parameter {
        check_repeated_annotations(ctx, d.arena, &with_correct_target, true, reporter);
    }
    if matches!(&d.decl.kind, DeclKind::ValueParameter(p) if p.val_or_var.is_some()) {
        check_possible_migration_to_property_or_field(ctx, d, reporter);
    }
    // `checkAllRepeatedAnnotations(returnTypeRef)` / `(expandedTypeRef)`.
    if d.decl.source.is_real() {
        let callable_type = || d.callable().and_then(|c| c.data().return_type.get().copied());
        let (type_ref, ty) = match &d.decl.kind {
            DeclKind::Function(f) => (Some(f.return_type), callable_type()),
            DeclKind::Property(p) => (Some(p.return_type), callable_type()),
            DeclKind::PropertyAccessor(a) => (Some(a.return_type), callable_type()),
            DeclKind::ValueParameter(p) => (Some(p.type_ref), callable_type()),
            DeclKind::TypeAlias { expanded, .. } => (Some(*expanded), d.class().and_then(|c| c.data().alias_expansion.get().copied())),
            _ => (None, None),
        };
        if let Some(t) = type_ref.map(|t| d.arena.type_ref(t)).filter(|t| t.source.is_real() || matches!(d.decl.kind, DeclKind::TypeAlias { .. })) {
            if let Some(ty) = t.ty.or(ty) {
                check_all_repeated_annotations(ctx, d.arena, t, ty, reporter);
            }
        }
    }
}

/// `checkAllRepeatedAnnotations(typeRef)`: the custom annotations of every type of the expanded
/// type (`forEachExpandedType`), which a type alias expansion concatenates with those of the use
/// site. An annotation of the type ref itself is reported on its source, any other on the type
/// ref. The attribute keeps class ids, so annotation classes with type parameters (whose types
/// may differ in arguments) are not reported.
fn check_all_repeated_annotations(ctx: &CheckerContext<'_>, arena: Arena<'_>, type_ref: &ktrs_sema::hir::TypeRef, ty: ktrs_sema::types::TypeId, reporter: &mut Reporter<'_>) {
    let ids = standard_class_ids();
    // The custom annotations written on the type ref, as `computeTypeAttributes` keeps them.
    let own: Vec<(ktrs_sema::name::ClassId, ktrs_sema::hir::Source)> = type_ref
        .annotations
        .iter()
        .filter_map(|&a| {
            let class = annotation_class(ctx, arena, a).filter(|t| !t.is_error()).and_then(|t| fully_expanded(ctx, t).class_id())?;
            let compiler = [ids.annotations.extension_function_type, ids.annotations.unsafe_variance, ids.annotations.exact, ids.annotations.no_infer];
            (!compiler.contains(&class)).then(|| (class, arena.expr(a).source))
        })
        .collect();
    let root = fully_expanded(ctx, ty);
    for_each_expanded_type(ctx, ty, &mut |t| {
        let annotations = &t.attrs().annotations;
        if annotations.len() <= 1 {
            return;
        }
        // The annotations of the type ref are the last ones of the root type.
        let first_own = if t == root && annotations.len() >= own.len() && annotations[annotations.len() - own.len()..].iter().eq(own.iter().map(|(c, _)| c)) { annotations.len() - own.len() } else { annotations.len() };
        for (i, class) in annotations.iter().enumerate() {
            if !annotations[..i].contains(class) {
                continue;
            }
            let annotation_type = ktrs_sema::types::TypeId::class(*class, ktrs_sema::types::Args::new(), false);
            let generic = ctx.r.class_like(ctx.session, *class).is_none_or(|c| !c.data().type_parameters.is_empty());
            if !generic && !is_repeatable(ctx, annotation_type) {
                let source = if i >= first_own { own[i - first_own].1 } else { type_ref.source };
                reporter.report(source, "REPEATED_ANNOTATION", vec![]);
            }
        }
    });
}

/// `ConeKotlinType.forEachExpandedType` (`forEachType` with `prepareType = fullyExpandedType`).
fn for_each_expanded_type(ctx: &CheckerContext<'_>, t: ktrs_sema::types::TypeId, action: &mut dyn FnMut(ktrs_sema::types::TypeId)) {
    use ktrs_sema::types::TypeKind;
    let t = fully_expanded(ctx, t);
    match t.kind() {
        TypeKind::Flexible { lower, upper } => {
            for_each_expanded_type(ctx, *lower, action);
            for_each_expanded_type(ctx, *upper, action);
        }
        TypeKind::DefinitelyNotNull { original } => for_each_expanded_type(ctx, *original, action),
        TypeKind::Intersection { types, .. } => types.iter().for_each(|x| for_each_expanded_type(ctx, *x, action)),
        TypeKind::Class { args, .. } => args.iter().filter_map(|a| a.type_or_none()).for_each(|x| for_each_expanded_type(ctx, x, action)),
        _ => {}
    }
    action(t);
}

/// `FirAnnotationChecker` on the file (`FirFile` is a declaration): its `@file:` annotations.
pub fn file_annotation_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    let annotations = &ctx.file.file_annotations;
    if annotations.is_empty() {
        return;
    }
    let arena = Arena::File(ctx.file);
    let container = Container { ctx, arena, decl: None, is_abstract: false, actual: crate::checkers::targets::lists::file(), backing_field_in_annotation: false };
    let correct: Vec<ktrs_sema::hir::ExprId> = annotations.iter().copied().filter(|&a| !container.check_file_annotation_target(a, reporter)).collect();
    check_deprecated_since_kotlin(ctx, arena, annotations, reporter);
    check_repeated_annotations(ctx, arena, &correct, true, reporter);
}

impl Container<'_, '_> {
    /// `checkAnnotationTarget` for an annotation of the file.
    fn check_file_annotation_target(&self, a: ktrs_sema::hir::ExprId, reporter: &mut Reporter<'_>) -> bool {
        self.check_target(a, true, reporter)
    }

    /// `checkAnnotationTarget`: whether the target is incorrect.
    fn check_annotation_target(&self, a: ktrs_sema::hir::ExprId, reporter: &mut Reporter<'_>) -> bool {
        self.check_target(a, false, reporter)
    }

    fn check_target(&self, a: ktrs_sema::hir::ExprId, is_file: bool, reporter: &mut Reporter<'_>) -> bool {
        use ktrs_sema::hir::AnnotationUseSiteTarget;
        let call = self.arena.expr(a);
        let ExprKind::AnnotationCall { use_site_target, .. } = &call.kind else { return false };
        let use_site_target = *use_site_target;
        // `getAllowedAnnotationTargets`: every target for an unresolved annotation type.
        let applicable = allowed_targets_of_call(self.ctx, self.arena, a).unwrap_or_else(|| KotlinTarget::ALL.to_vec());
        let mut incorrect = false;
        if let Some(target) = use_site_target {
            incorrect = self.check_use_site_target(call, target, is_file, &applicable, reporter);
        }
        let mapping = use_site_target.map(KotlinTarget::use_site_mapping);
        let check = |targets: &[KotlinTarget]| targets.iter().any(|t| applicable.contains(t) && mapping.is_none_or(|m| m == Some(*t)));
        let with_use_site = mapping.is_some_and(|m| self.actual.only_with_use_site_target.iter().any(|t| applicable.contains(t) && m == Some(*t)));
        if check(&self.actual.default_targets) || check(&self.actual.can_be_substituted) || with_use_site {
            return incorrect;
        }
        let description = self.actual.default_targets.first().map_or("unidentified target", |t| t.description());
        let rendered = || applicable.iter().map(|t| t.description()).collect::<Vec<_>>().join(", ");
        if self.backing_field_in_annotation && !crate::checkers::features::supports(self.ctx.language(), crate::checkers::features::ForbidFieldAnnotationsOnAnnotationParameters) {
            reporter.report(call.source, "WRONG_ANNOTATION_TARGET_WARNING", vec![description.into(), rendered()]);
        } else if let Some(target) = use_site_target {
            // `@all:` has diagnostics of its own.
            if target != AnnotationUseSiteTarget::All {
                reporter.report(call.source, "WRONG_ANNOTATION_TARGET_WITH_USE_SITE_TARGET", vec![description.into(), use_site_target_render_name(target).into(), rendered()]);
                incorrect = true;
            }
        } else {
            report_wrong_target(reporter, call, description, &applicable);
            incorrect = true;
        }
        incorrect
    }

    /// `checkAnnotationUseSiteTarget`: whether the use-site target is inapplicable.
    fn check_use_site_target(
        &self,
        call: &ktrs_sema::hir::Expr,
        target: ktrs_sema::hir::AnnotationUseSiteTarget,
        is_file: bool,
        applicable: &[KotlinTarget],
        reporter: &mut Reporter<'_>,
    ) -> bool {
        use crate::checkers::features::{supports, AnnotationAllUseSiteTarget, ProhibitUseSiteGetTargetAnnotations};
        use ktrs_sema::hir::{AnnotationUseSiteTarget as U, Desugaring, Modifiers, SrcKind};
        if call.source.kind == SrcKind::Desugared(Desugaring::FromUseSiteTarget) {
            return false;
        }
        let ctx = self.ctx;
        let name = use_site_target_render_name(target);
        let property = self.decl.and_then(|d| match &d.kind {
            DeclKind::Property(p) => Some((d, p)),
            _ => None,
        });
        // `annotated.symbol is FirLocalPropertySymbol`.
        let is_local_property = property.is_some_and(|(d, p)| d.modifiers.has(Modifiers::LOCAL) || p.is_catch_parameter || p.is_for_loop_parameter || p.is_destructuring_container && p.is_local);
        // `checkPropertyGetter`.
        let not_a_property = |factory: &'static str, reporter: &mut Reporter<'_>| {
            let report = property.is_none() || is_local_property;
            if report {
                reporter.report(call.source, factory, vec![name.into()]);
            }
            report && factory == "INAPPLICABLE_TARGET_ON_PROPERTY"
        };
        // The property of a backing field declaration.
        let field_property = match self.decl.map(|d| &d.kind) {
            Some(DeclKind::BackingField { .. }) => ctx.containing_declarations.last().and_then(|c| match &c.decl.kind {
                DeclKind::Property(p) => Some((c, p)),
                _ => None,
            }),
            _ => None,
        };
        let rendered = || applicable.iter().map(|t| t.description()).collect::<Vec<_>>().join(", ");
        match target {
            U::Property | U::PropertyGetter => {
                let factory = if supports(ctx.language(), ProhibitUseSiteGetTargetAnnotations) { "INAPPLICABLE_TARGET_ON_PROPERTY" } else { "INAPPLICABLE_TARGET_ON_PROPERTY_WARNING" };
                not_a_property(factory, reporter)
            }
            U::Field => match field_property {
                Some((c, p)) if p.delegate.is_some() && !crate::checkers::targets::has_backing_field(ctx.tree, c.arena, c.decl, crate::checkers::targets::DeclPosition::of(ctx.r, None, c.symbol).is_abstract) => {
                    reporter.report(call.source, "INAPPLICABLE_TARGET_PROPERTY_HAS_NO_BACKING_FIELD", vec![]);
                    true
                }
                _ => false,
            },
            U::PropertyDelegateField => match field_property {
                Some((_, p)) if p.delegate.is_none() => {
                    reporter.report(call.source, "INAPPLICABLE_TARGET_PROPERTY_HAS_NO_DELEGATE", vec![]);
                    true
                }
                _ => false,
            },
            U::PropertySetter | U::SetterParameter => {
                if not_a_property("INAPPLICABLE_TARGET_ON_PROPERTY", reporter) {
                    true
                } else if property.is_some_and(|(_, p)| !p.is_var) {
                    reporter.report(call.source, "INAPPLICABLE_TARGET_PROPERTY_IMMUTABLE", vec![name.into()]);
                    true
                } else {
                    false
                }
            }
            U::ConstructorParameter => match self.decl.map(|d| &d.kind) {
                Some(DeclKind::ValueParameter(p)) => {
                    let in_primary_constructor = ctx.containing_declarations.last().is_some_and(|c| matches!(&c.decl.kind, DeclKind::Constructor(k) if k.is_primary));
                    if !in_primary_constructor {
                        reporter.report(call.source, "INAPPLICABLE_PARAM_TARGET", vec![]);
                        return true;
                    }
                    if p.val_or_var.is_none() {
                        reporter.report(call.source, "REDUNDANT_ANNOTATION_TARGET", vec![name.into()]);
                    }
                    false
                }
                _ => {
                    reporter.report(call.source, "INAPPLICABLE_PARAM_TARGET", vec![]);
                    true
                }
            },
            U::File => {
                if !is_file {
                    reporter.report(call.source, "INAPPLICABLE_FILE_TARGET", vec![]);
                }
                !is_file
            }
            U::Receiver => {
                // `@receiver:` belongs to a receiver type ref, not to a declaration.
                reporter.report(call.source, "WRONG_ANNOTATION_TARGET_WITH_USE_SITE_TARGET", vec!["declaration".into(), name.into(), rendered()]);
                true
            }
            U::All => {
                let parameter = self.decl.and_then(|d| match &d.kind {
                    DeclKind::ValueParameter(p) => Some(p),
                    _ => None,
                });
                if !supports(ctx.language(), AnnotationAllUseSiteTarget) {
                    // Not on a parameter with a property: the property reports it.
                    if parameter.is_some_and(|p| p.val_or_var.is_some()) {
                        return false;
                    }
                    let message = "The feature \"annotation all use site target\" is only available since language version 2.4";
                    reporter.report(call.source, "UNSUPPORTED_FEATURE", vec![message.into()]);
                    return true;
                }
                let inapplicable = |reason: &str, reporter: &mut Reporter<'_>| {
                    reporter.report(call.source, "INAPPLICABLE_ALL_TARGET", vec![reason.into()]);
                    true
                };
                if let Some(p) = parameter {
                    if p.val_or_var.is_some() {
                        return false;
                    }
                    let in_constructor = ctx.containing_declarations.last().is_some_and(|c| matches!(c.decl.kind, DeclKind::Constructor(_)));
                    let reason = if in_constructor { "constructor parameters without corresponding property (consider adding val/var)" } else { "value parameters, only properties are allowed" };
                    inapplicable(reason, reporter)
                } else if let Some((_, p)) = property {
                    if is_local_property {
                        inapplicable("local properties, only member or top-level properties are allowed", reporter)
                    } else if p.delegate.is_some() {
                        inapplicable("delegated properties", reporter)
                    } else if applicable.contains(&KotlinTarget::Field)
                        && p.backing_field.is_some()
                        && self.decl.is_some_and(|d| !crate::checkers::targets::has_backing_field(ctx.tree, self.arena, d, self.is_abstract))
                        && !self.actual.default_targets.iter().chain(&self.actual.can_be_substituted).any(|t| applicable.contains(t))
                    {
                        // The copy `multiplexWithAllUseSiteTarget` adds to the backing field, which
                        // does not exist: checked as the property's, without use-site target.
                        let description = self.actual.default_targets.first().map_or("unidentified target", |t| t.description());
                        report_wrong_target(reporter, call, description, applicable);
                        true
                    } else if !applicable.contains(&KotlinTarget::Property) {
                        // `multiplexWithAllUseSiteTarget` keeps the annotation on the property
                        // only when it was added nowhere else.
                        let added_somewhere = applicable.contains(&KotlinTarget::Field) && p.backing_field.is_some()
                            || applicable.contains(&KotlinTarget::PropertyGetter) && p.getter.is_some()
                            || p.is_var && applicable.contains(&KotlinTarget::ValueParameter) && p.setter.is_some()
                            || applicable.contains(&KotlinTarget::ValueParameter) && p.from_parameter.is_some();
                        if added_somewhere {
                            return false;
                        }
                        reporter.report(call.source, "WRONG_ANNOTATION_TARGET_WITH_USE_SITE_TARGET", vec!["property".into(), name.into(), rendered()]);
                        true
                    } else {
                        false
                    }
                } else {
                    inapplicable("elements other than properties", reporter)
                }
            }
        }
    }
}

/// `checkDeprecatedCalls` for the `@DeprecatedSinceKotlin` of an annotation container.
fn check_deprecated_since_kotlin(ctx: &CheckerContext<'_>, arena: Arena<'_>, annotations: &[ktrs_sema::hir::ExprId], reporter: &mut Reporter<'_>) {
    let ids = standard_class_ids();
    let of_class = |class: ktrs_sema::name::ClassId| {
        annotations.iter().copied().filter(|&a| annotation_class(ctx, arena, a).is_some_and(|t| fully_expanded(ctx, t).class_id() == Some(class))).last()
    };
    let Some(since_kotlin) = of_class(ids.annotations.deprecated_since_kotlin) else { return };
    let source = arena.expr(since_kotlin).source;
    if ctx.file.package.as_string().split('.').next() != Some("kotlin") {
        reporter.report(source, "DEPRECATED_SINCE_KOTLIN_OUTSIDE_KOTLIN_SUBPACKAGE", vec![]);
    }
    match of_class(ids.annotations.deprecated) {
        None => reporter.report(source, "DEPRECATED_SINCE_KOTLIN_WITHOUT_DEPRECATED", vec![]),
        Some(deprecated) => {
            // `argumentMapping.mapping.keys`: `level` is the third parameter of `Deprecated`.
            let ExprKind::AnnotationCall { arguments, .. } = &arena.expr(deprecated).kind else { return };
            let has_level = arguments.iter().enumerate().any(|(i, a)| match &a.kind {
                ktrs_sema::hir::ArgumentKind::Named(n) | ktrs_sema::hir::ArgumentKind::NamedSpread(n) => n.as_str() == "level",
                ktrs_sema::hir::ArgumentKind::Positional => i == 2 && arguments[..i].iter().all(|x| x.kind == ktrs_sema::hir::ArgumentKind::Positional),
                _ => false,
            });
            if has_level {
                reporter.report(source, "DEPRECATED_SINCE_KOTLIN_WITH_DEPRECATED_LEVEL", vec![]);
            }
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
        let mut ty = if expand { fully_expanded(ctx, ty) } else { ty };
        // Cone types are equal whatever their abbreviation.
        if expand && ty.attrs().abbreviation.is_some() {
            let mut attrs = ty.attrs().clone();
            attrs.abbreviation = None;
            ty = ty.with_attrs(attrs);
        }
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
pub(crate) fn is_repeatable(ctx: &CheckerContext<'_>, ty: ktrs_sema::types::TypeId) -> bool {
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
    // The desugared assignment of `x += y` shares the annotations of its operator call.
    if let ExprKind::Assignment { lvalue, .. } = e.expr.kind {
        if matches!(e.arena.expr(lvalue).kind, ExprKind::DesugaredAssignmentValueReference { .. }) {
            return;
        }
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
        // `else if (useSiteTarget != null)`: when the target check passes or is skipped.
        let use_site_on_expression = |reporter: &mut Reporter<'_>| {
            if use_site_target.is_some() {
                reporter.report_deprecation(call.source, "ANNOTATION_WITH_USE_SITE_TARGET_ON_EXPRESSION", vec![], ctx.language());
            }
        };
        if in_real_block {
            use_site_on_expression(reporter);
            continue;
        }
        let Some(applicable) = allowed_targets_of_call(ctx, e.arena, a) else {
            use_site_on_expression(reporter);
            continue;
        };
        // The annotations of an object literal are those of the anonymous object
        // (`T_OBJECT_LITERAL`).
        if matches!(e.expr.kind, ExprKind::AnonymousObject(_)) {
            let actual = crate::checkers::targets::lists::object_literal();
            let fits = |targets: &[KotlinTarget]| targets.iter().any(|t| applicable.contains(t));
            if !fits(&actual.default_targets) && !fits(&actual.can_be_substituted) {
                report_wrong_target(reporter, call, actual.default_targets.first().map_or("unidentified target", |t| t.description()), &applicable);
            }
            continue;
        }
        if !applicable.contains(&KotlinTarget::Expression) {
            report_wrong_target(reporter, call, KotlinTarget::Expression.description(), &applicable);
        } else {
            use_site_on_expression(reporter);
        }
    }
    // `ForbidAliasedRepeatedAnnotationsOnExpressionsInMultiplatform` only matters where type refs
    // stay unexpanded (`expect` aliases): a resolved type ref is the expanded type, and its
    // abbreviation does not take part in the comparison.
    check_repeated_annotations(ctx, e.arena, &checked, true, reporter);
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
