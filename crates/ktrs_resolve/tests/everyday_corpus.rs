//! The everyday-error corpus (`tests/everyday`, see its README.md): self-written Kotlin files
//! with one everyday mistake each, and valid look-alikes, with the diagnostics of released
//! kotlinc 2.4.21 next to each case (`scripts/everyday_expectations.sh`). This test runs ktrs on
//! every case and measures how many of kotlinc's rejections and diagnostics ktrs reproduces.
//!
//! It is a ratchet: `tests/everyday/KNOWN_GAPS.txt` lists every current difference. The test
//! fails when a difference is not on the list (a regression, or a new case) and when a listed
//! difference is gone (the list must be shortened), so the numbers can only improve.
//!
//! Differences, per case:
//! - `missed`: kotlinc reports it, ktrs does not (same factory at the same line:column).
//! - `extra`: ktrs reports an error kotlinc does not report, in a case kotlinc rejects (the
//!   verdict is right, the diagnostic is not kotlinc's); or a warning in a valid case.
//! - `false-alarm`: ktrs reports an error in a case kotlinc accepts.
//! - `message`: same factory and position, another first line of the message.
//! - `crash`: ktrs fails with an internal error (the diagnostics of the case are not compared).
//!
//! kotlinc prints no warnings for a module with errors, so warnings are compared in valid cases
//! only.
//!
//! Environment:
//! - `KTRS_EVERYDAY_REPORT=1` prints the report (totals, per-kind table, missed factories ranked
//!   by number of cases); `KTRS_EVERYDAY_OUT=<file>` writes it to a file.
//! - `KTRS_EVERYDAY_FILTER=<substring of kind/name>` runs a subset.
//! - `KTRS_EVERYDAY_DIR=<corpus root>` measures another corpus of the same layout (the mutants
//!   of `scripts/mutants.sh`): the report is produced, nothing is compared with a list.
//! - `KTRS_EVERYDAY_DIFFS=<file>` writes every current difference, one per line in the format of
//!   `KNOWN_GAPS.txt` (to compare two runs over the mutants).
//! - `KTRS_EVERYDAY_BLESS=1` rewrites `KNOWN_GAPS.txt` from the current differences. It never
//!   adds a `false-alarm` or a `crash`: those are added by hand, after a look at the case.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

const KNOWN_GAPS: &str = "KNOWN_GAPS.txt";

fn root() -> PathBuf {
    match std::env::var_os("KTRS_EVERYDAY_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/everyday"),
    }
}

/// A diagnostic position and factory; `file` is empty in single-file cases.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    file: String,
    line: u32,
    column: u32,
    error: bool,
    factory: String,
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let severity = if self.error { "error" } else { "warning" };
        let file = if self.file.is_empty() { String::new() } else { format!("{}:", self.file) };
        write!(f, "{severity}: {file}{}:{} [{}]", self.line, self.column, self.factory)
    }
}

/// Diagnostics of one case: key -> first line of the message. Several diagnostics of one factory
/// at one position (`componentN` of a destructuring declaration, syntax errors) are one entry
/// with their messages sorted and joined by ` // `, so the comparison does not depend on the
/// order they were reported in.
type Diagnostics = BTreeMap<Key, String>;

fn diagnostics(entries: impl IntoIterator<Item = (Key, String)>) -> Diagnostics {
    let mut grouped: BTreeMap<Key, Vec<String>> = BTreeMap::new();
    for (key, message) in entries {
        grouped.entry(key).or_default().push(message);
    }
    grouped
        .into_iter()
        .map(|(key, mut messages)| {
            messages.sort();
            messages.dedup();
            (key, messages.join(" // "))
        })
        .collect()
}

struct Case {
    /// `<kind>/<name>` or `<kind>/valid/<name>`.
    id: String,
    kind: String,
    valid: bool,
    /// (file name, text), Kotlin and Java.
    files: Vec<(String, String)>,
    /// Several source files: diagnostics carry their file name.
    directory: bool,
    expected: Diagnostics,
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn list(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path())
        .collect();
    entries.sort();
    entries
}

fn file_name(path: &Path) -> String {
    path.file_name().expect("file name").to_string_lossy().into_owned()
}

fn is_source(path: &Path) -> bool {
    matches!(path.extension().and_then(|e| e.to_str()), Some("kt" | "java"))
}

