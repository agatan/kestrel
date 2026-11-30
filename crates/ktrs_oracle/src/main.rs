//! `ktrs-oracle`: the Rust implementation as the correctness oracle and speed baseline of the Go
//! rewrite (`go/`, docs/GO_REWRITE.md). Output formats are shared with `go/internal/oracle`.
//!
//! ```text
//! ktrs-oracle tokens <file>              one line per token: KIND start end
//! ktrs-oracle tree <file>                the PSI-style tree dump (`SyntaxTree::debug_dump`)
//! ktrs-oracle ast <file>                 every no-argument AST accessor of every node (ast_dump.rs)
//! ktrs-oracle nav <file>                 the navigation helpers for every node (nav_dump.rs)
//! ktrs-oracle digest tokens|tree|ast|nav <list>  one line per file of <list> (a file of paths):
//!                                        path \t count \t fnv64 of the dump (hex)
//! ktrs-oracle bench lex|parse <list> <iterations>
//!                                        single-threaded in-process timing over the files:
//!                                        files bytes tokens iterations ns_per_iter bytes_alloc_per_iter allocs_per_iter
//! ktrs-oracle jvm <root>                 jvm_dump.rs for every file of a classpath root
//! ktrs-oracle jvm-file <root> <path>     the same for one file of the root
//! ktrs-oracle digest-jvm <root>          path \t lines \t fnv64 per file of the root
//! ktrs-oracle bench jvm <iterations> <root>...
//!                                        decode everything (scan_root) of the roots, single
//!                                        thread per root, roots in sequence
//! ktrs-oracle bench ast <list> <iterations>
//!                                        the accessor walk of `ast_walk` over pre-parsed trees
//! ktrs-oracle bench parse-par <list> <iterations>
//!                                        the same with one worker thread per core (files taken
//!                                        from a shared counter); the last column is the threads
//! ```
//!
//! Files are read as UTF-8 and lexed/parsed as is (no trimming, no CRLF normalization), `.kts`
//! as scripts. The token dump uses the Rust variant names of `SyntaxKind` (unique, unlike the PSI
//! debug names).

mod ast_dump;
mod body_dump;
mod dv;
mod java_dump;
mod scope_dump;
mod jvm_dump;
mod library_dump;
mod sema_script;
mod nav_dump;
mod semantic_dump;

