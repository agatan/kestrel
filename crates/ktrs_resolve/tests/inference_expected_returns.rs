//! Inference uses fixed lambda returns and bottom-typed safe-call receivers.
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule, ResolvedProject};
use ktrs_resolve::session::LanguageVersionSettings;

fn resolve(source: &str) -> ResolvedProject {
    let module = MemoryModule {
        name: "sample".into(),
        files: vec![("sample.kt".into(), source.into())],
        dependencies: vec![],
        friends: vec![],
        language: LanguageVersionSettings::default(),
    };
    let cp = vec![
        stdlib_jar().expect("Kotlin stdlib required"),
        jdk_image().expect("JDK required"),
    ];
    let p = build(&[module], &cp).resolve_all();
    assert!(p.internal_errors.is_empty(), "{:?}", p.internal_errors);
    p
}
fn clean(source: &str) -> ResolvedProject {
    let p = resolve(source);
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    p
}

#[test]
fn labeled_return_uses_fixed_generic_receiver_lambda_return() {
    let p = clean(
        r#"
class Call
class Stub<T, B>
class Answer<T, B> { fun <A> firstArg(): A = TODO() }
fun <T> every(block: () -> T): Stub<T, Unit> = TODO()
fun <T, B> Stub<T, B>.answers(answer: Answer<T, B>.(Call) -> T) {}
fun <T> any(): T = TODO()
class Repository { fun find(ids: List<Int>): Map<Int, List<Int>> = TODO() }
fun sample(repo: Repository) {
    every { repo.find(any()) }.answers {
        val ids = firstArg<List<Int>>()
        if (ids.isEmpty()) return@answers emptyMap()
        mapOf(1 to ids)
    }
}
"#,
    );
    let int = ktrs_sema::typesystem::type_utils::standard_types().int;
    let list = ktrs_sema::types::TypeId::class(
        ktrs_sema::name::ClassId::from_string("kotlin/collections/List"),
        vec![ktrs_sema::types::Projection::Invariant(int)],
        false,
    );
    assert_arguments(&p, "emptyMap", &[int, list]);
}

#[test]
fn contract_null_smartcast_safe_call_preserves_receiver_type() {
    let p = clean(
        r#"
import kotlin.contracts.*
@OptIn(ExperimentalContracts::class)
fun Any?.shouldBeNull() { contract { returns() implies (this@shouldBeNull == null) } }
fun sample(ref: java.util.concurrent.atomic.AtomicReference<java.io.IOException?>): String {
    val f: java.io.IOException? = ref.get()
    f.shouldBeNull()
    return f?.javaClass?.simpleName ?: "none"
}
"#,
    );
    assert_arguments(
        &p,
        "javaClass",
        &[ktrs_sema::types::TypeId::class(
            ktrs_sema::name::ClassId::from_string("java/io/IOException"),
            vec![],
            false,
        )],
    );
}

fn assert_arguments(p: &ResolvedProject, name: &str, expected: &[ktrs_sema::types::TypeId]) {
    use ktrs_sema::hir::{BodyId, ExprKind, FileId, Reference};
    let file = p.phase.r.hir_file(FileId::new(0));
    let mut found = 0;
    for i in 0..file.bodies.len() {
        let Some(body) = p.phase.resolved(file.id, BodyId::new(i as u32)) else {
            continue;
        };
        for expr in &body.arena.exprs {
            let access = match &expr.kind {
                ExprKind::Call {
                    callee: Reference::ResolvedNamed { name: n, .. },
                    resolved: Some(a),
                    ..
                }
                | ExprKind::QualifiedAccess {
                    callee: Reference::ResolvedNamed { name: n, .. },
                    resolved: Some(a),
                    ..
                } if n.as_str() == name => a,
                _ => continue,
            };
            let args: Vec<_> = access
                .type_arguments
                .iter()
                .map(|p| p.type_or_none().expect("inferred argument"))
                .collect();
            assert_eq!(args, expected, "{name}");
            found += 1;
        }
    }
    assert_eq!(found, 1, "completed {name}");
}

#[test]
fn unconstrained_call_still_reports_cannot_infer() {
    let p = resolve("fun <T> unknown(): T = TODO()\nfun sample() { unknown() }");
    assert_eq!(p.diagnostics.len(), 1, "{:?}", p.diagnostics);
    assert_eq!(p.diagnostics[0].0.factory, "CANNOT_INFER_PARAMETER_TYPE");
    assert_eq!(p.diagnostics[0].0.args, ["T"]);
}

#[test]
fn source_extension_property_on_null_smartcast_safe_call() {
    let p = clean(
        r#"
class Token<T>
val <T : Any> T.token: Token<T> get() = TODO()
fun sample(value: String?) {
    if (value == null) {
        val token = value?.token
    }
}
"#,
    );
    assert_arguments(
        &p,
        "token",
        &[ktrs_sema::typesystem::type_utils::standard_types().string],
    );
}

#[test]
fn genuinely_bottom_typed_safe_call_infers_nothing() {
    let p = clean(
        r#"
class Token<T>
val <T : Any> T.token: Token<T> get() = TODO()
fun sample(value: Nothing?) { val token = value?.token }
"#,
    );
    assert_arguments(
        &p,
        "token",
        &[ktrs_sema::typesystem::type_utils::standard_types().nothing],
    );
}
