//! Builds HIR for every `.kt` file under the given directories, reporting panics and throughput:
//! `cargo run --release -p ktrs_hir_builder --example bench -- <dir>...`.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ktrs_sema::hir::FileId;

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|e| e == "kt") {
            out.push(p);
        }
    }
}

fn main() {
    let mut files = Vec::new();
    for d in std::env::args().skip(1) {
        collect(Path::new(&d), &mut files);
    }
    files.sort();
    let texts: Vec<(PathBuf, String)> =
        files.into_iter().filter_map(|p| std::fs::read(&p).ok().map(|b| (p, String::from_utf8_lossy(&b).into_owned()))).collect();
    let bytes: usize = texts.iter().map(|(_, t)| t.len()).sum();
    let handle = std::thread::Builder::new()
        .stack_size(512 << 20)
        .spawn(move || {
            let mut parse = Duration::ZERO;
            let mut build = Duration::ZERO;
            let mut panics = Vec::new();
            let mut nodes = 0usize;
            for (i, (path, text)) in texts.iter().enumerate() {
                let t0 = Instant::now();
                let tree = ktrs_syntax::parse_file(text);
                let t1 = Instant::now();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ktrs_hir_builder::build_file(&tree, FileId::new(i as u32))));
                let t2 = Instant::now();
                parse += t1 - t0;
                build += t2 - t1;
                match r {
                    Ok(f) => nodes += f.exprs.len() + f.decls.len() + f.bodies.iter().map(|b| b.exprs.len() + b.decls.len()).sum::<usize>(),
                    Err(_) => panics.push(path.clone()),
                }
            }
            (parse, build, panics, nodes, texts.len())
        })
        .unwrap();
    let (parse, build, panics, nodes, n) = handle.join().unwrap();
    let mb = bytes as f64 / 1e6;
    println!("files: {n}, {mb:.1} MB, HIR nodes: {nodes}");
    println!("parse: {:?} ({:.0} files/s, {:.1} MB/s)", parse, n as f64 / parse.as_secs_f64(), mb / parse.as_secs_f64());
    println!("build: {:?} ({:.0} files/s, {:.1} MB/s)", build, n as f64 / build.as_secs_f64(), mb / build.as_secs_f64());
    println!("panics: {}", panics.len());
    for p in panics.iter().take(30) {
        println!("  {}", p.display());
    }
}
