//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/{FirSupertypesChecker,FirPrimaryConstructorSuperTypeChecker,
//! FirSealedSupertypeChecker,FirDelegateFieldTypeMismatchChecker}.kt, syntax/FirDelegationInInterfaceSyntaxChecker.kt and
//! checkers.jvm/.../FirJvmPrimaryConstructorSuperTypeCheckerPlatformComponent.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust; the resolved types of the super type refs
//! come from the class symbol. Not ported: `checkInconsistentTypeParameters`
//! (INCONSISTENT_TYPE_PARAMETER_VALUES), DYNAMIC_SUPERTYPE (no `dynamic` on the JVM).

use ktrs_sema::hir::{ClassDecl, ClassKind, DeclKind, DeclOrigin, Desugaring, ExprKind, Modality, Modifiers, Source, Src, SrcKind, TypeProjectionRef, TypeRef, TypeRefId, TypeRefKind};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, ClassLikeKind, ClassSymbol};
use ktrs_sema::types::{attr_flags, Projection, TypeId};
use ktrs_syntax::{NodeId, SyntaxKind as K};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::expression::type_mismatch::code_root;
use crate::checkers::features;
use crate::checkers::helpers::{fully_expanded, is_effectively_expect, is_effectively_external};

/// The class of a check on `FirClass` and the resolved types of its super type refs (one per
/// ref).
fn class_and_supertypes<'a>(d: &DeclNode<'a>) -> Option<(&'a ClassDecl, &'static [TypeId])> {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return None };
    let types = d.class()?.data().supertypes.get().filter(|ts| ts.len() == k.super_types.len())?;
    Some((k, types))
}

/// `ConeKotlinType.toRegularClassSymbol(session)` of a fully expanded type.
pub(crate) fn regular_class(ctx: &CheckerContext<'_>, expanded: TypeId) -> Option<ClassSymbol> {
    let class = ctx.r.class_like(ctx.session, expanded.lower_bound_if_flexible().class_id()?)?;
    matches!(class.data().like, ClassLikeKind::Class(_)).then_some(class)
}

/// `ConeKotlinType.isTypealiasToAny`.
fn is_typealias_to_any(expanded: TypeId) -> bool {
    expanded.attrs().abbreviation.is_some() && !expanded.is_marked_nullable() && expanded.class_id() == Some(standard_class_ids().any)
}

fn is_conflicting_or_not_invariant(p: &Projection) -> bool {
    !matches!(p, Projection::Invariant(_))
}

