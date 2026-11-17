//! Type resolution for `ktrs lint --model` tasks that run in detekt's `--analysis-mode full`
//! (Gradle detekt tasks with a classpath, e.g. `detektMain`): the compilations whose sources the
//! tasks lint are resolved once with the `check` pipeline, then every file is linted with its
//! semantic model.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_project::{Project, SessionIdx};
use ktrs_resolve::diagnostics::Diagnostic;
use ktrs_resolve::driver::Analysis;
use ktrs_sema::hir::FileId;

/// A resolved subset of the project.
pub struct TypedAnalysis {
    pub analysis: Analysis,
    pub phase: &'static ktrs_resolve::body::BodyPhase,
    by_path: FxHashMap<PathBuf, FileId>,
    /// Header-phase diagnostics by file (part of the files' compiler diagnostics).
    header_diagnostics: FxHashMap<FileId, Vec<Diagnostic>>,
    /// By session: the compilation's classpath lacks outputs of compilations that were not
    /// exported, so its resolution is not trustworthy.
    incomplete: Vec<bool>,
    pub timings: Vec<(&'static str, Duration)>,
}

/// Why a file is linted without its semantic model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unavailable {
    /// Not a source of any exported compilation.
    NotInCompilation,
    /// Its compilation depends on compilations that were not exported.
    IncompleteSession,
    /// The file resolved into an internal error.
    InternalError,
}

/// Keeps the sessions that contain `files` and their dependencies, with indices remapped.
fn restrict(project: Project, files: &FxHashSet<PathBuf>) -> Project {
    let roots: Vec<bool> = project.sessions.iter().map(|s| s.kotlin_sources.iter().any(|f| files.contains(f))).collect();
    restrict_sessions(project, &roots).0
}

/// Keeps the sessions selected by `roots` and their source dependencies and friends
/// (transitively), with indices remapped. Also returns the original index of every kept session.
pub fn restrict_sessions(project: Project, roots: &[bool]) -> (Project, Vec<usize>) {
    let n = project.sessions.len();
    let mut needed = vec![false; n];
    let mut stack: Vec<usize> = (0..n).filter(|i| roots[*i]).collect();
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut needed[i], true) {
            continue;
        }
        let s = &project.sessions[i];
        stack.extend(s.source_dependencies.iter().chain(&s.friends).map(|d| d.0 as usize));
    }
    let mut new_index = vec![None; n];
    let mut original = Vec::new();
    for i in 0..n {
        if needed[i] {
            new_index[i] = Some(SessionIdx(original.len() as u32));
            original.push(i);
        }
    }
    let remap = |v: &[SessionIdx]| v.iter().filter_map(|s| new_index[s.0 as usize]).collect::<Vec<_>>();
    let sessions = project
        .sessions
        .into_iter()
        .filter(|s| needed[s.idx.0 as usize])
        .map(|mut s| {
            s.idx = new_index[s.idx.0 as usize].expect("needed session");
            s.source_dependencies = remap(&s.source_dependencies);
            s.friends = remap(&s.friends);
            s
        })
        .collect();
    (Project { root_dir: project.root_dir, sessions, failed: project.failed }, original)
}

/// A classpath entry that a build would produce (Kotlin classes of a compilation that was not
/// exported, or a jar of a project) and that does not exist.
fn is_missing_build_output(p: &Path) -> bool {
    let text = p.to_string_lossy();
    // The path test first: the callers ask for every classpath entry of every session (8k on
    // the 552-session benchmark), and `exists` is a file system call.
    (text.contains("/build/classes/kotlin/") || text.contains("/build/libs/")) && !p.exists()
}

/// The distinct missing build outputs on the classpaths of `sessions`, sorted.
pub fn missing_build_outputs(sessions: &[&ktrs_project::Session]) -> Vec<PathBuf> {
    let missing: std::collections::BTreeSet<PathBuf> = sessions.iter().flat_map(|s| s.binary_classpath.iter()).filter(|p| is_missing_build_output(p)).cloned().collect();
    missing.into_iter().collect()
}

/// Sessions whose classpath lacks the output of a compilation that was not exported (its
/// sources are not analyzed and its classes were never built), and sessions depending on them
/// (as `ktrs check` reports them).
pub fn incomplete_sessions(sessions: &[&ktrs_project::Session]) -> Vec<bool> {
    let n = sessions.len();
    let mut incomplete: Vec<bool> = sessions.iter().map(|s| s.binary_classpath.iter().any(|p| is_missing_build_output(p))).collect();
    loop {
        let mut changed = false;
        for i in 0..n {
            if !incomplete[i] && sessions[i].source_dependencies.iter().any(|d| incomplete[d.0 as usize]) {
                incomplete[i] = true;
                changed = true;
            }
        }
        if !changed {
            return incomplete;
        }
    }
}

