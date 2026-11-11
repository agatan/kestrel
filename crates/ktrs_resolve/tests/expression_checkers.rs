//! Self-written regressions for expression checkers of everyday mistakes: instantiation and
//! super calls (FirAbstractClassInstantiationChecker, FirConstructorCallChecker,
//! FirSealedClassConstructorCallChecker, FirProtectedConstructorNotInSuperCallChecker,
//! FirAbstractSuperCallChecker, FirSuperCallWithDefaultsChecker), class and package names used as
//! values (FirStandaloneQualifierChecker), statements used as expressions
//! (`DiagnosticKind.ExpressionExpected`, FirForLoopStatementAssignmentChecker) and conditions
//! (FirWhenConditionChecker, FirLoopConditionChecker, FirLogicExpressionTypeChecker).
//! kotlinc 2.4.21 positions and messages.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// The diagnostics of `source` as kotlinc 2.4.21 reports them: (line, column, message).
fn diagnostics(source: &str, severity: Severity) -> Vec<(usize, usize, String)> {
    let mut language = LanguageVersionSettings::default();
    language.language_version = ktrs_sema::typesystem::LanguageVersion { major: 2, minor: 4 };
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings { compiler_version: Some((2, 4, 21)), ..Default::default() };
    let mut out: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == severity)
        .map(|d| {
            let (start, _) = settings.range(&d, &project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args).lines().next().unwrap_or("").to_string())
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

fn expected(rows: &[(usize, usize, &str)]) -> Vec<(usize, usize, String)> {
    rows.iter().map(|(line, column, message)| (*line, *column, message.to_string())).collect()
}

#[test]
fn instantiation_and_super_calls() {
    let source = r#"package inst1

abstract class Shape(val name: String) { abstract fun area(): Double; open fun describe(): String = name }
sealed class Result { class Ok : Result() }
enum class Color(val rgb: Int) { RED(1) }
open class Base protected constructor(val x: Int) { constructor() : this(0); fun copyOf() = Base(x) }
class Derived : Base(1) { fun other() = Base(2); fun pub() = Base() }
typealias Sh = Shape
interface Walker { fun walk(): String; fun rest(): String = "rest" }
abstract class Animal { abstract fun sound(): String; open fun move(speed: Int = 1): String = "m$speed"; abstract val legs: Int }
class Dog : Animal(), Walker {
    override fun sound(): String = super.sound()
    override fun move(speed: Int): String = super.move() + super.move(2)
    override val legs: Int get() = super.legs
    override fun walk(): String = super.walk() + super.rest()
    fun describe(): String = super.toString() + super<Walker>.rest()
}
fun test() {
    val s = Shape("a")
    val r = Result()
    val ok = Result.Ok()
    val c = Color(2)
    val b = Base(3)
    val b2 = Base()
    val f = ::Shape
    val t = Sh("x")
    val o = object : Shape("o") { override fun area() = 1.0 }
    val g: (String) -> Shape = ::Shape
}
"#;
    assert_eq!(diagnostics(source, Severity::Error), expected(&[
        (7, 41, "Protected constructor 'constructor(x: Int): Base' from other classes can only be used in super-call."),
        (12, 42, "Abstract member cannot be accessed directly."),
        (13, 51, "Super-calls with default arguments are prohibited. Specify all arguments of 'super.move' explicitly."),
        (14, 42, "Abstract member cannot be accessed directly."),
        (15, 41, "Abstract member cannot be accessed directly."),
        (19, 13, "Cannot create an instance of an abstract class."),
        (20, 13, "Cannot access 'constructor(): Result': it is protected in 'inst1.Result'."),
        (22, 13, "Cannot access 'constructor(rgb: Int): Color': it is private in 'inst1.Color'."),
        (22, 13, "Enum types cannot be instantiated."),
        (23, 13, "Cannot access 'constructor(x: Int): Base': it is protected in 'inst1.Base'."),
        (25, 15, "Cannot create an instance of an abstract class."),
        (26, 13, "Cannot create an instance of an abstract class."),
        (28, 34, "Cannot create an instance of an abstract class."),
    ]));
}

#[test]
fn names_statements_and_conditions_used_as_values() {
    let source = r#"package qual1

class Clock { fun now(): Long = 0 }
class WithCompanion { companion object { fun make() = WithCompanion() } }
object Single { val v = 1 }
enum class E { A }
typealias CA = Clock
typealias WA = WithCompanion
class Scheduler(val clock: Clock)
sealed class Res
class Success(val v: String) : Res()
object Empty : Res()

fun take(a: Any) {}
fun test(res: Res, flag: Boolean?, n: Int, s: String?) {
    val a = Scheduler(Clock)
    val b = Clock
    val c = WithCompanion
    val d = Single
    val e = E
    val f = CA
    val g = WA
    take(String)
    take(kotlin)
    take(java.util)
    take(Clock::class)
    take(Clock::now)
    take(Single.v)
    take(WithCompanion.make())
    take(kotlin.Unit)
    take(Unit)
    take(Int)
    take(Int.MAX_VALUE)
    take(List)
    val h = when (res) { Success -> 1; Empty -> 2; else -> 3 }
    if (flag) take(1)
    if (n) take(1)
    while (s) {}
    do {} while (n)
    val i = flag && true
    val j = n || false
    val k = !flag
    when { flag -> take(1); n -> take(2); else -> {} }
    var x = 0
    val y = (x = 1)
    if (x = 2) take(x)
    while (x = 3) {}
    take(x = 4)
    val z = for (q in 1..2) {}
    val w = while (true) {}
    val fn = fun named() {}
    val dup = when (n) { 1 -> "a"; 2 -> "b"; 1 -> "c"; else -> "d" }
    val dup2 = when (res) { is Success -> 1; Empty -> 2; is Success -> 3; Empty -> 4; else -> 5 }
    val dup3 = when (val e2 = E.A) { E.A -> 1; E.A -> 2 }
}
"#;
    assert_eq!(diagnostics(source, Severity::Error), expected(&[
        (16, 23, "Argument type mismatch: actual type is 'Unit', but 'Clock' was expected."),
        (16, 23, "Classifier 'class Clock : Any' does not have a companion object, so it cannot be used as an expression."),
        (17, 13, "Classifier 'class Clock : Any' does not have a companion object, so it cannot be used as an expression."),
        (20, 13, "Classifier 'enum class E : Enum<E>' does not have a companion object, so it cannot be used as an expression."),
        (21, 13, "Classifier 'typealias CA = Clock' does not have a companion object, so it cannot be used as an expression."),
        (24, 10, "Expression expected, but package name found."),
        (25, 15, "Expression expected, but package name found."),
        (34, 10, "Classifier 'interface List<out E> : Collection<E>' does not have a companion object, so it cannot be used as an expression."),
        (35, 26, "Classifier 'class Success : Res' does not have a companion object, so it cannot be used as an expression."),
        (36, 9, "Condition type mismatch: inferred type is 'Boolean?' but 'Boolean' was expected."),
        (37, 9, "Condition type mismatch: inferred type is 'Int' but 'Boolean' was expected."),
        (38, 12, "Condition type mismatch: inferred type is 'String?' but 'Boolean' was expected."),
        (39, 18, "Condition type mismatch: inferred type is 'Int' but 'Boolean' was expected."),
        (40, 13, "Condition type mismatch: inferred type is 'Boolean?' but 'Boolean' was expected."),
        (41, 13, "Condition type mismatch: inferred type is 'Int' but 'Boolean' was expected."),
        (42, 13, "Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'Boolean?'."),
        (43, 12, "Condition type mismatch: inferred type is 'Boolean?' but 'Boolean' was expected."),
        (43, 29, "Condition type mismatch: inferred type is 'Int' but 'Boolean' was expected."),
        (45, 14, "Only expressions are allowed in this context."),
        (46, 9, "Only expressions are allowed in this context."),
        (47, 12, "Only expressions are allowed in this context."),
        (48, 5, "No value passed for parameter 'a'."),
        (48, 10, "No parameter with name 'x' found."),
        (49, 13, "Only expressions are allowed here."),
        (50, 13, "Only expressions are allowed here."),
        (51, 18, "Anonymous functions with names are prohibited."),
    ]));
}

#[test]
fn for_loops_used_as_expressions() {
    let source = r#"package qual2

fun expr() = for (i in 1..2) {}
fun stmts(l: List<Int>, c: Boolean): Int {
    for (i in l) {}
    if (c) for (i in l) {} else for (i in l) {}
    l.forEach { for (i in l) {} }
    val f = { for (i in l) {} }
    run { for (i in l) println(i) }
    outer@ for (i in l) { for (j in l) { if (j > i) break@outer } }
    val x = l.firstOrNull() ?: for (i in l) {}
    println(for (i in l) {})
    when (c) { true -> for (i in l) {}; else -> {} }
    try { for (i in l) {} } finally { for (i in l) {} }
    val y = if (c) for (i in l) {} else Unit
    return 1
}
val top = for (i in 1..2) {}
"#;
    assert_eq!(diagnostics(source, Severity::Error), expected(&[
        (3, 14, "Only expressions are allowed here."),
        (11, 32, "Only expressions are allowed here."),
        (12, 13, "Only expressions are allowed here."),
        (18, 11, "Only expressions are allowed here."),
    ]));
}

#[test]
fn valid_look_alikes_and_duplicate_branches() {
    let source = r#"package valid2

sealed class Res
class Success(val v: String) : Res()
object Empty : Res()
enum class E { A, B }
abstract class Shape(val name: String) { abstract fun area(): Double; open fun describe(): String = name
    companion object { fun unit(): Shape = object : Shape("unit") { override fun area() = 1.0 } } }
open class Base protected constructor(val x: Int) { constructor() : this(0); fun copyOf() = Base(x); class Nested { fun mk() = Base(1) } }
class Derived : Base { constructor() : super(1); constructor(a: Int) : this() }
interface Walker { fun rest(): String = "rest" }
open class Animal { open fun move(speed: Int = 1): String = "m$speed"; open val legs: Int get() = 4 }
class Dog : Animal(), Walker {
    override fun move(speed: Int): String = super.move(speed) + super.rest() + super.legs + super.toString()
}
class Flags(val on: Boolean) { operator fun not(): Boolean = !on }
fun <T : Boolean> generic(t: T, j: java.lang.Boolean, m: Map<String, Boolean>): Int {
    if (t) return 1
    if (j.booleanValue() && m.getValue("a") || m["b"] == true) return 2
    while (m.isNotEmpty() && t) return 3
    do { } while (java.lang.Boolean.parseBoolean("x"))
    return 0
}
fun dups(n: Int, res: Res, e: E, s: String?): Int {
    val a = when (n) { 1 -> 1; 2 -> 2; 1 -> 3; else -> 4 }
    val b = when (res) { is Success -> 1; Empty -> 2; is Success -> 3; Empty -> 4 }
    val c = when (e) { E.A -> 1; E.B -> 2; E.A -> 3 }
    val d = when (s) { null -> 1; "a" -> 2; "a" -> 3; null -> 4; else -> 5 }
    val f = when (n) { in 1..2 -> 1; in 1..2 -> 2; !in 1..2 -> 3; else -> 4 }
    val g = when (res) { is Success -> 1; !is Success -> 2; else -> 3 }
    val h = when { n == 1 -> 1; n == 1 -> 2; else -> 3 }
    val u = kotlin.Unit
    val v = Shape.unit().describe() + Shape.toString() + Shape
    return a + b + c + d + f + g + h + u.hashCode() + v.length + Int.MAX_VALUE + E.A.ordinal
}
"#;
    assert_eq!(diagnostics(source, Severity::Error), vec![]);
    assert_eq!(diagnostics(source, Severity::Warning), expected(&[
        (17, 10, "Type 'Boolean' is final, so the value of the type parameter is predetermined."),
        (17, 36, "This class is not recommended for use in Kotlin. Use 'kotlin.Boolean' instead."),
        (25, 40, "Duplicate branch condition in 'when'."),
        (26, 58, "Duplicate branch condition in 'when'."),
        (26, 72, "Duplicate branch condition in 'when'."),
        (27, 44, "Duplicate branch condition in 'when'."),
        (28, 45, "Duplicate branch condition in 'when'."),
        (28, 55, "Duplicate branch condition in 'when'."),
        (28, 55, "Expression under 'when' is never equal to null."),
        (30, 61, "'when' is exhaustive so 'else' is redundant here."),
    ]));
}
