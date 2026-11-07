//! Conformance of the checkers (compiler/fir/checkers) against
//! compiler/testData/diagnostics/{tests,testsWithStdLib} of the Kotlin checkout (`KOTLIN_REPO`,
//! default `~/repos/src/github.com/JetBrains/kotlin`): every case is resolved through BODY_RESOLVE
//! and checked; the factories of ported checkers ([`FACTORIES`]) are scored in all positions.
//! Reports precision and recall per factory and the mismatches (`FP`/`FN` lines) to
//! `$KTRS_CONFORMANCE_OUT` when set; `KTRS_CONFORMANCE_FILTER` restricts the run to test paths
//! containing it, `KTRS_CONFORMANCE_SHARD=i/n` to a shard of the cases.
//!
//! `cargo test --release -p ktrs_resolve --test conformance_checkers -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rayon::prelude::*;

use ktrs_conformance::{parse_test, Diag, TestCase};
use ktrs_resolve::checkers::check_files;
use ktrs_resolve::checkers::factory::DiagnosticSettings;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// Factories reported by the ported checkers.
const FACTORIES: &[&str] = &[
    "WRONG_ANNOTATION_TARGET",
    "EXPOSED_FUNCTION_RETURN_TYPE",
    "EXPOSED_PARAMETER_TYPE",
    "EXPOSED_PROPERTY_TYPE",
    "EXPOSED_PROPERTY_TYPE_IN_CONSTRUCTOR_ERROR",
    "EXPOSED_RECEIVER_TYPE",
    "EXPOSED_SUPER_CLASS",
    "EXPOSED_SUPER_INTERFACE",
    "EXPOSED_TYPEALIAS_EXPANDED_TYPE",
    "EXPOSED_TYPE_PARAMETER_BOUND",
    "EXPOSED_TYPE_PARAMETER_BOUND_DEPRECATION_WARNING",
    // FirModifierChecker
    "REPEATED_MODIFIER",
    "REDUNDANT_MODIFIER",
    "INCOMPATIBLE_MODIFIERS",
    "WRONG_MODIFIER_TARGET",
    "WRONG_MODIFIER_CONTAINING_DECLARATION",
    "REDUNDANT_MODIFIER_FOR_TARGET",
    "DEPRECATED_MODIFIER_FOR_TARGET",
    // type ref checkers
    "REDUNDANT_NULLABLE",
    "PLATFORM_CLASS_MAPPED_TO_KOTLIN",
    // FirTypeParameterBoundsChecker
    "FINAL_UPPER_BOUND",
    // FirCastOperatorsChecker
    "USELESS_CAST",
    "CAST_NEVER_SUCCEEDS",
    "USELESS_IS_CHECK",
    "IMPOSSIBLE_IS_CHECK_ERROR",
    "IMPOSSIBLE_IS_CHECK_WARNING",
    "UNCHECKED_CAST",
    "CANNOT_CHECK_FOR_ERASED",
    "SAFE_CAST_RELYING_ON_NULL",
    "UNSAFE_CAST_RELYING_ON_NULL",
    "NUMERIC_CAST_NEVER_SUCCEEDS_BUT_CAN_BE_REPLACED_WITH_TO_CALL",
    "INTEGER_LITERAL_CAST_INSTEAD_OF_TO_CALL",
    // FirEqualityCompatibilityChecker
    "SENSELESS_COMPARISON",
    "SENSELESS_NULL_IN_WHEN",
    "EQUALITY_NOT_APPLICABLE",
    "EQUALITY_NOT_APPLICABLE_WARNING",
    "INCOMPATIBLE_TYPES",
    "INCOMPATIBLE_TYPES_WARNING",
    "INCOMPATIBLE_ENUM_COMPARISON",
    "INCOMPATIBLE_ENUM_COMPARISON_ERROR",
    "FORBIDDEN_IDENTITY_EQUALS",
    "FORBIDDEN_IDENTITY_EQUALS_WARNING",
    "DEPRECATED_IDENTITY_EQUALS",
    "IMPLICIT_BOXING_IN_IDENTITY_EQUALS",
    // nullability
    "UNNECESSARY_SAFE_CALL",
    "UNEXPECTED_SAFE_CALL",
    "UNNECESSARY_NOT_NULL_ASSERTION",
    "NOT_NULL_ASSERTION_ON_LAMBDA_EXPRESSION",
    "NOT_NULL_ASSERTION_ON_CALLABLE_REFERENCE",
    "USELESS_ELVIS",
    "USELESS_ELVIS_LEFT_IS_NULL",
    "USELESS_ELVIS_RIGHT_IS_NULL",
    // suppression
    "ERROR_SUPPRESSION",
    // FirExhaustiveWhenChecker
    "NO_ELSE_IN_WHEN",
    "INVALID_IF_AS_EXPRESSION",
    "ELSE_MISPLACED_IN_WHEN",
    "REDUNDANT_ELSE_IN_WHEN",
    // type mismatches
    "INITIALIZER_TYPE_MISMATCH",
    "RETURN_TYPE_MISMATCH",
    "ASSIGNMENT_TYPE_MISMATCH",
    "NULL_FOR_NONNULL_TYPE",
    "RESULT_TYPE_MISMATCH",
    "SETTER_PROJECTED_OUT",
    // FirConflictsDeclarationChecker
    "CONFLICTING_OVERLOADS",
    "REDECLARATION",
    "CLASSIFIER_REDECLARATION",
    // FirOverrideChecker
    "NOTHING_TO_OVERRIDE",
    "OVERRIDING_FINAL_MEMBER",
    "VIRTUAL_MEMBER_HIDDEN",
    "VAR_OVERRIDDEN_BY_VAL",
    "CANNOT_WEAKEN_ACCESS_PRIVILEGE",
    "CANNOT_CHANGE_ACCESS_PRIVILEGE",
    "RETURN_TYPE_MISMATCH_ON_OVERRIDE",
    "PROPERTY_TYPE_MISMATCH_ON_OVERRIDE",
    "VAR_TYPE_MISMATCH_ON_OVERRIDE",
    "DEFAULT_VALUE_NOT_ALLOWED_IN_OVERRIDE",
    "NON_SUSPEND_OVERRIDDEN_BY_SUSPEND",
    "SUSPEND_OVERRIDDEN_BY_NON_SUSPEND",
    "PARAMETER_NAME_CHANGED_ON_OVERRIDE",
    "REDUNDANT_CALL_OF_CONVERSION_METHOD",
    "DATA_CLASS_INVISIBLE_COPY_USAGE_WARNING",
    "DATA_CLASS_INVISIBLE_COPY_USAGE_ERROR",
    "UPPER_BOUND_VIOLATED",
    "UPPER_BOUND_VIOLATED_IN_TYPE_OPERATOR_OR_PARAMETER_BOUNDS_WARNING",
    "UPPER_BOUND_VIOLATED_IN_TYPE_OPERATOR_OR_PARAMETER_BOUNDS_ERROR",
    "TYPE_MISMATCH_BASED_ON_JAVA_ANNOTATIONS",
    "DEPRECATION",
    "DEPRECATION_ERROR",
    "OPT_IN_USAGE",
    "OPT_IN_USAGE_ERROR",
    "CONST_VAL_NOT_TOP_LEVEL_OR_OBJECT",
    "CONST_VAL_WITH_GETTER",
    "CONST_VAL_WITH_DELEGATE",
    "CONST_VAL_WITHOUT_INITIALIZER",
    "TYPE_CANT_BE_USED_FOR_CONST_VAL",
    "CONST_VAL_WITH_NON_CONST_INITIALIZER",
    "ABSTRACT_MEMBER_NOT_IMPLEMENTED",
    "ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED",
    "ABSTRACT_MEMBER_NOT_IMPLEMENTED_BY_ENUM_ENTRY",
    "MANY_IMPL_MEMBER_NOT_IMPLEMENTED",
    "MANY_INTERFACES_MEMBER_NOT_IMPLEMENTED",
];

