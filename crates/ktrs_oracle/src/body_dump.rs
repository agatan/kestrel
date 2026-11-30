//! The `bodies` dump of the Go port's differential tests: body resolution (STATUS,
//! IMPLICIT_TYPES and BODY_RESOLVE) of each listed Kotlin file as a single-file module over the
//! classpath.
//!
//! Format, per file: `== <file>`, then `panic` when a phase panicked, else
//! - `decl <index> <return type>` for every non-local callable with a resolved return type
//!   (implicit types included), in declaration order;
//! - per resolved body arena (by body index): `# body <index>`, then for every expression
//!   reachable from the root (pre-order, `model::walk_with_declarations`) a line
//!   `e <kind> <source> <type> <callee>`, and `d <name> <type>` for every local declaration with
//!   a callable symbol met on the way;
//! - `diagnostics`, then the body diagnostics (`collect_diagnostics`):
//!   `<factory> <source> <positioning> <severity> [args] @<range>` (`@-`: not shown);
//! - `cfa`, then the diagnostics of the control-flow analyses (sorted lines of the same form)
//!   and the initialization facts `init <owner> [<definitely assigned>] <dead end>` of the
//!   file (`file`) and of its non-local classes (`class <decl index>`).
//!
//! `<source>` is `<node>:<kind>` (`-` for none; kind `r` real, `i` implicit, else the desugaring
//! as its Debug form); `<type>` the rendered type or `-`; `<callee>` the callee reference
//! (`-` for none).

