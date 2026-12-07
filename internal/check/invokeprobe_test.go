package check

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
	"github.com/agatan/kestrel/internal/resolve/calls"
)

// The invoke receiver tasks skipped as empty (Wave 2 W2c) are the ones that would find
// nothing: with calls.VerifyTowerFusion every skipped task is made and checked, on calls that
// do resolve through invoke (properties of function type, objects and companions with an
// invoke operator, extension function types, lowercase classes, synthetic Java properties),
// and the output is the same either way.
func TestInvokeProbeMatchesFullTowers(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	src := `package p
object handler { operator fun invoke(x: Int) = x }
class Box { companion object { operator fun invoke(s: String) = s.length } }
class lower(val v: Int)
val topFun: (Int) -> Int = { it + 1 }
val String.ext: (Int) -> Int get() = { it * length }
class Holder(val callback: () -> String, val withReceiver: String.() -> Int) {
    fun use(s: String): Int {
        val local: (Int) -> Int = { it }
        return local(1) + handler(2) + Box("x") + topFun(3) + s.ext(4) + callback().length + s.withReceiver() + lower(5).v
    }
}
fun javaSynthetic(t: Thread): Int = t.name.length + t.priority + plain(1)
fun plain(x: Int) = x
interface Inv { val foo: () -> Int }
interface Mark
open class Base { val bar: () -> Int = { 1 } }
class Sub : Base()
fun smartCasts(x: Inv, b: Base): Int = (if (x is Mark) x.foo() else 0) + (if (b is Sub) b.bar() else 0)
fun missing() = notThere(1) + Holder({ "" }, { 0 }).unknown(2)
`
	dir := t.TempDir()
	file := filepath.Join(dir, "src/p.kt")
	if err := os.MkdirAll(filepath.Dir(file), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(file, []byte(src), 0o644); err != nil {
		t.Fatal(err)
	}
	model := map[string]any{"rootDir": dir, "gradleVersion": "9", "detekt": []any{}, "compilations": []any{map[string]any{
		"project": ":m", "projectDir": dir, "task": "compileKotlin", "sources": []string{file}, "libraries": jars,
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
	run := func(verify bool) (int, string) {
		defer func(v bool) { calls.VerifyTowerFusion = v }(calls.VerifyTowerFusion)
		calls.VerifyTowerFusion = verify
		if err := os.RemoveAll(filepath.Join(dir, "build/kestrel/go-cache")); err != nil {
			t.Fatal(err)
		}
		var out, errOut bytes.Buffer
		code := Run(dir, Options{Format: FormatText, TypesOnly: true, Version: "test"}, &out, &errOut)
		if strings.Contains(errOut.String(), "panic") || strings.Contains(errOut.String(), "internal error") {
			t.Fatalf("verify %v: %s", verify, errOut.String())
		}
		return code, out.String()
	}
	code, plain := run(false)
	vcode, verified := run(true)
	if code != vcode || plain != verified {
		t.Fatalf("skipping (exit %d):\n%s\nverified (exit %d):\n%s", code, plain, vcode, verified)
	}
	if !strings.Contains(plain, "notThere") || !strings.Contains(plain, "unknown") {
		t.Errorf("the unresolved calls report nothing:\n%s", plain)
	}
	if strings.Count(plain, "\n") > 2 {
		t.Errorf("the invoke calls report errors:\n%s", plain)
	}
}
