package check

import (
	"bytes"
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/agatan/kestrel/internal/lint"
	"github.com/agatan/kestrel/internal/project"
)

// The detekt version of a task (detekt-cli on its detekt classpath) picks the defaults:
// 2.0.0-alpha.7 disables ktlint NoUnusedImports and makes UnusedParameter a type-resolution
// rule, which the plain task (no classpath) skips; alpha.6 and models without a version keep the
// alpha.6 defaults.
func TestCheckLintDetektVersionDefaults(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "A.kt")
	if err := os.WriteFile(src, []byte("package a\n\nimport java.util.UUID\n\nfun f(unused: Int) = 1\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	rules := func(version *string) []string {
		t.Helper()
		task := project.DetektTask{Project: ":a", Task: "detekt", Sources: []string{src}}
		if version != nil {
			task.DetektVersion = &project.Resolved[string]{Value: *version}
		}
		var stderr bytes.Buffer
		plan, ok := prepareLint([]project.DetektTask{task}, nil, dir, lintOptions{builtin: lint.AllBuiltinRules, project: &lint.ProjectFile{}}, &stderr)
		groups := plan.groups
		if !ok || len(groups) != 1 {
			t.Fatalf("prepareLint: %v\n%s", ok, stderr.String())
		}
		issues, err := groups[0].engine.LintFiles([]lint.Source{{Path: src, Text: []byte(mustRead(t, src))}})
		if err != nil {
			t.Fatal(err)
		}
		var out []string
		for _, i := range issues {
			out = append(out, i.RuleSet+":"+i.Rule)
		}
		return out
	}
	alpha6, alpha7 := "2.0.0-alpha.6", "2.0.0-alpha.7"
	for _, v := range []*string{nil, &alpha6} {
		got := rules(v)
		if !slices.Contains(got, "ktlint:NoUnusedImports") || !slices.Contains(got, "style:UnusedParameter") {
			t.Errorf("%v: alpha.6 defaults expected: %v", v, got)
		}
	}
	got := rules(&alpha7)
	if slices.Contains(got, "ktlint:NoUnusedImports") || slices.Contains(got, "style:UnusedParameter") {
		t.Errorf("alpha.7 defaults expected: %v", got)
	}
}