fn kotlin_repo() -> PathBuf {
    std::env::var_os("KOTLIN_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(&std::env::var_os("HOME").expect("HOME"))
                .join("repos/src/github.com/JetBrains/kotlin")
        })
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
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
            "TARGET_BACKEND" | "TARGET_PLATFORM" if !v.contains("JVM") => {
                return Some("non-JVM target")
            }
            "LANGUAGE" | "API_VERSION" | "LANGUAGE_VERSION" | "LANGUAGE_FEATURE_TOGGLED" => {
                return Some("language settings")
            }
            "FIR_DISABLE_LAZY_RESOLVE_CHECKS"
            | "IGNORE_FIR"
            | "IGNORE_K2"
            | "ALLOW_KOTLIN_PACKAGE"
            | "STDLIB_COMPILATION" => return Some("special mode"),
            "MODULE" => {}
            _ => {}
        }
    }
    // Declarations newer than the kotlin-stdlib of the Gradle cache / unported features.
    if case.files.iter().any(|f| {
        ["RichError", "WillBecomeValue", "KotlinActual"]
            .iter()
            .any(|n| f.text.contains(n))
    }) {
        return Some("newer stdlib or unported feature");
    }
    None
}

/// The default language version (that of the ported compiler).
fn language_settings() -> LanguageVersionSettings {
    LanguageVersionSettings::default()
}