use ktrs_resolve::body::model::walk_with_declarations;
use ktrs_resolve::body::{BodyPhase, LocalSymbol, ResolvedBody};
use ktrs_resolve::harness::{build, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_resolve::source_provider::DeclSymbol;
use ktrs_sema::hir::{ExprKind, Reference, ResolvedSymbol, Source, SrcKind};
use ktrs_sema::name::CallableId;
use ktrs_sema::render::render_type;
use ktrs_sema::symbols::CallableSymbol;
use ktrs_sema::types::TypeId;

fn callable_id(id: CallableId) -> String {
    let package = id.package.as_string().replace('.', "/");
    match id.class {
        Some(class) => format!("{package}/{}.{}", class.relative().as_string(), id.name),
        None => format!("{package}/{}", id.name),
    }
}

fn ty(t: Option<TypeId>) -> String {
    t.map(render_type).unwrap_or_else(|| "-".into()).replace('\n', "\\n")
}

fn source(s: Source) -> String {
    if s.node.is_none() {
        return "-".into();
    }
    let kind = match s.kind {
        SrcKind::Real => "r".to_string(),
        SrcKind::Implicit => "i".to_string(),
        SrcKind::Desugared(d) => format!("{d:?}"),
    };
    format!("{}:{}", s.node.0, kind.replace(' ', ""))
}

fn symbol(s: &ResolvedSymbol) -> String {
    match s {
        ResolvedSymbol::Callable(c) => format!("{:?}:{}", c.kind(), callable_id(c.data().id)),
        ResolvedSymbol::Class(c) => format!("class:{}", c.class_id()),
        ResolvedSymbol::TypeParameter(p) => format!("tp:{}", p.name()),
    }
}

fn callee(b: &ResolvedBody, r: &Reference) -> String {
    match r {
        Reference::ResolvedNamed { symbol: s, .. } => symbol(s),
        Reference::ResolvedError(e) => format!("err:{}:{}", symbol(&e.symbol), cone(b, e.diagnostic)),
        Reference::ConeError { name, diagnostic, .. } => format!("cone:{name}:{}", cone(b, *diagnostic)),
        Reference::WithCandidate { name, error, .. } => match error {
            Some(d) => format!("cand:{name}:{}", cone(b, *d)),
            None => format!("cand:{name}"),
        },
        Reference::BoundThis(t) => match t.bound {
            Some(ktrs_sema::hir::ThisOwner::Class(c)) => format!("this:class:{}", c.class_id()),
            Some(ktrs_sema::hir::ThisOwner::ExtensionReceiver(c)) => format!("this:ext:{}", callable_id(c.data().id)),
            Some(ktrs_sema::hir::ThisOwner::ContextReceiver(c, i)) => format!("this:ctx:{}:{i}", callable_id(c.data().id)),
            None => "this:-".into(),
        },
        Reference::Named { name, .. } => format!("named:{name}"),
        other => {
            let d = format!("{other:?}");
            d.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("?").to_string()
        }
    }
}

fn cone(b: &ResolvedBody, id: ktrs_sema::hir::ConeDiagnosticId) -> String {
    match b.cone(id) {
        ktrs_resolve::body::ConeDiagnostic::Call(c) => c.factory.to_string(),
        other => {
            let d = format!("{other:?}");
            d.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("?").to_string()
        }
    }
}

fn kind_name(k: &ExprKind) -> String {
    let d = format!("{k:?}");
    d.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("?").to_string()
}

fn expr_callee(b: &ResolvedBody, e: ktrs_sema::hir::ExprId) -> String {
    let reference = match &b.arena.expr(e).kind {
        ExprKind::QualifiedAccess { callee, .. }
        | ExprKind::Call { callee, .. }
        | ExprKind::CallableReference { callee, .. }
        | ExprKind::ComponentCall { callee, .. }
        | ExprKind::DelegatedConstructorCall { callee, .. } => Some(callee),
        ExprKind::AnnotationCall { resolved: Some(r), .. } => Some(&r.callee),
        _ => b.synthetic_callees.get(&e),
    };
    reference.map(|c| callee(b, c)).unwrap_or_else(|| "-".into())
}

fn dump_body(out: &mut String, b: &ResolvedBody) {
    out.push_str(&format!("# body {}\n", b.body.idx()));
    let mut lines: Vec<String> = Vec::new();
    let decl_line = |d: ktrs_sema::hir::DeclId| -> Option<String> {
        match b.decl_symbols.get(d.idx()).copied().flatten() {
            Some(LocalSymbol::Callable(c)) => Some(format!("d {} {}\n", b.arena.decl(d).name, ty(c.data().return_type.get().copied()))),
            _ => None,
        }
    };
    let mut exprs = Vec::new();
    let mut decls = Vec::new();
    walk_with_declarations(&b.arena, b.root, &mut |e| exprs.push(e), &mut |d| decls.push(d));
    for e in exprs {
        let x = b.arena.expr(e);
        lines.push(format!("e {} {} {} {}\n", kind_name(&x.kind), source(x.source), ty(x.ty), expr_callee(b, e)));
    }
    for d in decls {
        if let Some(l) = decl_line(d) {
            lines.push(l);
        }
    }
    out.extend(lines);
}

fn return_type(c: CallableSymbol) -> String {
    ty(c.data().return_type.get().copied())
}

/// `<factory> <source> <positioning> <severity> [args] @<range>` (`@-`: not shown, the element
/// ends in a syntax error or has no source).
fn diagnostic_line(d: &ktrs_resolve::diagnostics::Diagnostic, tree: &ktrs_syntax::SyntaxTree) -> String {
    let args: Vec<String> = d.args.iter().map(|a| a.replace('\\', "\\\\").replace('\n', "\\n")).collect();
    let positioning = format!("{:?}", d.positioning).replace(' ', "");
    let range = match d.range(tree) {
        Some((a, b)) => format!("{a}-{b}"),
        None => "-".into(),
    };
    format!("{} {} {positioning} {:?} [{}] @{range}\n", d.factory, source(d.source), d.severity, args.join("|"))
}

/// The `cfa` section: the diagnostics of the control-flow analyses (sorted, without duplicates),
/// then the initialization facts of the file's top-level properties and of its non-local
/// classes: `init <owner> [<definitely assigned>] <dead end>`.
fn dump_cfa(out: &mut String, phase: &BodyPhase, file: ktrs_sema::hir::FileId, hir: &ktrs_sema::hir::HirFile, tree: &ktrs_syntax::SyntaxTree) {
    use ktrs_resolve::body::cfa::DeadEnd;
    out.push_str("cfa\n");
    let mut lines: Vec<String> = phase.cfa_diagnostics(file).iter().map(|d| diagnostic_line(d, tree)).collect();
    lines.sort();
    lines.dedup();
    out.extend(lines);
    let mut owners: Vec<(String, ktrs_resolve::body::cfa::InitializationOwner)> = vec![("file".into(), None)];
    for (i, d) in hir.decls.iter().enumerate() {
        if matches!(d.kind, ktrs_sema::hir::DeclKind::Class(_) | ktrs_sema::hir::DeclKind::AnonymousObject(_)) {
            let decl = ktrs_sema::hir::DeclId::new(i as u32);
            owners.push((format!("class {}", decl.idx()), Some(ktrs_resolve::dfa::host::DeclKey { body: None, decl })));
        }
    }
    for (name, owner) in owners {
        let Some(facts) = phase.property_initialization(file, owner) else { continue };
        let assigned: Vec<String> = facts.definitely_assigned.iter().map(|d| d.idx().to_string()).collect();
        let dead_end = match facts.dead_end {
            None => "-".to_string(),
            Some(DeadEnd::Enter) => "enter".to_string(),
            Some(DeadEnd::After(d)) => format!("after {}", d.idx()),
        };
        out.push_str(&format!("init {name} [{}] {dead_end}\n", assigned.join(",")));
    }
}

/// See the module documentation.
pub fn bodies(classpath: &[String], files: &[String]) -> Result<String, String> {
    let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
    let mut out = String::new();
    for f in files {
        let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
        out.push_str(&format!("== {f}\n"));
        let module = MemoryModule { name: "m".into(), files: vec![(f.clone(), text)], dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() };
        let p: &'static ktrs_resolve::harness::MemoryProject = Box::leak(Box::new(build(&[module], &cp)));
        let r = &p.resolver;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ktrs_resolve::phases::run_header_phases_sequential(r);
            let phase: &'static BodyPhase = ktrs_resolve::body::pipeline::create_phase(r);
            let timings = ktrs_resolve::body::pipeline::with_big_stacks(|| ktrs_resolve::body::pipeline::run(phase, false));
            if !timings.failures.is_empty() {
                panic!("{:?}", timings.failures);
            }
            phase
        }));
        let Ok(phase) = result else {
            out.push_str("panic\n");
            continue;
        };
        let session = &r.sessions[0];
        let file = session.sources.files[0].id;
        for (i, d) in session.sources.file_symbols[0].decl_symbols.iter().enumerate() {
            if let Some(DeclSymbol::Callable(c)) = d {
                if c.data().return_type.get().is_some() {
                    out.push_str(&format!("decl {i} {}\n", return_type(*c)));
                }
            }
        }
        let mut bodies: Vec<&ResolvedBody> = phase.file_results(file).map(|b| &**b).collect();
        bodies.sort_by_key(|b| b.body.idx());
        for b in bodies {
            dump_body(&mut out, b);
        }
        out.push_str("diagnostics\n");
        let tree = &p.trees[file.idx()];
        for d in ktrs_resolve::body::pipeline::collect_diagnostics(phase, &[file]) {
            out.push_str(&diagnostic_line(&d, tree));
        }
        dump_cfa(&mut out, phase, file, &session.sources.files[0], tree);
    }
    Ok(out)
}

