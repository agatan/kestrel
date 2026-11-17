//! End-to-end conformance of resolution (header phases, STATUS, IMPLICIT_TYPES, BODY_RESOLVE)
//! against compiler/testData/diagnostics/{tests,testsWithStdLib} of the Kotlin checkout
//! (`KOTLIN_REPO`, default: the vendored copy in `third_party/kotlin`), with kotlin-stdlib from
//! the Gradle cache and the JDK runtime image (`JAVA_HOME`).
//!
//! Scored: the diagnostics produced by resolution/inference ([`FACTORIES`]), in all positions.
//! Excluded from scoring: every other factory — those are reported by checkers
//! (compiler/fir/checkers), which are not ported. Reports precision and recall per factory and
//! the mismatches (`FP`/`FN` lines) to `$KTRS_CONFORMANCE_OUT` when set.
//! `KTRS_CONFORMANCE_FILTER` restricts the run to test paths containing it,
//! `KTRS_CONFORMANCE_EXCLUDE` (comma-separated) drops test paths containing any part;
//! `KTRS_CONFORMANCE_DUMP` prints every reported diagnostic (all factories, with arguments),
//! `KTRS_CONFORMANCE_TRACE` each case before resolving it.
//!
//! Cases run in child processes (`ktrs_conformance::shard`: `KTRS_CONFORMANCE_CHUNK` cases per
//! child, `KTRS_CONFORMANCE_JOBS` children at once); a crashing case fails only its chunk.
//! `// LANGUAGE` directives are applied on top of the latest-language-version configuration;
//! cases toggling features resolution does not model are skipped. `KTRS_CONFORMANCE_LV=stable`
//! runs the default configuration instead (`LanguageVersion.LATEST_STABLE`, 2.4, against the
//! base expectations): the one kotlinc 2.4 users compile with.
//!
//! `scripts/heavy.sh cargo test --release -p ktrs_resolve --test conformance_body -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ktrs_conformance::shard::Outcome;
use ktrs_conformance::{parse_test, Diag, TestCase};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::typesystem::LanguageFeature;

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
    "UNSAFE_CALLABLE_REFERENCE",
    "UNSAFE_IMPLICIT_INVOKE_CALL",
    "UNSAFE_INFIX_CALL",
    "UNSAFE_OPERATOR_CALL",
    "INVISIBLE_MEMBER",
    "FUNCTION_EXPECTED",
    "NEW_INFERENCE_NO_INFORMATION_FOR_PARAMETER",
    "CANNOT_INFER_PARAMETER_TYPE",
    "CANNOT_INFER_VALUE_PARAMETER_TYPE",
    "CANNOT_INFER_IT_PARAMETER_TYPE",
    "EXPECTED_PARAMETER_TYPE_MISMATCH",
    "TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR",
    "INFERRED_TYPE_VARIABLE_INTO_EMPTY_INTERSECTION_ERROR",
    "INFERRED_TYPE_VARIABLE_INTO_EMPTY_INTERSECTION_WARNING",
    "INFERRED_TYPE_VARIABLE_INTO_POSSIBLE_EMPTY_INTERSECTION",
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
    "NO_TYPE_ARGUMENTS_ON_RHS",
];

fn kotlin_repo() -> PathBuf {
    std::env::var_os("KOTLIN_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/kotlin"))
}

/// The test configuration modeled: the latest-language-version runners (default) or the
/// default runners (`KTRS_CONFORMANCE_LV=stable`).
#[derive(Clone, Copy, PartialEq)]
enum Configuration {
    LatestLv,
    Stable,
}

fn configuration() -> Configuration {
    match std::env::var("KTRS_CONFORMANCE_LV").as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("latest") => Configuration::LatestLv,
        Ok("stable") => Configuration::Stable,
        other => panic!("KTRS_CONFORMANCE_LV must be `latest` or `stable`, got {other:?}"),
    }
}

fn collect(dir: &Path, config: Configuration, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, config, out);
        } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if !name.ends_with(".kt") {
                continue;
            }
            let stem = &name[..name.len() - 3];
            if stem.contains('.') {
                // `.fir.kt`, `.ll.kt`, `.reversed.kt`, ... are variants of a base test.
                continue;
            }
            // The expectations of the latest-language-version configuration
            // ([`latest_lv_settings`]) differ from the base ones only in `.latestLV.kt` files.
            let latest = p.with_file_name(format!("{stem}.latestLV.kt"));
            let fir = p.with_file_name(format!("{stem}.fir.kt"));
            out.push(if latest.exists() && config == Configuration::LatestLv {
                latest
            } else if fir.exists() {
                fir
            } else {
                p
            });
        }
    }
}

