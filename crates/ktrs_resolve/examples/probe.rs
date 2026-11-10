//! Type-checks loose Kotlin/Java files as one module against kotlin-stdlib (from the Gradle
//! cache) and the JDK, and prints the diagnostics in the format of `ktrs check` (`e: file:line:col message`),
//! to compare a reduced case with a released kotlinc:
//!
//! `cargo run --release -p ktrs_resolve --example probe -- a.kt B.java`
//! `KOTLINC_GRADLE_STYLE=1 scripts/kotlinc.sh 2.4.21 a.kt B.java`
//!
//! `scripts/probe.sh 2.4.21 a.kt` runs both and diffs them.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: probe <files...>");
        std::process::exit(2);
    }
    let read = |p: &String| (p.clone(), std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{p}: {e}")));
    // Kotlin files first: they get the `FileId`s, in this order.
    let kotlin: Vec<(String, String)> = paths.iter().filter(|p| !p.ends_with(".java")).map(read).collect();
    let java: Vec<(String, String)> = paths.iter().filter(|p| p.ends_with(".java")).map(read).collect();
    let files: Vec<(String, String)> = kotlin.iter().cloned().chain(java).collect();
    let project = build(
        &[MemoryModule { name: "probe".into(), files, dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib in the Gradle cache"), jdk_image().expect("a JDK (JAVA_HOME)")],
    )
    .resolve_all();
    for (file, error) in &project.internal_errors {
        eprintln!("internal error in {}: {error}", kotlin[file.idx()].0);
    }
    let settings = DiagnosticSettings::default();
    let ids: Vec<FileId> = (0..kotlin.len() as u32).map(FileId::new).collect();
    let diagnostics = check_files(project.phase, &|f| &project.trees[f.idx()], &ids, &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect());
    let mut lines: Vec<(usize, usize, usize, String)> = diagnostics
        .into_iter()
        .filter_map(|d| {
            let (name, text) = &kotlin[d.file.idx()];
            // A diagnostic whose positioning strategy finds no valid range is not reported
            // (as `ktrs check`).
            let start = d.range(&project.trees[d.file.idx()])?.0 as usize;
            let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
            let line = text[..start].matches('\n').count() + 1;
            let column = text[line_start..start].chars().count() + 1;
            let severity = if d.severity == Severity::Error { "e" } else { "w" };
            Some((d.file.idx(), line, column, format!("{severity}: {name}:{line}:{column} {}", messages::render_or_raw(d.factory, &d.args))))
        })
        .collect();
    lines.sort();
    lines.dedup();
    let failed = !project.internal_errors.is_empty();
    for (_, _, _, line) in lines {
        println!("{line}");
    }
    if failed {
        std::process::exit(1);
    }
}
