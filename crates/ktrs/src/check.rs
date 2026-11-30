//! `ktrs check`: type check (kotlinc's diagnostics) of the exported Gradle model, then the lint
//! of its detekt tasks with type resolution, incrementally over the cache of [`crate::cache`].
//!
//! A run computes the fingerprints of all sessions and the lint keys of all files, then
//! analyzes only the sessions whose type-check result is not cached or that contain files whose
//! type-resolution lint is not cached (over their dependencies, see
//! `ktrs_resolve::body::pipeline::run_for`), lints only files without a cached result, and
//! merges fresh and cached results in the order of a full run. The output is that of a full run:
//! every cached value is what the same computation produced for the same inputs.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::check_output::{Format, Output};
use crate::cache::{self, CachedIssue, FileLint, Key, KeyHasher, ReportedDiagnostic, SessionReport, Store};
use crate::typed;

/// The type-check resolution the type-resolution lint uses.
enum Resolution {
    Resolved(typed::TypedAnalysis),
    /// No session needed analysis: every file of a type-resolution group has a cached result.
    NotNeeded,
    /// The type check failed (reported); the lint resolves its compilations itself, uncached.
    Failed,
}

/// Inputs of the cache keys.
struct Fingerprints {
    environment: Key,
    contents: cache::Contents,
    sessions: Vec<Key>,
}

fn fingerprints(project: &ktrs_project::Project, jdk: Option<&Path>, lint_files: &[&Path], store: &Store) -> Result<Fingerprints, String> {
    let mut names = FxHashSet::default();
    if let Some(s) = project.sessions.iter().find(|s| !names.insert(s.name.as_str())) {
        return Err(format!("two compilations are named {}", s.name));
    }
    let environment = cache::environment_key(jdk)?;
    let mut paths: Vec<&Path> = project.sessions.iter().flat_map(|s| s.kotlin_sources.iter().chain(&s.java_sources).map(|p| p.as_path())).collect();
    paths.extend(lint_files);
    paths.sort();
    paths.dedup();
    let contents = cache::content_keys(&paths, &store.files, &store.summaries)?;
    let sessions = cache::session_keys(project, environment, &contents.keys, &contents.summaries)?;
    Ok(Fingerprints { environment, contents, sessions })
}

/// The project's ktrs configuration file (overrides the detekt configuration).
const PROJECT_CONFIG_FILE: &str = "ktrs.yml";

/// What `ktrs check` was asked to do.
pub struct Options {
    pub format: Format,
    pub fix: bool,
    /// Type check only (kotlinc's diagnostics): the lint is not configured, run or cached.
    pub types_only: bool,
}

/// The process exit code as a number (`ExitCode` does not expose it).
fn exit_number(code: ExitCode) -> u8 {
    [0u8, 1, 2].into_iter().find(|n| code == ExitCode::from(*n)).expect("ktrs check exits with 0, 1 or 2")
}

/// `ktrs check <dir>`.
pub fn run(dir: &Path, options: &Options, extra: &[crate::ExtraRules]) -> ExitCode {
    let mut out = Output::new(options.format);
    let code = run_checks(dir, options, extra, &mut out);
    out.finish(exit_number(code));
    code
}

/// What the compilations ask of kotlinc that ktrs does not do, warned once on stderr: it can make
/// the verdict differ from kotlinc's, so it is never silent.
fn warn_unsupported(project: &ktrs_project::Project) {
    use std::collections::BTreeMap;
    let mut args: BTreeMap<&str, usize> = BTreeMap::new();
    let mut plugins: BTreeMap<&str, usize> = BTreeMap::new();
    for s in &project.sessions {
        for a in s.settings.ignored_args() {
            *args.entry(a).or_default() += 1;
        }
        for p in s.plugins.iter().filter(|p| !p.is_emulated()) {
            *plugins.entry(p.name()).or_default() += 1;
        }
    }
    let list = |m: &BTreeMap<&str, usize>| m.iter().map(|(k, n)| format!("{k} ({n} compilations)")).collect::<Vec<_>>().join(", ");
    if !args.is_empty() {
        eprintln!("warning: compiler arguments that ktrs does not interpret are ignored, the result may differ from kotlinc's: {}", list(&args));
    }
    if !plugins.is_empty() {
        eprintln!(
            "warning: Kotlin compiler plugins that ktrs does not implement are checked as if absent, the result may differ from kotlinc's: {}",
            list(&plugins)
        );
    }
}

