//! The classpath upstream's test infrastructure gives a diagnostic test, shared by the conformance
//! suites. Sources of truth, Kotlin `v2.4.21`:
//! `compiler/tests-common-new/.../services/configuration/JvmEnvironmentConfigurator.kt`
//! (`extractConfigurationKind`, `extractJdkKind`, `getLibraryFilesExceptRealRuntime`,
//! `configureCompilerConfiguration`) and
//! `.../configuration/BaseDiagnosticConfiguration.kt` (`configureCommonDiagnosticTestPaths`: the
//! default directives of test directories).
//!
//! | test | Kotlin runtime | JDK |
//! |---|---|---|
//! | default (`ConfigurationKind.JDK_ONLY`) | kotlin-stdlib-jvm-minimal-for-test, kotlin-script-runtime | mock JDK `rt.jar` |
//! | `WITH_STDLIB` (`NO_KOTLIN_REFLECT`) | kotlin-stdlib, kotlin-script-runtime, kotlin-test | mock JDK |
//! | `WITH_REFLECT` (`ALL`) | as `WITH_STDLIB` plus kotlin-reflect | mock JDK |
//! | `FULL_JDK`, `JDK_KIND: FULL_JDK*` | unchanged | the JDK of `JAVA_HOME` |
//! | `JDK_KIND: MODIFIED_MOCK_JDK` | unchanged | modified mock JDK |
//!
//! Always: the mock JDK's `annotations.jar`. `STDLIB_JDK8` adds kotlin-stdlib-jdk8,
//! `WITH_KOTLIN_JVM_ANNOTATIONS` kotlin-annotations-jvm. Files that are missing make the suites
//! fail with the script that provides them; nothing is skipped silently.
//!
//! Differences that remain (see [`TestEnvironment::classpath`]): `FULL_JDK_8/11/17/21` all read
//! the one JDK of `JAVA_HOME`; `ENABLE_FOREIGN_ANNOTATIONS` uses released annotation jars instead
//! of the ones upstream compiles from `third-party/annotations`.

use std::path::{Path, PathBuf};

use ktrs_conformance::TestCase;
use ktrs_resolve::harness::gradle_cache_jar;

const KOTLIN_VERSION: &str = "2.4.21";

/// `ConfigurationKind` of `JvmEnvironmentConfigurator.extractConfigurationKind`
/// (`NO_RUNTIME` is used by no diagnostic test).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Runtime {
    /// `JDK_ONLY`: the minimal stdlib.
    Minimal,
    /// `NO_KOTLIN_REFLECT`: `WITH_STDLIB`.
    Stdlib,
    /// `ALL`: `WITH_REFLECT`.
    StdlibAndReflect,
}

/// `TestJdkKind` of `JvmEnvironmentConfigurator.extractJdkKind`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Jdk {
    Mock,
    ModifiedMock,
    Full,
}

pub struct TestEnvironment {
    stdlib: PathBuf,
    minimal_stdlib: PathBuf,
    script_runtime: PathBuf,
    kotlin_test: PathBuf,
    reflect: PathBuf,
    stdlib_jdk8: PathBuf,
    annotations_jvm: PathBuf,
    mock_jdk: PathBuf,
    modified_mock_jdk: PathBuf,
    mock_jdk_annotations: PathBuf,
    full_jdk: PathBuf,
    foreign_annotations: Vec<PathBuf>,
}

fn maven(group: &str, artifact: &str, version: &str) -> PathBuf {
    gradle_cache_jar(group, artifact, version)
        .unwrap_or_else(|| panic!("{group}:{artifact}:{version} is not in the Gradle cache: run scripts/ci/fetch_test_jars.sh"))
}

fn existing(path: PathBuf, provider: &str) -> PathBuf {
    assert!(path.is_file(), "{} is missing: {provider}", path.display());
    path
}

