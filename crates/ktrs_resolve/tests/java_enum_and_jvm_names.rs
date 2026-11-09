//! Self-written JVM name and Java enum deprecation regressions.
use std::path::PathBuf;

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

type Finding = (String, String, Vec<String>, String);

fn check(
    source: &str,
    java: &[(&str, &str)],
    binaries: &[PathBuf],
    version: (u32, u32, u32),
) -> Vec<Finding> {
    let mut classpath = vec![
        stdlib_jar().expect("kotlin-stdlib required"),
        jdk_image().expect("JDK required"),
    ];
    classpath.extend_from_slice(binaries);
    let mut files = vec![("sample.kt".into(), source.into())];
    files.extend(
        java.iter()
            .map(|(name, text)| ((*name).into(), (*text).into())),
    );
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files,
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &classpath,
    )
    .resolve_all();
    assert!(
        project.internal_errors.is_empty(),
        "{:?}",
        project.internal_errors
    );
    let settings = DiagnosticSettings {
        compiler_version: Some(version),
        ..Default::default()
    };
    check_files(
        project.phase,
        &|f| &project.trees[f.idx()],
        &[FileId::new(0)],
        &|_| &settings,
        project.diagnostics.into_iter().map(|(d, _)| d).collect(),
    )
    .into_iter()
    .map(|d| {
        let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
        let message = messages::render(d.factory, &d.args).expect("diagnostic message");
        (
            d.factory.into(),
            source[start as usize..end as usize].into(),
            d.args,
            message,
        )
    })
    .collect()
}

#[test]
fn deprecated_java_enum_constants_from_sources_and_class_files() {
    const JAVA: &str = "public enum JavaEnum { @Deprecated OLD, CURRENT; @Deprecated public static final int FIELD = 1; }";
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("java-enum-regression-{}", std::process::id()));
    std::fs::create_dir(&root).expect("create Java fixture");
    let java_path = root.join("JavaEnum.java");
    std::fs::write(&java_path, JAVA).expect("write Java fixture");
    let classes = root.join("classes");
    let output = std::process::Command::new("javac")
        .arg("-d")
        .arg(&classes)
        .arg(&java_path)
        .output()
        .expect("javac required");
    assert!(
        output.status.success(),
        "javac: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let source = "fun plain() = JavaEnum.OLD\nfun branch(e: JavaEnum) = when(e) { JavaEnum.OLD -> 1; JavaEnum.CURRENT -> 2 }\nfun current() = JavaEnum.CURRENT\nfun field() = JavaEnum.FIELD\n@Suppress(\"DEPRECATION\") fun suppressed() = JavaEnum.OLD\n";
    for binary in [false, true] {
        for version in [(2, 3, 21), (2, 4, 0), (2, 4, 21), (2, 5, 0)] {
            let java = if binary {
                vec![]
            } else {
                vec![("JavaEnum.java", JAVA)]
            };
            let binaries = if binary {
                vec![classes.clone()]
            } else {
                vec![]
            };
            let findings = check(source, &java, &binaries, version);
            let expected = if version.1 < 4 {
                vec!["FIELD"]
            } else {
                vec!["OLD", "OLD", "FIELD"]
            };
            assert_eq!(
                findings.iter().map(|d| d.1.as_str()).collect::<Vec<_>>(),
                expected,
                "binary={binary}, version={version:?}: {findings:?}"
            );
            for (factory, token, args, message) in &findings {
                assert_eq!(factory, "DEPRECATION");
                assert_eq!(args[1], " Deprecated in Java.");
                if token == "OLD" {
                    assert_eq!(
                        message,
                        "'enum entry OLD: JavaEnum' is deprecated. Deprecated in Java."
                    );
                }
            }
        }
    }
    std::fs::remove_dir_all(root).expect("remove Java fixture");
}

#[test]
fn dangerous_names_on_all_fir_declaration_kinds() {
    let source = r#"package `sample%`
class `Owner%`<`T%`>(val `member%`: Int) {
    fun `method%`(`arg%`: Int) { val `local%` = 1; fun `nested%`() {} }
}
typealias `Alias%` = String
enum class Entries { `A40%B`, `with"quote`, `%|"*?%`, CURRENT }
val `property%` = 1
"#;
    let findings = check(source, &[], &[], (2, 4, 21));
    let names = [
        "`sample%`",
        "`Owner%`",
        "`T%`",
        "`member%`",
        "`method%`",
        "`arg%`",
        "`local%`",
        "`nested%`",
        "`Alias%`",
        "`A40%B`",
        "`with\"quote`",
        "`%|\"*?%`",
        "`property%`",
    ];
    assert_eq!(
        findings.iter().map(|d| d.1.as_str()).collect::<Vec<_>>(),
        names,
        "{findings:?}"
    );
    for (factory, token, args, message) in findings {
        assert_eq!(factory, "DANGEROUS_CHARACTERS");
        let chars = match token.as_str() {
            "`with\"quote`" => "\"",
            "`%|\"*?%`" => "?*\"|%",
            _ => "%",
        };
        assert_eq!(args, vec![chars]);
        assert_eq!(
            message,
            format!("Name contains character(s) that can cause problems on Windows: {chars}")
        );
    }
}

#[test]
fn illegal_names_take_precedence_and_references_are_not_declarations() {
    let source = r#"enum class Entries { `bad:%`, `valid%`, `<bad%`, CURRENT }
fun use() = Entries.`valid%`
@Suppress("DANGEROUS_CHARACTERS") class `Suppressed%`
class Plain { val normal = object {} }
"#;
    let findings = check(source, &[], &[], (2, 4, 21));
    assert_eq!(findings.len(), 3, "{findings:?}");
    assert_eq!(
        (&*findings[0].0, &*findings[0].1, findings[0].2.as_slice()),
        (
            "INVALID_CHARACTERS",
            "`bad:%`",
            &["contains illegal characters: :".into()][..]
        )
    );
    assert_eq!(
        (&*findings[1].0, &*findings[1].1),
        ("DANGEROUS_CHARACTERS", "`valid%`")
    );
    assert_eq!(
        (&*findings[2].0, &*findings[2].1, findings[2].2.as_slice()),
        (
            "INVALID_CHARACTERS",
            "`<bad%`",
            &["contains illegal characters: <".into()][..]
        )
    );
}

#[test]
fn functional_type_parameter_names_use_the_same_jvm_rules() {
    let findings = check(
        "val callback: (`arg%`: Int) -> Unit = {}\n",
        &[],
        &[],
        (2, 4, 21),
    );
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(
        (&*findings[0].0, &*findings[0].1),
        ("DANGEROUS_CHARACTERS", "`arg%`")
    );
}
