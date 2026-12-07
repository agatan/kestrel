package cli

import (
	"bytes"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// writeFiles writes files (relative paths) under dir.
func writeFiles(t *testing.T, dir string, files map[string]string) {
	t.Helper()
	for p, text := range files {
		full := filepath.Join(dir, p)
		if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(full, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

// gitCommitAll commits the whole tree of dir (a new repository on the first call).
func gitCommitAll(t *testing.T, dir string) {
	t.Helper()
	for _, args := range [][]string{{"init", "-q", "-b", "main"}, {"add", "-A"}, {"commit", "-q", "-m", "base"}} {
		if args[0] == "init" && isDir(filepath.Join(dir, ".git")) {
			continue
		}
		cmd := exec.Command("git", append([]string{"-C", dir}, args...)...)
		cmd.Env = append(os.Environ(), "GIT_CONFIG_GLOBAL=/dev/null", "GIT_CONFIG_NOSYSTEM=1",
			"GIT_AUTHOR_NAME=t", "GIT_AUTHOR_EMAIL=t@example.com", "GIT_COMMITTER_NAME=t", "GIT_COMMITTER_EMAIL=t@example.com")
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("git %v: %v\n%s", args, err, out)
		}
	}
}

func isDir(p string) bool {
	info, err := os.Stat(p)
	return err == nil && info.IsDir()
}

const baseRefRules = `
scripts: [removedDefault.js]
rules:
  - id: NewApiNullDefaults
    message: "new API: parameter defaults must be null"
    match:
      kind: VALUE_PARAMETER
      new: true
      regex: '='
      not:
        regex: '=\s*null$'
`

const baseRefScript = `
export default {
  id: "RemovedParameterDefault",
  visit: {
    VALUE_PARAMETER(node, ctx) {
      const before = ctx.base?.find(node);
      if (before && hasDefault(before) && !hasDefault(node)) {
        ctx.report(node, "default removed from '" + node.name + "'");
      }
    },
  },
};
const hasDefault = (p) => p.children.some((c) => c.kind === "EQ");
`

// The WS-7 scenarios end to end: a git repository, its HEAD as the base, edits in the working
// tree, kestrel lint --base-ref (next to the project directory flag --base, which keeps its
// meaning).
func TestLintBaseRef(t *testing.T) {
	dir := t.TempDir()
	const api = "src/com/example/api/"
	writeFiles(t, dir, map[string]string{
		"kestrel-rules.yml":  baseRefRules,
		"removedDefault.js":  baseRefScript,
		api + "FooQuery.kt":  "package com.example.api\n\nclass FooQuery {\n    fun search(q: String, limit: Int? = null): List<String> = listOf(q, limit.toString())\n}\n",
		api + "Api.kt":       "package com.example.api\n\nclass Api {\n    fun listFoos(page: Int = 1): Int = page\n}\n",
		api + "Untouched.kt": "package com.example.api\n\nfun untouched(page: Int = 1): Int = page\n",
	})
	gitCommitAll(t, dir)
	writeFiles(t, dir, map[string]string{
		// Scenario 1: the default of `limit` is removed.
		api + "FooQuery.kt": "package com.example.api\n\nclass FooQuery {\n    fun search(q: String, limit: Int?): List<String> = listOf(q, limit.toString())\n}\n",
		// Scenario 2: listBars is new, listFoos exists in the base.
		api + "Api.kt": "package com.example.api\n\nclass Api {\n    fun listFoos(page: Int = 1): Int = page\n\n    fun listBars(page: Int = 1): Int = page\n\n    fun listBazs(page: Int? = null): Int? = page\n}\n",
		// A file the base does not have: all of it is new.
		api + "Fresh.kt": "package com.example.api\n\nfun fresh(size: Int = 10): Int = size\n",
	})
	run := func(args ...string) (int, string, string) {
		t.Helper()
		var out, errOut bytes.Buffer
		code := Run(Env{Args: append(append([]string{"lint", "--base", dir}, args...), filepath.Join(dir, "src")), Stdout: &out, Stderr: &errOut})
		return code, out.String(), errOut.String()
	}
	code, out, errOut := run("--base-ref", "HEAD")
	want := []string{
		api + "Api.kt:6:18: new API: parameter defaults must be null [custom:NewApiNullDefaults]",
		api + "FooQuery.kt:4:27: default removed from 'limit' [custom:RemovedParameterDefault]",
		api + "Fresh.kt:3:11: new API: parameter defaults must be null [custom:NewApiNullDefaults]",
	}
	lines := strings.Split(strings.TrimSpace(strings.ReplaceAll(out, dir+"/", "")), "\n")
	if code != 1 || strings.Join(lines, "\n") != strings.Join(want, "\n") {
		t.Fatalf("exit %d, report:\n%s\nwant:\n%s\nstderr: %s", code, strings.Join(lines, "\n"), strings.Join(want, "\n"), errOut)
	}
	// --base-ref=REF is the same flag.
	if code2, out2, _ := run("--base-ref=HEAD"); code2 != code || out2 != out {
		t.Errorf("--base-ref=HEAD: exit %d, report %q", code2, out2)
	}
	// Scenario 3: without --base-ref the same rules report nothing and pass.
	if code, out, errOut := run(); code != 0 || out != "" {
		t.Errorf("no --base-ref: exit %d, report %q, stderr %s", code, out, errOut)
	}
	// An invalid revision is an error, never a silent pass.
	if code, _, errOut := run("--base-ref", "no-such-branch"); code != 2 || !strings.Contains(errOut, "--base-ref no-such-branch: not a commit") {
		t.Errorf("invalid ref: exit %d, stderr %s", code, errOut)
	}
	// The value is required.
	var sink bytes.Buffer
	if code := Run(Env{Args: []string{"lint", "--base-ref"}, Stdout: &sink, Stderr: &sink}); code != 2 {
		t.Errorf("--base-ref without a value: exit %d", code)
	}
}

func TestLintBaseRefOutsideARepository(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, map[string]string{"A.kt": "fun a(): Int = 1\n"})
	var out, errOut bytes.Buffer
	code := Run(Env{Args: []string{"lint", "--base", dir, "--base-ref", "HEAD", filepath.Join(dir, "A.kt")}, Stdout: &out, Stderr: &errOut})
	if code != 2 || !strings.Contains(errOut.String(), "not in a git repository") {
		t.Errorf("exit %d, stderr %s", code, errOut.String())
	}
}

func TestCheckBaseRefNeedsTheLint(t *testing.T) {
	var out, errOut bytes.Buffer
	code := Run(Env{Args: []string{"check", t.TempDir(), "--types-only", "--base-ref", "HEAD"}, Stdout: &out, Stderr: &errOut})
	if code != 2 || !strings.Contains(errOut.String(), "--base-ref is for the lint") {
		t.Errorf("exit %d, stderr %s", code, errOut.String())
	}
}

// An explicitly empty --base-ref is an error in both commands (not "no base").
func TestEmptyBaseRef(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, map[string]string{"A.kt": "fun a(): Int = 1\n"})
	gitCommitAll(t, dir)
	for _, args := range [][]string{
		{"lint", "--base", dir, "--base-ref", "", filepath.Join(dir, "A.kt")},
		{"lint", "--base", dir, "--base-ref=", filepath.Join(dir, "A.kt")},
		{"check", dir, "--base-ref", ""},
		{"check", dir, "--base-ref="},
	} {
		var out, errOut bytes.Buffer
		if code := Run(Env{Args: args, Stdout: &out, Stderr: &errOut}); code != 2 || !strings.Contains(errOut.String(), `--base-ref "": not a git revision`) {
			t.Errorf("%q: exit %d, stderr %s", args, code, errOut.String())
		}
	}
}
