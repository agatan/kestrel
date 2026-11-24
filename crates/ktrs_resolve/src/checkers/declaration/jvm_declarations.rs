//! FirSynchronizedAnnotationChecker, FirOverloadsChecker, FirJvmNameChecker, FirUpperBoundsChecker
//! and FirJvmExternalDeclarationChecker.
//!
//! Port of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/analysis/jvm/checkers/
//! declaration/{FirSynchronizedAnnotationChecker,FirOverloadsChecker,FirJvmNameChecker,
//! FirUpperBoundsChecker,FirJvmExternalDeclarationChecker}.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. FIR moves `@get:`/`@set:` annotations to the accessors; here they
//! are checked on the accessor symbols when the property is visited. Not ported: multiplatform
//! `actual` functions of `@JvmOverloads`.

use ktrs_sema::hir::{AnnotationUseSiteTarget as U, ClassKind, DeclKind, ExprId, ExprKind, LiteralValue, Modality, SrcKind, Visibility};
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{status_flags as sf, CallableSymbol, ClassSymbol, Status};
use ktrs_sema::types::TypeKind;

use crate::checkers::context::{Arena, CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::declaration::jvm_annotations::find_annotation;
use crate::checkers::helpers::fully_expanded;

/// What an annotation of a function-like declaration is applied to (FIR moves `@get:`/`@set:`
/// annotations of a property to its accessors).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Function { is_local: bool },
    Accessor,
    Constructor,
    AnonymousFunction,
    /// A property (annotations without use-site target).
    Property,
}

#[derive(Clone, Copy)]
struct Target {
    symbol: CallableSymbol,
    /// The declaration whose class contains the target (the property of an accessor).
    owner: CallableSymbol,
    kind: Kind,
    annotation: ExprId,
}

/// `getAnnotationByClassId(class_id)` of the declarations `d` stands for: its own annotation
/// without use-site target, and for a property the `@get:`/`@set:` ones on its accessors.
fn targets(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, class_id: &str) -> Vec<Target> {
    let Some(symbol) = d.callable() else { return Vec::new() };
    let kind = match &d.decl.kind {
        DeclKind::Function(f) => Kind::Function { is_local: f.is_local },
        DeclKind::PropertyAccessor(_) => Kind::Accessor,
        DeclKind::Constructor(_) => Kind::Constructor,
        DeclKind::AnonymousFunction(_) => Kind::AnonymousFunction,
        DeclKind::Property(_) => Kind::Property,
        _ => return Vec::new(),
    };
    // The raw builder moves `@get:`/`@set:` annotations to accessor declarations.
    let own_targets: &[Option<U>] = match &d.decl.kind {
        DeclKind::PropertyAccessor(a) if a.is_getter => &[None, Some(U::PropertyGetter)],
        DeclKind::PropertyAccessor(_) => &[None, Some(U::PropertySetter)],
        _ => &[None],
    };
    let owner = match (kind, ctx.containing_declarations.last().and_then(|c| c.symbol)) {
        (Kind::Accessor, Some(Sym::Callable(property))) => property,
        _ => symbol,
    };
    let mut out: Vec<Target> = find_annotation(ctx, d.arena, &d.decl.annotations, class_id, own_targets).map(|annotation| Target { symbol, owner, kind, annotation }).into_iter().collect();
    if let DeclKind::Property(p) = &d.decl.kind {
        // Annotations of accessors without a declaration stay on the property; the property
        // stands for such an accessor.
        let accessor = |decl: Option<ktrs_sema::hir::DeclId>| match decl.and_then(|a| ctx.symbol_of(d.arena, a)) {
            Some(Sym::Callable(a)) => a,
            _ => symbol,
        };
        for (target, accessor) in [(U::PropertyGetter, accessor(p.getter)), (U::PropertySetter, accessor(p.setter))] {
            let Some(annotation) = find_annotation(ctx, d.arena, &d.decl.annotations, class_id, &[Some(target)]) else { continue };
            out.push(Target { symbol: accessor, owner: symbol, kind: Kind::Accessor, annotation });
        }
    }
    out
}

