package check

import (
	"bytes"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
	"github.com/agatan/kestrel/internal/lint"
)

// javacClasses compiles Java sources into a fresh class directory (skips without javac).
func javacClasses(t *testing.T, files map[string]string) string {
	t.Helper()
	var bin string
	for _, c := range []string{filepath.Join(os.Getenv("JAVA_HOME"), "bin/javac"), "/opt/homebrew/opt/openjdk@21/bin/javac"} {
		if exec.Command(c, "-version").Run() == nil {
			bin = c
			break
		}
	}
	if bin == "" {
		skipEnv(t, "no working javac")
	}
	dir := t.TempDir()
	out := filepath.Join(dir, "out")
	args := []string{"-d", out}
	for name, text := range files {
		p := filepath.Join(dir, "src", name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
		args = append(args, p)
	}
	if b, err := exec.Command(bin, args...).CombinedOutput(); err != nil {
		t.Fatalf("javac: %v\n%s", err, b)
	}
	return out
}

// importPipelineProject writes two modules (:lib, :app on it) whose imports reach every kind of
// target: source declarations of another file with an inferred return type, private and
// protected (inherited by an override in an object), library classes and callables, missing
// packages and classes. A detekt task lints them with a typed rule and an autocorrected one.
func importPipelineProject(t *testing.T, dir string, jars []string) (appFile string) {
	abs := func(name string) string { return filepath.Join(dir, name) }
	files := map[string]string{
		"lib/src/a.kt": `package p
import q.Missing
import kotlin.collections.nothere.X
import kotlin.collections.List
import p.B.Companion.make
import p.hidden
import p.O.f
import lib.Ext.f
fun a(x: List<Int>): Int = x.size + make();
`,
		"lib/src/b.kt": `package p
import kotlin.io.println
import r.s.Gone
import java.util.concurrent.ConcurrentHashMap
import java.util.Locale.ROOT
class B { companion object { fun make() = 1 } }
private class Hidden
private fun hidden() = listOf(ConcurrentHashMap<String, Int>())
open class Base { protected open fun f() = 1 }
object O : Base() { override fun f() = 2 }
open class JBase : Base() { override fun f() = 3 }
fun b() = println(B.make())
fun three(x: Int, y: Int, z: Int) = x + y + z
fun callsThree() = three(1, 2, 3)
`,
		"app/src/c.kt": `package o
import p.Hidden
import p.hidden
import p.a
import p.O.f
import lib.Ext.f
import lib.Ext.Companion
import java.util.Locale.ROOT
import kotlin.text.Regex
fun c() = a(listOf(1))
`,
		"config/detekt.yml": "complexity:\n  NamedArguments:\n    active: true\n    allowedArguments: 1\nktlint:\n  active: true\n  NoSemicolons:\n    active: true\n    autoCorrect: true\n",
	}
	for rel, src := range files {
		if err := os.MkdirAll(filepath.Dir(abs(rel)), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(abs(rel), []byte(src), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	libOut := abs("lib/build/classes/kotlin/main")
	compilation := func(name string, sources, libraries []string, out string) map[string]any {
		return map[string]any{"project": ":" + name, "projectDir": abs(name), "task": "compileKotlin", "sources": sources,
			"libraries": libraries, "friendPaths": []string{}, "destination": out, "outputs": []string{out}}
	}
	// A jar class extending a class the project's sources declare (lib.Ext : p.JBase): compiled
	// against a stub of p.JBase, which the analysis resolves to the source class, whose f
	// inherits protected from Base after STATUS. Its member imports stay in the header phases
	// (TestLibraryMemberImportFixed checks the classification).
	javaLib := javacClasses(t, map[string]string{
		"p/JBase.java": "package p; public class JBase { public int f() { return 0; } }",
		"lib/Ext.java": "package lib; public class Ext extends p.JBase { public static int g() { return 1; } }",
	})
	if err := os.RemoveAll(filepath.Join(javaLib, "p")); err != nil {
		t.Fatal(err)
	}
	jars = append([]string{javaLib}, jars...)
	libSources := []string{abs("lib/src/a.kt"), abs("lib/src/b.kt")}
	appSources := []string{abs("app/src/c.kt")}
	detekt := func(name string, sources []string) map[string]any {
		return map[string]any{"project": ":" + name, "task": "detektMain", "sources": sources, "config": []string{abs("config/detekt.yml")},
			"buildUponDefaultConfig": false, "classpath": jars}
	}
	model := map[string]any{"rootDir": dir, "gradleVersion": "9",
		"compilations": []any{
			compilation("lib", libSources, jars, libOut),
			compilation("app", appSources, append([]string{libOut}, jars...), abs("app/build/classes/kotlin/main")),
		},
		"detekt": []any{detekt("lib", libSources), detekt("app", appSources)},
	}
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(abs("build/kestrel"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(abs("build/kestrel/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	return abs("app/src/c.kt")
}

// The import checks that read only fixed state run in the body pipeline (Wave 2 W5a), the
// ones that read source declarations in the header phases: the report is the import check
// barrier's in every mode (type check only, typed lint, --fix, cached, partly cached, any
// GOMAXPROCS), including the renderings of source declarations with inferred types and
// visibilities STATUS changes.
func TestPipelinedImportChecksMatchBarrier(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	type result struct {
		code     int
		out      string
		appFixed string
	}
	// scenario runs the modes in order on a fresh project, with or without the pipeline.
	scenario := func(pipelined bool, procs int) []result {
		defer func(v bool) { pipelinedImportChecks = v }(pipelinedImportChecks)
		pipelinedImportChecks = pipelined
		defer runtime.GOMAXPROCS(runtime.GOMAXPROCS(procs))
		dir := t.TempDir()
		app := importPipelineProject(t, dir, jars)
		run := func(o Options) result {
			var out, errOut bytes.Buffer
			o.Format, o.Version = FormatText, "test"
			if !o.TypesOnly {
				o.BuiltinRules = &lint.AllBuiltinRules
			}
			code := Run(dir, o, &out, &errOut)
			if code == 2 || strings.Contains(errOut.String(), "panic") || strings.Contains(errOut.String(), "internal error") {
				t.Fatalf("pipelined %v (exit %d): %s", pipelined, code, errOut.String())
			}
			fixed, err := os.ReadFile(app)
			if err != nil {
				t.Fatal(err)
			}
			return result{code, strings.ReplaceAll(out.String(), dir, "<dir>"), string(fixed)}
		}
		var rs []result
		rs = append(rs, run(Options{TypesOnly: true})) // cold
		rs = append(rs, run(Options{TypesOnly: true})) // cached
		rs = append(rs, run(Options{}))                // typed lint (the type check cached)
		// Partly cached: :app changes, :lib is reused.
		if err := os.WriteFile(app, []byte(strings.Replace(mustRead(t, app), "fun c() = a(listOf(1))", "fun c() = a(listOf(1, 2));", 1)), 0o644); err != nil {
			t.Fatal(err)
		}
		rs = append(rs, run(Options{}))
		rs = append(rs, run(Options{Fix: true}))
		rs = append(rs, run(Options{TypesOnly: true}))
		return rs
	}
	barrier := scenario(false, runtime.GOMAXPROCS(0))
	for _, want := range []string{"a.kt:2:8 Unresolved reference 'q'", "a.kt:3:27 Unresolved reference 'nothere'",
		"b.kt:3:8 Unresolved reference 'r'", "c.kt:2:10 Cannot access", "c.kt:3:10 Cannot access 'fun hidden()"} {
		if !strings.Contains(barrier[0].out, want) {
			t.Errorf("no import diagnostic %q:\n%s", want, barrier[0].out)
		}
	}
	if !strings.Contains(barrier[2].out, "NamedArguments") || !strings.Contains(barrier[2].out, "NoSemicolons") {
		t.Errorf("the lint reports no typed or autocorrectable finding:\n%s", barrier[2].out)
	}
	if barrier[4].appFixed == barrier[3].appFixed {
		t.Errorf("--fix changed nothing:\n%s", barrier[4].appFixed)
	}
	for _, procs := range []int{1, 2, 4, runtime.GOMAXPROCS(0)} {
		got := scenario(true, procs)
		for i := range barrier {
			if got[i] != barrier[i] {
				t.Fatalf("GOMAXPROCS %d, step %d: barrier (exit %d):\n%s\n%s\npipelined (exit %d):\n%s\n%s", procs, i,
					barrier[i].code, barrier[i].out, barrier[i].appFixed, got[i].code, got[i].out, got[i].appFixed)
			}
		}
	}
}

func mustRead(t *testing.T, path string) string {
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}
