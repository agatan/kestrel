//! Inline functions and properties: FirInlineDeclarationChecker, FirInlinePropertyChecker,
//! FirReifiedTypeParameterChecker, and the inline body checks of
//! FirInlineBodyResolvableExpressionChecker / FirInlineBodyVariableAssignmentChecker.
//!
//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {declaration/FirInlineDeclarationChecker,declaration/FirInlinePropertyChecker,
//! declaration/FirReifiedTypeParameterChecker,expression/FirInlineBodyResolvableExpressionChecker,
//! expression/FirInlineBodyVariableAssignmentChecker}.kt, checkers.jvm/.../
//! FirJvmInlineCheckerComponent.kt, `isInlinable` of declarationUtils.kt and
//! `computePublishedApiEffectiveVisibility` of publishedApiEffectiveVisibility.kt from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust; the inline function of the body context is
//! the innermost inline function on the containing declarations (`CheckerContext::inline_function`).
//! Also declaration/FirInlineBodyNamedFunctionChecker.kt and FirInlineBodyRegularClassChecker.kt
//! and `checkParametersWithInheritedDefaultValues` of FirInlineCheckerPlatformSpecificComponent.kt.
//! Not ported: NON_PUBLIC_DATA_COPY_CALL_FROM_PUBLIC_INLINE,
//! CALLABLE_REFERENCE_TO_LESS_VISIBLE_DECLARATION_IN_INLINE.

use ktrs_sema::hir::{DeclKind, ExprId, ExprKind, Source, SrcKind, Visibility};
use ktrs_sema::standard::FunctionTypeKind;
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ValueParam};
use ktrs_sema::types::TypeId;

use crate::calls::symbol_utils::signature;
use crate::checkers::context::{Arena, CheckerContext, Containing, DeclNode, ExprNode, Reporter, Sym};
use crate::checkers::effective_visibility::{to_effective_visibility, EffectiveVisibility as EV, Permissiveness, Visibilities};
use crate::checkers::helpers::{fully_expanded, has_backing_field, resolved_callable};
use crate::checkers::symbol_renderer;

fn is_inline(c: CallableSymbol) -> bool {
    c.data().status.get().is_some_and(|s| s.has(sf::INLINE))
}

fn decl_symbol(ctx: &CheckerContext<'_>, arena: Arena<'_>, d: ktrs_sema::hir::DeclId) -> Option<CallableSymbol> {
    match ctx.symbol_of(arena, d)? {
        Sym::Callable(c) => Some(c),
        _ => None,
    }
}

/// `ConeKotlinType.functionTypeKind(session)` of a fully expanded type.
fn function_type_kind(ctx: &CheckerContext<'_>, t: TypeId) -> Option<FunctionTypeKind> {
    fully_expanded(ctx, t).lower_bound_if_flexible().class_id().and_then(FunctionTypeKind::of_class_id)
}

/// `FirValueParameter.isInlinable`.
fn is_inlinable(ctx: &CheckerContext<'_>, p: &ValueParam) -> bool {
    if p.is_noinline {
        return false;
    }
    let t = fully_expanded(ctx, p.ty);
    !t.is_marked_nullable() && function_type_kind(ctx, t).is_some_and(|k| k.is_inlineable())
}

// ------------------------------------------------------------------------------- declarations

/// `FirReifiedTypeParameterChecker`.
pub fn reified_type_parameter_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::TypeParameter(t) = &d.decl.kind else { return };
    if !t.is_reified {
        return;
    }
    let Some(container) = ctx.containing_declarations.last() else { return };
    let forbid = match &container.decl.kind {
        DeclKind::Class(_) => true,
        DeclKind::Function(_) => container_callable(container).is_some_and(|c| !is_inline(c)),
        DeclKind::Property(p) => !are_accessors_inline(ctx, container.arena, p),
        _ => false,
    };
    if forbid {
        reporter.report(d.decl.source, "REIFIED_TYPE_PARAMETER_NO_INLINE", vec![]);
    }
    if matches!(container.decl.kind, DeclKind::TypeAlias { .. }) {
        reporter.report_deprecation(d.decl.source, "REIFIED_TYPE_PARAMETER_ON_ALIAS", vec![], ctx.language());
    }
}

fn container_callable(c: &Containing<'_>) -> Option<CallableSymbol> {
    match c.symbol? {
        Sym::Callable(s) => Some(s),
        _ => None,
    }
}

/// `areAccessorsInline`.
fn are_accessors_inline(ctx: &CheckerContext<'_>, arena: Arena<'_>, p: &ktrs_sema::hir::PropertyDecl) -> bool {
    let inline = |a: Option<ktrs_sema::hir::DeclId>| a.and_then(|a| decl_symbol(ctx, arena, a)).is_some_and(is_inline);
    inline(p.getter) && (!p.is_var || inline(p.setter))
}

/// `FirInlineDeclarationChecker` (a function checker: named functions, constructors,
/// accessors and anonymous functions).
pub fn inline_declaration_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let parameters: &[ktrs_sema::hir::DeclId] = match &d.decl.kind {
        DeclKind::Function(f) => &f.value_parameters,
        DeclKind::Constructor(c) => &c.value_parameters,
        DeclKind::PropertyAccessor(a) => &a.value_parameters,
        DeclKind::AnonymousFunction(f) => &f.value_parameters,
        _ => return,
    };
    let Some(symbol) = d.callable() else { return };
    if !is_inline(symbol) {
        // `checkParametersInNotInline`.
        for &p in parameters {
            let pd = d.arena.decl(p);
            if let DeclKind::ValueParameter(vp) = &pd.kind {
                if vp.is_noinline || vp.is_crossinline {
                    reporter.report(pd.source, "ILLEGAL_INLINE_PARAMETER_MODIFIER", vec![]);
                }
            }
        }
        return;
    }
    // `FirJvmInlineCheckerComponent.isGenerallyOk`.
    if let DeclKind::Function(f) = &d.decl.kind {
        // `isLocalDeclaredInBlock`: not a member of a local class.
        let in_class = ctx.containing_declarations.last().is_some_and(|c| matches!(c.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_)));
        if f.is_local && !in_class {
            reporter.report(d.decl.source, "NOT_YET_SUPPORTED_LOCAL_INLINE_FUNCTION", vec![]);
            return;
        }
    }
    if let DeclKind::Function(_) = &d.decl.kind {
        check_callable_declaration(ctx, d, symbol, reporter);
    }
}

/// `checkCallableDeclaration` (named functions and properties).
fn check_callable_declaration(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, symbol: CallableSymbol, reporter: &mut Reporter<'_>) {
    let Some(status) = symbol.data().status.get().copied() else { return };
    let overrides = status.has(sf::OVERRIDE) && has_direct_overridden(ctx, symbol);
    if let DeclKind::Function(f) = &d.decl.kind {
        check_parameters(ctx, d, f, symbol, status, overrides, reporter);
        check_nothing_to_inline(ctx, d, f, symbol, status, reporter);
    }
    check_context_parameters(ctx, d, symbol, reporter);
    let can_be_inlined = check_can_be_inlined(ctx, d, symbol, status, reporter);
    if can_be_inlined && overrides {
        reporter.report(d.decl.source, "OVERRIDE_BY_INLINE", vec![]);
    }
}

/// `directOverriddenSymbolsSafe().isNotEmpty()`.
fn has_direct_overridden(ctx: &CheckerContext<'_>, member: CallableSymbol) -> bool {
    let Some(phase) = ctx.bodies.phase() else { return false };
    let Some(Sym::Class(class)) = ctx.containing_declarations.last().and_then(|c| c.symbol) else { return false };
    if crate::checkers::declaration::overrides::reaches_itself(ctx, class) {
        return false;
    }
    let kind = match member.kind() {
        CallableKind::Function => crate::member_scopes::OverriddenKind::Function,
        CallableKind::Property => crate::member_scopes::OverriddenKind::Property,
        _ => return false,
    };
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
    crate::member_scopes::prewarm(scope, kind, member.name());
    !crate::member_scopes::get_direct_overridden(scope, member, true).is_empty()
}

