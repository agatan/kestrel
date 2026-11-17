//! Checkers: the diagnostics of FIR's checker stage (compiler/fir/checkers in the Kotlin project).
//!
//! # Module map (upstream → module)
//!
//! - checkers.api .../context/CheckerContext.kt, KtDiagnosticReportHelpers.kt → [`context`]
//! - checkers.common .../collectors/*.kt → [`collector`]
//! - checkers.common .../checkers/{Common*,*/…Checkers}.kt, checkers.jvm .../Jvm*Checkers.kt →
//!   [`registry`], [`common`], [`jvm`]
//! - FirErrors.kt / FirJvmErrors.kt (generated), KtDiagnosticFactory.kt → [`factory`],
//!   [`factory_table`]
//! - FirErrorsDefaultMessages.kt, KtDiagnosticRenderers.kt, FirDiagnosticRenderers.kt →
//!   [`messages`], [`message_table`], [`renderers`]
//! - frontend.common-psi .../PositioningStrategies.kt → [`positioning`]
//! - AbstractDiagnosticCollector (suppression), FirNonSuppressibleErrorNames.kt →
//!   [`suppression`], [`non_suppressible`]
//! - KotlinTarget.kt, AnnotationTargetLists.kt → [`targets`]
//! - declaration/, expression/, type/ checkers → [`declaration`], [`expression`], [`types`]
//!
//! # Running
//!
//! [`check_file`] runs the checkers of a platform over one file: non-local declarations from the
//! file arena, executable code from the resolved bodies ([`context::BodyResults`]).
//! [`finish_file`] then applies, to all diagnostics of the file (header phases, error nodes and
//! checkers alike), the effective severities of `-Xwarning-level` and `@Suppress`, and sorts
//! them deterministically.

pub mod collector;
pub mod common;
pub mod context;
pub mod declaration;
pub mod effective_visibility;
pub mod evaluator;
pub mod expression;
pub mod factory;
mod factory_table;
pub mod features;
pub mod header_types;
pub mod helpers;
pub mod jvm;
mod message_table;
pub mod messages;
mod non_suppressible;
pub mod positioning;
pub mod registry;
pub mod renderers;
pub mod suppression;
pub mod symbol_renderer;
pub mod targets;
pub mod type_compat;
pub mod types;

use ktrs_sema::symbols::SessionId;
use ktrs_syntax::SyntaxTree;

use crate::diagnostics::Diagnostic;
use crate::session::Resolver;

use collector::Collector;
use context::{BodyResults, CheckerContext, Reporter};
use factory::DiagnosticSettings;
use registry::Checkers;
use suppression::Suppressions;

/// One file to check.
pub struct FileInput<'a> {
    pub r: &'a Resolver,
    pub session: SessionId,
    /// Index of the file in its session.
    pub file_idx: u32,
    pub tree: &'a SyntaxTree,
    pub bodies: &'a dyn BodyResults,
    pub settings: &'a DiagnosticSettings,
}

/// Runs `checkers` over a file (`CheckerRunningDiagnosticCollectorVisitor` over `FirFile`).
/// The result is unfiltered: see [`finish_file`].
pub fn check_file(input: &FileInput<'_>, checkers: &Checkers) -> Vec<Diagnostic> {
    let s = input.r.session(input.session);
    let file = s.file(input.file_idx);
    let ctx = CheckerContext {
        r: input.r,
        session: input.session,
        file,
        file_idx: input.file_idx,
        file_symbols: &s.sources.file_symbols[input.file_idx as usize],
        tree: input.tree,
        bodies: input.bodies,
        settings: input.settings,
        containing_declarations: Vec::new(),
        calls_or_assignments: Vec::new(),
        containing_exprs: Vec::new(),
        is_contract_body: false,
        inline_function: None,
        inline_body_suppressed: false,
        opt_in: Default::default(),
        restricted_suspension: Default::default(),
    };
    let mut c = Collector { ctx, checkers, reporter: Reporter::new(file.id, input.settings), contract_call: None };
    c.visit_file();
    let mut diagnostics = c.reporter.diagnostics;
    // The control-flow analyses ran while the bodies were resolved (`body::cfa`).
    if let Some(phase) = input.bodies.phase() {
        diagnostics.extend(phase.cfa_diagnostics(file.id));
    }
    // Reported by kotlinc while it parses the file; here with the file's other diagnostics so
    // that every consumer (check, lint view) gets them.
    diagnostics.extend(crate::diagnostics::syntax_errors(file.id, input.tree));
    diagnostics
}

