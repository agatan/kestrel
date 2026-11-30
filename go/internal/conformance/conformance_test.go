package conformance

import (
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
	var names []string
	for _, m := range parseMarkerList(`A{PSI}, B{LT}, C, D{PSI;PSI}, E{JVM}, F("y"){LT}`) {
		names = append(names, m.name)
	}
	if !slices.Equal(names, []string{"B", "C", "E", "F"}) {
		t.Errorf("%v", names)
	}
}

func repoRoot(t *testing.T) string {
	t.Helper()
	dir, err := filepath.Abs("../../..")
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
		n, err := strconv.Atoi(l[i+2:])
		if i < 0 || err != nil {
			t.Fatalf("%s: malformed line %q", path, l)
		}
		out[l[:i]] = n
	}
	return out
}

// The checker suite against kotlinc 2.4.21's test data (KTRS_CONFORMANCE=1; long). The FP, FN,
// CRASH and VERDICT lines must be in testdata/checkers.txt (a ratchet: a new line fails, a gone
// one is logged; KTRS_CONFORMANCE_BLESS=1 rewrites the baseline). KTRS_CONFORMANCE_FILTER keeps
// the tests whose path contains it; KTRS_CONFORMANCE_OUT receives the lines with their text.
func TestCheckersConformance(t *testing.T) {
	if os.Getenv("KTRS_CONFORMANCE") != "1" {
		t.Skip("KTRS_CONFORMANCE=1 runs the checker suite")
	}
	s, err := NewSuite(repoRoot(t))
	if err != nil {
		t.Fatal(err)
	}
	filter := os.Getenv("KTRS_CONFORMANCE_FILTER")
	files := s.Files(filter)
	out := s.Run(files, DefaultJobs())
	t.Log("\n" + out.Summary())
	if p := os.Getenv("KTRS_CONFORMANCE_OUT"); p != "" {
		if err := os.WriteFile(p, []byte(strings.Join(out.Details, "\n")+"\n"+strings.Join(out.Lines, "\n")+"\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	basePath := "testdata/checkers.txt"
	if os.Getenv("KTRS_CONFORMANCE_BLESS") == "1" {
		if filter != "" {
			t.Fatal("KTRS_CONFORMANCE_BLESS needs the whole suite (no KTRS_CONFORMANCE_FILTER)")
		}
		if err := os.WriteFile(basePath, []byte(Baseline(out.Lines)), 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	base := readBaseline(t, basePath)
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

// TestDebugSource prints the diagnostics of a test-data-style file (KTRS_DBG_SOURCE), as the
// suite runs it: a debugging aid.
func TestDebugSource(t *testing.T) {
	p := os.Getenv("KTRS_DBG_SOURCE")
	if p == "" {
		t.Skip("KTRS_DBG_SOURCE")
	}
	s, err := NewSuite(repoRoot(t))
	if err != nil {
		t.Fatal(err)
	}
	abs, err := filepath.Abs(p)
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("KTRS_CONFORMANCE_DUMP", "1")
	out := s.Run([]string{abs}, 1)
	t.Log("\n" + out.Summary())
}

// newSuiteOrSkip is NewSuite, skipping the test without the environment unless
// KTRS_REQUIRE_ORACLE=1.
func newSuiteOrSkip(t *testing.T) *Suite {
	t.Helper()
	s, err := NewSuite(repoRoot(t))
	if err != nil {
		if os.Getenv("KTRS_REQUIRE_ORACLE") == "1" {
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
	for _, f := range s.Files("") {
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
