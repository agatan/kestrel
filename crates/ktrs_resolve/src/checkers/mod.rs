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
    };
    let mut c = Collector { ctx, checkers, reporter: Reporter::new(file.id, input.settings) };
    c.visit_file();
    c.reporter.diagnostics
}

/// The final diagnostics of a file from all phases: effective severity (`-Xwarning-level`),
/// `@Suppress` (with `ERROR_SUPPRESSION` warnings), sorted and deduplicated.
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
    diagnostics.sort_by(|a, b| (a.file, a.source.node, a.factory, &a.args, a.positioning).cmp(&(b.file, b.source.node, b.factory, &b.args, b.positioning)));
    diagnostics.dedup_by(|a, b| a.file == b.file && a.source.node == b.source.node && a.factory == b.factory && a.args == b.args);
    diagnostics
}

#[cfg(test)]
mod tests;
