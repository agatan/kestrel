//! Project model: Kotlin compilations exported from Gradle by the `dev.ktrs` Gradle plugin (`gradle-plugin/`),
//! turned into analysis sessions.
//!
//! kotlinc sees other modules of the same build as compiled class directories on the
//! classpath. ktrs analyzes the whole project from source instead: classpath entries that are
//! an output of another compilation (`Compilation::outputs`, decided by the Gradle plugin from
//! Gradle's task model) become a source dependency on that compilation's session. They need not
//! exist. Every other entry is a binary: a jar or directory that has to exist to be read.

use std::path::{Path, PathBuf};

use rustc_hash::FxHashMap;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradleModel {
    pub root_dir: PathBuf,
    pub gradle_version: String,
    pub compilations: Vec<CompilationEntry>,
    #[serde(default)]
    pub detekt: Vec<DetektTask>,
    /// The export left the detekt tasks out (`-Pktrs.typesOnly`): `detekt` being empty does not
    /// mean the project has no detekt.
    #[serde(default)]
    pub detekt_omitted: bool,
}

/// A detekt Gradle task (`dev.detekt.gradle.Detekt`) and its inputs.
#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DetektTask {
    pub project: String,
    pub task: String,
    pub sources: Vec<PathBuf>,
    #[serde(default)]
    pub config: Vec<PathBuf>,
    pub baseline: Option<PathBuf>,
    pub build_upon_default_config: Option<bool>,
    pub all_rules: Option<bool>,
    pub auto_correct: Option<bool>,
    pub base_path: Option<PathBuf>,
    #[serde(default)]
    pub classpath: Resolved<Vec<PathBuf>>,
    /// `detektPlugins` jars (third-party rule sets ktrs cannot run).
    #[serde(default)]
    pub plugin_classpath: Resolved<Vec<PathBuf>>,
    /// The version of `detekt-cli` on the task's detekt classpath (`detektClasspath`); absent in
    /// models of older plugins and when the classpath has no `detekt-cli` jar.
    #[serde(default)]
    pub detekt_version: Option<Resolved<String>>,
}

/// A value Gradle may have failed to resolve (recorded as `{"error": "..."}`).
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum Resolved<T> {
    Ok(T),
    Failed { error: String },
}

impl<T: Default> Default for Resolved<T> {
    fn default() -> Self {
        Resolved::Ok(T::default())
    }
}

/// A compilation as exported: either complete, or the error Gradle raised while computing its
/// inputs (e.g. an unresolvable classpath).
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum CompilationEntry {
    Ok(Compilation),
    Failed(FailedCompilation),
}

#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FailedCompilation {
    pub project: String,
    pub task: String,
    pub error: String,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Compilation {
    pub project: String,
    pub project_dir: PathBuf,
    pub task: String,
    pub module_name: Option<String>,
    pub sources: Vec<PathBuf>,
    pub libraries: Vec<PathBuf>,
    pub friend_paths: Vec<PathBuf>,
    pub destination: PathBuf,
    /// The files that stand for this compilation on other compilations' classpaths: its
    /// destination and the other outputs of its source set (Java classes, resources, the source
    /// set's jar). The Gradle plugin lists them (`ClasspathArtifacts.groovy`); a model of a
    /// whole build without them is rejected (`Project::from_model`).
    #[serde(default)]
    pub outputs: Vec<PathBuf>,
    pub language_version: Option<String>,
    pub api_version: Option<String>,
    pub jvm_target: Option<String>,
    #[serde(default)]
    pub opt_in: Vec<String>,
    #[serde(default)]
    pub free_compiler_args: Vec<String>,
    #[serde(default)]
    pub java_parameters: bool,
    #[serde(default)]
    pub plugin_classpath: Vec<PathBuf>,
    #[serde(default)]
    pub plugin_options: Vec<String>,
    /// KSP output directories of the compilation's source set
    /// (`build/generated/ksp/<sourceSet>/{kotlin,java}`), exported when the project applies KSP.
    /// The compile task sees their files only after `ksp<SourceSet>Kotlin` ran, so they are
    /// listed at load time instead of being taken from `sources`.
    #[serde(default)]
    pub ksp_output_dirs: Vec<PathBuf>,
}

