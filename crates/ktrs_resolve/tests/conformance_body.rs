//! End-to-end conformance of resolution (header phases, STATUS, IMPLICIT_TYPES, BODY_RESOLVE)
//! against compiler/testData/diagnostics/{tests,testsWithStdLib} of the Kotlin checkout
//! (`KOTLIN_REPO`, default `~/repos/src/github.com/JetBrains/kotlin`), with kotlin-stdlib from
//! the Gradle cache and the JDK runtime image (`JAVA_HOME`).
//!
//! Scored: the diagnostics produced by resolution/inference ([`FACTORIES`]), in all positions.
//! Excluded from scoring: every other factory — those are reported by checkers
//! (compiler/fir/checkers), which are not ported. Reports precision and recall per factory and
//! the mismatches (`FP`/`FN` lines) to `$KTRS_CONFORMANCE_OUT` when set.
//! `KTRS_CONFORMANCE_FILTER` restricts the run to test paths containing it;
//! `KTRS_CONFORMANCE_DUMP` prints every reported diagnostic (all factories, with arguments).
//!
//! `cargo test --release -p ktrs_resolve --test conformance_body -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ktrs_conformance::{parse_test, Diag, TestCase};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;

/// Factories reported by resolution (header phases, body resolution, call resolution).
const FACTORIES: &[&str] = &[
    "NO_THIS",
    "UNRESOLVED_LABEL",
    "AMBIGUOUS_LABEL",
    "LABEL_NAME_CLASH",
    "NOT_A_SUPERTYPE",
    "SUPER_NOT_AVAILABLE",
    "SUPER_IS_NOT_AN_EXPRESSION",
    "INSTANCE_ACCESS_BEFORE_SUPER_CALL",
    "INACCESSIBLE_OUTER_CLASS_RECEIVER",
    "VARIABLE_WITH_NO_TYPE_NO_INITIALIZER",
    "RECURSION_IN_IMPLICIT_TYPES",
    "NONE_APPLICABLE",
    "INAPPLICABLE_CANDIDATE",
    "ARGUMENT_TYPE_MISMATCH",
    "TOO_MANY_ARGUMENTS",
    "NO_VALUE_FOR_PARAMETER",
    "NAMED_PARAMETER_NOT_FOUND",
    "UNSAFE_CALL",
    "UNSAFE_IMPLICIT_INVOKE_CALL",
    "UNSAFE_INFIX_CALL",
    "UNSAFE_OPERATOR_CALL",
    "INVISIBLE_MEMBER",
    "FUNCTION_EXPECTED",
    "NEW_INFERENCE_NO_INFORMATION_FOR_PARAMETER",
    "CANNOT_INFER_PARAMETER_TYPE",
    "UNRESOLVED_REFERENCE",
    "UNRESOLVED_IMPORT",
    "PACKAGE_CANNOT_BE_IMPORTED",
    "CANNOT_ALL_UNDER_IMPORT_FROM_SINGLETON",
    "CANNOT_BE_IMPORTED",
    "CONFLICTING_IMPORT",
    "CYCLIC_INHERITANCE_HIERARCHY",
    "RECURSIVE_TYPEALIAS_EXPANSION",
    "WRONG_NUMBER_OF_TYPE_ARGUMENTS",
    "OUTER_CLASS_ARGUMENTS_REQUIRED",
    "TYPE_ARGUMENTS_NOT_ALLOWED",
    "TYPE_ARGUMENTS_FOR_OUTER_CLASS_WHEN_NESTED_REFERENCED",
    "ENUM_ENTRY_AS_TYPE",
];

fn kotlin_repo() -> PathBuf {
    std::env::var_os("KOTLIN_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(&std::env::var_os("HOME").expect("HOME")).join("repos/src/github.com/JetBrains/kotlin"))
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, out);
        } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if !name.ends_with(".kt") {
                continue;
            }
            let stem = &name[..name.len() - 3];
            if stem.contains('.') {
                // `.fir.kt`, `.ll.kt`, `.reversed.kt`, ... are variants of a base test.
                continue;
            }
            let fir = p.with_file_name(format!("{stem}.fir.kt"));
            out.push(if fir.exists() { fir } else { p });
        }
    }
}