/// `FirSupertypesChecker`.
pub fn supertypes_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if !d.decl.source.is_real() {
        return;
    }
    let Some((k, types)) = class_and_supertypes(d) else { return };
    let is_interface = k.class_kind == ClassKind::Interface;
    let mut super_class_symbols: smallvec::SmallVec<[ClassSymbol; 4]> = smallvec::SmallVec::new();
    let mut class_appeared = false;
    for (&r, &ty) in k.super_types.iter().zip(types) {
        let type_ref = d.arena.type_ref(r);
        let source = type_ref.source;
        // Implicit super types like `Enum` or `Any`.
        if source.node.is_none() || source.kind == SrcKind::Desugared(Desugaring::EnumSuperTypeRef) {
            continue;
        }
        check_annotation_on_superclass(d, type_ref, reporter);
        check_named_function_type_parameter(ctx, type_ref, reporter);
        // An error type has no symbol, nullability or arguments (it is reported where it was
        // resolved).
        if ty.is_error() {
            continue;
        }
        let expanded = fully_expanded(ctx, ty);
        let original = expanded.attrs().abbreviation.unwrap_or(expanded);
        if original.is_marked_nullable() {
            reporter.report(source, "NULLABLE_SUPERTYPE", vec![]);
        } else if expanded.is_marked_nullable() {
            reporter.report_deprecation(source, "NULLABLE_SUPERTYPE_THROUGH_TYPEALIAS", vec![], ctx.language());
        }
        let attrs = expanded.attrs();
        if (attrs.flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0 || attrs.context_function_type_params > 0) && !features::supports(ctx.language(), features::FunctionalTypeWithExtensionAsSupertype) {
            reporter.report(source, "SUPERTYPE_IS_EXTENSION_OR_CONTEXT_FUNCTION_TYPE", vec![]);
        }
        // The exemption of type aliases to `Any` (an `expect` interface actualized to `Any`)
        // is not in the released 2.4 compiler. The settings are asked last: a settings-dependent
        // answer keeps the file's checker run from being reused by the lint view.
        let supertype_is_not_typealias_to_any = !is_typealias_to_any(expanded) || ctx.settings.compiler_before(2, 5);
        if let Some(symbol) = regular_class(ctx, expanded) {
            if super_class_symbols.contains(&symbol) {
                reporter.report(source, "SUPERTYPE_APPEARS_TWICE", vec![]);
            } else {
                super_class_symbols.push(symbol);
            }
            let kind = ctx.r.class_kind(symbol);
            if kind != Some(ClassKind::Interface) {
                if class_appeared {
                    if supertype_is_not_typealias_to_any {
                        reporter.report(source, "MANY_CLASSES_IN_SUPERTYPE_LIST", vec![]);
                    }
                } else if supertype_is_not_typealias_to_any {
                    class_appeared = true;
                }
                if is_interface && supertype_is_not_typealias_to_any {
                    reporter.report(source, "INTERFACE_WITH_SUPERCLASS", vec![]);
                }
            }
            let is_object = kind == Some(ClassKind::Object);
            if !is_object && ctx.r.class_status(symbol).modality == Modality::Final {
                reporter.report(source, "FINAL_SUPERTYPE", vec![]);
            }
            if is_object {
                reporter.report(source, "SINGLETON_IN_SUPERTYPE", vec![]);
            }
            // `checkClassCannotBeExtendedDirectly`
            if symbol.class_id() == standard_class_ids().enum_ {
                reporter.report(source, "CLASS_CANNOT_BE_EXTENDED_DIRECTLY", vec![crate::checkers::symbol_renderer::class(ctx.r, ctx.session, symbol)]);
            }
        }
        if !check_projection_in_immediate_argument_to_supertype(d, original, type_ref, reporter) {
            // `checkSupertypeOnTypeAliasWithTypeProjection`
            if expanded.attrs().abbreviation.is_some() && expanded.type_arguments().iter().any(is_conflicting_or_not_invariant) {
                reporter.report_deprecation(source, "CONSTRUCTOR_OR_SUPERTYPE_ON_TYPEALIAS_WITH_TYPE_PROJECTION", vec![], ctx.language());
            }
        }
    }
    check_delegation_not_to_interface(ctx, d, k, types, reporter);
    check_delegation_without_primary_constructor(d, k, reporter);
    if k.super_types.len() > 1 {
        if let Some(class) = d.class() {
            super::inconsistent_type_parameters::check_inconsistent_type_parameters(ctx, &[(None, class)], d.decl.source, true, reporter);
        }
    }
}

/// `checkAnnotationOnSuperclass`: without a use-site target it can be a valid type annotation.
fn check_annotation_on_superclass(d: &DeclNode<'_>, type_ref: &TypeRef, reporter: &mut Reporter<'_>) {
    for &a in &type_ref.annotations {
        let annotation = d.arena.expr(a);
        if matches!(annotation.kind, ExprKind::AnnotationCall { use_site_target: Some(_), .. }) {
            reporter.report(annotation.source, "ANNOTATION_ON_SUPERCLASS_ERROR", vec![]);
        }
    }
}

/// `checkNamedFunctionTypeParameter`, on the parameter's name identifier
/// (`findSourceForParameterName`).
fn check_named_function_type_parameter(ctx: &CheckerContext<'_>, type_ref: &TypeRef, reporter: &mut Reporter<'_>) {
    let TypeRefKind::Function { parameters, .. } = &type_ref.kind else { return };
    for parameter in parameters {
        let Some(name) = parameter.name else { continue };
        if parameter.source.node.is_none() {
            continue;
        }
        let node = NodeId(parameter.source.node.0);
        let Some(identifier) = ctx.tree.children(node).find(|&n| ctx.tree.kind(n) == K::IDENTIFIER && ctx.tree.node_text(n) == name.as_str()) else { continue };
        reporter.report(Source::real(Src(identifier.0)), "UNSUPPORTED", vec!["Named parameter in function type as supertype is unsupported.".into()]);
    }
}