struct UpstreamFeature {
    /// `sinceVersion` (major, minor), `None` for features enabled only explicitly.
    since: Option<(u8, u8)>,
    enabled_in_latest_lv_tests: bool,
}

/// `LanguageVersion.LATEST_STABLE` of the vendored test data's compiler.
const LATEST_STABLE: (u8, u8) = (2, 4);

impl UpstreamFeature {
    fn enabled_by_default(&self, config: Configuration) -> bool {
        match config {
            // Every version is at most the latest one.
            Configuration::LatestLv => self.since.is_some() || self.enabled_in_latest_lv_tests,
            Configuration::Stable => self.since.is_some_and(|v| v <= LATEST_STABLE),
        }
    }
}

/// `LanguageFeature` entries of the Kotlin checkout
/// (core/language.version-settings/.../LanguageVersionSettings.kt) by name.
fn upstream_features(repo: &Path) -> BTreeMap<String, UpstreamFeature> {
    let path = repo.join(
        "core/language.version-settings/src/org/jetbrains/kotlin/config/LanguageVersionSettings.kt",
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let start = text
        .find("enum class LanguageFeature(")
        .expect("LanguageFeature enum");
    let end = start
        + text[start..]
            .find("enum class LanguageVersion(")
            .expect("LanguageVersion enum");
    let mut out = BTreeMap::new();
    for line in text[start..end].lines() {
        let Some(rest) = line.strip_prefix("    ") else {
            continue;
        };
        let Some(paren) = rest.find('(') else {
            continue;
        };
        let name = &rest[..paren];
        if !name.starts_with(|c: char| c.is_ascii_uppercase())
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            continue;
        }
        let args = &rest[paren + 1..];
        let since = args
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches("sinceVersion = ");
        let version = since.strip_prefix("KOTLIN_").map(|v| {
            let (major, minor) = v.split_once('_').unwrap_or_else(|| panic!("{name}: sinceVersion {since:?}"));
            (major.parse().expect("major version"), minor.parse().expect("minor version"))
        });
        assert!(
            version.is_some() || since == "null",
            "{name}: unexpected sinceVersion {since:?}"
        );
        out.insert(
            name.to_string(),
            UpstreamFeature {
                since: version,
                enabled_in_latest_lv_tests: args.contains("enabledInLatestLVTests = true"),
            },
        );
    }
    out
}

/// The language settings of the latest-language-version diagnostic test runners: the latest
/// language version (`LanguageVersion.entries.last()`) with the `enabledInLatestLVTests`
/// features. Tests whose expectations differ in this configuration have a `.latestLV.kt` variant
/// (`LATEST_LV_DIFFERENCE`), which [`collect`] picks.
fn latest_lv_settings(features: &BTreeMap<String, UpstreamFeature>) -> LanguageVersionSettings {
    LanguageVersionSettings {
        language_version: ktrs_sema::typesystem::LanguageVersion::LATEST,
        explicit_features: features
            .iter()
            .filter(|(_, f)| f.enabled_in_latest_lv_tests)
            .map(|(name, _)| (name.clone(), true))
            .collect(),
        ..LanguageVersionSettings::default()
    }
}

/// Applies `// LANGUAGE: +A -B` on top of `settings`. A toggle that changes the state of a
/// feature resolution does not model (not a [`LanguageFeature`]) cannot be reproduced: `Err`.
fn apply_language_directive(
    settings: &mut LanguageVersionSettings,
    directive: &str,
    features: &BTreeMap<String, UpstreamFeature>,
    config: Configuration,
) -> Result<(), &'static str> {
    for token in directive
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
    {
        let (on, name) = match token.split_at(1) {
            ("+", n) => (true, n),
            ("-", n) => (false, n),
            _ => return Err("malformed LANGUAGE directive"),
        };
        let Some(f) = features.get(name) else {
            return Err("unknown language feature");
        };
        let default = f.enabled_by_default(config);
        if on != default
            && !LanguageFeature::ALL
                .iter()
                .any(|f| format!("{f:?}") == name)
        {
            return Err("unmodeled language feature");
        }
        settings.explicit_features.insert(name.to_string(), on);
    }
    Ok(())
}

