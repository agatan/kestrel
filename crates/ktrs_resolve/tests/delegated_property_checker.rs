//! Self-written regressions for FirDelegatedPropertyChecker: errors of the `getValue` / `setValue`
//! calls of delegated property accessors are reported on the delegate as
//! DELEGATE_SPECIAL_FUNCTION_* (ErrorNodeDiagnosticCollectorComponent skips them), and a
//! `getValue` result that is not a subtype of the property type is
//! DELEGATE_SPECIAL_FUNCTION_RETURN_TYPE_MISMATCH (messages of kotlinc 2.4.21).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

#[test]
fn delegate_accessor_errors_are_reported_on_the_delegate() {
    let source = r#"import kotlin.reflect.KProperty

class NoOps
class GetOnly { operator fun getValue(thisRef: Any?, p: KProperty<*>): String = "" }
class WrongSet<T, R> {
    operator fun getValue(thisRef: R, p: KProperty<*>): T = TODO()
    operator fun setValue(i: Int, j: Any, k: Int) {}
}
class Ambiguous {
    operator fun getValue(thisRef: Any?, p: KProperty<*>): Int = 1
    operator fun <T> getValue(thisRef: T, p: KProperty<*>): Int = 1
}

class A {
    val a: Int by NoOps()
    var b: String by GetOnly()
    var c: String by WrongSet()
    val d: Int by GetOnly()
    val e: Int by Ambiguous()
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
    // kotlinc renders the property reference argument of an unresolved call as
    // `KProperty1<*, *>` / `KMutableProperty1<*, *>`; ktrs gives the resolved reference type, so
    // only the start of those two messages is compared.
    let missing_get = "Type 'NoOps' has no method 'getValue(A, KProperty1<";
    let missing_set = "Type 'GetOnly' has no method 'setValue(A, KMutableProperty1<";
    assert_eq!(errors.len(), 4, "{errors:#?}");
    assert!(errors[0].0 == 15 && errors[0].1 == 16 && errors[0].2.starts_with(missing_get) && errors[0].2.ends_with(">)', so it cannot serve as a delegate."), "{errors:#?}");
    assert!(errors[1].0 == 16 && errors[1].1 == 19 && errors[1].2.starts_with(missing_set) && errors[1].2.ends_with(">, String)', so it cannot serve as a delegate for var (read-write property)."), "{errors:#?}");
    let e = |l: usize, c: usize, m: &str| (l, c, m.to_string());
    assert_eq!(
        errors[2..],
        [
            e(17, 19, "Property delegate must have a 'setValue(A, KMutableProperty1<A, String>, String)' method. None of the following functions is applicable:\nfun setValue(i: Int, j: Any, k: Int): Unit"),
            e(18, 16, "Function 'getValue' of property delegate is expected to return 'Int', but returns 'String'."),
        ]
    );
}