/// `extractArgumentsTypeRefAndSource(typeRef)`: the sources of the written type arguments, in
/// the order of the type's arguments (`None` for refs that are neither user nor function types).
fn argument_sources(d: &DeclNode<'_>, type_ref: &TypeRef) -> Option<Vec<Source>> {
    let mut out = Vec::new();
    match &type_ref.kind {
        TypeRefKind::User { qualifier, .. } => {
            for part in qualifier.iter().rev() {
                for argument in &part.type_arguments {
                    out.push(match argument {
                        TypeProjectionRef::Star(s) | TypeProjectionRef::Invariant(_, s) | TypeProjectionRef::In(_, s) | TypeProjectionRef::Out(_, s) | TypeProjectionRef::Placeholder(s) => *s,
                    });
                }
            }
        }
        TypeRefKind::Function { receiver, context_parameters, parameters, return_type, .. } => {
            let source = |t: TypeRefId| d.arena.type_ref(t).source;
            out.extend(context_parameters.iter().map(|&t| source(t)));
            out.extend(receiver.iter().map(|&t| source(t)));
            out.extend(parameters.iter().map(|p| source(p.type_ref)));
            out.push(source(*return_type));
        }
        _ => return None,
    }
    Some(out)
}

/// `checkProjectionInImmediateArgumentToSupertype`.
fn check_projection_in_immediate_argument_to_supertype(d: &DeclNode<'_>, original: TypeId, type_ref: &TypeRef, reporter: &mut Reporter<'_>) -> bool {
    if original.type_arguments().iter().all(|p| !is_conflicting_or_not_invariant(p)) {
        return false;
    }
    let Some(sources) = argument_sources(d, type_ref) else { return false };
    let mut result = false;
    for (index, argument) in original.type_arguments().iter().enumerate() {
        if is_conflicting_or_not_invariant(argument) {
            let Some(&argument_source) = sources.get(index) else { continue };
            reporter.report(if argument_source.node.is_none() { type_ref.source } else { argument_source }, "PROJECTION_IN_IMMEDIATE_ARGUMENT_TO_SUPERTYPE", vec![]);
            result = true;
        }
    }
    result
}

/// `checkDelegationNotToInterface`: the type of a delegate field is the super type it delegates.
fn check_delegation_not_to_interface(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, k: &ClassDecl, types: &[TypeId], reporter: &mut Reporter<'_>) {
    for &(index, field) in &k.delegate_fields {
        let DeclKind::Field { type_ref, .. } = &d.arena.decl(field).kind else { continue };
        let Some(&ty) = types.get(index as usize) else { continue };
        if ty.is_error() {
            continue;
        }
        if regular_class(ctx, fully_expanded(ctx, ty)).is_some_and(|c| ctx.r.class_kind(c) != Some(ClassKind::Interface)) {
            reporter.report(d.arena.type_ref(*type_ref).source, "DELEGATION_NOT_TO_INTERFACE", vec![]);
        }
    }
}

/// `checkDelegationWithoutPrimaryConstructor`.
fn check_delegation_without_primary_constructor(d: &DeclNode<'_>, k: &ClassDecl, reporter: &mut Reporter<'_>) {
    if k.delegate_fields.is_empty() || k.class_kind == ClassKind::Interface || d.decl.modifiers.has(Modifiers::EXPECT) {
        return;
    }
    if primary_constructor(d, k).is_some() {
        return;
    }
    for &(_, field) in &k.delegate_fields {
        let field = d.arena.decl(field);
        if field.origin == DeclOrigin::DelegateField {
            reporter.report(field.source, "UNSUPPORTED", vec!["Delegation without primary constructor is unsupported.".into()]);
        }
    }
}