impl Target {
    /// The resolved status of the target; an accessor whose status is not resolved has that of
    /// its property (FIR copies modality and visibility to default accessors).
    fn status(&self) -> Option<&'static Status> {
        self.symbol.data().status.get().or_else(|| self.owner.data().status.get())
    }
}

fn is_function(kind: Kind) -> bool {
    kind != Kind::Property
}

/// `getContainingClassSymbol()` of a member.
fn containing_class(ctx: &CheckerContext<'_>, c: CallableSymbol) -> Option<ClassSymbol> {
    let id = match c.kind() {
        ktrs_sema::symbols::CallableKind::Constructor => c.data().id.class?,
        _ => c.data().dispatch_class?,
    };
    ctx.r.class_like(ctx.session, id)
}

/// `FirSynchronizedAnnotationChecker`.
pub fn synchronized_annotation_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    // `(declaration as? FirAnonymousFunction)?.typeRef?.coneType?.isSuspendOrKSuspendFunctionType()`.
    let suspend_type = match &d.decl.kind {
        DeclKind::AnonymousFunction(f) => f.resolved.as_ref().is_some_and(|r| crate::checkers::expression::critical_section::is_suspend_function_type(ctx, r.function_type)),
        _ => false,
    };
    for t in targets(ctx, d, "kotlin/jvm/Synchronized") {
        if is_function(t.kind) {
            synchronized(ctx, d.arena, t, suspend_type, reporter);
        }
    }
}

fn synchronized(ctx: &CheckerContext<'_>, arena: Arena<'_>, t: Target, suspend_type: bool, reporter: &mut Reporter<'_>) {
    let Some(status) = t.status() else { return };
    let source = arena.expr(t.annotation).source;
    if status.has(sf::INLINE) {
        reporter.report(source, "SYNCHRONIZED_ON_INLINE", vec![]);
        return;
    }
    if status.has(sf::SUSPEND) || suspend_type {
        reporter.report(source, "SYNCHRONIZED_ON_SUSPEND_ERROR", vec![]);
        return;
    }
    let Some(class) = containing_class(ctx, t.owner) else { return };
    let class_status = ctx.r.class_status(class);
    match ctx.r.class_kind(class) {
        Some(ClassKind::Interface) => reporter.report(source, "SYNCHRONIZED_IN_INTERFACE", vec![]),
        Some(ClassKind::AnnotationClass) => reporter.report_deprecation(source, "SYNCHRONIZED_IN_ANNOTATION", vec![], ctx.language()),
        _ if class_status.has(sf::VALUE_CLASS) || class_status.has(sf::INLINE) => reporter.report_deprecation(source, "SYNCHRONIZED_ON_VALUE_CLASS", vec![], ctx.language()),
        _ if status.modality == Modality::Abstract => reporter.report(source, "SYNCHRONIZED_ON_ABSTRACT", vec![]),
        _ => {}
    }
}

/// `FirOverloadsChecker`.
pub fn overloads_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    for t in targets(ctx, d, "kotlin/jvm/JvmOverloads") {
        if is_function(t.kind) {
            overloads(ctx, d.arena, t, reporter);
        }
    }
}

