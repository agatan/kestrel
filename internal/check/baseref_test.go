package check

import (
	"bytes"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func gitIn(t *testing.T, dir string, args ...string) {
	t.Helper()
	cmd := exec.Command("git", append([]string{"-C", dir}, args...)...)
	cmd.Env = append(os.Environ(), "GIT_CONFIG_GLOBAL=/dev/null", "GIT_CONFIG_NOSYSTEM=1",
		"GIT_AUTHOR_NAME=t", "GIT_AUTHOR_EMAIL=t@example.com", "GIT_COMMITTER_NAME=t", "GIT_COMMITTER_EMAIL=t@example.com")
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("git %v: %v\n%s", args, err, out)
	}
}

// kestrel check --base-ref: custom rules see the base revision; the commit is part of the cached
// lint results' keys (a moved base or no base never reuses a result of another).
func TestCheckBaseRef(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "lib/src/com/example/api/Api.kt")
	write := func(p, text string) {
		t.Helper()
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	cfg := filepath.Join(dir, "config/detekt.yml")
	write(cfg, "style:\n  active: false\n")
	write(filepath.Join(dir, "config/kestrel-rules.yml"), `rules:
  - id: NewApiNullDefaults
    message: "new API: parameter defaults must be null"
    match:
      kind: VALUE_PARAMETER
      new: true
      regex: '='
      not:
        regex: '=\s*null$'
`)
	write(src, "package com.example.api\n\nclass Api {\n    fun listFoos(page: Int = 1): Int = page\n}\n")
	model := map[string]any{"rootDir": dir, "gradleVersion": "9", "compilations": []any{},
		"detekt": []any{map[string]any{"project": ":lib", "task": "detekt", "sources": []string{src}, "config": []string{cfg}, "buildUponDefaultConfig": true}}}
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	write(filepath.Join(dir, "build/kestrel/model.json"), string(b))
	write(filepath.Join(dir, ".gitignore"), "build/\n")
	gitIn(t, dir, "init", "-q", "-b", "main")
	gitIn(t, dir, "add", "-A")
	gitIn(t, dir, "commit", "-q", "-m", "base")
	write(src, "package com.example.api\n\nclass Api {\n    fun listFoos(page: Int = 1): Int = page\n\n    fun listBars(page: Int = 1): Int = page\n}\n")
	run := func(baseRef string) (int, string) {
		t.Helper()
		var out, errOut bytes.Buffer
		code := Run(dir, Options{Format: FormatText, BaseRef: baseRef, Version: "test"}, &out, &errOut)
		if code == 2 {
			t.Fatalf("exit 2\n%s", errOut.String())
		}
		return code, out.String()
	}
	finding := "Api.kt:6:18: new API: parameter defaults must be null [custom:NewApiNullDefaults]"
	if code, out := run("HEAD"); code != 1 || !strings.Contains(out, finding) {
		t.Fatalf("--base-ref HEAD: exit %d, report %q", code, out)
	}
	// Without a base the rule matches nothing (and the cached result of the run above is not
	// used).
	if code, out := run(""); code != 0 || strings.Contains(out, "NewApiNullDefaults") {
		t.Errorf("no --base-ref: exit %d, report %q", code, out)
	}
	// The base moves to a commit with listBars: the API is no longer new.
	gitIn(t, dir, "commit", "-q", "-am", "add listBars")
	if code, out := run("HEAD"); code != 0 || strings.Contains(out, "NewApiNullDefaults") {
		t.Errorf("--base-ref HEAD after the commit: exit %d, report %q", code, out)
	}
	if code, out := run("HEAD~1"); code != 1 || !strings.Contains(out, finding) {
		t.Errorf("--base-ref HEAD~1: exit %d, report %q", code, out)
	}
	var out, errOut bytes.Buffer
	if code := Run(dir, Options{Format: FormatText, BaseRef: "no-such-branch", Version: "test"}, &out, &errOut); code != 2 || !strings.Contains(errOut.String(), "not a commit") {
		t.Errorf("invalid ref: exit %d, stderr %s", code, errOut.String())
	}
}

// A source directory that is a symbolic link: retargeting it keeps the file's path and contents
// but changes the base file it is compared with, so the cached result of the other target is
// not reused.
func TestCheckBaseRefFollowsARetargetedSourceLink(t *testing.T) {
	dir := t.TempDir()
	const v1 = "package com.example.api\n\nclass Api {\n    fun listFoos(page: Int = 1): Int = page\n}\n"
	const v2 = "package com.example.api\n\nclass Api {\n    fun listFoos(page: Int = 1): Int = page\n\n    fun listBars(page: Int = 1): Int = page\n}\n"
	cfg := filepath.Join(dir, "config/detekt.yml")
	src := filepath.Join(dir, "src/Api.kt")
	writeTree(t, dir, map[string]string{
		"config/detekt.yml": "style:\n  active: false\n",
		"config/kestrel-rules.yml": `rules:
  - id: NewApiNullDefaults
    message: "new API: parameter defaults must be null"
    match:
      kind: VALUE_PARAMETER
      new: true
      regex: '='
      not:
        regex: '=\s*null$'
`,
		"a/Api.kt":   v1,
		"b/Api.kt":   v2,
		".gitignore": "build/\nsrc\n",
	})
	writeModel(t, dir, map[string]any{"rootDir": dir, "gradleVersion": "9", "compilations": []any{},
		"detekt": []any{map[string]any{"project": ":lib", "task": "detekt", "sources": []string{src}, "config": []string{cfg}, "buildUponDefaultConfig": true}}})
	gitIn(t, dir, "init", "-q", "-b", "main")
	gitIn(t, dir, "add", "-A")
	gitIn(t, dir, "commit", "-q", "-m", "base")
	writeTree(t, dir, map[string]string{"a/Api.kt": v2})
	link := func(target string) {
		t.Helper()
		if err := os.Remove(filepath.Join(dir, "src")); err != nil && !os.IsNotExist(err) {
			t.Fatal(err)
		}
		if err := os.Symlink(target, filepath.Join(dir, "src")); err != nil {
			t.Fatal(err)
		}
	}
	run := func() (int, string) {
		t.Helper()
		var out, errOut bytes.Buffer
		code := Run(dir, Options{Format: FormatText, BaseRef: "HEAD", Version: "test"}, &out, &errOut)
		if code == 2 {
			t.Fatalf("exit 2\n%s", errOut.String())
		}
		return code, out.String()
	}
	link("a")
	if code, out := run(); code != 1 || !strings.Contains(out, "NewApiNullDefaults") {
		t.Fatalf("src -> a (base without listBars): exit %d, report %q", code, out)
	}
	link("b")
	if code, out := run(); code != 0 || strings.Contains(out, "NewApiNullDefaults") {
		t.Fatalf("src -> b (base with listBars): exit %d, report %q", code, out)
	}
}
