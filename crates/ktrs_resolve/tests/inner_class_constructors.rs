//! Self-written regressions for constructors of inner classes of generic classes: the outer
//! type parameters are not type parameters of the constructor, they are substituted by the scope
//! the class is found in (the receiver, the supertype, the containing class). kotlinc 2.4.21
//! positions and messages.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// The errors of `a.kt` (the first file) as (line, column, message).
fn errors(files: &[(&str, &str)]) -> Vec<(usize, usize, String)> {
    let source = files[0].1;
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect(),
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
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
    errors
}

#[test]
fn valid_inner_class_constructor_calls() {
    let source = r#"package stacks

typealias IntList = ArrayList<Int>
typealias L<X> = ArrayList<X>
class Box<T>(val v: T)
typealias IntBox = Box<Int>

fun aliases(): Int {
    val a = IntList()
    val b = L<String>()
    val c = IntBox(1)
    a.add(1)
    b.add("x")
    return c.v + a.size + b.size
}

open class Outer<T : Any>(val t: T) {
    open inner class Base(val i: Int) { fun get(): T = t }
    inner class Derived : Base(1)
    inner class G<U>(val u: U) { fun pair(): Pair<T, U> = t to u }
    open inner class Bounded<U : T>(val u: U) { fun both(): Pair<T, U> = t to u }
    inner class BoundedSub(u: T) : Bounded<T>(u)
    inner class Second : Base {
        constructor(x: Int) : super(x)
        constructor() : this(0)
    }
    val first = Base(0)
    fun g() = G("x").pair()
    fun h() = G<String>("x").pair()
    fun typed(): Base = Base(2)
    fun bounded() = Bounded(t).both()
}

class Sub : Outer<Int>(1) {
    inner class D2 : Base(2) { fun x(): Int = get() }
    val b: Base = Base(3)
    fun k(): Int = Base(3).get() + G("s").pair().first + b.get()
    fun local(): Int {
        val l: Base = Base(4)
        val list: List<Base> = listOf(Base(5))
        return l.get() + list[0].get()
    }
    fun parameter(p: Base): Int = p.get() + 1
}

fun <T : Any> Outer<T>.ext(): T = Base(5).get()
fun outside(o: Outer<String>): Int = o.Base(6).get().length + o.G(1).pair().second + o.Bounded("s").both().second.length
fun star(o: Outer<out Number>): Number = o.Base(6).get()
fun anonymous() = object : Outer<Int>(1) {
    fun sum() = Bounded(2).both().first + 1
}

fun <F> local(f: F): F {
    class Loc(val x: F) { inner class In(val y: F) }
    class LocG<Q>(val x: F, val q: Q)
    LocG(f, 1).q + 1
    Loc(f).In(f).y
    val o = object { fun mk() = Loc(f) }
    return o.mk().x
}
"#;
    assert_eq!(errors(&[("a.kt", source)]), vec![]);
}

/// `TypeAliasConstructorsSubstitutingScope`: the constructor of a type alias of an inner class
/// takes the outer type as an extension receiver (`x.OI()`, `Outer::OI`).
#[test]
fn type_alias_of_inner_class_constructor_calls() {
    let source = r#"package p

class Outer {
    inner class Inner(val i: Int)
}

class Generic<T>(val t: T) {
    inner class Inner { fun get(): T = t }
}

typealias OI = Outer.Inner
typealias GI<T> = Generic<T>.Inner
typealias GIntI = Generic<Int>.Inner

fun test1(x: Outer): Int = x.OI(1).i
fun test2(x: Generic<Int>): Int = x.GI().get()
fun <T> test3(x: Generic<T>): T = x.GI().get()
fun Generic<Int>.test4(): Int = GIntI().get()
fun test5(x: Generic<String>) = x.GIntI()
fun test6() = Outer::OI
"#;
    assert_eq!(errors(&[("a.kt", source)]), vec![
        (19, 35, "Candidate 'constructor(): Generic.Inner<Int>' is inapplicable because of a receiver type mismatch.".into()),
    ]);
}

