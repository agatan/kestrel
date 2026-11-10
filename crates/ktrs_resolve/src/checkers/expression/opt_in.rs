//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! expression/{FirOptInUsageBaseChecker,FirOptInUsageAccessChecker}.kt,
//! type/FirOptInUsageTypeRefChecker.kt and core/compiler.common/src/org/jetbrains/kotlin/resolve/
//! checkers/{OptInNames,OptInDiagnosticMessageProvider}.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. Opt-in inheritance (`SubclassOptInRequired`), override
//! propagation, `WasExperimental` and companion-specific deprecation warnings are not ported.

use ktrs_sema::hir::{Desugaring, ExprKind, Reference, ResolvedSymbol, SrcKind};
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{AnnotationValue, CallableKind, CallableSymbol, ClassSymbol, ConstValue};
use ktrs_sema::types::TypeId;
use ktrs_syntax::NodeId;

use crate::checkers::context::{Arena, CheckerContext, ExprNode, Reporter, Sym, TypeRefNode};

/// `Experimentality`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Experimentality {
    marker: ClassId,
    is_error: bool,
    message: Option<String>,
}

/// `loadExperimentalities` of the callables a file references, by (callable, from setter): a
/// file references the same callables many times, and most have none.
pub type Memo = std::cell::RefCell<rustc_hash::FxHashMap<(CallableSymbol, bool), std::rc::Rc<[Experimentality]>>>;

/// [`callable_experimentalities`] of a referenced callable (from a fresh walk), memoized.
fn referenced_callable_experimentalities(ctx: &CheckerContext<'_>, c: CallableSymbol, from_setter: bool) -> std::rc::Rc<[Experimentality]> {
    if let Some(r) = ctx.opt_in.borrow().get(&(c, from_setter)) {
        return r.clone();
    }
    let mut out = Vec::new();
    callable_experimentalities(ctx, c, from_setter, &mut out, &mut Vec::new());
    let r: std::rc::Rc<[Experimentality]> = out.into();
    ctx.opt_in.borrow_mut().insert((c, from_setter), r.clone());
    r
}

fn requires_opt_in() -> ClassId {
    ktrs_sema::class_id!("kotlin/RequiresOptIn")
}

fn opt_in() -> ClassId {
    ktrs_sema::class_id!("kotlin/OptIn")
}

fn annotations_of_class(c: ClassSymbol) -> &'static [AnnotationValue] {
    c.data().annotations.get().map(|a| &a[..]).unwrap_or(&[])
}

fn annotations_of_callable(c: CallableSymbol) -> &'static [AnnotationValue] {
    c.data().annotations.get().map(|a| &a[..]).unwrap_or(&[])
}

/// `loadExperimentalityForMarkerAnnotation`.
fn marker_experimentality(ctx: &CheckerContext<'_>, marker: ClassId) -> Option<Experimentality> {
    let class = ctx.r.class_like(ctx.session, marker)?;
    let r = annotations_of_class(class).iter().find(|a| a.class_id == requires_opt_in())?;
    let level = r.arguments.iter().find(|(n, _)| n.as_str() == "level").map(|(_, v)| v);
    let is_error = !matches!(level, Some(ConstValue::Enum(_, e)) if e.as_str() == "WARNING");
    let message = r.arguments.iter().find(|(n, _)| n.as_str() == "message").and_then(|(_, v)| if let ConstValue::String(s) = v { Some(s.to_string()) } else { None });
    Some(Experimentality { marker, is_error, message })
}

fn add_from_annotations(ctx: &CheckerContext<'_>, annotations: &[AnnotationValue], out: &mut Vec<Experimentality>) {
    for a in annotations {
        if let Some(e) = marker_experimentality(ctx, a.class_id) {
            if !out.contains(&e) {
                out.push(e);
            }
        }
    }
}

/// `ConeKotlinType.addExperimentalities`.
fn add_from_type(ctx: &CheckerContext<'_>, t: TypeId, out: &mut Vec<Experimentality>, visited: &mut Vec<Sym>) {
    let t = t.attrs().abbreviation.unwrap_or(t).lower_bound_if_flexible();
    let Some(id) = t.class_id() else { return };
    if let Some(c) = ctx.r.class_like(ctx.session, id) {
        class_experimentalities(ctx, c, out, visited);
    }
    for a in crate::checkers::helpers::fully_expanded(ctx, t).type_arguments() {
        if let Some(x) = a.type_or_none() {
            add_from_type(ctx, x, out, visited);
        }
    }
}

