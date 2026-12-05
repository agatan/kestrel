package cli

import (
	"bytes"
	"html"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/ktrs/internal/lint"
)

func TestCheckJSONOnBadArguments(t *testing.T) {
	var out, errOut bytes.Buffer
	code := Run(Env{Args: []string{"check", "--bogus", "--format", "json"}, Stdout: &out, Stderr: &errOut})
	if code != 2 || !bytes.Contains(out.Bytes(), []byte(`"exitCode": 2`)) {
		t.Fatalf("code %d, stdout %q", code, out.String())
	}
}

// ktrs lint --baseline: the baselined finding is not reported, the others are; a missing file
// suppresses nothing (with a warning), a malformed one is an error.
func TestLintBaseline(t *testing.T) {
	dir := t.TempDir()
	src := filepath.Join(dir, "A.kt")
	code := "package a\n\nfun f() = 42\n\nfun g() = 43\n"
	if err := os.WriteFile(src, []byte(code), 0o644); err != nil {
		t.Fatal(err)
	}
	// The baseline id of the finding in f (what detekt writes into baseline.xml).
	e, err := lint.NewEngine(lint.Providers(), lint.DefaultConfig(lint.Providers()), dir)
	if err != nil {
		t.Fatal(err)
	}
	e.Signatures = true
	issues, err := e.LintFiles([]lint.Source{{Path: src, Text: []byte(code)}})
	if err != nil {
		t.Fatal(err)
	}
	id := ""
	for _, i := range issues {
		if i.Rule == "FunctionOnlyReturningConstant" && i.Line == 3 {
			id = i.BaselineID()
		}
	}
	if id == "" {
		t.Fatalf("no FunctionOnlyReturningConstant finding on line 3: %+v", issues)
	}
	baseline := filepath.Join(dir, "baseline.xml")
	if err := os.WriteFile(baseline, []byte("<SmellBaseline>\n  <CurrentIssues>\n    <ID>"+html.EscapeString(id)+"</ID>\n  </CurrentIssues>\n</SmellBaseline>\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	run := func(extra ...string) (int, string, string) {
		var out, errOut bytes.Buffer
		args := append([]string{"lint", "--base", dir}, extra...)
		code := Run(Env{Args: append(args, src), Stdout: &out, Stderr: &errOut})
		return code, out.String(), errOut.String()
	}
	code0, without, _ := run()
	if code0 != 1 || !strings.Contains(without, "A.kt:3:") || !strings.Contains(without, "A.kt:5:") {
		t.Fatalf("without baseline: exit %d\n%s", code0, without)
	}
	exit, with, _ := run("--baseline", baseline)
	if exit != 1 || strings.Contains(with, "A.kt:3:") || !strings.Contains(with, "A.kt:5:") {
		t.Errorf("with baseline: exit %d\n%s", exit, with)
	}
	exit, missing, stderr := run("--baseline", filepath.Join(dir, "missing.xml"))
	if exit != 1 || missing != without || !strings.Contains(stderr, "does not exist") {
		t.Errorf("missing baseline: exit %d\n%s\n%s", exit, missing, stderr)
	}
	// A baseline path that cannot be examined (not a missing file: here a path through a regular
	// file, ENOTDIR) is an error, not a silently empty baseline.
	if exit, _, stderr := run("--baseline", filepath.Join(src, "baseline.xml")); exit != 2 || !strings.Contains(stderr, "error: baseline") {
		t.Errorf("unreadable baseline path: exit %d\n%s", exit, stderr)
	}
	// A directory is not a baseline file either.
	if exit, _, stderr := run("--baseline", dir); exit != 2 || !strings.Contains(stderr, "error: baseline") {
		t.Errorf("directory baseline: exit %d\n%s", exit, stderr)
	}
	if err := os.WriteFile(baseline, []byte("<checkstyle/>"), 0o644); err != nil {
		t.Fatal(err)
	}
	if exit, _, stderr := run("--baseline", baseline); exit != 2 || !strings.Contains(stderr, "baseline") {
		t.Errorf("malformed baseline: exit %d\n%s", exit, stderr)
	}
}

func TestCheckDetektTaskFlag(t *testing.T) {
	var out, errOut bytes.Buffer
	if code := Run(Env{Args: []string{"check", "--types-only", "--detekt-task", "detekt"}, Stdout: &out, Stderr: &errOut}); code != 2 || !strings.Contains(errOut.String(), "--detekt-task") {
		t.Errorf("--detekt-task with --types-only: %d\n%s", code, errOut.String())
	}
	errOut.Reset()
	if code := Run(Env{Args: []string{"check", "--detekt-task"}, Stdout: &out, Stderr: &errOut}); code != 2 || !strings.Contains(errOut.String(), "usage") {
		t.Errorf("--detekt-task without a value: %d\n%s", code, errOut.String())
	}
	// Empty or malformed selectors exit 2 with the reason (not a usage error, not ignored).
	for _, v := range []string{"", "a,,b", " ", "detekt,", "detekt main", "app:detekt", ":app:", "::detekt"} {
		for _, args := range [][]string{{"check", "--detekt-task", v}, {"check", "--detekt-task=" + v}} {
			out.Reset()
			errOut.Reset()
			if code := Run(Env{Args: args, Stdout: &out, Stderr: &errOut}); code != 2 || !strings.Contains(errOut.String(), "error: --detekt-task:") {
				t.Errorf("%q: %d\n%s", args, code, errOut.String())
			}
		}
	}
}