fn skip(case: &TestCase) -> Option<&'static str> {
    if case.files.iter().any(|f| !f.name.ends_with(".kt") && !f.name.ends_with(".java")) {
        return Some("non-Kotlin files");
    }
    for (d, v) in &case.directives {
        match d.as_str() {
            "TARGET_BACKEND" | "TARGET_PLATFORM" if !v.contains("JVM") => {
                return Some("non-JVM target")
            }
            // `LANGUAGE` is applied by the runner; `LANGUAGE_FEATURE_TOGGLED` only adds a run with
            // the feature toggled (the expectations are those of the base configuration).
            "API_VERSION" | "LANGUAGE_VERSION" => return Some("language version"),
            "FIR_DISABLE_LAZY_RESOLVE_CHECKS"
            | "IGNORE_FIR"
            | "IGNORE_K2"
            | "ALLOW_KOTLIN_PACKAGE"
            | "STDLIB_COMPILATION" => return Some("special mode"),
            "MODULE" => {}
            _ => {}
        }
    }
    // Declarations newer than the kotlin-stdlib of the Gradle cache / unported features
    // (`IntroducedAt` is stable since 2.5; the 2.4 stdlib requires ExperimentalVersionOverloading).
    if case.files.iter().any(|f| {
        ["RichError", "WillBecomeValue", "KotlinActual", "IntroducedAt"]
            .iter()
            .any(|n| f.text.contains(n))
    }) {
        return Some("newer stdlib or unported feature");
    }
    None
}

struct Runner {
    root: PathBuf,
    classpath: Vec<PathBuf>,
    features: BTreeMap<String, UpstreamFeature>,
    config: Configuration,
    dump: bool,
    trace: bool,
}

impl Runner {
    fn new() -> Option<Runner> {
        let Some(stdlib) = stdlib_jar() else {
            eprintln!("skip: kotlin-stdlib missing");
            return None;
        };
        let mut classpath = vec![stdlib];
        if let Some(home) = std::env::var_os("JAVA_HOME") {
            let modules = PathBuf::from(home).join("lib/modules");
            if modules.exists() {
                classpath.push(modules);
            }
        }
        match ktrs_resolve::harness::upstream_test_libraries() {
            Ok(libraries) => classpath.extend(libraries),
            Err(jar) => {
                eprintln!("skip: {jar} missing (scripts/ci/fetch_test_jars.sh)");
                return None;
            }
        }
        Some(Runner {
            root: kotlin_repo().join("compiler/testData/diagnostics"),
            classpath,
            features: upstream_features(&kotlin_repo()),
            config: configuration(),
            dump: std::env::var_os("KTRS_CONFORMANCE_DUMP").is_some(),
            trace: std::env::var_os("KTRS_CONFORMANCE_TRACE").is_some(),
        })
    }