impl TestEnvironment {
    /// Locates every file a test may need; panics naming the first missing one and its script.
    pub fn locate() -> TestEnvironment {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let commit = std::fs::read_to_string(repo.join("third_party/kotlin/COMMIT")).expect("third_party/kotlin/COMMIT");
        let fetched = std::env::var_os("KTRS_KOTLIN_TEST_ENV")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(".cache/ktrs/kotlin-test-env"))
            .join(commit.trim())
            .join("third-party/mockJDKs");
        let fetch = "run scripts/ci/fetch_kotlin_test_env.sh";
        let java_home = PathBuf::from(std::env::var_os("JAVA_HOME").expect("JAVA_HOME must point at a JDK (its lib/modules is the FULL_JDK of the tests)"));
        let kotlin = |artifact: &str| maven("org.jetbrains.kotlin", artifact, KOTLIN_VERSION);
        TestEnvironment {
            stdlib: kotlin("kotlin-stdlib"),
            minimal_stdlib: existing(
                repo.join(format!("third_party/kotlin_test_env/kotlin-stdlib-jvm-minimal-for-test-{KOTLIN_VERSION}.jar")),
                "scripts/build_minimal_stdlib.sh builds it",
            ),
            script_runtime: kotlin("kotlin-script-runtime"),
            kotlin_test: kotlin("kotlin-test"),
            reflect: kotlin("kotlin-reflect"),
            stdlib_jdk8: kotlin("kotlin-stdlib-jdk8"),
            annotations_jvm: kotlin("kotlin-annotations-jvm"),
            mock_jdk: existing(fetched.join("mockJDK/jre/lib/rt.jar"), fetch),
            modified_mock_jdk: existing(fetched.join("mockJDKModified/rt.jar"), fetch),
            mock_jdk_annotations: existing(fetched.join("mockJDK/jre/lib/annotations.jar"), fetch),
            full_jdk: existing(java_home.join("lib/modules"), "JAVA_HOME must be a JDK 9+"),
            foreign_annotations: vec![maven("org.jspecify", "jspecify", "1.0.0"), maven("com.google.code.findbugs", "jsr305", "3.0.2")],
        }
    }

    /// The classpath of `case` (`path` below the test data root `root`), in upstream's order:
    /// Kotlin runtime, JDK, test libraries.
    pub fn classpath(&self, path: &Path, root: &Path, case: &TestCase) -> Vec<PathBuf> {
        let (runtime, jdk) = kinds(path, root, case);
        let mut classpath = Vec::new();
        match runtime {
            Runtime::Minimal => classpath.extend([self.minimal_stdlib.clone(), self.script_runtime.clone()]),
            Runtime::Stdlib | Runtime::StdlibAndReflect => classpath.extend([self.stdlib.clone(), self.script_runtime.clone()]),
        }
        classpath.push(match jdk {
            Jdk::Mock => self.mock_jdk.clone(),
            Jdk::ModifiedMock => self.modified_mock_jdk.clone(),
            Jdk::Full => self.full_jdk.clone(),
        });
        if runtime != Runtime::Minimal {
            classpath.push(self.kotlin_test.clone());
        }
        if runtime == Runtime::StdlibAndReflect {
            classpath.push(self.reflect.clone());
        }
        classpath.push(self.mock_jdk_annotations.clone());
        if case.has_directive("STDLIB_JDK8") {
            classpath.push(self.stdlib_jdk8.clone());
        }
        if case.has_directive("WITH_KOTLIN_JVM_ANNOTATIONS") || case.has_directive("ENABLE_FOREIGN_ANNOTATIONS") {
            classpath.push(self.annotations_jvm.clone());
        }
        // `JvmForeignAnnotationsConfigurator` compiles `third-party/annotations` (JSpecify among
        // them) and `third-party/jsr305` to jars; the released jars declare the same annotations.
        if case.has_directive("ENABLE_FOREIGN_ANNOTATIONS") {
            classpath.extend(self.foreign_annotations.iter().cloned());
        }
        classpath
    }
}

/// The runtime and JDK of a test: its directives plus the default directives of its directory
/// (`configureCommonDiagnosticTestPaths`).
pub fn kinds(path: &Path, root: &Path, case: &TestCase) -> (Runtime, Jdk) {
    let below = |dir: &str| path.starts_with(root.join(dir));
    let java_17_or_21 = below("tests/testsWithJava17") || below("tests/testsWithJava21");
    let with_stdlib = case.has_directive("WITH_STDLIB")
        || below("testsWithStdLib")
        || below("tests/unsignedTypes")
        || below("tests/collectionLiterals/stdlibTypes")
        || below("tests/jvm")
        || java_17_or_21;
    let with_reflect = case.has_directive("WITH_REFLECT") || java_17_or_21;
    let runtime = match (with_stdlib, with_reflect) {
        (true, false) => Runtime::Stdlib,
        (_, true) => Runtime::StdlibAndReflect,
        (false, false) => Runtime::Minimal,
    };
    let jdk = if case.has_directive("FULL_JDK") {
        Jdk::Full
    } else {
        match case.directive("JDK_KIND").map(str::trim) {
            None if java_17_or_21 => Jdk::Full,
            None | Some("MOCK_JDK") => Jdk::Mock,
            Some("MODIFIED_MOCK_JDK") => Jdk::ModifiedMock,
            Some("FULL_JDK" | "FULL_JDK_8" | "FULL_JDK_11" | "FULL_JDK_17" | "FULL_JDK_21") => Jdk::Full,
            Some(other) => panic!("{}: unknown JDK_KIND {other}", path.display()),
        }
    };
    (runtime, jdk)
}

/// The default directives of a test's directory that the suites interpret as directives
/// (`configureCommonDiagnosticTestPaths`), to be put before the test's own. The other defaults
/// are either the 2.4 defaults (`+EnableDfaWarningsInK2`, `+NestedTypeAliases`,
/// `+ExplicitBackingFields`), handled by the runners by path (explicit API modes, the return
/// value checker, `UNUSED_*` diagnostics, `WITH_STDLIB` and the JDK in [`kinds`]) or dumps.
/// Not applied: `+UnnamedLocalVariables` of `tests/crv*` (ktrs accepts `val _` in every mode).
pub fn default_directives(path: &Path, root: &Path) -> Vec<(String, String)> {
    let below = |dir: &str| path.starts_with(root.join(dir));
    let mut directives = Vec::new();
    if below("tests/withAllowedKotlinPackage") {
        directives.push(("ALLOW_KOTLIN_PACKAGE".to_string(), String::new()));
    }
    if below("tests/strictEquals/enabled") {
        directives.push(("LANGUAGE".to_string(), "+StrictEquals".to_string()));
        directives.push(("API_VERSION".to_string(), "2.5".to_string()));
    }
    directives
}