fn overloads(ctx: &CheckerContext<'_>, arena: Arena<'_>, t: Target, reporter: &mut Reporter<'_>) {
    let Some(status) = t.status() else { return };
    if status.has(sf::ACTUAL) {
        return;
    }
    let source = arena.expr(t.annotation).source;
    let class_kind = containing_class(ctx, t.owner).and_then(|k| ctx.r.class_kind(k));
    let in_local_class = ctx.containing_declarations.iter().any(|c| match &c.decl.kind {
        DeclKind::Class(k) => k.is_local,
        DeclKind::AnonymousObject(_) => true,
        _ => false,
    });
    let has_default = t.symbol.data().signature.get().is_some_and(|s| s.value_parameters.iter().any(|p| p.has_default));
    let factory = if class_kind == Some(ClassKind::Interface) {
        "OVERLOADS_INTERFACE"
    } else if status.modality == Modality::Abstract {
        "OVERLOADS_ABSTRACT"
    } else if t.kind == (Kind::Function { is_local: true }) || in_local_class {
        "OVERLOADS_LOCAL"
    } else if t.kind == Kind::Constructor && class_kind == Some(ClassKind::AnnotationClass) {
        "OVERLOADS_ANNOTATION_CLASS_CONSTRUCTOR_ERROR"
    } else if !matches!(status.visibility, Visibility::Public | Visibility::Protected | Visibility::Internal) {
        "OVERLOADS_PRIVATE"
    } else if !has_default {
        "OVERLOADS_WITHOUT_DEFAULT_ARGUMENTS"
    } else {
        return;
    };
    reporter.report(source, factory, vec![]);
}

fn callable_status(d: &DeclNode<'_>) -> Option<Status> {
    d.callable().and_then(|c| c.data().status.get().copied())
}

/// `Name.isValidIdentifier` (checked against kotlin-compiler-embeddable 2.4.21: `.`, `;`, `[`
/// and `/` are rejected, a backslash is not).
pub(crate) fn is_valid_identifier(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('<') && !name.contains(['.', ';', '[', '/'])
}

/// `findArgumentByName(name)` of an annotation call: the argument expression mapped to the
/// `name` parameter (the first argument of an unresolved call).
pub(crate) fn name_argument_expr<'a>(ctx: &CheckerContext<'a>, arena: Arena<'a>, call: ExprId) -> Option<crate::checkers::context::ExprNode<'a>> {
    let ExprKind::AnnotationCall { arguments, arguments_body, resolved, .. } = &arena.expr(call).kind else { return None };
    let args = match arena {
        Arena::Body(b, a) if b == *arguments_body => a,
        _ => match ctx.bodies.resolved(*arguments_body) {
            Some((a, _)) => a,
            None => ctx.file.body(*arguments_body),
        },
    };
    let e = match resolved {
        Some(r) => r.argument_mapping.iter().find(|(n, _)| n.as_str() == "name").map(|(_, e)| *e)?,
        None => arguments.first()?.expr,
    };
    args.exprs.get(e.idx())?;
    Some(crate::checkers::context::ExprNode::new(Arena::Body(*arguments_body, args), e))
}

/// The string literal of the `name` argument of an annotation call.
fn name_argument(ctx: &CheckerContext<'_>, arena: Arena<'_>, call: ExprId) -> Option<String> {
    let e = name_argument_expr(ctx, arena, call)?.expr;
    // `name.resolvedType == stringType`.
    if e.ty.is_some_and(|t| t.class_id() != Some(ktrs_sema::standard::standard_class_ids().string) || t.is_marked_nullable()) {
        return None;
    }
    match &e.kind {
        ExprKind::Literal { value: LiteralValue::String(s), .. } => Some(s.to_string()),
        _ => None,
    }
}

/// `FirJvmNameChecker`.
pub fn jvm_name_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    for t in targets(ctx, d, "kotlin/jvm/JvmName") {
        jvm_name(ctx, d.arena, t, reporter);
    }
}

/// `FirJvmNameChecker` of a file (`@file:JvmName`).
pub fn jvm_name_file_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    let arena = Arena::File(ctx.file);
    let Some(annotation) = find_annotation(ctx, arena, &ctx.file.file_annotations, "kotlin/jvm/JvmName", &[None, Some(U::File)]) else { return };
    let Some(value) = name_argument(ctx, arena, annotation) else { return };
    if !is_valid_identifier(&value) {
        reporter.report(arena.expr(annotation).source, "ILLEGAL_JVM_NAME", vec![]);
    }
}

