package check

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
)

// The .kestrel/ files of a project: rules.yml applies to every detekt task (also those whose
// config file is elsewhere) with its scripts resolved relative to .kestrel/, config.yml selects
// the built-in rules over kestrel.yml, and baseline.json is the baseline without --baseline.
func TestCheckReadsTheKestrelDirectory(t *testing.T) {
	dir := t.TempDir()
	users := filepath.Join(dir, "module-a/src/Users.kt")
	fake := filepath.Join(dir, "module-b/src/FakeUsers.kt")
	cfg := filepath.Join(dir, "config/detekt.yml")
	writeTree(t, dir, map[string]string{
		"module-a/src/Users.kt":       "package com.example.a\n\nobject Users : Table(\"users\")\n\nfun answer() = 42\n",
		"module-b/src/FakeUsers.kt":   "package com.example.b\n\nobject FakeUsers : Table(\"users\")\n",
		"config/detekt.yml":           "style:\n  FunctionOnlyReturningConstant:\n    active: true\n",
		".kestrel/rules.yml":          "ruleSet: project\nscripts: ['rules/*.js']\n",
		".kestrel/rules/duplicate.js": duplicateTableJS,
		"kestrel.yml":                 "builtinRules: maybe\n",
		".kestrel/config.yml":         "builtinRules: [style]\n",
	})
	task := func(project, src string) map[string]any {
		return map[string]any{"project": project, "task": "detekt", "sources": []string{src}, "config": []string{cfg},
			"buildUponDefaultConfig": true, "basePath": dir, "classpath": []string{}}
	}
	writeModel(t, dir, map[string]any{"rootDir": dir, "gradleVersion": "9", "compilations": []any{},
		"detekt": []any{task(":module-a", users), task(":module-b", fake)}})
	const finding, builtin = "users is already defined by Users in :module-a [project:DuplicateTableName]", "[style:FunctionOnlyReturningConstant]"
	code, stdout, stderr := checkIn(dir, Options{Format: FormatText})
	if code != 1 || !strings.Contains(stdout, finding) || !strings.Contains(stdout, builtin) {
		t.Fatalf(".kestrel/: exit %d\n%s\n%s", code, stdout, stderr)
	}
	baseline := filepath.Join(dir, ".kestrel/baseline.json")
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, WriteBaseline: baseline}); code != 0 || !strings.Contains(stderr, "wrote baseline "+baseline) {
		t.Fatalf("--write-baseline: exit %d\n%s", code, stderr)
	}
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText, FailOnStaleBaseline: true}); code != 0 || stdout != "" {
		t.Fatalf("default baseline: exit %d\n%s\n%s", code, stdout, stderr)
	}
	writeTree(t, dir, map[string]string{"module-b/src/FakeUsers.kt": "package com.example.b\n\nobject FakeUsers : Table(\"fake_users\")\n"})
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, FailOnStaleBaseline: true}); code != 1 || !strings.Contains(stderr, `stale baseline entry: "project:DuplicateTableName"`) {
		t.Fatalf("stale entry of the default baseline: exit %d\n%s", code, stderr)
	}
}

// A model exported without the detekt tasks (kestrelModel's default) lints the compilations with
// the built-in rules .kestrel/config.yml selects and configures, no detekt.yml involved; a detekt
// task selection cannot be served from it.
func TestCheckBuiltinRulesConfiguredInKestrelConfigWithoutDetektTasks(t *testing.T) {
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	dir := t.TempDir()
	src := filepath.Join(dir, "lib/src/Lib.kt")
	writeTree(t, dir, map[string]string{
		"lib/src/Lib.kt":      "package com.example\n\nfun greeting(): String = \"a rather long line\"\n",
		".kestrel/config.yml": "builtinRules: [style:MaxLineLength]\nstyle:\n  MaxLineLength:\n    maxLineLength: 30\n",
	})
	out := filepath.Join(dir, "lib/build/classes/kotlin/main")
	writeModel(t, dir, map[string]any{"rootDir": dir, "gradleVersion": "9", "detektOmitted": true,
		"compilations": []any{map[string]any{"project": ":lib", "projectDir": filepath.Join(dir, "lib"), "task": "compileKotlin",
			"sources": []string{src}, "libraries": jars, "friendPaths": []string{}, "destination": out, "outputs": []string{out}}},
	})
	code, stdout, stderr := checkIn(dir, Options{Format: FormatText})
	if code != 1 || !strings.Contains(stdout, "Lib.kt:3:1:") || !strings.Contains(stdout, "[style:MaxLineLength]") || strings.Count(stdout, "\n") != 1 {
		t.Fatalf("built-in rule configured in .kestrel/config.yml: exit %d\n%s\n%s", code, stdout, stderr)
	}
	writeTree(t, dir, map[string]string{".kestrel/config.yml": "builtinRules: [style:MaxLineLength]\nstyle:\n  MaxLineLength:\n    maxLineLength: 120\n"})
	if code, stdout, stderr := checkIn(dir, Options{Format: FormatText}); code != 0 || stdout != "" {
		t.Fatalf("raised maxLineLength: exit %d\n%s\n%s", code, stdout, stderr)
	}
	if code, _, stderr := checkIn(dir, Options{Format: FormatText, DetektTasks: []string{"detektMain"}}); code != 2 || !strings.Contains(stderr, "exported without them") {
		t.Fatalf("--detekt-task on a model without detekt tasks: exit %d\n%s", code, stderr)
	}
}