#[test]
fn inner_class_constructor_errors() {
    let source = r#"package stacks

open class Outer<T>(val t: T) {
    open inner class Base(val i: T) { fun get(): T = t }
    inner class G<U>(val u: U, val tt: T)
    fun bad1() = Base("x")
    fun bad2() = G<Int>("x", t)
    fun bad3() = G<Int, String>(1, t)
}

class Sub : Outer<Int>(1) {
    inner class D3 : Base("no")
    fun k1() = Base("x")
    fun k3() = G("s", "t")
}

fun outside(o: Outer<String>) {
    o.Base(6)
    o.G(1, 2)
    val r2 = o::Base
    r2(1)
}
fun star(o: Outer<*>) = o.Base(6)
fun <A> generic(a: A) {
    class Loc(val x: A)
    Loc(1)
}
"#;
    assert_eq!(errors(&[("a.kt", source)]), vec![
        (6, 23, "Argument type mismatch: actual type is 'String', but 'T (of class Outer<T>)' was expected.".into()),
        (7, 25, "Argument type mismatch: actual type is 'String', but 'Int' was expected.".into()),
        (8, 19, "One type argument expected for 'Outer<T>.constructor<U>(u: U, tt: T): Outer.G<U, T>'.".into()),
        (12, 27, "Argument type mismatch: actual type is 'String', but 'Int' was expected.".into()),
        (13, 21, "Argument type mismatch: actual type is 'String', but 'Int' was expected.".into()),
        (14, 23, "Argument type mismatch: actual type is 'String', but 'Int' was expected.".into()),
        (18, 12, "Argument type mismatch: actual type is 'Int', but 'String' was expected.".into()),
        (19, 12, "Argument type mismatch: actual type is 'Int', but 'String' was expected.".into()),
        (21, 8, "Argument type mismatch: actual type is 'Int', but 'String' was expected.".into()),
        (23, 32, "Receiver type 'Outer<*>' contains star projection which prohibits the use of 'Outer<T>.constructor(i: T): Outer.Base<T>'.".into()),
        (26, 9, "Argument type mismatch: actual type is 'Int', but 'A (of fun <A> generic)' was expected.".into()),
    ]);
}

#[test]
fn java_inner_class_constructors() {
    let java = r#"import java.util.List;
public class J<T extends CharSequence> {
    public class In { public In(T t) {} public T get() { return null; } }
    public class Plain { public Plain() {} public T get() { return null; } }
    public class GIn<U> { public GIn(T t, U u) {} }
    public class Bounded<U extends List<T>> { public Bounded(U u) {} public <X> Bounded(U u, X x) {} public U get() { return null; } }
    public static class Nested<V> { public Nested(V v) {} }
    public Plain plain() { return new Plain(); }
}
"#;
    let source = r#"fun j(j: J<String>, l: List<String>) {
    j.In("a").get().length
    j.In(1)
    j.Plain().get().length
    j.GIn("a", 1)
    j.GIn<Int>("a", 1)
    j.GIn<Int>(1, 1)
    j.Bounded(l).get().size
    j.Bounded(l, 1)
    j.Bounded<List<String>>(l)
    J.Nested(1)
    J.Nested<String>(1)
    val p: J<String>.Plain = j.plain()
    val q: J<String>.Plain = j.Plain()
}
class KJ : J<String>() {
    fun f() = In("s").get().length + Plain().get().length + Bounded(listOf("a")).get().size
    fun g() = In(1)
    inner class X : In("s")
    inner class Y : In(1)
    inner class P : Plain()
    inner class B(l: List<String>) : Bounded<List<String>>(l)
}
"#;
    assert_eq!(errors(&[("a.kt", source), ("J.java", java)]), vec![
        (3, 10, "Argument type mismatch: actual type is 'Int', but 'String!' was expected.".into()),
        (7, 16, "Argument type mismatch: actual type is 'Int', but 'String!' was expected.".into()),
        (12, 22, "Argument type mismatch: actual type is 'Int', but 'String!' was expected.".into()),
        (18, 18, "Argument type mismatch: actual type is 'Int', but 'String!' was expected.".into()),
        (20, 24, "Argument type mismatch: actual type is 'Int', but 'String!' was expected.".into()),
    ]);
}