/// `checkParameters`.
fn check_parameters(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, f: &ktrs_sema::hir::FunctionDecl, symbol: CallableSymbol, status: ktrs_sema::symbols::Status, overrides: bool, reporter: &mut Reporter<'_>) {
    let is_suspend = status.has(sf::SUSPEND);
    let signature = signature(symbol);
    for (i, &p) in f.value_parameters.iter().enumerate() {
        let pd = d.arena.decl(p);
        let DeclKind::ValueParameter(vp) = &pd.kind else { continue };
        let Some(param) = signature.value_parameters.get(i) else { continue };
        let t = fully_expanded(ctx, param.ty);
        let kind = function_type_kind(ctx, t);
        let is_functional = kind.is_some();
        let is_suspend_function_type = kind.is_some_and(|k| matches!(k, FunctionTypeKind::SuspendFunction | FunctionTypeKind::KSuspendFunction));
        if !is_functional && (vp.is_noinline || vp.is_crossinline) {
            reporter.report(pd.source, "ILLEGAL_INLINE_PARAMETER_MODIFIER", vec![]);
        }
        if vp.is_noinline {
            continue;
        }
        if is_suspend && vp.default_value.is_some() && is_suspend_function_type {
            reporter.report(pd.source, "NOT_YET_SUPPORTED_IN_INLINE", vec!["Suspend functional parameters with default values".into()]);
        }
        if is_suspend_function_type && !vp.is_crossinline && !is_suspend {
            reporter.report(pd.source, "INLINE_SUSPEND_FUNCTION_TYPE_UNSUPPORTED", vec![]);
        }
        if t.is_marked_nullable() && is_functional {
            let parameter = symbol_renderer::value_parameter(ctx.r, ctx.session, param);
            reporter.report(pd.source, "NULLABLE_INLINE_PARAMETER", vec![parameter, symbol_renderer::callable(ctx.r, ctx.session, symbol)]);
        }
        if let (true, Some(default)) = (is_functional, vp.default_value) {
            if let Some(root) = crate::checkers::expression::type_mismatch::code_root(ctx, d.arena, default) {
                if !is_inlinable_default_value(ctx, root) {
                    let parameter = symbol_renderer::value_parameter(ctx.r, ctx.session, param);
                    reporter.report(root.expr.source, "INVALID_DEFAULT_FUNCTIONAL_PARAMETER_FOR_INLINE", vec![parameter]);
                }
            }
        }
    }
    if overrides {
        for &t in &f.type_parameters {
            let td = d.arena.decl(t);
            if matches!(&td.kind, DeclKind::TypeParameter(tp) if tp.is_reified) {
                reporter.report(td.source, "REIFIED_TYPE_PARAMETER_IN_OVERRIDE", vec![]);
            }
        }
        check_parameters_with_inherited_default_values(ctx, d, f, symbol, reporter);
    }
}

/// `FirInlineCheckerPlatformSpecificComponent.checkParametersWithInheritedDefaultValues`.
fn check_parameters_with_inherited_default_values(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, f: &ktrs_sema::hir::FunctionDecl, symbol: CallableSymbol, reporter: &mut Reporter<'_>) {
    use crate::member_scopes::{self, OverriddenKind, ProcessorAction};
    let Some(phase) = ctx.bodies.phase() else { return };
    let Some(Sym::Class(class)) = ctx.containing_declarations.last().and_then(|c| c.symbol) else { return };
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
    member_scopes::prewarm(scope, OverriddenKind::Function, symbol.name());
    let mut has_default = vec![false; f.value_parameters.len()];
    // Every overridden function (the direct ones and theirs).
    member_scopes::process_all_overridden(scope, OverriddenKind::Function, symbol, &mut |o| {
        if let Some(signature) = o.data().signature.get() {
            for (i, p) in signature.value_parameters.iter().enumerate() {
                if p.has_default && i < has_default.len() {
                    has_default[i] = true;
                }
            }
        }
        ProcessorAction::Next
    });
    for (i, &p) in f.value_parameters.iter().enumerate() {
        let pd = d.arena.decl(p);
        if matches!(&pd.kind, DeclKind::ValueParameter(vp) if vp.default_value.is_none()) && has_default[i] {
            reporter.report(pd.source, "NOT_YET_SUPPORTED_IN_INLINE", vec!["Parameters with inherited default values".into()]);
        }
    }
}

/// `FirInlineBodyNamedFunctionChecker.isInsideInlineContext`: the declaration is in the body of
/// a non-local inline function, not inside an object in it.
fn is_inside_inline_context(ctx: &CheckerContext<'_>) -> bool {
    for c in ctx.containing_declarations.iter().rev() {
        match (&c.decl.kind, c.symbol) {
            (DeclKind::Function(f), Some(Sym::Callable(s))) if is_inline(s) => {
                if !f.is_local {
                    return true;
                }
            }
            (DeclKind::PropertyAccessor(_), Some(Sym::Callable(s))) if is_inline(s) => return true,
            (DeclKind::AnonymousObject(_), _) => return false,
            (DeclKind::Class(k), _) if k.class_kind == ktrs_sema::hir::ClassKind::Object => return false,
            _ => {}
        }
    }
    false
}

/// `FirInlineBodyNamedFunctionChecker`.
pub fn inline_body_named_function_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if matches!(d.decl.kind, DeclKind::Function(_)) && ctx.inline_function.is_some() && is_inside_inline_context(ctx) {
        reporter.report(d.decl.source, "NOT_YET_SUPPORTED_IN_INLINE", vec!["Local functions".into()]);
    }
}

/// `FirInlineBodyRegularClassChecker`.
pub fn inline_body_regular_class_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    use ktrs_sema::hir::ClassKind;
    let DeclKind::Class(k) = &d.decl.kind else { return };
    if !matches!(k.class_kind, ClassKind::Object | ClassKind::EnumEntry) && ctx.inline_function.is_some() && is_inside_inline_context(ctx) {
        reporter.report(d.decl.source, "NOT_YET_SUPPORTED_IN_INLINE", vec!["Local classes".into()]);
    }
}

/// `isInlinableDefaultValue`.
fn is_inlinable_default_value(ctx: &CheckerContext<'_>, e: ExprNode<'_>) -> bool {
    match &e.expr.kind {
        ExprKind::CallableReference { .. } | ExprKind::AnonymousFunction(_) => true,
        ExprKind::Literal { kind: ktrs_sema::hir::LiteralKind::Null, .. } => true,
        ExprKind::Call { .. } => !crate::checkers::features::supports(ctx.language(), crate::checkers::features::ProhibitFunctionCallsInDefaultParametersOfInline),
        _ => false,
    }
}

/// `checkContextParameters`.
fn check_context_parameters(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, symbol: CallableSymbol, reporter: &mut Reporter<'_>) {
    let decls: &[ktrs_sema::hir::DeclId] = match &d.decl.kind {
        DeclKind::Function(f) => &f.context_parameters,
        DeclKind::Property(p) => &p.context_parameters,
        _ => return,
    };
    let signature = signature(symbol);
    for (i, &p) in decls.iter().enumerate() {
        let pd = d.arena.decl(p);
        let DeclKind::ValueParameter(vp) = &pd.kind else { continue };
        let Some(param) = signature.context_parameters.get(i) else { continue };
        if function_type_kind(ctx, param.ty).is_none() {
            if vp.is_noinline || vp.is_crossinline {
                reporter.report(pd.source, "ILLEGAL_INLINE_PARAMETER_MODIFIER", vec![]);
            }
            continue;
        }
        if !vp.is_noinline {
            let parameter = symbol_renderer::value_parameter(ctx.r, ctx.session, param);
            reporter.report(pd.source, "CONTEXT_PARAMETER_MUST_BE_NOINLINE", vec![parameter, symbol_renderer::callable(ctx.r, ctx.session, symbol)]);
        }
    }
}