#[derive(Default)]
struct Stats {
    expected: usize,
    actual: usize,
    matched: usize,
}

#[test]
#[ignore]
fn checkers_conformance() {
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
    // `KTRS_CONFORMANCE_SHARD=i/n`: every n-th case starting at i (resolved projects are leaked,
    // so a full run is split over processes to bound memory).
    if let Ok(shard) = std::env::var("KTRS_CONFORMANCE_SHARD") {
        let (i, n) = shard.split_once('/').expect("KTRS_CONFORMANCE_SHARD=i/n");
        let (i, n): (usize, usize) = (i.parse().expect("shard index"), n.parse().expect("shard count"));
        files = files.into_iter().enumerate().filter(|(k, _)| k % n == i).map(|(_, p)| p).collect();
    }
    let stats: Mutex<BTreeMap<&str, Stats>> = Mutex::new(BTreeMap::new());
    let report = Mutex::new(String::new());
    let counts = Mutex::new((0usize, 0usize, 0usize));
    let settings = DiagnosticSettings::default();
    // Each case's body resolution builds its own thread pool: bound the number of cases resolved
    // at once.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        // The checkers recurse over deep expressions like body resolution does.
        .stack_size(256 << 20)
        .build()
        .expect("thread pool");
    pool.install(|| {
        files.par_iter().for_each(|path| {
            let Some(c) = run_case(path, &root, &classpath, &settings) else {
                counts.lock().unwrap().1 += 1;
                return;
            };
            match c {
                Err(msg) => {
                    counts.lock().unwrap().2 += 1;
                    report
                        .lock()
                        .unwrap()
                        .push_str(&format!("PANIC {}: {msg}\n", path.display()));
                }
                Ok((case, actual, disabled)) => {
                    counts.lock().unwrap().0 += 1;
                    let relevant =
                        |n: &str| FACTORIES.contains(&n) && !disabled.iter().any(|d| d == n);
                    let expected: Vec<&Diag> =
                        case.expected.iter().filter(|d| relevant(&d.name)).collect();
                    let mut st = stats.lock().unwrap();
                    let mut rep = String::new();
                    for f in FACTORIES {
                        let e: Vec<_> = expected
                            .iter()
                            .filter(|d| d.name == *f)
                            .map(|d| (d.file, d.start, d.end))
                            .collect();
                        let a: Vec<_> = actual
                            .iter()
                            .filter(|d| d.3 == *f && relevant(d.3))
                            .map(|d| (d.0, d.1, d.2))
                            .collect();
                        let m = a.iter().filter(|x| e.contains(x)).count();
                        let s = st.entry(f).or_default();
                        s.expected += e.len();
                        s.actual += a.len();
                        s.matched += m;
                        for x in a.iter().filter(|x| !e.contains(x)) {
                            let t = &case.files[x.0].text;
                            rep.push_str(&format!(
                                "FP {f} {}:{} `{}`\n",
                                path.display(),
                                x.1,
                                &t[x.1 as usize..x.2 as usize]
                            ));
                        }
                        for x in e.iter().filter(|x| !a.contains(x)) {
                            let t = &case.files[x.0].text;
                            rep.push_str(&format!(
                                "FN {f} {}:{} `{}`\n",
                                path.display(),
                                x.1,
                                &t[x.1 as usize..x.2 as usize]
                            ));
                        }
                    }
                    report.lock().unwrap().push_str(&rep);
                }
            }
        });
    });
    let (run, skipped, failed) = *counts.lock().unwrap();
    println!("tests run {run}, skipped {skipped}, panicked {failed}");
    let (mut te, mut ta, mut tm) = (0, 0, 0);
    for (f, s) in stats.lock().unwrap().iter() {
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
        let mut lines: Vec<String> = report
            .into_inner()
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        lines.sort();
        std::fs::write(out, lines.join("\n")).expect("write report");
    }
}