fn run_checks(dir: &Path, options: &Options, extra: &[crate::ExtraRules], out: &mut Output) -> ExitCode {
    let fix = options.fix;
    let t0 = Instant::now();
    let model_path = dir.join("build/ktrs/model.json");
    let gradle = match ktrs_project::GradleModel::load(&model_path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let detekt = gradle.detekt.clone();
    let detekt_omitted = gradle.detekt_omitted;
    let root_dir = gradle.root_dir.clone();
    let project = ktrs_project::Project::from_model(gradle).map_err(|e| e.to_string());
    // A compilation that is not checked is never a pass.
    let unchecked_compilations = project.as_ref().is_ok_and(|p| !p.failed.is_empty());
    match &project {
        Ok(p) => {
            warn_unsupported(p);
            for f in &p.failed {
                eprintln!("error: {}:{} was not exported by Gradle (no classpath) and is not checked: {}", f.project, f.task, f.error);
            }
        }
        Err(e) => eprintln!("error: {e}"),
    }
    let jdk = crate::jdk_image();
    if jdk.is_none() {
        eprintln!("warning: no JDK found (JAVA_HOME): JDK classes are not on the classpath");
    }
    // Pass/fail follows the project's detekt `autoCorrect` like Gradle; files are only written
    // with --fix. Custom rules come from the ktrs-rules.yml next to the detekt config.
    let groups = if options.types_only {
        eprintln!("lint skipped (--types-only)");
        Ok(Vec::new())
    } else if detekt_omitted {
        // Never a pass: whether the project has detekt tasks is unknown.
        eprintln!("error: the model was exported without the detekt tasks (-Pktrs.typesOnly), so the project cannot be linted: pass --types-only or export the model again without it");
        Err(ExitCode::from(2))
    } else {
        prepare_lint(&detekt, &root_dir, if fix { Some(true) } else { None }, extra)
    };
    let store = Store::load(dir);
    let lint_files: Vec<&Path> = groups.iter().flatten().flat_map(|g| g.files.iter().map(|p| p.as_path())).collect();
    let mut fp = match &project {
        Ok(p) => fingerprints(p, jdk.as_deref(), &lint_files, &store).map_err(|e| eprintln!("warning: the check cache is not used: {e}")).ok(),
        Err(_) => None,
    };
    let t_fingerprints = t0.elapsed();
    if let Some(fp) = &fp {
        if fp.contents.read > 0 || fp.contents.known.len() != store.files.len() {
            if let Err(e) = store.save_files(&fp.contents.known) {
                eprintln!("warning: the file hash cache was not saved: {e}");
            }
            // The summaries of the current contents (of the files read now and the others).
            let current: FxHashMap<Key, std::sync::Arc<crate::abi::AbiSummary>> =
                fp.contents.keys.iter().map(|(p, c)| (*c, fp.contents.summaries[p.as_path()].clone())).collect();
            if let Err(e) = store.save_summaries(&current) {
                eprintln!("warning: the ABI summary cache was not saved: {e}");
            }
        }
    }

    // Lint keys and the sessions the uncached files of type-resolution groups need.
    let mut containing: FxHashMap<&Path, Vec<usize>> = FxHashMap::default();
    if let Ok(p) = &project {
        for (i, s) in p.sessions.iter().enumerate() {
            for f in &s.kotlin_sources {
                containing.entry(f.as_path()).or_default().push(i);
            }
        }
    }
    let n_sessions = project.as_ref().map_or(0, |p| p.sessions.len());
    let mut analyze: Vec<bool> = match (&project, &fp) {
        (Ok(p), Some(fp)) => p.sessions.iter().zip(&fp.sessions).map(|(s, k)| store.sessions.get(&s.name).is_none_or(|(c, _)| c != k)).collect(),
        _ => vec![true; n_sessions],
    };
    let mut lint_keys: Vec<Vec<Option<Key>>> = Vec::new();
    if let Ok(groups) = &groups {
        for g in groups {
            let keys: Vec<Option<Key>> = g
                .files
                .iter()
                .map(|f| {
                    let fp = fp.as_ref().filter(|_| !fix)?;
                    let sessions = containing.get(f.as_path()).map(|v| v.as_slice()).unwrap_or_default();
                    let mut h = KeyHasher::new("lint");
                    h.key(fp.environment).key(g.key).path(f).key(fp.contents.keys[f.as_path()]);
                    if g.typed {
                        for s in sessions {
                            h.key(fp.sessions[*s]);
                        }
                    }
                    Some(h.finish())
                })
                .collect();
            if g.typed {
                for (f, k) in g.files.iter().zip(&keys) {
                    if k.is_none_or(|k| !store.lint.contains_key(&k)) {
                        for s in containing.get(f.as_path()).into_iter().flatten() {
                            analyze[*s] = true;
                        }
                    }
                }
            }
            lint_keys.push(keys);
        }
    }

    let n_analyzed = analyze.iter().filter(|a| **a).count();
    let (types_result, resolution) = match project {
        Ok(project) => {
            let names: Vec<String> = project.sessions.iter().map(|s| s.name.clone()).collect();
            let resolved = check_types(&project, jdk.as_deref(), &analyze, fp.as_mut().map(|fp| std::mem::take(&mut fp.contents.trees)).unwrap_or_default());
            match resolved {
                Some((fresh, typed)) => {
                    let reports: Vec<&SessionReport> = fresh
                        .iter()
                        .zip(&names)
                        .map(|(r, name)| r.as_ref().unwrap_or_else(|| &store.sessions.get(name).expect("a session without analysis has a cached report").1))
                        .collect();
                    let code = print_type_report(&reports, out);
                    if let Some(fp) = fp.as_ref().filter(|_| n_analyzed > 0 || store.sessions.len() != names.len()) {
                        // A session that was not checked has no result to reuse: whether it can be
                        // checked depends on files (build outputs of its dependencies) that its
                        // fingerprint does not cover.
                        let entries = names.iter().zip(&fp.sessions).zip(&reports).filter(|(_, r)| !r.incomplete).map(|((n, k), r)| (n.clone(), *k, (*r).clone())).collect();
                        if let Err(e) = store.save_types(entries) {
                            eprintln!("warning: the type-check cache was not saved: {e}");
                        }
                    }
                    (code, typed.map_or(Resolution::NotNeeded, Resolution::Resolved))
                }
                None => (ExitCode::from(2), Resolution::Failed),
            }
        }
        Err(_) => (ExitCode::from(2), Resolution::Failed),
    };
    let lint_result = match groups {
        Ok(_) if options.types_only => ExitCode::SUCCESS,
        Ok(groups) => {
            let use_cache = !matches!(resolution, Resolution::Failed);
            let cached: Vec<Vec<Option<&FileLint>>> = lint_keys.iter().map(|keys| keys.iter().map(|k| k.filter(|_| use_cache).and_then(|k| store.lint.get(&k))).collect()).collect();
            let typed_files: FxHashSet<PathBuf> = groups.iter().filter(|g| g.full).flat_map(|g| g.task_files.iter().cloned()).collect();
            // Live heap after type checking, before linting (the peak of a cold run).
            #[cfg(feature = "heap-profile")]
            crate::heap_profile::report();
            let (code, fresh) = run_lint(groups, &cached, resolution, &model_path, &typed_files, out, fix, lint_tasks(&detekt).len());
            let n_linted = cached.iter().flatten().filter(|c| c.is_none()).count();
            if let (Some(fresh), Some(_)) = (fresh, fp.as_ref().filter(|_| !fix && use_cache)) {
                let entries: Vec<(Key, FileLint)> = lint_keys.iter().flatten().zip(fresh.into_iter().flatten()).filter_map(|(k, l)| Some(((*k)?, l))).collect();
                // Unchanged: every entry came from the cache, and no cached entry is stale.
                let changed = n_linted > 0 || entries.len() != store.lint.len();
                if changed {
                    if let Err(e) = store.save_lint(entries) {
                        eprintln!("warning: the lint cache was not saved: {e}");
                    }
                }
            }
            code
        }
        Err(code) => code,
    };
    eprintln!(
        "cache: {n_analyzed}/{n_sessions} sessions analyzed; fingerprints {:?}, total {:?}",
        t_fingerprints,
        t0.elapsed()
    );
    if types_result == ExitCode::from(2) || lint_result == ExitCode::from(2) || unchecked_compilations {
        ExitCode::from(2)
    } else if types_result == ExitCode::SUCCESS && lint_result == ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// Type check of the sessions selected by `analyze` (over their dependencies): their reports by
/// session index (`None` for the others) and the resolution for the type-resolution lint
/// (`None` when no session is analyzed). `None` when the analysis failed (reported).
fn check_types(
    project: &ktrs_project::Project,
    jdk: Option<&Path>,
    analyze: &[bool],
    mut parsed: FxHashMap<PathBuf, ktrs_syntax::SyntaxTree>,
) -> Option<(Vec<Option<SessionReport>>, Option<typed::TypedAnalysis>)> {
    let n = project.sessions.len();
    if !analyze.iter().any(|a| *a) {
        return Some((vec![None; n], None));
    }
    let t0 = Instant::now();
    let copy = ktrs_project::Project { root_dir: project.root_dir.clone(), sessions: project.sessions.clone(), failed: project.failed.clone() };
    let (restricted, original) = typed::restrict_sessions(copy, analyze);
    let mut analysis = match ktrs_resolve::driver::Analysis::load_parsed(restricted, &mut parsed) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            return None;
        }
    };
    if let Some(jdk) = jdk {
        for s in &mut analysis.sessions {
            s.session.binary_classpath.push(jdk.to_path_buf());
        }
    }
    let classes: usize = analysis.sessions.iter().map(|s| s.sources.class_count()).sum();
    eprintln!(
        "{} sessions, {} files, {} source classes; parse+hir {:?}, index {:?}",
        analysis.sessions.len(),
        analysis.files.len(),
        classes,
        analysis.timings.parse_and_build,
        analysis.timings.index,
    );
    let t1 = Instant::now();
    let resolver: &'static ktrs_resolve::session::Resolver = match ktrs_resolve::session::resolver_with_binary_classpaths(&analysis) {
        Ok(r) => Box::leak(Box::new(r)),
        Err(e) => {
            eprintln!("error: {e}");
            return None;
        }
    };
    let t2 = Instant::now();
    // Restricted session index → whether its bodies are resolved and its diagnostics reported.
    let analyzed: Vec<bool> = original.iter().map(|o| analyze[*o]).collect();
    let (h, b, phase) = ktrs_resolve::body::pipeline::with_big_stacks(|| {
        let h = ktrs_resolve::phases::run_header_phases(resolver);
        let phase = ktrs_resolve::body::pipeline::create_phase(resolver);
        let b = ktrs_resolve::body::pipeline::run_for(phase, true, &|s| analyzed[s.0 as usize]);
        (h, b, phase)
    });
    let t3 = Instant::now();
    let header_diagnostics = resolver.sink.take_sorted();
    let t_resolved = t0.elapsed();
    let files: Vec<_> = analysis.files.iter().filter(|f| analyzed[f.session.0 as usize]).map(|f| f.id).collect();
    let mut diagnostics: Vec<_> = header_diagnostics.iter().filter(|d| analyzed[analysis.files[d.file.idx()].session.0 as usize]).cloned().collect();
    diagnostics.extend(ktrs_resolve::body::pipeline::collect_diagnostics(phase, &files));
    let diagnostic_settings: Vec<ktrs_resolve::checkers::factory::DiagnosticSettings> =
        analysis.sessions.iter().map(|s| ktrs_resolve::checkers::factory::DiagnosticSettings::from_project(&s.session.settings)).collect();
    let diagnostics = ktrs_resolve::body::pipeline::run_checkers(phase, &|f| &analysis.files[f.idx()].tree, &files, &|s| &diagnostic_settings[s.0 as usize], diagnostics);
    let t4 = Instant::now();
    eprintln!(
        "phases: sessions {:?}, imports {:?}, supertypes {:?}, sealed {:?}, types {:?}, import checks {:?}, status {:?}, implicit types {:?}, body {:?}, diagnostics {:?}; total {:?}",
        t2 - t1,
        h.imports,
        h.supertypes,
        h.sealed,
        h.types,
        h.import_checks,
        b.status,
        b.implicit_types,
        b.body_resolve,
        t4 - t3,
        t0.elapsed()
    );
    let incomplete = typed::incomplete_sessions(&analysis.sessions.iter().map(|s| &s.session).collect::<Vec<_>>());
    for path in typed::missing_build_outputs(&analysis.sessions.iter().map(|s| &s.session).collect::<Vec<_>>()) {
        eprintln!("error: missing build output on a classpath: {}", path.display());
    }
    let reports = session_reports(&analysis, &diagnostics, &b.failures, &diagnostic_settings, &incomplete);
    let mut fresh = vec![None; n];
    for (i, r) in reports.into_iter().enumerate() {
        if analyzed[i] {
            fresh[original[i]] = Some(r);
        }
    }
    let typed = typed::TypedAnalysis::from_check(analysis, phase, &header_diagnostics, &b.failures, vec![("check", t_resolved)]);
    Some((fresh, Some(typed)))
}