#[derive(Debug)]
pub struct ModelError(pub String);

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ModelError {}

impl GradleModel {
    pub fn load(path: &Path) -> Result<GradleModel, ModelError> {
        let text = std::fs::read_to_string(path).map_err(|e| ModelError(format!("{}: {e}", path.display())))?;
        serde_json::from_str(&text).map_err(|e| ModelError(format!("{}: {e}", path.display())))
    }
}

/// Severity override from `-Xwarning-level=NAME:level` / `-Werror`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarningLevel {
    Error,
    Warning,
    Disabled,
}

/// Language and diagnostic settings parsed from compiler options.
#[derive(Debug, Clone, Default)]
pub struct LanguageSettings {
    /// Explicit `languageVersion`, or the default of the compiler that compiles the module
    /// (its `major.minor`), as kotlinc uses when the option is not set.
    pub language_version: Option<String>,
    /// Version of the Kotlin compiler used by the Gradle build (from its classpath jars).
    pub compiler_version: Option<String>,
    pub api_version: Option<String>,
    pub jvm_target: Option<String>,
    pub opt_in: Vec<String>,
    pub warning_levels: FxHashMap<String, WarningLevel>,
    pub all_warnings_as_errors: bool,
    pub suppress_warnings: bool,
    /// `-Xreport-all-warnings`: warnings are reported even when the compilation has errors.
    pub report_all_warnings: bool,
    /// Features toggled by `-X` flags and `-progressive` ([`flag_language_features`]), in
    /// argument order.
    pub flag_features: Vec<(String, bool)>,
    /// `-XXLanguage:+Feature` / `-XXLanguage:-Feature` (applied after [`Self::flag_features`],
    /// as `configureLanguageFeatures`).
    pub language_features: Vec<(String, bool)>,
    pub explicit_api: Option<String>,
    /// `-Xreturn-value-checker=` (`check`, `full`, `disable`).
    pub return_value_checker: Option<String>,
    /// `-jvm-default=` (`disable`, `enable`, `no-compatibility`) or the older `-Xjvm-default=`.
    pub jvm_default: Option<String>,
    pub jsr305: Vec<String>,
    /// Arguments ktrs does not interpret (`ktrs check` warns once about the ones that can
    /// change diagnostics, see [`LanguageSettings::ignored_args`]).
    pub unknown_args: Vec<String>,
}

/// Compiler arguments that only change code generation: ignoring them cannot change a
/// diagnostic, so they are not worth a warning.
pub fn is_codegen_only_arg(arg: &str) -> bool {
    matches!(
        arg,
        "-Xheader-mode" | "-Xjvm-default=enable" | "-Xno-param-assertions" | "-Xno-call-assertions" | "-Xno-receiver-assertions" | "-Xno-source-debug-extension"
    ) || arg.starts_with("-Xbackend-threads=")
}

impl LanguageSettings {
    /// The arguments ktrs ignores although they may change kotlinc's diagnostics.
    pub fn ignored_args(&self) -> impl Iterator<Item = &str> {
        self.unknown_args.iter().map(String::as_str).filter(|a| !is_codegen_only_arg(a))
    }