type Actual = Vec<(usize, u32, u32, &'static str)>;

/// Resolves and checks one test case: `None` when skipped, `Err` on a panic.
fn run_case(
    path: &Path,
    root: &Path,
    classpath: &[PathBuf],
    settings: &DiagnosticSettings,
) -> Option<Result<(TestCase, Actual, Vec<String>), String>> {
    if std::env::var_os("KTRS_CONFORMANCE_TRACE").is_some() {
        eprintln!("CASE {}", path.display());
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return None;
    };
    // The test framework also accepts directives without a space after `//`.
    let text = text
        .replace("\n//FILE:", "\n// FILE:")
        .replace("\n//MODULE:", "\n// MODULE:");
    let depends_on = text
        .lines()
        .any(|l| l.starts_with("// MODULE:") && l.matches('(').count() >= 3);
    if path.components().any(|c| c.as_os_str() == "multiplatform")
        || text.contains("-common")
        || depends_on
    {
        return None;
    }
    let name = path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .replace(".fir.kt", ".kt");
    let Ok(case) = parse_test(&text, &name) else {
        return None;
    };
    if skip(&case).is_some() {
        return None;
    }
    let disabled: Vec<String> = case
        .directive("DIAGNOSTICS")
        .map(|v| {
            v.split_whitespace()
                .filter_map(|t| t.strip_prefix('-').map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    // Modules.
    let module_names: Vec<String> = if case.modules.is_empty() {
        vec!["main".into()]
    } else {
        case.modules.iter().map(|m| m.name.clone()).collect()
    };
    let mut modules: Vec<MemoryModule> = module_names
        .iter()
        .map(|n| MemoryModule {
            name: n.clone(),
            files: Vec::new(),
            dependencies: Vec::new(),
            friends: Vec::new(),
            language: language_settings(),
        })
        .collect();
    // `// MODULE: name(dependencies)(friends)(dependsOn)`.
    for line in text.lines() {
        let Some(spec) = line.strip_prefix("// MODULE:") else {
            continue;
        };
        let spec = spec.trim();
        let name = spec
            .split(|c: char| c == '(' || c.is_whitespace())
            .next()
            .unwrap_or("");
        let Some(i) = module_names.iter().position(|n| n == name) else {
            continue;
        };
        let groups: Vec<Vec<usize>> = spec[name.len()..]
            .split(')')
            .filter_map(|g| g.trim().strip_prefix('('))
            .map(|g| {
                g.split(',')
                    .map(str::trim)
                    .filter_map(|d| module_names.iter().position(|n| n == d))
                    .collect()
            })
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
        (
            "CHECK_TYPE_WITH_EXACT",
            &["types/checkTypeWithExact.kt"][..],
        ),
        (
            "WITH_COROUTINES",
            &[
                "coroutines/CoroutineHelpers.kt",
                "coroutines/CoroutineUtil.kt",
            ][..],
        ),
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
    let project = build(&modules, classpath);
    // `// OPT_IN: a.B, c.D` (the `-opt-in` compiler argument).
    let mut case_settings = settings.clone();
    if let Some(v) = case.directive("OPT_IN") {
        case_settings.opt_in.extend(v.split(',').map(|m| m.trim().to_string()).filter(|m| !m.is_empty()));
    }
    let settings = &case_settings;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let resolved = project.resolve_all();
        let file_ids: Vec<FileId> = (0..resolved.trees.len() as u32).map(FileId).collect();
        let trees = &resolved.trees;
        let all = resolved
            .diagnostics
            .iter()
            .map(|(d, _)| d.clone())
            .collect();
        let checked = check_files(
            resolved.phase,
            &|f: FileId| &trees[f.idx()],
            &file_ids,
            &|_| settings,
            all,
        );
        checked
            .into_iter()
            .filter(|d| file_order[d.file.idx()] != usize::MAX)
            .filter_map(|d| {
                d.range(&trees[d.file.idx()])
                    .map(|(s, e)| (file_order[d.file.idx()], s, e, d.factory))
            })
            .collect::<Actual>()
    }));
    Some(match result {
        Ok(actual) => Ok((case, actual, disabled)),
        Err(e) => Err(e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default()),
    })
}