/// `bench bodies <iters> <classpath-list> <files-list> <parallel>`: the files as one module; per
/// iteration a fresh project, the header phases (not timed), then STATUS, IMPLICIT_TYPES and
/// BODY_RESOLVE (timed). Prints `<files> <exprs> <iters> <ns per iteration> <failures>`.
pub fn bench(classpath: &[String], files: &[String], iters: u64, parallel: bool) -> Result<String, String> {
    let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
    let texts: Vec<(String, String)> = files.iter().map(|f| std::fs::read_to_string(f).map(|t| (f.clone(), t)).map_err(|e| format!("{f}: {e}"))).collect::<Result<_, _>>()?;
    let mut total = std::time::Duration::ZERO;
    let mut exprs = 0usize;
    let mut failures = 0usize;
    for _ in 0..iters {
        let module = MemoryModule { name: "m".into(), files: texts.clone(), dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() };
        let p: &'static ktrs_resolve::harness::MemoryProject = Box::leak(Box::new(build(&[module], &cp)));
        let r = &p.resolver;
        ktrs_resolve::phases::run_header_phases_sequential(r);
        exprs = r.sessions[0].sources.files.iter().map(|f| f.bodies.iter().map(|b| b.exprs.len()).sum::<usize>()).sum();
        let t = std::time::Instant::now();
        let phase = ktrs_resolve::body::pipeline::create_phase(r);
        let timings = ktrs_resolve::body::pipeline::with_big_stacks(|| ktrs_resolve::body::pipeline::run(phase, parallel));
        total += t.elapsed();
        failures = timings.failures.len();
    }
    Ok(format!("{} {exprs} {iters} {} {failures}\n", files.len(), total.as_nanos() as u64 / iters.max(1)))
}

