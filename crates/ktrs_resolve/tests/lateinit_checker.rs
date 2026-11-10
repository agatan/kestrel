//! Self-written regressions for FirInapplicableLateinitChecker (INAPPLICABLE_LATEINIT_MODIFIER;
//! positions and messages of kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn inapplicable_lateinit_modifiers() {
    let source = r#"@JvmInline value class V(val x: String)

abstract class A {
    lateinit val a: String
    lateinit var b: String?
    lateinit var c: Int
    lateinit var d: String = ""
    lateinit var e: V
    lateinit var f: UInt
    abstract lateinit var g: String
    lateinit var h: String
        get() = ""
    lateinit var String.i: String
    fun local() {
        lateinit var j: Int
        lateinit var k: String
        k = ""
        j = 1
    }
}
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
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
    let e = |l: usize, c: usize, m: &str| (l, c, format!("'lateinit' modifier {m}."));
    assert_eq!(
        errors,
        [
            e(4, 5, "is allowed only on mutable properties"),
            e(5, 5, "is not allowed on properties of a type with nullable upper bound"),
            e(6, 5, "is not allowed on properties of primitive types"),
            e(7, 5, "is not allowed on properties with initializer"),
            e(8, 5, "is not allowed on properties of inline class types"),
            e(9, 5, "is not allowed on properties of unsigned types"),
            e(10, 14, "is not allowed on abstract properties"),
            e(11, 5, "is not allowed on properties with a custom getter or setter"),
            e(13, 5, "is not allowed on extension properties"),
            e(15, 9, "is not allowed on local variables of primitive types"),
        ]
    );
}
