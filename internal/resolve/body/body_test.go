package body_test

import (
	"fmt"
	"os"
	"runtime"
	"slices"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// resolveSource resolves one Kotlin file over kotlin-stdlib (STATUS, IMPLICIT_TYPES and
// BODY_RESOLVE) and fails on an internal error.
func resolveSource(t *testing.T, source string) (*resolver.MemoryProject, *body.Phase) {
	t.Helper()
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		if os.Getenv("KESTREL_REQUIRE_ENV") == "1" {
			t.Fatal("no kotlin-stdlib jar")
		}
		t.Skip("no kotlin-stdlib jar")
	}
	m := resolver.MemoryModule{Name: "m", Files: []resolver.MemoryFile{{Name: "test.kt", Text: source}}, Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, jars[:1], resolver.HarnessOptions{Compiler: metadata.Kotlinc2421})
	if err != nil {
		t.Fatal(err)
	}
	resolver.RunHeaderPhasesSequential(p.Resolver)
	phase := body.CreatePhase(p.Resolver)
	for _, f := range body.Run(phase, false).Failures {
		t.Fatalf("internal error: %v\n%s", f.Value, f.Stack)
	}
	return p, phase
}

func diagnosticFactories(p *resolver.MemoryProject, phase *body.Phase) []string {
	var out []string
	for _, d := range body.CollectDiagnostics(phase, []sema.FileId{p.Resolver.Sessions[0].Sources.Files[0].Id}) {
		out = append(out, d.Factory)
	}
	return out
}

// Local type parameters with cyclic bounds: the bounds are unbound like those of non-local ones,
// and smart casts on a value of such a type terminate (review of Phase 7 part 3).
func TestCyclicLocalTypeParameterBounds(t *testing.T) {
	resolveSource(t, `
fun f() {
    fun <T : U, U : T> g(x: T) {
        if (x is String) x.length
        val y: U = x
    }
    class L<A : B, B : A>(val a: A) {
        fun h() { if (a != null) a.hashCode() }
    }
}
`)
}

// manyLoopsThenAssignments is a function with n loops followed by n assignments of one variable.
func manyLoopsThenAssignments(n int) string {
	var b strings.Builder
	b.WriteString("fun f(c: Boolean) {\n    var x: Any? = null\n")
	for i := 0; i < n; i++ {
		fmt.Fprintf(&b, "    while (c) { val y%d = %d }\n", i, i)
	}
	for i := 0; i < n; i++ {
		fmt.Fprintf(&b, "    x = %d\n", i)
	}
	b.WriteString("    if (x is Int) x.inc()\n}\n")
	return b.String()
}

// The local variable assignment analyzer records each assignment after a run of loops once, not
// once per loop (review of Phase 7 part 3: quadratic memory): four times the loops and the
// assignments allocate about four times as much, not sixteen.
func TestAssignmentsAfterManyLoops(t *testing.T) {
	alloc := func(n int) uint64 {
		source := manyLoopsThenAssignments(n)
		var before, after runtime.MemStats
		runtime.GC()
		runtime.ReadMemStats(&before)
		resolveSource(t, source)
		runtime.ReadMemStats(&after)
		return after.TotalAlloc - before.TotalAlloc
	}
	small, large := alloc(1000), alloc(4000)
	t.Logf("%d MB, %d MB", small>>20, large>>20)
	if large > 6*small {
		t.Fatalf("allocations grow quadratically: %d MB for 1,000 loops and assignments, %d MB for 4,000", small>>20, large>>20)
	}
}

// Lambdas in annotation arguments (review of Phase 7 part 3; both the Rust and the Go port
// crashed in the graph builder, as kotlinc 2.4.21 does on @Anno(listOf({ it })):
// lambdaInCallInAnnotation.fail). The diagnostics are those of kotlinc's latestLV run of that
// test, without the checker's ANNOTATION_ARGUMENT_MUST_BE_CONST (R18).
func TestLambdasInAnnotationArguments(t *testing.T) {
	p, phase := resolveSource(t, `
annotation class Anno(val x: String)
annotation class Foo(val x: Int)

@Anno(x = listOf({ it }))
fun method() {}

val a: (@Foo(10) suspend (Int) -> Unit) get() = {}
val b: @Foo({}) ((x: @Foo(10) (@Foo(11) () -> Int) -> Int) -> Unit) get() = {}
`)
	got := strings.Join(diagnosticFactories(p, phase), " ")
	for _, want := range []string{"ARGUMENT_TYPE_MISMATCH", "CANNOT_INFER_PARAMETER_TYPE", "UNRESOLVED_REFERENCE"} {
		if !strings.Contains(got, want) {
			t.Errorf("no %s among %s", want, got)
		}
	}
}

