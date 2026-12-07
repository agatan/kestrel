package conformance

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
)

func TestMarkup(t *testing.T) {
	src := "// LANGUAGE: +Foo\n// FILE: a.kt\nfun f() = <!TYPE_MISMATCH(\"String; Nothing\")!>\"OK\"<!>\nval x = <!A, B!>y<!>\n// FILE: b.kt\n<!UNRESOLVED_REFERENCE!>z<!>\n"
	c, err := ParseTest(src, "t.kt")
	if err != nil {
		t.Fatal(err)
	}
	if len(c.Files) != 2 || c.Files[0].Name != "a.kt" || !strings.Contains(c.Files[0].Text, "fun f() = \"OK\"") || len(c.Expected) != 4 {
		t.Fatalf("%+v", c)
	}
	if v, _ := c.Directive("LANGUAGE"); v != "+Foo" {
		t.Errorf("LANGUAGE %q", v)
	}
	for _, d := range c.Expected {
		if d.Name == "TYPE_MISMATCH" && (d.Args != "String; Nothing" || c.Files[0].Text[d.Start:d.End] != `"OK"`) {
			t.Errorf("%+v", d)
		}
		if d.Name == "UNRESOLVED_REFERENCE" && d.File != 1 {
			t.Errorf("%+v", d)
		}
	}
	// {PSI}-only markers are dropped; {LT}-only ones are positioned on the light tree.
	var names []string
	for _, m := range parseMarkerList(`A{PSI}, B{LT}, C, D{PSI;PSI}, E{JVM}, F("y"){LT}, G{LT;PSI}, H{JVM;LT}`) {
		names = append(names, fmt.Sprintf("%s:%v", m.name, m.lightTreeOnly))
	}
	if want := []string{"B:true", "C:false", "E:false", "F:true", "G:false", "H:true"}; !slices.Equal(names, want) {
		t.Errorf("%v, want %v", names, want)
	}
	// Every DIAGNOSTICS line counts.
	c, err = ParseTest("// DIAGNOSTICS: -A\n// DIAGNOSTICS: -B, +C\nfun f() {}\n", "t.kt")
	if err != nil {
		t.Fatal(err)
	}
	if got := c.DirectiveValues("DIAGNOSTICS"); !slices.Equal(got, []string{"-A", "-B, +C"}) {
		t.Errorf("DIAGNOSTICS %q", got)
	}
}

func repoRoot(t *testing.T) string {
	t.Helper()
	dir, err := filepath.Abs("../..")
	if err != nil {
		t.Fatal(err)
	}
	return dir
}

func readBaseline(t *testing.T, path string) map[string]int {
	t.Helper()
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	out := map[string]int{}
	for _, l := range strings.Split(string(b), "\n") {
		if l == "" || strings.HasPrefix(l, "#") {
			continue
		}
		i := strings.LastIndex(l, " x")
		if i < 0 {
			t.Fatalf("%s: malformed line %q", path, l)
		}
		n, err := strconv.Atoi(l[i+2:])
		if err != nil || n <= 0 {
			t.Fatalf("%s: malformed line %q", path, l)
		}
		out[l[:i]] = n
	}
	return out
}

// The checker suite against kotlinc 2.4.21's test data (KESTREL_CONFORMANCE=1; long). The FP, FN,
// CRASH and VERDICT lines must be in testdata/checkers.txt (a ratchet: a new line fails, a gone
// one is logged; KESTREL_CONFORMANCE_BLESS=1 rewrites the baseline). KESTREL_CONFORMANCE_FILTER keeps
// the tests whose path contains it; KESTREL_CONFORMANCE_OUT receives the lines with their text.
// TestBuildBinaryModules compiles the dependency modules of the multi-module tests that are not
// in the cache yet (scripts/ci/build_kotlin_test_modules.sh), running the suite once.
func TestBuildBinaryModules(t *testing.T) {
	if os.Getenv("KESTREL_CONFORMANCE_BUILD_MODULES") != "1" {
		t.Skip("KESTREL_CONFORMANCE_BUILD_MODULES=1 compiles the dependency modules")
	}
	s, err := NewSuite(repoRoot(t))
	if err != nil {
		t.Fatal(err)
	}
	s.BuildModules = true
	files, err := s.Files(os.Getenv("KESTREL_CONFORMANCE_FILTER"))
	if err != nil {
		t.Fatal(err)
	}
	out := s.Run(files, DefaultJobs())
	t.Log("\n" + out.Summary())
	if out.Failed > 0 {
		t.Fatalf("%d tests failed", out.Failed)
	}
}

