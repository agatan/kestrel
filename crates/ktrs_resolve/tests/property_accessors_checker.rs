//! Self-written regressions for FirPropertyAccessorsTypesChecker (positions and messages of
//! kotlinc 2.4.21, the same for 2.3.21): accessor visibilities, accessor types, setters of
//! `val`s, accessors of abstract and delegated properties. The second source is valid code that
//! looks like these mistakes (kotlinc reports nothing for it) and must stay silent.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

const FACTORIES: &[&str] = &[
    "GETTER_VISIBILITY_DIFFERS_FROM_PROPERTY_VISIBILITY",
    "ABSTRACT_PROPERTY_WITH_GETTER",
    "WRONG_GETTER_RETURN_TYPE",
    "VAL_WITH_SETTER",
    "SETTER_VISIBILITY_INCONSISTENT_WITH_PROPERTY_VISIBILITY",
    "PRIVATE_SETTER_FOR_ABSTRACT_PROPERTY",
    "PRIVATE_SETTER_FOR_OPEN_PROPERTY",
    "ABSTRACT_PROPERTY_WITH_SETTER",
    "WRONG_SETTER_PARAMETER_TYPE",
    "WRONG_SETTER_RETURN_TYPE",
    "ACCESSOR_FOR_DELEGATED_PROPERTY",
];

