//! Self-written regression tests of the declaration checkers (classes, members, supertypes,
//! parameters, annotations); positions and messages confirmed with kotlinc 2.4.21
//! (`scripts/probe.sh`).
use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// The errors of `source` as (line, column, first line of the message), sorted.
fn errors(source: &str) -> Vec<(usize, usize, String)> {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("stdlib"), jdk_image().expect("JDK")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings { compiler_version: Some((2, 4, 21)), ..Default::default() };
    let mut errors: Vec<_> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .filter_map(|d| {
            let start = d.range(&project.trees[0])?.0 as usize;
            let line_start = source[..start].rfind('\n').map_or(0, |p| p + 1);
            // The first line of the message, like `scripts/probe.sh`.
            let message = messages::render_or_raw(d.factory, &d.args);
            Some((source[..start].matches('\n').count() + 1, start - line_start + 1, message.lines().next().unwrap_or_default().to_owned()))
        })
        .collect();
    errors.sort();
    errors.dedup();
    errors
}

fn e(line: usize, column: usize, message: &str) -> (usize, usize, String) {
    (line, column, message.to_owned())
}

/// FirSupertypesChecker, FirPrimaryConstructorSuperTypeChecker, FirSealedSupertypeChecker, FirDelegationInInterfaceSyntaxChecker.
#[test]
fn supertype_lists() {
    let source = r#"package p

class Closed
class ExtendsClosed : Closed()
open class Base
open class BaseArg(val x: Int)
class MissingCall : Base
class MissingCallArg : BaseArg
interface Contract
class Duplicate : Contract, Contract
open class Other
class Two : Base(), Other()
interface Bad : Base()
interface Bad2 : Base
class Nullable : Contract?
class Delegate(val base: Base) : Base by base
object Singleton
class FromObject2 : Singleton
enum class E { A }
class FromEnum : E()
class FromEnumClass : Enum<FromEnumClass>("a", 1)
typealias NC = Contract?
class ThroughAlias : NC
typealias AnyAlias = Any
class WithAnyAlias : Base(), AnyAlias
class OnlyAnyAlias : AnyAlias
class StringSub : String()
data class D(val x: Int)
class DSub : D(1)
abstract class Abs(val x: Int)
class AbsSub : Abs
class NoPrimary : Base() {
    constructor()
}
val o = object : Base {}
val o2 = object : Contract {}
val o3 = object : Closed() {}
class FnExt : String.() -> Unit {
    override fun invoke(p: String) {}
}
abstract class Named : (name: String, age: Int) -> Unit
interface J<T>
typealias JOut = J<out String>
class P1 : J<*>
class P2 : J<in Int>
class P3 : JOut
class P4 : J<J<out Int>>
annotation class Anno
class Ann : @Suppress("x") Contract
interface IDeleg : Contract by impl
val impl = object : Contract {}
class NoPrim : Contract by impl { constructor() }
sealed class S
sealed interface SI
fun local() {
    class L : S()
    val a = object : SI {}
    class L2 : Contract
    val b = object : S() {}
}
class WithCtor(x: Int) : Base
class Nested {
    open class Inner(val x: Int)
    class Derived : Inner
    inner class Inn : Base
}
class Thr : Throwable
class Exc : Exception
class Lst : ArrayList<String>
"#;
    assert_eq!(
        errors(source),
        vec![
            e(4, 23, "This type is final, so it cannot be extended."),
            e(7, 21, "This type has a constructor, so it must be initialized here."),
            e(8, 24, "No value passed for parameter 'x'."),
            e(8, 24, "This type has a constructor, so it must be initialized here."),
            e(10, 29, "A supertype appears twice."),
            e(12, 21, "Only one class can appear in a supertype list."),
            e(13, 17, "An interface cannot extend a class."),
            e(13, 17, "Interfaces cannot initialize supertypes."),
            e(14, 18, "An interface cannot extend a class."),
            e(15, 26, "Supertypes cannot be nullable."),
            e(16, 34, "Delegation is supported only for interfaces."),
            e(16, 34, "This type has a constructor, so it must be initialized here."),
            e(18, 21, "Cannot extend an object."),
            e(20, 18, "Cannot access 'constructor(): E': it is private in 'p.E'."),
            e(20, 18, "This type is final, so it cannot be extended."),
            e(21, 23, "Class 'class Enum<E : Enum<E>> : Comparable<E>, Serializable' cannot be extended directly."),
            e(23, 22, "Supertypes through typealias cannot be nullable."),
            e(25, 30, "Only one class can appear in a supertype list."),
            e(26, 22, "This type has a constructor, so it must be initialized here."),
            e(27, 19, "This type is final, so it cannot be extended."),
            e(29, 14, "This type is final, so it cannot be extended."),
            e(31, 16, "No value passed for parameter 'x'."),
            e(31, 16, "This type has a constructor, so it must be initialized here."),
            e(32, 7, "Conflicting overloads:"),
            e(32, 19, "Supertype initialization is impossible without a primary constructor."),
            e(33, 5, "Conflicting overloads:"),
            e(35, 18, "This type has a constructor, so it must be initialized here."),
            e(37, 19, "This type is final, so it cannot be extended."),
            e(38, 15, "Extension or contextual function type is not allowed as a supertype."),
            e(41, 25, "Named parameter in function type as supertype is unsupported."),
            e(41, 39, "Named parameter in function type as supertype is unsupported."),
            e(44, 14, "Projections for immediate arguments of a supertype are prohibited."),
            e(45, 14, "Projections for immediate arguments of a supertype are prohibited."),
            e(46, 12, "Type alias with type projection ('in', 'out' or '*') in expanded type in constructor call or supertype position. See https://youtrack.jetbrains.com/issue/KT-60305."),
            e(50, 20, "Delegation cannot be used in interfaces."),
            e(52, 16, "Delegation without primary constructor is unsupported."),
            e(56, 15, "Local class cannot extend a sealed class."),
            e(57, 22, "Anonymous object cannot extend a sealed interface."),
            e(59, 22, "Anonymous object cannot extend a sealed class."),
            e(61, 26, "This type has a constructor, so it must be initialized here."),
            e(64, 21, "No value passed for parameter 'x'."),
            e(64, 21, "This type has a constructor, so it must be initialized here."),
            e(65, 23, "This type has a constructor, so it must be initialized here."),
            e(67, 13, "This type has a constructor, so it must be initialized here."),
            e(68, 13, "This type has a constructor, so it must be initialized here."),
            e(69, 13, "This type has a constructor, so it must be initialized here."),
        ]
    );
}

