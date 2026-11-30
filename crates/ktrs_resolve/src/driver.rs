//! Analysis pipeline driver: project model → sessions → parsed files → raw HIR → symbols.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use ktrs_project::{Project, Session};
use ktrs_sema::hir::{FileId, HirFile};
use ktrs_sema::symbols::SessionId;
use ktrs_syntax::SyntaxTree;

use crate::source_provider::SourceProvider;

pub struct SourceFile {
    pub id: FileId,
    pub session: SessionId,
    pub path: PathBuf,
    pub tree: SyntaxTree,
    pub hir: Arc<HirFile>,
}

pub struct SessionState {
    pub id: SessionId,
    pub session: Session,
    pub files: Vec<FileId>,
    pub sources: Arc<SourceProvider>,
}

#[derive(Debug, Default, Clone)]
pub struct Timings {
    pub parse_and_build: Duration,
    pub index: Duration,
}

pub struct Analysis {
    pub files: Vec<SourceFile>,
    pub sessions: Vec<SessionState>,
    pub timings: Timings,
}

#[derive(Debug)]
pub struct LoadError(pub String);

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for LoadError {}

impl Analysis {
    /// Read, parse and build HIR for all Kotlin sources of all sessions, then index symbols.
    pub fn load(project: Project) -> Result<Analysis, LoadError> {
        Self::load_parsed(project, &mut FxHashMap::default())
    }

    /// [`Analysis::load`] taking the syntax trees of `parsed` (by path) instead of reading and
    /// parsing those files again.
    pub fn load_parsed(project: Project, parsed: &mut FxHashMap<PathBuf, ktrs_syntax::SyntaxTree>) -> Result<Analysis, LoadError> {
        let t0 = Instant::now();
        let mut work: Vec<(FileId, SessionId, PathBuf, Option<ktrs_syntax::SyntaxTree>)> = Vec::new();
        for (si, s) in project.sessions.iter().enumerate() {
            for p in &s.kotlin_sources {
                work.push((FileId::new(work.len() as u32), SessionId(si as u32), p.clone(), parsed.remove(p)));
            }
        }
        let files: Vec<SourceFile> = work
            .into_par_iter()
            .map(|(id, session, path, tree)| {
                let tree = match tree {
                    Some(t) => t,
                    None => {
                        let text = std::fs::read_to_string(&path).map_err(|e| LoadError(format!("{}: {e}", path.display())))?;
                        if path.extension().is_some_and(|e| e == "kts") { ktrs_syntax::parse_script_owned(text) } else { ktrs_syntax::parse_file_owned(text) }
                    }
                };
                let hir = Arc::new(ktrs_hir_builder::build_file(&tree, id));
                Ok(SourceFile { id, session, path, tree, hir })
            })
            .collect::<Result<_, LoadError>>()?;
        let t1 = Instant::now();
        let mut per_session: Vec<Vec<FileId>> = vec![Vec::new(); project.sessions.len()];
        for f in &files {
            per_session[f.session.0 as usize].push(f.id);
        }
        let sessions: Vec<SessionState> = project
            .sessions
            .into_iter()
            .zip(per_session)
            .enumerate()
            .collect::<Vec<_>>()
            .into_par_iter()
            .map(|(i, (session, file_ids))| {
                let id = SessionId(i as u32);
                let hirs = file_ids.iter().map(|f| files[f.raw() as usize].hir.clone()).collect();
                SessionState { id, session, sources: Arc::new(SourceProvider::new(id, hirs)), files: file_ids }
            })
            .collect();
        let t2 = Instant::now();
        Ok(Analysis { files, sessions, timings: Timings { parse_and_build: t1 - t0, index: t2 - t1 } })
    }
}
