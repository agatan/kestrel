//! Contracts of library and source functions applied by data flow analysis (smart casts) and
//! call completion (invocation kinds of lambda arguments).

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::checkers::check_files;
use ktrs_resolve::checkers::factory::DiagnosticSettings;
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// Diagnostics (factory, text) of resolving `src` with kotlin-stdlib (`None` without stdlib).
fn diagnostics(src: &str) -> Option<Vec<(&'static str, String)>> {
    let cp: Vec<_> = stdlib_jar().into_iter().collect();
    if cp.is_empty() {
        eprintln!("skip: kotlin-stdlib missing");
        return None;
    }
    let m = MemoryModule {
        name: "m".into(),
        files: vec![("a.kt".into(), src.into())],
        dependencies: vec![],
        friends: vec![],
        language: LanguageVersionSettings { language_version: ktrs_sema::typesystem::LanguageVersion { major: 2, minor: 3 }, ..Default::default() },
    };
    let p = build(&[m], &cp).resolve_all();
    let settings = DiagnosticSettings::default();
    let trees = &p.trees;
    let checked = check_files(p.phase, &|f: FileId| &trees[f.idx()], &[FileId::new(0)], &|_| &settings, p.diagnostics.iter().map(|(d, _)| d.clone()).collect());
    Some(checked.iter().map(|d| (d.factory, d.range(&trees[0]).map(|(s, e)| src[s as usize..e as usize].to_string()).unwrap_or_default())).collect())
}

fn assert_clean(src: &str) {
    if let Some(d) = diagnostics(src) {
        let relevant: Vec<_> = d.iter().filter(|(f, _)| matches!(*f, "UNSAFE_CALL" | "ARGUMENT_TYPE_MISMATCH" | "UNRESOLVED_REFERENCE" | "VAL_REASSIGNMENT" | "UNINITIALIZED_VARIABLE" | "CAPTURED_VAL_INITIALIZATION" | "SMARTCAST_IMPOSSIBLE")).collect();
        assert!(relevant.is_empty(), "{relevant:?}");
    }
}

fn assert_reports(src: &str, factory: &str) {
    if let Some(d) = diagnostics(src) {
        assert!(d.iter().any(|(f, _)| *f == factory), "expected {factory}: {d:?}");
    }
}

#[test]
fn returns_false_implies_not_null() {
    assert_clean("fun f(s: String?): Int { if (!s.isNullOrBlank()) return s.length; return 0 }\n");
    assert_clean("fun f(s: String?): Int = if (s.isNullOrEmpty()) 0 else s.length\n");
    assert_clean("fun g(x: String) {}\nfun f(s: String?) { if (!s.isNullOrBlank()) g(s) }\n");
}

#[test]
fn require_and_check() {
    assert_clean("fun f(x: String?): Int { requireNotNull(x); return x.length }\n");
    assert_clean("fun f(x: String?): Int { checkNotNull(x); return x.length }\n");
    assert_clean("fun f(x: String?): Int { require(x != null); return x.length }\n");
    assert_clean("fun f(x: Any?): Int { check(x is String); return x.length }\n");
    assert_clean("fun f(x: String?): Int = requireNotNull(x).length\n");
}

#[test]
fn without_contract_still_unsafe() {
    assert_reports("fun r(b: Boolean) {}\nfun f(x: String?): Int { r(x != null); return x.length }\n", "UNSAFE_CALL");
}

#[test]
fn calls_in_place() {
    assert_clean("fun f(): Int { val v: Int; run { v = 1 }; return v }\n");
    assert_clean("fun f(s: String?): Int { var n = 0; s?.let { n = it.length }; return n }\n");
    assert_clean("fun f(x: String?): Int { val y: String; x.also { y = \"\" }; return y.length }\n");
    assert_clean("fun f(p: String?) { var s: String? = p; if (s != null) { run { s.length }; s = null } }\n");
    assert_clean("fun f(p: String?) { var s: String? = p; if (s != null) { listOf(1).forEach { s.length }; s = null } }\n");
}

#[test]
fn captured_var_smart_cast_needs_in_place_lambda() {
    assert_reports("fun h(f: () -> Unit) {}\nfun f(p: String?) { var s: String? = p; if (s != null) { h { s.length }; s = null } }\n", "SMARTCAST_IMPOSSIBLE");
}

/// `callsInPlace` of a secondary constructor applies to the lambda arguments of its calls
/// (also through a type alias); other effects of constructors are not applied by kotlinc.
#[test]
fn source_constructor_contracts() {
    let classes = "import kotlin.contracts.*\n\
         class Once { @OptIn(ExperimentalContracts::class) constructor(block: () -> Unit) { contract { callsInPlace(block, InvocationKind.EXACTLY_ONCE) }; block() } }\n\
         class Plain { constructor(block: () -> Unit) { block() } }\n\
         class Checked { @OptIn(ExperimentalContracts::class) constructor(x: Any?) { contract { returns() implies (x != null) }; if (x == null) error(\"null\") } }\n\
         typealias OnceAlias = Once\n";
    assert_clean(&format!("{classes}fun f(p: String?) {{ var s: String? = p; if (s != null) {{ Once {{ s.length }}; s = null }} }}\n"));
    assert_clean(&format!("{classes}fun f(p: String?) {{ var s: String? = p; if (s != null) {{ OnceAlias {{ s.length }}; s = null }} }}\n"));
    assert_clean(&format!("{classes}fun f(): Int {{ val v: Int; Once {{ v = 1 }}; return v }}\n"));
    assert_clean(&format!("{classes}fun f(): Int {{ val v: Int; OnceAlias {{ v = 1 }}; return v }}\n"));
    assert_reports(&format!("{classes}fun f(p: String?) {{ var s: String? = p; if (s != null) {{ Plain {{ s.length }}; s = null }} }}\n"), "SMARTCAST_IMPOSSIBLE");
    assert_reports(&format!("{classes}fun f(x: String?): Int {{ Checked(x); return x.length }}\n"), "UNSAFE_CALL");
}

#[test]
fn source_contracts() {
    assert_clean(
        "import kotlin.contracts.*\n\
         @OptIn(ExperimentalContracts::class)\n\
         fun isOk(x: Any?): Boolean { contract { returns(true) implies (x is String) }; return x is String }\n\
         fun f(x: Any?): Int = if (isOk(x)) x.length else 0\n",
    );
    assert_clean(
        "import kotlin.contracts.*\n\
         @OptIn(ExperimentalContracts::class)\n\
         fun <T : Any> notNull(x: T?): T { contract { returns() implies (x != null) }; return x!! }\n\
         fun f(x: String?): Int { notNull(x); return x.length }\n",
    );
    assert_clean(
        "import kotlin.contracts.*\n\
         @OptIn(ExperimentalContracts::class)\n\
         inline fun once(block: () -> Unit) { contract { callsInPlace(block, InvocationKind.EXACTLY_ONCE) }; block() }\n\
         fun f(): Int { val v: Int; once { v = 1 }; return v }\n\
         fun g(p: String?) { var s: String? = p; if (s != null) { once { s.length }; s = null } }\n",
    );
    assert_clean(
        "import kotlin.contracts.*\n\
         class A { @OptIn(ExperimentalContracts::class) fun String?.ok(): Boolean { contract { returns(true) implies (this@ok != null) }; return this != null } }\n\
         fun A.f(x: String?): Int = if (x.ok()) x.length else 0\n",
    );
}