fn jvm_name(ctx: &CheckerContext<'_>, arena: Arena<'_>, t: Target, reporter: &mut Reporter<'_>) {
    let Some(value) = name_argument(ctx, arena, t.annotation) else { return };
    let source = arena.expr(t.annotation).source;
    if !is_valid_identifier(&value) {
        reporter.report(source, "ILLEGAL_JVM_NAME", vec![]);
    }
    let class = containing_class(ctx, t.owner);
    // `isRenamableFunction`: members, non-local functions and accessors.
    let renamable = class.is_some() || matches!(t.kind, Kind::Function { is_local: false } | Kind::Constructor | Kind::Accessor);
    if is_function(t.kind) && !renamable {
        reporter.report(source, "INAPPLICABLE_JVM_NAME", vec![]);
        return;
    }
    let Some(status) = t.status() else { return };
    let overridable = status.visibility != Visibility::Private && status.modality != Modality::Final;
    let class_not_final = class.is_some_and(|k| ctx.r.class_status(k).modality != Modality::Final);
    let mangled = class.is_some_and(|k| ctx.r.class_status(k).has(sf::VALUE_CLASS) && k.class_id() != ClassId::from_string("kotlin/Result"));
    if status.has(sf::OVERRIDE) || class_not_final && overridable || mangled {
        reporter.report(source, "INAPPLICABLE_JVM_NAME", vec![]);
    }
}

/// `FirUpperBoundsChecker`.
pub fn upper_bounds_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(Sym::TypeParameter(p)) = d.symbol else { return };
    let Some(bounds) = p.data().bounds.get() else { return };
    let is_array = |t: ktrs_sema::types::TypeId| {
        let t = fully_expanded(ctx, t);
        let t = match t.kind() {
            TypeKind::Flexible { lower, .. } => *lower,
            _ => t,
        };
        // `isArrayType`: `Array`, primitive and unsigned arrays.
        let ids = ktrs_sema::standard::standard_class_ids();
        t.class_id().is_some_and(|c| c == ids.array || ids.primitive_array_type_by_element_type.values().any(|a| *a == c) || ids.unsigned_array_type_by_element_type.values().any(|a| *a == c))
    };
    if bounds.iter().any(|b| is_array(*b)) {
        reporter.report(d.decl.source, "UPPER_BOUND_CANNOT_BE_ARRAY", vec![]);
    }
}

/// `FirJvmExternalDeclarationChecker`.
pub fn jvm_external_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if matches!(d.decl.kind, DeclKind::PropertyAccessor(_)) {
        return;
    }
    if let DeclKind::Property(p) = &d.decl.kind {
        if let Some(getter) = p.getter {
            let modality = callable_status(d).map(|s| s.modality);
            let getter = DeclNode { arena: d.arena, id: getter, decl: d.arena.decl(getter), symbol: ctx.symbol_of(d.arena, getter) };
            check_external(ctx, &getter, Some(d.decl.source), modality, reporter);
        }
    }
    check_external(ctx, d, None, None, reporter);
}

