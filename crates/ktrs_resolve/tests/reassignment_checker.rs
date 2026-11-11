//! Self-written regressions for FirReassignmentAndInvisibleSetterChecker (VAL_REASSIGNMENT without
//! control flow, VAL_REASSIGNMENT_VIA_BACKING_FIELD_ERROR, VARIABLE_EXPECTED, INVISIBLE_SETTER;
//! positions and messages of kotlinc 2.4.21). Assignments that are legal are part of the sources
//! and must not be reported: `var`s, `lateinit`, a private setter inside its class or the class
//! of its companion, indexed and `plusAssign` assignments, a member seen through a smart cast of
//! `this` to a subclass.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

const FACTORIES: &[&str] = &["VAL_REASSIGNMENT", "VAL_REASSIGNMENT_VIA_BACKING_FIELD_ERROR", "VARIABLE_EXPECTED", "INVISIBLE_SETTER"];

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
fn reassignments_and_invisible_setters() {
    let source = r#"package probe

class Holder(val name: String, var count: Int) {
    var visible: Int = 0
        private set
    var guarded: Int = 0
        protected set
    val computed: Int
        get() {
            field = 1
            return 2
        }
    val plain: Int = 0
    lateinit var late: String

    fun member() {
        visible = 1
        plain = 2
        name = "x"
        count = 3
        this.plain = 4
    }
}

enum class Color { RED, GREEN }

object Single { val x = 1 }

fun params(p: Int, vararg q: String) {
    p = 3
    q = arrayOf()
    val f = { a: Int -> a = 1 }
    val g = fun(b: Int) { b = 2 }
}

fun others(h: Holder, list: MutableList<Int>) {
    h.visible = 2
    h.guarded = 3
    h.name = "y"
    h.count = 4
    h.count += 1
    h.count++
    h.late = ""
    Color.RED = Color.GREEN
    Single.x = 2
    Single = Single
    1 = 2
    foo() = 3
    this = 4
    val v = 1
    (v) = 2
    v += 1
    v++
    --v
    var w = 1
    w = 2
    w += 1
    w++
    list[0] = 1
    list += 1
    for (i in 0..3) {
        i = 4
        i++
    }
    try {} catch (e: Exception) {
        e = RuntimeException()
    }
    val (a, b) = 1 to 2
    a = 3
    when (val s = h.count) {
        1 -> s = 2
        else -> {}
    }
    unresolved = 1
    h.unresolved = 2
}

fun foo() = 1

val top = 1
var topVar = 1
    private set

fun topAssign() {
    top = 2
    topVar = 3
}

class Sub : Base() {
    init {
        inherited = 2
    }
    fun f() {
        inherited = 3
        open = 4
    }
}
open class Base {
    val inherited = 1
    open val open: Int = 1
}
"#;
    let expected: &[(usize, usize, &str)] = &[
        (10, 13, "Reassignment of read-only property via backing field."),
        (18, 9, "'val' cannot be reassigned."),
        (19, 9, "'val' cannot be reassigned."),
        (21, 14, "'val' cannot be reassigned."),
        (30, 5, "'val' cannot be reassigned."),
        (31, 5, "'val' cannot be reassigned."),
        (32, 25, "'val' cannot be reassigned."),
        (33, 27, "'val' cannot be reassigned."),
        (37, 7, "Cannot access 'visible': it is private in 'probe.Holder'."),
        (38, 7, "Cannot access 'guarded': it is protected in 'probe.Holder'."),
        (39, 7, "'val' cannot be reassigned."),
        (44, 11, "'val' cannot be reassigned."),
        (45, 12, "'val' cannot be reassigned."),
        (46, 5, "Variable expected."),
        (47, 5, "Variable expected."),
        (48, 5, "Variable expected."),
        (49, 5, "Variable expected."),
        (51, 6, "'val' cannot be reassigned."),
        (52, 5, "'val' cannot be reassigned."),
        (53, 5, "'val' cannot be reassigned."),
        (54, 7, "'val' cannot be reassigned."),
        (62, 9, "'val' cannot be reassigned."),
        (63, 9, "'val' cannot be reassigned."),
        (66, 9, "'val' cannot be reassigned."),
        (69, 5, "'val' cannot be reassigned."),
        (71, 14, "'val' cannot be reassigned."),
        (85, 5, "'val' cannot be reassigned."),
        (91, 9, "'val' cannot be reassigned."),
        (94, 9, "'val' cannot be reassigned."),
        (95, 9, "'val' cannot be reassigned."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}

#[test]
fn setters_of_companions_and_members_through_smart_casts() {
    let source = r#"open class Base<T> {
    val x: Any?
    val y: T

    init {
        this as Derived
        x = "O"
        this.y = "O"
    }
}

class Derived: Base<String>()

class Creature() {
    companion object {
        var numCreated : Int = 0
          private set
    }
    init {
        Creature.numCreated++
        numCreated = 2
    }
}
fun outside() { Creature.numCreated = 1 }
"#;
    let expected: &[(usize, usize, &str)] = &[
        (8, 14, "'val' cannot be reassigned."),
        (24, 26, "Cannot access 'numCreated': it is private in 'Creature.Companion'."),
    ];
    let expected: Vec<(usize, usize, String)> = expected.iter().map(|(l, c, m)| (*l, *c, m.to_string())).collect();
    assert_eq!(reported(source), expected);
}
