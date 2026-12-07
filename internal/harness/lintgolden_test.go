package harness

// Golden tests of the lint rules on the Kotlin snippets of the former Rust rule tests
// (testdata/lint/snippets.txt: detekt's and ktlint's own spec cases, far beyond what the corpora
// exercise). The reports were compared with the Rust kestrel until the cutover (2026-12-02); since
// then the golden files are the reference. KESTREL_LINT_BLESS=1 rewrites them after a deliberate
// change, committed with the change.

import (
	"bytes"
	"cmp"
	"compress/gzip"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/cli"
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/lint"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	rsem "github.com/agatan/kestrel/internal/resolve/semantic"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

const snippetMarker = "==== kestrel-lint-snippet: "

// lintTestdataDir is the absolute path of testdata/lint, taken before a snippet test changes
// the working directory (go test starts in the package directory).
var lintTestdataDir, lintTestdataErr = filepath.Abs(filepath.Join("testdata", "lint"))

func lintTestdata(t *testing.T) string {
	t.Helper()
	if lintTestdataErr != nil {
		t.Fatal(lintTestdataErr)
	}
	return lintTestdataDir
}

// readSnippets reads a snippet pack of testdata/lint: name → content.
func readSnippets(t *testing.T, name string) (names []string, files map[string]string) {
	t.Helper()
	text := readText(t, filepath.Join(lintTestdata(t), name))
	files = map[string]string{}
	var cur string
	var b strings.Builder
	flush := func() {
		if cur != "" {
			files[cur] = strings.TrimSuffix(b.String(), "\n")
			names = append(names, cur)
		}
		b.Reset()
	}
	for _, l := range strings.SplitAfter(text, "\n") {
		if rest, ok := strings.CutPrefix(l, snippetMarker); ok {
			flush()
			cur = strings.TrimSuffix(rest, " ====\n")
			continue
		}
		if cur == "" {
			if l != "" && !strings.HasPrefix(l, "#") {
				t.Fatalf("%s: text before the first snippet: %q", name, l)
			}
			continue
		}
		b.WriteString(l)
	}
	flush()
	if len(names) == 0 {
		t.Fatalf("%s: no snippet", name)
	}
	return names, files
}

// writeSnippets writes the snippets as files of dir.
func writeSnippets(t *testing.T, dir string, names []string, files map[string]string) {
	t.Helper()
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, n := range names {
		if err := os.WriteFile(filepath.Join(dir, n), []byte(files[n]), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

// lintActivation is a detekt config turning off the rules without an implementation; allPorted
// also turns on every ported rule (detekt's inactive-by-default ones too). It lists the rules that
// need types only with typed (type resolution on), so that the typed tests also run the typed
// rules detekt leaves inactive by default (NamedArguments, ...).
func lintActivation(allPorted bool) string { return activation(allPorted, false) }

// typedLintActivation is lintActivation(true) including the rules that need types.
func typedLintActivation() string { return activation(true, true) }

func activation(allPorted, typed bool) string {
	type entry struct {
		id     string
		active bool
	}
	bySet := map[string][]entry{}
	var sets []string
	for _, p := range lint.Providers() {
		if (p.Meta.RequiresTypes && !typed) || (p.Create != nil && !allPorted) {
			continue
		}
		if _, ok := bySet[p.Meta.RuleSet]; !ok {
			sets = append(sets, p.Meta.RuleSet)
		}
		bySet[p.Meta.RuleSet] = append(bySet[p.Meta.RuleSet], entry{p.Meta.ID, p.Create != nil})
	}
	var b strings.Builder
	for _, s := range sets {
		b.WriteString(s + ":\n")
		for _, e := range bySet[s] {
			fmt.Fprintf(&b, "  %s:\n    active: %v\n", e.id, e.active)
		}
	}
	return b.String()
}

// checkGolden compares got with the gzipped testdata/lint/<name>.gz (KESTREL_LINT_BLESS=1
// rewrites it). The reports are large (tens of MB) and compress well.
func checkGolden(t *testing.T, name, got string) {
	t.Helper()
	path := filepath.Join(lintTestdata(t), name+".gz")
	if os.Getenv("KESTREL_LINT_BLESS") == "1" {
		var b bytes.Buffer
		w, err := gzip.NewWriterLevel(&b, gzip.BestCompression)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := w.Write([]byte(got)); err != nil {
			t.Fatal(err)
		}
		if err := w.Close(); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, b.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
		t.Logf("blessed %s (%d lines)", path, strings.Count(got, "\n"))
		return
	}
	f, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	r, err := gzip.NewReader(f)
	if err != nil {
		t.Fatalf("%s: %v", path, err)
	}
	raw, err := io.ReadAll(r)
	if err != nil {
		t.Fatalf("%s: %v", path, err)
	}
	want := string(raw)
	if want == got {
		t.Logf("%s: %d lines identical", name, strings.Count(got, "\n"))
		return
	}
	wl, gl := strings.Split(want, "\n"), strings.Split(got, "\n")
	ws, gs := map[string]bool{}, map[string]bool{}
	for _, l := range wl {
		ws[l] = true
	}
	for _, l := range gl {
		gs[l] = true
	}
	shown := 0
	for _, l := range wl {
		if !gs[l] && shown < 20 {
			t.Errorf("%s: missing: %s", name, l)
			shown++
		}
	}
	for _, l := range gl {
		if !ws[l] && shown < 40 {
			t.Errorf("%s: new:     %s", name, l)
			shown++
		}
	}
	if shown == 0 {
		t.Errorf("%s: same lines in a different order", name)
	}
	t.Log("KESTREL_LINT_BLESS=1 rewrites the golden file after a deliberate change")
}

// snippetProject writes the snippets to src/ of a new directory with all.yml (lintActivation)
// and makes it the working directory, so that the reports name the files src/<name>.
func snippetProject(t *testing.T, names []string, files map[string]string) string {
	t.Helper()
	dir := t.TempDir()
	writeSnippets(t, filepath.Join(dir, "src"), names, files)
	if err := os.WriteFile(filepath.Join(dir, "all.yml"), []byte(lintActivation(true)), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Chdir(dir)
	return dir
}

// runLint runs `kestrel lint` in-process.
func runLint(t *testing.T, args ...string) (int, string) {
	t.Helper()
	var out, errOut bytes.Buffer
	code := cli.Run(cli.Env{Args: append([]string{"lint", "--builtin-rules", "all"}, args...), Stdout: &out, Stderr: &errOut})
	if code == 2 {
		t.Fatalf("kestrel lint %q: exit 2\n%s", args, errOut.String())
	}
	return code, out.String()
}

// Every ported rule on the snippets: the text and checkstyle reports.
func TestLintSnippets(t *testing.T) {
	names, files := readSnippets(t, "snippets.txt")
	dir := snippetProject(t, names, files)
	for _, f := range []string{"text", "checkstyle"} {
		code, out := runLint(t, "--base", dir, "--config", "all.yml", "--format", f, "src")
		checkGolden(t, "snippets."+f, fmt.Sprintf("exit %d\n%s", code, out))
	}
}

// --auto-correct on the snippets: the report and the corrected files.
func TestLintSnippetsAutoCorrect(t *testing.T) {
	names, files := readSnippets(t, "snippets.txt")
	dir := snippetProject(t, names, files)
	src := filepath.Join(dir, "src")
	code, out := runLint(t, "--base", dir, "--config", "all.yml", "--auto-correct", "src")
	var b strings.Builder
	fmt.Fprintf(&b, "exit %d\n%s", code, out)
	changed := 0
	for _, n := range names {
		after := readText(t, filepath.Join(src, n))
		if after != files[n] {
			fmt.Fprintf(&b, "%s%s ====\n%s\n", snippetMarker, n, after)
			changed++
		}
	}
	t.Logf("%d of %d snippets corrected", changed, len(names))
	checkGolden(t, "snippets.autocorrect", b.String())
}

// typedClasspath is the classpath of the typed rule tests (detekt's KotlinEnvironmentContainer):
// kotlin-stdlib, kotlinx-coroutines core and test, the JDK image.
func typedClasspath(t *testing.T) []string {
	t.Helper()
	jars, jdk := KotlinLibraryJars(), jdkImage()
	if len(jars) == 0 || jdk == "" {
		if os.Getenv("KESTREL_REQUIRE_ENV") == "1" {
			t.Fatal("the typed lint snippets need kotlin-stdlib 2.4.21 in the Gradle cache and a JDK (JAVA_HOME)")
		}
		t.Skip("no kotlin-stdlib 2.4.21 in the Gradle cache or no JDK (JAVA_HOME)")
	}
	out := []string{jars[0]}
	for _, j := range jars {
		if strings.Contains(filepath.Base(j), "kotlinx-coroutines-core-jvm") {
			out = append(out, j)
		}
	}
	home, err := os.UserHomeDir()
	if err != nil {
		t.Fatal(err)
	}
	found, err := filepath.Glob(filepath.Join(home, ".gradle/caches/modules-2/files-2.1/org.jetbrains.kotlinx/kotlinx-coroutines-test-jvm/*/*/kotlinx-coroutines-test-jvm-*.jar"))
	if err != nil {
		t.Fatal(err)
	}
	if len(found) == 0 || len(out) < 2 {
		if os.Getenv("KESTREL_REQUIRE_ENV") == "1" {
			t.Fatal("the typed lint snippets need kotlinx-coroutines-core-jvm and -test-jvm in the Gradle cache (scripts/ci/fetch_test_jars.sh)")
		}
		t.Skip("no kotlinx-coroutines-core-jvm or -test-jvm in the Gradle cache")
	}
	return append(append(out, found[len(found)-1]), jdk)
}

// typedLintFile resolves one file as a module of its own and lints it with engine.
func typedLintFile(engine *lint.Engine, classpath []string, name, text string) (out string) {
	defer func() {
		if v := recover(); v != nil {
			out = fmt.Sprintf("panic: %v\n", v)
		}
	}()
	m := resolver.MemoryModule{Name: "m", Files: []resolver.MemoryFile{{Name: name, Text: text}}, Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.Kotlinc2421})
	if err != nil {
		return "error: " + err.Error() + "\n"
	}
	resolver.RunHeaderPhasesSequential(p.Resolver)
	phase := body.CreatePhase(p.Resolver)
	if r := body.Run(phase, false); len(r.Failures) > 0 {
		return fmt.Sprintf("panic: %v\n", r.Failures[0].Value)
	}
	file := p.Resolver.Sessions[0].Sources.Files[0].Id
	all := p.Resolver.Sink.TakeSorted()
	ids := make([]sema.FileId, len(p.Trees))
	for i := range ids {
		ids[i] = sema.FileIdOf(i)
	}
	all = append(all, body.CollectDiagnostics(phase, ids)...)
	var header []resolver.Diagnostic
	for _, d := range all {
		if d.File == file {
			header = append(header, d)
		}
	}
	tree := p.Trees[file.Idx()]
	s := rsem.New(phase, file, tree, header).WithSourceTrees(func(f sema.FileId) *syntax.Tree {
		if i := f.Idx(); i >= 0 && i < len(p.Trees) {
			return p.Trees[i]
		}
		return nil
	})
	issues, err := engine.LintWithSemantic(name, tree, s)
	if err != nil {
		return "error: " + err.Error() + "\n"
	}
	slices.SortStableFunc(issues, func(a, b lint.Issue) int {
		return cmp.Or(cmp.Compare(a.Start, b.Start), cmp.Compare(a.Rule, b.Rule), cmp.Compare(a.Message, b.Message))
	})
	return lint.Text(issues)
}

// Every rule, type resolution on, on the snippets of the typed rule tests, each resolved on its
// own against the typed test classpath.
func TestTypedLintSnippets(t *testing.T) {
	classpath := typedClasspath(t)
	_, plain := readSnippets(t, "snippets.txt")
	_, extra := readSnippets(t, "typed_extra.txt")
	var names []string
	for _, l := range strings.Split(readText(t, filepath.Join(lintTestdata(t), "typed.txt")), "\n") {
		if l != "" && !strings.HasPrefix(l, "#") {
			names = append(names, l)
		}
	}
	user, err := lint.ParseConfig(typedLintActivation())
	if err != nil {
		t.Fatal(err)
	}
	providers := lint.Providers()
	engine, err := lint.NewEngineWithTypes(providers, lint.EffectiveConfig(user, true, providers), "/")
	if err != nil {
		t.Fatal(err)
	}
	var b strings.Builder
	for _, n := range names {
		text, ok := plain[n]
		if !ok {
			if text, ok = extra[n]; !ok {
				t.Fatalf("typed.txt: unknown snippet %s", n)
			}
		}
		b.WriteString("== " + n + "\n")
		b.WriteString(typedLintFile(engine, classpath, "/src/"+n, text))
	}
	checkGolden(t, "typed.report", b.String())
}
