package project

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// SourceRoot is a source directory the Gradle plugin verified at export time: the task's
// sources under Dir with one of Extensions are exactly the files a listing of Dir finds (no
// include/exclude pattern of the source set left one out). ktrs lists it again when it loads the
// model, so files added, removed or renamed since the export are picked up without Gradle.
// Models of older plugins have no roots: their `sources` are used as they are.
type SourceRoot struct {
	Dir        string   `json:"dir"`
	Extensions []string `json:"extensions"`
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

// listRoot appends the files of r. Symbolic links are followed, as Gradle's file trees do; a
// directory reached twice (a link cycle) is listed once.
func listRoot(r SourceRoot, out *[]string) error {
	visited := map[string]bool{}
	var walk func(dir string) error
	walk = func(dir string) error {
		real, err := filepath.EvalSymlinks(dir)
		if err != nil {
			return err
		}
		if visited[real] {
			return nil
		}
		visited[real] = true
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
				if !skippedDir(e.Name()) {
					if err := walk(p); err != nil {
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
	return walk(r.Dir)
}

// listSources replaces the sources of the compilations and detekt tasks that have source roots
// by the files listed now (ListSources).
func (m *GradleModel) listSources() error {
	for i := range m.Compilations {
		c := &m.Compilations[i]
		s, err := ListSources(c.Sources, c.SourceRoots)
		if err != nil {
			return err
		}
		c.Sources = s
	}
	for i := range m.Detekt {
		t := &m.Detekt[i]
		s, err := ListSources(t.Sources, t.SourceRoots)
		if err != nil {
			return err
		}
		t.Sources = s
	}
	return nil
}
