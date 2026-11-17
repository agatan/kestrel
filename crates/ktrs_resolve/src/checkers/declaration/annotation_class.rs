//! FirAnnotationClassDeclarationChecker.
//!
//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/
//! checkers/declaration/FirAnnotationClassDeclarationChecker.kt, `canBeEvaluated` of
//! FirHelpers.kt and `getRetention` of FirAnnotationUtils.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust; ANNOTATION_PARAMETER_DEFAULT_VALUE_MUST_BE_CONSTANT runs as a
//! value parameter checker of the primary constructor parameters (the upstream checker
//! iterates them from the class). The cycle check follows only source annotation classes: a
//! binary or Java annotation cannot refer back to a class being compiled.

use ktrs_sema::hir::{ClassKind, DeclKind, DeclOrigin, Desugaring, SrcKind};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, ConstValue, Origin};
use ktrs_sema::types::{Projection, TypeId};

use crate::calls::symbol_utils::{class_kind, signature};
use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::declaration::annotation_target::{annotation_class, class_allowed_targets};
use crate::checkers::declaration::supertypes::regular_class;
use crate::checkers::helpers::fully_expanded;
use crate::checkers::targets::KotlinTarget;
use crate::checkers::evaluator::{evaluate_expression, Evaluation, Failure};
use crate::checkers::expression::type_mismatch::code_root;

/// The default value of an annotation class parameter must be a constant.
pub fn annotation_parameter_default_value_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::ValueParameter(p) = &d.decl.kind else { return };
    let Some(default) = p.default_value else { return };
    let [.., class, constructor] = ctx.containing_declarations.as_slice() else { return };
    let DeclKind::Constructor(c) = &constructor.decl.kind else { return };
    let DeclKind::Class(k) = &class.decl.kind else { return };
    if !c.is_primary || k.class_kind != ClassKind::AnnotationClass {
        return;
    }
    let Some(root) = code_root(ctx, d.arena, default) else { return };
    // `canBeEvaluated`: evaluated, or a resolution error (reported elsewhere).
    if let Some(Evaluation::NotEvaluated(f, _)) = evaluate_expression(ctx, root) {
        if f != Failure::ResolutionError {
            reporter.report(root.expr.source, "ANNOTATION_PARAMETER_DEFAULT_VALUE_MUST_BE_CONSTANT", vec![]);
        }
    }
}

/// `FirAnnotationClassDeclarationChecker` (except the default values, see above).
pub fn annotation_class_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    if k.class_kind != ClassKind::AnnotationClass {
        return;
    }
    if k.is_local {
        reporter.report(d.decl.source, "LOCAL_ANNOTATION_CLASS_ERROR", vec![]);
    }
    if k.super_types.len() != 1 {
        reporter.report(d.decl.source, "SUPERTYPES_FOR_ANNOTATION_CLASS", vec![]);
    }
    for &m in &k.declarations {
        check_annotation_class_member(ctx, d, m, reporter);
    }
    if let Some(class) = d.class() {
        let retention_call = declaration_annotation(ctx, d, standard_class_ids().annotations.retention);
        let defaults = || KotlinTarget::ALL.into_iter().filter(|t| t.is_default()).collect();
        if retention(class) != Some("SOURCE") && class_allowed_targets(class, defaults).contains(&KotlinTarget::Expression) {
            let source = retention_call.or_else(|| declaration_annotation(ctx, d, standard_class_ids().annotations.target)).unwrap_or(d.decl.source);
            reporter.report(source, "RESTRICTED_RETENTION_FOR_EXPRESSION_ANNOTATION_ERROR", vec![]);
        }
        check_cycles_in_parameters(ctx, d, class, reporter);
    }
}

/// The source of the declaration's annotation of class `class_id` (`getAnnotationByClassId`).
fn declaration_annotation(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, class_id: ktrs_sema::name::ClassId) -> Option<ktrs_sema::hir::Source> {
    d.decl.annotations.iter().find_map(|&a| {
        let ty = annotation_class(ctx, d.arena, a)?;
        (fully_expanded(ctx, ty).class_id() == Some(class_id)).then(|| d.arena.expr(a).source)
    })
}