/// `<severity>: [<file>:]<line>:<col> [FACTORY] <message>` (written by `EverydayKotlinc.java`).
fn parse_expectation(line: &str, path: &Path) -> (Key, String) {
    let parsed = (|| {
        let (severity, rest) = line.split_once(": ")?;
        let error = match severity {
            "error" => true,
            "warning" => false,
            _ => return None,
        };
        let (position, rest) = rest.split_once(" [")?;
        let (factory, message) = rest.split_once("] ")?;
        let mut parts: Vec<&str> = position.split(':').collect();
        let column = parts.pop()?.parse().ok()?;
        let line = parts.pop()?.parse().ok()?;
        let file = parts.pop().unwrap_or("").to_string();
        parts.is_empty().then(|| (Key { file, line, column, error, factory: factory.to_string() }, message.to_string()))
    })();
    parsed.unwrap_or_else(|| panic!("{}: malformed expectation line: {line}", path.display()))
}

fn load_case(root: &Path, source: &Path) -> Case {
    let directory = source.is_dir();
    let id = source.with_extension("").strip_prefix(root).expect("case under the root").to_string_lossy().into_owned();
    let files: Vec<(String, String)> = if directory {
        list(source).iter().filter(|p| is_source(p)).map(|p| (file_name(p), read(p))).collect()
    } else {
        vec![(file_name(source), read(source))]
    };
    assert!(files.iter().any(|(name, _)| name.ends_with(".kt")), "{id}: no Kotlin file");
    let expectation = root.join(format!("{id}.txt"));
    assert!(expectation.exists(), "{id}: no expectation file; run scripts/everyday_expectations.sh");
    let expected: Diagnostics = diagnostics(read(&expectation).lines().map(|l| parse_expectation(l, &expectation)));
    let valid = id.contains("/valid/");
    let rejected = expected.keys().any(|k| k.error);
    assert!(valid != rejected, "{id}: a case under valid/ must have no kotlinc error, any other case at least one");
    let kind = id.split('/').next().expect("kind").to_string();
    Case { id, kind, valid, files, directory, expected }
}

/// `<kind>/<name>.kt`, `<kind>/<name>/`, and the same under `<kind>/valid/`.
fn load_cases(root: &Path) -> Vec<Case> {
    let is_case = |p: &Path| p.is_dir() || p.extension().is_some_and(|e| e == "kt");
    let mut cases = Vec::new();
    for kind in list(root).into_iter().filter(|p| p.is_dir()) {
        for entry in list(&kind) {
            if file_name(&entry) == "valid" {
                cases.extend(list(&entry).iter().filter(|p| is_case(p)).map(|p| load_case(root, p)));
            } else if is_case(&entry) {
                cases.push(load_case(root, &entry));
            }
        }
    }
    cases
}

/// The kotlinc release the expectations (`<case>.txt`) come from (`baseline` of
/// scripts/everyday_expectations.sh): ktrs runs as that compiler (language version, positions
/// and checker behaviour of that release), as `scripts/probe.sh` does.
const BASELINE: (u32, u32, u32) = (2, 4, 21);

fn baseline_language() -> LanguageVersionSettings {
    let mut language = LanguageVersionSettings::default();
    language.language_version = ktrs_sema::typesystem::LanguageVersion { major: BASELINE.0 as u8, minor: BASELINE.1 as u8 };
    language
}

/// The diagnostics of ktrs for a case (as `examples/probe.rs`: one module, kotlin-stdlib and the
/// JDK; diagnostics without a range are not reported), or the internal error.
fn run_ktrs(case: &Case, classpath: &[PathBuf], settings: &DiagnosticSettings) -> Result<Diagnostics, String> {
    // Kotlin files first: they get the `FileId`s, in this order.
    let kotlin: Vec<&(String, String)> = case.files.iter().filter(|(name, _)| name.ends_with(".kt")).collect();
    let java = case.files.iter().filter(|(name, _)| name.ends_with(".java"));
    let files: Vec<(String, String)> = kotlin.iter().copied().chain(java).cloned().collect();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let project = build(
            &[MemoryModule { name: "everyday".into(), files, dependencies: vec![], friends: vec![], language: baseline_language() }],
            classpath,
        )
        .resolve_all();
        if let Some((file, error)) = project.internal_errors.first() {
            return Err(format!("internal error in {}: {error}", kotlin[file.idx()].0));
        }
        let ids: Vec<FileId> = (0..kotlin.len() as u32).map(FileId::new).collect();
        let trees = &project.trees;
        let checked = check_files(project.phase, &|f| &trees[f.idx()], &ids, &|_| settings, project.diagnostics.iter().map(|(d, _)| d.clone()).collect());
        let mut out = Vec::new();
        for d in checked {
            let error = match d.severity {
                Severity::Error => true,
                Severity::Warning => false,
                _ => continue,
            };
            let (name, text) = kotlin[d.file.idx()];
            let Some((start, _)) = settings.range(&d, &trees[d.file.idx()]) else { continue };
            let start = start as usize;
            let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
            let key = Key {
                file: if case.directory { name.clone() } else { String::new() },
                line: text[..start].matches('\n').count() as u32 + 1,
                column: text[line_start..start].chars().count() as u32 + 1,
                error,
                factory: d.factory.to_string(),
            };
            let message = messages::render_or_raw(d.factory, &d.args);
            out.push((key, message.lines().next().unwrap_or("").to_string()));
        }
        Ok(diagnostics(out))
    }));
    match result {
        Ok(r) => r,
        Err(e) => Err(format!("panic: {}", e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default())),
    }
}