    pub fn from_compilation(c: &Compilation) -> LanguageSettings {
        let compiler_version = detect_compiler_version(c);
        let default_lv = compiler_version.as_deref().and_then(|v| {
            let mut it = v.split('.');
            Some(format!("{}.{}", it.next()?, it.next()?))
        });
        let mut s = LanguageSettings {
            language_version: c.language_version.clone().or(default_lv),
            compiler_version,
            api_version: c.api_version.clone(),
            jvm_target: c.jvm_target.clone(),
            opt_in: c.opt_in.clone(),
            ..Default::default()
        };
        for arg in &c.free_compiler_args {
            if let Some(rest) = arg.strip_prefix("-Xwarning-level=") {
                if let Some((name, level)) = rest.rsplit_once(':') {
                    let l = match level {
                        "error" => WarningLevel::Error,
                        "warning" => WarningLevel::Warning,
                        "disabled" => WarningLevel::Disabled,
                        _ => {
                            s.unknown_args.push(arg.clone());
                            continue;
                        }
                    };
                    s.warning_levels.insert(name.to_owned(), l);
                    continue;
                }
            }
            if let Some(rest) = arg.strip_prefix("-opt-in=") {
                s.opt_in.extend(rest.split(',').map(str::to_owned));
            } else if let Some(rest) = arg.strip_prefix("-XXLanguage:") {
                let (on, name) = match rest.as_bytes().first() {
                    Some(b'+') => (true, &rest[1..]),
                    Some(b'-') => (false, &rest[1..]),
                    _ => (true, rest),
                };
                s.language_features.push((name.to_owned(), on));
            } else if let Some(rest) = arg.strip_prefix("-Xexplicit-api=") {
                s.explicit_api = Some(rest.to_owned());
            } else if let Some(rest) = arg.strip_prefix("-jvm-default=").or_else(|| arg.strip_prefix("-Xjvm-default=")) {
                s.jvm_default = Some(rest.to_owned());
            } else if let Some(rest) = arg.strip_prefix("-Xreturn-value-checker=") {
                s.return_value_checker = Some(rest.to_owned());
            } else if let Some(rest) = arg.strip_prefix("-Xjsr305=") {
                s.jsr305.push(rest.to_owned());
            } else if let Some(toggles) = flag_language_features(arg) {
                s.flag_features.extend(toggles);
            } else {
                match arg.as_str() {
                    "-Werror" | "-Xwarnings-as-errors" | "-Xall-warnings-as-errors" => s.all_warnings_as_errors = true,
                    "-nowarn" | "-Xsuppress-warnings" => s.suppress_warnings = true,
                    "-Xreport-all-warnings" => s.report_all_warnings = true,
                    _ => s.unknown_args.push(arg.clone()),
                }
            }
        }
        s
    }
}

/// Language feature facts of kotlinc 2.4.21, dumped by `scripts/language_features/dump.sh`.
pub const KOTLINC_LANGUAGE_FEATURES: &str = include_str!("../data/kotlinc-2.4.21-language-features.tsv");

/// The features a compiler flag toggles in kotlinc (`configureLanguageFeatures`: boolean `-X`
/// flags, `-progressive`, `-Xannotation-default-target=...`), `None` when it toggles none.
pub fn flag_language_features(arg: &str) -> Option<impl Iterator<Item = (String, bool)>> {
    let toggles = KOTLINC_LANGUAGE_FEATURES.lines().find_map(|line| {
        let rest = line.strip_prefix("flag\t")?;
        let (flag, toggles) = rest.split_once('\t').expect("flag row: flag, toggles");
        (flag == arg).then_some(toggles)
    })?;
    Some(toggles.split(' ').map(|t| match t.split_at(1) {
        ("+", name) => (name.to_owned(), true),
        ("-", name) => (name.to_owned(), false),
        _ => panic!("malformed toggle {t:?} in the kotlinc language feature dump"),
    }))
}

/// The Kotlin compiler version of a compilation: the version of the `kotlin-stdlib` jar on the
/// compiler plugin classpath (KGP puts the compiler's own stdlib there), falling back to the
/// `kotlin-stdlib` on the compile classpath.
fn detect_compiler_version(c: &Compilation) -> Option<String> {
    fn stdlib_version(paths: &[PathBuf]) -> Option<String> {
        paths.iter().find_map(|p| {
            let name = p.file_name()?.to_str()?;
            let v = name.strip_prefix("kotlin-stdlib-")?.strip_suffix(".jar")?;
            v.chars().next().filter(|ch| ch.is_ascii_digit())?;
            Some(v.to_owned())
        })
    }
    stdlib_version(&c.plugin_classpath).or_else(|| stdlib_version(&c.libraries))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionIdx(pub u32);

/// Compiler plugins whose effect on declarations ktrs emulates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KnownPlugin {
    KotlinxSerialization,
    AllOpen,
    NoArg,
    Parcelize,
    Compose,
    PowerAssert,
    Lombok,
    AssignmentPlugin,
    SamWithReceiver,
}

