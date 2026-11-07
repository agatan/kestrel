//! Parses every `.java` file under the given directories (and the `// FILE: X.java` sections of
//! Kotlin diagnostic test data `.kt` files with `--testdata`), reporting failures and throughput.
//!
//! `cargo run --release -p ktrs_java --example parse_corpus -- [--testdata] <dir>...`

use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;

fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, ext, out);
        } else if p.extension().is_some_and(|x| x == ext) {
            out.push(p);
        }
    }
}

fn main() {
    let mut testdata = false;
    let mut dirs = Vec::new();
    for a in std::env::args().skip(1) {
        if a == "--testdata" {
            testdata = true;
        } else {
            dirs.push(PathBuf::from(a));
        }
    }
    let mut sources: Vec<(String, String)> = Vec::new();
    for d in &dirs {
        let mut files = Vec::new();
        walk(d, if testdata { "kt" } else { "java" }, &mut files);
        for f in files {
            let Ok(text) = std::fs::read_to_string(&f) else {
                continue;
            };
            if testdata {
                let Ok(case) = ktrs_conformance::parse_test(&text, "test.kt") else {
                    continue;
                };
                for file in case.files.into_iter().filter(|f| f.name.ends_with(".java")) {
                    sources.push((format!("{}:{}", f.display(), file.name), file.text));
                }
            } else {
                sources.push((f.display().to_string(), text));
            }
        }
    }
    let bytes: usize = sources.iter().map(|(_, t)| t.len()).sum();
    let start = Instant::now();
    let failures: Vec<(String, String)> = sources
        .par_iter()
        .filter_map(|(name, text)| {
            let translated = ktrs_java::syntax::lexer::translate_unicode_escapes(text);
            let unit =
                ktrs_java::syntax::parse_compilation_unit(translated.as_deref().unwrap_or(text));
            unit.errors.first().map(|e| {
                let o = e.offset as usize;
                let ctx: String = text
                    .get(o.saturating_sub(40)..(o + 30).min(text.len()))
                    .unwrap_or("")
                    .replace('\n', "⏎");
                (
                    name.clone(),
                    format!("@{}: {} [{}]", e.offset, e.message, ctx),
                )
            })
        })
        .collect();
    let elapsed = start.elapsed();
    for (name, e) in failures.iter().take(40) {
        println!("FAIL {name} {e}");
    }
    println!(
        "files: {}, with errors: {} ({:.3}%), {:.1} MB in {:.3}s ({:.0} MB/s, {} threads)",
        sources.len(),
        failures.len(),
        100.0 * failures.len() as f64 / sources.len().max(1) as f64,
        bytes as f64 / 1e6,
        elapsed.as_secs_f64(),
        bytes as f64 / 1e6 / elapsed.as_secs_f64(),
        rayon::current_num_threads()
    );
}
