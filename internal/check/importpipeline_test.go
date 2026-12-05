package check

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/ktrs/internal/harness"
)

// The import checks of the analyzed files run in the body pipeline (Wave 2 W5a), each file's
// diagnostics merged into its header-phase diagnostics: the report (type check and lint, cold
// and cached) is the one of the import check barrier.
func TestPipelinedImportChecksMatchBarrier(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	dir := t.TempDir()
	sources := map[string]string{
		"src/a.kt": `package p
import q.Missing
import kotlin.collections.nothere.X
import kotlin.collections.List
import p.B.Companion.make
fun a(x: List<Int>): Int = x.size + make()
`,
		"src/b.kt": `package p
import kotlin.io.println
import r.s.Gone
class B { companion object { fun make() = 1 } }
private class Hidden
fun b() = println(B.make())
`,
		"src/c.kt": `package o
import p.Hidden
import p.a
fun c() = a(listOf(1))
`,
	}
	var files []string
	for rel, src := range sources {
		file := filepath.Join(dir, rel)
		if err := os.MkdirAll(filepath.Dir(file), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(file, []byte(src), 0o644); err != nil {
			t.Fatal(err)
		}
		files = append(files, file)
	}
	model := map[string]any{"rootDir": dir, "gradleVersion": "9", "detekt": []any{}, "compilations": []any{map[string]any{
		"project": ":m", "projectDir": dir, "task": "compileKotlin", "sources": files, "libraries": jars,
		"friendPaths": []string{}, "destination": filepath.Join(dir, "out"), "outputs": []string{filepath.Join(dir, "out")},
	}}}
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(dir, "build/ktrs"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "build/ktrs/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	run := func(pipelined, cold bool, typesOnly bool) (int, string) {
		defer func(v bool) { pipelinedImportChecks = v }(pipelinedImportChecks)
		pipelinedImportChecks = pipelined
		if cold {
			if err := os.RemoveAll(filepath.Join(dir, "build/ktrs/go-cache")); err != nil {
				t.Fatal(err)
			}
		}
		var out, errOut bytes.Buffer
		code := Run(dir, Options{Format: FormatText, TypesOnly: typesOnly, Version: "test"}, &out, &errOut)
		if strings.Contains(errOut.String(), "panic") || strings.Contains(errOut.String(), "internal error") {
			t.Fatalf("pipelined %v: %s", pipelined, errOut.String())
		}
		return code, out.String()
	}
	for _, typesOnly := range []bool{true, false} {
		code, barrier := run(false, true, typesOnly)
		pcode, pipelined := run(true, true, typesOnly)
		wcode, warm := run(true, false, typesOnly)
		if code != pcode || barrier != pipelined || code != wcode || barrier != warm {
			t.Fatalf("types only %v: barrier (exit %d):\n%s\npipelined (exit %d):\n%s\ncached (exit %d):\n%s", typesOnly, code, barrier, pcode, pipelined, wcode, warm)
		}
		for _, want := range []string{"a.kt:2:8 Unresolved reference 'q'", "a.kt:3:27 Unresolved reference 'nothere'", "b.kt:3:8 Unresolved reference 'r'", "c.kt:2:10 Cannot access"} {
			if !strings.Contains(barrier, want) {
				t.Errorf("types only %v: no import diagnostic on %s:\n%s", typesOnly, want, barrier)
			}
		}
	}
}