impl KnownPlugin {
    /// The plugin's name as kotlinc's Gradle plugin ids spell it.
    pub fn name(self) -> &'static str {
        match self {
            KnownPlugin::KotlinxSerialization => "kotlinx-serialization",
            KnownPlugin::AllOpen => "all-open",
            KnownPlugin::NoArg => "no-arg",
            KnownPlugin::Parcelize => "parcelize",
            KnownPlugin::Compose => "compose",
            KnownPlugin::PowerAssert => "power-assert",
            KnownPlugin::Lombok => "lombok",
            KnownPlugin::AssignmentPlugin => "assignment",
            KnownPlugin::SamWithReceiver => "sam-with-receiver",
        }
    }

    /// Whether ktrs emulates the plugin's effect on declarations (`ktrs_resolve::plugins`).
    /// The others are detected but not implemented: code that depends on what they generate or
    /// rewrite is checked as if the plugin were absent.
    pub fn is_emulated(self) -> bool {
        matches!(self, KnownPlugin::KotlinxSerialization | KnownPlugin::AllOpen | KnownPlugin::NoArg)
    }
}

#[derive(Debug, Clone)]
pub struct Session {
    pub idx: SessionIdx,
    /// `:project:compileKotlin`.
    pub name: String,
    pub compilation: Compilation,
    pub kotlin_sources: Vec<PathBuf>,
    pub java_sources: Vec<PathBuf>,
    /// Binary classpath (jars and class dirs not produced by this build), in order.
    pub binary_classpath: Vec<PathBuf>,
    /// Source dependencies (other compilations whose outputs are on the classpath), in
    /// classpath order.
    pub source_dependencies: Vec<SessionIdx>,
    /// Sessions whose `internal` declarations are visible (friend paths, e.g. main for test).
    pub friends: Vec<SessionIdx>,
    pub settings: LanguageSettings,
    pub plugins: Vec<KnownPlugin>,
}

pub struct Project {
    pub root_dir: PathBuf,
    pub sessions: Vec<Session>,
    /// Compilations that could not be exported; analysis results for them are missing.
    pub failed: Vec<FailedCompilation>,
}

fn detect_plugins(c: &Compilation) -> Vec<KnownPlugin> {
    let mut v = Vec::new();
    for p in &c.plugin_classpath {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let plugin = if name.starts_with("kotlin-serialization-compiler-plugin") || name.starts_with("kotlinx-serialization-compiler-plugin") {
            Some(KnownPlugin::KotlinxSerialization)
        } else if name.starts_with("kotlin-allopen-compiler-plugin") {
            Some(KnownPlugin::AllOpen)
        } else if name.starts_with("kotlin-noarg-compiler-plugin") {
            Some(KnownPlugin::NoArg)
        } else if name.starts_with("kotlin-parcelize-compiler") {
            Some(KnownPlugin::Parcelize)
        } else if name.starts_with("kotlin-compose-compiler-plugin") {
            Some(KnownPlugin::Compose)
        } else if name.starts_with("kotlin-power-assert-compiler-plugin") {
            Some(KnownPlugin::PowerAssert)
        } else if name.starts_with("kotlin-lombok-compiler-plugin") {
            Some(KnownPlugin::Lombok)
        } else if name.starts_with("kotlin-assignment-compiler-plugin") {
            Some(KnownPlugin::AssignmentPlugin)
        } else if name.starts_with("kotlin-sam-with-receiver-compiler-plugin") {
            Some(KnownPlugin::SamWithReceiver)
        } else {
            None
        };
        if let Some(p) = plugin {
            if !v.contains(&p) {
                v.push(p);
            }
        }
    }
    v
}

