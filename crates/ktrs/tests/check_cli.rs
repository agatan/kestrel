//! `ktrs check` as a process, on small projects whose model (`build/ktrs/model.json`) is written
//! here instead of exported by Gradle: `--types-only`, a detekt setup without a classpath task,
//! `--format json`, `--version` and the warnings about compiler options and plugins ktrs does
//! not implement. Run with the minimal stdlib of `third_party/kotlin_test_env` on the classpath.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

struct Project {
    dir: PathBuf,
}

/// One compilation of a project: its sources and its compiler settings.
struct Compilation<'a> {
    name: &'a str,
    sources: &'a [(&'a str, &'a str)],
    free_compiler_args: &'a [&'a str],
    plugin_classpath: &'a [&'a str],
}

fn stdlib() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/kotlin_test_env/kotlin-stdlib-jvm-minimal-for-test-2.4.21.jar")
}

/// A fresh project directory `name` with `compilations` (task `:<name>:compileKotlin`) and the
/// given detekt tasks (`{"task": ..., "classpath": [...], ...}`; `sources` is filled in with the
/// first compilation's files when absent).
fn project(name: &str, compilations: &[Compilation], detekt: Vec<Value>, files: &[(&str, &str)]) -> Project {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("check_cli").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("build/ktrs")).unwrap();
    for (path, text) in files {
        std::fs::write(dir.join(path), text).unwrap();
    }
    let mut entries = Vec::new();
    let mut first_sources = Vec::new();
    for c in compilations {
        let src = dir.join(c.name).join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mut sources = Vec::new();
        for (file, text) in c.sources {
            std::fs::write(src.join(file), text).unwrap();
            sources.push(src.join(file));
        }
        let destination = dir.join(c.name).join("build/classes");
        entries.push(json!({
            "project": format!(":{}", c.name),
            "projectDir": dir.join(c.name),
            "task": "compileKotlin",
            "sources": sources,
            "libraries": [stdlib()],
            "friendPaths": [],
            "destination": destination,
            "outputs": [destination],
            "freeCompilerArgs": c.free_compiler_args,
            "pluginClasspath": c.plugin_classpath,
        }));
        if first_sources.is_empty() {
            first_sources = sources;
        }
    }
    let detekt: Vec<Value> = detekt
        .into_iter()
        .map(|mut t| {
            let task = t.as_object_mut().unwrap();
            task.entry("project").or_insert(json!(":a"));
            task.entry("sources").or_insert(json!(first_sources));
            // Relative paths (`detekt.yml`) are of the project directory.
            if let Some(configs) = task.get_mut("config").and_then(Value::as_array_mut) {
                for c in configs {
                    *c = json!(dir.join(c.as_str().unwrap()));
                }
            }
            t
        })
        .collect();
    let model = json!({"rootDir": dir, "gradleVersion": "9.0", "compilations": entries, "detekt": detekt});
    std::fs::write(dir.join("build/ktrs/model.json"), model.to_string()).unwrap();
    Project { dir }
}

fn ktrs(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ktrs")).args(args).output().expect("run ktrs")
}

impl Project {
    fn check(&self, args: &[&str]) -> Output {
        let mut all = vec!["check", self.dir.to_str().unwrap()];
        all.extend_from_slice(args);
        ktrs(&all)
    }
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exit code")
}

const VALID: &str = "fun f(): Int = 1\n";
const TYPE_ERROR: &str = "fun f(): Int = \"x\"\n";
const DETEKT_YML: &str = "style:\n  MagicNumber:\n    active: true\n";
// (No arithmetic: a machine without a JDK cannot resolve the supertypes of `Int`.)
const MAGIC: &str = "fun g(n: Int): Int {\n    return n\n}\n\nfun f(): Int {\n    return g(42)\n}\n";

fn one(name: &'static str, text: &'static str) -> [Compilation<'static>; 1] {
    let sources: &'static [(&'static str, &'static str)] = Box::leak(Box::new([(name, text)]));
    [Compilation { name: "a", sources, free_compiler_args: &[], plugin_classpath: &[] }]
}

