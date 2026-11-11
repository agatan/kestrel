//! Self-written regressions for FirPropertyInitializationChecker (INITIALIZATION_BEFORE_DECLARATION;
//! positions and messages of kotlinc 2.4.21): a property assigned by initialization code that
//! precedes its declaration, in classes and anonymous objects. Assignments after the declaration,
//! in functions, constructors, accessors and lambdas are part of the source and must not be
//! reported.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

const FACTORIES: &[&str] = &["INITIALIZATION_BEFORE_DECLARATION"];

/// (line, column, message) of the diagnostics of [`FACTORIES`] in `source`, without repetitions
/// (kotlinc prints a repeated message once).
fn reported(source: &str) -> Vec<(usize, usize, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut found: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| FACTORIES.contains(&d.factory))
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

#[test]
fn initialization_before_declaration() {
    let source = r#"package probe

fun use(x: Any?) {}

class A {
    init {
        a = 1
        this.b = 2
    }
    val a: Int
    val b: Int
    val c: Int = run { d = 3; 4 }
    var d: Int
    val e = object {
        init {
            f = 5
            g = 6
        }
        val g: Int
    }
    val f: Int
    fun later() { h = 7 }
    var h: Int = 0
    constructor() { i = 8 }
    val i: Int
    val j = { k = 9 }
    var k: Int = 0
    val l: Int
        get() { m = 10; return 1 }
    var m: Int = 0
    init {
        class Local { init { n = 11 } }
    }
    var n: Int = 0
}

class B {
    val a: Int
    init { a = 1 }
    var b: Int = 0
    init { b = 2 }
}

fun local() {
    val o = object {
        init { p = 1 }
        val p: Int
    }
    use(o)
}
"#;
    let expected: &[(usize, usize, &str)] = &[
        (7, 9, "Variable cannot be initialized before declaration."),
        (8, 9, "Variable cannot be initialized before declaration."),
        (16, 13, "Variable cannot be initialized before declaration."),
        (17, 13, "Variable cannot be initialized before declaration."),
        (46, 16, "Variable cannot be initialized before declaration."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}