/// 1-based line and column of the byte `offset` of `text` as kotlinc prints them: the column
/// counts Java chars (UTF-16 code units) from the start of the line, not bytes.
fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset];
    let line_start = before.rfind('\n').map(|p| p + 1).unwrap_or(0);
    (before.matches('\n').count() + 1, before[line_start..].encode_utf16().count() + 1)
}

/// What every session of `analysis` contributes to the report, like kotlinc's message
/// collector per compilation.
fn session_reports(
    analysis: &ktrs_resolve::driver::Analysis,
    diagnostics: &[ktrs_resolve::diagnostics::Diagnostic],
    failures: &[(ktrs_sema::hir::FileId, String)],
    settings: &[ktrs_resolve::checkers::factory::DiagnosticSettings],
    incomplete: &[bool],
) -> Vec<SessionReport> {
    use ktrs_resolve::diagnostics::Severity;
    let mut reports: Vec<SessionReport> = incomplete.iter().map(|i| SessionReport { incomplete: *i, ..Default::default() }).collect();
    let mut reported: Vec<Vec<(&ktrs_resolve::diagnostics::Diagnostic, bool, (u32, u32))>> = vec![Vec::new(); reports.len()];
    for d in diagnostics {
        let f = &analysis.files[d.file.idx()];
        let s = f.session.0 as usize;
        // Sessions whose classpath lacks the output of a compilation that was not exported (its
        // sources are not analyzed and its classes were never built) cannot resolve cleanly.
        if incomplete[s] {
            reports[s].skipped += 1;
            continue;
        }
        // Severities and `@Suppress` were applied by the checker stage; `-nowarn` and
        // `-Werror` are applied here like the CLI's message collector.
        let settings = &settings[s];
        if !settings.is_reported(d.severity) {
            continue;
        }
        // Positioning strategies that differ in the project's compiler release.
        if let Some(range) = settings.range(d, &f.tree) {
            reported[s].push((d, settings.fails_compilation(d.severity), range));
        }
    }
    for (s, entries) in reported.into_iter().enumerate() {
        // `GroupingMessageCollector.flush`: a compilation with errors reports only its errors
        // unless `-Xreport-all-warnings` is given.
        let has_errors = entries.iter().any(|(d, _, _)| d.severity == Severity::Error);
        let mut printed = std::collections::HashSet::new();
        for (d, fails, range) in entries {
            if d.severity != Severity::Error && has_errors && !settings[s].report_all_warnings {
                continue;
            }
            let f = &analysis.files[d.file.idx()];
            let (line_no, col) = line_col(f.tree.text(), range.0 as usize);
            let prefix = if d.severity == Severity::Error { "e" } else { "w" };
            let message = ktrs_resolve::checkers::messages::render_or_raw(d.factory, &d.args);
            let line = format!("{prefix}: file://{}:{line_no}:{col} {message}", f.path.display());
            // `GroupingMessageCollector` keeps messages in a `LinkedHashMultimap`: a message
            // repeated at one location (two `reportOn`s with the same rendered text) prints once.
            if !printed.insert((d.file, range, line.clone())) {
                continue;
            }
            reports[s].diagnostics.push(ReportedDiagnostic {
                path: f.path.clone(),
                range,
                line,
                fails,
                factory: d.factory.to_owned(),
                position: (line_no as u32, col as u32),
                error: d.severity == Severity::Error,
                message,
            });
        }
    }
    let mut failures = failures.to_vec();
    failures.sort();
    failures.dedup_by(|a, b| a.0 == b.0);
    for (f, msg) in &failures {
        let file = &analysis.files[f.idx()];
        reports[file.session.0 as usize].failures.push(format!("e: file://{}: internal error: {}", file.path.display(), msg.lines().next().unwrap_or("")));
    }
    reports
}