/// `checkNothingToInline`.
fn check_nothing_to_inline(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, f: &ktrs_sema::hir::FunctionDecl, symbol: CallableSymbol, status: ktrs_sema::symbols::Status, reporter: &mut Reporter<'_>) {
    if status.has(sf::EXPECT) || status.has(sf::SUSPEND) {
        return;
    }
    if f.type_parameters.iter().any(|&t| matches!(&d.arena.decl(t).kind, DeclKind::TypeParameter(tp) if tp.is_reified)) {
        return;
    }
    let signature = signature(symbol);
    if signature.value_parameters.iter().chain(&signature.context_parameters).any(|p| is_inlinable(ctx, p)) {
        return;
    }
    // `isInlineOnly`.
    let inline_only = ktrs_sema::standard::standard_class_ids().annotations.inline_only;
    if symbol.data().annotations.get().is_none_or(|a| a.iter().any(|a| a.class_id == inline_only)) {
        return;
    }
    reporter.report(d.decl.source, "NOTHING_TO_INLINE", vec![]);
}

/// `checkCanBeInlined`.
fn check_can_be_inlined(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, symbol: CallableSymbol, status: ktrs_sema::symbols::Status, reporter: &mut Reporter<'_>) -> bool {
    // `containingClassLookupTag() == null`.
    if !ctx.containing_declarations.last().is_some_and(|c| matches!(c.decl.kind, DeclKind::Class(_) | DeclKind::AnonymousObject(_))) {
        return true;
    }
    let Some(ev) = Visibilities::new(ctx).of_callable(symbol) else { return true };
    if ev == EV::PrivateInClass {
        return true;
    }
    if !is_effectively_final(ctx, d, symbol, status) {
        if d.decl.source.kind != SrcKind::Desugared(ktrs_sema::hir::Desugaring::PropertyFromParameter) {
            reporter.report(d.decl.source, "DECLARATION_CANT_BE_INLINED", vec![]);
        }
        return false;
    }
    true
}

/// `isEffectivelyFinal`: final, or a member of a final class other than an enum class.
fn is_effectively_final(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, symbol: CallableSymbol, status: ktrs_sema::symbols::Status) -> bool {
    use ktrs_sema::hir::Modifiers as M;
    // The status of members of local classes does not make overrides open: the modality as
    // written (an override is open unless `final`).
    let is_final = match symbol.data().origin {
        ktrs_sema::symbols::Origin::Local { .. } => {
            let m = d.decl.modifiers;
            m.has(M::FINAL) || !(m.has(M::OPEN) || m.has(M::ABSTRACT) || m.has(M::OVERRIDE))
        }
        _ => status.modality == ktrs_sema::hir::Modality::Final,
    };
    if is_final {
        return true;
    }
    let Some(container) = ctx.containing_declarations.last() else { return true };
    match (&container.decl.kind, container.symbol) {
        (DeclKind::Class(k), Some(Sym::Class(c))) => k.class_kind != ktrs_sema::hir::ClassKind::EnumClass && ctx.r.class_status(c).modality == ktrs_sema::hir::Modality::Final,
        // A local class without a symbol here: its modality as written.
        (DeclKind::Class(k), _) => {
            use ktrs_sema::hir::Modifiers as M;
            k.class_kind == ktrs_sema::hir::ClassKind::Class && !(container.decl.modifiers.has(M::OPEN) || container.decl.modifiers.has(M::ABSTRACT) || container.decl.modifiers.has(M::SEALED))
        }
        _ => true,
    }
}

/// `FirInlinePropertyChecker`.
pub fn inline_property_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Property(p) = &d.decl.kind else { return };
    let inline = |a: Option<ktrs_sema::hir::DeclId>| a.and_then(|a| decl_symbol(ctx, d.arena, a)).is_some_and(is_inline);
    if !inline(p.getter) && !inline(p.setter) {
        return;
    }
    let Some(symbol) = d.callable() else { return };
    check_callable_declaration(ctx, d, symbol, reporter);
    let Some(status) = symbol.data().status.get().copied() else { return };
    if has_backing_field(ctx, d.arena, p, symbol, &status) || p.delegate.is_some() {
        if d.decl.source.kind == SrcKind::Desugared(ktrs_sema::hir::Desugaring::PropertyFromParameter) {
            reporter.report_deprecation(d.decl.source, "INLINE_PROPERTY_WITH_BACKING_FIELD_DEPRECATION", vec![], ctx.language());
        } else {
            reporter.report(d.decl.source, "INLINE_PROPERTY_WITH_BACKING_FIELD", vec![]);
        }
    }
}

// ------------------------------------------------------------------------------- inline bodies

/// The arena of an element of `callsOrAssignments`.
fn arena_of<'a>(ctx: &CheckerContext<'a>, current: Arena<'a>, body: Option<ktrs_sema::hir::BodyId>) -> Option<Arena<'a>> {
    if body == current.body_id() {
        return Some(current);
    }
    match body {
        None => Some(Arena::File(ctx.file)),
        Some(b) => ctx.bodies.resolved(b).map(|(a, _)| Arena::Body(b, a)),
    }
}

/// `FirInlineBodyResolvableExpressionChecker` (qualified accesses and delegated constructor
/// calls) and `FirInlineBodyVariableAssignmentChecker` (assignments, checked with the setter).
pub fn inline_body_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(inline_function) = ctx.inline_function else { return };
    // `isContractBody`: the legacy `contract { }` call of the function is not part of its body.
    if is_inside_contract_call(ctx) {
        return;
    }
    let target = match &e.expr.kind {
        ExprKind::QualifiedAccess { .. } | ExprKind::Call { .. } | ExprKind::CallableReference { .. } | ExprKind::ComponentCall { .. } | ExprKind::DelegatedConstructorCall { .. } => {
            match resolved_callable(e) {
                Some(t) => t,
                None => return,
            }
        }
        ExprKind::Assignment { .. } => {
            let Some(property) = assigned_property(e) else { return };
            let Some(setter) = property.data().accessors.get().and_then(|a| a.setter) else { return };
            if e.expr.source.node.is_none() {
                return;
            }
            if !ctx.inline_body_suppressed {
                InlineBody { ctx, inline_function }.check_visibility_and_access(e, setter, Some(property), reporter);
                check_recursion(ctx, inline_function, setter, e.expr.source, reporter);
            }
            return;
        }
        _ => return,
    };
    if e.expr.source.node.is_none() {
        return;
    }
    let body = InlineBody { ctx, inline_function };
    if !ctx.inline_body_suppressed {
        body.check_visibility_and_access(e, target, None, reporter);
        check_recursion(ctx, inline_function, target, e.expr.source, reporter);
    }
    body.check_inlinable_parameters(e, target, reporter);
}

/// Whether the checked element is inside the legacy `contract { }` call of the innermost
/// containing function or accessor.
fn is_inside_contract_call(ctx: &CheckerContext<'_>) -> bool {
    let Some((body, call)) = ctx.containing_declarations.iter().rev().find_map(|c| {
        let (body, contract) = match &c.decl.kind {
            DeclKind::Function(f) => (f.body, f.contract.as_deref()),
            DeclKind::PropertyAccessor(a) => (a.body, a.contract.as_deref()),
            DeclKind::Class(_) | DeclKind::AnonymousObject(_) => return Some(None),
            _ => return None,
        };
        Some(match (body, contract) {
            (Some(b), Some(ktrs_sema::hir::ContractDescription::LegacyRaw { contract_call, .. })) => Some((b.body, *contract_call)),
            _ => None,
        })
    }).flatten() else {
        return false;
    };
    ctx.calls_or_assignments.iter().any(|&(b, id)| b == Some(body) && id == call)
}

