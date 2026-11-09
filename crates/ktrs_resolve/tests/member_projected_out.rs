//! Self-written regressions for MEMBER_PROJECTED_OUT: an argument whose expected type is captured
//! from an `out` / star projection of the receiver (`argumentTypeMismatch`), and the cached scopes
//! of local variable receivers (CacheLocalVariableScopes: `a.set(0, a.get(0))` captures `*` once)
//! (expectations confirmed with kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn projected_out_members_and_cached_local_variable_scopes() {
    let source = r#"data class SV<T>(val serializer: Foo<T>, val value: T)
interface Foo<E>
fun <T> enc(serializer: Foo<T>, value: T) {}
class A<T> { fun foo(vararg x: T) {} fun bar(x: T) {} }

val b: (SV<*>) -> Unit = { sv -> enc(sv.serializer, sv.value) }
val d: SV<*>.() -> Unit = { enc(this.serializer, this.value) }
fun test(a: Array<*>) { a.set(0, a.get(0)) }
fun different(a1: Array<*>, a2: Array<*>) { a1.set(0, a2.get(0)) }
fun stableVar(a1: Array<*>) { var tmp = a1; tmp.set(0, tmp.get(0)) }
fun unstable(a1: Array<*>, a2: Array<*>) { var tmp = a1; tmp.set(0.also { tmp = a2 }, tmp.get(0)) }
fun proj(a: A<out CharSequence>, s: A<*>) { a.foo("", ""); a.bar(""); s.bar("") }
"#;
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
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
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, d.factory.to_string())
        })
        .collect();
    errors.sort();
    let e = |l: usize, c: usize, f: &str| (l, c, f.to_string());
    assert_eq!(errors, vec![e(9, 55, "MEMBER_PROJECTED_OUT"), e(11, 87, "MEMBER_PROJECTED_OUT"), e(12, 51, "MEMBER_PROJECTED_OUT"), e(12, 55, "MEMBER_PROJECTED_OUT"), e(12, 66, "MEMBER_PROJECTED_OUT"), e(12, 77, "MEMBER_PROJECTED_OUT")]);
}
