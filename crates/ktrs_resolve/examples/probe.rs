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
    // Match the released compiler selected by scripts/probe.sh. With no selected version,
    // retain the harness default (the upstream development version).
    let compiler_version = match std::env::var("KTRS_PROBE_COMPILER_VERSION") {
        Ok(version) => {
            let parts: Vec<u32> = version.split('.').map(|p| p.parse().expect("numeric compiler version component")).collect();
            assert_eq!(parts.len(), 3, "compiler version must be major.minor.patch");
            Some((parts[0], parts[1], parts[2]))
        }
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => panic!("KTRS_PROBE_COMPILER_VERSION: {error}"),
    };
    let mut language = LanguageVersionSettings::default();
    if let Some((major, minor, _)) = compiler_version {
        language.language_version = ktrs_sema::typesystem::LanguageVersion {
            major: major.try_into().expect("compiler major version fits u8"),
            minor: minor.try_into().expect("compiler minor version fits u8"),
        };
    }
    // `KTRS_PROBE_LANGUAGE="+A -B"`: language features switched on or off, as a `// LANGUAGE:`
    // directive of the upstream tests (kotlinc: `-XXLanguage:+A`).
    if let Ok(features) = std::env::var("KTRS_PROBE_LANGUAGE") {
        for token in features.split(|c: char| c.is_whitespace() || c == ',').filter(|t| !t.is_empty()) {
            let on = match &token[..1] {
                "+" => true,
                "-" => false,
                _ => panic!("KTRS_PROBE_LANGUAGE: {token:?} must start with + or -"),
            };
            language.explicit_features.insert(token[1..].to_string(), on);
        }
    }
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
        &[MemoryModule { name: "probe".into(), files, dependencies: vec![], friends: vec![], language }],
        &[stdlib_jar().expect("kotlin-stdlib in the Gradle cache"), jdk_image().expect("a JDK (JAVA_HOME)")],
    )
    .resolve_all();
    for (file, error) in &project.internal_errors {
        eprintln!("internal error in {}: {error}", kotlin[file.idx()].0);
    }
    let settings = DiagnosticSettings { compiler_version, ..Default::default() };
    let ids: Vec<FileId> = (0..kotlin.len() as u32).map(FileId::new).collect();
    let diagnostics = check_files(project.phase, &|f| &project.trees[f.idx()], &ids, &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect());
    let mut lines: Vec<(usize, usize, usize, String)> = diagnostics
        .into_iter()
        .filter_map(|d| {
            let (name, text) = &kotlin[d.file.idx()];
            // A diagnostic whose positioning strategy finds no valid range is not reported
            // (as `ktrs check`).
            let start = settings.range(&d, &project.trees[d.file.idx()])?.0 as usize;
            let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
            let line = text[..start].matches('\n').count() + 1;
            // kotlinc counts Java chars (UTF-16 code units).
            let column = text[line_start..start].encode_utf16().count() + 1;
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