// Lambdas in arguments of unresolved type annotations of a property with a getter
// (psi/annotation/functionalTypes/withParentheses/withParameter.kt; kotlinc reports the
// unresolved annotation, both ports crashed: "no common ancestor of flows").
func TestLambdasInUnresolvedTypeAnnotations(t *testing.T) {
	resolveSource(t, `// COMPILATION_ERRORS

// Issue: KT-31734

val x: (@Foo(10) suspend (Int) -> Unit) get() = {}

val x: @Foo({}) ((x: @Foo(10) (@Foo(11) () -> Int) -> Int) -> Unit) get() = {}

val x: suspend @Foo(10) (x: @Foo(10) (@Foo("") (x: kotlin.Any) -> Int) -> Int) -> Unit get() = {}

val x: Comparable<@Foo(10) @Bar(10) @Foo(listOf(10)) (x: kotlin.Any) -> Unit> get() = {}

val x: Any = {} as @Foo({ x: Int -> 10}) suspend (x: @Foo(10) Foo) -> (y: @Foo(10) Bar) -> Unit

fun foo(x: (@Foo(10) (@Foo({ x: Int -> 10}) kotlin.Any)->()->Unit)) = x

fun foo(x: suspend @Foo(10) @Bar(10 + @Foo 3) (kotlin.Any) -> Unit = { x: Int -> x }) {}

fun foo() {
    val x: @Foo(10) suspend @Bar(throw Exception()) (Coomparable<kotlin.Any>) -> Unit = {}
}

fun foo() {
    val x = { x: suspend @Foo(null) (Coomparable<@Foo(10) @Bar(10) @Foo(10) () -> Unit>) -> () -> Unit -> x }
}

abstract class A {
    abstract var x: @Foo(10 as @Foo suspend (Int) -> ((Int) -> Unit)) suspend (suspend (Int) -> ((Int) -> Unit)) -> Int
}

fun foo(vararg x: @Foo(10) @Bar(10) @Foo(Any) (Any) -> Unit) = 10

fun foo(): @Foo.Bar(@Foo x) suspend (Nothing) -> Unit = {}

fun foo(): () -> @Foo.Bar('1') suspend (Bar) -> Unit = {}

val x: Any get() = fun(): @Foo("") (Coomparable<Nothing>) -> Unit {}

fun foo() {
    var x: (@Foo(object {}) (()->Unit)-> ()->Unit) -> Unit = {}
}

fun foo(x: Any) {
    if (x as @Foo({}) @Bar(10) @Foo(10) (()->Unit) -> Unit is suspend @Foo(10) @Bar(10) @Foo(10) (()->Unit) -> Unit) {}
}

fun foo(y: Any) {
    var x = y as (@Foo({}) suspend (()->Unit) -> (()->Unit) -> Unit) -> Unit
}
`)
}

// The type annotations of a local variable are transformed once; an anonymous object in the
// arguments of an unresolved one crashed the second transformation.
func TestAnonymousObjectInUnresolvedLocalTypeAnnotation(t *testing.T) {
	resolveSource(t, `
fun f() {
    var x: (@Foo(object {}) () -> Unit) = {}
}
`)
}

// Implicit types across files resolved in parallel: on-demand resolutions of one declaration wait
// for each other, and a cycle of declarations across goroutines does not deadlock (review of
// Phase 7 part 3). The results are the same on every run.
func TestParallelImplicitTypes(t *testing.T) {
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		t.Skip("no kotlin-stdlib jar")
	}
	var files []resolver.MemoryFile
	const n = 40
	for i := 0; i < n; i++ {
		next := (i + 1) % n
		files = append(files, resolver.MemoryFile{Name: fmt.Sprintf("f%d.kt", i), Text: fmt.Sprintf(`package p
val chain%d = chain%d
fun f%d() = g%d().toString() + f%d()
fun g%d() = listOf(%d).map { it + 1 }
val shared%d = shared0.hashCode() + %d
`, i, next, i, i, next, i, i, i, i)})
	}
	render := func() string {
		m := resolver.MemoryModule{Name: "m", Files: files, Language: resolver.DefaultLanguageVersionSettings()}
		p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, jars[:1], resolver.HarnessOptions{Compiler: metadata.Kotlinc2421})
		if err != nil {
			t.Fatal(err)
		}
		resolver.RunHeaderPhasesSequential(p.Resolver)
		phase := body.CreatePhase(p.Resolver)
		for _, f := range body.Run(phase, true).Failures {
			t.Fatalf("internal error: %v\n%s", f.Value, f.Stack)
		}
		var b strings.Builder
		for _, syms := range p.Resolver.Sessions[0].Sources.FileSymbols {
			for _, d := range syms.DeclSymbols {
				if d.Kind == resolver.DeclCallable {
					if ty, ok := d.Callable.Data().ReturnType.Get(); ok {
						fmt.Fprintf(&b, "%s: %s\n", d.Callable.Name(), sema.RenderType(ty))
					}
				}
			}
		}
		return b.String()
	}
	first := render()
	for i := 0; i < 3; i++ {
		if again := render(); again != first {
			t.Fatalf("implicit types differ between runs:\n%s\n---\n%s", first, again)
		}
	}
}