/// `FirRegularClass.getRetention()` by the name of the `AnnotationRetention` entry (`None`:
/// the default `RUNTIME`).
pub(crate) fn retention(class: ClassSymbol) -> Option<&'static str> {
    let ids = standard_class_ids();
    let a = class.data().annotations.get()?.iter().find(|a| a.class_id == ids.annotations.retention)?;
    match a.arguments.iter().find(|(n, _)| n.as_str() == "value").map(|(_, v)| v) {
        Some(ConstValue::Enum(c, entry)) if c.as_string() == "kotlin/annotation/AnnotationRetention" => {
            ["SOURCE", "BINARY", "RUNTIME"].into_iter().find(|n| *n == entry.as_str())
        }
        _ => None,
    }
}

/// `checkAnnotationClassMember`.
fn check_annotation_class_member(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, m: ktrs_sema::hir::DeclId, reporter: &mut Reporter<'_>) {
    let member = d.arena.decl(m);
    match &member.kind {
        DeclKind::Constructor(c) if c.is_primary => {
            let constructor = match ctx.symbol_of(d.arena, m) {
                Some(Sym::Callable(c)) => Some(c),
                _ => None,
            };
            let parameters = constructor.map(|c| &signature(c).value_parameters);
            for (i, &p) in c.value_parameters.iter().enumerate() {
                let decl = d.arena.decl(p);
                let DeclKind::ValueParameter(vp) = &decl.kind else { continue };
                if !decl.source.is_real() {
                    continue;
                }
                match vp.val_or_var {
                    None => reporter.report(decl.source, "MISSING_VAL_ON_ANNOTATION_PARAMETER", vec![]),
                    Some(true) => reporter.report(decl.source, "VAR_ANNOTATION_PARAMETER", vec![]),
                    Some(false) => {}
                }
                let Some(ty) = parameters.and_then(|ps| ps.get(i)).map(|p| p.ty) else { continue };
                let type_source = d.arena.type_ref(vp.type_ref).source;
                check_parameter_type(ctx, ty, vp.is_vararg, type_source, reporter);
            }
        }
        // Nested annotation classes are allowed in 1.3+.
        DeclKind::Class(_) => {}
        // Constructor properties.
        DeclKind::Property(_) if member.source.kind == SrcKind::Desugared(Desugaring::PropertyFromParameter) => {}
        // Synthetic functions; delegate fields (`T by a`) are not members in FIR
        // (`delegateFieldsMap`).
        _ if member.origin != DeclOrigin::Source => {}
        _ => reporter.report(member.source, "ANNOTATION_CLASS_MEMBER", vec![]),
    }
}

/// The type checks of a primary constructor parameter.
fn check_parameter_type(ctx: &CheckerContext<'_>, ty: TypeId, is_vararg: bool, source: ktrs_sema::hir::Source, reporter: &mut Reporter<'_>) {
    let ids = standard_class_ids();
    let t = fully_expanded(ctx, ty);
    if t.is_error() {
        // Error types already have diagnostics which are reported elsewhere.
        return;
    }
    let class_id = t.class_id();
    if t.is_marked_nullable() {
        reporter.report(source, "NULLABLE_TYPE_OF_ANNOTATION_MEMBER", vec![]);
        return;
    }
    let Some(class_id) = class_id else {
        reporter.report(source, "INVALID_TYPE_OF_ANNOTATION_MEMBER", vec![]);
        return;
    };
    let allowed = ids.primitive_types.contains(&class_id)
        || ids.unsigned_types.contains(&class_id)
        || class_id == ids.kclass
        || class_id == ids.string
        || ids.primitive_array_type_by_element_type.values().any(|a| *a == class_id)
        || ids.unsigned_array_type_by_element_type.values().any(|a| *a == class_id);
    if allowed {
        return;
    }
    if class_id == ids.array {
        if !is_allowed_array(ctx, t) {
            reporter.report(source, "INVALID_TYPE_OF_ANNOTATION_MEMBER", vec![]);
        } else if !is_vararg && !matches!(t.type_arguments().first(), Some(Projection::Invariant(_))) {
            reporter.report_deprecation(source, "PROJECTION_IN_TYPE_OF_ANNOTATION_MEMBER", vec![], ctx.language());
        }
        return;
    }
    if !is_allowed_class_kind(ctx, t) {
        reporter.report(source, "INVALID_TYPE_OF_ANNOTATION_MEMBER", vec![]);
    }
}