/// `primaryConstructorIfAny` (an error primary constructor included).
pub(crate) fn primary_constructor<'a>(d: &DeclNode<'a>, k: &ClassDecl) -> Option<&'a ktrs_sema::hir::ConstructorDecl> {
    k.declarations.iter().find_map(|&id| match &d.arena.decl(id).kind {
        DeclKind::Constructor(c) if c.is_primary => Some(c),
        _ => None,
    })
}

/// `SourceNavigator.isInConstructorCallee`.
fn is_in_constructor_callee(ctx: &CheckerContext<'_>, source: Source) -> bool {
    !source.node.is_none() && ctx.tree.parent(NodeId(source.node.0)).is_some_and(|p| ctx.tree.kind(p) == K::CONSTRUCTOR_CALLEE)
}

/// `FirPrimaryConstructorSuperTypeChecker`.
pub fn primary_constructor_super_type_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    let report_initialized = |factory: &'static str, reporter: &mut Reporter<'_>| {
        for &r in &k.super_types {
            let source = d.arena.type_ref(r).source;
            if is_in_constructor_callee(ctx, source) {
                reporter.report(source, factory, vec![]);
            }
        }
    };
    if k.class_kind == ClassKind::Interface {
        report_initialized("SUPERTYPE_INITIALIZED_IN_INTERFACE", reporter);
        return;
    }
    if k.class_kind == ClassKind::EnumEntry {
        return;
    }
    match primary_constructor(d, k) {
        Some(primary) if !primary.is_error => check_super_type_not_initialized(ctx, d, primary, reporter),
        _ => report_initialized("SUPERTYPE_INITIALIZED_WITHOUT_PRIMARY_CONSTRUCTOR", reporter),
    }
}

/// `checkSuperTypeNotInitialized`: `class B : A` where `A` is a class. The implicit super call
/// was resolved against the first supertype that is a class
/// (`transformDelegatedConstructorCall`); its constructed type ref has that super type ref's
/// source.
fn check_super_type_not_initialized(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, primary: &ktrs_sema::hir::ConstructorDecl, reporter: &mut Reporter<'_>) {
    let Some(call) = primary.delegated_call.and_then(|code| code_root(ctx, d.arena, code)) else { return };
    let ExprKind::DelegatedConstructorCall { constructed_type, .. } = &call.expr.kind else { return };
    let constructed = call.arena.type_ref(*constructed_type);
    // No need to check the implicit call to the constructor of `kotlin.Any`.
    if matches!(constructed.kind, TypeRefKind::ImplicitBuiltin(_)) {
        return;
    }
    let Some(constructed_type) = constructed.ty.filter(|t| !t.is_error()) else { return };
    let expanded = fully_expanded(ctx, constructed_type);
    let Some(super_class) = regular_class(ctx, expanded) else { return };
    // Subclassing a singleton is reported as SINGLETON_IN_SUPERTYPE.
    if matches!(ctx.r.class_kind(super_class), Some(ClassKind::Object | ClassKind::EnumEntry)) {
        return;
    }
    if is_effectively_expect(ctx, d) || is_effectively_external(ctx, d) {
        return;
    }
    let call_source = call.expr.source;
    if call_source.node.is_none() || call_source.is_real() {
        return;
    }
    // `FirJvmPrimaryConstructorSuperTypeCheckerPlatformComponent`.
    let ids = standard_class_ids();
    if super_class.class_id() == ids.enum_ || super_class.class_id().as_fq_name().as_string() == "java.lang.Record" {
        return;
    }
    if ctx.tree.kind(NodeId(call_source.node.0)) != K::SUPER_TYPE_CALL_ENTRY {
        // An `expect` interface actualized to `Any` may be used without calling a constructor.
        // (Not in the released 2.4 compiler.)
        let allow_using_class_type_as_interface = !ctx.settings.compiler_before(2, 5)
            && !expanded.is_marked_nullable()
            && expanded.class_id() == Some(ids.any)
            && d.class().and_then(|s| s.data().supertypes.get()).is_some_and(|ts| ts.iter().any(|t| !t.is_error() && is_typealias_to_any(fully_expanded(ctx, *t))));
        if !allow_using_class_type_as_interface {
            reporter.report(constructed.source, "SUPERTYPE_NOT_INITIALIZED", vec![]);
        }
    }
}