impl Project {
    pub fn from_model(model: GradleModel) -> Result<Project, ModelError> {
        let mut failed = Vec::new();
        let compilations: Vec<Compilation> = model
            .compilations
            .into_iter()
            .filter_map(|c| match c {
                CompilationEntry::Ok(c) => Some(c),
                CompilationEntry::Failed(f) => {
                    failed.push(f);
                    None
                }
            })
            .collect();
        let model = GradleModel { root_dir: model.root_dir, gradle_version: model.gradle_version, compilations: Vec::new(), detekt: model.detekt, detekt_omitted: model.detekt_omitted };
        // Which compilation a classpath entry stands for. Only the model says so: a jar in a
        // project's `build/libs` may as well be a repackaged one that has to be read as it is.
        let mut by_output: FxHashMap<&Path, SessionIdx> = FxHashMap::default();
        for (i, c) in compilations.iter().enumerate() {
            if !c.outputs.contains(&c.destination) {
                return Err(ModelError(format!(
                    "{}:{}: the model does not list the outputs of this compilation; it was exported by an older dev.ktrs Gradle plugin: export it again with the plugin of this ktrs version",
                    c.project.trim_end_matches(':'),
                    c.task
                )));
            }
            for output in &c.outputs {
                by_output.entry(output).or_insert(SessionIdx(i as u32));
            }
        }
        let producer = |lib: &PathBuf| -> Option<SessionIdx> { by_output.get(lib.as_path()).copied() };
        let mut sessions = Vec::with_capacity(compilations.len());
        for (i, c) in compilations.iter().enumerate() {
            let idx = SessionIdx(i as u32);
            let mut binary_classpath = Vec::new();
            let mut source_dependencies = Vec::new();
            for lib in &c.libraries {
                match producer(lib).as_ref() {
                    Some(&s) if s != idx => {
                        if !source_dependencies.contains(&s) {
                            source_dependencies.push(s);
                        }
                    }
                    Some(_) => {}
                    None => binary_classpath.push(lib.clone()),
                }
            }
            let friends = c
                .friend_paths
                .iter()
                .filter_map(|p| producer(p))
                .filter(|s| *s != idx)
                .fold(Vec::new(), |mut acc, s| {
                    if !acc.contains(&s) {
                        acc.push(s);
                    }
                    acc
                });
            let mut sources = c.sources.clone();
            for dir in &c.ksp_output_dirs {
                let mut generated = Vec::new();
                collect_source_files(dir, &mut generated)?;
                generated.sort();
                for f in generated {
                    if !sources.contains(&f) {
                        sources.push(f);
                    }
                }
            }
            let (kotlin_sources, java_sources) = sources.into_iter().partition::<Vec<_>, _>(|p| p.extension().is_none_or(|e| e != "java"));
            sessions.push(Session {
                idx,
                name: format!("{}:{}", c.project.trim_end_matches(':'), c.task),
                compilation: c.clone(),
                kotlin_sources,
                java_sources,
                binary_classpath,
                source_dependencies,
                friends,
                settings: LanguageSettings::from_compilation(c),
                plugins: detect_plugins(c),
            });
        }
        Ok(Project { root_dir: model.root_dir, sessions, failed })
    }
}