fn skip(case: &TestCase) -> Option<&'static str> {
    if case.files.iter().any(|f| !f.name.ends_with(".kt")) {
        return Some("non-Kotlin files");
    }
    for (d, v) in &case.directives {
        match d.as_str() {
            "TARGET_BACKEND" | "TARGET_PLATFORM" if !v.contains("JVM") => return Some("non-JVM target"),
            "LANGUAGE" | "API_VERSION" | "LANGUAGE_VERSION" | "LANGUAGE_FEATURE_TOGGLED" => return Some("language settings"),
            "FIR_DISABLE_LAZY_RESOLVE_CHECKS" | "IGNORE_FIR" | "IGNORE_K2" | "ALLOW_KOTLIN_PACKAGE" | "STDLIB_COMPILATION" => return Some("special mode"),
            "MODULE" => {}
            _ => {}
        }
    }
    // Declarations newer than the kotlin-stdlib of the Gradle cache / unported features.
    if case.files.iter().any(|f| ["RichError", "WillBecomeValue", "KotlinActual"].iter().any(|n| f.text.contains(n))) {
        return Some("newer stdlib or unported feature");
    }
    None
}

#[derive(Default)]
struct Stats {
    expected: usize,
    actual: usize,
    matched: usize,
}

#[test]
#[ignore]
fn body_diagnostics_conformance() {
    let Some(stdlib) = stdlib_jar() else {
        eprintln!("skip: kotlin-stdlib missing");
        return;
    };
    let mut classpath = vec![stdlib.clone()];
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        let modules = PathBuf::from(home).join("lib/modules");
        if modules.exists() {
            classpath.push(modules);
        }
    }
    let root = kotlin_repo().join("compiler/testData/diagnostics");
    let mut files = Vec::new();
    collect(&root.join("tests"), &mut files);
    collect(&root.join("testsWithStdLib"), &mut files);
    if let Ok(filter) = std::env::var("KTRS_CONFORMANCE_FILTER") {
        files.retain(|p| p.to_string_lossy().contains(&filter));
    }
    let dump = std::env::var_os("KTRS_CONFORMANCE_DUMP").is_some();
    let mut stats: BTreeMap<&str, Stats> = BTreeMap::new();
    let mut report = String::new();
    let (mut run, mut skipped, mut failed) = (0, 0, 0);
    for path in &files {
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        // The test framework also accepts directives without a space after `//`.
        let text = text.replace("\n//FILE:", "\n// FILE:").replace("\n//MODULE:", "\n// MODULE:");
        let depends_on = text.lines().any(|l| l.starts_with("// MODULE:") && l.matches('(').count() >= 3);
        if path.components().any(|c| c.as_os_str() == "multiplatform") || text.contains("-common") || depends_on {
            skipped += 1;
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().replace(".fir.kt", ".kt");
        let Ok(case) = parse_test(&text, &name) else { skipped += 1; continue };
        if skip(&case).is_some() {
            skipped += 1;
            continue;
        }
        let disabled: Vec<String> = case
            .directive("DIAGNOSTICS")
            .map(|v| v.split_whitespace().filter_map(|t| t.strip_prefix('-').map(str::to_owned)).collect())
            .unwrap_or_default();
        // Modules.
        let module_names: Vec<String> = if case.modules.is_empty() { vec!["main".into()] } else { case.modules.iter().map(|m| m.name.clone()).collect() };
        let mut modules: Vec<MemoryModule> = module_names
            .iter()
            .map(|n| MemoryModule { name: n.clone(), files: Vec::new(), dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings { language_version: ktrs_sema::typesystem::LanguageVersion { major: 2, minor: 3 }, ..Default::default() } })
            .collect();
        // `// MODULE: name(dependencies)(friends)(dependsOn)`.
        for line in text.lines() {
            let Some(spec) = line.strip_prefix("// MODULE:") else { continue };
            let spec = spec.trim();
            let name = spec.split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or("");
            let Some(i) = module_names.iter().position(|n| n == name) else { continue };
            let groups: Vec<Vec<usize>> = spec[name.len()..]
                .split(')')
                .filter_map(|g| g.trim().strip_prefix('('))
                .map(|g| g.split(',').map(str::trim).filter_map(|d| module_names.iter().position(|n| n == d)).collect())
                .collect();
            modules[i].dependencies = groups.first().cloned().unwrap_or_default();
            modules[i].friends = groups.get(1).cloned().unwrap_or_default();
            for f in modules[i].friends.clone() {
                if !modules[i].dependencies.contains(&f) {
                    modules[i].dependencies.push(f);
                }
            }
        }
        // File indices in the test map to FileIds in module order.
        let mut file_order: Vec<usize> = Vec::new();
        for (mi, mn) in module_names.iter().enumerate() {
            for (fi, f) in case.files.iter().enumerate() {
                let in_module = match &f.module {
                    Some(m) => m == mn,
                    None => mi == 0,
                };
                if in_module {
                    modules[mi].files.push((f.name.clone(), f.text.clone()));
                    file_order.push(fi);
                }
            }
        }
        // Helper files added by test directives (`AbstractKotlinCompilerTest` helpers).
        let helpers = root.join("helpers");
        for (directive, files) in [
            ("CHECK_TYPE", &["types/checkType.kt"][..]),
            ("CHECK_TYPE_WITH_EXACT", &["types/checkTypeWithExact.kt"][..]),
            ("WITH_COROUTINES", &["coroutines/CoroutineHelpers.kt", "coroutines/CoroutineUtil.kt"][..]),
            ("INFERENCE_HELPERS", &["inference/inferenceUtils.kt"][..]),
        ] {
            if case.has_directive(directive) {
                for f in files {
                    let text = std::fs::read_to_string(helpers.join(f)).expect("helper file");
                    file_order.insert(modules[0].files.len(), usize::MAX);
                    modules[0].files.push((f.to_string(), text));
                }
            }
        }
        let project = build(&modules, &classpath);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| project.resolve_all()));
        let resolved = match result {
            Ok(a) => a,
            Err(e) => {
                failed += 1;
                let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                report.push_str(&format!("PANIC {}: {msg}\n", path.display()));
                continue;
            }
        };
        run += 1;
        let actual = &resolved.diagnostics;
        if dump {
            eprintln!("CASE {}", path.display());
            for (d, r) in actual {
                let fi = file_order[d.file.idx()];
                let text = r.map(|(s, e)| if fi == usize::MAX { String::new() } else { case.files[fi].text[s as usize..e as usize].to_string() });
                eprintln!("  {} {:?} file {fi} {r:?} `{}`", d.factory, d.args, text.unwrap_or_default());
            }
        }
        let relevant = |n: &str| FACTORIES.contains(&n) && !disabled.iter().any(|d| d == n);
        let expected: Vec<&Diag> = case
            .expected
            .iter()
            .filter(|d| relevant(&d.name))
            .collect();
        let actual: Vec<(usize, u32, u32, &'static str)> = actual
            .iter()
            .filter(|(d, _)| relevant(d.factory))
            .filter(|(d, _)| file_order[d.file.idx()] != usize::MAX)
            .filter_map(|(d, r)| r.map(|(s, e)| (file_order[d.file.idx()], s, e, d.factory)))
            .collect();
        for f in FACTORIES {
            let e: Vec<_> = expected.iter().filter(|d| d.name == *f).map(|d| (d.file, d.start, d.end)).collect();
            let a: Vec<_> = actual.iter().filter(|d| d.3 == *f).map(|d| (d.0, d.1, d.2)).collect();
            let m = a.iter().filter(|x| e.contains(x)).count();
            let st = stats.entry(f).or_default();
            st.expected += e.len();
            st.actual += a.len();
            st.matched += m;
            for x in a.iter().filter(|x| !e.contains(x)) {
                let t = &case.files[x.0].text;
                report.push_str(&format!("FP {f} {}:{} `{}`\n", path.display(), x.1, &t[x.1 as usize..x.2 as usize]));
            }
            for x in e.iter().filter(|x| !a.contains(x)) {
                let t = &case.files[x.0].text;
                report.push_str(&format!("FN {f} {}:{} `{}`\n", path.display(), x.1, &t[x.1 as usize..x.2 as usize]));
            }
        }
    }
    println!("tests run {run}, skipped {skipped}, panicked {failed}");
    let (mut te, mut ta, mut tm) = (0, 0, 0);
    for (f, s) in &stats {
        te += s.expected;
        ta += s.actual;
        tm += s.matched;
        println!(
            "{f:55} expected {:5} actual {:5} matched {:5}  precision {:5.1}%  recall {:5.1}%",
            s.expected,
            s.actual,
            s.matched,
            100.0 * s.matched as f64 / s.actual.max(1) as f64,
            100.0 * s.matched as f64 / s.expected.max(1) as f64
        );
    }
    println!(
        "TOTAL expected {te} actual {ta} matched {tm}  precision {:.1}%  recall {:.1}%",
        100.0 * tm as f64 / ta.max(1) as f64,
        100.0 * tm as f64 / te.max(1) as f64
    );
    if let Some(out) = std::env::var_os("KTRS_CONFORMANCE_OUT") {
        std::fs::write(out, report).expect("write report");
    }
}