/// `bench checks <iters> <classpath-list> <files-list>`: the files as one module; per iteration a
/// fresh project resolved through BODY_RESOLVE (parallel, not timed), then the checker stage of
/// `ktrs check` (`run_checkers`: the JVM checkers, `@Suppress` and severities over all files, in
/// parallel) and, on another fresh project, only finishing the files (`finish_files`). Prints
/// `<files> <iters> <check ns per iteration> <finish ns per iteration> <diagnostics>`.
pub fn bench_checks(classpath: &[String], files: &[String], iters: u64) -> Result<String, String> {
    use ktrs_resolve::checkers::factory::DiagnosticSettings;
    let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
    let texts: Vec<(String, String)> = files.iter().map(|f| std::fs::read_to_string(f).map(|t| (f.clone(), t)).map_err(|e| format!("{f}: {e}"))).collect::<Result<_, _>>()?;
    let settings = DiagnosticSettings::default();
    let mut totals = [std::time::Duration::ZERO; 2];
    let mut count = 0usize;
    for _ in 0..iters {
        for (mode, total) in totals.iter_mut().enumerate() {
            let module = MemoryModule { name: "m".into(), files: texts.clone(), dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() };
            let p: &'static ktrs_resolve::harness::MemoryProject = Box::leak(Box::new(build(&[module], &cp)));
            let r = &p.resolver;
            ktrs_resolve::phases::run_header_phases_sequential(r);
            let phase = ktrs_resolve::body::pipeline::create_phase(r);
            let timings = ktrs_resolve::body::pipeline::with_big_stacks(|| ktrs_resolve::body::pipeline::run(phase, true));
            if !timings.failures.is_empty() {
                return Err(format!("{:?}", timings.failures));
            }
            let ids: Vec<ktrs_sema::hir::FileId> = r.sessions[0].sources.files.iter().map(|f| f.id).collect();
            let mut diagnostics = r.sink.take_sorted();
            diagnostics.extend(ktrs_resolve::body::pipeline::collect_diagnostics(phase, &ids));
            let tree = |f: ktrs_sema::hir::FileId| &p.trees[f.idx()];
            let settings_of = |_| &settings;
            let t = std::time::Instant::now();
            let out = if mode == 0 {
                ktrs_resolve::body::pipeline::run_checkers(phase, &tree, &ids, &settings_of, diagnostics)
            } else {
                ktrs_resolve::body::pipeline::with_big_stacks(|| ktrs_resolve::checkers::finish_files(phase, &tree, &ids, &settings_of, diagnostics))
            };
            *total += t.elapsed();
            if mode == 0 {
                count = out.len();
            }
        }
    }
    let per = |d: std::time::Duration| d.as_nanos() as u64 / iters.max(1);
    Ok(format!("{} {iters} {} {} {count}\n", files.len(), per(totals[0]), per(totals[1])))
}