/// The property assigned by an assignment (`calleeReference?.toResolvedCallableSymbol() as?
/// FirPropertySymbol`).
fn assigned_property(e: &ExprNode<'_>) -> Option<CallableSymbol> {
    let ExprKind::Assignment { lvalue: lhs, .. } = &e.expr.kind else { return None };
    let c = resolved_callable(&e.at(*lhs))?;
    (c.kind() == CallableKind::Property).then_some(c)
}

/// `checkRecursion`.
fn check_recursion(ctx: &CheckerContext<'_>, inline_function: CallableSymbol, target: CallableSymbol, source: Source, reporter: &mut Reporter<'_>) {
    if target == inline_function {
        reporter.report(source, "RECURSION_IN_INLINE", vec![symbol_renderer::callable(ctx.r, ctx.session, target)]);
    }
}

struct InlineBody<'c, 'a> {
    ctx: &'c CheckerContext<'a>,
    inline_function: CallableSymbol,
}

/// `EffectiveVisibility.publicApi`.
fn public_api(v: EV) -> bool {
    matches!(v, EV::Public | EV::Protected(_) | EV::ProtectedBound)
}

/// `EffectiveVisibility.privateApi`.
fn private_api(v: EV) -> bool {
    matches!(v, EV::PrivateInClass | EV::PrivateInFile)
}

impl InlineBody<'_, '_> {
    /// `publishedApiEffectiveVisibility ?: effectiveVisibility` of a callable; an accessor takes
    /// the published visibility of its property (`property`, or the containing property).
    /// `None` (not checked) for declarations whose recorded visibility is not modelled here:
    /// SAM constructors through type aliases, type alias constructors, intersection and
    /// delegated members, plugin members.
    fn published_effective_visibility(&self, c: CallableSymbol, property: Option<CallableSymbol>) -> Option<EV> {
        use ktrs_sema::symbols::{Origin, SyntheticKind as K};
        let ctx = self.ctx;
        let mut c = c;
        loop {
            match c.data().origin {
                Origin::Synthetic { kind: K::FakeOverride | K::SubstitutionOverrideCallSite, .. } => c = c.data().original?,
                // The SAM constructor of a fun interface has the interface's status
                // (`buildSamConstructorForRegularClass`).
                Origin::Synthetic { kind: K::SamConstructor, .. } if c.data().original.is_none() => {
                    let class = c.data().return_type.get()?.class_id().and_then(|id| self.ctx.r.class_like(self.ctx.session, id))?;
                    return self.class_published_effective_visibility(class);
                }
                Origin::Synthetic { kind: K::SamConstructor | K::TypeAliasConstructor | K::IntersectionOverride | K::Delegated, .. } | Origin::Plugin { .. } => return None,
                _ => break,
            }
        }
        let vis = Visibilities::new(ctx);
        let normal = vis.of_callable(c)?;
        if crate::calls::symbol_utils::is_local(c) {
            return Some(normal);
        }
        let c = match c.kind() {
            CallableKind::PropertyAccessor => property.or_else(|| self.containing_property_of(c)).unwrap_or(c),
            _ => c,
        };
        let published = |annotations: Option<&[ktrs_sema::symbols::AnnotationValue]>| {
            let id = ktrs_sema::standard::standard_class_ids().annotations.published_api;
            annotations.is_some_and(|a| a.iter().any(|x| x.class_id == id))
        };
        let status = c.data().status.get()?;
        self.with_published_api(normal, status.visibility, published(c.data().annotations.get().map(|a| &a[..])), c.data().dispatch_class)
    }