// The delegated constructor call of a class whose supertype is `dynamic` is erroneous without a
// diagnostic, like kotlinc (R21 of docs/GO_REWRITE.md): no constructor of the dynamic type is
// looked up.
func TestDynamicSupertypeConstructorCall(t *testing.T) {
	p, phase := resolveSource(t, `
class C(x: Int) : dynamic
`)
	for _, f := range diagnosticFactories(p, phase) {
		if f == "UNRESOLVED_REFERENCE" || f == "INVISIBLE_REFERENCE" {
			t.Errorf("unexpected %s for the super call of a dynamic supertype", f)
		}
	}
}

// R22: bare types are allowed for a cast type, not for the types of a function type: the
// receiver `G` of `G.(G) -> G` misses its type argument like the other two
// (cast/bare/AsNestedBare.kt).
func TestNoBareTypesInFunctionTypeOfCast(t *testing.T) {
	p, phase := resolveSource(t, `
interface G<T>
fun test(x: Any): Any = x as G.(G) -> G
`)
	n := 0
	for _, f := range diagnosticFactories(p, phase) {
		if f == "WRONG_NUMBER_OF_TYPE_ARGUMENTS" {
			n++
		}
	}
	if n != 3 {
		t.Errorf("WRONG_NUMBER_OF_TYPE_ARGUMENTS reported %d times, want 3 (receiver, parameter, return type)", n)
	}
}

// A top-level property with @LowPriorityInOverloadResolution does not hide an object of the same
// name (TowerLevelHandler: objects are looked up on the same level unless the best candidate
// stops the resolution).
func TestLowPriorityPropertyAndObject(t *testing.T) {
	p, phase := resolveSource(t, `
@file:Suppress("INVISIBLE_MEMBER", "INVISIBLE_REFERENCE")
@kotlin.internal.LowPriorityInOverloadResolution
val baz get() = ""
object baz { val qux = 1 }
fun test(): Int = baz.qux
`)
	for _, f := range diagnosticFactories(p, phase) {
		if f == "UNRESOLVED_REFERENCE" || f == "RETURN_TYPE_MISMATCH" {
			t.Errorf("%s: baz.qux did not resolve through object baz", f)
		}
	}
}

// The control-flow analyses run when their graphs are completed (body/cfa): one case per
// analysis, with the factories kotlinc reports.
func TestCfaDiagnostics(t *testing.T) {
	for _, c := range []struct {
		name, source string
		want         []string
	}{
		{"uninitialized local", `fun f(): Int { val x: Int; return x }`, []string{"UNINITIALIZED_VARIABLE"}},
		{"val reassignment", `fun f() { val x: Int; x = 1; x = 2 }`, []string{"VAL_REASSIGNMENT"}},
		{"captured initialization", `fun f() { val x: Int; run2 { x = 1 } }
fun run2(g: () -> Unit) = g()`, []string{"CAPTURED_VAL_INITIALIZATION"}},
		{"no return", `fun f(b: Boolean): Int { if (b) return 1 }`, []string{"NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY"}},
		{"tailrec", `tailrec fun f(n: Int): Int = if (n == 0) 0 else 1 + f(n - 1)`, []string{"NON_TAIL_RECURSIVE_CALL", "NO_TAIL_CALLS_FOUND"}},
		{"member property", `class C { val x: Int; val y = x + 1; init { x = 1 } }`, []string{"UNINITIALIZED_VARIABLE"}},
		{"enum entry", `enum class E(val v: Int) { A(B.v), B(1) }`, []string{"UNINITIALIZED_ENUM_ENTRY"}},
		{"enum companion", `enum class E { A; val x = foo; companion object { val foo = 1 } }`, []string{"UNINITIALIZED_ENUM_COMPANION"}},
		{"fine", `fun f(b: Boolean): Int { val x: Int; if (b) x = 1 else x = 2; return x }`, nil},
	} {
		t.Run(c.name, func(t *testing.T) {
			p, phase := resolveSource(t, c.source)
			var got []string
			for _, d := range phase.CfaDiagnostics(p.Resolver.Sessions[0].Sources.Files[0].Id) {
				got = append(got, d.Factory)
			}
			slices.Sort(got)
			want := slices.Clone(c.want)
			slices.Sort(want)
			if !slices.Equal(got, want) {
				t.Errorf("got %v, want %v", got, want)
			}
		})
	}
}

