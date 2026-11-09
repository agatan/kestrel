//! Opt-in, public-source JVM header oracle. Run under the machine-wide heavy lock:
//! `scripts/heavy.sh cargo test --release -p ktrs --test headers_conformance -- --ignored --nocapture`
//! Requires JDK `java`/`javap` and Kotlin 2.4.21 compiler jars in the Gradle cache.
//! KTRS_CONFORMANCE_FILTER selects case directories by substring. Artifacts (including
//! javap -p -s -v output) remain under target/headers-conformance for inspection.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ktrs_jvm::classfile::ClassFile;
use ktrs_jvm::metadata::{KotlinClassHeader, ModuleMapping};

const VERSION: &str = "2.4.21";
type TestResult<T> = Result<T, Box<dyn std::error::Error>>;

fn checked(command: &mut Command) -> TestResult<Output> {
    let output = command.output()?;
    if !output.status.success() {
        return Err(format!(
            "{command:?} exited {}\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(output)
}

fn files_under(root: &Path, extension: &str) -> TestResult<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_dir() {
            files.extend(files_under(&path, extension)?);
        } else if path.extension().is_some_and(|e| e == extension) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn jar(cache: &Path, group: &str, artifact: &str, version: Option<&str>) -> TestResult<PathBuf> {
    let root = cache.join(group).join(artifact);
    let root = version.map_or(root.clone(), |v| root.join(v));
    let paths = files_under(&root, "jar")?;
    let mut candidates: Vec<_> = paths
        .into_iter()
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            !name.ends_with("-sources.jar") && !name.ends_with("-javadoc.jar")
        })
        .collect();
    candidates.sort();
    candidates.pop().ok_or_else(|| {
        format!(
            "missing {group}:{artifact}:{version:?} in {}",
            root.display()
        )
        .into()
    })
}

/// Compares the reader's decoded values, so constant-pool layout, Code, debug tables and
/// source paths cannot hide a declaration mismatch or create a false mismatch. No visibility
/// filter is applied: private members must agree with -Xheader-mode's actual omissions too.
fn snapshot(bytes: &[u8]) -> TestResult<String> {
    let class = ClassFile::parse(bytes)?;
    let mut annotations = class.annotations.clone();
    // Metadata has its own exact and decoded comparison below. Keep the classfile result
    // useful independently when member ABI matches but metadata serialization differs.
    annotations
        .visible
        .retain(|a| a.type_descriptor != "Lkotlin/Metadata;");
    annotations
        .invisible
        .retain(|a| a.type_descriptor != "Lkotlin/Metadata;");
    let mut sections = vec![format!(
        "class {}\nversion {}.{}\nflags {:04x}\nsuper {:?}\ninterfaces {:?}\nsignature {:?}\ninner {:?}\nenclosing {:?}\nnest host {:?}\nnest members {:?}\npermitted {:?}\nrecord {:?}\ndeprecated {}\nsynthetic {}\nannotations {:#?}",
        class.this_class, class.major_version, class.minor_version, class.access_flags,
        class.super_class, class.interfaces, class.signature, class.inner_classes,
        class.enclosing_method, class.nest_host, class.nest_members, class.permitted_subclasses,
        class.record_components, class.deprecated, class.synthetic_attribute, annotations
    )];
    let mut fields = class.fields;
    fields.sort_by(|a, b| (&a.name, &a.descriptor).cmp(&(&b.name, &b.descriptor)));
    for mut field in fields {
        // The known attributes are decoded into named fields; unknown attributes remain visible.
        field.other_attributes.sort_by(|a, b| a.name.cmp(&b.name));
        sections.push(format!("field {field:#?}"));
    }
    let mut methods = class.methods;
    methods.sort_by(|a, b| (&a.name, &a.descriptor).cmp(&(&b.name, &b.descriptor)));
    for mut method in methods {
        method
            .other_attributes
            .retain(|attribute| attribute.name != "Code");
        method.other_attributes.sort_by(|a, b| a.name.cmp(&b.name));
        sections.push(format!("method {method:#?}"));
    }
    Ok(sections.join("\n"))
}

fn metadata_snapshot(bytes: &[u8]) -> TestResult<String> {
    let class = ClassFile::parse(bytes)?;
    match KotlinClassHeader::read(&class) {
        Some(header) => {
            let decoded = header.decode()?;
            // Header comparison checks k/mv/d1/d2/xi/xs/pn exactly. Decoding additionally
            // validates the protobuf/string table and exposes structural failures in artifacts.
            Ok(format!("header {header:#?}\ndecoded {decoded:#?}"))
        }
        None if class.kotlin_metadata_annotation().is_some() => {
            Err("unreadable Kotlin metadata".into())
        }
        None => Ok("no Kotlin metadata\n".to_owned()),
    }
}

fn classes(dir: &Path) -> TestResult<BTreeMap<PathBuf, Vec<u8>>> {
    files_under(dir, "class")?
        .into_iter()
        .map(|path| Ok((path.strip_prefix(dir)?.to_path_buf(), fs::read(&path)?)))
        .collect()
}

fn module_mappings(dir: &Path) -> TestResult<BTreeMap<PathBuf, ModuleMapping>> {
    files_under(dir, "kotlin_module")?
        .into_iter()
        .map(|path| {
            Ok((
                path.strip_prefix(dir)?.to_path_buf(),
                ModuleMapping::parse(&fs::read(&path)?)?,
            ))
        })
        .collect()
}

fn javap(classes: &Path, relative: &Path, output: &Path) -> TestResult<()> {
    let result = checked(
        Command::new("javap")
            .args(["-p", "-s", "-v"])
            .arg(classes.join(relative)),
    )?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(output, result.stdout)?;
    Ok(())
}

fn consumer_check(
    case: &Path,
    artifacts: &Path,
    compiler_cp: &std::ffi::OsStr,
    libraries: &[PathBuf],
) -> TestResult<bool> {
    let consumer = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/headers_consumers")
        .join(case.file_name().unwrap())
        .with_extension("kt");
    if !consumer.exists() {
        return Ok(true);
    }
    let mut passed = true;
    for producer in ["kotlinc", "ktrs"] {
        let mut classpath = libraries.to_vec();
        classpath.push(artifacts.join(producer));
        let result = Command::new("java")
            .arg("-cp")
            .arg(compiler_cp)
            .arg("org.jetbrains.kotlin.cli.jvm.K2JVMCompiler")
            .args([
                "-Xheader-mode",
                "-no-stdlib",
                "-no-reflect",
                "-jvm-target",
                "1.8",
            ])
            .arg("-classpath")
            .arg(std::env::join_paths(classpath)?)
            .arg("-d")
            .arg(artifacts.join(format!("consumer-{producer}")))
            .arg(&consumer)
            .output()?;
        fs::write(
            artifacts.join(format!("consumer-{producer}.stdout")),
            &result.stdout,
        )?;
        fs::write(
            artifacts.join(format!("consumer-{producer}.stderr")),
            &result.stderr,
        )?;
        if !result.status.success() {
            if producer == "kotlinc" {
                return Err(format!(
                    "consumer fixture does not compile against oracle: {}",
                    String::from_utf8_lossy(&result.stderr)
                )
                .into());
            }
            eprintln!(
                "  CONSUMER FAILED: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            passed = false;
        }
    }
    eprintln!(
        "  downstream kotlinc consumer: {}",
        if passed { "PASS" } else { "FAIL" }
    );
    Ok(passed)
}

/// `<case>/plugins.txt`: `jar <artifact>` (a Kotlin 2.4.21 compiler plugin, from the Gradle
/// cache or `$KTRS_KOTLIN_PLUGIN_DIR/<artifact>-2.4.21.jar`) and `option <plugin:id:name=value>`
/// lines, passed to both kotlinc and ktrs.
/// Per-case compiler setup from `plugins.txt`.
#[derive(Default)]
struct CaseSetup {
    jars: Vec<PathBuf>,
    options: Vec<String>,
    /// Extra classpath entries (`library <group> <artifact>`, newest in the Gradle cache).
    libraries: Vec<PathBuf>,
    /// Class files ktrs only approximates (`approximate <path>`): excluded from comparison.
    approximate: Vec<PathBuf>,
}

fn plugins(case: &Path) -> TestResult<CaseSetup> {
    let file = case.join("plugins.txt");
    if !file.exists() {
        return Ok(CaseSetup::default());
    }
    let mut setup = CaseSetup::default();
    let (jars, options) = (&mut setup.jars, &mut setup.options);
    for line in fs::read_to_string(&file)?.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match line.split_once(' ') {
            Some(("jar", artifact)) => {
                let from_dir = std::env::var_os("KTRS_KOTLIN_PLUGIN_DIR")
                    .map(|d| PathBuf::from(d).join(format!("{artifact}-{VERSION}.jar")))
                    .filter(|p| p.exists());
                let jar = match from_dir {
                    Some(p) => p,
                    None => {
                        let home = std::env::var_os("GRADLE_USER_HOME").map(PathBuf::from).unwrap_or_else(|| {
                            PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(".gradle")
                        });
                        jar(&home.join("caches/modules-2/files-2.1"), "org.jetbrains.kotlin", artifact, Some(VERSION)).map_err(|e| {
                            format!("{e}; download {artifact}-{VERSION}.jar into $KTRS_KOTLIN_PLUGIN_DIR")
                        })?
                    }
                };
                jars.push(jar);
            }
            Some(("option", option)) => options.push(option.to_string()),
            Some(("library", coordinates)) => {
                let (group, artifact) = coordinates.split_once(' ').ok_or_else(|| format!("{}: malformed line {line:?}", file.display()))?;
                let home = std::env::var_os("GRADLE_USER_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(".gradle"));
                setup.libraries.push(jar(&home.join("caches/modules-2/files-2.1"), group, artifact, None)?);
            }
            Some(("approximate", path)) => setup.approximate.push(PathBuf::from(path)),
            _ => return Err(format!("{}: malformed line {line:?}", file.display()).into()),
        }
    }
    Ok(setup)
}

/// The Java sources of a mixed source set compile with javac against the ktrs headers.
fn javac_check(java_sources: &[PathBuf], artifacts: &Path, headers: &Path, libraries: &[PathBuf]) -> TestResult<bool> {
    if java_sources.is_empty() {
        return Ok(true);
    }
    let classpath = std::env::join_paths(std::iter::once(headers.to_path_buf()).chain(libraries.iter().cloned()))?;
    let result = Command::new("javac")
        .arg("-cp")
        .arg(classpath)
        .arg("-d")
        .arg(artifacts.join("javac"))
        .args(java_sources)
        .output()?;
    fs::write(artifacts.join("javac.stderr"), &result.stderr)?;
    let passed = result.status.success();
    eprintln!("  javac against ktrs headers: {}", if passed { "PASS" } else { "FAIL" });
    if !passed {
        eprintln!("{}", String::from_utf8_lossy(&result.stderr));
    }
    Ok(passed)
}

fn run_case(
    case: &Path,
    artifacts: &Path,
    compiler_cp: &std::ffi::OsStr,
    libraries: &[PathBuf],
) -> TestResult<(usize, usize, bool)> {
    if artifacts.exists() {
        fs::remove_dir_all(artifacts)?;
    }
    fs::create_dir_all(artifacts)?;
    let expected = artifacts.join("kotlinc");
    let actual = artifacts.join("ktrs");
    fs::create_dir_all(&expected)?;
    // Java sources of a mixed source set are inputs of both compilers (resolution only).
    let java_sources = files_under(case, "java")?;
    let sources: Vec<PathBuf> = files_under(case, "kt")?.into_iter().chain(java_sources.iter().cloned()).collect();
    if sources.is_empty() {
        return Err(format!("empty corpus case: {}", case.display()).into());
    }
    let setup = plugins(case)?;
    let libraries: Vec<PathBuf> = libraries.iter().cloned().chain(setup.libraries.iter().cloned()).collect();
    let libraries = libraries.as_slice();
    let kotlin_cp = std::env::join_paths(libraries)?;
    let (plugin_jars, plugin_options) = (setup.jars.clone(), setup.options.clone());
    let mut compiler = Command::new("java");
    compiler
        .arg("-cp")
        .arg(compiler_cp)
        .arg("org.jetbrains.kotlin.cli.jvm.K2JVMCompiler")
        .args([
            "-Xheader-mode",
            "-no-stdlib",
            "-no-reflect",
            "-jvm-target",
            "1.8",
            "-module-name",
            "headers",
        ])
        .args(plugin_jars.iter().map(|j| format!("-Xplugin={}", j.display())))
        .args(plugin_options.iter().flat_map(|o| ["-P".to_string(), o.clone()]))
        .arg("-classpath")
        .arg(kotlin_cp)
        .arg("-d")
        .arg(&expected)
        .args(&sources);
    let oracle = checked(&mut compiler)?;
    fs::write(artifacts.join("kotlinc.stderr"), &oracle.stderr)?;
    let model = serde_json::json!({
        "rootDir": artifacts, "gradleVersion": "oracle", "compilations": [{
            "project": ":", "projectDir": artifacts, "task": "compileKotlin", "moduleName": "headers",
            "sources": sources, "libraries": libraries, "friendPaths": [], "destination": actual,
            "languageVersion": "2.4", "apiVersion": "2.4", "jvmTarget": "1.8",
            "pluginClasspath": plugin_jars, "pluginOptions": plugin_options
        }]
    });
    let model_path = artifacts.join("model.json");
    fs::write(&model_path, serde_json::to_vec_pretty(&model)?)?;
    let result = Command::new(env!("CARGO_BIN_EXE_ktrs"))
        .arg("headers")
        .arg("--compilation")
        .arg(model_path)
        .args(["--task", ":compileKotlin", "--out"])
        .arg(&actual)
        .output()?;
    fs::write(artifacts.join("ktrs.stdout"), &result.stdout)?;
    fs::write(artifacts.join("ktrs.stderr"), &result.stderr)?;
    if !result.status.success() {
        return Err(format!(
            "ktrs headers exited {}: {}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    let mut expected_classes = classes(&expected)?;
    let mut actual_classes = classes(&actual)?;
    for path in &setup.approximate {
        expected_classes.remove(path);
        actual_classes.remove(path);
        eprintln!("  APPROXIMATE {} (not compared)", path.display());
    }
    if expected_classes.is_empty() {
        return Err("kotlinc emitted no classes".into());
    }
    let mut passed = 0;
    let total = expected_classes.len()
        + actual_classes
            .keys()
            .filter(|p| !expected_classes.contains_key(*p))
            .count();
    for (relative, bytes) in &expected_classes {
        javap(
            &expected,
            relative,
            &artifacts
                .join("javap-kotlinc")
                .join(relative)
                .with_extension("txt"),
        )?;
        let Some(actual_bytes) = actual_classes.get(relative) else {
            eprintln!("  MISSING {}", relative.display());
            continue;
        };
        javap(
            &actual,
            relative,
            &artifacts
                .join("javap-ktrs")
                .join(relative)
                .with_extension("txt"),
        )?;
        let expected_snapshot = snapshot(bytes)?;
        let actual_snapshot = snapshot(actual_bytes)?;
        let expected_metadata = metadata_snapshot(bytes)?;
        let actual_metadata = metadata_snapshot(actual_bytes)?;
        let dump = artifacts
            .join("decoded")
            .join(relative)
            .with_extension("txt");
        fs::create_dir_all(dump.parent().unwrap())?;
        fs::write(
            dump.with_extension("kotlinc.txt"),
            format!("{expected_snapshot}\n{expected_metadata}"),
        )?;
        fs::write(
            dump.with_extension("ktrs.txt"),
            format!("{actual_snapshot}\n{actual_metadata}"),
        )?;
        if expected_snapshot == actual_snapshot && expected_metadata == actual_metadata {
            passed += 1;
        } else {
            eprintln!(
                "  MISMATCH {} (classfile {}, metadata {})",
                relative.display(),
                if expected_snapshot == actual_snapshot {
                    "matches"
                } else {
                    "differs"
                },
                if expected_metadata == actual_metadata {
                    "matches"
                } else {
                    "differs"
                }
            );
        }
    }
    for relative in actual_classes
        .keys()
        .filter(|p| !expected_classes.contains_key(*p))
    {
        eprintln!("  EXTRA {}", relative.display());
    }
    let expected_modules = module_mappings(&expected)?;
    let actual_modules = module_mappings(&actual)?;
    let modules_passed = expected_modules == actual_modules;
    fs::write(
        artifacts.join("modules-kotlinc.txt"),
        format!("{expected_modules:#?}"),
    )?;
    fs::write(
        artifacts.join("modules-ktrs.txt"),
        format!("{actual_modules:#?}"),
    )?;
    eprintln!(
        "  module mappings: {}",
        if modules_passed { "PASS" } else { "FAIL" }
    );
    let consumer_passed = consumer_check(case, artifacts, compiler_cp, libraries)?;
    let javac_passed = javac_check(&java_sources, artifacts, &actual, libraries)?;
    Ok((passed, total, consumer_passed && modules_passed && javac_passed))
}

#[test]
#[ignore = "requires Kotlin 2.4.21 Gradle-cache jars + JDK; run with scripts/heavy.sh"]
fn headers_match_kotlinc() -> TestResult<()> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let cache_home = std::env::var_os("GRADLE_USER_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(".gradle"));
    let cache = cache_home.join("caches/modules-2/files-2.1");
    let stdlib = jar(
        &cache,
        "org.jetbrains.kotlin",
        "kotlin-stdlib",
        Some(VERSION),
    )?;
    let annotations = jar(&cache, "org.jetbrains", "annotations", Some("13.0"))?;
    let mut compiler_jars = vec![stdlib.clone(), annotations.clone()];
    for artifact in [
        "kotlin-compiler-embeddable",
        "kotlin-script-runtime",
        "kotlin-reflect",
        "kotlin-daemon-embeddable",
    ] {
        compiler_jars.push(jar(
            &cache,
            "org.jetbrains.kotlin",
            artifact,
            Some(VERSION),
        )?);
    }
    compiler_jars.push(jar(
        &cache,
        "org.jetbrains.kotlinx",
        "kotlinx-coroutines-core-jvm",
        None,
    )?);
    let compiler_cp = std::env::join_paths(compiler_jars)?;
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/headers");
    let filter = std::env::var("KTRS_CONFORMANCE_FILTER").unwrap_or_default();
    let mut cases = Vec::new();
    for entry in fs::read_dir(corpus)? {
        let path = entry?.path();
        if path.is_dir()
            && path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains(&filter)
        {
            cases.push(path);
        }
    }
    cases.sort();
    if cases.is_empty() {
        return Err(format!("no header corpus cases match {filter:?}").into());
    }
    let artifacts = workspace.join("target/headers-conformance");
    let (mut case_passed, mut class_passed, mut class_total) = (0, 0, 0);
    let mut errors = Vec::new();
    for case in &cases {
        let name = case.file_name().unwrap();
        match run_case(
            case,
            &artifacts.join(name),
            &compiler_cp,
            &[stdlib.clone(), annotations.clone()],
        ) {
            Ok((passed, total, consumer_passed)) => {
                eprintln!(
                    "headers {}: {passed}/{total} classes",
                    name.to_string_lossy()
                );
                class_passed += passed;
                class_total += total;
                if passed == total && consumer_passed {
                    case_passed += 1;
                }
            }
            Err(error) => {
                eprintln!("headers {}: ERROR {error}", name.to_string_lossy());
                // Rejected/failed emission is still a failure for every oracle class;
                // retain those in the denominator instead of reporting a smaller corpus.
                let expected = artifacts.join(name).join("kotlinc");
                if expected.is_dir() {
                    class_total += files_under(&expected, "class")?.len();
                }
                errors.push(format!("{}: {error}", name.to_string_lossy()));
            }
        }
    }
    eprintln!("JVM header conformance: {case_passed}/{} cases, {class_passed}/{class_total} classes; {} errors; artifacts {}", cases.len(), errors.len(), artifacts.display());
    if case_passed != cases.len() {
        return Err(format!(
            "header conformance mismatch; {} case errors; inspect {}",
            errors.len(),
            artifacts.display()
        )
        .into());
    }
    Ok(())
}

/// A second compilation (test fixtures) sees the `internal` declarations of the compilation
/// whose header directory is on its friend paths, and only then.
#[test]
#[ignore = "requires the Kotlin 2.4.21 stdlib in the Gradle cache; run with scripts/heavy.sh"]
fn friend_header_directories_expose_internal_declarations() -> TestResult<()> {
    let cache_home = std::env::var_os("GRADLE_USER_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(".gradle"));
    let stdlib = jar(&cache_home.join("caches/modules-2/files-2.1"), "org.jetbrains.kotlin", "kotlin-stdlib", Some(VERSION))?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/headers-friends");
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    fs::create_dir_all(root.join("main"))?;
    fs::create_dir_all(root.join("fixtures"))?;
    let main_source = root.join("main/Main.kt");
    fs::write(&main_source, "package friends\n\ninternal const val LIMIT: Int = 3\ninternal fun helper(): Int = LIMIT\n")?;
    let fixture_source = root.join("fixtures/Fixture.kt");
    // An inferred return type makes headers resolve the body (and its references).
    fs::write(&fixture_source, "package friends\n\nfun fixture() = helper() + LIMIT\n")?;
    let compilation = |name: &str, source: &Path, libraries: Vec<PathBuf>, friends: Vec<PathBuf>| {
        serde_json::json!({
            "project": ":", "projectDir": root, "task": name, "moduleName": format!("app:{name}"),
            "sources": [source], "libraries": libraries, "friendPaths": friends,
            "destination": root.join(name).join("classes"),
            "languageVersion": "2.4", "apiVersion": "2.4", "jvmTarget": "1.8"
        })
    };
    let run = |json: serde_json::Value, out: &Path| -> TestResult<Output> {
        let path = out.with_extension("json");
        fs::write(&path, serde_json::to_vec_pretty(&json)?)?;
        Ok(Command::new(env!("CARGO_BIN_EXE_ktrs")).arg("headers").arg("--compilation").arg(&path).arg("--out").arg(out).output()?)
    };
    let main_out = root.join("main-headers");
    checked_output(run(compilation("main", &main_source, vec![stdlib.clone()], vec![]), &main_out)?)?;
    let libraries = vec![stdlib.clone(), main_out.clone()];
    let with_friend = run(compilation("fixtures", &fixture_source, libraries.clone(), vec![main_out.clone()]), &root.join("fixtures-headers"))?;
    checked_output(with_friend)?;
    let without_friend = run(compilation("fixtures", &fixture_source, libraries, vec![]), &root.join("fixtures-headers-2"))?;
    let stderr = String::from_utf8_lossy(&without_friend.stderr);
    if without_friend.status.success() || !stderr.contains("INVISIBLE_REFERENCE") {
        return Err(format!("internal declarations of a non-friend directory must be invisible: {stderr}").into());
    }
    Ok(())
}

fn checked_output(output: Output) -> TestResult<Output> {
    if !output.status.success() {
        return Err(format!("ktrs headers failed: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    Ok(output)
}

/// kotlinx-serialization is approximated: generated companions and `serializer()` are emitted,
/// `$serializer` classes and serialization constructors are omitted (with a warning).
#[test]
#[ignore = "requires the Kotlin 2.4.21 stdlib, kotlinx-serialization-core and the serialization plugin in the Gradle cache"]
fn serialization_headers_emit_companions_and_omit_serializer_classes() -> TestResult<()> {
    let home = std::env::var_os("GRADLE_USER_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(".gradle"));
    let cache = home.join("caches/modules-2/files-2.1");
    let libraries = vec![
        jar(&cache, "org.jetbrains.kotlin", "kotlin-stdlib", Some(VERSION))?,
        jar(&cache, "org.jetbrains.kotlinx", "kotlinx-serialization-core-jvm", None)?,
    ];
    let plugin = jar(&cache, "org.jetbrains.kotlin", "kotlin-serialization-compiler-plugin-embeddable", Some(VERSION))?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/headers-serialization");
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    fs::create_dir_all(&root)?;
    let run = |name: &str, text: &str| -> TestResult<Output> {
        let source = root.join(format!("{name}.kt"));
        fs::write(&source, text)?;
        let json = serde_json::json!({
            "project": ":", "projectDir": root, "task": name, "moduleName": name,
            "sources": [source], "libraries": libraries, "friendPaths": [],
            "destination": root.join(name), "languageVersion": "2.4", "apiVersion": "2.4", "jvmTarget": "1.8",
            "pluginClasspath": [plugin]
        });
        let path = root.join(format!("{name}.json"));
        fs::write(&path, serde_json::to_vec_pretty(&json)?)?;
        Ok(Command::new(env!("CARGO_BIN_EXE_ktrs")).arg("headers").arg("--compilation").arg(&path).arg("--out").arg(root.join(format!("{name}-out"))).output()?)
    };
    let header = "package s\n\nimport kotlinx.serialization.KSerializer\nimport kotlinx.serialization.Serializable\n\n@Serializable\ndata class Item(val id: Long)\n";
    let ok = run("explicit", &format!("{header}val itemSerializer: KSerializer<Item> = Item.serializer()\n"))?;
    let stderr = String::from_utf8_lossy(&ok.stderr);
    if !ok.status.success() || !stderr.contains("warning: kotlinx-serialization") {
        return Err(format!("an explicitly typed use of a generated member must be accepted with a warning: {stderr}").into());
    }
    let classes = files_under(&root.join("explicit-out"), "class")?;
    if classes.iter().any(|c| c.to_string_lossy().contains("$serializer")) {
        return Err(format!("$serializer classes must be omitted: {classes:?}").into());
    }
    if !classes.iter().any(|c| c.to_string_lossy().ends_with("Item$Companion.class")) {
        return Err(format!("the generated companion must be emitted: {classes:?}").into());
    }
    let inferred = run("inferred", &format!("{header}val itemSerializer = Item.serializer()\n"))?;
    if !inferred.status.success() {
        return Err(format!("an inferred type from serializer() is emitted: {}", String::from_utf8_lossy(&inferred.stderr)).into());
    }
    Ok(())
}