/// Prints the type-check report of all sessions (in session order): diagnostics sorted by path
/// and range, then internal errors.
fn print_type_report(reports: &[&SessionReport], out: &mut Output) -> ExitCode {
    let skipped_sessions = reports.iter().filter(|r| r.incomplete).count();
    if skipped_sessions > 0 {
        // Not a verdict: these sessions were not checked (exit code 2 below).
        eprintln!("error: {skipped_sessions} sessions were not checked: a build output on their classpath does not exist (build it, e.g. the jar task of that project, and run again)");
    }
    let mut reported: Vec<&ReportedDiagnostic> = reports.iter().flat_map(|r| &r.diagnostics).collect();
    reported.sort_by(|a, b| (a.path.as_path(), a.range).cmp(&(b.path.as_path(), b.range)));
    let mut errors = 0usize;
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for d in &reported {
        *counts.entry(&d.factory).or_default() += 1;
        if d.fails {
            errors += 1;
        }
        out.type_diagnostic(d);
    }
    let failures: Vec<&String> = reports.iter().flat_map(|r| &r.failures).collect();
    for f in &failures {
        out.internal_error(f);
        errors += 1;
    }
    let skipped: usize = reports.iter().map(|r| r.skipped).sum();
    eprintln!("{} diagnostics ({} errors); {} diagnostics in incomplete sessions not reported; {} files failed", reported.len(), errors, skipped, failures.len());
    for (f, n) in &counts {
        eprintln!("  {f}: {n}");
    }
    if skipped_sessions > 0 {
        ExitCode::from(2)
    } else if errors > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// Whether Gradle resolved a classpath for the task: what makes it a type-resolution task.
fn has_classpath(t: &ktrs_project::DetektTask) -> bool {
    matches!(&t.classpath, ktrs_project::Resolved::Ok(cp) if !cp.is_empty())
}

/// The detekt tasks `ktrs check` runs next to a task with a classpath: all but those without one.
/// A task whose classpath Gradle could not resolve is linted without type resolution.
fn linted_task(t: &ktrs_project::DetektTask) -> bool {
    !matches!(&t.classpath, ktrs_project::Resolved::Ok(cp) if cp.is_empty())
}

/// The detekt tasks `ktrs check` lints: those with a classpath (`detektMain`, ...: they cover
/// the plain task's files), or, when Gradle resolved none, all of them (the plain `detekt` task
/// is then what covers the files: no type resolution).
fn lint_tasks(detekt: &[ktrs_project::DetektTask]) -> Vec<&ktrs_project::DetektTask> {
    if detekt.iter().any(has_classpath) {
        detekt.iter().filter(|t| linted_task(t)).collect()
    } else {
        detekt.iter().collect()
    }
}

/// detekt tasks with identical settings, linted by one engine.
struct LintGroup {
    engine: ktrs_lint::Engine,
    /// The task inputs (as given, for the type resolution of a failed check).
    task_files: Vec<PathBuf>,
    /// The linted files: Kotlin sources and scripts, sorted.
    files: Vec<PathBuf>,
    auto_correct: bool,
    /// detekt's `--analysis-mode full` (tasks with a classpath).
    full: bool,
    /// Lints with the files' semantic models.
    typed: bool,
    /// The settings' part of the files' cache keys.
    key: Key,
    /// The detekt baseline of each linted file's task (`Detekt.baseline`), if it exists.
    baselines: std::sync::Arc<FxHashMap<PathBuf, std::sync::Arc<FxHashSet<String>>>>,
    /// When the build fails: on severity `error` (detekt 2), or detekt 1.x's `maxIssues`, per task.
    failure: Failure,
}

enum Failure {
    Severity,
    /// detekt 1.x: the policy of the group's config and the files of each of its tasks.
    MaxIssues(ktrs_lint::detekt1::FailurePolicy, Vec<FxHashSet<String>>),
}

impl LintGroup {
    /// Whether `issues` (of this group, after the baseline) fail the build.
    fn fails(&self, issues: &[ktrs_lint::Issue]) -> bool {
        match &self.failure {
            Failure::Severity => issues.iter().any(|i| i.severity == ktrs_lint::Severity::Error && !i.auto_corrected),
            Failure::MaxIssues(policy, tasks) => tasks.iter().any(|files| policy.fails(policy.weighted_count(issues.iter().filter(|i| files.contains(&i.path))))),
        }
    }
}

/// The detekt dialect of a task: `Some(formatting)` for detekt 1.x (with the detekt-formatting
/// plugin on its plugin classpath or not), `None` for detekt 2.
fn detekt1_dialect(t: &ktrs_project::DetektTask) -> Result<Option<bool>, String> {
    let version = match &t.detekt_version {
        None => return Ok(None),
        Some(ktrs_project::Resolved::Ok(v)) => v,
        Some(ktrs_project::Resolved::Failed { error }) => return Err(format!("{}:{}: the detekt classpath could not be resolved by Gradle: {error}", t.project, t.task)),
    };
    if !ktrs_lint::detekt1::is_detekt1(version) {
        return Ok(None);
    }
    let formatting = match &t.plugin_classpath {
        ktrs_project::Resolved::Ok(jars) => jars.iter().any(|j| j.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("detekt-formatting-"))),
        // Reported as a warning with the plugin rules below.
        ktrs_project::Resolved::Failed { .. } => false,
    };
    Ok(Some(formatting))
}

