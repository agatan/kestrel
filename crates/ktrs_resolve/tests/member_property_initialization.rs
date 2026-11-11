//! Self-written regressions for the initialization of member and top-level properties
//! (FirMemberPropertiesChecker / FirTopLevelPropertiesChecker with the class and file graphs:
//! MUST_BE_INITIALIZED*, UNINITIALIZED_VARIABLE, VAL_REASSIGNMENT, CAPTURED_MEMBER_VAL_INITIALIZATION,
//! NON_INLINE_MEMBER_VAL_INITIALIZATION; positions and messages of kotlinc 2.4.21): `init` blocks,
//! constructors delegating to each other, initializers reading members declared later (also in
//! properties without explicit type), lambdas, initializers that never complete, `lateinit`,
//! abstract, open and interface properties.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

const FACTORIES: &[&str] = &["MUST_BE_INITIALIZED", "UNINITIALIZED_VARIABLE", "VAL_REASSIGNMENT", "CAPTURED_MEMBER_VAL_INITIALIZATION", "NON_INLINE_MEMBER_VAL_INITIALIZATION", "MUST_BE_INITIALIZED_OR_BE_ABSTRACT", "MUST_BE_INITIALIZED_OR_BE_FINAL", "MUST_BE_INITIALIZED_OR_FINAL_OR_ABSTRACT"];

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
fn member_and_top_level_properties() {
    let source = r#"package probe

fun use(x: Any?) {}
inline fun inl(f: () -> Unit) { f() }
fun noinl(f: () -> Unit) { f() }

class A {
    val a: Int
    val b: Int
    init {
        a = 1
        use(b)
        b = 2
        a = 3
    }
}

class B {
    val x = y
    val y = 1
    val z = y
    val lazyRead by lazy { w }
    val w: Int = 2
    val f = { later }
    val later = 1
    fun m() = later
    val g: Int get() = later2
    val later2 = 1
}

class D(val p: Int) {
    val q: Int
    val r: Int = q
    init {
        q = p
    }
}

class E {
    val a: Int
    constructor() { a = 1 }
    constructor(x: Int) : this() { }
    constructor(x: String) { a = 2 }
}

class F {
    val a: Int
    constructor() { a = 1 }
    constructor(x: Int) { }
}

class G {
    val a: Int
    init {
        run { a = 1 }
    }
    val b: Int
    init {
        noinl { b = 1 }
    }
    val c: Int
    init {
        inl { c = 1 }
    }
    val d: Int
    init {
        listOf(1).forEach { d = it }
    }
}

class H {
    val a: Int
    fun f() { a = 1 }
    var b: Int
    fun g() { b = 1 }
    init { use(b) }
}

class I {
    val a: Int
    init {
        if (System.currentTimeMillis() > 0) a = 1
    }
    var b: Int
    init {
        if (System.currentTimeMillis() > 0) b = 1
    }
}

class J {
    val a = 1
    init {
        a = 2
        this.a = 3
    }
    val b: Int = 0
    val c = run { b = 1; 2 }
}

object O {
    val a: Int
    init { a = 1 }
    val b: Int
    val c = b
}

class K {
    val a: Int = TODO()
    val b: Int
}

class L {
    val a = TODO()
    val b: Int
}

class M {
    init { throw Exception() }
    val b: Int
}

class N {
    lateinit var a: String
    lateinit var b: String
    init {
        b = ""
        use(a)
    }
    var c: Int
        get() = 1
        set(v) {}
    var d: Int = 1
        private set
}

open class P {
    open val a: Int
    open var b: Int
    init {
        a = 1
        b = 2
    }
}

abstract class Q {
    abstract val a: Int
    val b: Int
    init { b = a }
}

interface R {
    val a: Int
    val b: Int get() = 1
}

class S {
    val a: Int
    val b = object {
        init { a = 1 }
    }
    val c: Int
    val d = object {
        fun f() { c = 1 }
    }
    val e: Int
    inner class In {
        init { e = 1 }
    }
}

enum class T(val v: Int) {
    X(1), Y(2);
    val w: Int
    init { w = v }
}

class U {
    val a: Int
    val b: Int
    init {
        try {
            a = 1
        } finally {
            b = 2
        }
    }
}

class V {
    companion object {
        val a: Int
        init { a = 1 }
        val b: Int
    }
}

val topA: Int
val topB = topC
val topC = 1
val topD = run { topA = 1; 2 }
var topE: Int
val topF: Int get() = 1
fun assignTop() { topA = 2 }
"#;
    let expected: &[(usize, usize, &str)] = &[
        (12, 13, "Variable 'b' must be initialized."),
        (14, 9, "'val' cannot be reassigned."),
        (19, 13, "Variable 'y' must be initialized."),
        (33, 18, "Variable 'q' must be initialized."),
        (47, 5, "Property must be initialized or be abstract."),
        (53, 5, "Property must be initialized or be abstract."),
        (55, 15, "'val' cannot be reassigned."),
        (57, 5, "Property must be initialized or be abstract."),
        (59, 17, "Initialization of captured member values is prohibited because of possible reassignments."),
        (61, 5, "Property must be initialized or be abstract."),
        (63, 15, "'val' cannot be reassigned."),
        (65, 5, "Property must be initialized or be abstract."),
        (67, 29, "'val' cannot be reassigned."),
        (72, 5, "Property must be initialized or be abstract."),
        (73, 15, "'val' cannot be reassigned."),
        (74, 5, "Property must be initialized or be abstract."),
        (76, 16, "Variable 'b' must be initialized."),
        (80, 5, "Property must be initialized or be abstract."),
        (84, 5, "Property must be initialized or be abstract."),
        (93, 9, "'val' cannot be reassigned."),
        (94, 14, "'val' cannot be reassigned."),
        (97, 19, "'val' cannot be reassigned."),
        (103, 5, "Property must be initialized or be abstract."),
        (104, 13, "Variable 'b' must be initialized."),
        (137, 10, "Property must be initialized, be final, or be abstract."),
        (138, 10, "Property must be initialized, be final, or be abstract."),
        (159, 16, "Initialization of captured member values must be inlined."),
        (161, 5, "Property must be initialized or be abstract."),
        (163, 19, "'val' cannot be reassigned."),
        (165, 5, "Property must be initialized or be abstract."),
        (167, 16, "'val' cannot be reassigned."),
        (193, 9, "Property must be initialized or be abstract."),
        (198, 12, "Variable 'topC' must be initialized."),
        (201, 1, "Property must be initialized."),
        (203, 19, "'val' cannot be reassigned."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}