/// The differences of a case in the form of `KNOWN_GAPS.txt` lines (without the case id).
fn differences(case: &Case, actual: &Result<Diagnostics, String>) -> Vec<String> {
    let Ok(actual) = actual else { return vec!["crash".to_string()] };
    let mut out = Vec::new();
    for (key, message) in &case.expected {
        match actual.get(key) {
            None => out.push(format!("missed {key}")),
            Some(m) if m != message => out.push(format!("message {key}")),
            Some(_) => {}
        }
    }
    for key in actual.keys().filter(|k| !case.expected.contains_key(k)) {
        if case.valid && key.error {
            out.push(format!("false-alarm {key}"));
        } else if case.valid || key.error {
            out.push(format!("extra {key}"));
        }
    }
    out
}

#[derive(Default)]
struct Counts {
    error_cases: usize,
    /// ktrs reports at least one error.
    rejected: usize,
    /// ktrs reports at least one of kotlinc's errors.
    rejected_matching: usize,
    expected_errors: usize,
    matched_errors: usize,
    same_message: usize,
    extra_errors: usize,
    valid_cases: usize,
    false_alarm_cases: usize,
    expected_warnings: usize,
    matched_warnings: usize,
    extra_warnings: usize,
    crashes: usize,
}

fn percent(part: usize, whole: usize) -> String {
    if whole == 0 { "-".to_string() } else { format!("{:.1}%", part as f64 * 100.0 / whole as f64) }
}

