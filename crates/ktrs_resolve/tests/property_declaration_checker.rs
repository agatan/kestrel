//! Self-written regressions for `checkProperty` / `checkPropertyInitializer` of
//! FirMemberPropertiesChecker and FirTopLevelPropertiesChecker (positions and messages of kotlinc
//! 2.4.21): initializers, delegates and backing fields where a property cannot have them
//! (interfaces, abstract, extension, getter-only properties), properties without type, private
//! and `open` interface properties, UNNECESSARY_LATEINIT. Legal declarations are part of the
//! sources and must not be reported.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

const FACTORIES: &[&str] = &["MUST_BE_INITIALIZED", "MUST_BE_INITIALIZED_OR_BE_ABSTRACT", "MUST_BE_INITIALIZED_OR_BE_FINAL", "MUST_BE_INITIALIZED_OR_FINAL_OR_ABSTRACT", "PROPERTY_INITIALIZER_IN_INTERFACE", "PRIVATE_PROPERTY_IN_INTERFACE", "DELEGATED_PROPERTY_IN_INTERFACE", "BACKING_FIELD_IN_INTERFACE", "ABSTRACT_PROPERTY_IN_NON_ABSTRACT_CLASS", "PROPERTY_INITIALIZER_NO_BACKING_FIELD", "LATEINIT_PROPERTY_WITHOUT_TYPE", "EXTENSION_PROPERTY_WITH_BACKING_FIELD", "EXTENSION_PROPERTY_MUST_HAVE_ACCESSORS_OR_BE_ABSTRACT", "ABSTRACT_PROPERTY_WITH_INITIALIZER", "ABSTRACT_DELEGATED_PROPERTY", "ABSTRACT_PROPERTY_WITHOUT_TYPE", "PROPERTY_WITH_NO_TYPE_NO_INITIALIZER", "UNNECESSARY_LATEINIT", "REDUNDANT_OPEN_IN_INTERFACE"];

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
fn property_declarations() {
    let source = r#"package probe

interface I {
    val a: Int = 1
    val b: Int
    val c: Int get() = 1
    private val d: Int
    private val e: Int get() = 1
    val f: Int by lazy { 1 }
    abstract val h: Int
    var i: Int
        get() = 1
        set(value) {}
    val j: Int
        get() = field
}

class C {
    abstract val a: Int
    val b: Int = 1
        get() = 2
    val c: Int = 1
        get() = field
    val d
    val e get() = 1
    lateinit var f
    val String.g: Int = 1
    val String.h: Int
    val String.i: Int get() = 1
    var String.j: Int
        get() = 1
    var k: Int = 1
        set(value) {}
    var l: Int
        set(value) {}
    var m: Int
        get() = 1
        set(value) {}
    var n: Int
        get() = field
        set(value) { field = value }
    val o: Int
        get() = 1
}

abstract class A {
    abstract val a: Int = 1
    abstract val b: Int by lazy { 1 }
    abstract val c
    abstract var d: Int
    open val e: Int
    open val f: Int = 1
    val g: Int
}

object O {
    val a: Int
    const val b: Int = 1
}

enum class E {
    X;
    abstract val a: Int
    val b: Int
}

val top1
val top2: Int = 1
    get() = 2
val String.top3: Int = 1
lateinit var top4: String
lateinit var top5: Int
val top6 by lazy { 1 }
var top7: Int
    set(value) {}

fun local() {
    val x
    val y: Int
    lateinit var z: String
}

annotation class Ann(val x: Int)
data class D(val x: Int, var y: String)
external val ext: Int
"#;
    let expected: &[(usize, usize, &str)] = &[
        (4, 18, "Property initializers in interfaces are prohibited."),
        (7, 5, "Abstract property in interface cannot be private."),
        (9, 19, "Delegated properties in interfaces are prohibited."),
        (14, 5, "Property in interface cannot have a backing field."),
        (19, 5, "Abstract property 'a' in non-abstract class 'C'."),
        (20, 18, "Initializer is prohibited here because this property has no backing field."),
        (24, 5, "Property must be initialized or be abstract."),
        (26, 14, "'lateinit' property must have an explicit type."),
        (27, 25, "Extension property cannot be initialized because it has no backing field."),
        (28, 5, "Extension property must have accessors or be abstract."),
        (30, 5, "Extension property must have accessors or be abstract."),
        (34, 5, "Property must be initialized."),
        (39, 5, "Property must be initialized."),
        (47, 27, "Property with initializer cannot be abstract."),
        (48, 28, "Delegated property cannot be abstract."),
        (49, 14, "Abstract property must have an explicit type."),
        (51, 10, "Property must be initialized or be abstract."),
        (53, 5, "Property must be initialized or be abstract."),
        (57, 5, "Property must be initialized or be abstract."),
        (64, 5, "Property must be initialized or be abstract."),
        (67, 1, "Property must be initialized."),
        (68, 17, "Initializer is prohibited here because this property has no backing field."),
        (70, 24, "Extension property cannot be initialized because it has no backing field."),
        (74, 1, "Property must be initialized."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}

#[test]
fn unnecessary_lateinit() {
    let source = r#"package probe

class Late {
    lateinit var a: String
    lateinit var b: String
    lateinit var c: String
    init {
        b = ""
    }
    constructor() { c = "" }
    constructor(x: Int) { c = "x" }
    fun later() { a = "" }
}

class Late2 {
    lateinit var a: String
    init {
        if (System.currentTimeMillis() > 0) a = ""
    }
    @Transient lateinit var t: String
    init { t = "" }
}

interface Open {
    open val a: Int
}
"#;
    let expected: &[(usize, usize, &str)] = &[
        (5, 5, "'lateinit' is unnecessary: definitely initialized in constructors."),
        (6, 5, "'lateinit' is unnecessary: definitely initialized in constructors."),
        (25, 5, "Modifier 'open' is redundant for abstract interface members."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}
