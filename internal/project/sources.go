package project

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// SourceRoot is a source directory the Gradle plugin verified at export time: its source set's
// and task's patterns select files by extension and exclude whole directories by name only
// (ExcludeDirs), and the task's sources under Dir with one of Extensions are exactly the files a
// listing of Dir finds. kestrel lists it again when it loads the model, so files added, removed or
// renamed since the export are picked up without Gradle. Models of older plugins have no roots:
// their `sources` are used as they are.
type SourceRoot struct {
	Dir        string   `json:"dir"`
	Extensions []string `json:"extensions"`
	// ExcludeDirs are directory names (patterns `**/NAME/**`) not listed at any depth.
	ExcludeDirs []string `json:"excludeDirs"`
}

// covers: path is a file of the root (under Dir, with one of its extensions).
func (r *SourceRoot) covers(path string) bool {
	return strings.HasPrefix(path, r.Dir+string(filepath.Separator)) && slices.ContainsFunc(r.Extensions, func(e string) bool { return strings.HasSuffix(path, e) })
}

// ListSources are the sources of a task whose export recorded the static list exported and
// roots: the exported files outside every root as they are, and the files listed now under the
// roots, sorted and without duplicates. A root that no longer exists lists nothing.
func ListSources(exported []string, roots []SourceRoot) ([]string, error) {
	if len(roots) == 0 {
		return exported, nil
	}
	var out []string
	for _, f := range exported {
		if !slices.ContainsFunc(roots, func(r SourceRoot) bool { return r.covers(f) }) {
			out = append(out, f)
		}
	}
	for _, r := range roots {
		if err := listRoot(r, &out); err != nil {
			return nil, err
		}
	}
	slices.Sort(out)
	return slices.Compact(out), nil
}

// skippedDir and skippedFile are Gradle's default excludes (DirectoryScanner) that can hide a
// source file; the plugin's listing (SourceRoots.list) skips the same.
func skippedDir(name string) bool {
	switch name {
	case ".git", ".svn", ".hg", ".bzr", "CVS", "SCCS":
		return true
	}
	return false
}

func skippedFile(name string) bool {
	return strings.HasPrefix(name, ".#") || strings.HasPrefix(name, "._") ||
		len(name) > 1 && (name[0] == '%' && name[len(name)-1] == '%' || name[0] == '#' && name[len(name)-1] == '#')
}

// listRoot appends the files of r, in name order. Symbolic links are followed, as Gradle's file
// trees do: every alias of a directory lists its files (the result does not depend on the
// listing order); a link back to a directory of the current path (a cycle) is not followed. The
// plugin's SourceRoots.list does the same.
func listRoot(r SourceRoot, out *[]string) error {
	var walk func(dir string, ancestors []string) error
	walk = func(dir string, ancestors []string) error {
		real, err := filepath.EvalSymlinks(dir)
		if err != nil {
			return err
		}
		if slices.Contains(ancestors, real) {
			return nil
		}
		ancestors = append(ancestors, real)
		entries, err := os.ReadDir(dir)
		if err != nil {
			return err
		}
		for _, e := range entries {
			p := filepath.Join(dir, e.Name())
			info, err := os.Stat(p)
			if errors.Is(err, fs.ErrNotExist) {
				// A dangling link.
				continue
			}
			if err != nil {
				return err
			}
			switch {
			case info.IsDir():
				if !skippedDir(e.Name()) && !slices.Contains(r.ExcludeDirs, e.Name()) {
					if err := walk(p, slices.Clip(ancestors)); err != nil {
						return err
					}
				}
			case info.Mode().IsRegular() && !skippedFile(e.Name()) && slices.ContainsFunc(r.Extensions, func(x string) bool { return strings.HasSuffix(e.Name(), x) }):
				*out = append(*out, p)
			}
		}
		return nil
	}
	if _, err := os.Stat(r.Dir); errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	return walk(r.Dir, nil)
}

// listCompilationSources replaces the sources of the compilations that have source roots by the
// files listed now (ListSources).
func (m *GradleModel) listCompilationSources() error {
	for i := range m.Compilations {
		c := &m.Compilations[i]
		s, err := ListSources(c.Sources, c.SourceRoots)
		if err != nil {
			return err
		}
		c.Sources = s
	}
	return nil
}

// ListDetektSources replaces the sources of the detekt tasks that have source roots by the files
// listed now (ListSources). Call it only when linting: a type check never reads them.
func (m *GradleModel) ListDetektSources() error {
	for i := range m.Detekt {
		t := &m.Detekt[i]
		s, err := ListSources(t.Sources, t.SourceRoots)
		if err != nil {
			return fmt.Errorf("%s:%s: listing the source roots: %w", strings.TrimRight(t.Project, ":"), t.Task, err)
		}
		t.Sources = s
	}
	return nil
}