/// `bench pipeline <iters> <classpath-list> <files-list> <seq|par>`: the files as one module; per
/// iteration a fresh project (built untimed), then the analysis of `ktrs check` timed as a whole:
/// the header phases, STATUS / IMPLICIT_TYPES / BODY_RESOLVE, the diagnostics of the phases and the
/// checker stage (`run_checkers`: the JVM checkers, `@Suppress`, severities). `seq` runs the
/// sequential header phases and bodies (run it with `RAYON_NUM_THREADS=1` for a single thread).
/// Prints `<files> <iters> <ns per iteration> <diagnostics>`.
pub fn bench_pipeline(classpath: &[String], files: &[String], iters: u64, parallel: bool) -> Result<String, String> {
    use ktrs_resolve::checkers::factory::DiagnosticSettings;
    let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
    let texts: Vec<(String, String)> = files.iter().map(|f| std::fs::read_to_string(f).map(|t| (f.clone(), t)).map_err(|e| format!("{f}: {e}"))).collect::<Result<_, _>>()?;
    let settings = DiagnosticSettings::default();
    let mut total = std::time::Duration::ZERO;
    let mut count = 0usize;
    for _ in 0..iters {
        let module = MemoryModule { name: "m".into(), files: texts.clone(), dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() };
        let p: &'static ktrs_resolve::harness::MemoryProject = Box::leak(Box::new(build(&[module], &cp)));
        let r = &p.resolver;
        let tree = |f: ktrs_sema::hir::FileId| &p.trees[f.idx()];
        let settings_of = |_| &settings;
        let t = std::time::Instant::now();
        if parallel {
            ktrs_resolve::phases::run_header_phases(r);
        } else {
            ktrs_resolve::phases::run_header_phases_sequential(r);
        }
        let phase = ktrs_resolve::body::pipeline::create_phase(r);
        let timings = ktrs_resolve::body::pipeline::with_big_stacks(|| ktrs_resolve::body::pipeline::run(phase, parallel));
        if !timings.failures.is_empty() {
            return Err(format!("{:?}", timings.failures));
        }
        let ids: Vec<ktrs_sema::hir::FileId> = r.sessions[0].sources.files.iter().map(|f| f.id).collect();
        let mut diagnostics = r.sink.take_sorted();
        diagnostics.extend(ktrs_resolve::body::pipeline::collect_diagnostics(phase, &ids));
        let out = ktrs_resolve::body::pipeline::run_checkers(phase, &tree, &ids, &settings_of, diagnostics);
        total += t.elapsed();
        count = out.len();
    }
    Ok(format!("{} {iters} {} {count}\n", files.len(), total.as_nanos() as u64 / iters.max(1)))
}