/// All diagnostics of `source` as (line, column, factory, message), sorted.
fn reported(source: &str) -> Vec<(usize, usize, &'static str, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut found: Vec<(usize, usize, &'static str, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, d.factory, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

#[test]
fn accessor_mistakes() {
    let source = r#"package probe

import kotlin.reflect.KProperty

class Del {
    operator fun getValue(t: Any?, p: KProperty<*>): Int = 1
    operator fun setValue(t: Any?, p: KProperty<*>, v: Int) {}
}

open class A {
    val a: Int = 1
        private get
    var b: Int = 1
        protected get
        public set
    private var c: Int = 1
        public set
    protected var d: Int = 1
        internal set
    internal var e: Int = 1
        protected set
    val f: Int = 1
        set(value) {}
    val g: Int
        get(): String = "x"
    var h: Int = 1
        set(value: String) {}
    var i: Int = 1
        set(value): Int { field = value; return 1 }
    open var j: Int = 1
        private set
    var k: Int = 1
        private set
    val l: Int by Del()
        get() = 1
    var m: Int by Del()
        get
        set(value) {}
    val n: List<Int>
        get(): List<Int> = emptyList()
    val o: List<Int>
        get(): MutableList<Int> = mutableListOf()
    var p: String? = null
        set(value: String) { field = value }
    var q: Int = 1
        set(vararg value) {}
    lateinit val r: String
        set(value) {}
}

abstract class B {
    abstract val a: Int
        get() = 1
    abstract var b: Int
        private set
    abstract var c: Int
        set(value) {}
    abstract var d: Int
        protected set
    open var e: Int = 1
        protected set
}

interface I {
    val a: Int
        get() = 1
    var b: Int
        private set
    abstract val c: Int
        get() = 2
}

final class F {
    open var a: Int = 1
        private set
}

enum class E {
    X;
    open var a: Int = 1
        private set
}

object O {
    open var a: Int = 1
        private set
}

val top: Int = 1
    private get
var top2: Int = 1
    set(value: Long) {}
private var top3: Int = 1
    public set
val top4: Int
    get(): Long = 1L
typealias U = Unit
var top5: Int = 1
    set(value): U {}

fun local() {
    val x: Int by Del()
    var y: Int by Del()
}
"#;
    let expected: Vec<(usize, usize, &str, &str)> = vec![
        (12, 9, "GETTER_VISIBILITY_DIFFERS_FROM_PROPERTY_VISIBILITY", "Getter visibility must be the same as property visibility."),
        (14, 9, "GETTER_VISIBILITY_DIFFERS_FROM_PROPERTY_VISIBILITY", "Getter visibility must be the same as property visibility."),
        (17, 9, "SETTER_VISIBILITY_INCONSISTENT_WITH_PROPERTY_VISIBILITY", "Setter visibility cannot be more permissive than property visibility."),
        (19, 9, "SETTER_VISIBILITY_INCONSISTENT_WITH_PROPERTY_VISIBILITY", "Setter visibility cannot be more permissive than property visibility."),
        (21, 9, "SETTER_VISIBILITY_INCONSISTENT_WITH_PROPERTY_VISIBILITY", "Setter visibility cannot be more permissive than property visibility."),
        (23, 9, "VAL_WITH_SETTER", "A 'val' property cannot have a setter."),
        (25, 16, "WRONG_GETTER_RETURN_TYPE", "Getter return type must be equal to the type of the property, i.e. 'Int'."),
        (27, 20, "WRONG_SETTER_PARAMETER_TYPE", "Setter parameter type must be equal to the type of the property, i.e. 'Int'."),
        (29, 21, "WRONG_SETTER_RETURN_TYPE", "Setter return type must be 'Unit'."),
        (31, 9, "PRIVATE_SETTER_FOR_OPEN_PROPERTY", "Private setters for open properties are prohibited."),
        (35, 9, "ACCESSOR_FOR_DELEGATED_PROPERTY", "Delegated property cannot have accessors with non-default implementations."),
        (38, 9, "ACCESSOR_FOR_DELEGATED_PROPERTY", "Delegated property cannot have accessors with non-default implementations."),
        (42, 16, "WRONG_GETTER_RETURN_TYPE", "Getter return type must be equal to the type of the property, i.e. 'List<Int>'."),
        (44, 20, "WRONG_SETTER_PARAMETER_TYPE", "Setter parameter type must be equal to the type of the property, i.e. 'String?'."),
        (48, 9, "VAL_WITH_SETTER", "A 'val' property cannot have a setter."),
        (53, 9, "ABSTRACT_PROPERTY_WITH_GETTER", "Property with getter implementation cannot be abstract."),
        (55, 9, "PRIVATE_SETTER_FOR_ABSTRACT_PROPERTY", "Private setters for abstract properties are prohibited."),
        (57, 9, "ABSTRACT_PROPERTY_WITH_SETTER", "Property with setter implementation cannot be abstract."),
        (68, 9, "PRIVATE_SETTER_FOR_ABSTRACT_PROPERTY", "Private setters for abstract properties are prohibited."),
        (70, 9, "ABSTRACT_PROPERTY_WITH_GETTER", "Property with getter implementation cannot be abstract."),
        (81, 9, "PRIVATE_SETTER_FOR_OPEN_PROPERTY", "Private setters for open properties are prohibited."),
        (90, 5, "GETTER_VISIBILITY_DIFFERS_FROM_PROPERTY_VISIBILITY", "Getter visibility must be the same as property visibility."),
        (92, 16, "WRONG_SETTER_PARAMETER_TYPE", "Setter parameter type must be equal to the type of the property, i.e. 'Int'."),
        (94, 5, "SETTER_VISIBILITY_INCONSISTENT_WITH_PROPERTY_VISIBILITY", "Setter visibility cannot be more permissive than property visibility."),
        (96, 12, "WRONG_GETTER_RETURN_TYPE", "Getter return type must be equal to the type of the property, i.e. 'Int'."),
    ];
    let found: Vec<_> = reported(source).into_iter().filter(|d| FACTORIES.contains(&d.2)).collect();
    let found: Vec<(usize, usize, &str, &str)> = found.iter().map(|(l, c, f, m)| (*l, *c, *f, m.as_str())).collect();
    assert_eq!(found, expected);
}

#[test]
fn valid_accessors() {
    let source = r#"package probe

import kotlin.reflect.KProperty

class Del {
    operator fun getValue(t: Any?, p: KProperty<*>): Int = 1
    operator fun setValue(t: Any?, p: KProperty<*>, v: Int) {}
}

typealias Text = String
typealias Nothingness = Unit

interface Named {
    val name: String
    var size: Int
    val upper: String get() = name.uppercase()
    var both: Int
        get() = size
        set(value) { size = value }
}

abstract class Base : Named {
    abstract var count: Int
        protected set
    abstract val label: String
    open var open1: Int = 0
        protected set
    open var open2: Int = 0
        internal set
    var closed: Int = 0
        private set
    protected var prot: Int = 0
        private set
    internal var intern: Int = 0
        private set
    private var priv: Int = 0
        private set
    public var pub: Int = 0
        public get
        public set
    protected var prot2: Int = 0
        protected get
        protected set
    val typed: Text
        get(): String = "x"
    var typed2: List<Int> = emptyList()
        get(): List<Int> = field
        set(value: List<Int>) { field = value }
    var unitSetter: Int = 0
        set(value): Unit { field = value }
    var aliasUnitSetter: Int = 0
        set(value): Nothingness { field = value }
    var nullable: String? = null
        set(value: String?) { field = value }
    val delegated: Int by Del()
    var delegatedVar: Int by Del()
    @get:JvmName("fetchAnnotated")
    val annotated: Int by Del()
    var annotatedVar: Int by Del()
        @JvmName("fetchVar") get
        @JvmName("storeVar") set
    var withAnnotatedSetter: Int = 0
        @Synchronized set
    val lazyVal: Int by lazy { 1 }
    override var size: Int = 0
        get() = field + 1
    lateinit var late: String
        private set
    var generic: Map<String, List<Int>> = emptyMap()
        set(value: Map<String, List<Int>>) { field = value }
    var flexibleLike: Int = 0
        get() { return field }
        set(v) { field = v }
    @Volatile var vol: Int = 0
        private set
}

class Impl(override val name: String) : Base() {
    override var count: Int = 0
        public set
    override val label: String
        get() = name
    override var open1: Int = 1
        public set
}

enum class E {
    A;
    var counter: Int = 0
        private set
    open val described: String get() = name
}

object Single {
    var state: Int = 0
        private set
    @JvmStatic var shared: Int = 0
        private set
}

sealed class S {
    abstract val v: Int
    open var w: Int = 0
        protected set
}

var top: Int = 0
    private set
private var topPriv: Int = 0
internal var topInternal: Int = 0
    private set
val topTyped: Int
    get(): Int = 1
var String.ext: Int
    get() = length
    set(value) { }
val <T> List<T>.firstOrSelf: T
    get(): T = first()

fun local() {
    val x: Int by Del()
    var y: Int by Del()
    y = x
}
"#;
    assert_eq!(reported(source), Vec::new());
}
