//! Parser throughput and allocation benchmark over the `.kt`/`.kts` files under the given
//! directories (`build` directories skipped), with the allocator of the `ktrs` binary (mimalloc):
//! `cargo run --release -p ktrs_syntax --example parse_bench -- [--passes N] [--threads N] [--recycle] <dir>...`.
//!
//! Prints the median wall time of one single-threaded and one parallel pass (every file parsed
//! once, trees dropped), the bytes and allocations of one single-threaded pass, and a digest of
//! every tree's PSI dump and syntax errors (equal digests: equal trees). With `--recycle` the
//! measured passes hand every tree back to the thread's parser (`ktrs_syntax::recycle`) instead
//! of dropping it, as the lint paths do.
use std::alloc::{GlobalAlloc, Layout};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use rayon::prelude::*;

struct Counting;

static COUNTING: AtomicBool = AtomicBool::new(false);
static BYTES: AtomicU64 = AtomicU64::new(0);
static COUNT: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            BYTES.fetch_add(l.size() as u64, Ordering::Relaxed);
            COUNT.fetch_add(1, Ordering::Relaxed);
        }
        mimalloc::MiMalloc.alloc(l)
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            BYTES.fetch_add(l.size() as u64, Ordering::Relaxed);
            COUNT.fetch_add(1, Ordering::Relaxed);
        }
        mimalloc::MiMalloc.alloc_zeroed(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        mimalloc::MiMalloc.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            BYTES.fetch_add(new as u64, Ordering::Relaxed);
            COUNT.fetch_add(1, Ordering::Relaxed);
        }
        mimalloc::MiMalloc.realloc(p, l, new)
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    for e in entries {
        let p = e.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n != "build" && n != ".git") {
                collect(&p, out);
            }
        } else if p.extension().is_some_and(|e| e == "kt" || e == "kts") {
            out.push(p);
        }
    }
}

fn parse(path: &str, text: &str) -> ktrs_syntax::SyntaxTree {
    if path.ends_with(".kts") { ktrs_syntax::parse_script(text) } else { ktrs_syntax::parse_file(text) }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    let mut passes = 10usize;
    let mut threads = 12usize;
    let mut recycle = false;
    let mut dirs = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--passes" => passes = args.next().and_then(|v| v.parse().ok()).expect("--passes N"),
            "--threads" => threads = args.next().and_then(|v| v.parse().ok()).expect("--threads N"),
            "--recycle" => recycle = true,
            _ => dirs.push(a),
        }
    }
    let mut files = Vec::new();
    for d in &dirs {
        collect(Path::new(d), &mut files);
    }
    files.sort();
    let texts: Vec<(String, String)> = files
        .iter()
        .map(|p| (p.display().to_string(), std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))))
        .collect();
    let bytes: usize = texts.iter().map(|(_, t)| t.len()).sum();
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).stack_size(64 << 20).build().expect("thread pool");
    let main = std::thread::Builder::new()
        .stack_size(512 << 20)
        .spawn(move || {
            let done = |t: ktrs_syntax::SyntaxTree| if recycle { ktrs_syntax::recycle(t) } else { drop(t) };
            let mut digest = std::collections::hash_map::DefaultHasher::new();
            let mut nodes = 0usize;
            for (path, text) in &texts {
                let t = parse(path, text);
                nodes += t.len();
                t.debug_dump(path).hash(&mut digest);
                for (n, m) in t.errors() {
                    (n.0, m).hash(&mut digest);
                }
            }
            COUNTING.store(true, Ordering::SeqCst);
            for (path, text) in &texts {
                done(parse(path, text));
            }
            COUNTING.store(false, Ordering::SeqCst);
            let (ab, ac) = (BYTES.load(Ordering::SeqCst), COUNT.load(Ordering::SeqCst));
            let single: Vec<f64> = (0..passes)
                .map(|_| {
                    let t0 = Instant::now();
                    for (path, text) in &texts {
                        done(parse(path, text));
                    }
                    t0.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            let parallel: Vec<f64> = (0..passes)
                .map(|_| {
                    let t0 = Instant::now();
                    pool.install(|| texts.par_iter().for_each(|(path, text)| done(parse(path, text))));
                    t0.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            println!("files {} bytes {} nodes {} digest {:016x}", texts.len(), bytes, nodes, digest.finish());
            println!("mode {}", if recycle { "recycle" } else { "drop" });
            println!("single_ms {:.1} parallel{}_ms {:.1} alloc_bytes {} alloc_count {}", median(single), threads, median(parallel), ab, ac);
        })
        .expect("spawn");
    main.join().expect("benchmark thread");
}