/// FirCommonConstructorDelegationIssuesChecker, and the resolution of super calls without a super type call entry (the constructed class is the first supertype that is a class).
#[test]
fn constructor_delegation() {
    let source = r#"open class A(val x: Int)
class B : A {
    constructor() : super("s")
    constructor(a: Int) : super(a)
    constructor(a: Long)
}
class WithPrimary(val a: Int) {
    constructor() {}
    constructor(s: String) : this(1)
    constructor(a: Long) : super()
}
class Cyc {
    constructor() : this(1)
    constructor(x: Int) : this()
}
class Cyc2(val a: Int) {
    constructor() : this("")
    constructor(x: String) : this()
    constructor(x: Long) : this(1)
}
class Loop {
    constructor(a: Int) : this("x")
    constructor(a: String) : this(1L)
    constructor(a: Long) : this(1)
    constructor(a: Double) : this(1)
    constructor()
}
abstract class A1(val s: String) { constructor() : this("") }
class A2 : A1 { constructor() : super() ; constructor(i: Int) }
class A4 : A1 { constructor() : super(1, 2) }
open class Fail : Exception {
    constructor(message: String) : super(message)
    constructor(message: String, cause: Throwable) : super(message, cause)
    constructor(code: Int) : super(code)
}
class Handler : Thread {
    constructor(block: () -> Unit) : super({ block() })
    constructor(name: String, block: () -> Unit) : super(Runnable { block() }, name)
}
interface I
class C : I, A {
    constructor() : super("s")
}
"#;
    assert_eq!(
        errors(source),
        vec![
            e(3, 27, "Argument type mismatch: actual type is 'String', but 'Int' was expected."),
            e(5, 5, "Explicit 'this' or 'super' call is required. There is no constructor in the superclass that can be called without arguments."),
            e(8, 5, "Primary constructor call expected."),
            e(10, 28, "Primary constructor call expected."),
            e(13, 21, "There's a cycle in the delegation calls chain."),
            e(14, 27, "There's a cycle in the delegation calls chain."),
            e(17, 21, "There's a cycle in the delegation calls chain."),
            e(18, 30, "There's a cycle in the delegation calls chain."),
            e(22, 27, "There's a cycle in the delegation calls chain."),
            e(23, 30, "There's a cycle in the delegation calls chain."),
            e(24, 28, "There's a cycle in the delegation calls chain."),
            e(25, 30, "There's a cycle in the delegation calls chain."),
            e(30, 33, "None of the following candidates is applicable:"),
            e(34, 30, "None of the following candidates is applicable:"),
            e(42, 27, "Argument type mismatch: actual type is 'String', but 'Int' was expected."),
        ]
    );
}

/// Valid look-alikes of the corpus must stay silent.
#[test]
fn valid_supertypes_and_constructors() {
    for source in [
        include_str!("everyday/classes_inheritance/valid/supertype_lists_of_everyday_code.kt"),
        include_str!("everyday/classes_inheritance/valid/secondary_constructor_chains.kt"),
        include_str!("everyday/classes_inheritance/valid/declaration_forms.kt"),
        include_str!("everyday/classes_inheritance/valid/declaration_implicit_super_calls.kt"),
    ] {
        assert_eq!(errors(source), vec![]);
    }
}