    /// The test files (sorted; `KTRS_CONFORMANCE_FILTER` / `KTRS_CONFORMANCE_EXCLUDE` applied).
    fn files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        collect(&self.root.join("tests"), self.config, &mut files);
        collect(&self.root.join("testsWithStdLib"), self.config, &mut files);
        if let Ok(filter) = std::env::var("KTRS_CONFORMANCE_FILTER") {
            files.retain(|p| p.to_string_lossy().contains(&filter));
        }
        if let Ok(exclude) = std::env::var("KTRS_CONFORMANCE_EXCLUDE") {
            files.retain(|p| !exclude.split(',').any(|x| p.to_string_lossy().contains(x)));
        }
        files
    }

    fn run_case(&self, path: &Path, out: &mut Outcome) {
        let root = &self.root;
        let classpath = &self.classpath;
        let dump = self.dump;
        if self.trace {
            eprintln!("CASE {}", path.display());
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return out.skip("unreadable");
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
            return out.skip("multiplatform");
        }
        let name = path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace(".fir.kt", ".kt")
            .replace(".latestLV.kt", ".kt");
        let Ok(case) = parse_test(&text, &name) else {
            return out.skip("markup");
        };
        let mut language = match self.config {
            Configuration::LatestLv => latest_lv_settings(&self.features),
            Configuration::Stable => LanguageVersionSettings {
                language_version: ktrs_sema::typesystem::LanguageVersion { major: LATEST_STABLE.0, minor: LATEST_STABLE.1 },
                ..LanguageVersionSettings::default()
            },
        };
        let accepted = match skip(&case) {
            Some(r) => Err(r),
            None => case
                .directives
                .iter()
                .filter(|(d, _)| d == "LANGUAGE")
                .try_for_each(|(_, v)| apply_language_directive(&mut language, v, &self.features, self.config)),
        };
        if let Err(reason) = accepted {
            return out.skip(reason);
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
                language: language.clone(),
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
                    // Java sources get no `FileId`.
                    if !f.name.ends_with(".java") {
                        file_order.push(fi);
                    }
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
                    // After the Kotlin files of the first module (FileIds are assigned in module order).
                    let kotlin_files = modules[0].files.iter().filter(|(n, _)| !n.ends_with(".java")).count();
                    file_order.insert(kotlin_files, usize::MAX);
                    modules[0].files.push((f.to_string(), text));
                }
            }
        }
        let project = build(&modules, classpath);
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| project.resolve_all()));
        let resolved = match result {
            Ok(a) => a,
            Err(e) => {
                out.failed += 1;
                let msg = e
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                out.report
                    .push_str(&format!("PANIC {}: {msg}\n", path.display()));
                return;
            }
        };
        out.run += 1;
        // Files whose resolution panicked (caught per file by the pipeline).
        for (_, msg) in &resolved.internal_errors {
            let first = msg.lines().next().unwrap_or_default();
            out.report.push_str(&format!("INTERNAL {}: {first}\n", path.display()));
        }
        // Scored as kotlinc reports them: after effective severities and `@Suppress`.
        let settings = ktrs_resolve::checkers::factory::DiagnosticSettings::default();
        let file_ids: Vec<ktrs_sema::hir::FileId> = (0..resolved.trees.len() as u32).map(ktrs_sema::hir::FileId::new).collect();
        let trees = &resolved.trees;
        let finished = ktrs_resolve::checkers::finish_files(
            resolved.phase,
            &|f: ktrs_sema::hir::FileId| &trees[f.idx()],
            &file_ids,
            &|_| &settings,
            resolved.diagnostics.iter().map(|(d, _)| d.clone()).collect(),
        );
        let actual: Vec<(ktrs_resolve::diagnostics::Diagnostic, Option<(u32, u32)>)> = finished
            .into_iter()
            .map(|d| {
                let range = d.range(&trees[d.file.idx()]);
                (d, range)
            })
            .collect();
        let actual = &actual;
        if dump {
            eprintln!("CASE {}", path.display());
            for (d, r) in actual {
                let fi = file_order[d.file.idx()];
                let text = r.map(|(s, e)| {
                    if fi == usize::MAX {
                        String::new()
                    } else {
                        case.files[fi].text[s as usize..e as usize].to_string()
                    }
                });
                eprintln!(
                    "  {} {:?} file {fi} {r:?} `{}`",
                    d.factory,
                    d.args,
                    text.unwrap_or_default()
                );
            }
        }
        let relevant = |n: &str| FACTORIES.contains(&n) && !disabled.iter().any(|d| d == n);
        let expected: Vec<&Diag> = case.expected.iter().filter(|d| relevant(&d.name) && !case.files[d.file].name.ends_with(".java")).collect();
        let actual: Vec<(usize, u32, u32, &'static str)> = actual
            .iter()
            .filter(|(d, _)| relevant(d.factory))
            .filter(|(d, _)| file_order[d.file.idx()] != usize::MAX)
            .filter_map(|(d, r)| r.map(|(s, e)| (file_order[d.file.idx()], s, e, d.factory)))
            .collect();
        for f in FACTORIES {
            let e: Vec<_> = expected
                .iter()
                .filter(|d| d.name == *f)
                .map(|d| (d.file, d.start, d.end))
                .collect();
            let a: Vec<_> = actual
                .iter()
                .filter(|d| d.3 == *f)
                .map(|d| (d.0, d.1, d.2))
                .collect();
            let m = a.iter().filter(|x| e.contains(x)).count();
            let st = out.stats.entry(f.to_string()).or_default();
            st.expected += e.len();
            st.actual += a.len();
            st.matched += m;
            for x in a.iter().filter(|x| !e.contains(x)) {
                let t = &case.files[x.0].text;
                out.report.push_str(&format!(
                    "FP {f} {}:{} `{}`\n",
                    path.display(),
                    x.1,
                    &t[x.1 as usize..x.2 as usize]
                ));
            }
            for x in e.iter().filter(|x| !a.contains(x)) {
                let t = &case.files[x.0].text;
                out.report.push_str(&format!(
                    "FN {f} {}:{} `{}`\n",
                    path.display(),
                    x.1,
                    &t[x.1 as usize..x.2 as usize]
                ));
            }
        }
    }
}

#[test]
#[ignore]
fn body_diagnostics_conformance() {
    // Header phases and contract resolution recurse on the calling thread (body resolution runs
    // on its own big-stack threads).
    std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(run_conformance)
        .expect("spawn")
        .join()
        .expect("conformance run");
}

fn run_conformance() {
    let Some(runner) = Runner::new() else { return };
    let files = runner.files();
    let total =
        ktrs_conformance::shard::drive("body_diagnostics_conformance", files.len(), |range| {
            let mut out = Outcome::default();
            for path in &files[range] {
                runner.run_case(path, &mut out);
            }
            out
        });
    let Some(total) = total else { return };
    total.print();
    if let Some(out) = std::env::var_os("KTRS_CONFORMANCE_OUT") {
        std::fs::write(out, &total.report).expect("write report");
    }
}
