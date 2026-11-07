//! Conformance of the header phases against compiler/testData/diagnostics of the Kotlin
//! checkout (`KOTLIN_REPO`, default `~/repos/src/github.com/JetBrains/kotlin`).
//!
//! Only diagnostics the header phases produce are compared, and only in header positions
//! (outside bodies, initializers and other expressions). Reports precision and recall per
//! factory; mismatches are written to `$KTRS_CONFORMANCE_OUT` when set.
//!
//! `cargo test --release -p ktrs_resolve --test conformance_header -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ktrs_conformance::{parse_test, Diag, TestCase};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::{NodeId, SyntaxTree};

/// Factories reported by the header phases.
const FACTORIES: &[&str] = &[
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

/// The JDK runtime image (`$JAVA_HOME/lib/modules`).
fn jdk_image() -> Option<PathBuf> {
    let home = std::env::var_os("JAVA_HOME").map(PathBuf::from).or_else(|| {
        let out = std::process::Command::new("/usr/libexec/java_home").output().ok()?;
        out.status.success().then(|| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
    })?;
    let modules = home.join("lib/modules");
    modules.exists().then_some(modules)
}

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

/// Whether an offset lies in a header position: no enclosing body, expression or argument.
fn is_header_position(tree: &SyntaxTree, start: u32, end: u32) -> bool {
    let mut node = None;
    for (i, n) in tree.nodes().iter().enumerate() {
        if n.start <= start && end <= n.end && n.start < n.end {
            node = Some(NodeId(i as u32));
        }
    }
    let Some(mut cur) = node else { return false };
    // Only type positions, imports and annotation types.
    let type_like = [SyntaxKind::USER_TYPE, SyntaxKind::TYPE_REFERENCE, SyntaxKind::IMPORT_DIRECTIVE, SyntaxKind::TYPE_ARGUMENT_LIST];
    if !kinds_contains(&type_like, tree.kind(cur)) && !has_ancestor(tree, cur, &type_like) {
        return false;
    }
    loop {
        let k = tree.kind(cur);
        let name = format!("{k:?}");
        if k == SyntaxKind::BLOCK || name.ends_with("_EXPRESSION") && k != SyntaxKind::REFERENCE_EXPRESSION && k != SyntaxKind::DOT_QUALIFIED_EXPRESSION
            || matches!(k, SyntaxKind::VALUE_ARGUMENT_LIST | SyntaxKind::FUNCTION_LITERAL | SyntaxKind::STRING_TEMPLATE | SyntaxKind::WHEN | SyntaxKind::PROPERTY_DELEGATE)
        {
            // Dot-qualified expressions in imports/packages are fine; elsewhere they are expressions.
            if k == SyntaxKind::DOT_QUALIFIED_EXPRESSION {
            } else {
                return false;
            }
        }
        if k == SyntaxKind::DOT_QUALIFIED_EXPRESSION && !has_ancestor(tree, cur, &[SyntaxKind::IMPORT_DIRECTIVE, SyntaxKind::PACKAGE_DIRECTIVE]) {
            return false;
        }
        match tree.parent(cur) {
            Some(p) => cur = p,
            None => return true,
        }
    }
}

fn kinds_contains(kinds: &[SyntaxKind], k: SyntaxKind) -> bool {
    kinds.contains(&k)
}

fn has_ancestor(tree: &SyntaxTree, mut n: NodeId, kinds: &[SyntaxKind]) -> bool {
    while let Some(p) = tree.parent(n) {
        if kinds.contains(&tree.kind(p)) {
            return true;
        }
        n = p;
    }
    false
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
    // Java classes (JDK and Java sources) are not modeled yet.
    if case.files.iter().any(|f| f.text.contains("java.") || f.text.contains("javax.")) {
        return Some("uses Java classes");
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
fn header_diagnostics_conformance() {
    let Some(stdlib) = stdlib_jar() else {
        eprintln!("skip: kotlin-stdlib missing");
        return;
    };
    // kotlinc's JVM test classpath: kotlin-stdlib and the JDK (`java.lang.*` is a default import).
    let mut classpath = vec![stdlib.clone()];
    classpath.extend(jdk_image());
    let root = kotlin_repo().join("compiler/testData/diagnostics");
    let mut files = Vec::new();
    collect(&root.join("tests"), &mut files);
    collect(&root.join("testsWithStdLib"), &mut files);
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
            .map(|n| MemoryModule { name: n.clone(), files: Vec::new(), dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() })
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
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| project.run_header_phases()));
        let actual = match result {
            Ok(a) => a,
            Err(e) => {
                failed += 1;
                let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                report.push_str(&format!("PANIC {}: {msg}\n", path.display()));
                continue;
            }
        };
        run += 1;
        let relevant = |n: &str| FACTORIES.contains(&n) && !disabled.iter().any(|d| d == n);
        let expected: Vec<&Diag> = case
            .expected
            .iter()
            .filter(|d| relevant(&d.name))
            .filter(|d| {
                let fid = file_order.iter().position(|f| *f == d.file).unwrap();
                is_header_position(&project.trees[fid], d.start, d.end)
            })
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