fn check_external(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, report_source: Option<ktrs_sema::hir::Source>, modality: Option<Modality>, reporter: &mut Reporter<'_>) {
    let external = match d.symbol {
        Some(Sym::Callable(c)) => c.data().status.get().is_some_and(|s| s.has(sf::EXTERNAL)),
        Some(Sym::Class(c)) => ctx.r.class_status(c).has(sf::EXTERNAL),
        _ => return,
    };
    if !external {
        return;
    }
    let source = d.decl.source;
    if source.node.is_none() || source.kind != SrcKind::Real {
        return;
    }
    let is_function = matches!(d.decl.kind, DeclKind::Function(_) | DeclKind::PropertyAccessor(_) | DeclKind::Constructor(_) | DeclKind::AnonymousFunction(_));
    if !is_function {
        let target = match d.decl.kind {
            DeclKind::Property(_) => "property",
            DeclKind::Class(_) => "class",
            _ => "non-function declaration",
        };
        // `getModifier(EXTERNAL_KEYWORD)`.
        let node = ktrs_syntax::NodeId(source.node.0);
        let modifier = ctx.tree.first_child_of_kind(node, ktrs_syntax::kind::SyntaxKind::MODIFIER_LIST).and_then(|list| ctx.tree.children(list).find(|m| ctx.tree.kind(*m) == ktrs_syntax::kind::SyntaxKind::EXTERNAL_KEYWORD));
        if let Some(m) = modifier {
            reporter.report(ktrs_sema::hir::Source::real(ktrs_sema::hir::Src(m.0)), "WRONG_MODIFIER_TARGET", vec!["external".into(), target.into()]);
        }
        return;
    }
    let Some(status) = callable_status(d) else { return };
    let Some(symbol) = d.callable() else { return };
    if let Some(class) = containing_class(ctx, symbol) {
        if ctx.r.class_kind(class) == Some(ClassKind::Interface) {
            reporter.report(source, "EXTERNAL_DECLARATION_IN_INTERFACE", vec![]);
        } else if modality.unwrap_or(status.modality) == Modality::Abstract {
            reporter.report(report_source.unwrap_or(source), "EXTERNAL_DECLARATION_CANNOT_BE_ABSTRACT", vec![]);
        }
    }
    let has_body = match &d.decl.kind {
        DeclKind::Function(f) => f.body.is_some(),
        DeclKind::PropertyAccessor(a) => a.body.is_some(),
        _ => false,
    };
    if has_body {
        reporter.report(source, "EXTERNAL_DECLARATION_CANNOT_HAVE_BODY", vec![]);
    }
    if status.has(sf::INLINE) {
        reporter.report(source, "EXTERNAL_DECLARATION_CANNOT_BE_INLINED", vec![]);
    }
}

/// `FirJvmDefaultChecker`.
pub fn jvm_default_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use crate::session::JvmDefaultMode;
    if d.decl.annotations.is_empty() {
        return;
    }
    let call_of = |class: &str| {
        d.decl.annotations.iter().copied().find(|&a| {
            crate::checkers::declaration::annotation_target::annotation_class(ctx, d.arena, a)
                .and_then(|t| crate::checkers::helpers::fully_expanded(ctx, t).class_id())
                .is_some_and(|id| id.as_string() == class)
        })
    };
    let mode = ctx.language().jvm_default_mode;
    if let Some(a) = call_of("kotlin/jvm/JvmDefaultWithoutCompatibility").filter(|_| mode != JvmDefaultMode::Enable) {
        reporter.report(d.arena.expr(a).source, "JVM_DEFAULT_WITHOUT_COMPATIBILITY_NOT_IN_ENABLE_MODE", vec![]);
    }
    if let Some(a) = call_of("kotlin/jvm/JvmDefaultWithCompatibility").filter(|_| mode != JvmDefaultMode::NoCompatibility) {
        reporter.report(d.arena.expr(a).source, "JVM_DEFAULT_WITH_COMPATIBILITY_NOT_IN_NO_COMPATIBILITY_MODE", vec![]);
    }
}

/// `FirStrictfpApplicabilityChecker`.
pub fn strictfp_applicability_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if !matches!(d.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)) {
        return;
    }
    let any_target = |a: ExprId| crate::checkers::declaration::annotation_target::annotation_class(ctx, d.arena, a).is_some_and(|t| fully_expanded(ctx, t).class_id().is_some_and(|c| c.as_string() == "kotlin/jvm/Strictfp"));
    if let Some(a) = d.decl.annotations.iter().copied().find(|&a| any_target(a)) {
        reporter.report(d.arena.expr(a).source, "STRICTFP_ON_CLASS", vec![]);
    }
}

/// `FirJvmSyntheticApplicabilityChecker`.
pub fn jvm_synthetic_applicability_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    let Some(field) = p.backing_field else { return };
    if let Some(a) = find_annotation(ctx, d.arena, &d.arena.decl(field).annotations, "kotlin/jvm/JvmSynthetic", &[Some(U::PropertyDelegateField)]) {
        reporter.report(d.arena.expr(a).source, "JVM_SYNTHETIC_ON_DELEGATE", vec![]);
    }
}

