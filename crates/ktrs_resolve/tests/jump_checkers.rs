//! Self-written jump/return regressions; kotlinc 2.4.21 positions and messages.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn jump_targets_and_implicit_nothing() {
    let source = r#"fun broken() {
    break
    continue
    return@missing
}
fun loops() {
    outer@ while (true) {
        run { break@outer }
        run { continue@outer }
        fun local() { break@outer }
        val f = { continue@outer }
        break@missing
        break
    }
}
fun ordinary(block: () -> Unit) {}
fun returns(): Int {
    ordinary { return 1 }
    run { return 2 }
    return 3
}
fun expression() = return 4
fun explicit(): Int = return 5
fun bottom() = TODO()
val bottomProperty = TODO()
fun valid() {
    val local = TODO()
}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    errors.sort();
    assert_eq!(errors, vec![
        (2, 5, "'break' and 'continue' are only allowed inside loops.".into()),
        (3, 5, "'break' and 'continue' are only allowed inside loops.".into()),
        (4, 11, "Unresolved label.".into()),
        (10, 23, "'break' or 'continue' crosses a function or class boundary.".into()),
        (11, 19, "'break' or 'continue' crosses a function or class boundary.".into()),
        (12, 9, "Label does not denote a reachable loop.".into()),
        (18, 16, "'return' is prohibited here.".into()),
        (22, 5, "Return type 'Nothing' needs to be specified explicitly.".into()),
        (22, 20, "Returns are prohibited in functions with expression body and without explicit return type. Use block body '{...}' or add an explicit return type.".into()),
        (22, 27, "Return type mismatch: expected 'Nothing', actual 'Int'.".into()),
        (24, 5, "Return type 'Nothing' needs to be specified explicitly.".into()),
        (25, 5, "Property type 'Nothing' needs to be specified explicitly.".into()),
    ]);
}

#[test]
fn return_labels_and_nothing_aliases() {
    let source = r#"fun builtIn() {
    suspend { return@suspend 1 }
    suspend explicit@{ return@explicit 2 }
}
fun labels() {
    block@ while (true) { return@block }
    ordinary label@{ return@label }
}
fun ordinary(block: () -> Unit) {}
typealias Bottom = Nothing
fun abbreviated(): Bottom = TODO()
val abbreviatedProperty: Bottom = TODO()
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    errors.sort();
    assert_eq!(errors, vec![
        (2, 21, "Unresolved label.".into()),
        (6, 27, "Target label does not denote a function.".into()),
        (11, 5, "'Nothing' return type cannot be specified with type alias.".into()),
        (12, 5, "'Nothing' property type cannot be specified with type alias.".into()),
    ]);
}

#[test]
fn explicit_expression_body_return_warning() {
    let source = r#"fun number(): Int = return 3
fun ordinaryReturn(): Int {
    run { return 1 }
}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error || d.factory == "REDUNDANT_RETURN")
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    errors.sort();
    assert_eq!(errors, vec![(1, 21, "Return is redundant when used as expression body.".into())]);
}

#[test]
fn expression_body_inline_return_language_versions() {
    use ktrs_sema::typesystem::LanguageVersion;
    let source = "fun edge() = run { return@edge 1 }\n";
    for (language_version, factory, severity, message) in [
        (LanguageVersion::KOTLIN_2_3, "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY_WARNING", Severity::Warning,
            "Return in function with expression body and without explicit return type. Use block body '{...}' or add an explicit return type. This will become an error in language version 2.5. See https://youtrack.jetbrains.com/issue/KTLC-288."),
        (LanguageVersion::KOTLIN_2_4, "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY_WARNING", Severity::Warning,
            "Return in function with expression body and without explicit return type. Use block body '{...}' or add an explicit return type. This will become an error in language version 2.5. See https://youtrack.jetbrains.com/issue/KTLC-288."),
        (LanguageVersion::KOTLIN_2_5, "RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY_AND_IMPLICIT_TYPE", Severity::Error,
            "Returns are prohibited in functions with expression body and without explicit return type. Use block body '{...}' or add an explicit return type."),
    ] {
        let project = build(
            &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings { language_version, ..Default::default() } }],
            &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
        ).resolve_all();
        assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
        let settings = DiagnosticSettings::default();
        let diagnostics: Vec<_> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
            .into_iter().filter(|d| d.factory.starts_with("RETURN_IN_FUNCTION_WITH_EXPRESSION_BODY"))
            .map(|d| (d.factory, d.severity, d.range(&project.trees[0]).expect("diagnostic position").0, messages::render_or_raw(d.factory, &d.args)))
            .collect();
        assert_eq!(diagnostics, vec![(factory, severity, 19, message.into())], "language {language_version:?}");
    }
}
