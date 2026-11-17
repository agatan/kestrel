//! `CheckShadowedImplicits` / `CheckDslScopeViolation` of compiler/fir/resolve/src/org/jetbrains/
//! kotlin/fir/resolve/calls/stages/ResolutionStages.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Not ported: `CheckReceiverShadowedByContextParameter` (context parameters are not enabled by
//! stable language versions before 2.4).

use rustc_hash::FxHashSet;

use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{CallableKind, ClassLikeKind};
use ktrs_sema::types::{TypeId, TypeKind};

use crate::tower_data::{ImplicitBoundSymbol, ImplicitValueKind, ImplicitValueRef};

use super::super::atoms::{AtomExpr, AtomRef};
use super::super::candidate::{Candidate, CheckerSink, ResolutionDiagnostic, StageResult};
use super::super::symbol_utils as su;
use super::super::{ExprKind, ResolutionHost};

/// `CheckShadowedImplicits`.
pub fn check_shadowed_implicits(host: &mut dyn ResolutionHost, candidate: &Candidate, sink: &CheckerSink<'_>) -> StageResult {
    let mut atoms: Vec<AtomRef> = Vec::new();
    atoms.extend(candidate.dispatch_receiver());
    atoms.extend(candidate.chosen_extension_receiver());
    atoms.extend(candidate.context_arguments().unwrap_or_default());
    if candidate.call_info.is_implicit_invoke() && candidate.argument_mapping_initialized() {
        atoms.extend(candidate.arguments().iter().cloned());
    }
    for a in &atoms {
        check_impl(&*host, a, candidate, sink);
    }
    Ok(())
}

/// The implicit value an atom denotes (`implicitlyReferencedSymbolOrNull`).
fn implicit_value_of(host: &dyn ResolutionHost, a: &AtomRef) -> Option<ImplicitValueRef> {
    match &a.expr {
        AtomExpr::Implicit { value, .. } => Some(value.clone()),
        AtomExpr::Expr(e) => {
            let e = match host.expr_kind(*e) {
                ExprKind::SmartCast { original, .. } => original,
                _ => *e,
            };
            match host.expr_kind(e) {
                ExprKind::ThisReceiver { implicit_value: Some(v), is_implicit: true, .. } => Some(v),
                _ => None,
            }
        }
        AtomExpr::Stub { .. } => None,
    }
}

fn check_impl(host: &dyn ResolutionHost, a: &AtomRef, candidate: &Candidate, sink: &CheckerSink<'_>) {
    let Some(value) = implicit_value_of(host, a) else { return };
    let values: Vec<ImplicitValueRef> =
        host.tower_data_context().implicit_value_storage.implicit_values().iter().filter(|v| !matches!(v.kind, ImplicitValueKind::Inaccessible(_))).cloned().collect();
    let owner = value.bound_symbol.containing_declaration_if_parameter();
    let Some(start) = values.iter().position(|v| v.bound_symbol.containing_declaration_if_parameter() == owner) else { return };
    let closer = &values[start..];
    let markers = dsl_markers(host, value.bound_symbol, a.resolved_type(host));
    if markers.is_empty() {
        return;
    }
    if closer.iter().any(|v| v.bound_symbol != value.bound_symbol && dsl_markers(host, v.bound_symbol, v.ty()).iter().any(|m| markers.contains(m))) {
        sink.report_diagnostic(ResolutionDiagnostic::DslScopeViolation { callee: candidate.symbol() });
    }
}

/// `getDslMarkersOfImplicitValue`: the markers of the type of the value, and for a value of a
/// lambda those written on the function type of the parameter the lambda is passed for
/// (`fun body(block: @A (context(@B T) (@C R).() -> Unit))`: `@A` for any value of the lambda,
/// `@B` for that context parameter, `@C` for the receiver).
fn dsl_markers(host: &dyn ResolutionHost, bound_symbol: ImplicitBoundSymbol, t: TypeId) -> FxHashSet<ClassId> {
    let mut out = FxHashSet::default();
    let function_type = match bound_symbol {
        ImplicitBoundSymbol::ExtensionReceiver(owner) | ImplicitBoundSymbol::ContextParameter { owner, .. } if owner.kind() == CallableKind::AnonymousFunction => host.matching_parameter_function_type(owner),
        _ => None,
    };
    if let Some(function_type) = function_type {
        let ctx = host.session().ctx;
        add_annotations(host, function_type.attrs().annotations.iter().copied(), &mut out);
        match bound_symbol {
            ImplicitBoundSymbol::ContextParameter { parameter, owner } => {
                let index = su::signature(owner).context_parameters.iter().position(|p| p.symbol == Some(parameter));
                if let Some(context_type) = index.and_then(|i| super::function_types::context_parameter_types(ctx, function_type).get(i).copied()) {
                    collect(host, context_type, &mut out, &mut Vec::new());
                }
            }
            ImplicitBoundSymbol::ExtensionReceiver(_) => {
                if let Some(receiver_type) = super::function_types::receiver_type(ctx, function_type) {
                    collect(host, receiver_type, &mut out, &mut Vec::new());
                }
            }
            ImplicitBoundSymbol::Class(_) => {}
        }
    }
    collect(host, t, &mut out, &mut Vec::new());
    out
}

fn add_annotations(host: &dyn ResolutionHost, annotations: impl IntoIterator<Item = ClassId>, out: &mut FxHashSet<ClassId>) {
    let s = host.session();
    for a in annotations {
        if let Some(class) = s.resolver.class_like(s.session, a) {
            if su::class_annotations(class).iter().any(|x| x.class_id == standard_class_ids().annotations.dsl_marker) {
                out.insert(a);
            }
        }
    }
}

fn collect(host: &dyn ResolutionHost, t: TypeId, out: &mut FxHashSet<ClassId>, visited: &mut Vec<TypeId>) {
    if visited.contains(&t) {
        return;
    }
    visited.push(t);
    let t = t.attrs().abbreviation.unwrap_or(t);
    add_annotations(host, t.attrs().annotations.iter().copied(), out);
    let s = host.session();
    match t.kind() {
        TypeKind::Flexible { lower, upper } => {
            collect(host, *lower, out, visited);
            collect(host, *upper, out, visited);
        }
        TypeKind::Captured { constructor, .. } => {
            if matches!(constructor.data().projection, ktrs_sema::types::Projection::Out(_)) {
                for st in constructor.supertypes() {
                    collect(host, *st, out, visited);
                }
            }
        }
        TypeKind::DefinitelyNotNull { original } => collect(host, *original, out, visited),
        TypeKind::Intersection { types, .. } => {
            for x in types {
                collect(host, *x, out, visited);
            }
        }
        TypeKind::Class { class, .. } => {
            let Some(sym) = s.resolver.class_like(s.session, *class) else { return };
            add_annotations(host, su::class_annotations(sym).iter().map(|a| a.class_id), out);
            match sym.data().like {
                ClassLikeKind::TypeAlias => {
                    if let Some(e) = s.resolver.alias_expansion(sym) {
                        collect(host, e, out, visited);
                    }
                }
                _ => {
                    for st in s.resolver.supertypes(sym) {
                        collect(host, *st, out, visited);
                    }
                }
            }
        }
        TypeKind::TypeParameter { param, .. } => {
            for b in s.ctx.get_upper_bounds(*param) {
                collect(host, *b, out, visited);
            }
        }
        _ => {}
    }
}