fn report(cases: &[Case], results: &[Result<Diagnostics, String>]) -> String {
    let mut total = Counts::default();
    let mut kinds: BTreeMap<&str, Counts> = BTreeMap::new();
    // factory -> (cases, occurrences) of missed errors in rejected cases.
    let mut missed: BTreeMap<&str, (BTreeSet<&str>, usize)> = BTreeMap::new();
    let mut missed_warnings: BTreeMap<&str, (BTreeSet<&str>, usize)> = BTreeMap::new();
    // The same for errors of ktrs that kotlinc does not report in rejected cases.
    let mut extra: BTreeMap<&str, (BTreeSet<&str>, usize)> = BTreeMap::new();
    let mut messages = Vec::new();
    let mut not_rejected = Vec::new();
    let mut false_alarms = Vec::new();
    let mut crashes = Vec::new();
    let empty = Diagnostics::new();
    for (case, result) in cases.iter().zip(results) {
        let actual = match result {
            Ok(actual) => actual,
            Err(error) => {
                crashes.push(format!("{}: {error}", case.id));
                &empty
            }
        };
        for counts in [&mut total, kinds.entry(&case.kind).or_default()] {
            counts.crashes += result.is_err() as usize;
            let matched = |error: bool| case.expected.keys().filter(|k| k.error == error && actual.contains_key(k)).count();
            let extra = |error: bool| actual.keys().filter(|k| k.error == error && !case.expected.contains_key(k)).count();
            if case.valid {
                counts.valid_cases += 1;
                counts.false_alarm_cases += actual.keys().any(|k| k.error) as usize;
                counts.expected_warnings += case.expected.len();
                counts.matched_warnings += matched(false);
                counts.extra_warnings += extra(false);
            } else {
                counts.error_cases += 1;
                counts.rejected += actual.keys().any(|k| k.error) as usize;
                counts.rejected_matching += (matched(true) > 0) as usize;
                counts.expected_errors += case.expected.len();
                counts.matched_errors += matched(true);
                counts.same_message += case.expected.iter().filter(|(k, m)| actual.get(k) == Some(m)).count();
                counts.extra_errors += extra(true);
            }
        }
        for key in case.expected.keys().filter(|k| !actual.contains_key(k)) {
            let entry = if key.error { &mut missed } else { &mut missed_warnings }.entry(&key.factory).or_default();
            entry.0.insert(&case.id);
            entry.1 += 1;
        }
        for (key, message) in actual.iter().filter(|(k, _)| k.error && !case.valid) {
            match case.expected.get(key) {
                None => {
                    let entry = extra.entry(&key.factory).or_default();
                    entry.0.insert(&case.id);
                    entry.1 += 1;
                }
                Some(expected) if expected != message => messages.push(format!("{}: {key}\n    kotlinc: {expected}\n    ktrs:    {message}", case.id)),
                Some(_) => {}
            }
        }
        if case.valid {
            false_alarms.extend(actual.iter().filter(|(k, _)| k.error).map(|(k, m)| format!("{}: {k} {m}", case.id)));
        } else if !actual.keys().any(|k| k.error) {
            let factories: BTreeSet<&str> = case.expected.keys().map(|k| k.factory.as_str()).collect();
            not_rejected.push(format!("{}: {}", case.id, factories.into_iter().collect::<Vec<_>>().join(", ")));
        }
    }

    let mut out = String::new();
    let t = &total;
    writeln!(out, "everyday corpus: {} cases kotlinc rejects, {} cases kotlinc accepts", t.error_cases, t.valid_cases).unwrap();
    writeln!(out, "verdict recall (kotlinc rejects, ktrs reports an error): {}/{} = {}", t.rejected, t.error_cases, percent(t.rejected, t.error_cases)).unwrap();
    writeln!(out, "  with at least one of kotlinc's errors: {}/{} = {}", t.rejected_matching, t.error_cases, percent(t.rejected_matching, t.error_cases)).unwrap();
    writeln!(out, "diagnostic recall (same factory at the same line:column): {}/{} = {}", t.matched_errors, t.expected_errors, percent(t.matched_errors, t.expected_errors)).unwrap();
    writeln!(out, "  with the same message: {}/{} = {}", t.same_message, t.matched_errors, percent(t.same_message, t.matched_errors)).unwrap();
    writeln!(out, "extra errors in rejected cases: {}", t.extra_errors).unwrap();
    writeln!(out, "valid cases with a false alarm: {}/{}", t.false_alarm_cases, t.valid_cases).unwrap();
    writeln!(out, "warnings in valid cases: {}/{} reported, {} extra", t.matched_warnings, t.expected_warnings, t.extra_warnings).unwrap();
    writeln!(out, "crashes: {}", t.crashes).unwrap();

    writeln!(out, "\n{:<24} {:>5} {:>8} {:>7} {:>6} {:>7} {:>7} {:>7} {:>5} {:>5} {:>6}", "kind", "cases", "rejected", "verdict", "errors", "matched", "recall", "message", "extra", "valid", "alarms").unwrap();
    for (kind, c) in kinds.iter().map(|(k, c)| (*k, c)).chain([("total", &total)]) {
        writeln!(
            out,
            "{:<24} {:>5} {:>8} {:>7} {:>6} {:>7} {:>7} {:>7} {:>5} {:>5} {:>6}",
            kind,
            c.error_cases,
            c.rejected,
            percent(c.rejected, c.error_cases),
            c.expected_errors,
            c.matched_errors,
            percent(c.matched_errors, c.expected_errors),
            c.same_message,
            c.extra_errors,
            c.valid_cases,
            c.false_alarm_cases
        )
        .unwrap();
    }

    for (title, table) in [("missed error factories", &missed), ("missed warning factories (valid cases)", &missed_warnings), ("extra error factories (cases kotlinc rejects)", &extra)] {
        let mut ranked: Vec<(&str, usize, usize, &str)> = table.iter().map(|(f, (cases, n))| (*f, cases.len(), *n, *cases.first().expect("a case"))).collect();
        ranked.sort_by(|a, b| (b.1, b.2, a.0).cmp(&(a.1, a.2, b.0)));
        writeln!(out, "\n{title}, by number of cases ({}):", ranked.len()).unwrap();
        writeln!(out, "{:>5} {:>5}  {:<60} {}", "cases", "diags", "factory", "first case").unwrap();
        for (factory, cases, occurrences, first) in ranked {
            writeln!(out, "{cases:>5} {occurrences:>5}  {factory:<60} {first}").unwrap();
        }
    }
    for (title, lines) in [("cases kotlinc rejects and ktrs accepts", &not_rejected), ("errors with another message", &messages), ("false alarms (errors in valid cases)", &false_alarms), ("crashes", &crashes)] {
        writeln!(out, "\n{title} ({}):", lines.len()).unwrap();
        for line in lines {
            writeln!(out, "  {line}").unwrap();
        }
    }
    out
}

