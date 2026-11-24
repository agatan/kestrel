//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirEnumCompanionInEnumConstructorCallChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; runs when the graphs of a class are completed (see `cfa`).
//!
//! Business concept: the companion object of an enum class is initialized after its entries, so
//! code that runs while the entries are created (their constructor arguments, the enum's
//! initializers) must not use it.

use ktrs_sema::hir::{ClassKind, DeclKind, Expr, ExprId, ExprKind, Reference, ThisOwner};
use ktrs_sema::symbols::ClassSymbol;

use crate::dfa::cfg::{Cfg, GraphId, GraphKind, GraphOwner, NodeKind};
use crate::dfa::cfg::builder::hir_decl;
use crate::dfa::host::DeclKey;
use crate::diagnostics::Diagnostic;

use crate::body::transformer::BodyResolver;

/// `FirEnumCompanionInEnumConstructorCallChecker.check` for a completed class graph.
pub(super) fn check(t: &BodyResolver, cfg: &Cfg, class: DeclKey, symbol: ClassSymbol, member_graph: GraphId) -> Vec<Diagnostic> {
    let class_decl = match &hir_decl(t.file, class).kind {
        DeclKind::Class(c) | DeclKind::AnonymousObject(c) => c,
        _ => return Vec::new(),
    };
    let enum_class = match class_decl.class_kind {
        ClassKind::EnumClass => symbol,
        // `containingDeclarations.lastIsInstanceOrNull<FirRegularClassSymbol>()`: the enum class
        // of the entry, its super class.
        ClassKind::EnumEntry => match enum_super_class(t, symbol) {
            Some(e) => e,
            None => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    let Some(companion) = t.companion_object_symbol(enum_class) else { return Vec::new() };
    let mut diagnostics = Vec::new();
    analyze_graph(t, cfg, member_graph, companion, enum_class, &mut diagnostics);
    if class_decl.class_kind == ClassKind::EnumEntry {
        let primary = class_decl.declarations.iter().copied().find(|d| matches!(&hir_decl(t.file, DeclKey { body: class.body, decl: *d }).kind, DeclKind::Constructor(c) if c.is_primary));
        if let Some(&graph) = primary.and_then(|d| cfg.graph_refs.get(&DeclKey { body: class.body, decl: d })) {
            analyze_graph(t, cfg, graph, companion, enum_class, &mut diagnostics);
        }
    }
    diagnostics
}

pub(super) fn enum_super_class(t: &BodyResolver, symbol: ClassSymbol) -> Option<ClassSymbol> {
    symbol.data().supertypes.get()?.iter().find_map(|s| {
        let c = t.r.class_like(t.session, t.fully_expanded_type(*s).class_id()?)?;
        (t.r.class_kind(c) == Some(ClassKind::EnumClass)).then_some(c)
    })
}

/// `analyzeGraph`.
fn analyze_graph(t: &BodyResolver, cfg: &Cfg, graph: GraphId, companion: ClassSymbol, enum_class: ClassSymbol, out: &mut Vec<Diagnostic>) {
    for &node in &cfg.graph(graph).nodes {
        for sub in cfg.sub_graphs(node) {
            let g = cfg.graph(sub);
            let descend = match g.kind {
                GraphKind::AnonymousFunctionCalledInPlace | GraphKind::PropertyInitializer | GraphKind::ClassInitializer => true,
                GraphKind::Class => matches!(g.declaration, GraphOwner::Decl(d) if matches!(t.cfa_decl(d).kind, DeclKind::AnonymousObject(_))),
                _ => false,
            };
            if descend {
                analyze_graph(t, cfg, sub, companion, enum_class, out);
            }
        }
        let access = match cfg.kind(node) {
            NodeKind::QualifiedAccess { expr } | NodeKind::FunctionCallExit { call: expr } => *expr,
            _ => continue,
        };
        let (body, id) = t.deref_xref(access);
        let Some(arena) = t.cfa_arena(body) else { continue };
        let Some(e) = arena.exprs.get(id.idx()) else { continue };
        let (explicit_receiver, resolved) = match &e.kind {
            ExprKind::QualifiedAccess { explicit_receiver, resolved, .. } => (*explicit_receiver, resolved),
            ExprKind::Call { explicit_receiver, resolved, .. } => (*explicit_receiver, resolved),
            _ => continue,
        };
        // `allReceiverExpressions`.
        let mut receivers: Vec<ExprId> = explicit_receiver.into_iter().collect();
        if let Some(r) = resolved {
            receivers.extend(r.dispatch_receiver);
            receivers.extend(r.extension_receiver);
            receivers.extend(r.context_arguments.iter().copied());
        }
        let is_static_callee = || {
            let callee = match &e.kind {
                ExprKind::QualifiedAccess { callee, .. } | ExprKind::Call { callee, .. } => callee,
                _ => return false,
            };
            matches!(callee, Reference::ResolvedNamed { symbol: ktrs_sema::hir::ResolvedSymbol::Callable(c), .. } if c.data().status.get().is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::STATIC)))
        };
        let matching = receivers.into_iter().find(|r| class_symbol_of(t, arena.expr(unwrap_smartcast(arena, *r)), &is_static_callee) == Some(companion));
        if let Some(r) = matching {
            let source = arena.expr(r).source;
            let source = if source.node.is_none() { e.source } else { source };
            out.extend(t.cfa_diagnostic(source, "UNINITIALIZED_ENUM_COMPANION", vec![enum_class.class_id().short_name().as_str().to_string()]));
        }
    }
}

fn unwrap_smartcast(arena: &ktrs_sema::hir::Body, mut id: ExprId) -> ExprId {
    while let ExprKind::SmartCast { original, .. } = &arena.expr(id).kind {
        id = *original;
    }
    id
}

/// `getClassSymbol`.
fn class_symbol_of(t: &BodyResolver, e: &Expr, is_static_callee: &dyn Fn() -> bool) -> Option<ClassSymbol> {
    match &e.kind {
        ExprKind::ResolvedQualifier(q) => {
            if crate::checkers::features::supports(t.r.language(t.session), crate::checkers::features::FixedUninitializedEnumCompanionCheck) {
                // `resolvedSymbolOrCompanionSymbol()`: the accessed object, which is the
                // companion of the expansion of a type alias.
                if q.resolved_to_companion_object {
                    q.accessed_object
                } else {
                    q.symbol
                }
            } else if is_static_callee() && e.source.node.is_none() {
                // Before companion blocks, unqualified accesses to static members had no
                // dispatch receiver.
                None
            } else {
                let s = q.symbol?;
                let expanded = match t.r.class_kind(s) {
                    Some(_) => s,
                    None => t.r.class_like(t.session, t.fully_expanded_type(*s.data().alias_expansion.get()?).class_id()?)?,
                };
                Some(t.companion_object_symbol(expanded).unwrap_or(expanded))
            }
        }
        ExprKind::QualifiedAccess { callee: Reference::BoundThis(b), .. } => match b.bound {
            Some(ThisOwner::Class(c)) => Some(c),
            _ => None,
        },
        _ => None,
    }
}
