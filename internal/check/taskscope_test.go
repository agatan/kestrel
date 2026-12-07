package check

import (
	"bytes"
	"github.com/agatan/kestrel/internal/lint"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/project"
)

func scopeTasks() []project.DetektTask {
	cp := project.Resolved[[]string]{Value: []string{"/lib/kotlin-stdlib.jar"}}
	return []project.DetektTask{
		{Project: ":", Task: "detekt", Sources: []string{"/r/A.kt"}},
		{Project: ":app", Task: "detekt", Sources: []string{"/app/B.kt"}},
		{Project: ":app", Task: "detektMain", Sources: []string{"/app/B.kt"}, Classpath: cp},
		{Project: ":app", Task: "detektTest", Sources: []string{"/app/BTest.kt"}, Classpath: cp},
		{Project: ":app", Task: "detektTestFixtures", Sources: []string{"/app/Fx.kt"}, Classpath: cp},
	}
}

func taskPaths(ts []*project.DetektTask) []string {
	var out []string
	for _, t := range ts {
		out = append(out, strings.TrimRight(t.Project, ":")+":"+t.Task)
	}
	return out
}

func TestLintTasksSelection(t *testing.T) {
	tasks := scopeTasks()
	for _, c := range []struct {
		selection []string
		want      []string
	}{
		// Default: every task with a classpath.
		{nil, []string{":app:detektMain", ":app:detektTest", ":app:detektTestFixtures"}},
		// By name: the plain tasks of every project (CI running `./gradlew detekt`).
		{[]string{"detekt"}, []string{":detekt", ":app:detekt"}},
		{[]string{"detektMain", "detektTest"}, []string{":app:detektMain", ":app:detektTest"}},
		// By path.
		{[]string{":app:detektMain"}, []string{":app:detektMain"}},
		{[]string{":detekt"}, []string{":detekt"}},
	} {
		got, err := lintTasks(tasks, c.selection)
		if err != nil {
			t.Fatalf("%v: %v", c.selection, err)
		}
		if paths := taskPaths(got); !slices.Equal(paths, c.want) {
			t.Errorf("%v: %v, want %v", c.selection, paths, c.want)
		}
	}
	if _, err := lintTasks(tasks, []string{"detektMain", "detektIntegrationTest"}); err == nil || !strings.Contains(err.Error(), "detektIntegrationTest") {
		t.Errorf("an unknown task is not an error: %v", err)
	}
}

func TestDetektTaskSelectionFromKestrelYml(t *testing.T) {
	dir := t.TempDir()
	if got, err := detektTaskSelection(dir, nil); err != nil || got != nil {
		t.Errorf("no kestrel.yml: %v %v", got, err)
	}
	if err := os.WriteFile(filepath.Join(dir, "kestrel.yml"), []byte("detektTasks: ['detekt', ':app:detektMain']\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if got, err := detektTaskSelection(dir, nil); err != nil || !slices.Equal(got, []string{"detekt", ":app:detektMain"}) {
		t.Errorf("kestrel.yml: %v %v", got, err)
	}
	// The command line wins.
	if got, err := detektTaskSelection(dir, []string{"detektTest"}); err != nil || !slices.Equal(got, []string{"detektTest"}) {
		t.Errorf("command line: %v %v", got, err)
	}
}

// Selecting the plain task lints its files without type resolution, and only those; selecting
// a task the model does not have fails the lint.
func TestPrepareLintWithSelection(t *testing.T) {
	dir := t.TempDir()
	tasks := scopeTasks()
	var stderr bytes.Buffer
	plan, ok := prepareLint(tasks, []string{"detekt"}, dir, lintOptions{builtin: lint.AllBuiltinRules, project: &lint.ProjectFile{}}, &stderr)
	groups, n := plan.groups, plan.nTasks
	if !ok || n != 2 || len(groups) != 1 {
		t.Fatalf("ok %v, %d tasks, %d groups\n%s", ok, n, len(groups), stderr.String())
	}
	if g := groups[0]; g.full || g.engine.TypeResolution() || !slices.Equal(g.files, []string{"/app/B.kt", "/r/A.kt"}) {
		t.Errorf("full %v, files %v", g.full, g.files)
	}
	if strings.Contains(stderr.String(), "no detekt task with a classpath") || !strings.Contains(stderr.String(), "linting the selected detekt tasks: :detekt, :app:detekt") {
		t.Errorf("stderr:\n%s", stderr.String())
	}
	stderr.Reset()
	if _, ok := prepareLint(tasks, []string{"detektNope"}, dir, lintOptions{project: &lint.ProjectFile{}}, &stderr); ok || !strings.Contains(stderr.String(), "detektNope") {
		t.Errorf("unknown task: ok %v\n%s", ok, stderr.String())
	}
	stderr.Reset()
	if _, ok := prepareLint(nil, []string{"detekt"}, dir, lintOptions{project: &lint.ProjectFile{}}, &stderr); ok {
		t.Errorf("selection without detekt tasks passed\n%s", stderr.String())
	}
}

func TestDetektTaskSelectorsAreValidated(t *testing.T) {
	got, err := ParseDetektTaskSelectors("detekt,:app:detektMain,:detekt")
	if err != nil || !slices.Equal(got, []string{"detekt", ":app:detektMain", ":detekt"}) {
		t.Errorf("%v %v", got, err)
	}
	for _, bad := range []string{"", "a,,b", " ", "detekt,", ",detekt", "detekt main", " detekt", "app:detekt", ":app:", "::detekt", ":"} {
		if got, err := ParseDetektTaskSelectors(bad); err == nil {
			t.Errorf("%q accepted: %q", bad, got)
		}
	}
	dir := t.TempDir()
	for _, c := range []struct {
		yml  string
		want []string
	}{
		{"detektTasks: ['detekt', ':app:detektMain']\n", []string{"detekt", ":app:detektMain"}},
		{"detektTasks: 'detekt,detektMain'\n", []string{"detekt", "detektMain"}},
		{"detektTasks: []\n", nil},
		{"detektTasks: ['detekt', '']\n", nil},
		{"detektTasks: ['  ']\n", nil},
		{"detektTasks: [1]\n", nil},
		{"detektTasks: 'a,,b'\n", nil},
		{"detektTasks: {a: b}\n", nil},
	} {
		if err := os.WriteFile(filepath.Join(dir, "kestrel.yml"), []byte(c.yml), 0o644); err != nil {
			t.Fatal(err)
		}
		got, err := detektTaskSelection(dir, nil)
		if c.want == nil {
			if err == nil || !strings.Contains(err.Error(), "detektTasks") {
				t.Errorf("%q: %v %v", c.yml, got, err)
			}
		} else if err != nil || !slices.Equal(got, c.want) {
			t.Errorf("%q: %v %v", c.yml, got, err)
		}
	}
}

// A null detektTasks is unset, as null settings are everywhere in the detekt configuration.
func TestDetektTasksNullIsUnset(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "kestrel.yml"), []byte("detektTasks:\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if got, err := detektTaskSelection(dir, nil); err != nil || got != nil {
		t.Errorf("%v %v", got, err)
	}
}
