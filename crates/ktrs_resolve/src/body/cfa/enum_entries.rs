//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirEnumEntryInitializationChecker.kt and of the traversal of
//! analysis/cfa/VariableInitializationCheckProcessor.kt (`runCheck`, `processQualifiedAccess`,
//! `processSubGraphs`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust; runs
//! when the graphs of a class are completed (see `cfa`), once for the enum class and once for the
//! object of each entry, instead of once for the enum class with a loop over its entries.
//!
//! Business concept: the entries of an enum class are created in declaration order, after which
//! nothing else of the class has run. Code that runs while an instance is created (property
//! initializers, `init` blocks, constructor arguments of an entry) must not read an entry that
//! does not exist yet: UNINITIALIZED_ENUM_ENTRY. For the enum class every entry is uninitialized;
//! for the object of an entry, the entry itself and those declared after it.

use ktrs_sema::hir::{ClassKind, DeclKind};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, Origin};

use crate::dfa::cfg::{Cfg, GraphId, GraphKind, NodeKind};
use crate::dfa::host::DeclKey;
use crate::diagnostics::Diagnostic;

use crate::body::transformer::BodyResolver;

/// `FirEnumEntryInitializationChecker.check` for the completed member graph of `class`.
pub(super) fn check(t: &BodyResolver, cfg: &Cfg, class: DeclKey, symbol: ClassSymbol, member_graph: GraphId) -> Vec<Diagnostic> {
    if !crate::checkers::features::supports(t.r.language(t.session), crate::checkers::features::ProperUninitializedEnumEntryAccessAnalysis) {
        return Vec::new();
    }
    let class_decl = match &t.cfa_decl(class).kind {
        DeclKind::Class(c) | DeclKind::AnonymousObject(c) => c,
        _ => return Vec::new(),
    };
    let uninitialized: Vec<CallableSymbol> = match class_decl.class_kind {
        // `checkClass(declaration, enumEntrySymbols)`
        ClassKind::EnumClass if class.body.is_none() => entries(t, class).into_iter().map(|(entry, _)| entry).collect(),
        // `checkEnumEntries`: the object of an entry, with the entries before it removed.
        ClassKind::EnumEntry => {
            let Some(enum_class) = super::enum_companion::enum_super_class(t, symbol) else { return Vec::new() };
            let Origin::Source { file, decl, .. } = enum_class.data().origin else { return Vec::new() };
            if file != t.file.id {
                return Vec::new();
            }
            let all = entries(t, DeclKey { body: None, decl });
            let Some(own) = all.iter().position(|(_, initializer)| initializer.is_some() && *initializer == class.body) else { return Vec::new() };
            all[own..].iter().map(|(entry, _)| *entry).collect()
        }
        _ => return Vec::new(),
    };
    if uninitialized.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    run(t, cfg, member_graph, &uninitialized, false, &mut out);
    out
}

/// The entries of the enum class `class` in declaration order, each with the body of its
/// initializer (the anonymous object of an entry with arguments or a body).
fn entries(t: &BodyResolver, class: DeclKey) -> Vec<(CallableSymbol, Option<ktrs_sema::hir::BodyId>)> {
    let DeclKind::Class(c) = &t.cfa_decl(class).kind else { return Vec::new() };
    c.declarations
        .iter()
        .filter_map(|d| {
            let key = DeclKey { body: class.body, decl: *d };
            let DeclKind::EnumEntry { initializer, .. } = &t.cfa_decl(key).kind else { return None };
            Some((t.cfa_symbol(key)?, initializer.as_ref().map(|code| code.body)))
        })
        .collect()
}

/// `runCheck` with the info of every node empty (`EnumEntryInitializationInfoData.getValue`):
/// no entry is ever initialized inside the graph.
fn run(t: &BodyResolver, cfg: &Cfg, graph: GraphId, uninitialized: &[CallableSymbol], do_not_report: bool, out: &mut Vec<Diagnostic>) {
    for &node in &cfg.graph(graph).nodes {
        match cfg.kind(node) {
            // `processQualifiedAccess`; `hasMatchingReceiver` is always true here.
            NodeKind::QualifiedAccess { expr } => {
                if do_not_report {
                    continue;
                }
                let Some(access) = t.cfa_access(*expr).filter(|a| !a.is_invoke_receiver && !a.is_error) else { continue };
                if let Some(entry) = access.symbol.filter(|s| uninitialized.contains(s)) {
                    out.extend(t.cfa_diagnostic(access.source, "UNINITIALIZED_ENUM_ENTRY", vec![entry.name().as_str().to_string()]));
                }
            }
            // An implicit `invoke` on an enum entry is a call of the entry's member, not handled
            // (`FirImplicitInvokeCall` branch of `runCheck`).
            NodeKind::VariableDeclarationExit { .. } | NodeKind::VariableAssignment { .. } | NodeKind::FunctionCallEnter { .. } => {}
            _ => {
                // `processSubGraphs`: member functions (the subgraphs of the class exit node)
                // are not part of the initialization.
                if cfg.graph(graph).exit_node == node && matches!(cfg.graph(graph).kind, GraphKind::Class) {
                    continue;
                }
                for sub in cfg.sub_graphs(node) {
                    // Reads in functions and lambdas that are not called in place are allowed.
                    let later = matches!(cfg.graph(sub).kind, GraphKind::Function | GraphKind::AnonymousFunction | GraphKind::LocalFunction);
                    run(t, cfg, sub, uninitialized, do_not_report || later, out);
                }
            }
        }
    }
}
