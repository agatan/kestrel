//! Self-written regressions for the constness of annotation arguments, `const val` initializers
//! and annotation parameter defaults (FirAnnotationExpressionChecker, FirConstPropertyChecker,
//! FirAnnotationClassDeclarationChecker over `checkers::evaluator`), and for the scope of
//! parameter annotations of non-local functions. Expected diagnostics are kotlinc 2.4.21's
//! (language version 2.4).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

const FACTORIES: &[&str] = &[
    "ANNOTATION_ARGUMENT_MUST_BE_CONST",
    "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION",
    "ANNOTATION_ARGUMENT_MUST_BE_ENUM_CONST",
    "ANNOTATION_ARGUMENT_MUST_BE_KCLASS_LITERAL",
    "CONST_VAL_WITH_NON_CONST_INITIALIZER",
    "ANNOTATION_PARAMETER_DEFAULT_VALUE_MUST_BE_CONSTANT",
    "ANNOTATION_ARGUMENT_KCLASS_LITERAL_OF_TYPE_PARAMETER_ERROR",
];

/// `(line:column, factory)` of the constness diagnostics of `source`, for kotlinc 2.4.21.
fn checked(source: &str) -> Vec<(String, String)> {
    let mut language = LanguageVersionSettings::default();
    language.language_version = ktrs_sema::typesystem::LanguageVersion { major: 2, minor: 4 };
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("a.kt".into(), source.into())], dependencies: vec![], friends: vec![], language }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings { compiler_version: Some((2, 4, 21)), ..Default::default() };
    let diagnostics = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect());
    let mut out: Vec<(String, String)> = diagnostics
        .into_iter()
        .filter(|d| FACTORIES.contains(&&*d.factory))
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let before = &source[..start as usize];
            let line = before.matches('\n').count() + 1;
            let column = start as usize - before.rfind('\n').map_or(0, |i| i + 1) + 1;
            (format!("{line}:{column}"), d.factory.to_string())
        })
        .collect();
    out.sort();
    out
}

fn expected(e: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = e.iter().map(|(p, f)| (p.to_string(), f.to_string())).collect();
    v.sort();
    v
}

const NON_CONSTANT: &str = r##"package p
import kotlin.reflect.KClass
annotation class Ann(val i: Int)
annotation class S(val s: String)
annotation class K(val k: KClass<*>)
annotation class E(val e: En)
annotation class Arr(vararg val s: String)
annotation class IA(val a: IntArray)
enum class En { A, B }
val nonConst = 1
var v = 2
const val C = 3
val e = En.A
val k = String::class
fun f(): Int = 1
object O { const val X = 4; val Y = 5 }
class Cl { companion object { const val Z = 6 } }

@Ann(unresolvedFoo())
fun a1() {}
@Ann(f())
fun a2() {}
@Ann(nonConst)
fun a3() {}
@Ann(v)
fun a4() {}
@E(e)
fun a5() {}
@K(k)
fun a6() {}
@Ann(1 / 0)
fun a7() {}
@Ann(C / 0)
fun a8() {}
@S("x" + nonConst)
fun a9() {}
@S(En.A.name)
fun a10() {}
@Ann(if (true) 1 else 2)
fun a11() {}
@Arr("a", "b" + nonConst, *arrayOf("c", nonConst.toString()))
fun a12() {}
@IA(intArrayOf(1, nonConst))
fun a13() {}
@Ann(O.X + O.Y + Cl.Z)
fun a14() {}
@S("${C}x")
fun a15() {}
@Ann(java.lang.Integer.MAX_VALUE)
fun a16() {}
@Ann("abc".length)
fun a17() {}
@Ann(C.inc())
fun a18() {}
@Ann(1u.toInt())
fun a19() {}
@S("a".uppercase())
fun a20() {}
const val D = nonConst + 1
const val F = 1 / 0
annotation class Def(val i: Int = nonConst, val j: Int = C + 1)
fun g(x: Int) { @Ann(x) val y = 1; val loc = 1; @Ann(loc) val z = 2 }
@Ann(nonConst * nonConst + 2)
fun b1() {}
@S("${nonConst}")
fun b2() {}
@S("a${nonConst}b${C}")
fun b3() {}
@Ann(-nonConst)
fun b4() {}
@B(nonConst == 1)
fun b5() {}
@B(nonConst > 1)
fun b6() {}
@B(true && bv)
fun b7() {}
@Ann(C + nonConst)
fun b8() {}
@Ann(nonConst.toInt())
fun b9() {}
@Arr(*arrayOf(nonConst.toString()))
fun b10() {}
@Ann(nonConst as Int)
fun b11() {}
@Ann(C + 1 / 0)
fun b12() {}
@Arr(*arrayOf("a", "b"))
fun b13() {}
@Ann(listOf(1).size)
fun b14() {}
@S("ab".plus(C))
fun b15() {}
@B(C > 1 && nonConst > 0)
fun b16() {}
const val D2 = nonConst * nonConst + 2
const val E2 = "${nonConst}"
const val F2 = -nonConst
const val G = (nonConst + 1) * 2
val bv = true
annotation class Ann2(vararg val k: KClass<*>)
@Ann2(String::class, Array<Int>::class)
fun c1() {}
inline fun <reified T> c2() { @K(T::class) val x = 1 }
@S("a" + "b" + 1 + 'c' + 1L + true)
fun c3() {}
@Ann(C shl 2 or 1)
fun c4() {}
@Ann(-C)
fun c5() {}
@Ann('a'.code)
fun c6() {}
@Ann("abc"[1].code)
fun c7() {}
@E(En.B)
fun c8() {}
@Arr()
fun c9() {}
@Arr(s = ["a", "b"])
fun c10() {}
@IA([1, 2, nonConst])
fun c11() {}
class WithParam(val p: Int) { @Ann(p) fun m() {} }
@Deprecated("x", ReplaceWith("y"))
fun c12() {}
@Suppress("UNUSED")
fun c13() {}
@JvmName("c14x")
fun c14() {}
annotation class Nested(val a: Ann)
@Nested(Ann(nonConst))
fun c15() {}
@Ann(Integer.MAX_VALUE - 1)
fun c16() {}
@B(C == 3 && "a" != "b")
fun c17() {}
@Ann(1.toLong().toInt())
fun c18() {}
@Ann(O.Y)
fun c19() {}
annotation class B(val b: Boolean)
"##;