/// `FirStrictfpApplicabilityChecker` for an object literal, whose annotations are those of the
/// expression.
pub fn strictfp_object_literal_checker(ctx: &CheckerContext<'_>, e: &crate::checkers::context::ExprNode<'_>, reporter: &mut Reporter<'_>) {
    if !matches!(e.expr.kind, ExprKind::AnonymousObject(_)) {
        return;
    }
    let annotations = e.arena.expr_annotations(e.id);
    let strictfp = annotations.iter().copied().find(|&a| {
        crate::checkers::declaration::annotation_target::annotation_class(ctx, e.arena, a).is_some_and(|t| fully_expanded(ctx, t).class_id().is_some_and(|c| c.as_string() == "kotlin/jvm/Strictfp"))
    });
    if let Some(a) = strictfp {
        reporter.report(e.arena.expr(a).source, "STRICTFP_ON_CLASS", vec![]);
    }
}

/// `FirJvmFunctionDelegateMemberNameClashChecker`: a member of a `fun interface` that would clash
/// with the `getFunctionDelegate` method of the JVM class of a SAM-converted lambda.
pub fn function_delegate_member_name_clash_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let clashes = match &d.decl.kind {
        DeclKind::Function(f) => d.decl.name.as_str() == "getFunctionDelegate" && f.value_parameters.is_empty() && f.receiver.is_none(),
        DeclKind::Property(p) => d.decl.name.as_str() == "functionDelegate" && p.receiver.is_none(),
        _ => false,
    };
    if !clashes {
        return;
    }
    let Some(Sym::Class(class)) = ctx.containing_declarations.last().and_then(|c| c.symbol) else { return };
    if matches!(class.data().like, ktrs_sema::symbols::ClassLikeKind::Class(_)) && ctx.r.class_status(class).has(sf::FUN_INTERFACE) {
        reporter.report(d.decl.source, "FUNCTION_DELEGATE_MEMBER_NAME_CLASH", vec![]);
    }
}

/// `FirJavaSamInterfaceConstructorReferenceChecker`: `::Runnable`.
pub fn java_sam_interface_constructor_reference_checker(ctx: &CheckerContext<'_>, e: &crate::checkers::context::ExprNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_sema::hir::{Reference, ResolvedSymbol};
    use ktrs_sema::symbols::{Origin, SyntheticKind};
    let ExprKind::CallableReference { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(function), source, .. }, .. } = &e.expr.kind else { return };
    if !matches!(function.data().origin, Origin::Synthetic { kind: SyntheticKind::SamConstructor, .. }) {
        return;
    }
    let Some(class) = function.data().return_type.get().and_then(|t| crate::checkers::helpers::class_symbol(ctx, *t)) else { return };
    if ctx.r.class_status(class).has(sf::FUN_INTERFACE) && class.data().origin.is_java() {
        reporter.report(*source, "JAVA_SAM_INTERFACE_CONSTRUCTOR_REFERENCE", vec![]);
    }
}

/// `FirUnsupportedSyntheticCallableReferenceChecker`: `Customer::name` for a Java getter.
pub fn unsupported_synthetic_callable_reference_checker(ctx: &CheckerContext<'_>, e: &crate::checkers::context::ExprNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_sema::hir::{Reference, ResolvedSymbol};
    let ExprKind::CallableReference { callee: Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(property), source, .. }, .. } = &e.expr.kind else { return };
    if !crate::java::synthetic::is_simple_synthetic_property(*property) {
        return;
    }
    // References to synthetic Java properties are resolved in the delegate position (KT-47299).
    // The delegate expression may be wrapped (`WrappedDelegate`): it has the reference's source.
    if let Some(DeclKind::Property(p)) = ctx.containing_declarations.last().map(|c| &c.decl.kind) {
        if p.delegate.is_some_and(|code| crate::checkers::expression::type_mismatch::code_root(ctx, e.arena, code).is_some_and(|root| root.id == e.id || root.expr.source.node == e.expr.source.node)) {
            return;
        }
    }
    if !crate::checkers::features::supports(ctx.language(), crate::checkers::features::ReferencesToSyntheticJavaProperties) {
        // `LanguageFeatureMessageRenderer` of a test-only feature.
        reporter.report(*source, "UNSUPPORTED_FEATURE", vec!["The feature \"references to synthetic java properties\" is unsupported.".into()]);
    }
}