/// The `.kt`/`.java` files under `dir` (nothing when it does not exist: KSP has not run).
fn collect_source_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), ModelError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(ModelError(format!("{}: {e}", dir.display()))),
    };
    for entry in entries {
        let path = entry.map_err(|e| ModelError(format!("{}: {e}", dir.display())))?.path();
        if path.is_dir() {
            collect_source_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "kt" || e == "java") {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_warning_levels() {
        let c = Compilation {
            project: ":a".into(),
            project_dir: "/p/a".into(),
            task: "compileKotlin".into(),
            module_name: None,
            sources: vec![],
            libraries: vec![],
            friend_paths: vec![],
            destination: "/p/a/build/classes/kotlin/main".into(),
            outputs: vec!["/p/a/build/classes/kotlin/main".into()],
            language_version: None,
            api_version: None,
            jvm_target: Some("21".into()),
            opt_in: vec!["kotlin.RequiresOptIn".into()],
            free_compiler_args: vec!["-Xwarning-level=USELESS_CAST:error".into(), "-Xannotation-default-target=param-property".into()],
            java_parameters: false,
            plugin_classpath: vec!["/c/kotlin-stdlib-2.3.21.jar".into(), "/c/kotlin-stdlib-jdk8-2.3.21.jar".into()],
            plugin_options: vec![],
            ksp_output_dirs: vec![],
        };
        let s = LanguageSettings::from_compilation(&c);
        assert_eq!(s.language_version.as_deref(), Some("2.3"));
        assert_eq!(s.compiler_version.as_deref(), Some("2.3.21"));
        assert_eq!(s.warning_levels.get("USELESS_CAST"), Some(&WarningLevel::Error));
        assert_eq!(s.flag_features, vec![("PropertyParamAnnotationDefaultTargetMode".to_owned(), true)]);
        assert!(s.unknown_args.is_empty());
    }

    #[test]
    fn ignored_args_skip_codegen_only_options_and_plugins_know_whether_they_are_emulated() {
        let s = LanguageSettings {
            unknown_args: vec!["-Xno-param-assertions".into(), "-Xbackend-threads=4".into(), "-Xsome-future-flag".into()],
            ..Default::default()
        };
        assert_eq!(s.ignored_args().collect::<Vec<_>>(), vec!["-Xsome-future-flag"]);
        assert!(KnownPlugin::AllOpen.is_emulated() && KnownPlugin::NoArg.is_emulated() && KnownPlugin::KotlinxSerialization.is_emulated());
        for p in [KnownPlugin::Parcelize, KnownPlugin::Compose, KnownPlugin::PowerAssert, KnownPlugin::Lombok, KnownPlugin::AssignmentPlugin, KnownPlugin::SamWithReceiver] {
            assert!(!p.is_emulated(), "{p:?}");
        }
    }

    #[test]
    fn ksp_output_dirs_are_listed_at_load_time() {
        let dir = std::env::temp_dir().join(format!("ktrs-ksp-{}", std::process::id()));
        let kotlin = dir.join("build/generated/ksp/main/kotlin");
        std::fs::create_dir_all(kotlin.join("org/koin/ksp/generated")).unwrap();
        std::fs::write(kotlin.join("org/koin/ksp/generated/Module.kt"), "package org.koin.ksp.generated\n").unwrap();
        let src = dir.join("src/main/kotlin/A.kt");
        let json = format!(
            r#"{{"rootDir":"{d}","gradleVersion":"9","compilations":[{{"project":":","projectDir":"{d}","task":"compileKotlin","sources":["{src}"],"libraries":[],"friendPaths":[],"destination":"{d}/build/classes/kotlin/main","outputs":["{d}/build/classes/kotlin/main"],"kspOutputDirs":["{k}","{d}/build/generated/ksp/main/java"]}}],"detekt":[]}}"#,
            d = dir.display(),
            src = src.display(),
            k = kotlin.display()
        );
        let model: GradleModel = serde_json::from_str(&json).unwrap();
        let p = Project::from_model(model).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(p.sessions[0].kotlin_sources, vec![src, kotlin.join("org/koin/ksp/generated/Module.kt")]);
    }

    /// A compilation entry of a project in `/p/<project>`: `outputs` are relative to its build
    /// directory, `libraries` absolute.
    fn compilation(project: &str, set: &str, outputs: &[&str], libraries: &[&str]) -> String {
        let build = format!("/p/{project}/build");
        let quoted = |paths: Vec<String>| paths.iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join(",");
        format!(
            r#"{{"project":":{project}","projectDir":"/p/{project}","task":"compile{set}Kotlin","sources":[],"libraries":[{libs}],"friendPaths":[],"destination":"{build}/classes/kotlin/{set}","outputs":[{outputs}]}}"#,
            libs = quoted(libraries.iter().map(|l| l.to_string()).collect()),
            outputs = quoted(std::iter::once(format!("{build}/classes/kotlin/{set}")).chain(outputs.iter().map(|o| format!("{build}/{o}"))).collect()),
        )
    }

    fn project(compilations: &[String]) -> Result<Project, ModelError> {
        let json = format!(r#"{{"rootDir":"/p","gradleVersion":"9","compilations":[{}],"detekt":[]}}"#, compilations.join(","));
        Project::from_model(serde_json::from_str(&json).unwrap())
    }

    #[test]
    fn outputs_of_a_compilation_become_source_dependencies() {
        let p = project(&[
            compilation("lib", "main", &["classes/java/main", "resources/main", "libs/lib.jar"], &[]),
            compilation("lib", "testFixtures", &["libs/lib-test-fixtures.jar"], &["/p/lib/build/libs/lib.jar"]),
            compilation(
                "app",
                "main",
                &[],
                &["/p/lib/build/classes/kotlin/main", "/p/lib/build/classes/java/main", "/p/lib/build/libs/lib-test-fixtures.jar", "/m/other.jar"],
            ),
        ])
        .unwrap();
        assert_eq!(p.sessions[1].source_dependencies, vec![SessionIdx(0)]);
        assert_eq!(p.sessions[2].source_dependencies, vec![SessionIdx(0), SessionIdx(1)]);
        assert_eq!(p.sessions[2].binary_classpath, vec![PathBuf::from("/m/other.jar")]);
    }

    /// The model decides, not the location or name of a file: a jar in a project's `build/libs`
    /// that is not an output of its compilation (a repackaged jar published in place of the
    /// source set's jar) is read as a binary.
    #[test]
    fn a_project_jar_that_is_not_an_output_is_a_binary() {
        let p = project(&[
            compilation("lib", "main", &["libs/lib-plain.jar"], &[]),
            compilation("app", "main", &[], &["/p/lib/build/libs/lib.jar", "/p/lib/build/libs/lib-plain.jar"]),
        ])
        .unwrap();
        assert_eq!(p.sessions[1].source_dependencies, vec![SessionIdx(0)]);
        assert_eq!(p.sessions[1].binary_classpath, vec![PathBuf::from("/p/lib/build/libs/lib.jar")]);
    }

    /// A compilation without sources (an aggregating project) is a session like any other: its
    /// outputs, which no build ever creates, are not binaries of its dependents.
    #[test]
    fn outputs_of_a_compilation_without_sources_are_not_binaries() {
        let p = project(&[
            compilation("empty", "main", &["classes/java/main", "libs/empty.jar"], &[]),
            compilation("app", "main", &[], &["/p/empty/build/classes/kotlin/main", "/p/empty/build/classes/java/main", "/p/empty/build/libs/empty.jar"]),
        ])
        .unwrap();
        assert!(p.sessions[0].kotlin_sources.is_empty());
        assert_eq!(p.sessions[1].source_dependencies, vec![SessionIdx(0)]);
        assert!(p.sessions[1].binary_classpath.is_empty());
    }

    #[test]
    fn a_model_without_outputs_is_rejected() {
        let json = r#"{"rootDir":"/p","gradleVersion":"9","compilations":[{"project":":lib","projectDir":"/p/lib","task":"compileKotlin","sources":[],"libraries":[],"friendPaths":[],"destination":"/p/lib/build/classes/kotlin/main"}],"detekt":[]}"#;
        let error = Project::from_model(serde_json::from_str(json).unwrap()).err().expect("rejected").to_string();
        assert!(error.starts_with(":lib:compileKotlin: the model does not list the outputs"), "{error}");
    }
}