    /// `publishedApiEffectiveVisibility ?: effectiveVisibility` of a class (a companion object
    /// accessed through its qualifier).
    fn class_published_effective_visibility(&self, class: ktrs_sema::symbols::ClassSymbol) -> Option<EV> {
        let normal = Visibilities::new(self.ctx).of_class(class)?;
        if class.class_id().is_local() {
            return Some(normal);
        }
        let id = ktrs_sema::standard::standard_class_ids().annotations.published_api;
        let published = class.data().annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id == id));
        let status = class.data().status.get()?;
        self.with_published_api(normal, status.visibility, published, class.class_id().outer())
    }

    /// The effective visibility of a declaration of visibility `visibility` in `container`
    /// (`normal` without `@PublishedApi`), with `@PublishedApi` of the declaration
    /// (`annotated`) and its containing classes taken into account.
    fn with_published_api(&self, normal: EV, visibility: Visibility, annotated: bool, container: Option<ktrs_sema::name::ClassId>) -> Option<EV> {
        let ctx = self.ctx;
        let vis = Visibilities::new(ctx);
        let published = |annotations: Option<&[ktrs_sema::symbols::AnnotationValue]>| {
            let id = ktrs_sema::standard::standard_class_ids().annotations.published_api;
            annotations.is_some_and(|a| a.iter().any(|x| x.class_id == id))
        };
        let self_published = annotated && visibility == Visibility::Internal;
        // Containing classes, outermost first, with their published flags.
        let mut chain = Vec::new();
        let mut next = container;
        while let Some(id) = next {
            if id.is_local() {
                return Some(normal);
            }
            let class = ctx.r.class_like(ctx.session, id)?;
            let st = class.data().status.get()?;
            let p = published(class.data().annotations.get().map(|a| &a[..])) && st.visibility == Visibility::Internal;
            chain.push((id, st.visibility, p));
            next = id.outer();
        }
        if !self_published && !chain.iter().any(|(_, _, p)| *p) {
            return Some(normal);
        }
        let mut ev = EV::Public;
        for (id, v, p) in chain.iter().rev() {
            let own = if *p { EV::Public } else { to_effective_visibility(*v, id.outer(), true) };
            ev = lower_bound(&vis, ev, own);
        }
        let own = if self_published { EV::Public } else { to_effective_visibility(visibility, container, false) };
        Some(lower_bound(&vis, ev, own))
    }

    /// The property of an accessor among the containing declarations.
    fn containing_property_of(&self, accessor: CallableSymbol) -> Option<CallableSymbol> {
        self.ctx.containing_declarations.iter().rev().find_map(|c| match (c.symbol, &c.decl.kind) {
            (Some(Sym::Callable(p)), DeclKind::Property(_)) => {
                p.data().accessors.get().filter(|a| a.getter == Some(accessor) || a.setter == Some(accessor)).map(|_| p)
            }
            _ => None,
        })
    }

    /// `checkVisibilityAndAccess` with `checkAccessedDeclaration`; `property`: the property of
    /// an accessed setter.
    fn check_visibility_and_access(&self, e: &ExprNode<'_>, called: CallableSymbol, property: Option<CallableSymbol>, reporter: &mut Reporter<'_>) {
        let ctx = self.ctx;
        // Access of a backing field (e.g. from a getter) is not important (`BACKING_FIELD`).
        let is_backing_field = match called.data().origin {
            ktrs_sema::symbols::Origin::Source { file, decl, .. } => matches!(ctx.r.hir_file(file).decl(decl).kind, DeclKind::BackingField { .. }),
            ktrs_sema::symbols::Origin::Local { .. } => false,
            _ => false,
        };
        if called.name().as_str() == "field" || is_backing_field {
            return;
        }
        let Some(inline_ev) = self.published_effective_visibility(self.inline_function, None) else { return };
        let Some(recorded) = self.published_effective_visibility(called, property) else { return };
        // `accessedDeclarationEffectiveVisibility`.
        let accessed = if recorded == EV::Local || self.is_reachable_due_to_local_dispatch_receiver(e, recorded) { EV::Public } else { recorded };
        let source = e.expr.source;
        let should_report_non_public = |v: EV| public_api(inline_ev) && !public_api(v) && v != EV::Local;
        if should_report_non_public(accessed) {
            let factory = self.non_public_call_factory(e, called);
            reporter.report(source, factory, vec![symbol_kind(called).into(), symbol_kind(self.inline_function).into()]);
        } else if !private_api(inline_ev) && is_inside_private_class(ctx, called) {
            reporter.report(
                source,
                "PRIVATE_CLASS_MEMBER_FROM_INLINE",
                vec![symbol_renderer::callable(ctx.r, ctx.session, called), symbol_renderer::callable(ctx.r, ctx.session, self.inline_function)],
            );
        }
        if public_api(inline_ev) && public_api(accessed) {
            self.check_super_calls(e, called, reporter);
        }
        let is_constructor_call = called.kind() == CallableKind::Constructor;
        if public_api(inline_ev)
            && public_api(accessed)
            && inline_ev.to_visibility() != Visibility::Protected
            && accessed.to_visibility() == Visibility::Protected
            && !matches!(e.expr.kind, ExprKind::DelegatedConstructorCall { .. })
        {
            let factory = if is_constructor_call { "PROTECTED_CONSTRUCTOR_CALL_FROM_PUBLIC_INLINE" } else { "PROTECTED_CALL_FROM_PUBLIC_INLINE_ERROR" };
            reporter.report(source, factory, vec![symbol_kind(self.inline_function).into(), symbol_renderer::callable(ctx.r, ctx.session, called)]);
        }
    }

    /// `checkAccessedDeclaration` of a class (a companion object accessed through its
    /// qualifier, which has no dispatch receiver).
    fn check_accessed_class_declaration(&self, class: ktrs_sema::symbols::ClassSymbol, source: Source, reporter: &mut Reporter<'_>) {
        let ctx = self.ctx;
        let Some(inline_ev) = self.published_effective_visibility(self.inline_function, None) else { return };
        let Some(recorded) = self.class_published_effective_visibility(class) else { return };
        let accessed = if recorded == EV::Local { EV::Public } else { recorded };
        if public_api(inline_ev) && !public_api(accessed) && accessed != EV::Local {
            reporter.report(source, "NON_PUBLIC_CALL_FROM_PUBLIC_INLINE", vec!["object".into(), symbol_kind(self.inline_function).into()]);
            return;
        }
        // `isInsidePrivateClass`: the containing class is private.
        let in_private_class = class.class_id().outer().and_then(|o| ctx.r.class_like(ctx.session, o)).and_then(|o| o.data().status.get()).is_some_and(|s| matches!(s.visibility, Visibility::Private | Visibility::PrivateToThis));
        if !private_api(inline_ev) && in_private_class {
            reporter.report(
                source,
                "PRIVATE_CLASS_MEMBER_FROM_INLINE",
                vec![symbol_renderer::symbol(ctx.r, ctx.session, Sym::Class(class)), symbol_renderer::callable(ctx.r, ctx.session, self.inline_function)],
            );
        }
    }

    /// `checkSuperCalls`: `super.member` where `super` is not that of a class declared in the
    /// inline function.
    fn check_super_calls(&self, e: &ExprNode<'_>, called: CallableSymbol, reporter: &mut Reporter<'_>) {
        let access = match &e.expr.kind {
            ExprKind::QualifiedAccess { resolved, .. } | ExprKind::Call { resolved, .. } => resolved.as_deref(),
            _ => None,
        };
        let Some(receiver) = access.and_then(|a| a.dispatch_receiver) else { return };
        let receiver = e.at(receiver);
        let ExprKind::QualifiedAccess { callee: ktrs_sema::hir::Reference::Super { .. }, resolved, .. } = &receiver.expr.kind else { return };
        // `receiver.dispatchReceiver?.resolvedType`: the class `super` belongs to.
        let Some(owner) = resolved.as_deref().and_then(|r| r.dispatch_receiver).and_then(|d| e.at(d).ty()) else { return };
        let Some(class) = fully_expanded(self.ctx, owner).lower_bound_if_flexible().class_id() else { return };
        // `isDefinedInInlineFunction`: an anonymous object or a local class.
        if !class.is_local() {
            reporter.report(receiver.expr.source, "SUPER_CALL_FROM_PUBLIC_INLINE", vec![symbol_kind(called).into()]);
        }
    }

    /// `isReachableDueToLocalDispatchReceiver`: the dispatch receiver is of a local class from
    /// which a declaration of visibility `accessed` is reachable as a protected member.
    fn is_reachable_due_to_local_dispatch_receiver(&self, e: &ExprNode<'_>, accessed: EV) -> bool {
        let access = match &e.expr.kind {
            ExprKind::QualifiedAccess { resolved, .. } | ExprKind::Call { resolved, .. } | ExprKind::CallableReference { resolved, .. } | ExprKind::ComponentCall { resolved, .. } => resolved.as_deref(),
            _ => None,
        };
        let Some(receiver) = access.and_then(|a| a.dispatch_receiver) else { return false };
        let Some(t) = e.at(receiver).ty() else { return false };
        let Some(class) = fully_expanded(self.ctx, t).lower_bound_if_flexible().class_id().filter(|c| c.is_local()) else { return false };
        let vis = Visibilities::new(self.ctx);
        matches!(vis.relation(EV::Protected(Some(class)), accessed), Permissiveness::Same | Permissiveness::Less)
    }

    /// `getNonPublicCallFromPublicInlineFactory` (`ProhibitPrivateOperatorCallInInline` is
    /// enabled since 2.1).
    fn non_public_call_factory(&self, e: &ExprNode<'_>, called: CallableSymbol) -> &'static str {
        if is_inline(called) {
            return "NON_PUBLIC_INLINE_CALL_FROM_PUBLIC_INLINE";
        }
        if called.kind() == CallableKind::Property {
            let accessors = called.data().accessors.get();
            let assigned = matches!(e.expr.kind, ExprKind::Assignment { .. }) || self.is_assignment_lhs(e);
            if assigned && accessors.and_then(|a| a.setter).is_some_and(is_inline) {
                return "NON_PUBLIC_INLINE_CALL_FROM_PUBLIC_INLINE";
            } else if accessors.and_then(|a| a.getter).is_some_and(is_inline) {
                return "NON_PUBLIC_INLINE_CALL_FROM_PUBLIC_INLINE";
            }
        }
        "NON_PUBLIC_CALL_FROM_PUBLIC_INLINE"
    }

    /// The access is the lhs of the containing assignment.
    fn is_assignment_lhs(&self, e: &ExprNode<'_>) -> bool {
        let Some(&(body, id)) = self.ctx.calls_or_assignments.last() else { return false };
        let Some(arena) = arena_of(self.ctx, e.arena, body) else { return false };
        arena.body_id() == e.arena.body_id() && matches!(&arena.expr(id).kind, ExprKind::Assignment { lvalue, .. } if *lvalue == e.id)
    }

    /// `InlinableParameterContext.check`.
    fn check_inlinable_parameters(&self, e: &ExprNode<'_>, target: CallableSymbol, reporter: &mut Reporter<'_>) {
        let ctx = self.ctx;
        let Some(params) = self.inlinable_parameters() else { return };
        if params.iter().any(|p| p.symbol == Some(target)) && !self.part_of_call(e) {
            reporter.report(e.expr.source, "USAGE_IS_NOT_INLINABLE", vec![symbol_renderer::callable(ctx.r, ctx.session, target)]);
        }
        let access = match &e.expr.kind {
            ExprKind::QualifiedAccess { resolved, .. } | ExprKind::Call { resolved, .. } | ExprKind::CallableReference { resolved, .. } | ExprKind::ComponentCall { resolved, .. } => resolved.as_deref(),
            _ => None,
        };
        if let Some(a) = access {
            for receiver in a.dispatch_receiver.iter().chain(&a.extension_receiver) {
                self.check_receiver(e, *receiver, target, &params, reporter);
            }
        }
        if matches!(e.expr.kind, ExprKind::Call { .. } | ExprKind::ComponentCall { .. } | ExprKind::DelegatedConstructorCall { .. }) {
            self.check_arguments_of_call(e, target, &params, reporter);
        }
    }

    /// The inlinable value parameters of the inline function.
    fn inlinable_parameters(&self) -> Option<Vec<&'static ValueParam>> {
        let sig = self.inline_function.data().signature.get()?;
        Some(sig.value_parameters.iter().filter(|p| is_inlinable(self.ctx, p)).collect())
    }

    /// `checkReceiver`.
    fn check_receiver(&self, e: &ExprNode<'_>, receiver: ExprId, target: CallableSymbol, params: &[&ValueParam], reporter: &mut Reporter<'_>) {
        let ctx = self.ctx;
        let r = unwrap_error_expression(e.at(receiver));
        let Some(symbol) = resolved_callable(&r) else { return };
        let Some(param) = params.iter().find(|p| p.symbol == Some(symbol)) else { return };
        let source = if r.expr.source.node.is_none() { e.expr.source } else { r.expr.source };
        if !is_invoke_of_some_function_type(ctx, target) || matches!(e.expr.kind, ExprKind::CallableReference { .. }) {
            reporter.report(source, "USAGE_IS_NOT_INLINABLE", vec![symbol_renderer::callable(ctx.r, ctx.session, symbol)]);
        } else if !param.is_crossinline && !self.is_non_local_return_allowed() {
            reporter.report(source, "NON_LOCAL_RETURN_NOT_ALLOWED", vec![symbol_renderer::callable(ctx.r, ctx.session, symbol)]);
        }
    }

    /// `checkArgumentsOfCall`.
    fn check_arguments_of_call(&self, e: &ExprNode<'_>, target: CallableSymbol, params: &[&ValueParam], reporter: &mut Reporter<'_>) {
        let ctx = self.ctx;
        if ctx.is_contract_body {
            return;
        }
        if !matches!(target.kind(), CallableKind::Function | CallableKind::Constructor | CallableKind::PropertyAccessor | CallableKind::AnonymousFunction) {
            return;
        }
        let access = match &e.expr.kind {
            ExprKind::Call { resolved, .. } | ExprKind::ComponentCall { resolved, .. } | ExprKind::DelegatedConstructorCall { resolved, .. } => resolved.as_deref(),
            _ => None,
        };
        let Some(mapping) = access.and_then(|a| a.argument_mapping.as_ref()) else { return };
        let Some(called_signature) = target.data().signature.get() else { return };
        for m in mapping.iter() {
            let argument = unwrap_error_expression(e.at(m.expr));
            let Some(symbol) = resolved_callable(&argument) else { continue };
            let Some(original) = params.iter().find(|p| p.symbol == Some(symbol)) else { continue };
            let Some(value_parameter) = called_signature.value_parameters.get(m.parameter as usize) else { continue };
            let factory = if is_inline(target) {
                if !is_inlinable(ctx, value_parameter) {
                    "USAGE_IS_NOT_INLINABLE"
                } else if !original.is_crossinline && (value_parameter.is_crossinline || !self.is_non_local_return_allowed()) {
                    "NON_LOCAL_RETURN_NOT_ALLOWED"
                } else {
                    continue;
                }
            } else {
                "USAGE_IS_NOT_INLINABLE"
            };
            reporter.report(argument.expr.source, factory, vec![symbol_renderer::callable(ctx.r, ctx.session, symbol)]);
        }
    }

    /// `partOfCall`: the access is the explicit receiver or an argument of the containing call.
    fn part_of_call(&self, e: &ExprNode<'_>) -> bool {
        let Some(&(body, id)) = self.ctx.calls_or_assignments.last() else { return false };
        if body != e.arena.body_id() {
            return false;
        }
        let container = e.at(id);
        match &container.expr.kind {
            ExprKind::QualifiedAccess { explicit_receiver: Some(r), .. } | ExprKind::CallableReference { explicit_receiver: Some(r), .. } if unwrap_error_expression(e.at(*r)).id == e.id => true,
            ExprKind::Call { explicit_receiver, arguments, resolved, callee, .. } => {
                if explicit_receiver.is_some_and(|r| unwrap_error_expression(e.at(r)).id == e.id) {
                    return true;
                }
                // The receiver of an implicit `invoke` (`11.ext(11)` is `ext.invoke(11, 11)`).
                if resolved.as_deref().is_some_and(|a| a.dispatch_receiver.is_some_and(|r| unwrap_error_expression(e.at(r)).id == e.id)) {
                    return true;
                }
                // An unresolved or inapplicable call: its receiver and arguments are not known
                // as upstream has them.
                if !matches!(callee, ktrs_sema::hir::Reference::ResolvedNamed { .. }) {
                    return true;
                }
                let mapped = resolved.as_deref().and_then(|a| a.argument_mapping.as_ref());
                match mapped {
                    Some(m) => m.iter().any(|a| unwrap_error_expression(e.at(a.expr)).id == e.id),
                    None => arguments.iter().any(|a| unwrap_error_expression(e.at(a.expr)).id == e.id),
                }
            }
            ExprKind::DelegatedConstructorCall { arguments, resolved, .. } => {
                let mapped = resolved.as_deref().and_then(|a| a.argument_mapping.as_ref());
                match mapped {
                    Some(m) => m.iter().any(|a| unwrap_error_expression(e.at(a.expr)).id == e.id),
                    None => arguments.iter().any(|a| unwrap_error_expression(e.at(a.expr)).id == e.id),
                }
            }
            _ => false,
        }
    }

    /// `isNonLocalReturnAllowed`.
    fn is_non_local_return_allowed(&self) -> bool {
        let ctx = self.ctx;
        let declarations = &ctx.containing_declarations;
        let Some(index) = declarations.iter().position(|c| c.symbol == Some(Sym::Callable(self.inline_function))) else { return true };
        for c in &declarations[index + 1..] {
            match &c.decl.kind {
                DeclKind::AnonymousFunction(_) => {}
                DeclKind::Function(_) | DeclKind::Constructor(_) | DeclKind::PropertyAccessor(_) | DeclKind::Class(_) | DeclKind::AnonymousObject(_) => return false,
                _ => continue,
            }
            let Some((callee, parameter)) = self.call_and_parameter_of_lambda(c) else { return false };
            if !is_inline(callee) && !is_array_lambda_constructor(callee) {
                return false;
            }
            if parameter.is_noinline || parameter.is_crossinline {
                return false;
            }
        }
        true
    }

    /// `extractCallAndParameter`: the call (on `callsOrAssignments`) that takes the lambda `c`
    /// as an argument, and the parameter it is mapped to.
    fn call_and_parameter_of_lambda(&self, c: &Containing<'_>) -> Option<(CallableSymbol, &'static ValueParam)> {
        let ctx = self.ctx;
        for &(body, id) in &ctx.calls_or_assignments {
            if body != c.arena.body_id() {
                continue;
            }
            let call = c.arena.expr(id);
            let ExprKind::Call { resolved: Some(a), .. } = &call.kind else { continue };
            let Some(mapping) = a.argument_mapping.as_ref() else { continue };
            for m in mapping.iter() {
                if matches!(c.arena.expr(m.expr).kind, ExprKind::AnonymousFunction(d) if d == c.id) {
                    let callee = resolved_callable(&ExprNode::new(c.arena, id))?;
                    let parameter = callee.data().signature.get()?.value_parameters.get(m.parameter as usize)?;
                    return Some((callee, parameter));
                }
            }
        }
        None
    }
}

