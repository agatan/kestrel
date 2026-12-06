package gitbase

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// gitRepo creates a git repository in a temp dir with files committed as the first commit, and
// returns its directory.
func gitRepo(t *testing.T, files map[string]string) string {
	t.Helper()
	dir := t.TempDir()
	run := func(args ...string) {
		t.Helper()
		cmd := exec.Command("git", append([]string{"-C", dir}, args...)...)
		cmd.Env = append(os.Environ(), "GIT_CONFIG_GLOBAL=/dev/null", "GIT_CONFIG_NOSYSTEM=1",
			"GIT_AUTHOR_NAME=t", "GIT_AUTHOR_EMAIL=t@example.com", "GIT_COMMITTER_NAME=t", "GIT_COMMITTER_EMAIL=t@example.com")
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("git %v: %v\n%s", args, err, out)
		}
	}
	run("init", "-q", "-b", "main")
	for p, text := range files {
		full := filepath.Join(dir, p)
		if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(full, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
		run("add", p)
	}
	run("commit", "-q", "-m", "base")
	return dir
}

func TestRevisionFiles(t *testing.T) {
	dir := gitRepo(t, map[string]string{"src/A.kt": "fun a() = 1\n", "src/sub/B.kt": "fun b() = 2\n", "src/My File.kt": "fun c() = 3\n"})
	rev, err := Open(filepath.Join(dir, "src"), "HEAD")
	if err != nil {
		t.Fatal(err)
	}
	if len(rev.Commit) < 40 {
		t.Errorf("commit %q is not a full object name", rev.Commit)
	}
	// The working tree changes: the base keeps the committed text.
	if err := os.WriteFile(filepath.Join(dir, "src/A.kt"), []byte("fun a() = 3\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	for _, c := range []struct {
		path, repoPath, text string
		ok                   bool
	}{
		{filepath.Join(dir, "src/A.kt"), "src/A.kt", "fun a() = 1\n", true},
		{filepath.Join(dir, "src/sub/B.kt"), "src/sub/B.kt", "fun b() = 2\n", true},
		{filepath.Join(dir, "src/New.kt"), "", "", false},
		// Spaces and tabs in paths, present and missing.
		{filepath.Join(dir, "src/My File.kt"), "src/My File.kt", "fun c() = 3\n", true},
		{filepath.Join(dir, "src/New File.kt"), "", "", false},
		{filepath.Join(dir, "src/New\tFile.kt"), "", "", false},
		// The reader is still in sync after them.
		{filepath.Join(dir, "src/A.kt"), "src/A.kt", "fun a() = 1\n", true},
		// A directory of the base is no file.
		{filepath.Join(dir, "src/sub"), "", "", false},
		// Outside the repository.
		{filepath.Join(t.TempDir(), "C.kt"), "", "", false},
	} {
		repoPath, text, ok, err := rev.File(c.path)
		if err != nil || ok != c.ok || repoPath != c.repoPath || string(text) != c.text {
			t.Errorf("%s: got (%q, %q, %v, %v), want (%q, %q, %v)", c.path, repoPath, text, ok, err, c.repoPath, c.text, c.ok)
		}
	}
	if err := rev.Close(); err != nil {
		t.Fatal(err)
	}
}

func TestOpenErrors(t *testing.T) {
	dir := gitRepo(t, map[string]string{"A.kt": "fun a() = 1\n"})
	for _, ref := range []string{"no-such-branch", "-x", ""} {
		if _, err := Open(dir, ref); err == nil || !strings.Contains(err.Error(), "--base-ref") {
			t.Errorf("%q: got %v, want an error naming --base-ref", ref, err)
		}
	}
	if _, err := Open(t.TempDir(), "HEAD"); err == nil || !strings.Contains(err.Error(), "not in a git repository") {
		t.Errorf("got %v, want not in a git repository", err)
	}
}
