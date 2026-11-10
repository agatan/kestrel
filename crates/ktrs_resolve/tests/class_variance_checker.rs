//! Self-written regressions for FirClassVarianceChecker (TYPE_VARIANCE_CONFLICT_ERROR; positions
//! and messages of kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn type_variance_conflicts() {
    let source = r#"
class In<in T>
class Out<out T>
class C<in I, out O, X>(var p: O) {
    fun f1(i: I): O = TODO()
    fun f2(o: O): I = TODO()
    val f3: In<O>? = null
    val f4: Out<I>? = null
    var f5: O? = null
    fun <U : O> f6() {}
    val f7 = f8()
    fun f8(): In<Out<O>> = TODO()
    private fun f9(o: O) {}
    fun f10(f: (I) -> O, g: (O) -> I) {}
}
interface D<out T> : Comparable<T>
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
    let e = |l: usize, c: usize, m: &str| (l, c, format!("{m}."));
    assert_eq!(
        errors,
        [
            e(4, 32, "Type parameter 'O' is declared as 'out' but occurs in 'invariant' position in type 'O (of class C<in I, out O, X>)'"),
            e(6, 15, "Type parameter 'O' is declared as 'out' but occurs in 'in' position in type 'O (of class C<in I, out O, X>)'"),
            e(6, 19, "Type parameter 'I' is declared as 'in' but occurs in 'out' position in type 'I (of class C<in I, out O, X>)'"),
            e(7, 16, "Type parameter 'O' is declared as 'out' but occurs in 'in' position in type 'In<O (of class C<in I, out O, X>)>?'"),
            e(8, 17, "Type parameter 'I' is declared as 'in' but occurs in 'out' position in type 'Out<I (of class C<in I, out O, X>)>?'"),
            e(9, 13, "Type parameter 'O' is declared as 'out' but occurs in 'invariant' position in type 'O? (of class C<in I, out O, X>)'"),
            e(10, 14, "Type parameter 'O' is declared as 'out' but occurs in 'in' position in type 'O (of class C<in I, out O, X>)'"),
            e(11, 5, "Type parameter 'O' is declared as 'out' but occurs in 'in' position in type 'In<Out<O (of class C<in I, out O, X>)>>'"),
            e(12, 22, "Type parameter 'O' is declared as 'out' but occurs in 'in' position in type 'In<Out<O (of class C<in I, out O, X>)>>'"),
            e(14, 17, "Type parameter 'I' is declared as 'in' but occurs in 'out' position in type '(I (of class C<in I, out O, X>)) -> O (of class C<in I, out O, X>)'"),
            e(14, 23, "Type parameter 'O' is declared as 'out' but occurs in 'in' position in type '(I (of class C<in I, out O, X>)) -> O (of class C<in I, out O, X>)'"),
            e(16, 33, "Type parameter 'T' is declared as 'out' but occurs in 'in' position in type 'Comparable<T (of interface D<out T>)>'"),
        ]
    );
}