/// Groups the detekt tasks with a classpath (`detektMain`, `detektTest`, ...: they cover the
/// files of the plain `detekt` task and the generated sources) and builds their engines. Errors
/// are reported; the result is the lint's exit code then.
fn prepare_lint(detekt: &[ktrs_project::DetektTask], root_dir: &Path, auto_correct_override: Option<bool>, extra: &[crate::ExtraRules]) -> Result<Vec<LintGroup>, ExitCode> {
    let tasks = lint_tasks(detekt);
    if detekt.is_empty() {
        // The project does not apply detekt: only its compilations are checked.
        eprintln!("no detekt tasks in the model: lint skipped");
        return Ok(Vec::new());
    }
    if !tasks.iter().any(|t| has_classpath(t)) {
        // The project applies detekt but no task has a classpath (a plain `detekt` task only, or
        // Gradle could not resolve the source sets' classpaths): lint every task's inputs.
        let names = tasks.iter().map(|t| format!("{}:{}", t.project, t.task)).collect::<Vec<_>>().join(", ");
        eprintln!("warning: no detekt task with a classpath (detektMain, ...) in the model: linting the inputs of {names} without type resolution, rules requiring types are skipped");
    }
    for t in &tasks {
        if t.all_rules == Some(true) {
            eprintln!("error: {}: `allRules = true` is not supported yet", t.project);
            return Err(ExitCode::from(2));
        }
    }
    // detekt's Gradle plugin passes `--analysis-mode full` to tasks with a non-empty classpath
    // (`detektMain`, `detektTest`, ...) and `light` otherwise (`detekt`).
    let full_mode = |t: &ktrs_project::DetektTask| match &t.classpath {
        ktrs_project::Resolved::Ok(cp) => !cp.is_empty(),
        ktrs_project::Resolved::Failed { error } => {
            eprintln!("warning: {}:{}: the classpath could not be resolved by Gradle, rules requiring type resolution are skipped: {error}", t.project, t.task);
            false
        }
    };
    // detekt ignores a configured baseline file that does not exist.
    let mut loaded: FxHashMap<PathBuf, std::sync::Arc<FxHashSet<String>>> = FxHashMap::default();
    let mut baselines: FxHashMap<PathBuf, std::sync::Arc<FxHashSet<String>>> = FxHashMap::default();
    for t in &tasks {
        let Some(b) = t.baseline.as_ref().filter(|b| b.is_file()) else { continue };
        let ids = match loaded.get(b) {
            Some(ids) => ids.clone(),
            None => match crate::baseline::load(b) {
                Ok(ids) => loaded.entry(b.clone()).or_insert(std::sync::Arc::new(ids)).clone(),
                Err(e) => {
                    eprintln!("error: {}:{}: baseline: {e}", t.project, t.task);
                    return Err(ExitCode::from(2));
                }
            },
        };
        for f in &t.sources {
            baselines.insert(f.clone(), ids.clone());
        }
    }
    let baselines = std::sync::Arc::new(baselines);
    let providers = crate::all_providers(extra);
    let mut plugins: Vec<crate::plugin_rules::PluginRules> = Vec::new();
    let mut seen_jars = FxHashSet::default();
    for t in &tasks {
        match &t.plugin_classpath {
            ktrs_project::Resolved::Ok(jars) => {
                for jar in jars {
                    if !seen_jars.insert(jar.clone()) {
                        continue;
                    }
                    match crate::plugin_rules::read_plugin(jar) {
                        Ok(Some(p)) => plugins.push(p),
                        Ok(None) => {}
                        Err(e) => eprintln!("warning: detekt plugin {e}; its rules are not checked by ktrs"),
                    }
                }
            }
            ktrs_project::Resolved::Failed { error } => eprintln!("warning: {}:{}: the detekt plugin classpath could not be resolved by Gradle: {error}", t.project, t.task),
        }
    }
    let mut unimplemented: std::collections::BTreeMap<PathBuf, std::collections::BTreeSet<String>> = Default::default();
    let mut unported_detekt1: std::collections::BTreeSet<String> = Default::default();
    type GroupKey = (Vec<PathBuf>, bool, PathBuf, bool, bool, Option<bool>);
    // The group's files and the sources of each of its tasks.
    let mut keyed: Vec<(GroupKey, Vec<PathBuf>, Vec<&[PathBuf]>)> = Vec::new();
    for t in &tasks {
        let dialect = match detekt1_dialect(t) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("error: {e}");
                return Err(ExitCode::from(2));
            }
        };
        let key = (
            t.config.clone(),
            t.build_upon_default_config.unwrap_or(false),
            t.base_path.clone().unwrap_or_else(|| root_dir.to_path_buf()),
            auto_correct_override.unwrap_or(t.auto_correct.unwrap_or(false)),
            full_mode(t),
            dialect,
        );
        match keyed.iter_mut().find(|(k, _, _)| *k == key) {
            Some((_, files, per_task)) => {
                files.extend(t.sources.iter().cloned());
                per_task.push(&t.sources);
            }
            None => keyed.push((key, t.sources.clone(), vec![&t.sources])),
        }
    }
    // The type-resolution lint resolves the compilations of all files linted in full mode.
    let any_full = keyed.iter().any(|(k, files, _)| k.4 && !files.is_empty());
    let mut groups = Vec::new();
    for ((configs, build_upon, base, auto_correct, full, detekt1), task_files, per_task) in keyed {
        let mut files = task_files.clone();
        files.sort();
        files.dedup();
        files.retain(|f| matches!(f.extension().and_then(|e| e.to_str()), Some("kt") | Some("kts")));
        let mut key = KeyHasher::new("lint group");
        let mut user: Option<ktrs_lint::Config> = None;
        for c in configs.iter().rev() {
            let text = std::fs::read_to_string(c).map_err(|e| e.to_string());
            if let Ok(t) = &text {
                key.path(c).str(t);
            }
            let cfg = match text.and_then(|t| ktrs_lint::Config::from_yaml_str(&t).map_err(|e| e.to_string())) {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("error: {}: {e}", c.display());
                    return Err(ExitCode::from(2));
                }
            };
            // detekt: later config files override earlier ones.
            user = Some(match user {
                Some(prev) => cfg.with_fallback(&prev),
                None => cfg,
            });
        }
        // `ktrs.yml` at the project root overrides the detekt configuration (same format): rules
        // switched on or off, parameters, for ktrs only.
        let project_config = root_dir.join(PROJECT_CONFIG_FILE);
        if project_config.is_file() {
            let parsed = std::fs::read_to_string(&project_config)
                .map_err(|e| e.to_string())
                .inspect(|t| {
                    key.path(&project_config).str(t);
                })
                .and_then(|t| ktrs_lint::Config::from_yaml_str(&t).map_err(|e| e.to_string()));
            match parsed {
                Ok(cfg) => {
                    // `excludes`: files (globs relative to the project root) ktrs does not lint.
                    let excludes = cfg.str_list_or("excludes", &[]).iter().map(|g| ktrs_lint::glob::Glob::new(g)).collect::<Result<Vec<_>, _>>();
                    let excludes = match excludes {
                        Ok(x) => x,
                        Err(e) => {
                            eprintln!("error: {}: excludes: {}", project_config.display(), e.0);
                            return Err(ExitCode::from(2));
                        }
                    };
                    files.retain(|f| {
                        let rel = f.strip_prefix(root_dir).unwrap_or(f).to_string_lossy();
                        !excludes.iter().any(|g| g.matches(&rel))
                    });
                    user = Some(match user {
                        Some(prev) => cfg.with_fallback(&prev),
                        None => cfg,
                    })
                }
                Err(e) => {
                    eprintln!("error: {}: {e}", project_config.display());
                    return Err(ExitCode::from(2));
                }
            }
        }
        // detekt 1.x: its rules (1.x ids and defaults) on the ported rules, its config dialect.
        let detekt1_rules = detekt1.map(|formatting| {
            let mut r = ktrs_lint::detekt1::rules(&ktrs_lint::rules::all(), formatting);
            r.providers.extend(extra.iter().flat_map(|f| f()));
            r
        });
        let providers = detekt1_rules.as_ref().map_or(&providers, |r| &r.providers);
        let config = match detekt1 {
            Some(formatting) => ktrs_lint::detekt1::effective_config(user, build_upon, providers, formatting),
            None => ktrs_lint::default_config::effective_config(user, build_upon, providers),
        };
        let failure = match &detekt1_rules {
            Some(r) => {
                unported_detekt1.extend(ktrs_lint::detekt1::unported_active_rules(&config, &r.unported));
                let tasks = per_task.iter().map(|files| files.iter().map(|f| f.to_string_lossy().into_owned()).collect()).collect();
                Failure::MaxIssues(ktrs_lint::detekt1::FailurePolicy::of(&config), tasks)
            }
            None => Failure::Severity,
        };
        let engine = if full { ktrs_lint::Engine::with_type_resolution(providers, &config, &base) } else { ktrs_lint::Engine::new(providers, &config, &base) };
        let mut engine = match engine {
            Ok(e) => e,
            Err(e) => {
                eprintln!("error: {e}");
                return Err(ExitCode::from(2));
            }
        };
        let custom = match crate::custom_rules(&[], &configs) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("error: {e}");
                return Err(ExitCode::from(2));
            }
        };
        if let Err(e) = engine.add_custom_rules(&custom, &config) {
            eprintln!("error: {e}");
            return Err(ExitCode::from(2));
        }
        if !plugins.is_empty() {
            let implemented = providers.iter().map(|p| p.meta.id.to_string()).chain(custom.iter().map(|c| c.meta.id.to_string())).collect();
            for p in &plugins {
                unimplemented.entry(p.jar.clone()).or_default().extend(crate::plugin_rules::unimplemented_active_rules(p, &config, &implemented));
            }
        }
        engine.autocorrect = auto_correct;
        // The custom rules' files (`custom_rules` loads the ktrs-rules.yml next to each config).
        for c in &configs {
            let Some(rules) = c.parent().map(|d| d.join(ktrs_lint::custom::RULES_FILE_NAME)).filter(|f| f.is_file()) else { continue };
            let inputs = ktrs_lint::custom::input_files(&rules).and_then(|fs| fs.iter().map(|f| std::fs::read_to_string(f).map(|t| (f.clone(), t)).map_err(|e| format!("{}: {e}", f.display()))).collect::<Result<Vec<_>, String>>());
            match inputs {
                Ok(inputs) => {
                    for (f, t) in inputs {
                        key.path(&f).str(&t);
                    }
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    return Err(ExitCode::from(2));
                }
            }
        }
        let typed = any_full && full && engine.type_aware_rule_count() > 0;
        let dialect_key = match detekt1 {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        key.path(&base).u64(build_upon as u64).u64(auto_correct as u64).u64(full as u64).u64(typed as u64).u64(dialect_key);
        groups.push(LintGroup { engine, task_files, files, auto_correct, full, typed, key: key.finish(), baselines: baselines.clone(), failure });
    }
    crate::plugin_rules::warn(&unimplemented);
    if !unported_detekt1.is_empty() {
        let list = unported_detekt1.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
        eprintln!(
            "warning: detekt 1.x: {} active rules have no ktrs implementation (detekt 2 removed them) and are not checked: {list} (deactivate them in ktrs.yml)",
            unported_detekt1.len()
        );
    }
    Ok(groups)
}