impl TypedAnalysis {
    /// Loads and resolves the compilations containing `files`.
    pub fn resolve(model_path: &Path, files: &FxHashSet<PathBuf>) -> Result<TypedAnalysis, String> {
        let mut timings = Vec::new();
        let t0 = Instant::now();
        let project = ktrs_project::GradleModel::load(model_path).and_then(Project::from_model).map_err(|e| e.to_string())?;
        for f in &project.failed {
            eprintln!("warning: {}:{} was not exported by Gradle (no classpath) and is skipped: {}", f.project, f.task, f.error);
        }
        let project = restrict(project, files);
        let analysis = Analysis::load(project).map_err(|e| e.to_string())?;
        timings.push(("parse+hir+index", t0.elapsed()));
        let t1 = Instant::now();
        let resolver: &'static ktrs_resolve::session::Resolver = Box::leak(Box::new(ktrs_resolve::session::resolver_with_binary_classpaths(&analysis)?));
        let (b, phase) = ktrs_resolve::body::pipeline::with_big_stacks(|| {
            ktrs_resolve::phases::run_header_phases(resolver);
            let phase = ktrs_resolve::body::pipeline::create_phase(resolver);
            (ktrs_resolve::body::pipeline::run(phase, true), phase)
        });
        timings.push(("resolve", t1.elapsed()));
        let mut header_diagnostics: FxHashMap<FileId, Vec<Diagnostic>> = FxHashMap::default();
        for d in resolver.sink.take_sorted() {
            header_diagnostics.entry(d.file).or_default().push(d);
        }
        let mut by_path: FxHashMap<PathBuf, FileId> = analysis.files.iter().map(|f| (f.path.clone(), f.id)).collect();
        for (f, msg) in &b.failures {
            eprintln!("warning: {}: internal error during resolution, type-resolution rules are skipped: {}", analysis.files[f.idx()].path.display(), msg.lines().next().unwrap_or(""));
            by_path.remove(&analysis.files[f.idx()].path);
        }
        let incomplete = incomplete_sessions(&analysis.sessions.iter().map(|s| &s.session).collect::<Vec<_>>());
        Ok(TypedAnalysis { analysis, phase, by_path, header_diagnostics, incomplete, timings })
    }

    /// The resolution `ktrs check` already ran for the whole project (header diagnostics taken
    /// from the resolver's sink before they were reported).
    pub fn from_check(
        analysis: Analysis,
        phase: &'static ktrs_resolve::body::BodyPhase,
        header: &[Diagnostic],
        failures: &[(FileId, String)],
        timings: Vec<(&'static str, Duration)>,
    ) -> TypedAnalysis {
        let mut header_diagnostics: FxHashMap<FileId, Vec<Diagnostic>> = FxHashMap::default();
        for d in header {
            header_diagnostics.entry(d.file).or_default().push(d.clone());
        }
        let mut by_path: FxHashMap<PathBuf, FileId> = analysis.files.iter().map(|f| (f.path.clone(), f.id)).collect();
        for (f, _) in failures {
            by_path.remove(&analysis.files[f.idx()].path);
        }
        let incomplete = incomplete_sessions(&analysis.sessions.iter().map(|s| &s.session).collect::<Vec<_>>());
        TypedAnalysis { analysis, phase, by_path, header_diagnostics, incomplete, timings }
    }

    /// The resolved file of `path`, or why there is none.
    pub fn file(&self, path: &Path) -> Result<FileId, Unavailable> {
        let Some(&f) = self.by_path.get(path) else {
            let known = self.analysis.files.iter().any(|x| x.path == path);
            return Err(if known { Unavailable::InternalError } else { Unavailable::NotInCompilation });
        };
        if self.incomplete[self.analysis.files[f.idx()].session.0 as usize] {
            return Err(Unavailable::IncompleteSession);
        }
        Ok(f)
    }

    pub fn semantic(&self, file: FileId) -> ktrs_resolve::semantic::FileSemantic<'_> {
        let tree = &self.analysis.files[file.idx()].tree;
        let header = self.header_diagnostics.get(&file).cloned().unwrap_or_default();
        ktrs_resolve::semantic::FileSemantic::new(self.phase, file, tree, header)
            .with_source_trees(move |id| self.analysis.files.get(id as usize).map(|f| &f.tree))
    }

    pub fn tree(&self, file: FileId) -> &ktrs_syntax::SyntaxTree {
        &self.analysis.files[file.idx()].tree
    }
}
