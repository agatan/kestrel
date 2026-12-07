// Package harness holds what tests and benchmarks share: the repository's Kotlin corpora, the
// Kotlin library jars, dumps of resolution results (bodies, headers, member scopes, Java
// symbols) and drivers that check files the way `kestrel check` does.
package harness

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"unicode/utf8"
)

// RepoRoot is the kestrel checkout (the directory holding the module's go.mod and third_party/),
// found from the working directory upwards.
func RepoRoot() (string, error) {
	dir, err := os.Getwd()
	if err != nil {
		return "", err
	}
	for {
		if b, err := os.ReadFile(filepath.Join(dir, "go.mod")); err == nil && strings.HasPrefix(string(b), "module github.com/agatan/kestrel\n") &&
			fileExists(filepath.Join(dir, "third_party")) {
			return dir, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", errors.New("not inside a kestrel checkout (no go.mod of github.com/agatan/kestrel next to third_party/)")
		}
		dir = parent
	}
}

func fileExists(p string) bool {
	_, err := os.Stat(p)
	return err == nil
}

// Corpus is a sorted list of Kotlin files. Files that are not UTF-8 are listed in Skipped: the
// Rust kestrel reads sources as UTF-8 strings and rejects them.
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
		filepath.Join(repo, "testdata", "everyday"),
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