type DiagnosticKey = (Option<u32>, &'static str, Vec<String>, String);

fn diagnostic_key(d: &ktrs_resolve::diagnostics::Diagnostic) -> DiagnosticKey {
    let node = if d.source.node.is_none() { None } else { Some(d.source.node.0) };
    (node, d.factory, d.args.clone(), format!("{:?}", d.positioning))
}

/// `checks <classpath-list> <files-list>`: the final diagnostics of each file as a single-file
/// module after the whole pipeline of `ktrs check` (header phases, STATUS, IMPLICIT_TYPES,
/// BODY_RESOLVE, the JVM checkers, `-Xwarning-level` defaults and `@Suppress`). Per file:
/// `== <file>`, then `panic`, or sorted lines `<origin> <factory> <start> <end> <severity>
/// [args]` where origin is `c` for a diagnostic reported by a checker and `p` for the other
/// phases (header, body, control-flow analyses, syntax errors, `ERROR_SUPPRESSION`), so that a
/// port can compare the checkers it has.
pub fn checks(classpath: &[String], files: &[String]) -> Result<String, String> {
    use ktrs_resolve::checkers::context::PhaseBodies;
    use ktrs_resolve::checkers::factory::DiagnosticSettings;
    use ktrs_resolve::checkers::registry::Checkers;
    use ktrs_resolve::checkers::{check_file, finish_file, FileInput};
    let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
    let settings = DiagnosticSettings::default();
    let mut out = String::new();
    for f in files {
        let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
        out.push_str(&format!("== {f}\n"));
        let module = MemoryModule { name: "m".into(), files: vec![(f.clone(), text)], dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() };
        let p: &'static ktrs_resolve::harness::MemoryProject = Box::leak(Box::new(build(&[module], &cp)));
        let r = &p.resolver;
        let settings = &settings;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ktrs_resolve::phases::run_header_phases_sequential(r);
            let phase: &'static BodyPhase = ktrs_resolve::body::pipeline::create_phase(r);
            let timings = ktrs_resolve::body::pipeline::with_big_stacks(|| ktrs_resolve::body::pipeline::run(phase, false));
            if !timings.failures.is_empty() {
                panic!("{:?}", timings.failures);
            }
            let file = r.sessions[0].sources.files[0].id;
            let tree = &p.trees[file.idx()];
            let mut diagnostics = r.sink.take_sorted();
            diagnostics.extend(ktrs_resolve::body::pipeline::collect_diagnostics(phase, &[file]));
            let bodies = PhaseBodies { phase, file };
            let input = FileInput { r, session: ktrs_sema::symbols::SessionId(0), file_idx: 0, tree, bodies: &bodies, settings };
            let checked = ktrs_resolve::body::pipeline::with_big_stacks(|| check_file(&input, Checkers::jvm()));
            // The checkers' own diagnostics: the output of `check_file` without the control-flow
            // analyses and the syntax errors it adds.
            let mut others: rustc_hash::FxHashMap<DiagnosticKey, usize> = rustc_hash::FxHashMap::default();
            for d in phase.cfa_diagnostics(file).iter().chain(ktrs_resolve::diagnostics::syntax_errors(file, tree).iter()) {
                *others.entry(diagnostic_key(d)).or_default() += 1;
            }
            let mut from_checkers: rustc_hash::FxHashMap<DiagnosticKey, usize> = rustc_hash::FxHashMap::default();
            for d in &checked {
                let k = diagnostic_key(d);
                match others.get_mut(&k) {
                    Some(n) if *n > 0 => *n -= 1,
                    _ => *from_checkers.entry(k).or_default() += 1,
                }
            }
            diagnostics.extend(checked);
            let finished = finish_file(&input, diagnostics);
            let mut lines: Vec<String> = finished
                .iter()
                .map(|d| {
                    let origin = match from_checkers.get_mut(&diagnostic_key(d)) {
                        Some(n) if *n > 0 => {
                            *n -= 1;
                            "c"
                        }
                        _ => "p",
                    };
                    let range = match d.range(tree) {
                        Some((s, e)) => format!("{s} {e}"),
                        None => "- -".into(),
                    };
                    let args: Vec<String> = d.args.iter().map(|a| a.replace('\\', "\\\\").replace('\n', "\\n")).collect();
                    format!("{origin} {} {range} {:?} [{}]\n", d.factory, d.severity, args.join("|"))
                })
                .collect();
            lines.sort();
            lines
        }));
        match result {
            Ok(lines) => out.extend(lines),
            Err(_) => out.push_str("panic\n"),
        }
    }
    Ok(out)
}