use std::alloc::{GlobalAlloc, Layout};
use std::io::Write;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(l.size() as u64, Relaxed);
        mimalloc::MiMalloc.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        mimalloc::MiMalloc.dealloc(p, l)
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(l.size() as u64, Relaxed);
        mimalloc::MiMalloc.alloc_zeroed(l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(n as u64, Relaxed);
        mimalloc::MiMalloc.realloc(p, l, n)
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

fn token_dump(text: &str) -> (usize, String) {
    let t = ktrs_syntax::lexer::tokenize(text);
    let mut out = String::with_capacity(t.len() * 24);
    for i in 0..t.len() {
        let (a, b) = t.range(i);
        out.push_str(&format!("{:?} {a} {b}\n", t.kinds[i]));
    }
    (t.len(), out)
}

fn parse(path: &str, text: &str) -> ktrs_syntax::SyntaxTree {
    if path.ends_with(".kts") {
        ktrs_syntax::parse_script(text)
    } else {
        ktrs_syntax::parse_file(text)
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn tree_dump(path: &str, text: &str) -> (usize, String) {
    let dump = parse(path, text).debug_dump(file_name(path));
    (dump.lines().count(), dump)
}

/// FNV-1a 64; `go/internal/oracle` computes the same digest.
fn fnv64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in s.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn ast_dump(path: &str, text: &str) -> (usize, String) {
    let tree = parse(path, text);
    let mut o = dv::Out(String::with_capacity(text.len() * 16));
    ast_dump::dump(&tree, &mut o);
    (o.0.lines().count(), o.0)
}

fn hir_dump(path: &str, text: &str) -> (usize, String) {
    let tree = parse(path, text);
    let file = ktrs_hir_builder::build_file(&tree, ktrs_sema::hir::FileId::new(0));
    let dump = ktrs_hir_builder::hir_dump_with_sources(&file, &tree);
    (dump.lines().count(), dump)
}

fn nav_dump(path: &str, text: &str) -> (usize, String) {
    let tree = parse(path, text);
    let mut o = dv::Out(String::with_capacity(text.len() * 32));
    nav_dump::dump(&tree, &mut o);
    (o.0.lines().count(), o.0)
}

/// The accessor mix of `bench ast` (go/internal/oracle/astbench.go does the same): per node,
/// what a lint rule typically asks. Returns a checksum so both sides can be compared.
fn ast_walk(t: &ktrs_syntax::SyntaxTree) -> usize {
    use ktrs_syntax::ast::*;
    let mut sink = 0usize;
    for i in 0..t.len() as u32 {
        let n = ktrs_syntax::NodeId(i);
        if let Some(f) = KtNamedFunction::cast(t, n) {
            sink += f.name(t).map_or(0, str::len);
            sink += f.value_parameters(t).len();
            sink += f.body_expression(t).map_or(0, |b| b.0 .0 as usize & 7);
            sink += f.visibility_modifier_type(t).map_or(0, |k| k as usize);
        } else if let Some(c) = KtCallExpression::cast(t, n) {
            sink += c.callee_expression(t).map_or(0, |e| e.0 .0 as usize & 7);
            sink += c.value_arguments(t).len();
        } else if let Some(c) = KtClassOrObject::cast(t, n) {
            sink += c.name(t).map_or(0, str::len);
            sink += c.declarations(t).len();
            sink += c.super_type_list_entries(t).len();
        } else if let Some(p) = KtProperty::cast(t, n) {
            sink += p.name(t).map_or(0, str::len);
            sink += p.type_reference(t).is_some() as usize + p.initializer(t).is_some() as usize;
            sink += p.is_local(t) as usize;
        } else if let Some(b) = KtBinaryExpression::cast(t, n) {
            sink += b.left(t).is_some() as usize + b.right(t).is_some() as usize;
            sink += b.operation_token(t).map_or(0, |k| k as usize);
        } else if let Some(r) = KtSimpleNameExpression::cast(t, n) {
            sink += r.referenced_name(t).len();
        }
        if t.kind(n).is_token() && !t.kind(n).is_trivia() {
            sink += t.next_code_leaf(n).map_or(0, |l| l.0 as usize & 3);
            sink += t.next_code_sibling(n).is_some() as usize;
        }
    }
    sink
}

fn open_root(path: &str) -> Result<ktrs_jvm::Root, String> {
    ktrs_jvm::Root::open(std::path::Path::new(path), ktrs_jvm::ClasspathOptions::default()).map_err(|e| format!("{path}: {e}"))
}

fn list(path: &str) -> Result<Vec<String>, String> {
    Ok(read(path)?.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect())
}

fn run(args: &[String]) -> Result<(), String> {
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let w = |out: &mut std::io::BufWriter<_>, s: &str| out.write_all(s.as_bytes()).map_err(|e| e.to_string());
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["tokens", f] => w(&mut out, &token_dump(&read(f)?).1)?,
        ["sema", f] => w(&mut out, &sema_script::run(&read(f)?)?)?,
        ["bench", "calls", iters, f, classpath @ ..] => {
            let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
            let iters: usize = iters.parse().map_err(|_| "iterations")?;
            let (d, n) = ktrs_resolve::calls::script::bench_script(&read(f)?, &cp, iters)?;
            w(&mut out, &format!("{} expressions {:.3} ms/iter\n", n, d.as_secs_f64() * 1e3))?
        }
        ["calls", f, classpath @ ..] => {
            let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
            w(&mut out, &ktrs_resolve::calls::script::run_script(&read(f)?, &cp)?)?
        }
        ["tree", f] => w(&mut out, &tree_dump(f, &read(f)?).1)?,
        ["ast", f] => w(&mut out, &ast_dump(f, &read(f)?).1)?,
        ["nav", f] => w(&mut out, &nav_dump(f, &read(f)?).1)?,
        ["hir", f] => w(&mut out, &hir_dump(f, &read(f)?).1)?,
        ["digest", what @ ("tokens" | "tree" | "ast" | "nav" | "hir"), l] => {
            for f in list(l)? {
                let text = read(&f)?;
                let (n, dump) = match *what {
                    "tokens" => token_dump(&text),
                    "tree" => tree_dump(&f, &text),
                    "ast" => ast_dump(&f, &text),
                    "hir" => hir_dump(&f, &text),
                    _ => nav_dump(&f, &text),
                };
                w(&mut out, &format!("{f}\t{n}\t{:016x}\n", fnv64(&dump)))?;
            }
        }
        ["bench", what @ ("lex" | "parse"), l, iters] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            let files: Vec<(String, String)> = list(l)?.into_iter().map(|f| read(&f).map(|t| (f, t))).collect::<Result<_, _>>()?;
            let bytes: usize = files.iter().map(|(_, t)| t.len()).sum();
            let tokens: usize = files.iter().map(|(_, t)| ktrs_syntax::lexer::tokenize(t).len()).sum();
            let one = |files: &[(String, String)]| {
                let mut sink = 0usize;
                for (f, t) in files {
                    sink += if *what == "lex" { ktrs_syntax::lexer::tokenize(t).len() } else { parse(f, t).node_text(ktrs_syntax::NodeId::ROOT).len() };
                }
                std::hint::black_box(sink);
            };
            one(&files); // warm-up
            let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            let t = Instant::now();
            for _ in 0..iters {
                one(&files);
            }
            let ns = t.elapsed().as_nanos() as u64 / iters;
            let (a1, b1) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            w(&mut out, &format!("{} {bytes} {tokens} {iters} {ns} {} {}\n", files.len(), (b1 - b0) / iters, (a1 - a0) / iters))?;
        }
        ["java", cp, ids, rest @ ..] => {
            let sources = match rest {
                [] => Vec::new(),
                [s] => list(s)?,
                _ => return Err("usage: java <classpath-list> <ids-list> [<sources-list>]".into()),
            };
            let session = java_dump::session(&list(cp)?, &sources);
            w(&mut out, &java_dump::dump(&session, &list(ids)?))?;
        }
        ["bench", "java", iters, cp, ids, rest @ ..] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            let sources = match rest {
                [] => Vec::new(),
                [s] => list(s)?,
                _ => return Err("usage: bench java <iters> <classpath-list> <ids-list> [<sources-list>]".into()),
            };
            let (roots, ids) = (list(cp)?, list(ids)?);
            let cold = Instant::now();
            let found = java_dump::build_all(&roots, &sources, &ids); // warm-up: fills the process-wide caches
            let cold = cold.elapsed().as_nanos() as u64;
            let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            let t = Instant::now();
            for _ in 0..iters {
                std::hint::black_box(java_dump::build_all(&roots, &sources, &ids));
            }
            let ns = t.elapsed().as_nanos() as u64 / iters;
            let (a1, b1) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            w(&mut out, &format!("{} {found} {iters} {ns} {} {} {cold}\n", ids.len(), (b1 - b0) / iters, (a1 - a0) / iters))?;
        }
        ["library", cp, queries] => {
            let p = library_dump::providers(&list(cp)?);
            w(&mut out, &library_dump::dump(&p, &list(queries)?))?;
        }
        ["java-symbols", cp, queries, rest @ ..] => {
            let p = match rest {
                [] => library_dump::java_providers(&list(cp)?),
                [sources] => library_dump::java_source_providers(&list(cp)?, &list(sources)?),
                _ => return Err("usage: java-symbols <classpath-list> <queries-list> [<sources-list>]".into()),
            };
            w(&mut out, &library_dump::java_dump(&p, &list(queries)?))?;
        }
        ["header-diagnostics", cp, files] => {
            w(&mut out, &scope_dump::header_diagnostics(&list(cp)?, &list(files)?)?)?;
        }
        ["header-checkers", cp, files] => {
            w(&mut out, &scope_dump::header_checkers(&list(cp)?, &list(files)?)?)?;
        }
        ["bench", "checks", iters, cp, files] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            w(&mut out, &body_dump::bench_checks(&list(cp)?, &list(files)?, iters)?)?;
        }
        ["bench", "pipeline", iters, cp, files, mode] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            w(&mut out, &body_dump::bench_pipeline(&list(cp)?, &list(files)?, iters, *mode == "par")?)?;
        }
        ["bench", "bodies", iters, cp, files, mode] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            w(&mut out, &body_dump::bench(&list(cp)?, &list(files)?, iters, *mode == "par")?)?;
        }
        ["semantic", cp, files] => {
            w(&mut out, &semantic_dump::semantic(&list(cp)?, &list(files)?)?)?;
        }
        ["typed-lint", config, cp, files] => {
            w(&mut out, &semantic_dump::typed_lint(config, &list(cp)?, &list(files)?, None)?)?;
        }
        ["typed-lint", config, cp, files, rules] => {
            w(&mut out, &semantic_dump::typed_lint(config, &list(cp)?, &list(files)?, Some(rules))?)?;
        }
        ["checks", cp, files] => {
            w(&mut out, &body_dump::checks(&list(cp)?, &list(files)?)?)?;
        }
        ["bodies", cp, files] => {
            w(&mut out, &body_dump::bodies(&list(cp)?, &list(files)?)?)?;
        }
        ["statuses", cp, files] => {
            w(&mut out, &scope_dump::statuses(&list(cp)?, &list(files)?)?)?;
        }
        ["member-scopes", cp, queries] => {
            let p = scope_dump::scopes(&list(cp)?);
            w(&mut out, &scope_dump::dump(&p, &list(queries)?))?;
        }
        ["bench", "member-scopes", iters, cp, queries] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            let (roots, queries) = (list(cp)?, list(queries)?);
            let cold = Instant::now();
            let found = scope_dump::load_all(&roots, &queries);
            let cold = cold.elapsed().as_nanos() as u64;
            let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            let t = Instant::now();
            for _ in 0..iters {
                std::hint::black_box(scope_dump::load_all(&roots, &queries));
            }
            let ns = t.elapsed().as_nanos() as u64 / iters;
            let (a1, b1) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            w(&mut out, &format!("{} {found} {iters} {ns} {} {} {cold}\n", queries.len(), (b1 - b0) / iters, (a1 - a0) / iters))?;
        }
        ["bench", "java-symbols", iters, cp, queries] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            let (roots, queries) = (list(cp)?, list(queries)?);
            let cold = Instant::now();
            let found = library_dump::java_load_all(&roots, &queries);
            let cold = cold.elapsed().as_nanos() as u64;
            let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            let t = Instant::now();
            for _ in 0..iters {
                std::hint::black_box(library_dump::java_load_all(&roots, &queries));
            }
            let ns = t.elapsed().as_nanos() as u64 / iters;
            let (a1, b1) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            w(&mut out, &format!("{} {found} {iters} {ns} {} {} {cold}\n", queries.len(), (b1 - b0) / iters, (a1 - a0) / iters))?;
        }
        ["bench", what @ ("library" | "library-par"), iters, cp, queries] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            let (roots, queries) = (list(cp)?, list(queries)?);
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
            let load = |roots: &[String], queries: &[String]| match *what {
                "library" => library_dump::load_all(roots, queries),
                _ => library_dump::load_all_par(roots, queries, threads),
            };
            let cold = Instant::now();
            let found = load(&roots, &queries); // warm-up: opens the roots, sizes the allocator
            let cold = cold.elapsed().as_nanos() as u64;
            let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            let t = Instant::now();
            for _ in 0..iters {
                std::hint::black_box(load(&roots, &queries));
            }
            let ns = t.elapsed().as_nanos() as u64 / iters;
            let (a1, b1) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            w(&mut out, &format!("{} {found} {iters} {ns} {} {} {cold}\n", queries.len(), (b1 - b0) / iters, (a1 - a0) / iters))?;
        }
        ["jvm", root] => {
            let r = open_root(root)?;
            let paths: Vec<&str> = r.files().collect();
            for p in paths {
                let mut o = jvm_dump::Out(String::new());
                jvm_dump::dump_file(&r, p, &mut o);
                w(&mut out, &o.0)?;
            }
        }
        ["jvm-file", root, path] => {
            let r = open_root(root)?;
            let mut o = jvm_dump::Out(String::new());
            jvm_dump::dump_file(&r, path, &mut o);
            w(&mut out, &o.0)?;
        }
        ["digest-jvm", root] => {
            let r = open_root(root)?;
            let paths: Vec<&str> = r.files().collect();
            for p in paths {
                let mut o = jvm_dump::Out(String::new());
                jvm_dump::dump_file(&r, p, &mut o);
                w(&mut out, &format!("{p}\t{}\t{:016x}\n", o.0.lines().count(), fnv64(&o.0)))?;
            }
        }
        ["bench", "sema", iters, files @ ..] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            let scripts: Vec<String> = files.iter().map(|f| read(f)).collect::<Result<_, _>>()?;
            let mut lines = 0usize;
            for s in &scripts {
                lines += sema_script::run(s)?.lines().count(); // warm-up
            }
            let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            let t = Instant::now();
            for _ in 0..iters {
                for s in &scripts {
                    std::hint::black_box(sema_script::run(s)?);
                }
            }
            let ns = t.elapsed().as_nanos() as u64 / iters;
            let (a1, b1) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            w(&mut out, &format!("{} {} {iters} {ns} {} {}\n", scripts.len(), lines, (b1 - b0) / iters, (a1 - a0) / iters))?;
        }
        ["bench", "jvm", iters, roots @ ..] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            let pass = || -> Result<ktrs_jvm::scan::ScanStats, String> {
                let mut total = ktrs_jvm::scan::ScanStats::default();
                for root in roots {
                    let r = open_root(root)?;
                    let paths: Vec<&str> = r.files().collect();
                    for p in paths {
                        let mut s = ktrs_jvm::scan::ScanStats::default();
                        if p.ends_with(".class") {
                            let bytes = r.read(p).map_err(|e| e.to_string())?.ok_or("missing")?;
                            s.class_files = 1;
                            s.class_bytes = bytes.len() as u64;
                            ktrs_jvm::scan::scan_class(&bytes, &mut s).map_err(|e| format!("{p}: {e}"))?;
                        }
                        total += s;
                    }
                }
                Ok(total)
            };
            let stats = pass()?; // warm-up (page cache)
            let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            let t = Instant::now();
            for _ in 0..iters {
                std::hint::black_box(pass()?);
            }
            let ns = t.elapsed().as_nanos() as u64 / iters;
            let (a1, b1) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            w(&mut out, &format!("{} {} {} {iters} {ns} {} {} {}\n", stats.class_files, stats.class_bytes, stats.kotlin_classes, (b1 - b0) / iters, (a1 - a0) / iters, stats.resolved_names))?;
        }
        ["bench", "ast", l, iters] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            let files: Vec<(String, String)> = list(l)?.into_iter().map(|f| read(&f).map(|t| (f, t))).collect::<Result<_, _>>()?;
            let bytes: usize = files.iter().map(|(_, t)| t.len()).sum();
            let trees: Vec<ktrs_syntax::SyntaxTree> = files.iter().map(|(f, t)| parse(f, t)).collect();
            let nodes: usize = trees.iter().map(|t| t.len()).sum();
            let pass = |trees: &[ktrs_syntax::SyntaxTree]| {
                let mut sink = 0usize;
                for t in trees {
                    sink += ast_walk(t);
                }
                sink
            };
            let check = pass(&trees); // warm-up
            let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            let t = Instant::now();
            for _ in 0..iters {
                std::hint::black_box(pass(&trees));
            }
            let ns = t.elapsed().as_nanos() as u64 / iters;
            let (a1, b1) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            w(&mut out, &format!("{} {bytes} {nodes} {iters} {ns} {} {} {check}\n", files.len(), (b1 - b0) / iters, (a1 - a0) / iters))?;
        }
        ["bench", "hir", l, iters] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            let files: Vec<(String, String)> = list(l)?.into_iter().map(|f| read(&f).map(|t| (f, t))).collect::<Result<_, _>>()?;
            let bytes: usize = files.iter().map(|(_, t)| t.len()).sum();
            let trees: Vec<ktrs_syntax::SyntaxTree> = files.iter().map(|(f, t)| parse(f, t)).collect();
            let nodes: usize = trees.iter().map(|t| t.len()).sum();
            // Builds the raw HIR of every file; the checksum counts the HIR nodes.
            let pass = |trees: &[ktrs_syntax::SyntaxTree]| {
                let mut sink = 0usize;
                for t in trees {
                    let f = ktrs_hir_builder::build_file(t, ktrs_sema::hir::FileId::new(0));
                    sink += f.exprs.len() + f.decls.len() + f.type_refs.len();
                    for b in f.bodies.iter() {
                        sink += b.exprs.len() + b.decls.len() + b.type_refs.len();
                    }
                }
                sink
            };
            let check = pass(&trees); // warm-up
            let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            let t = Instant::now();
            for _ in 0..iters {
                std::hint::black_box(pass(&trees));
            }
            let ns = t.elapsed().as_nanos() as u64 / iters;
            let (a1, b1) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            w(&mut out, &format!("{} {bytes} {nodes} {iters} {ns} {} {} {check}\n", files.len(), (b1 - b0) / iters, (a1 - a0) / iters))?;
        }
        ["bench", "parse-par", l, iters] => {
            let iters: u64 = iters.parse().map_err(|e| format!("iterations: {e}"))?;
            let files: Vec<(String, String)> = list(l)?.into_iter().map(|f| read(&f).map(|t| (f, t))).collect::<Result<_, _>>()?;
            let bytes: usize = files.iter().map(|(_, t)| t.len()).sum();
            let tokens: usize = files.iter().map(|(_, t)| ktrs_syntax::lexer::tokenize(t).len()).sum();
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
            let pass = |files: &[(String, String)]| {
                let next = std::sync::atomic::AtomicUsize::new(0);
                std::thread::scope(|s| {
                    for _ in 0..threads {
                        s.spawn(|| {
                            let mut sink = 0usize;
                            loop {
                                let i = next.fetch_add(1, Relaxed);
                                let Some((f, t)) = files.get(i) else { break };
                                sink += parse(f, t).node_text(ktrs_syntax::NodeId::ROOT).len();
                            }
                            std::hint::black_box(sink);
                        });
                    }
                });
            };
            pass(&files); // warm-up
            let (a0, b0) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            let t = Instant::now();
            for _ in 0..iters {
                pass(&files);
            }
            let ns = t.elapsed().as_nanos() as u64 / iters;
            let (a1, b1) = (ALLOCS.load(Relaxed), BYTES.load(Relaxed));
            w(&mut out, &format!("{} {bytes} {tokens} {iters} {ns} {} {} {threads}\n", files.len(), (b1 - b0) / iters, (a1 - a0) / iters))?;
        }
        _ => return Err("usage: ktrs-oracle tokens|tree|ast|nav <file> | digest tokens|tree|ast|nav <list> | bench lex|parse|parse-par <list> <iterations>".into()),
    }
    out.flush().map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}