/// Lints the files of `groups` that have no `cached` result. Returns the exit code and, when
/// the lint succeeded, every file's result (by group and file).
#[allow(clippy::too_many_arguments)]
fn run_lint(
    groups: Vec<LintGroup>,
    cached: &[Vec<Option<&FileLint>>],
    resolution: Resolution,
    model_path: &Path,
    typed_files: &FxHashSet<PathBuf>,
    out: &mut Output,
    write: bool,
    n_tasks: usize,
) -> (ExitCode, Option<Vec<Vec<FileLint>>>) {
    let t0 = Instant::now();
    let owned;
    let typed: Option<&typed::TypedAnalysis> = match resolution {
        Resolution::Resolved(r) => {
            owned = r;
            Some(&owned)
        }
        Resolution::NotNeeded => None,
        Resolution::Failed if typed_files.is_empty() => None,
        Resolution::Failed => match typed::TypedAnalysis::resolve(model_path, typed_files) {
            Ok(a) => {
                let phases: Vec<String> = a.timings.iter().map(|(n, d)| format!("{n} {d:?}")).collect();
                eprintln!("type resolution: {} sessions, {} files; {}", a.analysis.sessions.len(), a.analysis.files.len(), phases.join(", "));
                owned = a;
                Some(&owned)
            }
            Err(e) => {
                eprintln!("error: {e}");
                return (ExitCode::from(2), None);
            }
        },
    };
    let t_lint = Instant::now();
    let mut all_issues = Vec::new();
    let mut results: Vec<Vec<FileLint>> = Vec::new();
    let mut n_files = 0;
    let mut n_linted = 0;
    let mut fixed_files = 0;
    let mut skipped: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut n_typed = 0usize;
    let mut names = cache::Interner::default();
    let mut failed = false;
    for (g, cached) in groups.iter().zip(cached) {
        n_files += g.files.len();
        let dirty: Vec<PathBuf> = g.files.iter().zip(cached).filter(|(_, c)| c.is_none()).map(|(f, _)| f.clone()).collect();
        n_linted += dirty.len();
        let sources = match group_sources(&dirty, if g.typed { typed } else { None }) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: {e}");
                return (ExitCode::from(2), None);
            }
        };
        let lint = |(path, text): &(String, Cow<'_, str>)| -> FileLint {
            let (issues, reason) = lint_file(&g.engine, g.typed, typed, path, text);
            FileLint { issues: issues.iter().map(CachedIssue::new).collect(), skipped: reason.map(str::to_owned) }
        };
        let t_group = Instant::now();
        let mut fresh: Vec<FileLint> = if g.typed { ktrs_resolve::body::pipeline::with_big_stacks(|| sources.par_iter().map(lint).collect()) } else { sources.par_iter().map(lint).collect() };
        if ktrs_lint::engine::profile::enabled() {
            eprintln!("lint group: {} files (typed {}) in {:?}", sources.len(), g.typed, t_group.elapsed());
        }
        let mut group_results = Vec::with_capacity(g.files.len());
        let mut issues = Vec::new();
        let mut fresh_iter = fresh.drain(..);
        for c in cached {
            let r = match c {
                Some(c) => (*c).clone(),
                None => fresh_iter.next().expect("a result per uncached file"),
            };
            if g.typed {
                match &r.skipped {
                    Some(reason) => *skipped.entry(reason.clone()).or_default() += 1,
                    None => n_typed += 1,
                }
            }
            for i in &r.issues {
                match i.issue(&mut names) {
                    Ok(i) => issues.push(i),
                    Err(e) => {
                        eprintln!("error: {e}");
                        return (ExitCode::from(2), None);
                    }
                }
            }
            group_results.push(r);
        }
        drop(fresh_iter);
        issues.sort_by(|a, b| (&a.path, a.finding.start, a.finding.rule).cmp(&(&b.path, b.finding.start, b.finding.rule)));
        if g.auto_correct && write {
            // Only uncached files are in `sources`: --fix uses no cached results.
            match crate::write_fixes(&sources, &issues) {
                Ok(n) => fixed_files += n,
                Err(e) => {
                    eprintln!("error: {e}");
                    return (ExitCode::from(2), None);
                }
            }
        }
        // `BaselineResultMapping.filterByBaseline`: after the rules ran (auto-corrections apply).
        issues.retain(|i| !g.baselines.get(Path::new(&i.path)).is_some_and(|ids| ids.contains(&i.baseline_id())));
        failed |= g.fails(&issues);
        all_issues.extend(issues);
        results.push(group_results);
    }
    for (reason, n) in &skipped {
        eprintln!("warning: {n} files linted without type resolution ({reason}); rules requiring types are skipped for them");
    }
    if groups.iter().any(|g| g.typed) {
        eprintln!("{n_typed} files linted with type resolution ({n_linted} not cached) in {:?}", t_lint.elapsed());
    }
    if ktrs_lint::engine::profile::enabled() {
        eprint!("{}", ktrs_lint::engine::profile::report(60));
    }
    out.lint(&all_issues);
    let corrected = all_issues.iter().filter(|i| i.auto_corrected).count();
    eprintln!("{} detekt tasks, {} files, {} issues ({} auto-corrected, {} files rewritten) in {:?}", n_tasks, n_files, all_issues.len(), corrected, fixed_files, t0.elapsed());
    (if failed { ExitCode::from(1) } else { ExitCode::SUCCESS }, Some(results))
}

