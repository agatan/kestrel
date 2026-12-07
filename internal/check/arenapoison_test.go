package check

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/slab"
)

// The transformers' arenas are reset and reused once a file or designated declaration is
// resolved (body.workerArenas): nothing may use an object of them afterwards. With
// slab.Poison, a reset clears the objects and never hands their memory out again, so a missed
// reference reads zeros: the output must still be the one without any reuse, with no crash.
// The sources exercise what keeps calls, systems and flows around: lambdas and builder
// inference, overload ambiguity and inapplicable candidates, error references with candidates
// (function call expected), smart casts across branches, implicit types resolved on demand
// from other files (nested transformers), local classes and delegates.
func TestArenaPoisonMatches(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	lib := `package p
fun <T, R> T.pipe(f: (T) -> R): R = f(this)
fun over(x: Int) = x
fun over(x: String) = x.length
fun implicitLater() = inferMe(3)
fun inferMe(n: Int) = n * 2
class Box<T>(val v: T) { fun <R> map(f: (T) -> R) = Box(f(v)) }
val lazyValue by lazy { listOf(1, 2).map { it * 2 } }
`
	user := `package p
fun inferMe%[1]d(n: Int) = implicitLater() + n
fun uses%[1]d(a: Any?, xs: List<Int>): Int {
    val s = buildList { add(1); add(xs.size); addAll(xs.filter { it > %[1]d }) }
    val m = xs.associateWith { it.toString() }.mapValues { (k, v) -> v.length + k }
    val b = Box(xs).map { it.sum() }.map { it.toString() }.v
    if (a is String && a.length > 1) return a.length + s.size
    when (a) { is Int -> return a + m.size; is List<*> -> return a.size }
    val err = over(listOf(1))
    val ambiguous = over(null)
    val notCallable = b()
    val noCompanion = Box
    val callExpected = implicitLater + 1
    val missing = undefinedName%[1]d(1) { it }
    return xs.fold(0) { acc, x -> acc + x }.pipe { it + err + b.length }
}
fun locals%[1]d(): Int {
    class Local(val x: Int) { fun twice() = x.pipe { it * 2 } }
    val l = Local(%[1]d)
    val f = fun(y: Int): Int = y + l.twice()
    return try { f(1) } catch (e: Exception) { -1 } finally { }
}
`
	dir := t.TempDir()
	files := map[string]string{filepath.Join(dir, "src/lib.kt"): lib}
	sources := []string{filepath.Join(dir, "src/lib.kt")}
	for i := range 6 {
		p := filepath.Join(dir, "src", fmt.Sprintf("user%d.kt", i))
		files[p] = fmt.Sprintf(user, i)
		sources = append(sources, p)
	}
	for p, text := range files {
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	model := map[string]any{"rootDir": dir, "gradleVersion": "9", "detekt": []any{}, "compilations": []any{map[string]any{
		"project": ":m", "projectDir": dir, "task": "compileKotlin", "sources": sources, "libraries": jars,
		"friendPaths": []string{}, "destination": filepath.Join(dir, "out"), "outputs": []string{filepath.Join(dir, "out")},
	}}}
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(dir, "build/kestrel"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "build/kestrel/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	run := func(poison, reuse bool) (int, string) {
		defer func(p, d bool) { slab.Poison, body.ArenaReuseDisabled = p, d }(slab.Poison, body.ArenaReuseDisabled)
		slab.Poison, body.ArenaReuseDisabled = poison, !reuse
		if err := os.RemoveAll(filepath.Join(dir, "build/kestrel/go-cache")); err != nil {
			t.Fatal(err)
		}
		var out, errOut bytes.Buffer
		code := Run(dir, Options{Format: FormatText, TypesOnly: true, Version: "test"}, &out, &errOut)
		if strings.Contains(errOut.String(), "panic") || strings.Contains(errOut.String(), "internal error") {
			t.Fatalf("poison %v: crash:\n%s", poison, errOut.String())
		}
		return code, out.String()
	}
	code, plain := run(false, false)
	for _, poison := range []bool{true, false} {
		reuseCode, reused := run(poison, true)
		if code != reuseCode || plain != reused {
			t.Fatalf("with reused arenas, poison %v (exit %d):\n%s\nwithout reuse (exit %d):\n%s", poison, reuseCode, reused, code, plain)
		}
	}
	for _, want := range []string{"None of the following candidates is applicable", "Unresolved reference", "companion object", "invocation"} {
		if !strings.Contains(plain, want) {
			t.Errorf("the sources report no %s:\n%s", want, plain)
		}
	}
}