#[test]
fn non_constant_arguments_initializers_and_defaults() {
    assert_eq!(checked(NON_CONSTANT), expected(&[
        ("19:6", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("21:6", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("23:6", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("25:6", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("27:4", "ANNOTATION_ARGUMENT_MUST_BE_ENUM_CONST"),
        ("29:4", "ANNOTATION_ARGUMENT_MUST_BE_KCLASS_LITERAL"),
        ("31:6", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("33:6", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("35:4", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("37:4", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("39:6", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("41:11", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("41:28", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("41:41", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("43:5", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("43:19", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("45:6", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("53:6", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("55:6", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("57:4", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("59:15", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("60:15", "CONST_VAL_WITH_NON_CONST_INITIALIZER"),
        ("61:35", "ANNOTATION_PARAMETER_DEFAULT_VALUE_MUST_BE_CONSTANT"),
        ("62:22", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("62:54", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("63:6", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("65:4", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("67:4", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("69:6", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("71:4", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("73:4", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("75:4", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("77:6", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("79:6", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("81:7", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("81:15", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("83:6", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("85:6", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("89:6", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("93:4", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("95:16", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("96:16", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("97:16", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("98:15", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("103:34", "ANNOTATION_ARGUMENT_KCLASS_LITERAL_OF_TYPE_PARAMETER_ERROR"),
        ("120:5", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("120:12", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("122:36", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("130:9", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
        ("138:6", "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"),
    ]));
}

const PARAMETER_SCOPES: &str = r##"annotation class Anno(val s: String)
const val foo = "1"
fun top(@Anno(foo) foo: String = "") {}
class M { fun member(@Anno(foo) foo: String = "") {} }
fun f1() {
    fun local(@Anno(foo) foo: String = "") {}
    val l = { foo: @Anno(foo) String -> }
}
class P(@Anno(foo) val foo: String)
data class D(@Anno(foo) val foo: String)
"##;

/// Parameter annotations of top-level and member functions do not see the parameters; those of
/// local functions and constructors do (kotlinc 2.4).
#[test]
fn parameter_annotations_of_non_local_functions_do_not_see_parameters() {
    assert_eq!(checked(PARAMETER_SCOPES), expected(&[
        ("6:21", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("9:15", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
        ("10:20", "ANNOTATION_ARGUMENT_MUST_BE_CONST"),
    ]));
}

const CONSTANT: &str = r##"import java.lang.annotation.ElementType
import java.lang.annotation.RetentionPolicy
import kotlin.reflect.KClass

annotation class J(val p: RetentionPolicy, val t: Array<ElementType>, val l: Long, val d: Double, val c: Char, val i: Int)
annotation class K(vararg val k: KClass<*>)
@Repeatable annotation class S(vararg val s: String)
@Repeatable annotation class Lim(val min: Int = Int.MIN_VALUE, val max: Int = Int.MAX_VALUE, val names: Array<String> = [], val e: Array<String> = emptyArray(), val k: KClass<*> = Any::class, val lv: DeprecationLevel = DeprecationLevel.WARNING)
object Paths { const val ROOT = "/api"; const val USERS = "$ROOT/users"; const val N = 3 }

@J(RetentionPolicy.RUNTIME, [ElementType.METHOD, ElementType.FIELD], Long.MAX_VALUE, Math.PI, "xy"[1], Integer.MIN_VALUE + 1)
@K(String::class, IntArray::class, Array<String>::class)
@S(Paths.ROOT, Paths.USERS + "/x", "${Paths.ROOT}/y", "a" + 'b', "\${not.a.template}")
@Lim(min = -1, max = Paths.N * 2 + (1 shl 3), names = ["a", Paths.ROOT], k = Map.Entry::class)
@Deprecated("use other", ReplaceWith("other()", "a.b"), level = DeprecationLevel.ERROR)
@Suppress("UNCHECKED_CAST", "DEPRECATION")
@Throws(java.io.IOException::class, IllegalStateException::class)
@OptIn(ExperimentalStdlibApi::class)
@JvmName("renamed")
@Lim(Int.MAX_VALUE / 2, Char.MAX_VALUE.code, k = Unit::class)
@S(*["a", "b"], *arrayOf(Paths.ROOT), 1.toString() + Paths.N)
fun f() {}
"##;

/// Java constants and enum entries, builtin constants, `const val` templates, arrays, class
/// literals and nested annotations are constant.
#[test]
fn constant_arguments_are_accepted() {
    assert_eq!(checked(CONSTANT), Vec::new());
}
