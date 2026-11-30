// Package oracle runs the Rust ktrs as the correctness oracle and speed baseline of the Go port:
// it lists a Kotlin corpus, asks `ktrs-oracle` (crates/ktrs_oracle) for reference dumps and
// compares them with the Go implementation's, file by file.
package oracle

import (
	"bufio"
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/agatan/ktrs/go/internal/syntax"
)

// RepoRoot is the ktrs checkout that contains this Go module (the directory holding Cargo.toml
// and go/go.mod), found from the working directory upwards.
func RepoRoot() (string, error) {
	dir, err := os.Getwd()
	if err != nil {
		return "", err
	}
	for {
		if fileExists(filepath.Join(dir, "Cargo.toml")) && fileExists(filepath.Join(dir, "go", "go.mod")) {
			return dir, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", errors.New("not inside a ktrs checkout (no Cargo.toml next to go/go.mod)")
		}
		dir = parent
	}
}

func fileExists(p string) bool {
	_, err := os.Stat(p)
	return err == nil
}

// Binary locates a Rust binary: the environment variable env, else <repo>/target/release/<name>.
// It reports a missing binary with the command that builds it.
func Binary(env, name string) (string, error) {
	if p := os.Getenv(env); p != "" {
		return p, nil
	}
	root, err := RepoRoot()
	if err != nil {
		return "", err
	}
	p := filepath.Join(root, "target", "release", name)
	if !fileExists(p) {
		return "", fmt.Errorf("%s not found: build it with `scripts/heavy.sh cargo build --release -p %s` or set %s",
			p, map[string]string{"ktrs-oracle": "ktrs_oracle", "ktrs": "ktrs"}[name], env)
	}
	return p, nil
}

// Corpus is a sorted list of Kotlin files. Files that are not UTF-8 are listed in Skipped: the
// Rust ktrs reads sources as UTF-8 strings and rejects them.
type Corpus struct {
	Files   []string
	Skipped []string
	Bytes   int64
}

// DefaultRoots are the corpora vendored in the repository: the upstream Kotlin test data and
// the everyday-error corpus.
func DefaultRoots(repo string) []string {
	return []string{
		filepath.Join(repo, "third_party", "kotlin"),
		filepath.Join(repo, "crates", "ktrs_resolve", "tests", "everyday"),
	}
}

// Collect lists the .kt/.kts files under roots.
func Collect(roots ...string) (Corpus, error) {
	var c Corpus
	for _, root := range roots {
		err := filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			if d.IsDir() || !(strings.HasSuffix(p, ".kt") || strings.HasSuffix(p, ".kts")) {
				return nil
			}
			b, err := os.ReadFile(p)
			if err != nil {
				return err
			}
			if !utf8.Valid(b) {
				c.Skipped = append(c.Skipped, p)
				return nil
			}
			c.Files = append(c.Files, p)
			c.Bytes += int64(len(b))
			return nil
		})
		if err != nil {
			return Corpus{}, err
		}
	}
	sort.Strings(c.Files)
	return c, nil
}

// TokenDump is the `ktrs-oracle tokens` format: one `KIND start end` line per token.
func TokenDump(b []byte, t syntax.Tokens) []byte {
	b = b[:0]
	for i := range t.Kinds {
		s, e := t.Range(i)
		b = append(b, t.Kinds[i].String()...)
		b = append(b, ' ')
		b = strconv.AppendUint(b, uint64(s), 10)
		b = append(b, ' ')
		b = strconv.AppendUint(b, uint64(e), 10)
		b = append(b, '\n')
	}
	return b
}

// FNV64 is FNV-1a 64, the digest of crates/ktrs_oracle.
func FNV64(b []byte) uint64 {
	h := uint64(0xcbf29ce484222325)
	for _, c := range b {
		h ^= uint64(c)
		h *= 0x100000001b3
	}
	return h
}

// Digest is one line of `ktrs-oracle digest`.
type Digest struct {
	Count int
	Hash  uint64
}

// RustDigests runs `ktrs-oracle digest <what>` over files.
func RustDigests(oracle, what string, files []string) (map[string]Digest, error) {
	list, err := os.CreateTemp("", "ktrs-oracle-list-*.txt")
	if err != nil {
		return nil, err
	}
	defer os.Remove(list.Name())
	if _, err := list.WriteString(strings.Join(files, "\n") + "\n"); err != nil {
		list.Close()
		return nil, err
	}
	if err := list.Close(); err != nil {
		return nil, err
	}
	out, err := run(oracle, "digest", what, list.Name())
	if err != nil {
		return nil, err
	}
	digests := make(map[string]Digest, len(files))
	sc := bufio.NewScanner(bytes.NewReader(out))
	for sc.Scan() {
		f := strings.Split(sc.Text(), "\t")
		if len(f) != 3 {
			return nil, fmt.Errorf("ktrs-oracle digest: bad line %q", sc.Text())
		}
		n, err1 := strconv.Atoi(f[1])
		h, err2 := strconv.ParseUint(f[2], 16, 64)
		if err := errors.Join(err1, err2); err != nil {
			return nil, fmt.Errorf("ktrs-oracle digest: %q: %w", sc.Text(), err)
		}
		digests[f[0]] = Digest{n, h}
	}
	if len(digests) != len(files) {
		return nil, fmt.Errorf("ktrs-oracle digest: %d results for %d files", len(digests), len(files))
	}
	return digests, sc.Err()
}

