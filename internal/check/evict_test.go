package check

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
)

// The reads of another file's declarations after that file is done see what they saw before
// its bodies were released: a const val initializer (constant evaluation and annotation
// arguments), a non-const initializer's kind, a parameter default, a legacy contract, a
// property's accessors (backing field), implicit types in a cycle across files. With one
// worker the smallest file (defs.kt) is resolved last and its checkers run first, so its
// bodies are released before the other files' checkers read them.
func TestReleasedBodiesAreNotReadAfterTheirFile(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	defs := `package p
import kotlin.contracts.*
const val NAME = "a" + "b"
val plain = listOf(1)
val plainStr = "x"
annotation class Tag(val v: String)
fun withDefault(x: Int = 1 + 2) = x
@OptIn(ExperimentalContracts::class)
fun isText(v: Any?): Boolean { contract { returns(true) implies (v is String) }; return v is String }
class Holder { var count: Int = 0
    get() = field
    set(v) { field = v } }
fun loopA() = loopB()
fun bodyOfA(): Int { val x = NAME.length; return x }
`
	reader := `package p
@Tag(NAME) fun usesConst%[1]d() = withDefault()
@Tag(plainStr) fun notConst%[1]d() = 0
const val OTHER%[1]d = NAME + "c"
val copied%[1]d = plain
fun smart%[1]d(v: Any?): Int { if (isText(v)) return v.length; return 0 }
fun usesHolder%[1]d(h: Holder) { h.count = %[1]d }
fun padding%[1]d(): Int { val a = 1; val b = 2; val c = a + b; return c * bodyOfA() }
`
	dir := t.TempDir()
	sources := []string{filepath.Join(dir, "src/defs.kt")}
	files := map[string]string{sources[0]: defs}
	for i := 0; i < 4; i++ {
		p := filepath.Join(dir, "src", "reader"+string(rune('0'+i))+".kt")
		var filler strings.Builder
		for j := 0; j < 30; j++ {
			fmt.Fprintf(&filler, "fun filler%d_%d(): Int { val a = 1 + 2 * 3; val b = listOf(a, a, a).sum(); return a + b }\n", i, j)
		}
		files[p] = fmt.Sprintf(reader, i) + filler.String()
		sources = append(sources, p)
	}
	files[filepath.Join(dir, "src/loop.kt")] = "package p\nfun loopB() = loopA()\n"
	sources = append(sources, filepath.Join(dir, "src/loop.kt"))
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
	defer runtime.GOMAXPROCS(runtime.GOMAXPROCS(1))
	run := func(keep bool) (int, string) {
		if err := os.RemoveAll(filepath.Join(dir, "build/kestrel/go-cache")); err != nil {
			t.Fatal(err)
		}
		var out, errOut bytes.Buffer
		code := Run(dir, Options{Format: FormatText, TypesOnly: true, Version: "test", keepBodies: keep}, &out, &errOut)
		if strings.Contains(errOut.String(), "panic") || strings.Contains(errOut.String(), "was released") {
			t.Fatalf("a released body was read:\n%s", errOut.String())
		}
		return code, out.String()
	}
	before := evictedFiles.Load()
	code, released := run(false)
	if evictedFiles.Load()-before != int64(len(sources)) {
		t.Fatalf("released %d of %d files", evictedFiles.Load()-before, len(sources))
	}
	keptCode, kept := run(true)
	if code != keptCode || released != kept {
		t.Fatalf("with released bodies (exit %d):\n%s\nkept (exit %d):\n%s", code, released, keptCode, kept)
	}
	if !strings.Contains(released, "loop") {
		t.Errorf("the implicit-type cycle reports nothing:\n%s", released)
	}
}