/// `FirImplementationByDelegationWithDifferentGenericSignatureChecker`: a generic interface
/// function implemented by delegation to an object whose function overriding it is not generic
/// (a Java raw override).
pub fn implementation_by_delegation_with_different_generic_signature_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use crate::member_scopes::{self, OverriddenKind, ProcessorAction};
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    if k.delegate_fields.is_empty() {
        return;
    }
    let Some(class) = d.class() else { return };
    let Some(phase) = ctx.bodies.phase() else { return };
    if crate::checkers::declaration::overrides::reaches_itself(ctx, class) {
        return;
    }
    let ss = phase.scope_session(ctx.session);
    let scope = ss.unsubstituted_scope(class);
    // The scopes of the delegate expressions' types, with the supertype ref they implement.
    let fields: Vec<(member_scopes::ScopeRef, ktrs_sema::hir::Source)> = k
        .delegate_fields
        .iter()
        .filter_map(|&(index, field)| {
            let DeclKind::Field { initializer, .. } = &d.arena.decl(field).kind else { return None };
            let ty = crate::checkers::expression::type_mismatch::code_root(ctx, d.arena, *initializer)?.ty()?;
            let delegate_class = crate::checkers::helpers::class_symbol(ctx, ty)?;
            let source = d.arena.type_ref(*k.super_types.get(index as usize)?).source;
            Some((ss.unsubstituted_scope(delegate_class), source))
        })
        .collect();
    let mut names: Vec<_> = scope.callable_names().iter().copied().collect();
    names.sort_by_key(|n| n.as_str());
    for name in names {
        let mut delegated: Vec<CallableSymbol> = Vec::new();
        scope.process_callables_by_name_once(name, &mut |s: CallableSymbol| {
            if s.kind() == ktrs_sema::symbols::CallableKind::Function && member_scopes::is_delegated(s) && !member_scopes::is_intersection_override(s) {
                delegated.push(s);
            }
        });
        for symbol in delegated {
            // `delegatedWrapperData.wrapped`.
            let Some(wrapped) = symbol.data().original else { continue };
            if wrapped.data().type_parameters.is_empty() {
                continue;
            }
            let generic = member_scopes::unwrap_fake_overrides(wrapped);
            let mut reported = false;
            for (field_scope, source) in &fields {
                if reported {
                    break;
                }
                let mut candidates: Vec<CallableSymbol> = Vec::new();
                field_scope.process_callables_by_name_once(name, &mut |c: CallableSymbol| {
                    if c.kind() == ktrs_sema::symbols::CallableKind::Function && c.data().type_parameters.is_empty() {
                        candidates.push(c);
                    }
                });
                for clashed in candidates {
                    if reported {
                        break;
                    }
                    member_scopes::prewarm(*field_scope, OverriddenKind::Function, name);
                    member_scopes::process_all_overridden(*field_scope, OverriddenKind::Function, clashed, &mut |overridden| {
                        if member_scopes::unwrap_fake_overrides(overridden) == generic {
                            reported = true;
                            ProcessorAction::Stop
                        } else {
                            ProcessorAction::Next
                        }
                    });
                    if reported {
                        let render = |c: CallableSymbol| crate::checkers::symbol_renderer::symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(c));
                        reporter.report_deprecation(*source, "IMPLEMENTATION_BY_DELEGATION_WITH_DIFFERENT_GENERIC_SIGNATURE", vec![render(wrapped), render(clashed)], ctx.language());
                    }
                }
            }
        }
    }
}