fn lower_bound(vis: &Visibilities<'_, '_>, a: EV, b: EV) -> EV {
    match vis.relation(a, b) {
        Permissiveness::Same | Permissiveness::Less => a,
        Permissiveness::More => b,
        Permissiveness::Unknown => match (a, b) {
            (EV::Protected(_), EV::Internal) | (EV::Internal, EV::Protected(_)) => EV::InternalProtectedBound,
            _ => EV::PrivateInClass,
        },
    }
}

/// `isArrayLambdaConstructor`: `Array(size) { }` and the primitive array constructors.
fn is_array_lambda_constructor(c: CallableSymbol) -> bool {
    if c.kind() != CallableKind::Constructor {
        return false;
    }
    let ids = ktrs_sema::standard::standard_class_ids();
    c.data().dispatch_class.is_some_and(|k| k == ids.array || ids.primitive_array_type_by_element_type.values().any(|a| *a == k))
        && c.data().signature.get().is_some_and(|s| s.value_parameters.len() == 2)
}

/// `isInvokeOfSomeFunctionType`.
fn is_invoke_of_some_function_type(ctx: &CheckerContext<'_>, c: CallableSymbol) -> bool {
    c.kind() == CallableKind::Function
        && c.name().as_str() == "invoke"
        && c.data().dispatch_class.is_some_and(|k| FunctionTypeKind::of_class_id(k).is_some() || ctx.r.class_like(ctx.session, k).is_none())
}

