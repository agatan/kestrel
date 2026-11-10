//! Self-written regressions for FirOperatorModifierChecker (OperatorFunctionChecks): an explicit
//! `operator` on a function whose name or signature fits no operator convention is
//! INAPPLICABLE_OPERATOR_MODIFIER (positions and messages of kotlinc 2.4.21, which does not
//! check `operator fun equals` of anonymous objects).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn inapplicable_operator_modifiers() {
    let source = r#"import kotlin.reflect.KProperty

class A {
    operator fun plus(o: A, s: String = ""): A = this
    operator fun minus(vararg o: A): A = this
    operator fun foo(): Int = 1
    operator fun contains(x: Int): Int = 1
    operator fun getValue(thisRef: Any?, p: KProperty<*>, extra: Int): Int = 1
    suspend operator fun provideDelegate(thisRef: Any?, p: KProperty<*>): A = this
    operator fun inc(): String = ""
    operator fun component1(x: Int) = 1
    operator fun equals(other: A): Boolean = true
    operator fun compareTo(other: A): Int = 0
    override operator fun equals(other: Any?): Boolean = true
}

operator fun get(i: Int) = i
operator fun A.set(i: Int, v: Int = 0) {}
val anon = object { operator fun equals(other: Int): Boolean = true }
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings { compiler_version: Some((2, 4, 21)), ..DiagnosticSettings::default() };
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
    let e = |l: usize, c: usize, m: &str| (l, c, format!("'operator' modifier is not applicable to function: {m}."));
    assert_eq!(
        errors,
        [
            e(4, 5, "must have a single value parameter"),
            e(5, 5, "must not have varargs"),
            e(6, 5, "illegal function name"),
            e(7, 5, "must return 'Boolean'"),
            e(8, 5, "must have at most 2 value parameters"),
            e(9, 13, "must not be suspend"),
            e(10, 5, "receiver must be a supertype of the return type"),
            e(11, 5, "must have no value parameters"),
            e(12, 5, "must override 'equals()' in Any"),
            e(17, 1, "must be a member or an extension function"),
            e(18, 1, "last parameter must not have a default value or be a vararg"),
        ]
    );
}