/// The JVM checkers' output for a file of `phase` (unfiltered, see [`finish_file`]). A run that
/// took no settings-dependent branch computes what any settings would, so it is recorded in the
/// phase and reused (the lint semantic view checks with default settings).
pub fn check_file_settings_independent(phase: &crate::body::BodyPhase, input: &FileInput<'_>) -> Vec<Diagnostic> {
    let file = input.r.session(input.session).file(input.file_idx).id;
    if let Some(recorded) = phase.checker_diagnostics(file) {
        return recorded.to_vec();
    }
    let (diagnostics, dependent) = factory::observe_settings_dependence(|| check_file(input, Checkers::jvm()));
    if !dependent {
        phase.record_checker_diagnostics(file, diagnostics.clone());
    }
    diagnostics
}

/// The final diagnostics of a file from all phases: effective severity (`-Xwarning-level`),
/// `@Suppress` (with `ERROR_SUPPRESSION` warnings), sorted.
pub fn finish_file(input: &FileInput<'_>, mut diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let file = input.r.session(input.session).file(input.file_idx).id;
    let mut reporter = Reporter::new(file, input.settings);
    let suppressions = Suppressions::collect(input.r, input.session, input.file_idx, input.tree, input.bodies, &mut reporter);
    diagnostics.extend(reporter.diagnostics);
    // Diagnostics of other phases carry their factory's default severity.
    diagnostics.retain_mut(|d| match factory::find(d.factory) {
        Some(f) => match input.settings.effective_severity(f) {
            Some(s) => {
                d.severity = s;
                true
            }
            None => false,
        },
        None => true,
    });
    suppressions.retain(input.tree, &mut diagnostics);
    // Every `reportOn` is kept, like FIR's diagnostic collector (repeated messages are merged
    // when printed, as by kotlinc's message collector).
    diagnostics.sort_by(|a, b| (a.file, a.source.node, a.factory, &a.args, a.positioning).cmp(&(b.file, b.source.node, b.factory, &b.args, b.positioning)));
    diagnostics
}

/// The checker stage of an analysis resolved through BODY_RESOLVE: runs the JVM checkers on
/// every file of `files` (in parallel) and finishes all diagnostics of each file (`diagnostics`
/// holds those of the previous phases). Diagnostics of other files are returned unchanged.
/// The visitor recurses over expressions: call it inside `body::pipeline::with_big_stacks`.
pub fn check_files<'t>(
    phase: &crate::body::BodyPhase,
    tree: &(dyn Fn(ktrs_sema::hir::FileId) -> &'t SyntaxTree + Sync),
    files: &[ktrs_sema::hir::FileId],
    settings: &(dyn Fn(SessionId) -> &'t DiagnosticSettings + Sync),
    diagnostics: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    finish_files_with(phase, tree, files, settings, diagnostics, true)
}

/// [`check_files`] without running the checkers: only effective severities and `@Suppress` are
/// applied to the given diagnostics (the body conformance suite scores resolution diagnostics
/// as kotlinc reports them).
pub fn finish_files<'t>(
    phase: &crate::body::BodyPhase,
    tree: &(dyn Fn(ktrs_sema::hir::FileId) -> &'t SyntaxTree + Sync),
    files: &[ktrs_sema::hir::FileId],
    settings: &(dyn Fn(SessionId) -> &'t DiagnosticSettings + Sync),
    diagnostics: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    finish_files_with(phase, tree, files, settings, diagnostics, false)
}

fn finish_files_with<'t>(
    phase: &crate::body::BodyPhase,
    tree: &(dyn Fn(ktrs_sema::hir::FileId) -> &'t SyntaxTree + Sync),
    files: &[ktrs_sema::hir::FileId],
    settings: &(dyn Fn(SessionId) -> &'t DiagnosticSettings + Sync),
    diagnostics: Vec<Diagnostic>,
    run_checkers: bool,
) -> Vec<Diagnostic> {
    use rayon::prelude::*;
    let mut by_file: rustc_hash::FxHashMap<ktrs_sema::hir::FileId, Vec<Diagnostic>> = rustc_hash::FxHashMap::default();
    let mut others = Vec::new();
    for d in diagnostics {
        if files.contains(&d.file) {
            by_file.entry(d.file).or_default().push(d);
        } else {
            others.push(d);
        }
    }
    let per_file: Vec<(ktrs_sema::hir::FileId, Vec<Diagnostic>)> = files.iter().map(|f| (*f, by_file.remove(f).unwrap_or_default())).collect();
    let checked: Vec<Vec<Diagnostic>> = per_file
        .into_par_iter()
        .map(|(file, mut ds)| {
            let (session, file_idx) = phase.r.file_loc(file);
            let bodies = context::PhaseBodies { phase, file };
            let input = FileInput { r: phase.r, session, file_idx, tree: tree(file), bodies: &bodies, settings: settings(session) };
            if run_checkers {
                ds.extend(check_file_settings_independent(phase, &input));
            }
            finish_file(&input, ds)
        })
        .collect();
    others.extend(checked.into_iter().flatten());
    others
}

#[cfg(test)]
mod tests;
