//! Self-written regression tests of the declaration checkers (classes, members, supertypes,
//! parameters, annotations); positions and messages confirmed with kotlinc 2.4.21
//! (`scripts/probe.sh`).
use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// The errors of `source` as (line, column, first line of the message), sorted.
fn errors(source: &str) -> Vec<(usize, usize, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("stdlib"), jdk_image().expect("JDK")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings { compiler_version: Some((2, 4, 21)), ..Default::default() };
    let mut errors: Vec<_> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .filter_map(|d| {
            let start = d.range(&project.trees[0])?.0 as usize;
            let line_start = source[..start].rfind('\n').map_or(0, |p| p + 1);
            // The first line of the message, like `scripts/probe.sh`.
            let message = messages::render_or_raw(d.factory, &d.args);
            Some((source[..start].matches('\n').count() + 1, start - line_start + 1, message.lines().next().unwrap_or_default().to_owned()))
        })
        .collect();
    errors.sort();
    errors.dedup();
    errors
}

fn e(line: usize, column: usize, message: &str) -> (usize, usize, String) {
    (line, column, message.to_owned())
}

/// A super call without a super type call entry constructs the first supertype that is a class
/// (`transformDelegatedConstructorCall`): its arguments are checked against that class.
#[test]
fn super_calls_without_super_type_call_entry_are_resolved() {
    let source = r#"open class A(val x: Int)
class B : A {
    constructor() : super("s")
    constructor(a: Int) : super(a)
}
interface I
class C : I, A {
    constructor() : super("s")
}
open class Fail : Exception {
    constructor(message: String) : super(message)
    constructor(message: String, cause: Throwable) : super(message, cause)
    constructor(code: Int) : super(code)
}
class Handler : Thread {
    constructor(block: () -> Unit) : super({ block() })
    constructor(name: String, block: () -> Unit) : super(Runnable { block() }, name)
}
"#;
    assert_eq!(
        errors(source),
        vec![
            e(3, 27, "Argument type mismatch: actual type is 'String', but 'Int' was expected."),
            e(8, 27, "Argument type mismatch: actual type is 'String', but 'Int' was expected."),
            e(13, 30, "None of the following candidates is applicable:"),
        ]
    );
}
