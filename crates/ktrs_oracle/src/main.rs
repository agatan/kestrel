//! `ktrs-oracle`: the Rust implementation as the correctness oracle and speed baseline of the Go
//! rewrite (`go/`, docs/GO_REWRITE.md). Output formats are shared with `go/internal/oracle`.
//!
//! ```text
//! ktrs-oracle tokens <file>              one line per token: KIND start end
//! ktrs-oracle tree <file>                the PSI-style tree dump (`SyntaxTree::debug_dump`)
//! ktrs-oracle digest tokens|tree <list>  one line per file of <list> (a file of paths):
//!                                        path \t count \t fnv64 of the dump (hex)
//! ktrs-oracle bench lex|parse <list> <iterations>
//!                                        single-threaded in-process timing over the files:
//!                                        files bytes tokens iterations ns_per_iter bytes_alloc_per_iter allocs_per_iter
//! ktrs-oracle bench parse-par <list> <iterations>
//!                                        the same with one worker thread per core (files taken
//!                                        from a shared counter); the last column is the threads
//! ```
//!
//! Files are read as UTF-8 and lexed/parsed as is (no trimming, no CRLF normalization), `.kts`
//! as scripts. The token dump uses the Rust variant names of `SyntaxKind` (unique, unlike the PSI
//! debug names).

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

fn list(path: &str) -> Result<Vec<String>, String> {
    Ok(read(path)?.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect())
}

fn run(args: &[String]) -> Result<(), String> {
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let w = |out: &mut std::io::BufWriter<_>, s: &str| out.write_all(s.as_bytes()).map_err(|e| e.to_string());
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["tokens", f] => w(&mut out, &token_dump(&read(f)?).1)?,
        ["tree", f] => w(&mut out, &tree_dump(f, &read(f)?).1)?,
        ["digest", what @ ("tokens" | "tree"), l] => {
            for f in list(l)? {
                let text = read(&f)?;
                let (n, dump) = if *what == "tokens" { token_dump(&text) } else { tree_dump(&f, &text) };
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
        _ => return Err("usage: ktrs-oracle tokens|tree <file> | digest tokens|tree <list> | bench lex|parse|parse-par <list> <iterations>".into()),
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
