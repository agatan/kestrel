//! Header resolve phases (FirResolvePhase IMPORTS, SUPER_TYPES, SEALED_CLASS_INHERITORS,
//! TYPES) over all sessions, parallel per file.

pub mod imports;
pub mod sealed;
pub mod supertypes;
pub mod types;
pub mod annotations;

use std::time::{Duration, Instant};

use rayon::prelude::*;

use ktrs_sema::symbols::SessionId;

use crate::session::Resolver;

#[derive(Debug, Default, Clone)]
pub struct HeaderTimings {
    pub imports: Duration,
    pub supertypes: Duration,
    pub sealed: Duration,
    pub types: Duration,
    pub import_checks: Duration,
}

fn all_files(r: &Resolver) -> Vec<(SessionId, u32)> {
    r.sessions.iter().flat_map(|s| (0..s.sources.files.len() as u32).map(move |i| (s.id, i))).collect()
}

/// Runs the header phases for every file of every session. Phases are separated by barriers,
/// as upstream runs each phase over the whole module before the next one; within a phase,
/// declarations of other files are resolved on demand (SUPERTYPES).
pub fn run_header_phases(r: &Resolver) -> HeaderTimings {
    let files = all_files(r);
    let mut t = HeaderTimings::default();
    let t0 = Instant::now();
    files.par_iter().for_each(|(s, i)| {
        let _ = imports::file_imports(r, *s, *i);
    });
    // COMPILER_REQUIRED_ANNOTATIONS + COMPANION_GENERATION: compiler plugin declarations.
    crate::plugins::generation::run_generation_phase(r);
    let t1 = Instant::now();
    files.par_iter().for_each(|(s, i)| supertypes::resolve_file(r, *s, *i));
    let t2 = Instant::now();
    r.sessions.par_iter().for_each(|s| sealed::resolve_session(r, s.id));
    let t3 = Instant::now();
    files.par_iter().for_each(|(s, i)| types::resolve_file(r, *s, *i));
    files.par_iter().for_each(|(s, i)| annotations::resolve_file(r, *s, *i));
    let t4 = Instant::now();
    files.par_iter().for_each(|(s, i)| r.sink.report_all(imports::check_imports(r, *s, *i)));
    let t5 = Instant::now();
    t.imports = t1 - t0;
    t.supertypes = t2 - t1;
    t.sealed = t3 - t2;
    t.types = t4 - t3;
    t.import_checks = t5 - t4;
    t
}

/// Sequential variant (upstream order; used by conformance tests).
pub fn run_header_phases_sequential(r: &Resolver) {
    let files = all_files(r);
    for (s, i) in &files {
        let _ = imports::file_imports(r, *s, *i);
    }
    crate::plugins::generation::run_generation_phase_sequential(r);
    for (s, i) in &files {
        supertypes::resolve_file(r, *s, *i);
    }
    for s in &r.sessions {
        sealed::resolve_session(r, s.id);
    }
    for (s, i) in &files {
        types::resolve_file(r, *s, *i);
    }
    for (s, i) in &files {
        annotations::resolve_file(r, *s, *i);
    }
    for (s, i) in &files {
        r.sink.report_all(imports::check_imports(r, *s, *i));
    }
}