func countFactory(factories []string, name string) int {
	n := 0
	for _, f := range factories {
		if f == name {
			n++
		}
	}
	return n
}

// R85: `this` bound to a receiver whose type is an error type reports the error type's
// diagnostic (transformQualifiedAccessExpression: callee.replaceDiagnostic): the uninferred
// receiver of `ap`'s lambda gives CANNOT_INFER_PARAMETER_TYPE on `ap`, the lambda and `this`.
func TestThisOfUninferredLambdaReceiver(t *testing.T) {
	p, phase := resolveSource(t, `
fun <T> T.ap(block: T.() -> Unit): T = this
fun test() {
    val r = Missing(1).ap {
        val s = this
    }
}
`)
	if n := countFactory(diagnosticFactories(p, phase), "CANNOT_INFER_PARAMETER_TYPE"); n != 3 {
		t.Errorf("CANNOT_INFER_PARAMETER_TYPE reported %d times, want 3 (ap, the lambda, this)", n)
	}
}

// R85, R86: in a PCLA lambda, `apply`'s receiver type is still a type variable when its lambda is
// analyzed (CANNOT_INFER_RECEIVER_PARAMETER_TYPE on the lambda and `this`, not the uninferred
// type parameter); the candidate system is created lazily, so `references[1]` on that type
// variable is inapplicable (TypeVariablesInExplicitReceivers) and the yield argument mismatches.
func TestPclaTypeVariableReceiver(t *testing.T) {
	p, phase := resolveSource(t, `
fun test(k: Int) {
    sequence {
        val references = Missing(k).apply { val s = this }
        yield("")
    }
}
fun test2(k: Int) {
    sequence {
        val references = Missing(k).apply { }
        references[1]
        yield("")
    }
}
`)
	fs := diagnosticFactories(p, phase)
	for _, w := range []struct {
		factory string
		n       int
	}{
		{"CANNOT_INFER_RECEIVER_PARAMETER_TYPE", 3},
		{"CANNOT_INFER_PARAMETER_TYPE", 3},
		{"UNRESOLVED_REFERENCE_WRONG_RECEIVER", 1},
		{"ARGUMENT_TYPE_MISMATCH", 2},
	} {
		if n := countFactory(fs, w.factory); n != w.n {
			t.Errorf("%s reported %d times, want %d (%v)", w.factory, n, w.n, fs)
		}
	}
}

// R107: a contradiction between an explicit type argument and a declared bound makes a call with
// arguments inapplicable (CheckArguments), also after CreateFreshTypeVariableSubstitutorStage
// reported it; a call without arguments stays applicable.
func TestExplicitTypeArgumentBoundContradiction(t *testing.T) {
	p, phase := resolveSource(t, `
fun <T : Comparable<T>> kmax(l: Collection<T>): T = TODO()
fun <T : Comparable<T>> kmax0(): T = TODO()

fun f(l: List<Any>) {
    kmax<Any>(l)
    kmax0<Any>()
}
`)
	if n := countFactory(diagnosticFactories(p, phase), "INAPPLICABLE_CANDIDATE"); n != 1 {
		t.Errorf("INAPPLICABLE_CANDIDATE reported %d times, want 1 (kmax only)", n)
	}
}

// R108: the super constructor call of a type resolved to a redeclared class calls that class's
// constructor (the inner Node: INACCESSIBLE_OUTER_CLASS_RECEIVER).
func TestRedeclaredNestedClassSuperCall(t *testing.T) {
	p, phase := resolveSource(t, `
class Graph {
    sealed class Node {
        inner class Start : Node()
    }

    inner class Node
}
`)
	if n := countFactory(diagnosticFactories(p, phase), "INACCESSIBLE_OUTER_CLASS_RECEIVER"); n != 1 {
		t.Errorf("INACCESSIBLE_OUTER_CLASS_RECEIVER reported %d times, want 1", n)
	}
}