/// `FirSealedSupertypeChecker`.
pub fn sealed_supertype_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let Some((k, types)) = class_and_supertypes(d) else { return };
    let is_anonymous_object = matches!(d.decl.kind, DeclKind::AnonymousObject(_));
    let is_local = k.is_local || is_anonymous_object;
    for (&r, &ty) in k.super_types.iter().zip(types) {
        if ty.is_error() {
            continue;
        }
        let Some(super_class) = regular_class(ctx, fully_expanded(ctx, ty)) else { continue };
        if super_class.class_id().is_local() {
            continue;
        }
        let status = ctx.r.class_status(super_class);
        if status.modality != Modality::Sealed {
            continue;
        }
        let source = d.arena.type_ref(r).source;
        if is_local {
            // `checkLocalDeclaration`
            let declaration_type = if is_anonymous_object { "Anonymous object" } else { "Local class" };
            // `CommonRenderers.CLASS_KIND`
            let class_kind = match ctx.r.class_kind(super_class) {
                Some(ClassKind::Interface) => "interface",
                Some(ClassKind::EnumClass) => "enum class",
                Some(ClassKind::EnumEntry) => "enum entry",
                Some(ClassKind::AnnotationClass) => "annotation class",
                Some(ClassKind::Object) => "object",
                Some(ClassKind::Class) | None => "class",
            };
            reporter.report(source, "SEALED_SUPERTYPE_IN_LOCAL_CLASS", vec![declaration_type.into(), class_kind.into()]);
            return;
        }
        // `checkGlobalDeclaration`
        if super_class.data().origin.is_java() {
            reporter.report(source, "CLASS_INHERITS_JAVA_SEALED_CLASS", vec![]);
            continue;
        }
        if super_class.class_id().package() != k.class_id.package() {
            reporter.report(source, "SEALED_INHERITOR_IN_DIFFERENT_PACKAGE", vec![]);
        }
        if super_class.data().origin.session() != Some(ctx.session) && !status.has(sf::EXPECT) {
            reporter.report(source, "SEALED_INHERITOR_IN_DIFFERENT_MODULE", vec![]);
        }
    }
}

/// `FirDelegationInInterfaceSyntaxChecker`.
pub fn delegation_in_interface_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Class(k) = &d.decl.kind else { return };
    if k.class_kind != ClassKind::Interface {
        return;
    }
    for &r in &k.super_types {
        let source = d.arena.type_ref(r).source;
        if !source.node.is_none() && ctx.tree.parent(NodeId(source.node.0)).is_some_and(|p| ctx.tree.kind(p) == K::DELEGATED_SUPER_TYPE_ENTRY) {
            reporter.report(source, "DELEGATION_IN_INTERFACE", vec![]);
        }
    }
}

/// `FirDelegateFieldTypeMismatchChecker`: the delegate expression of `: I by e` is not a subtype
/// of the super type it delegates (error types equal to anything; calls whose reference is an
/// error are reported by the error node collector).
pub fn delegate_field_type_mismatch_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_sema::hir::Reference;
    let Some((k, types)) = class_and_supertypes(d) else { return };
    for &(index, field) in &k.delegate_fields {
        let Some(&supertype) = types.get(index as usize) else { continue };
        let DeclKind::Field { initializer, .. } = &d.arena.decl(field).kind else { continue };
        let Some(root) = code_root(ctx, d.arena, *initializer) else { continue };
        if let ExprKind::Call { callee: Reference::Error { .. } | Reference::ResolvedError(_) | Reference::ConeError { .. }, .. } = &root.expr.kind {
            continue;
        }
        let Some(actual) = root.ty() else { continue };
        if crate::checkers::helpers::is_subtype_of(ctx, actual, supertype) {
            continue;
        }
        let [expected_text, actual_text] = crate::checkers::renderers::render_types([supertype, actual]);
        reporter.report(root.expr.source, "TYPE_MISMATCH", vec![expected_text, actual_text, "false".into()]);
    }
}