/// `unwrapErrorExpression` (and smart casts, which are expressions of the same access).
fn unwrap_error_expression<'a>(e: ExprNode<'a>) -> ExprNode<'a> {
    match &e.expr.kind {
        ExprKind::Error { expression: Some(x), .. } => unwrap_error_expression(e.at(*x)),
        ExprKind::SmartCast { original, .. } => unwrap_error_expression(e.at(*original)),
        _ => e,
    }
}

/// `isInsidePrivateClass`.
fn is_inside_private_class(ctx: &CheckerContext<'_>, c: CallableSymbol) -> bool {
    let Some(owner) = c.data().dispatch_class else { return false };
    // Not for a class declared in the inline function itself (kotlinc 2.4.21 accepts the
    // constructor call of a `private inner class` of an object literal there).
    if owner.is_local() {
        return false;
    }
    let Some(class) = ctx.r.class_like(ctx.session, owner) else { return false };
    let status = ctx.r.class_status(class);
    if matches!(status.visibility, Visibility::Private | Visibility::PrivateToThis) {
        return true;
    }
    if status.has(sf::COMPANION) {
        // The companion's own containing class.
        if let Some(outer) = owner.outer().and_then(|o| ctx.r.class_like(ctx.session, o)) {
            return matches!(ctx.r.class_status(outer).visibility, Visibility::Private | Visibility::PrivateToThis);
        }
    }
    false
}

/// `FirDiagnosticRenderers.SYMBOL_KIND` of a callable.
fn symbol_kind(c: CallableSymbol) -> &'static str {
    match c.kind() {
        CallableKind::PropertyAccessor => "property accessor",
        CallableKind::Constructor => "constructor",
        CallableKind::Function | CallableKind::AnonymousFunction => "function",
        CallableKind::Property => "property",
        CallableKind::Field => "field",
        CallableKind::EnumEntry => "enum entry",
        CallableKind::ValueParameter => "value parameter",
        _ => "declaration",
    }
}

// ---------------------------------------------- FirInlineExposedLessVisibleType*Checker

/// `InlineFunctionBodyContext.lessVisibleVisibilityOrNull` with `isLessVisibleThanInlineFunction`:
/// the effective visibility of a class-like symbol when it is less visible than the inline
/// function (`inline_ev`).
fn less_visible_visibility(ctx: &CheckerContext<'_>, class: ktrs_sema::symbols::ClassSymbol, ignore_local: bool, inline_ev: EV) -> Option<EV> {
    if class.class_id().is_local() && ignore_local {
        return None;
    }
    // `publishedApiEffectiveVisibility ?: effectiveVisibility`.
    let vis = Visibilities::new(ctx);
    let published_id = ktrs_sema::standard::standard_class_ids().annotations.published_api;
    let published = |c: ktrs_sema::symbols::ClassSymbol| {
        c.data().annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id == published_id)) && c.data().status.get().is_some_and(|s| s.visibility == Visibility::Internal)
    };
    let mut chain = Vec::new();
    let mut next = Some(class);
    while let Some(c) = next {
        if c.class_id().is_local() {
            chain.clear();
            break;
        }
        chain.push(c);
        next = c.class_id().outer().and_then(|o| ctx.r.class_like(ctx.session, o));
    }
    let ev = if chain.iter().any(|c| published(*c)) {
        let mut ev = EV::Public;
        for c in chain.iter().rev() {
            let own = if published(*c) { EV::Public } else { to_effective_visibility(c.data().status.get()?.visibility, c.class_id().outer(), true) };
            ev = lower_bound(&vis, ev, own);
        }
        ev
    } else {
        vis.of_class(class)?
    };
    if ev == EV::Local && private_api(inline_ev) {
        return None;
    }
    matches!(vis.relation(ev, inline_ev), Permissiveness::Less | Permissiveness::Unknown).then_some(ev)
}

/// `context.callsOrAssignments.any { it is FirAnnotation }`.
fn inside_annotation(ctx: &CheckerContext<'_>, current: Arena<'_>) -> bool {
    ctx.calls_or_assignments.iter().any(|(body, e)| arena_of(ctx, current, *body).is_some_and(|a| matches!(a.expr(*e).kind, ExprKind::AnnotationCall { .. })))
}

/// The class-like symbol of a type as written (`toClassLikeSymbol`: a type alias is one).
fn class_like_of(ctx: &CheckerContext<'_>, t: TypeId) -> Option<ktrs_sema::symbols::ClassSymbol> {
    t.lower_bound_if_flexible().class_id().and_then(|id| ctx.r.class_like(ctx.session, id))
}

/// `FirInlineExposedLessVisibleTypeChecker`: a type ref in an inline declaration names a class
/// less visible than the declaration.
pub fn inline_exposed_less_visible_type_checker(ctx: &CheckerContext<'_>, t: &crate::checkers::context::TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(inline_function) = ctx.inline_function.filter(|_| !ctx.inline_body_suppressed) else { return };
    let Some(ty) = t.ty else { return };
    if inside_annotation(ctx, t.arena) {
        return;
    }
    let Some(inline_ev) = (InlineBody { ctx, inline_function }).published_effective_visibility(inline_function, None) else { return };
    let expanded = fully_expanded(ctx, ty);
    let Some(class) = class_like_of(ctx, expanded) else { return };
    let Some(ev) = less_visible_visibility(ctx, class, true, inline_ev) else { return };
    reporter.report_deprecation(t.type_ref.source, "LESS_VISIBLE_TYPE_ACCESS_IN_INLINE", vec![ev.render(), crate::checkers::renderers::render_type(expanded), inline_ev.render()], ctx.language());
}