func TestCheckersConformance(t *testing.T) {
	if os.Getenv("KESTREL_CONFORMANCE") != "1" {
		t.Skip("KESTREL_CONFORMANCE=1 runs the checker suite")
	}
	s, err := NewSuite(repoRoot(t))
	if err != nil {
		t.Fatal(err)
	}
	filter := os.Getenv("KESTREL_CONFORMANCE_FILTER")
	files, err := s.Files(filter)
	if err != nil {
		t.Fatal(err)
	}
	out := s.Run(files, DefaultJobs())
	t.Log("\n" + out.Summary())
	// Every collected test is run, skipped with a reason or failed (a CRASH line); none ran is
	// a broken environment, not a pass.
	if out.Run == 0 {
		t.Fatalf("no test of %d ran", len(files))
	}
	if total := out.Run + out.Failed + skippedCount(out); total != len(files) {
		t.Fatalf("%d tests collected, %d accounted for", len(files), total)
	}
	if p := os.Getenv("KESTREL_CONFORMANCE_OUT"); p != "" {
		if err := os.WriteFile(p, []byte(strings.Join(out.Details, "\n")+"\n"+strings.Join(out.Lines, "\n")+"\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	basePath := "testdata/checkers.txt"
	if os.Getenv("KESTREL_CONFORMANCE_BLESS") == "1" {
		if filter != "" {
			t.Fatal("KESTREL_CONFORMANCE_BLESS needs the whole suite (no KESTREL_CONFORMANCE_FILTER)")
		}
		if out.Failed > 0 {
			t.Fatalf("%d tests failed: not blessed", out.Failed)
		}
		if err := os.WriteFile(basePath, []byte(Baseline(out.Lines)), 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	base := readBaseline(t, basePath)
	if len(base) == 0 {
		t.Fatalf("%s is empty", basePath)
	}
	got := map[string]int{}
	for _, l := range out.Lines {
		got[l]++
	}
	for k, n := range got {
		if n > base[k] {
			t.Errorf("new: %s (x%d, baseline x%d)", k, n, base[k])
		}
	}
	if filter == "" {
		for k, n := range base {
			if got[k] < n {
				t.Logf("gone: %s (x%d, baseline x%d)", k, got[k], n)
			}
		}
	}
}

// TestDebugSource prints the diagnostics of a test-data-style file (KESTREL_DBG_SOURCE), as the
// suite runs it: a debugging aid.
func TestDebugSource(t *testing.T) {
	p := os.Getenv("KESTREL_DBG_SOURCE")
	if p == "" {
		t.Skip("KESTREL_DBG_SOURCE")
	}
	s, err := NewSuite(repoRoot(t))
	if err != nil {
		t.Fatal(err)
	}
	abs, err := filepath.Abs(p)
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("KESTREL_CONFORMANCE_DUMP", "1")
	out := s.Run([]string{abs}, 1)
	t.Log("\n" + out.Summary())
}

// newSuiteOrSkip is NewSuite, skipping the test without the environment unless
// KESTREL_REQUIRE_ENV=1.
func newSuiteOrSkip(t *testing.T) *Suite {
	t.Helper()
	s, err := NewSuite(repoRoot(t))
	if err != nil {
		if os.Getenv("KESTREL_REQUIRE_ENV") == "1" {
			t.Fatal(err)
		}
		t.Skipf("conformance environment: %v", err)
	}
	return s
}

// The tests of the lines testdata/fixed.txt lists (FP and FN lines conformance fixes removed)
// must not report them again.
func TestFixedConformanceLines(t *testing.T) {
	s := newSuiteOrSkip(t)
	b, err := os.ReadFile("testdata/fixed.txt")
	if err != nil {
		t.Fatal(err)
	}
	fixed := map[string]bool{}
	byFile := map[string]bool{}
	for _, l := range strings.Split(string(b), "\n") {
		if l == "" || strings.HasPrefix(l, "#") {
			continue
		}
		fields := strings.Fields(l)
		if len(fields) != 3 {
			t.Fatalf("testdata/fixed.txt: malformed line %q", l)
		}
		path, _, _ := strings.Cut(fields[2], ":")
		fixed[l], byFile[path] = true, true
	}
	var files []string
	all, err := s.Files("")
	if err != nil {
		t.Fatal(err)
	}
	for _, f := range all {
		if byFile[displayPath(f)] {
			files = append(files, f)
		}
	}
	if len(files) != len(byFile) {
		t.Fatalf("%d of the %d tests of testdata/fixed.txt found", len(files), len(byFile))
	}
	out := s.Run(files, DefaultJobs())
	if out.Run != len(files) {
		t.Fatalf("%d of %d tests run\n%s", out.Run, len(files), out.Summary())
	}
	for _, l := range out.Lines {
		if fixed[l] {
			t.Errorf("fixed line back: %s", l)
		}
	}
}

// Test-data-style cases of the conformance fixes beyond the upstream tests: no FP and no FN.
func TestConformanceFixCases(t *testing.T) {
	s := newSuiteOrSkip(t)
	// The dependency modules of the multi-module cases are compiled (and cached) on demand.
	s.BuildModules = true
	cases := map[string]string{
		// The annotations of a local class member with an implicit type are resolved after its
		// initializer; those of a local setter parameter in the setter's scope.
		"localClassAnnotations.kt": `annotation class Anno(val number: String)
fun f() {
    class L {
        @Anno(<!ANNOTATION_ARGUMENT_MUST_BE_CONST!>w<!>)
        var w = "${42}"
            set(@Anno(<!ANNOTATION_ARGUMENT_MUST_BE_CONST!>w<!>) value) = Unit
    }
}
`,
		// @all: annotations are copied to the backing field, getter and setter parameter.
		"allUseSite.kt": `// LANGUAGE: +AnnotationAllUseSiteTarget
annotation class A
class B {
    @get:A
    <!REPEATED_ANNOTATION!>@all:A<!>
    val w: Int = 0
    @all:A
    @set:A
    var v: Int = 0
}
`,
		// Annotations of an underscore type argument; a placeholder past the type parameters.
		"underscore.kt": `@Target(AnnotationTarget.TYPE)
annotation class Anno
fun <K, T> foo(x: (K) -> T): T = x(null!!)
fun <T> bar() {}
fun test() {
    foo<Int, <!UNSUPPORTED!>@Anno<!> _> { it.toString() }
    bar<!WRONG_NUMBER_OF_TYPE_ARGUMENTS!><String, <!OTHER_ERROR!>_<!>><!>()
}
`,
		// R37: an anonymous function returned from a lambda whose expected return type is not a
		// function type (reported twice, as kotlinc does).
		"anonymousInLambda.kt": `fun <T> runLike(block: () -> T): T = block()
fun test() {
    val s: String <!INITIALIZER_TYPE_MISMATCH!>=<!> runLike {
        <!RETURN_TYPE_MISMATCH, RETURN_TYPE_MISMATCH!>fun(): String {
            return ""
        }<!>
    }
}
`,
		// R38: a lambda expected to return a flexible Unit returns Unit.
		"flexibleUnit.kt": `// WITH_STDLIB
// FILE: A.java
import org.jetbrains.annotations.NotNull;
import kotlin.jvm.functions.Function0;
import kotlin.Unit;

public class A {
    public static void run(@NotNull Function0<Unit> foo) {}
}
// FILE: main.kt
fun test() {
    A.run l@ {
        return@l <!NULL_FOR_NONNULL_TYPE!>null<!>
    }
}
`,
		// R39: the modifiers of an anonymous function in statement position.
		"anonymousModifiers.kt": `fun test() {
    <!NOT_YET_SUPPORTED_LOCAL_INLINE_FUNCTION!>inline<!> fun() {}
    <!NO_TAIL_CALLS_FOUND!>tailrec<!> fun() {}
    <!EXTERNAL_DECLARATION_CANNOT_HAVE_BODY!>external<!> fun() {}
}
`,
		// R40: a call of a declaration with a context function type in its signature.
		"contextSignature.kt": `// LANGUAGE: -ContextParameters
fun foo3(): <!UNSUPPORTED_FEATURE!>context(String)<!> () -> Unit = null!!
fun bar() {
    <!UNSUPPORTED_CONTEXTUAL_DECLARATION_CALL!>foo3()<!>
}
`,
		// R41, R43: nested intersections; a backing field type equal up to attributes.
		"types.kt": `// LANGUAGE: +ExplicitBackingFields
fun <F> bar(x: F & <!INCORRECT_RIGHT_COMPONENT_OF_INTERSECTION!><!INCORRECT_LEFT_COMPONENT_OF_INTERSECTION!>Any<!> & <!INCORRECT_RIGHT_COMPONENT_OF_INTERSECTION!>String<!><!>) {}
class Test {
    val f: (Int) -> Unit
        <!REDUNDANT_EXPLICIT_BACKING_FIELD!>field<!>: Int.() -> Unit = {}
}
`,
		// R42: the setter of a property accessed through an unsafe call.
		"invisibleSetter.kt": `open class Base {
    open var y: Int = 1
        protected set
}
class Derived : Base() {
    fun baz(x: Base?) {
        x<!UNSAFE_CALL!>.<!><!INVISIBLE_SETTER!>y<!> = 2
    }
}
`,
		// R44: a sealed Java class that is not abstract.
		"javaSealed.kt": `// FILE: Sealed.java
public sealed class Sealed permits Sealed.Sub {
    public Sealed() {}
    public static final class Sub extends Sealed {}
}
// FILE: test.kt
fun test(s: Sealed) {
    <!NO_ELSE_IN_WHEN!>when<!> (s) {
        is Sealed.Sub -> {}
    }
    Sealed()
}
`,
		// R32: the file facade of 1foo.kt is _1fooKt (NameUtils.getPackagePartClassNamePrefix).
		"facadeName.kt": `// FILE: 1foo.kt
const val X = 1
// FILE: J.java
public class J {
    public static final int Y = _1fooKt.X;
}
// FILE: main.kt
const val Z = J.Y
`,
		// R45: @JvmStatic on an accessor, and on the getter of a constructor property.
		"jvmStaticAccessor.kt": `// WITH_STDLIB
class A(<!JVM_STATIC_NOT_IN_OBJECT_OR_COMPANION!>@get:JvmStatic<!> val x: Int) {
    var p: Int = 1
        <!JVM_STATIC_NOT_IN_OBJECT_OR_COMPANION!>@JvmStatic<!> set(v) {}
}
`,
		// R46: an untargeted @Suppress of a val parameter is also on its property.
		"suppressParameter.kt": `class Bar(
    @Suppress(<!ERROR_SUPPRESSION, ERROR_SUPPRESSION!>"UNRESOLVED_REFERENCE"<!>) val foo: Int,
)
`,
		// R47: a function referenced without a call, with a missing argument.
		"functionCallExpected.kt": `class F { fun bar(x: Int) = x }
fun test(f: F) {
    f.<!FUNCTION_CALL_EXPECTED, NO_VALUE_FOR_PARAMETER!>bar<!>
}
`,
		// R47 (review): the diagnostic ids of different bodies do not mix.
		"functionCallExpectedBodies.kt": `class F { fun bar(x: Int) = x }
fun test1(f: F) {
    f.<!FUNCTION_CALL_EXPECTED, NO_VALUE_FOR_PARAMETER!>bar<!>
}
fun test2(f: F) {
    f.bar(<!ARGUMENT_TYPE_MISMATCH!>""<!>)
}
`,
		// R48: an interface with a supertype call has no callable constructor.
		"interfaceConstructor.kt": `open class C
interface D : <!INTERFACE_WITH_SUPERCLASS, SUPERTYPE_INITIALIZED_IN_INTERFACE!>C<!>()
interface F : <!SUPERTYPE_INITIALIZED_IN_INTERFACE!>D<!><!NO_CONSTRUCTOR!>()<!>
`,
		// R49: a destructuring declaration as a when subject.
		"whenSubject.kt": `data class Foo(val name: String)
fun main(foo: Foo) {
    when (<!ILLEGAL_DECLARATION_IN_WHEN_SUBJECT!>val (name) = foo<!>) {
        else -> {}
    }
}
`,
		// R50: type arguments on a package part.
		"packagePart.kt": `// LANGUAGE: -ForbidUselessTypeArgumentsIn25
// FILE: a/b/c/test.kt
package a.b.c
class C
fun test() {
    val c: a<!TYPE_ARGUMENTS_NOT_ALLOWED_WARNING!><Int><!>.b.c.C = C()
}
`,
		// R51: an unnamed local variable without the feature; R52: a property context clash.
		"unnamed.kt": `// LANGUAGE: -UnnamedLocalVariables, +ContextParameters
fun test() {
    <!MUST_BE_INITIALIZED!>val <!UNSUPPORTED_FEATURE!>_<!>: Int<!>
}
context(<!REDECLARATION!>x<!>: String, <!REDECLARATION!>x<!>: Int)
val clash: String get() = ""
`,
		// R53: a user-defined contract() is an ordinary call.
		"userContract.kt": `// WITH_STDLIB
// OPT_IN: kotlin.contracts.ExperimentalContracts
import kotlin.contracts.*
inline fun contract(builder: ContractBuilder.() -> Unit) {}
inline fun case(block: () -> Unit) {
    contract {
        callsInPlace(<!USAGE_IS_NOT_INLINABLE!>block<!>, InvocationKind.EXACTLY_ONCE)
    }
    return block()
}
`,
		// R54: an override of a hidden JDK member is hidden too (the stdlib extension is called).
		"hiddenOverride.kt": `// WITH_STDLIB
// FULL_JDK
abstract class A : MutableList<String> {
    override fun sort(p0: java.util.Comparator<in String>) {
        super.sort(p0)
    }
}
fun foo(z: A, p: java.util.Comparator<in String>) {
    z.<!DEPRECATION_ERROR!>sort<!>(p)
}
`,
		// R55: suspend and non-suspend members inherited together.
		"mixedSuspend.kt": `interface AsyncVal { suspend fun getVal(): Int = 1 }
interface SyncVal { fun getVal(): Int = 1 }
<!CONFLICTING_INHERITED_MEMBERS, MANY_INTERFACES_MEMBER_NOT_IMPLEMENTED!>class MixSuspend<!> : AsyncVal, SyncVal
`,
		// R56: a nested class of a private class of another file is invisible.
		"privateOuter.kt": `// FILE: 1.kt
private class Private {
    class Public
}
// FILE: 2.kt
import <!INVISIBLE_REFERENCE!>Private<!>.Public
private fun test(y: <!INVISIBLE_REFERENCE!>Public<!>) {}
`,
		// R57: an implicit this receiver of an experimental class; R58: the substituted return
		// type of a member (Iterator<C>.next() is C).
		"optInReceivers.kt": `@RequiresOptIn
annotation class A
@A
open class C {
    fun member() {}
}
fun foo(f: <!OPT_IN_USAGE_ERROR!><!OPT_IN_USAGE_ERROR!>C<!>.() -> Unit<!>) {}
fun test() {
    <!OPT_IN_USAGE_ERROR!>foo<!> {
        <!OPT_IN_USAGE_ERROR!>member<!>()
    }
}
@OptIn(A::class)
abstract class Container : Iterable<C>
fun loop(a: Container) {
    for (c in <!OPT_IN_USAGE_ERROR, OPT_IN_USAGE_ERROR, OPT_IN_USAGE_ERROR, OPT_IN_USAGE_ERROR!>a<!>) {}
}
`,
		// R59: the candidate of an error reference; R60: the explicit backing field read.
		"optInErrorReference.kt": `// WITH_STDLIB
// LANGUAGE: +ExplicitBackingFields
@RequiresOptIn
annotation class A
@A
fun Int.op(s: String) {}
fun test() {
    "".<!OPT_IN_USAGE_ERROR, UNRESOLVED_REFERENCE_WRONG_RECEIVER!>op<!>("")
}
@Target(AnnotationTarget.FIELD)
@RequiresOptIn
annotation class F
val numbers: List<Int>
    <!OPT_IN_MARKER_ON_WRONG_TARGET!>@F<!>
    field = mutableListOf()
fun read() {
    val b: MutableList<Int> = <!OPT_IN_USAGE_ERROR!>numbers<!>
}
`,
		// R61: Inv<T> and Inv<out T> parameters conflict (the specific type is captured); R62: a
		// function conflicts with the constructor of a Java class of the module.
		"projectedOverloads.kt": `// FILE: p/J.java
package p;
public class J {
    public J(String s) {}
}
// FILE: test.kt
package p
class Inv<T>
<!CONFLICTING_OVERLOADS!>fun <T> test5(x: Inv<T>)<!> = x
<!CONFLICTING_OVERLOADS!>fun <T> test5(x: Inv<out T>)<!> = x
<!CONFLICTING_OVERLOADS!>fun J(s: String)<!> { }
`,
		// R63: a call without a callee; R64: a lambda parameter typed by a syntax error.
		"syntaxReferences.kt": `// LANGUAGE: +ContextParameters
infix fun Int.op(x: Any) {}
fun main() {
    val a = 1 op <!SYNTAX!><!SYNTAX!>><!>(1) {}<!>
}
val functionalType: (<!SYNTAX!><!>,) -> Unit = <!SYNTAX!>{ }<!>
val contextual: context(<!SYNTAX!><!>, String) () -> Unit = <!SYNTAX!>{ }<!>
`,
		// R65: a lambda resolved as a top-level lambda is a lambda argument of the enclosing when.
		"whenLambda.kt": `val test4: (String) -> Boolean =
    when {
        true -> <!ARGUMENT_TYPE_MISMATCH!>{ s1, <!CANNOT_INFER_VALUE_PARAMETER_TYPE!>s2<!> -> true }<!>
        else -> null!!
    }
`,
		// R65 (review): return expressions of lambdas analyzed with an expected return type are
		// leaf atoms unless they are calls with candidates (blocks and safe calls are leaves too,
		// as in FirCallCompleter); they are complete then.
		"lambdaReturnLeafAtoms.kt": `// WITH_STDLIB
fun <T> build(block: () -> T): T = block()
val g: (String?) -> List<Int>? = { s -> s?.let { emptyList() } }
val h: (Boolean) -> List<Int> = { c -> if (c) { emptyList() } else { listOf() } }
val k: List<Int> = build { run { emptyList() } }
val m = build<(String?) -> List<Int>?> { { s -> s?.let { emptyList() } } }
`,
		// R66: an inapplicable setValue is reported even when its own diagnostics are not.
		"setValueDelegate.kt": `// DIAGNOSTICS: -UNUSED_PARAMETER
import kotlin.reflect.KProperty
var a1 <!DELEGATE_SPECIAL_FUNCTION_NONE_APPLICABLE, DELEGATE_SPECIAL_FUNCTION_NONE_APPLICABLE!>by<!> <!CANNOT_INFER_PARAMETER_TYPE, CANNOT_INFER_PARAMETER_TYPE!>A()<!>
class A {
  operator fun <T> getValue(t: Any?, p: KProperty<*>): T = null!!
  operator fun <T> setValue(t: Any?, p: KProperty<*>, x: T) = Unit
}
`,
		// R67 (review): the replayed delegate is resolved as the first time, provideDelegate included.
		"enumProvideDelegate.kt": `// WITH_STDLIB
import kotlin.properties.ReadOnlyProperty
import kotlin.reflect.KProperty
enum class E {
    A;
    val d by <!UNINITIALIZED_ENUM_COMPANION!>1<!>
    companion object {
        operator fun Int.provideDelegate(thisRef: Any?, p: KProperty<*>): ReadOnlyProperty<Any?, Int> = ReadOnlyProperty { _, _ -> this }
    }
}
`,
		// R67: the delegate of a member of an enum class is part of the class graph.
		"enumDelegate.kt": `// WITH_STDLIB
import kotlin.properties.ReadOnlyProperty
import kotlin.reflect.KProperty
enum class Enum {
    A;
    val d by <!UNINITIALIZED_ENUM_COMPANION!>foo<!>()
    companion object {
        fun foo(): String = "foo()"
    }
}
operator fun <T> T.provideDelegate(thisRef: Any?, prop: KProperty<*>): ReadOnlyProperty<Any?, T> = ReadOnlyProperty { _, _ -> this }
`,
		// R68: an implicitly typed member read in a contract (CONTRACTS runs before implicit types).
		"contractImplicitType.kt": `// WITH_STDLIB
// OPT_IN: kotlin.contracts.ExperimentalContracts
import kotlin.contracts.*
inline fun case_4(block: () -> Unit) {
    contract { <!ERROR_IN_CONTRACT_DESCRIPTION!>callsInPlace(block, <!INFERENCE_ERROR!>SampleObject.invocationKind<!>)<!> }
    return block()
}
object SampleObject {
    val invocationKind = InvocationKind.EXACTLY_ONCE
}
`,
		// R68 (review): a substitution override of an implicitly typed member is not computed in a
		// contract either (kotlinc 2.4.21 fails with an internal error there).
		"contractFakeOverride.kt": `// WITH_STDLIB
// OPT_IN: kotlin.contracts.ExperimentalContracts
import kotlin.contracts.*
open class Gen<T> { val p = run { 10 } }
class Sub : Gen<String>()
fun Sub.f(): Boolean {
    contract { <!ERROR_IN_CONTRACT_DESCRIPTION!>returns(true) implies (<!INFERENCE_ERROR!>this@f.p<!> == 10)<!> }
    return this.p == 10
}
`,
		// R69: modifiers of call type arguments; R70: assignment to a type parameter; R71: a
		// class with type arguments as an annotation.
		"modifiersAndTargets.kt": `import java.util.ArrayList
class A {
    fun <T> bar() {}
}
fun test4(a: A) {
    a.bar<<!PROJECTION_ON_NON_CLASS_TYPE_ARGUMENT!>out<!> <!REPEATED_MODIFIER!>out<!> Int>()
}
fun <T> assign() {
    <!TYPE_PARAMETER_IS_NOT_AN_EXPRESSION, VARIABLE_EXPECTED!>T<!> = ""
}
@<!NOT_AN_ANNOTATION_CLASS!>ArrayList<!><Int>(1, 1) fun b() {}
`,
		// R77: value parameters are enhanced with the enhanced bounds of the method's own type
		// parameters (T bounded by @NotNull is T & Any).
		"notNullBound.kt": `// LANGUAGE: -DontMakeExplicitNullableJavaTypeArgumentsFlexible -PreciseSimplificationToFlexibleLowerConstraint
// FILE: JavaClass.java
import org.jetbrains.annotations.NotNull;
public class JavaClass {
    public <T extends @NotNull Object> void foo7(T a) {}
}
// FILE: Test.kt
fun test(x: JavaClass) {
    x.<!CANNOT_INFER_PARAMETER_TYPE!>foo7<!>(<!NULL_FOR_NONNULL_TYPE!>null<!>)
}
`,
		// R78: ENABLE_FOREIGN_ANNOTATIONS puts the java8-annotations (TYPE_USE @NotNull) first.
		"foreignAnnotations.kt": `// FULL_JDK
// WITH_STDLIB
// ENABLE_FOREIGN_ANNOTATIONS
// FILE: JavaClass.java
import org.jetbrains.annotations.NotNull;
public class JavaClass {
    static JavaClass ofJetbrains(@NotNull String... args) {
        return new JavaClass();
    }
}
// FILE: main.kt
fun main() {
    JavaClass.ofJetbrains(<!NULL_FOR_NONNULL_TYPE!>null<!>)
}
`,
		// R79: the annotation type ref of a file annotation keeps its type alias.
		"annotationAlias.kt": `// LANGUAGE: +ForbidTypeAliasWithMissingDependencyType
// MODULE: lib
// FILE: some/my/Ann.kt
package some.my
annotation class Ann()
// MODULE: alias(lib)
// FILE: wrapper/KAnn.kt
package wrapper
import some.my.Ann
public typealias KAnn = Ann
// MODULE: app(alias)
// FILE: test.kt
import wrapper.<!UNRESOLVED_IMPORT!>KAnn<!>
@<!MISSING_DEPENDENCY_CLASS, NOT_AN_ANNOTATION_CLASS!>KAnn<!>
fun foo() {}
`,
		// R80: a local data class with a private constructor; R81: an iterator() call with an
		// uninferred type parameter; R82: repeated annotations on an anonymous function's type.
		"localDataAndIterator.kt": `// LANGUAGE: -DataClassCopyRespectsConstructorVisibility
@Target(AnnotationTarget.TYPE)
annotation class Ann
class X
operator fun <T> X.iterator(): Iterable<T> = TODO()
fun local() {
    data class Local <!DATA_CLASS_COPY_VISIBILITY_WILL_BE_CHANGED_WARNING!>private<!> constructor(val x: Int)
    fun Local.foo() {
        <!DATA_CLASS_INVISIBLE_COPY_USAGE_WARNING!>copy<!>()
    }
    for (i in <!CANNOT_INFER_PARAMETER_TYPE, ITERATOR_MISSING!>X()<!>) {
    }
    val f = fun(): @Ann <!REPEATED_ANNOTATION!>@Ann<!> String {
        return ""
    }
}
`,
		// R83: the arguments of a file annotation whose constructor is invisible or unresolved are
		// checked; R84: a protected nested class is no supertype outside the subclasses.
		"fileAnnotationArguments.kt": `// WITH_STDLIB
// DIAGNOSTICS: -INVISIBLE_MEMBER -INVISIBLE_REFERENCE
// FILE: f.kt
@file:JvmPackageName(<!EXPRESSION_EXPECTED_PACKAGE_FOUND!>f<!>)
package f
const val name = "f"
// FILE: g.kt
@file:<!UNRESOLVED_REFERENCE!>Unresolved<!>(<!EXPRESSION_EXPECTED_PACKAGE_FOUND!>g<!>)
package g
`,
		"protectedSupertype.kt": `class A {
    protected interface AProtectedI
}
interface E
class Test4 : E, A.<!INVISIBLE_REFERENCE!>AProtectedI<!>
class D : <!FINAL_SUPERTYPE, SUPERTYPE_NOT_INITIALIZED!>A<!> {
    class Test1 : A.AProtectedI
}
`,
		// R72: cyclic bounds of a local function; R73: bounds of local variable type parameters;
		// R74: a vararg of an anonymous function; R75: an expression body returned into Unit.
		"localDeclarations.kt": `// WITH_STDLIB
// DIAGNOSTICS: -UNUSED_VARIABLE
// FULL_JDK
@JvmInline
value class Foo(val x: Int)
fun bar() {
    fun <<!CYCLIC_GENERIC_UPPER_BOUND!>T: T?<!>> foo() {}
    val <!LOCAL_VARIABLE_WITH_TYPE_PARAMETERS!><T : <!FINAL_UPPER_BOUND!>String<!>><!> a2 = 0
    val g = fun (<!USELESS_VARARG_ON_PARAMETER!><!FORBIDDEN_VARARG_PARAMETER_TYPE!>vararg<!> v: Foo<!>) {}
    val closeable: java.io.Closeable? = null
    val closeFB = fun(): Unit = <!RETURN_TYPE_MISMATCH, RETURN_TYPE_MISMATCH!>closeable?.close()<!>
}
`,
		// R85: `this` of a lambda receiver that could not be inferred carries the error type's
		// diagnostic; a PCLA lambda's receiver type ref keeps the type it was analyzed with
		// (R86, the lazily created candidate system, is TestPclaTypeVariableReceiver).
		"pclaLambdaReceiver.kt": `// WITH_STDLIB
// DIAGNOSTICS: -UNUSED_VARIABLE -UNUSED_EXPRESSION
fun test(k: Int) {
    sequence {
        val references = <!UNRESOLVED_REFERENCE!>Missing<!>(k).apply <!CANNOT_INFER_RECEIVER_PARAMETER_TYPE!>{ val s = <!CANNOT_INFER_RECEIVER_PARAMETER_TYPE!>this<!> }<!>
        yield(<!ARGUMENT_TYPE_MISMATCH!>""<!>)
    }
}
fun test2(k: Int) {
    sequence {
        val references = <!UNRESOLVED_REFERENCE!>Missing<!>(k).apply <!CANNOT_INFER_RECEIVER_PARAMETER_TYPE!>{ }<!>
        <!UNRESOLVED_REFERENCE_WRONG_RECEIVER!>references[1]<!>
        yield(<!ARGUMENT_TYPE_MISMATCH!>""<!>)
    }
}
`,
		// R87: the delegate field and an implicit super call share the super type ref; a lambda
		// has resolved type refs for its receiver and its parameters without declared types.
		"sharedSuperTypeRefs.kt": `@Deprecated("") interface I
@Deprecated("") open class B
class C(i: <!DEPRECATION!>I<!>) : <!DEPRECATION, DEPRECATION!>I<!> by i
class D() : <!DEPRECATION, DEPRECATION, SUPERTYPE_NOT_INITIALIZED!>B<!>
class E : <!DEPRECATION!>B<!>()
fun <T> with2(t: T, f: T.() -> Unit) {}
fun <T> run1(t: T, f: (T) -> Unit) {}
fun test() {
    <!PLATFORM_CLASS_MAPPED_TO_KOTLIN!>with2<!>(java.lang.<!PLATFORM_CLASS_MAPPED_TO_KOTLIN!>Object<!>()) <!PLATFORM_CLASS_MAPPED_TO_KOTLIN!>{}<!>
    <!PLATFORM_CLASS_MAPPED_TO_KOTLIN!>run1<!>(java.lang.<!PLATFORM_CLASS_MAPPED_TO_KOTLIN!>Object<!>()) <!PLATFORM_CLASS_MAPPED_TO_KOTLIN!>{ }<!>
    <!PLATFORM_CLASS_MAPPED_TO_KOTLIN!>run1<!>(java.lang.<!PLATFORM_CLASS_MAPPED_TO_KOTLIN!>Object<!>()) { <!PLATFORM_CLASS_MAPPED_TO_KOTLIN!>x<!> -> }
}
`,
		// R88: the body of a named function in expression position (the nonExpressionElement of
		// an error expression) is checked; R89: a reference resolved with an error
		// (FUNCTION_CALL_EXPECTED) to a deprecated function reports DEPRECATION.
		"namedFunctionExpression.kt": `// DIAGNOSTICS: -UNUSED_VARIABLE
fun bar() {}
@Deprecated("x") fun dep() {}
fun t() {
    val x = fun <!ANONYMOUS_FUNCTION_WITH_NAME!>box<!>() = <!FUNCTION_CALL_EXPECTED!>bar<!>
    val y = fun() = <!DEPRECATION, FUNCTION_CALL_EXPECTED!>dep<!>
}
`,
		// R90: @field: and @delegate: annotations are on the backing field, where
		// FirJvmFieldApplicabilityChecker looks for @JvmField.
		"jvmFieldOnBackingField.kt": `// WITH_STDLIB
class G {
    <!INAPPLICABLE_JVM_FIELD!>@delegate:JvmField<!>
    val s: String by lazy { "s" }
    <!INAPPLICABLE_JVM_FIELD!>@field:JvmField<!>
    private val p = 1
}
`,
		// R92: the annotations of a local type alias are resolved (transformTypeAlias).
		"localTypeAliasAnnotations.kt": `annotation class Anno
fun f() {
    <!UNSUPPORTED_FEATURE!><!WRONG_ANNOTATION_TARGET!>@Anno<!> typealias B = Anno<!>
}
`,
		// R93: the checkers visit the arguments of an error call mapped to no parameter.
		"errorCallArguments.kt": `class C
interface I
fun f(x: Int) {}
fun t(c: C) {
    f(1, <!TOO_MANY_ARGUMENTS!>c <!CAST_NEVER_SUCCEEDS!>as<!> I<!>)
}
`,
		// R94: the type of a provideDelegate result that is a type variable equal to a bounded
		// variable of the delegate expression is that variable's bound (no semi-fixation to
		// another type variable), so getValue returns CharSequence.
		"provideDelegateInnerVariable.kt": `import kotlin.reflect.KProperty
fun <T: CharSequence> md(): Box<T> = TODO()
operator fun <K> Box<K>.provideDelegate(receiver: Any?, property: KProperty<*>): K = TODO()
operator fun <Q> Q.getValue(thisRef: Any?, property: KProperty<*>): Q = TODO()
class Box<V>
val test: String <!DELEGATE_SPECIAL_FUNCTION_RETURN_TYPE_MISMATCH!>by<!> md()
`,
		// R95: the member scope of dynamic (FirDynamicScope) and its call rules; dynamic
		// receivers (FirDynamicReceiverChecker).
		"dynamicScope.kt": `// DIAGNOSTICS: -UNUSED_VARIABLE
fun <!DYNAMIC_RECEIVER_NOT_ALLOWED, UNSUPPORTED!>dynamic<!>.test() {
    <!NONE_APPLICABLE!>foo<!>(a = 1, <!ARGUMENT_PASSED_TWICE!>a<!> = 2)
    val x: Int = bar
    hashCode()
}
`,
		// R97: a type argument inferred to dynamic (the type ref the results writer adds).
		"dynamicTypeArgument.kt": `fun <T> parse(): T = TODO()
fun f(): <!UNSUPPORTED!>dynamic<!> = <!UNSUPPORTED!>parse<!>()
`,
		// R98: the COMMAS positioning marks every comma of the when entry.
		"commaRanges.kt": `fun foo(x: Int, y: Int): Int = when {
    x > 0<!COMMA_IN_WHEN_CONDITION_WITHOUT_ARGUMENT!>,<!> y > 0<!COMMA_IN_WHEN_CONDITION_WITHOUT_ARGUMENT!>,<!> x < 0 -> 1
    else -> 0
}
`,
		// R99: the return type ref the results writer gives a lambda whose return type was not
		// known at its analysis (`run`'s R), with the lambda's source.
		"lambdaReturnTypeRef.kt": `// WITH_STDLIB
fun test(d: <!UNSUPPORTED!>dynamic<!>) {
    <!UNSUPPORTED!>run<!> <!UNSUPPORTED!>{
        d!!
    }<!>
}
`,
		// R109: dependency modules are binary (kotlinc's runner): a deserialized data class copy
		// and a loop through a library class's supertypes; INLINE_FROM_HIGHER_PLATFORM compares
		// the class file version with the module's JVM target.
		"binaryDataClassCopy.kt": `// RUN_PIPELINE_TILL: FRONTEND
// WITH_STDLIB
// MODULE: lib
// FILE: lib.kt
@ExposedCopyVisibility
data class Foo private constructor(val x: Int) {
    companion object {
        fun new() = Foo(1)
    }
}

// MODULE: main(lib)
// PROGRESSIVE_MODE
// FILE: main.kt
fun main() {
    Foo.new().<!DATA_CLASS_INVISIBLE_COPY_USAGE_ERROR!>copy<!>()
}
`,
		"binarySupertypeLoop.kt": `// RUN_PIPELINE_TILL: FRONTEND
// MODULE: lib
// FILE: lib.kt
interface ToSubstitute
interface Intermediate : ToSubstitute

// MODULE: main(lib)
// FILE: main.kt
interface ToSubstitute : <!CYCLIC_INHERITANCE_HIERARCHY!>Intermediate<!>
`,
		"binaryInlineTarget.kt": `// RUN_PIPELINE_TILL: FRONTEND
// MODULE: lib
// JVM_TARGET: 11
// FILE: lib.kt
package lib
inline fun inlineFun(p: () -> Unit) { p() }

// MODULE: main(lib)
// FILE: main.kt
fun main() {
    lib.<!INLINE_FROM_HIGHER_PLATFORM!>inlineFun<!> {}
}
`,
		// R108: the nested classifier scope keeps the last declaration of a name, and a type
		// resolved to a redeclared class keeps that class (its bound lookup tag).
		"redeclaredNestedClass.kt": `class Graph {
    sealed class <!REDECLARATION!>Node<!> {
        inner class Start : <!FINAL_SUPERTYPE, INACCESSIBLE_OUTER_CLASS_RECEIVER!>Node<!>()
    }

    inner class <!REDECLARATION!>Node<!>
}
`,
		// R107: CheckArguments yields InapplicableCandidate on a contradiction of the system also
		// when CreateFreshTypeVariableSubstitutorStage reported it (explicit type argument against a
		// declared bound), as long as the call has arguments.
		"explicitTypeArgumentBoundContradiction.kt": `// FULL_JDK
import java.util.Collections

fun <T : Comparable<T>> kmax(l: Collection<T>): T = TODO()
fun <T : Comparable<T>> kmax0(): T = TODO()

fun f(l: List<Any>) {
    <!INAPPLICABLE_CANDIDATE!>kmax<!><<!UPPER_BOUND_VIOLATED!>Any<!>>(l)
    kmax0<<!UPPER_BOUND_VIOLATED!>Any<!>>()
    Collections.<!INAPPLICABLE_CANDIDATE!>max<!><<!UPPER_BOUND_VIOLATED!>Any<!>>(l)
}
`,
		// R106: a Java member overriding a Kotlin member with an implicit return type is enhanced
		// with a deferred return type, computed from the overridden types when needed.
		"javaOverrideOfImplicitType.kt": `// FILE: Java1.java
public class Java1 extends KotlinClass {
    @Override
    public String a() { return "2"; }
    @Override
    public String getB() { return "2"; }
}

// FILE: test.kt
open class KotlinClass {
    open fun a() = "1"
    open val b = "1"
}

class B : Java1() {
    override fun a(): <!RETURN_TYPE_MISMATCH_ON_OVERRIDE!>String?<!> = super.a()
    override val b: <!PROPERTY_TYPE_MISMATCH_ON_OVERRIDE!>String?<!> = super.b
}

fun u(j: Java1): String = j.a() + j.b
`,
		// R105: the property copy of a val parameter annotation is resolved again when kept on
		// the property (default targets), not when it applies to the parameter only.
		"parameterPropertyAnnotationCopy.kt": `@Target(AnnotationTarget.VALUE_PARAMETER)
annotation class P(val i: Int)

class C(@<!NOT_AN_ANNOTATION_CLASS, NOT_AN_ANNOTATION_CLASS!>C<!>(1) val x: Int, @P(<!ARGUMENT_TYPE_MISMATCH!>""<!>) val y: Int)
`,
		// R104: transformAnnotationCallPreCollectionLiterals keys the candidate's argument mapping
		// by position, so a positional argument after named ones takes a later parameter.
		"javaAnnotationPositionalAfterNamed.kt": `// FILE: A.java
public @interface A {
    String[] value();
    Class<?> x() default Integer.class;
    int y() default 1;
}

// FILE: b.kt
@A(x = Any::class, value = ["5", "6"], <!MIXING_NAMED_AND_POSITIONAL_ARGUMENTS, POSITIONED_VALUE_ARGUMENT_FOR_JAVA_ANNOTATION!>"7"<!>, y = 3) fun test10() {}
@A(x = Any::class, <!MIXING_NAMED_AND_POSITIONAL_ARGUMENTS!>*arrayOf("5", "6")<!>, <!MIXING_NAMED_AND_POSITIONAL_ARGUMENTS!>"7"<!>, y = 3) fun test9() {}
fun local() {
    @A(x = Any::class, value = ["5"], <!MIXING_NAMED_AND_POSITIONAL_ARGUMENTS, POSITIONED_VALUE_ARGUMENT_FOR_JAVA_ANNOTATION!>"7"<!>, y = 3) val v = 1
}
`,
		// R103: before 2.4 a nullable explicit type argument of a Java call is made flexible and
		// kept in ExplicitTypeArgumentIfMadeFlexibleSyntheticallyTypeAttribute for the warnings.
		"explicitTypeArgumentMadeFlexible.kt": `// FULL_JDK
// LANGUAGE: -DontMakeExplicitNullableJavaTypeArgumentsFlexible
import java.util.Collections

fun f(): List<String> {
    val l: List<String> = <!TYPE_MISMATCH_BASED_ON_JAVA_ANNOTATIONS!>Collections.singletonList<String?>("")<!>
    return <!TYPE_MISMATCH_BASED_ON_JAVA_ANNOTATIONS!>Collections.singletonList<String?>("")<!>
}
`,
		// R102: a lambda still postponed when the outer lambda's returns are collected (the last
		// statement) contributes no return@outer to its return type.
		"postponedNestedLambdaReturn.kt": `fun bar() {
    val x = l@{ { <!RETURN_NOT_ALLOWED, RETURN_TYPE_MISMATCH!>return@l<!> } }
    val x2 = l@{ run { return@l }; 2 }
}
`,
		// R101: a provideDelegate resolved to `receiver.invoke` is completed as a copy; the
		// original call kept as the delegate has no receivers (no NOT_FUNCTION_AS_OPERATOR).
		"provideDelegateInvoke.kt": `import kotlin.reflect.KProperty
interface A<T1>
interface B<T2>
class C<T3> { operator fun getValue(x: Any?, p: KProperty<*>): String = "" }

val <X1> A<X1>.provideDelegate: B<X1> get() = TODO()
operator fun <X2> B<X2>.invoke(x: Any?, y: Any?): C<X2> = TODO()

class E { operator fun getValue(x: Any?, p: KProperty<*>): String = "" }
val provideDelegate: E.(Any?, Any?) -> E = { _, _ -> this }
fun foo(a: A<String>, e: E) {
    val x1 by a
    x1.length
    val z by e
    z.length
}
`,
		// R96 review: a non-root delegate session (the delegate uses buildList's variable) writes
		// the getValue property candidate to its receiver access, not over the invoke call.
		"nonRootDelegateInvoke.kt": `// WITH_STDLIB
interface C<T3>
interface D<T4>
val <X3> C<X3>.getValue: D<X3> get() = TODO()
operator fun <X4> D<X4>.invoke(x: Any?, y: Any?): X4 = TODO()
fun <E> mk(l: MutableList<E>): C<E> = TODO()

fun foo() = buildList {
    add("")
    val y1 by <!NOT_FUNCTION_AS_OPERATOR!>mk(this)<!>
    y1.length
}
`,
	}
	dir := t.TempDir()
	var files []string
	for name, text := range cases {
		p := filepath.Join(dir, name)
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
		files = append(files, p)
	}
	out := s.Run(files, 1)
	if out.Run != len(files) {
		t.Fatalf("%d of %d tests run\n%s", out.Run, len(files), out.Summary())
	}
	for _, l := range out.Lines {
		t.Errorf("%s", l)
	}
	if t.Failed() {
		t.Log("\n" + out.Summary())
	}
}

// A test with a .fail file beside it (an expected kotlinc exception upstream) has no verdict.
func TestFailFileSkipsTest(t *testing.T) {
	s := newSuiteOrSkip(t)
	dir := t.TempDir()
	test := filepath.Join(dir, "crashes.kt")
	if err := os.WriteFile(test, []byte("fun f(): Int = <!TYPE_MISMATCH!>\"\"<!>\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "crashes.fail"), []byte("java.lang.IllegalStateException\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	out := s.Run([]string{test}, 1)
	if out.Run != 0 || out.Skipped["kotlinc internal error"] != 1 || len(out.Lines) != 0 {
		t.Fatalf("run %d, skipped %v, lines %v", out.Run, out.Skipped, out.Lines)
	}
}

func skippedCount(o *Outcome) int {
	n := 0
	for _, v := range o.Skipped {
		n += v
	}
	return n
}

// The verdict comes from the parsed directives of any file section.
func TestVerdictOf(t *testing.T) {
	for _, tc := range []struct {
		src      string
		hasError bool
		want     kotlincVerdict
	}{
		{"// RUN_PIPELINE_TILL: BACKEND\nfun f() {}\n", false, kotlincAccepts},
		{"// RUN_PIPELINE_TILL: FRONTEND\nfun f() {}\n", true, kotlincRejects},
		{"// RUN_PIPELINE_TILL: FRONTEND\nfun f() {}\n", false, kotlincUnmarked},
		{"// RUN_PIPELINE_TILL: BACKEND\n// IGNORE_FIR_DIAGNOSTICS\nfun f() {}\n", false, kotlincRejects},
		{"// RUN_PIPELINE_TILL: BACKEND\n// IGNORE_ERRORS\nfun f() {}\n", false, 0},
		{"// FILE: a.kt\nfun f() {}\n// FILE: b.kt\n// RUN_PIPELINE_TILL: BACKEND\n", false, kotlincAccepts},
		{"fun f() {}\n", true, 0},
	} {
		c, err := ParseTest(tc.src, "t.kt")
		if err != nil {
			t.Fatal(err)
		}
		if got := verdictOf(c, tc.hasError); got != tc.want {
			t.Errorf("%q: %v, want %v", tc.src, got, tc.want)
		}
	}
}