/// The texts of `files`: a file resolved by `typed` is the text its syntax tree was parsed from
/// (the contents its cache key and analysis are of), the others are read.
fn group_sources<'a>(files: &[PathBuf], typed: Option<&'a typed::TypedAnalysis>) -> Result<Vec<(String, Cow<'a, str>)>, String> {
    files
        .par_iter()
        .map(|p| {
            let text = match typed.and_then(|t| Some(t.tree(t.file(p).ok()?).text())) {
                Some(text) => Cow::Borrowed(text),
                None => Cow::Owned(std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?),
            };
            Ok((p.to_string_lossy().into_owned(), text))
        })
        .collect()
}

/// Lints one file, with its semantic model in a type-resolution group (`typed`): the issues in
/// the engine's order and, when the semantic model is not used, why.
fn lint_file(engine: &ktrs_lint::Engine, typed_group: bool, typed: Option<&typed::TypedAnalysis>, path: &str, text: &str) -> (Vec<ktrs_lint::Issue>, Option<&'static str>) {
    let plain = |reason| {
        let text = ktrs_lint::engine::normalize_line_separators(text);
        let tree = if path.ends_with(".kts") { ktrs_syntax::parse_script(&text) } else { ktrs_syntax::parse_file(&text) };
        let issues = engine.lint(path, &tree);
        ktrs_syntax::recycle(tree);
        (issues, reason)
    };
    if !typed_group {
        return plain(None);
    }
    // Without a resolution (no session needed analysis) the file is in no compilation.
    let file = match typed {
        Some(typed) => typed.file(Path::new(path)),
        None => Err(typed::Unavailable::NotInCompilation),
    };
    let file = file.map_err(|u| match u {
        typed::Unavailable::NotInCompilation => "not a source of an exported compilation",
        typed::Unavailable::IncompleteSession => "compilation depends on compilations that were not exported",
        typed::Unavailable::InternalError => "internal resolution error",
    });
    // The resolved tree is of the file as read; detekt lints LF-normalized text.
    let file = file.and_then(|f| if text.contains('\r') { Err("CR line separators") } else { Ok(f) });
    match file {
        Ok(f) => {
            let typed = typed.expect("resolved file");
            let semantic = ktrs_lint::engine::profile::time("<semantic index>", || typed.semantic(f));
            (engine.lint_with_semantic(path, typed.tree(f), Some(&semantic)), None)
        }
        Err(reason) => plain(Some(reason)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn columns_count_utf16_code_units_like_kotlinc() {
        // kotlinc 2.4.21 reports the call of `old` on these lines at 2:31 and 3:28.
        let text = "fun f() {}\nfun use() = listOf(\"不道德公會東立\", old(\"q\"))\nfun use() = listOf(\"😀😀\", old(\"q\"))\n";
        let at = |line: &str| text.find(line).unwrap() + text[text.find(line).unwrap()..].find("old").unwrap();
        assert_eq!(super::line_col(text, at("fun use() = listOf(\"不")), (2, 31));
        assert_eq!(super::line_col(text, at("fun use() = listOf(\"😀")), (3, 28));
        assert_eq!(super::line_col(text, 0), (1, 1));
    }
}