/// `FirInlineExposedLessVisibleTypeQualifiedAccessChecker`: the signature of a declaration
/// accessed from a non-public inline declaration has a type less visible than it.
pub fn inline_exposed_less_visible_type_qualified_access_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(inline_function) = ctx.inline_function.filter(|_| !ctx.inline_body_suppressed) else { return };
    let resolved = match &e.expr.kind {
        ExprKind::QualifiedAccess { resolved, .. } | ExprKind::Call { resolved, .. } | ExprKind::CallableReference { resolved, .. } | ExprKind::ComponentCall { resolved, .. } => resolved.as_deref(),
        _ => return,
    };
    let Some(symbol) = resolved_callable(e) else { return };
    let Some(inline_ev) = (InlineBody { ctx, inline_function }).published_effective_visibility(inline_function, None) else { return };
    // Public functions get other diagnostics.
    if inline_ev == EV::Public || inside_annotation(ctx, e.arena) {
        return;
    }
    let vis = Visibilities::new(ctx);
    // A value parameter is not a local declaration (its signature type is checked).
    if symbol.kind() != CallableKind::ValueParameter && vis.of_callable(symbol) == Some(EV::Local) {
        return;
    }
    let report_if_less_visible = |t: TypeId, ignore_local: bool, reporter: &mut Reporter<'_>| {
        let mut types = Vec::new();
        for_each_type(fully_expanded(ctx, t), &mut types);
        for ty in types {
            let Some(class) = class_like_of(ctx, ty) else { continue };
            let Some(ev) = less_visible_visibility(ctx, class, ignore_local, inline_ev) else { continue };
            reporter.report_deprecation(
                e.expr.source,
                "LESS_VISIBLE_TYPE_IN_INLINE_ACCESSED_SIGNATURE",
                vec![symbol_renderer::symbol(ctx.r, ctx.session, Sym::Callable(symbol)), ev.render(), crate::checkers::renderers::render_type(ty), inline_ev.render()],
                ctx.language(),
            );
        }
    };
    let data = symbol.data();
    if let Some(s) = data.signature.get() {
        for p in s.context_parameters.iter() {
            report_if_less_visible(p.ty, false, reporter);
        }
        if let Some(r) = s.receiver {
            report_if_less_visible(r, false, reporter);
        }
        if matches!(symbol.kind(), CallableKind::Function | CallableKind::Constructor | CallableKind::AnonymousFunction | CallableKind::PropertyAccessor) {
            for p in s.value_parameters.iter() {
                report_if_less_visible(p.ty, false, reporter);
            }
        }
    }
    for p in data.type_parameters.iter() {
        if let Some(bounds) = p.data().bounds.get() {
            for b in bounds.iter() {
                report_if_less_visible(*b, false, reporter);
            }
        }
    }
    if let Some(t) = data.return_type.get() {
        report_if_less_visible(*t, false, reporter);
    }
    if let Some(receiver) = resolved.and_then(|r| r.dispatch_receiver).filter(|r| !is_unbound_reference_qualifier(e, *r)) {
        let receiver = e.at(receiver);
        let ty = match &receiver.expr.kind {
            // `resolvedSymbolOrCompanionSymbol()?.defaultType()`.
            ExprKind::ResolvedQualifier(q) => q.accessed_object.or(q.symbol).filter(|c| matches!(c.data().like, ktrs_sema::symbols::ClassLikeKind::Class(_))).map(crate::member_scopes::default_type),
            _ => receiver.ty(),
        };
        if let Some(ty) = ty {
            report_if_less_visible(ty, true, reporter);
        }
    }
}

/// `ConeKotlinType.forEachType`.
fn for_each_type(t: TypeId, out: &mut Vec<TypeId>) {
    use ktrs_sema::types::TypeKind;
    out.push(t);
    match t.kind() {
        TypeKind::Flexible { lower, upper } => {
            for_each_type(*lower, out);
            for_each_type(*upper, out);
        }
        TypeKind::DefinitelyNotNull { original } => for_each_type(*original, out),
        TypeKind::Intersection { types, .. } => types.iter().for_each(|x| for_each_type(*x, out)),
        TypeKind::Class { args, .. } => args.iter().filter_map(|a| a.type_or_none()).for_each(|x| for_each_type(x, out)),
        _ => {}
    }
}

/// The class qualifier of an unbound callable reference (`C::member`) is not its dispatch
/// receiver (`FirCallableReferenceAccess.dispatchReceiver` is null).
fn is_unbound_reference_qualifier(access: &ExprNode<'_>, _receiver: ExprId) -> bool {
    let ExprKind::CallableReference { explicit_receiver: Some(explicit), .. } = &access.expr.kind else { return false };
    matches!(&crate::checkers::helpers::unwrap_smartcast(access.at(*explicit)).expr.kind, ExprKind::ResolvedQualifier(q) if q.accessed_object.is_none())
}

/// `FirExpression.isDispatchReceiver()`: the dispatch receiver of the enclosing access.
fn is_dispatch_receiver(ctx: &CheckerContext<'_>, e: &ExprNode<'_>) -> bool {
    let Some(parent) = ctx.containing_exprs.len().checked_sub(2).map(|i| e.at(ctx.containing_exprs[i])) else { return false };
    let resolved = match &parent.expr.kind {
        ExprKind::QualifiedAccess { resolved, .. } | ExprKind::Call { resolved, .. } | ExprKind::CallableReference { resolved, .. } | ExprKind::ComponentCall { resolved, .. } => resolved.as_deref(),
        _ => None,
    };
    resolved.and_then(|r| r.dispatch_receiver) == Some(e.id) && !is_unbound_reference_qualifier(&parent, e.id)
}

/// `FirInlineExposedLessVisibleTypeChecker.check(accessedClass.defaultType(), source)`.
fn check_accessed_class(ctx: &CheckerContext<'_>, class: ktrs_sema::symbols::ClassSymbol, source: Source, reporter: &mut Reporter<'_>) {
    let Some(inline_function) = ctx.inline_function.filter(|_| !ctx.inline_body_suppressed) else { return };
    let Some(inline_ev) = (InlineBody { ctx, inline_function }).published_effective_visibility(inline_function, None) else { return };
    let Some(ev) = less_visible_visibility(ctx, class, true, inline_ev) else { return };
    let ty = crate::member_scopes::default_type(class);
    reporter.report_deprecation(source, "LESS_VISIBLE_TYPE_ACCESS_IN_INLINE", vec![ev.render(), crate::checkers::renderers::render_type(ty), inline_ev.render()], ctx.language());
}

/// The less-visible type part of `FirInlineBodyResolvedQualifierChecker` and
/// `FirInlineExposedLessVisibleThisReceiverChecker`.
pub fn inline_exposed_less_visible_receiver_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    if ctx.inline_function.is_none() || e.expr.source.node.is_none() {
        return;
    }
    match &e.expr.kind {
        ExprKind::ResolvedQualifier(q) => {
            // `isExplicitParentOfResolvedQualifier`: the qualifier of a longer qualifier.
            let parent = ctx.containing_exprs.len().checked_sub(2).map(|i| e.at(ctx.containing_exprs[i]));
            if parent.is_some_and(|p| matches!(&p.expr.kind, ExprKind::ResolvedQualifier(outer) if outer.explicit_parent == Some(e.id))) {
                return;
            }
            let Some(class) = q.accessed_object.or(q.symbol).filter(|c| matches!(c.data().like, ktrs_sema::symbols::ClassLikeKind::Class(_))) else { return };
            if inside_annotation(ctx, e.arena) {
                return;
            }
            // `checkAccessedDeclaration` of a companion object (`resolvedSymbolOrCompanionSymbol`:
            // a type alias of the companion stays the alias).
            let resolved = if q.resolved_to_companion_object { q.accessed_object } else { q.symbol };
            if resolved == Some(class) && ctx.r.is_companion(class) && !ctx.inline_body_suppressed {
                if let Some(inline_function) = ctx.inline_function {
                    InlineBody { ctx, inline_function }.check_accessed_class_declaration(class, e.expr.source, reporter);
                }
            }
            if is_dispatch_receiver(ctx, e) {
                return;
            }
            check_accessed_class(ctx, class, e.expr.source, reporter);
        }
        ExprKind::QualifiedAccess { callee: ktrs_sema::hir::Reference::BoundThis(this), .. } => {
            let Some(ktrs_sema::hir::ThisOwner::Class(class)) = this.bound else { return };
            if !ctx.r.is_companion(class) || inside_annotation(ctx, e.arena) || is_dispatch_receiver(ctx, e) {
                return;
            }
            check_accessed_class(ctx, class, e.expr.source, reporter);
        }
        _ => {}
    }
}