fn class_experimentalities(ctx: &CheckerContext<'_>, c: ClassSymbol, out: &mut Vec<Experimentality>, visited: &mut Vec<Sym>) {
    if visited.contains(&Sym::Class(c)) {
        return;
    }
    visited.push(Sym::Class(c));
    if let Some(outer) = c.class_id().outer().and_then(|o| ctx.r.class_like(ctx.session, o)) {
        class_experimentalities(ctx, outer, out, visited);
    }
    add_from_annotations(ctx, annotations_of_class(c), out);
}

/// `loadExperimentalities` of a callable.
fn callable_experimentalities(ctx: &CheckerContext<'_>, c: CallableSymbol, from_setter: bool, out: &mut Vec<Experimentality>, visited: &mut Vec<Sym>) {
    let c = crate::member_scopes::original_or_self(c);
    if visited.contains(&Sym::Callable(c)) {
        return;
    }
    visited.push(Sym::Callable(c));
    let d = c.data();
    if c.kind() == CallableKind::Constructor {
        if let Some(owner) = d.dispatch_class.and_then(|id| ctx.r.class_like(ctx.session, id)) {
            class_experimentalities(ctx, owner, out, visited);
        }
    } else {
        if let Some(t) = d.return_type.get() {
            add_from_type(ctx, *t, out, visited);
        }
        if let Some(r) = d.signature.get().and_then(|s| s.receiver) {
            add_from_type(ctx, r, out, visited);
        }
    }
    if matches!(c.kind(), CallableKind::Function | CallableKind::Constructor) {
        if let Some(sig) = d.signature.get() {
            for p in &sig.value_parameters {
                add_from_type(ctx, p.ty, out, visited);
            }
        }
    }
    if from_setter {
        if let Some(s) = d.accessors.get().and_then(|a| a.setter) {
            callable_experimentalities(ctx, s, false, out, visited);
        }
    }
    add_from_annotations(ctx, annotations_of_callable(c), out);
}

/// Whether `annotations` opt in to `marker` (`@Marker` or `@OptIn(Marker::class)`).
fn annotations_accept(annotations: &[AnnotationValue], marker: ClassId) -> bool {
    annotations.iter().any(|a| {
        a.class_id == marker
            || a.class_id == opt_in()
                && a.arguments.iter().any(|(_, v)| match v {
                    ConstValue::Class(t) => t.class_id() == Some(marker),
                    ConstValue::Array(xs) => xs.iter().any(|x| matches!(x, ConstValue::Class(t) if t.class_id() == Some(marker))),
                    _ => false,
                })
    })
}

/// `isExperimentalityAcceptableInContext`.
fn is_acceptable(ctx: &CheckerContext<'_>, arena: Option<Arena<'_>>, e: &Experimentality) -> bool {
    let fq = e.marker.as_fq_name().as_string();
    if ctx.settings.opt_in.iter().any(|o| *o == fq) {
        // The default settings opt in to nothing.
        crate::checkers::factory::mark_settings_dependent();
        return true;
    }
    for c in &ctx.containing_declarations {
        let annotations = match c.symbol {
            Some(Sym::Callable(s)) => annotations_of_callable(s),
            Some(Sym::Class(s)) => annotations_of_class(s),
            _ => &[],
        };
        if annotations_accept(annotations, e.marker) {
            return true;
        }
        // Members of local classes and anonymous objects keep their annotations in the body
        // arena (their symbols get none).
        if c.decl.annotations.iter().any(|a| annotation_call_accepts(ctx, a, c.arena.expr(*a), e.marker)) {
            return true;
        }
        // Generated declarations do not need opt-in (`isImplicitDeclaration`).
        if !c.decl.source.is_real() && !matches!(c.decl.source.kind, SrcKind::Desugared(Desugaring::PropertyFromParameter)) {
            return true;
        }
    }
    file_opts_in(ctx, e.marker) || arena.is_some_and(|a| statement_opts_in(ctx, a, e.marker))
}

/// `@file:OptIn(Marker::class)` / `@file:Marker`, matched by the written class name.
fn file_opts_in(ctx: &CheckerContext<'_>, marker: ClassId) -> bool {
    ctx.file.file_annotations.iter().any(|a| annotation_call_accepts(ctx, a, ctx.file.expr(*a), marker))
}

/// Annotated statements and expressions enclosing the checked one.
fn statement_opts_in(ctx: &CheckerContext<'_>, arena: Arena<'_>, marker: ClassId) -> bool {
    ctx.containing_exprs.iter().any(|e| arena.expr_annotations(*e).iter().any(|a| annotation_call_accepts(ctx, a, arena.expr(*a), marker)))
}