/// `isAllowedClassKind`: an annotation or enum class.
fn is_allowed_class_kind(ctx: &CheckerContext<'_>, expanded: TypeId) -> bool {
    regular_class(ctx, expanded).and_then(class_kind).is_some_and(|k| matches!(k, ClassKind::AnnotationClass | ClassKind::EnumClass))
}

/// `isAllowedArray`.
fn is_allowed_array(ctx: &CheckerContext<'_>, t: TypeId) -> bool {
    let ids = standard_class_ids();
    let [argument] = t.type_arguments() else { return false };
    let Some(element) = argument.type_or_none() else { return false };
    let element = fully_expanded(ctx, element);
    if element.is_marked_nullable() {
        return false;
    }
    let class_id = element.class_id();
    class_id == Some(ids.kclass) || class_id == Some(ids.string) || is_allowed_class_kind(ctx, element)
}

/// `checkCyclesInParameters`.
fn check_cycles_in_parameters(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, annotation: ClassSymbol, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    let Some((constructor_decl, constructor)) = k.declarations.iter().find_map(|&m| match &d.arena.decl(m).kind {
        DeclKind::Constructor(c) if c.is_primary => match ctx.symbol_of(d.arena, m) {
            Some(Sym::Callable(s)) => Some((c, s)),
            _ => None,
        },
        _ => None,
    }) else {
        return;
    };
    let mut checker = CycleChecker { ctx, target: annotation, visited: vec![annotation], with_cycle: vec![annotation] };
    let parameters = &signature(constructor).value_parameters;
    for (i, &p) in constructor_decl.value_parameters.iter().enumerate() {
        let Some(parameter) = parameters.get(i) else { continue };
        if checker.parameter_has_cycle(annotation, parameter) {
            reporter.report(d.arena.decl(p).source, "CYCLE_IN_ANNOTATION_PARAMETER_ERROR", vec![]);
        }
    }
}

/// `CycleChecker`.
struct CycleChecker<'c, 'a> {
    ctx: &'c CheckerContext<'a>,
    target: ClassSymbol,
    visited: Vec<ClassSymbol>,
    with_cycle: Vec<ClassSymbol>,
}

impl CycleChecker<'_, '_> {
    fn annotation_has_cycle(&mut self, annotation: ClassSymbol) -> bool {
        let Some(constructor) = source_primary_constructor(self.ctx, annotation) else { return false };
        signature(constructor).value_parameters.iter().any(|p| self.parameter_has_cycle(annotation, p))
    }

    fn parameter_has_cycle(&mut self, owned: ClassSymbol, parameter: &ktrs_sema::symbols::ValueParam) -> bool {
        let ids = standard_class_ids();
        let t = fully_expanded(self.ctx, parameter.ty);
        if parameter.vararg_element.is_some() || t.class_id() == Some(ids.array) {
            return false;
        }
        if !t.type_arguments().is_empty() {
            if t.class_id() == Some(ids.kclass) {
                return false;
            }
            let arguments: Vec<TypeId> = t.type_arguments().iter().filter_map(|a| a.type_or_none()).collect();
            return arguments.into_iter().any(|a| self.type_has_cycle(owned, a));
        }
        self.type_has_cycle(owned, t)
    }

    fn type_has_cycle(&mut self, owned: ClassSymbol, t: TypeId) -> bool {
        let Some(referenced) = regular_class(self.ctx, fully_expanded(self.ctx, t)).filter(|c| class_kind(*c) == Some(ClassKind::AnnotationClass)) else { return false };
        if self.visited.contains(&referenced) {
            let has = self.with_cycle.contains(&referenced);
            if has && !self.with_cycle.contains(&owned) {
                self.with_cycle.push(owned);
            }
            return has;
        }
        self.visited.push(referenced);
        if referenced == self.target {
            if !self.with_cycle.contains(&owned) {
                self.with_cycle.push(owned);
            }
            return true;
        }
        self.annotation_has_cycle(referenced)
    }
}

/// The primary constructor of a source class (`primaryConstructorIfAny`; binary and Java
/// annotations cannot form a cycle with a source one).
fn source_primary_constructor(ctx: &CheckerContext<'_>, class: ClassSymbol) -> Option<CallableSymbol> {
    let members = class.data().members.get()?;
    members.constructors.iter().copied().find(|c| match c.data().origin {
        Origin::Source { file, decl, .. } => matches!(&ctx.r.hir_file(file).decl(decl).kind, DeclKind::Constructor(k) if k.is_primary),
        _ => false,
    })
}