// RustTokens is the full token dump of one file.
func RustTokens(oracle, file string) ([]byte, error) {
	return run(oracle, "tokens", file)
}

func run(bin string, args ...string) ([]byte, error) {
	var stderr bytes.Buffer
	cmd := exec.Command(bin, args...)
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		return nil, fmt.Errorf("%s %s: %w: %s", bin, strings.Join(args, " "), err, stderr.String())
	}
	return out, nil
}

// Mismatch is a file whose Go dump differs from the Rust one.
type Mismatch struct {
	File string
	// Line is the first differing line of the dumps (1-based), with both versions.
	Line     int
	Rust, Go string
}

func (m Mismatch) String() string {
	return fmt.Sprintf("%s: dump line %d: rust %q, go %q", m.File, m.Line, m.Rust, m.Go)
}

// FirstDifference compares two dumps line by line.
func FirstDifference(file string, rust, gotDump []byte) (Mismatch, bool) {
	r := strings.Split(string(rust), "\n")
	g := strings.Split(string(gotDump), "\n")
	for i := 0; i < max(len(r), len(g)); i++ {
		var a, b string
		if i < len(r) {
			a = r[i]
		}
		if i < len(g) {
			b = g[i]
		}
		if a != b {
			return Mismatch{file, i + 1, a, b}, true
		}
	}
	return Mismatch{}, false
}

// Dumper produces the Go dump of one file into buf and its count (tokens, or dump lines).
type Dumper func(path string, src, buf []byte) ([]byte, int, error)

// TokenDumper is the Go side of `ktrs-oracle tokens`.
func TokenDumper() Dumper {
	var lx syntax.Lexer
	return func(_ string, src, buf []byte) ([]byte, int, error) {
		t, err := lx.Tokenize(src)
		if err != nil {
			return buf, 0, err
		}
		return TokenDump(buf, t), t.Len(), nil
	}
}

// TreeDumper is the Go side of `ktrs-oracle tree`: .kts files parse as scripts.
func TreeDumper() Dumper {
	var p syntax.Parser
	var t syntax.Tree
	p.RustOracleCompat = true
	return func(path string, src, buf []byte) ([]byte, int, error) {
		if err := p.ParseInto(&t, src, syntax.EntryFor(path)); err != nil {
			return buf, 0, err
		}
		buf = t.AppendDebugDump(buf[:0], filepath.Base(path))
		return rustDebugNames(buf), bytes.Count(buf, []byte{'\n'}), nil
	}
}

// rustDebugNames maps the Go tree dump to the Rust ktrs's debug names (deviation R1 of
// docs/GO_REWRITE.md): a line that is exactly an indented FUN node is FUNCTION in Rust.
func rustDebugNames(dump []byte) []byte {
	if !bytes.Contains(dump, []byte(" FUN\n")) {
		return dump
	}
	lines := bytes.SplitAfter(dump, []byte{'\n'})
	out := make([]byte, 0, len(dump)+len(dump)/64)
	for _, l := range lines {
		if bytes.Equal(bytes.TrimLeft(l, " "), []byte("FUN\n")) {
			out = append(out, l[:len(l)-4]...)
			out = append(out, "FUNCTION\n"...)
			continue
		}
		out = append(out, l...)
	}
	return out
}

// Compare dumps every file with the Go implementation and compares it with the Rust digests of
// `ktrs-oracle digest <what>`; differing files are reported with their first differing line.
func Compare(oracle, what string, files []string, dump Dumper) ([]Mismatch, error) {
	rust, err := RustDigests(oracle, what, files)
	if err != nil {
		return nil, err
	}
	var buf []byte
	var mismatches []Mismatch
	for _, f := range files {
		src, err := os.ReadFile(f)
		if err != nil {
			return nil, err
		}
		var n int
		buf, n, err = dump(f, src, buf[:0])
		if err != nil {
			return nil, fmt.Errorf("%s: %w", f, err)
		}
		if d := rust[f]; d.Count == n && d.Hash == FNV64(buf) {
			continue
		}
		full, err := run(oracle, what, f)
		if err != nil {
			return nil, err
		}
		m, ok := FirstDifference(f, full, buf)
		if !ok {
			return nil, fmt.Errorf("%s: digests differ but dumps are equal (digest bug)", f)
		}
		mismatches = append(mismatches, m)
	}
	return mismatches, nil
}

// CompareTokens compares the token streams.
func CompareTokens(oracle string, files []string) ([]Mismatch, error) {
	return Compare(oracle, "tokens", files, TokenDumper())
}

// CompareTrees compares the PSI-style tree dumps.
func CompareTrees(oracle string, files []string) ([]Mismatch, error) {
	return Compare(oracle, "tree", files, TreeDumper())
}