/// Whether an annotation call is `@Marker` or `@OptIn(Marker::class)`; written names are
/// compared when the call is not resolved.
fn annotation_call_accepts(ctx: &CheckerContext<'_>, _id: &ktrs_sema::hir::ExprId, call: &ktrs_sema::hir::Expr, marker: ClassId) -> bool {
    let ExprKind::AnnotationCall { callee, resolved, callee_source, .. } = &call.kind else { return false };
    let class = resolved.as_ref().and_then(|r| r.ty.class_id());
    let name_is = |id: ClassId| match class {
        Some(c) => c == id,
        None => callee.as_str() == id.short_name().as_str(),
    };
    if name_is(marker) {
        return true;
    }
    if !name_is(opt_in()) {
        return false;
    }
    // The marker classes are the `X::class` arguments: compare the written class names.
    let src = if call.source.node.is_none() { *callee_source } else { call.source };
    if src.node.is_none() {
        return false;
    }
    let text = ctx.tree.node_text(NodeId(src.node.0));
    let short = marker.short_name().as_str();
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == ':')).any(|t| {
        t.strip_suffix("::class").is_some_and(|n| n == short || n.ends_with(&format!(".{short}")) || n == marker.as_fq_name().as_string())
    })
}

fn report(ctx: &CheckerContext<'_>, arena: Option<Arena<'_>>, experimentalities: &[Experimentality], source: ktrs_sema::hir::Source, reporter: &mut Reporter<'_>) {
    for e in experimentalities {
        if is_acceptable(ctx, arena, e) {
            continue;
        }
        let fq = e.marker.as_fq_name().as_string();
        let verb = if e.is_error { "must" } else { "should" };
        let message = match &e.message {
            Some(m) if !m.trim().is_empty() => m.clone(),
            _ => format!("This declaration needs opt-in. Its usage {verb} be marked with '@{fq}' or '@OptIn({fq}::class)'"),
        };
        reporter.report(source, if e.is_error { "OPT_IN_USAGE_ERROR" } else { "OPT_IN_USAGE" }, vec![fq, message]);
    }
}

/// `FirOptInUsageAccessChecker`.
pub fn opt_in_usage_access_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    if matches!(e.expr.source.kind, SrcKind::Desugared(Desugaring::DataClassComponentFunction | Desugaring::DataClassCopyFunction | Desugaring::PropertyFromParameter)) {
        return;
    }
    if let Some(parent) = ctx.containing_exprs.len().checked_sub(2).map(|i| e.at(ctx.containing_exprs[i])) {
        if matches!(parent.expr.kind, ExprKind::Assignment { lvalue, .. } if lvalue == e.id) {
            return;
        }
    }
    let callee = match &e.expr.kind {
        ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } | ExprKind::CallableReference { callee, .. } => callee,
        ExprKind::Assignment { lvalue, .. } => match &e.at(*lvalue).expr.kind {
            ExprKind::QualifiedAccess { callee, .. } => {
                let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), .. } = callee else { return };
                let out = referenced_callable_experimentalities(ctx, *c, true);
                report(ctx, Some(e.arena), &out, e.at(*lvalue).expr.source, reporter);
                return;
            }
            _ => return,
        },
        ExprKind::DelegatedConstructorCall { callee, .. } => {
            // Class experimentalities are reported on the constructed type ref.
            let Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(c), source, .. } = callee else { return };
            let mut out = Vec::new();
            add_from_annotations(ctx, annotations_of_callable(*c), &mut out);
            report(ctx, Some(e.arena), &out, *source, reporter);
            return;
        }
        _ => return,
    };
    let symbol = match callee {
        Reference::ResolvedNamed { symbol, .. } => *symbol,
        _ => return,
    };
    match symbol {
        ResolvedSymbol::Callable(c) => report(ctx, Some(e.arena), &referenced_callable_experimentalities(ctx, c, false), e.expr.source, reporter),
        ResolvedSymbol::Class(c) => {
            let mut out = Vec::new();
            class_experimentalities(ctx, c, &mut out, &mut Vec::new());
            report(ctx, Some(e.arena), &out, e.expr.source, reporter);
        }
        ResolvedSymbol::TypeParameter(_) => {}
    }
}

/// `FirOptInUsageTypeRefChecker` (class and type alias references).
pub fn opt_in_usage_type_ref_checker(ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    if !t.type_ref.source.is_real() {
        return;
    }
    let Some(ty) = t.ty else { return };
    let ty = ty.attrs().abbreviation.unwrap_or(ty).lower_bound_if_flexible();
    let Some(c) = ty.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { return };
    let mut out = Vec::new();
    class_experimentalities(ctx, c, &mut out, &mut Vec::new());
    report(ctx, Some(t.arena), &out, t.type_ref.source, reporter);
}