#[test]
fn everyday_corpus() {
    let root = root();
    let filter = std::env::var("KTRS_EVERYDAY_FILTER").ok();
    let bless = std::env::var_os("KTRS_EVERYDAY_BLESS").is_some();
    assert!(!(bless && filter.is_some()), "KTRS_EVERYDAY_BLESS rewrites the whole list: do not combine it with KTRS_EVERYDAY_FILTER");
    let selected = |id: &str| filter.as_deref().is_none_or(|f| id.contains(f));
    let mut cases = load_cases(&root);
    cases.retain(|c| selected(&c.id));
    assert!(!cases.is_empty(), "no case selected");

    let classpath = [stdlib_jar().expect("kotlin-stdlib in the Gradle cache"), jdk_image().expect("a JDK (JAVA_HOME)")];
    let settings = DiagnosticSettings { compiler_version: Some(BASELINE), ..Default::default() };
    let results: Vec<Result<Diagnostics, String>> = cases.iter().map(|c| run_ktrs(c, &classpath, &settings)).collect();

    let text = report(&cases, &results);
    if std::env::var_os("KTRS_EVERYDAY_REPORT").is_some() {
        println!("{text}");
    }
    if let Some(out) = std::env::var_os("KTRS_EVERYDAY_OUT") {
        std::fs::write(&out, &text).unwrap_or_else(|e| panic!("{}: {e}", Path::new(&out).display()));
    }

    let current: BTreeSet<String> = cases.iter().zip(&results).flat_map(|(c, r)| differences(c, r).into_iter().map(move |d| format!("{}: {d}", c.id))).collect();
    if let Some(out) = std::env::var_os("KTRS_EVERYDAY_DIFFS") {
        let body: String = current.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&out, body).unwrap_or_else(|e| panic!("{}: {e}", Path::new(&out).display()));
    }
    if std::env::var_os("KTRS_EVERYDAY_DIR").is_some() {
        return;
    }

    let known_path = root.join(KNOWN_GAPS);
    let case_of = |line: &str| line.split_once(": ").map(|(id, _)| id.to_string()).unwrap_or_else(|| panic!("{KNOWN_GAPS}: malformed line: {line}"));
    let read_known = || -> BTreeSet<String> { read(&known_path).lines().filter(|l| !l.starts_with('#') && selected(&case_of(l))).map(str::to_string).collect() };
    if bless {
        let before = read_known();
        let by_hand = |line: &str| line.contains(": false-alarm ") || line.ends_with(": crash");
        let blessed: Vec<&String> = current.iter().filter(|l| !by_hand(l) || before.contains(*l)).collect();
        let header: String = read(&known_path).lines().take_while(|l| l.starts_with('#')).map(|l| format!("{l}\n")).collect();
        let body: String = blessed.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&known_path, header + &body).unwrap_or_else(|e| panic!("{}: {e}", known_path.display()));
        let added: Vec<&&String> = blessed.iter().filter(|l| !before.contains(**l)).collect();
        eprintln!("{KNOWN_GAPS}: {} entries, {} removed, {} added", blessed.len(), before.difference(&current).count(), added.len());
        for line in added {
            eprintln!("  added: {line}");
        }
    }
    let known = read_known();
    let ids: BTreeSet<&str> = cases.iter().map(|c| c.id.as_str()).collect();
    let (fixed, stale): (Vec<&String>, Vec<&String>) = known.difference(&current).partition(|l| ids.contains(case_of(l).as_str()));
    let new: Vec<&String> = current.difference(&known).collect();
    let mut failure = String::new();
    if !new.is_empty() {
        writeln!(failure, "{} differences from kotlinc that are not in {KNOWN_GAPS} (a regression, or a new case):", new.len()).unwrap();
        for line in &new {
            writeln!(failure, "  {line}").unwrap();
        }
        for (case, result) in cases.iter().zip(&results) {
            if let Err(error) = result {
                if new.iter().any(|l| **l == format!("{}: crash", case.id)) {
                    writeln!(failure, "  ({}: {error})", case.id).unwrap();
                }
            }
        }
    }
    if !fixed.is_empty() {
        writeln!(failure, "{} entries of {KNOWN_GAPS} no longer occur (remove them: the ratchet only tightens):", fixed.len()).unwrap();
        for line in &fixed {
            writeln!(failure, "  {line}").unwrap();
        }
    }
    if !stale.is_empty() {
        writeln!(failure, "{} entries of {KNOWN_GAPS} name a case that does not exist:", stale.len()).unwrap();
        for line in &stale {
            writeln!(failure, "  {line}").unwrap();
        }
    }
    assert!(failure.is_empty(), "{failure}\nSee crates/ktrs_resolve/tests/everyday/README.md (KTRS_EVERYDAY_BLESS=1 rewrites the list, except false alarms and crashes).");
}
