//! Self-written regressions for `JvmTypeSpecificityComparator`: of Java overloads taking a
//! primitive and its wrapper (`f(boolean)` / `f(Boolean)`, as AssertJ's `assertThat`), a call
//! with a not-null Kotlin primitive takes the primitive one (expectations of kotlinc 2.4.21:
//! no diagnostics).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn primitive_overload_wins_over_wrapper_overload() {
    let java = r#"public class J {
    public static String assertThat(boolean actual) { return ""; }
    public static Integer assertThat(Boolean actual) { return 0; }
    public static <T> java.util.List<T> assertThat(T actual) { return null; }
    public static <T extends Comparable<? super T>> java.util.Set<T> assertThat(T actual) { return null; }
    public static String two(boolean actual) { return ""; }
    public static Integer two(Boolean actual) { return 0; }
    public static String num(int actual) { return ""; }
    public static Integer num(Integer actual) { return 0; }
    public static <T> java.util.List<T> num(T actual) { return null; }
}
"#;
    // The declared types select the overload: a wrong choice is a type mismatch.
    let kotlin = r#"fun f(b: Boolean, nb: Boolean?, i: Int, ni: Int?) {
    val a: String = J.assertThat(true)
    val c: String = J.assertThat(b)
    val d: String = J.two(b)
    val e: Int = J.two(nb)
    val g: String = J.num(1)
    val h: Set<String> = J.assertThat("s")
    val k: String = J.num(i)
    val l: Int = J.num(ni)
    val m: Int = J.assertThat(nb)
    val n: List<Any> = J.num(Any())
}
"#;
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: vec![("a.kt".into(), kotlin.into()), ("J.java".into(), java.into())],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let errors: Vec<String> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| messages::render_or_raw(d.factory, &d.args))
        .collect();
    assert_eq!(errors, Vec::<String>::new());
}
