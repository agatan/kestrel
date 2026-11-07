//! Builds the Java model of every class (and nested class) of a source tree or of a classpath
//! root, reporting failures and throughput.
//!
//! `cargo run --release -p ktrs_java --example build_corpus -- --jdk <java.home> [--sources <dir>] [--binary <jar|dir|modules>]`

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use ktrs_java::{JavaModelSession, JavaSourceFile};
use ktrs_jvm::{Classpath, ClasspathOptions};
use ktrs_sema::name::{ClassId, FqName, Name};
use rayon::prelude::*;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "java")
            && !p.ends_with("module-info.java")
            && !p.ends_with("package-info.java")
        {
            out.push(p);
        }
    }
}

/// Builds `id` and its nested classes; returns (classes built, errors).
fn build_tree(s: &JavaModelSession, id: ClassId, errors: &mut Vec<String>) -> usize {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.find_class(id))) {
        Ok(Ok(Some(c))) => {
            (if std::env::var_os("KTRS_DUMP").is_some() {
                println!("{}", ktrs_java::render::render_class(&c));
                1
            } else {
                1
            }) + c
                .inner_class_names
                .iter()
                .map(|&n| build_tree(s, id.nested(n), errors))
                .sum::<usize>()
        }
        Ok(Ok(None)) => 0,
        Ok(Err(e)) => {
            errors.push(format!("{id}: {e}"));
            0
        }
        Err(_) => {
            errors.push(format!("{id}: PANIC"));
            0
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .map(|i| PathBuf::from(&args[i + 1]))
    };
    let jdk = arg("--jdk").expect("--jdk <java.home>").join("lib/modules");
    let options = ClasspathOptions::default();
    if let Some(dir) = arg("--testdata") {
        // One session per Kotlin diagnostic test with its `// FILE: X.java` sections.
        let mut files = Vec::new();
        fn walk_kt(dir: &Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk_kt(&p, out);
                } else if p.extension().is_some_and(|x| x == "kt") {
                    out.push(p);
                }
            }
        }
        walk_kt(&dir, &mut files);
        let t = Instant::now();
        let results: Vec<(usize, usize, Vec<String>)> = files
            .par_iter()
            .filter_map(|f| {
                let text = std::fs::read_to_string(f).ok()?;
                if std::env::var_os("KTRS_TRACE").is_some() {
                    eprintln!("{}", f.display());
                }
                let case = ktrs_conformance::parse_test(&text, "test.kt").ok()?;
                let sources: Vec<JavaSourceFile> = case
                    .files
                    .into_iter()
                    .filter(|x| x.name.ends_with(".java"))
                    .map(|x| JavaSourceFile {
                        path: PathBuf::from(x.name),
                        text: Some(Arc::from(x.text)),
                    })
                    .collect();
                if sources.is_empty() {
                    return None;
                }
                let n_files = sources.len();
                let s =
                    JavaModelSession::new(Classpath::new([jdk.clone()], options), sources, None);
                let mut errors = Vec::new();
                let ids = match s.source_top_level_classes() {
                    Ok(ids) => ids,
                    Err(e) => return Some((n_files, 0, vec![format!("{}: {e}", f.display())])),
                };
                let built = ids.iter().map(|&id| build_tree(&s, id, &mut errors)).sum();
                Some((
                    n_files,
                    built,
                    errors
                        .into_iter()
                        .map(|e| format!("{}: {e}", f.display()))
                        .collect(),
                ))
            })
            .collect();
        let elapsed = t.elapsed();
        let errors: Vec<&String> = results.iter().flat_map(|r| &r.2).collect();
        for e in errors.iter().take(30) {
            println!("ERROR {e}");
        }
        println!(
            "tests: {}, java files: {}, classes built: {}, errors: {}, {:.3}s",
            results.len(),
            results.iter().map(|r| r.0).sum::<usize>(),
            results.iter().map(|r| r.1).sum::<usize>(),
            errors.len(),
            elapsed.as_secs_f64()
        );
        return;
    }
    let (session, ids): (JavaModelSession, Vec<ClassId>) = if let Some(dir) = arg("--sources") {
        let mut files = Vec::new();
        walk(&dir, &mut files);
        let sources = files
            .into_iter()
            .map(|path| JavaSourceFile { path, text: None })
            .collect();
        let s = JavaModelSession::new(Classpath::new([jdk], options), sources, None);
        let t = Instant::now();
        let ids = s.source_top_level_classes().expect("index");
        println!(
            "indexed {} files, {} top-level classes in {:.3}s",
            s.source_file_count(),
            ids.len(),
            t.elapsed().as_secs_f64()
        );
        (s, ids)
    } else {
        let root = arg("--binary").unwrap_or(jdk.clone());
        let cp = Classpath::new([root.clone()], options);
        let r = cp
            .root(0)
            .unwrap_or_else(|e| panic!("cannot open root: {e}"));
        let ids: Vec<ClassId> = r
            .files()
            .filter_map(|f| f.strip_suffix(".class"))
            .filter(|f| {
                !f.contains('$') && !f.ends_with("module-info") && !f.ends_with("package-info")
            })
            .map(|f| {
                let (pkg, name) = f.rsplit_once('/').unwrap_or(("", f));
                ClassId::top_level(FqName::parse(&pkg.replace('/', ".")), Name::new(name))
            })
            .collect();
        let classpath = if root == jdk {
            Classpath::new([jdk], options)
        } else {
            Classpath::new([jdk, root], options)
        };
        (JavaModelSession::new(classpath, Vec::new(), None), ids)
    };
    let session = Arc::new(session);
    let t = Instant::now();
    let results: Vec<(usize, Vec<String>)> = ids
        .par_iter()
        .map(|&id| {
            let mut errors = Vec::new();
            let n = build_tree(&session, id, &mut errors);
            (n, errors)
        })
        .collect();
    let elapsed = t.elapsed();
    if args.iter().any(|a| a == "--compare") {
        // Source models vs the JDK image's class files (sources must be a JDK source tree).
        let binary = JavaModelSession::new(
            Classpath::new([arg("--jdk").unwrap().join("lib/modules")], options),
            Vec::new(),
            None,
        );
        let mut all = Vec::new();
        fn collect(s: &JavaModelSession, id: ClassId, out: &mut Vec<ClassId>) {
            if let Ok(Some(c)) = s.find_class(id) {
                out.push(id);
                for &n in &c.inner_class_names {
                    collect(s, id.nested(n), out);
                }
            }
        }
        for &id in &ids {
            collect(&session, id, &mut all);
        }
        let diffs: Vec<String> = all
            .par_iter()
            .filter_map(|&id| {
                let s = session.find_class(id).ok()??;
                let b = binary.find_class(id).ok()??;
                ktrs_java::parity::compare(&session, &b, &s)
                    .err()
                    .map(|d| format!("=== {id}\n{d}"))
            })
            .collect();
        for d in diffs.iter().take(
            args.iter()
                .position(|a| a == "--show")
                .map_or(5, |i| args[i + 1].parse().unwrap()),
        ) {
            println!("{d}");
        }
        println!("compared {} classes, {} differ", all.len(), diffs.len());
    }
    let built: usize = results.iter().map(|r| r.0).sum();
    let errors: Vec<&String> = results.iter().flat_map(|r| &r.1).collect();
    for e in errors.iter().take(30) {
        println!("ERROR {e}");
    }
    println!(
        "top-level: {}, classes built: {}, errors: {}, {:.3}s ({:.0} classes/s, {} threads)",
        ids.len(),
        built,
        errors.len(),
        elapsed.as_secs_f64(),
        built as f64 / elapsed.as_secs_f64(),
        rayon::current_num_threads()
    );
}
