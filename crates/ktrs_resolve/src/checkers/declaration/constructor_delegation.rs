//! Port of FirCommonConstructorDelegationIssuesChecker from compiler/fir/checkers/
//! checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration of the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust; functional graph memoization avoids
//! re-walking constructor chains.
use std::collections::{HashMap, HashSet};
use ktrs_sema::hir::{DeclKind, ExprKind, Modifiers, Reference};
use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::expression::type_mismatch::code_root;

pub fn constructor_delegation_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    if matches!(k.class_kind, ktrs_sema::hir::ClassKind::Object | ktrs_sema::hir::ClassKind::EnumEntry) || matches!(d.decl.kind, DeclKind::AnonymousObject(_)) { return; }
    let inherited = ctx.containing_declarations.iter().any(|c| c.decl.modifiers.has(Modifiers::EXTERNAL));
    if inherited || d.decl.modifiers.has(Modifiers::EXTERNAL) { return; }
    let expect = d.decl.modifiers.has(Modifiers::EXPECT) || ctx.containing_declarations.last().is_some_and(|c| c.decl.modifiers.has(Modifiers::EXPECT));
    let constructors: Vec<_> = k.declarations.iter().filter_map(|&id| {
        let declaration = d.arena.decl(id);
        let DeclKind::Constructor(c) = &declaration.kind else { return None };
        let Some(Sym::Callable(symbol)) = ctx.symbol_of(d.arena, id) else { return None };
        Some((declaration, c, symbol, c.delegated_call.and_then(|code| code_root(ctx, d.arena, code))))
    }).collect();
    let has_primary = constructors.iter().any(|(_, c, _, _)| c.is_primary && !c.is_error);
    let edges: HashMap<_, _> = constructors.iter().filter(|(_, c, _, _)| !c.is_primary || c.is_error).map(|(_, _, symbol, call)| {
        let to = call.as_ref().and_then(|e| match &e.expr.kind {
            ExprKind::DelegatedConstructorCall { callee: Reference::ResolvedNamed { symbol, .. }, .. } => symbol.callable(), _ => None,
        });
        (*symbol, to)
    }).collect();
    let mut known = HashMap::new();
    for &start in edges.keys() {
        if known.contains_key(&start) { continue; }
        let mut path = Vec::new();
        let mut seen = HashSet::new();
        let mut current = Some(start);
        let mut cyclic = false;
        while let Some(c) = current {
            if let Some(&value) = known.get(&c) { cyclic = value; break; }
            if !seen.insert(c) { cyclic = true; break; }
            path.push(c);
            current = edges.get(&c).copied().flatten();
        }
        for c in path { known.insert(c, cyclic); }
    }
    for (decl, constructor, symbol, call) in constructors {
        if known.get(&symbol) == Some(&true) {
            if let Some(call) = call { reporter.report(call.expr.source, "CYCLIC_CONSTRUCTOR_DELEGATION_CALL", vec![]); }
            continue;
        }
        if constructor.is_primary && !constructor.is_error { continue; }
        if has_primary && !expect {
            let is_this = call.as_ref().is_some_and(|e| matches!(e.expr.kind, ExprKind::DelegatedConstructorCall { is_this: true, .. }));
            if !is_this && decl.origin == ktrs_sema::hir::DeclOrigin::Source {
                reporter.report(call.as_ref().map_or(decl.source, |e| e.expr.source), "PRIMARY_CONSTRUCTOR_DELEGATION_CALL_EXPECTED", vec![]);
            }
        } else if !has_primary && !decl.modifiers.has(Modifiers::EXPECT) {
            if let Some(call) = call {
                // Raw implicit super refs are not selected/resolved by ktrs yet. Their
                // resolution error does not establish that an implicit super call failed;
                // stay silent until body resolution supplies the constructed type.
                let resolved_type = matches!(&call.expr.kind, ExprKind::DelegatedConstructorCall { constructed_type, .. } if call.arena.type_ref(*constructed_type).ty.is_some_and(|t| !t.is_error()));
                if resolved_type && !call.expr.source.is_real() && matches!(&call.expr.kind, ExprKind::DelegatedConstructorCall { callee: Reference::ConeError { .. } | Reference::ResolvedError(_), .. }) {
                    reporter.report(decl.source, "EXPLICIT_DELEGATION_CALL_REQUIRED", vec![]);
                }
            }
        }
    }
}