#[test]
fn version_is_the_cargo_version() {
    let o = ktrs(&["--version"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    assert_eq!(stdout(&o), format!("ktrs {}\n", env!("CARGO_PKG_VERSION")));
    assert_eq!(stdout(&ktrs(&["-V"])), stdout(&o));
}

#[test]
fn types_only_skips_the_lint_and_returns_kotlincs_verdict() {
    // A lint finding (MagicNumber) fails the full check, not the type check.
    let detekt = || vec![json!({"task": "detekt", "config": ["detekt.yml"], "buildUponDefaultConfig": false})];
    let p = project("types_only_lint", &one("A.kt", MAGIC), detekt(), &[("detekt.yml", DETEKT_YML)]);
    let full = p.check(&[]);
    assert_eq!(code(&full), 1, "stdout: {}\nstderr: {}", stdout(&full), stderr(&full));
    assert!(stdout(&full).contains("MagicNumber"), "{}", stdout(&full));
    for flag in ["--types-only", "--no-lint"] {
        let o = p.check(&[flag]);
        assert_eq!(code(&o), 0, "{flag}: {}", stderr(&o));
        assert!(!stdout(&o).contains("MagicNumber"));
        assert!(stderr(&o).contains("lint skipped"), "{}", stderr(&o));
    }
    // A type error still fails.
    let p = project("types_only_error", &one("A.kt", TYPE_ERROR), detekt(), &[("detekt.yml", DETEKT_YML)]);
    let o = p.check(&["--types-only"]);
    assert_eq!(code(&o), 1, "{}", stderr(&o));
    assert!(stdout(&o).starts_with("e: file://"), "{}", stdout(&o));
}

#[test]
fn types_only_does_not_read_the_lint_configuration() {
    // The lint setup is broken (a config file that does not exist): a normal check is an internal
    // error (exit 2), the type check alone does not care.
    let detekt = vec![json!({"task": "detekt", "config": ["missing.yml"]})];
    let p = project("types_only_broken_lint", &one("A.kt", VALID), detekt, &[]);
    assert_eq!(code(&p.check(&[])), 2);
    let o = p.check(&["--types-only"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
}

#[test]
fn types_only_conflicts_with_fix() {
    let p = project("types_only_fix", &one("A.kt", VALID), vec![], &[]);
    assert_eq!(code(&p.check(&["--types-only", "--fix"])), 2);
}

#[test]
fn a_plain_detekt_task_without_a_classpath_task_is_linted_untyped() {
    // Only `detekt` (no `detektMain`): used to be an internal error (exit 2).
    let detekt = vec![json!({"task": "detekt", "config": ["detekt.yml"], "buildUponDefaultConfig": false})];
    let p = project("plain_detekt", &one("A.kt", VALID), detekt.clone(), &[("detekt.yml", DETEKT_YML)]);
    let o = p.check(&[]);
    assert_eq!(code(&o), 0, "stdout: {}\nstderr: {}", stdout(&o), stderr(&o));
    assert!(stderr(&o).contains("no detekt task with a classpath"), "{}", stderr(&o));
    // ... and it still lints.
    let p = project("plain_detekt_finding", &one("A.kt", MAGIC), detekt, &[("detekt.yml", DETEKT_YML)]);
    let o = p.check(&[]);
    assert_eq!(code(&o), 1, "stdout: {}\nstderr: {}", stdout(&o), stderr(&o));
    assert!(stdout(&o).contains("MagicNumber"), "{}", stdout(&o));
}

#[test]
fn format_json_is_one_document_with_structured_diagnostics() {
    let detekt = vec![json!({"task": "detekt", "config": ["detekt.yml"], "buildUponDefaultConfig": false})];
    let sources: &'static [(&str, &str)] = &[("A.kt", "fun f(): Int = \"x\"\nfun g(n: Int): Int {\n    return n\n}\nfun h(): Int {\n    return g(42)\n}\n")];
    let compilations = [Compilation { name: "a", sources, free_compiler_args: &[], plugin_classpath: &[] }];
    let p = project("json", &compilations, detekt, &[("detekt.yml", DETEKT_YML)]);
    let o = p.check(&["--format", "json"]);
    assert_eq!(code(&o), 1, "stderr: {}", stderr(&o));
    let doc: Value = serde_json::from_str(&stdout(&o)).unwrap_or_else(|e| panic!("stdout is not one JSON document: {e}\n{}", stdout(&o)));
    assert_eq!(doc["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(doc["exitCode"], 1);
    let d = &doc["diagnostics"][0];
    assert_eq!(d["source"], "kotlinc");
    assert!(d["file"].as_str().unwrap().ends_with("a/src/A.kt"), "{d}");
    assert_eq!((d["line"].as_u64(), d["column"].as_u64()), (Some(1), Some(16)), "{d}");
    assert_eq!(d["severity"], "error");
    assert_eq!(d["failsCompilation"], true);
    assert!(!d["factory"].as_str().unwrap().is_empty() && !d["message"].as_str().unwrap().is_empty(), "{d}");
    let l = &doc["lint"][0];
    assert_eq!((l["rule"].as_str(), l["ruleSet"].as_str(), l["line"].as_u64()), (Some("MagicNumber"), Some("style"), Some(6)), "{l}");
    assert!(l["file"].as_str().unwrap().ends_with("a/src/A.kt") && l["column"].as_u64().unwrap() > 0 && !l["message"].as_str().unwrap().is_empty(), "{l}");
    assert_eq!(doc["summary"]["errors"], 1);
    assert_eq!(doc["summary"]["lintIssues"], 1);
    // The text lines of the same run are the same findings.
    let text = p.check(&[]);
    assert!(stdout(&text).contains(d["message"].as_str().unwrap()));
}

#[test]
fn format_json_of_a_clean_project_and_of_an_internal_error() {
    let p = project("json_clean", &one("A.kt", VALID), vec![], &[]);
    let o = p.check(&["--format=json"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let doc: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!((&doc["exitCode"], &doc["diagnostics"], &doc["lint"]), (&json!(0), &json!([]), &json!([])));
    // ktrs could not check: exit 2, and the stdout is still the document.
    let broken = project("json_broken", &one("A.kt", VALID), vec![json!({"task": "detekt", "config": ["missing.yml"]})], &[]);
    let o = broken.check(&["--format", "json"]);
    assert_eq!(code(&o), 2);
    let doc: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(doc["exitCode"], 2);
    assert!(stderr(&o).contains("missing.yml"), "{}", stderr(&o));
}

#[test]
fn an_unknown_format_is_a_usage_error() {
    let p = project("json_usage", &one("A.kt", VALID), vec![], &[]);
    assert_eq!(code(&p.check(&["--format", "xml"])), 2);
}

#[test]
fn ignored_compiler_arguments_and_unimplemented_plugins_are_warned_once() {
    let sources: &'static [(&str, &str)] = &[("A.kt", VALID)];
    let plugins: &'static [&str] = &["/x/kotlin-parcelize-compiler-2.4.21.jar", "/x/kotlin-compose-compiler-plugin-embeddable-2.4.21.jar", "/x/kotlin-allopen-compiler-plugin-2.4.21.jar"];
    let args: &'static [&str] = &["-Xsome-future-flag", "-Xno-param-assertions"];
    let compilations = [
        Compilation { name: "a", sources, free_compiler_args: args, plugin_classpath: plugins },
        Compilation { name: "b", sources, free_compiler_args: args, plugin_classpath: plugins },
    ];
    let p = project("warnings", &compilations, vec![], &[]);
    let o = p.check(&["--types-only"]);
    let err = stderr(&o);
    assert_eq!(code(&o), 0, "{err}");
    let lines = |prefix: &str| err.lines().filter(|l| l.starts_with(prefix)).collect::<Vec<_>>();
    let ignored = lines("warning: compiler arguments");
    assert_eq!(ignored.len(), 1, "{err}");
    assert!(ignored[0].contains("-Xsome-future-flag (2 compilations)"), "{}", ignored[0]);
    // Code generation options cannot change a diagnostic.
    assert!(!ignored[0].contains("-Xno-param-assertions"), "{}", ignored[0]);
    let plugin = lines("warning: Kotlin compiler plugins");
    assert_eq!(plugin.len(), 1, "{err}");
    assert!(plugin[0].contains("parcelize (2 compilations)") && plugin[0].contains("compose (2 compilations)"), "{}", plugin[0]);
    // all-open is emulated.
    assert!(!plugin[0].contains("all-open"), "{}", plugin[0]);
    // A project without them is quiet.
    let quiet = project("warnings_none", &one("A.kt", VALID), vec![], &[]);
    let err = stderr(&quiet.check(&["--types-only"]));
    assert!(!err.contains("compiler arguments") && !err.contains("compiler plugins"), "{err}");
}

/// The JSON document of a run whose stdout must be one.
fn document(o: &Output) -> Value {
    serde_json::from_str(&stdout(o)).unwrap_or_else(|e| panic!("stdout is not one JSON document: {e}\nstdout: {}\nstderr: {}", stdout(o), stderr(o)))
}

#[test]
fn format_json_writes_a_document_when_ktrs_cannot_start_the_check() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("check_cli").join("no_model");
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.to_str().unwrap();
    let p = project("json_conflict", &one("A.kt", VALID), vec![], &[]);
    let conflict = p.dir.to_str().unwrap();
    for args in [
        vec!["check", dir, "--format", "json"],
        vec!["check", conflict, "--format=json", "--types-only", "--fix"],
        vec!["check", conflict, "--format", "json", "--no-such-flag"],
        vec!["check", conflict, "--no-such-flag", "--format", "json"],
    ] {
        let o = ktrs(&args);
        assert_eq!(code(&o), 2, "{args:?}");
        let doc = document(&o);
        assert_eq!((&doc["exitCode"], &doc["diagnostics"], &doc["lint"]), (&json!(2), &json!([]), &json!([])), "{args:?}");
        assert!(!stderr(&o).is_empty(), "{args:?}");
    }
    // Without the format, stdout stays empty.
    assert_eq!(stdout(&ktrs(&["check", dir])), "");
}

#[test]
fn a_model_exported_without_detekt_is_only_accepted_for_a_type_check() {
    // `-Pktrs.typesOnly` exports no detekt tasks: a later full check must not pass as if linted.
    let p = project("detekt_omitted", &one("A.kt", VALID), vec![], &[]);
    let model = p.dir.join("build/ktrs/model.json");
    let mut json: Value = serde_json::from_str(&std::fs::read_to_string(&model).unwrap()).unwrap();
    json["detektOmitted"] = json!(true);
    std::fs::write(&model, json.to_string()).unwrap();
    let o = p.check(&["--types-only"]);
    assert_eq!(code(&o), 0, "{}", stderr(&o));
    let o = p.check(&[]);
    assert_eq!(code(&o), 2, "{}", stderr(&o));
    assert!(stderr(&o).contains("ktrs.typesOnly"), "{}", stderr(&o));
}

#[test]
fn a_classpath_gradle_could_not_resolve_does_not_hide_the_plain_detekt_task() {
    // detektMain's classpath failed and it does not cover B.kt: the plain task still lints it.
    let sources: &'static [(&str, &str)] = &[("A.kt", VALID), ("B.kt", "fun g(n: Int): Int {\n    return n\n}\nfun h(): Int {\n    return g(42)\n}\n")];
    let compilations = [Compilation { name: "a", sources, free_compiler_args: &[], plugin_classpath: &[] }];
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("check_cli").join("failed_classpath");
    let file = |name: &str| dir.join("a/src").join(name);
    let detekt = vec![
        json!({"task": "detekt", "config": ["detekt.yml"], "buildUponDefaultConfig": false, "sources": [file("B.kt")]}),
        json!({"task": "detektMain", "config": ["detekt.yml"], "buildUponDefaultConfig": false, "sources": [file("A.kt")], "classpath": {"error": "could not resolve"}}),
    ];
    let p = project("failed_classpath", &compilations, detekt, &[("detekt.yml", DETEKT_YML)]);
    let o = p.check(&[]);
    assert_eq!(code(&o), 1, "stdout: {}\nstderr: {}", stdout(&o), stderr(&o));
    assert!(stdout(&o).contains("B.kt:5") && stdout(&o).contains("MagicNumber"), "{}", stdout(&o));
    assert!(stderr(&o).contains("could not resolve"), "{}", stderr(&o));
}

#[test]
fn format_json_sorts_lint_issues_over_all_detekt_task_groups() {
    // Two tasks with different configurations are linted as two groups, the later file first.
    let a: &'static [(&str, &str)] = &[("A.kt", "fun a(n: Int): Int {\n    return n\n}\nfun b(): Int {\n    return a(42)\n}\n")];
    let b: &'static [(&str, &str)] = &[("B.kt", "fun g(n: Int): Int {\n    return n\n}\nfun h(): Int {\n    return g(42)\n}\n")];
    let compilations = [
        Compilation { name: "a", sources: a, free_compiler_args: &[], plugin_classpath: &[] },
        Compilation { name: "b", sources: b, free_compiler_args: &[], plugin_classpath: &[] },
    ];
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("check_cli").join("json_order");
    let detekt = vec![
        json!({"task": "detekt", "config": ["b.yml"], "buildUponDefaultConfig": false, "sources": [dir.join("b/src/B.kt")]}),
        json!({"task": "detekt", "project": ":b", "config": ["a.yml"], "buildUponDefaultConfig": false, "sources": [dir.join("a/src/A.kt")]}),
    ];
    let p = project("json_order", &compilations, detekt, &[("a.yml", DETEKT_YML), ("b.yml", DETEKT_YML)]);
    let o = p.check(&["--format", "json"]);
    assert_eq!(code(&o), 1, "{}", stderr(&o));
    let doc = document(&o);
    let files: Vec<&str> = doc["lint"].as_array().unwrap().iter().map(|l| l["file"].as_str().unwrap().rsplit('/').next().unwrap()).collect();
    assert_eq!(files, ["A.kt", "B.kt"], "{doc}");
}
