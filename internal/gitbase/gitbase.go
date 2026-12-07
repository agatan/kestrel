// Package gitbase reads the files of a git revision (`--base-ref <git-ref>`): the base that
// custom rules compare the linted files with (docs/CUSTOM_RULES.md, "Base revision").
//
// One `git cat-file --batch` process serves all reads of a run; reads are serialized. A file
// is matched with the base by its path relative to the repository's top level (no rename
// detection).
package gitbase

import (
	"bufio"
	"bytes"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
)

// Revision is an open base revision. It implements lint.BaseRevision.
type Revision struct {
	// Ref is the revision as given; Commit is the commit it resolved to.
	Ref, Commit string
	// top is the repository's top level (symlinks resolved).
	top string

	mu     sync.Mutex
	cmd    *exec.Cmd
	stdin  io.WriteCloser
	stdout *bufio.Reader
	// failed is the error that broke the batch process: later reads fail with it.
	failed error
}

// Open resolves ref in the git repository containing dir and starts the reader.
func Open(dir, ref string) (*Revision, error) {
	if ref == "" || strings.HasPrefix(ref, "-") || strings.ContainsAny(ref, "\x00\n") {
		return nil, fmt.Errorf("--base-ref %q: not a git revision", ref)
	}
	top, err := git(dir, "rev-parse", "--show-toplevel")
	if err != nil {
		return nil, fmt.Errorf("--base-ref %s: %s is not in a git repository: %w", ref, dir, err)
	}
	if top, err = filepath.EvalSymlinks(top); err != nil {
		return nil, fmt.Errorf("--base-ref %s: %w", ref, err)
	}
	commit, err := git(dir, "rev-parse", "--verify", "--quiet", ref+"^{commit}")
	if err != nil {
		return nil, fmt.Errorf("--base-ref %s: not a commit in %s", ref, top)
	}
	cmd := exec.Command("git", "-C", top, "cat-file", "--batch")
	cmd.Stderr = os.Stderr
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return nil, fmt.Errorf("--base-ref %s: %w", ref, err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, fmt.Errorf("--base-ref %s: %w", ref, err)
	}
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("--base-ref %s: git cat-file: %w", ref, err)
	}
	return &Revision{Ref: ref, Commit: commit, top: top, cmd: cmd, stdin: stdin, stdout: bufio.NewReader(stdout)}, nil
}

// git runs git in dir and returns its trimmed stdout.
func git(dir string, args ...string) (string, error) {
	cmd := exec.Command("git", append([]string{"-C", dir}, args...)...)
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		if msg := strings.TrimSpace(stderr.String()); msg != "" {
			return "", fmt.Errorf("%w: %s", err, msg)
		}
		return "", err
	}
	return strings.TrimSpace(string(out)), nil
}

// File is the content of the file at path (a path of the working tree) in the base revision
// and its path relative to the repository; ok is false when the base has no such file (a new
// file, or a file outside the repository).
func (r *Revision) File(path string) (repoPath string, text []byte, ok bool, err error) {
	rel, inside, err := r.relative(path)
	if err != nil || !inside {
		return "", nil, false, err
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.failed != nil {
		return "", nil, false, r.failed
	}
	text, ok, err = r.read(rel)
	if err != nil {
		r.failed = fmt.Errorf("--base-ref %s: git cat-file: %w", r.Ref, err)
		return "", nil, false, r.failed
	}
	if !ok {
		return "", nil, false, nil
	}
	return rel, text, true, nil
}

// RepoPath is path relative to the repository's top level, in git's form, the path File reads
// in the base revision; inside is false for a file outside the repository. It follows symbolic
// links of the file's directory, so it changes when a linked source directory is retargeted.
func (r *Revision) RepoPath(path string) (rel string, inside bool, err error) {
	return r.relative(path)
}

// relative is path relative to the repository's top level, in git's form.
func (r *Revision) relative(path string) (string, bool, error) {
	abs, err := filepath.Abs(path)
	if err != nil {
		return "", false, err
	}
	// The file's directory may be a symlink (macOS /tmp); the file itself is not followed
	// further than the working tree does.
	dir, err := filepath.EvalSymlinks(filepath.Dir(abs))
	if err != nil {
		return "", false, err
	}
	rel, err := filepath.Rel(r.top, filepath.Join(dir, filepath.Base(abs)))
	if err != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return "", false, nil
	}
	rel = filepath.ToSlash(rel)
	if strings.ContainsAny(rel, "\n\x00") {
		return "", false, fmt.Errorf("%s: a path with a newline cannot be read from the base revision", path)
	}
	return rel, true, nil
}

// read is one `git cat-file --batch` request (r.mu held).
func (r *Revision) read(rel string) ([]byte, bool, error) {
	if _, err := io.WriteString(r.stdin, r.Commit+":"+rel+"\n"); err != nil {
		return nil, false, err
	}
	header, err := r.stdout.ReadString('\n')
	if err != nil {
		return nil, false, err
	}
	header = strings.TrimSuffix(header, "\n")
	// `<object> missing`: the object name is the requested `<commit>:<path>`, whose path may
	// contain spaces.
	if header == r.Commit+":"+rel+" missing" {
		return nil, false, nil
	}
	// `<oid> <type> <size>`: no field contains a space.
	fields := strings.Split(header, " ")
	if len(fields) != 3 {
		return nil, false, fmt.Errorf("unexpected reply %q", strings.TrimSpace(header))
	}
	size, err := strconv.Atoi(fields[2])
	if err != nil {
		return nil, false, fmt.Errorf("unexpected reply %q", strings.TrimSpace(header))
	}
	body := make([]byte, size+1)
	if _, err := io.ReadFull(r.stdout, body); err != nil {
		return nil, false, err
	}
	// A directory or submodule at the path is no file of the base.
	if fields[1] != "blob" {
		return nil, false, nil
	}
	return body[:size], true, nil
}

// Close stops the reader.
func (r *Revision) Close() error {
	r.mu.Lock()
	defer r.mu.Unlock()
	if r.cmd == nil {
		return nil
	}
	cmd := r.cmd
	r.cmd = nil
	closeErr := r.stdin.Close()
	waitErr := cmd.Wait()
	if r.failed != nil {
		// Already reported by File.
		return nil
	}
	return errors.Join(closeErr, waitErr)
}
