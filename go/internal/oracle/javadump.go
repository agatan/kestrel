package oracle

// Java model dumps: the Go side of `ktrs-oracle java` (crates/ktrs_oracle/src/java_dump.rs).

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/agatan/ktrs/go/internal/java"
	"github.com/agatan/ktrs/go/internal/jvm/classpath"
	"github.com/agatan/ktrs/go/internal/sema"
)

// JavaSession is a session like the oracle's: a classpath of roots and Java source paths.
func JavaSession(roots, sources []string) *java.Session {
	files := make([]java.SourceFile, len(sources))
	for i, p := range sources {
		files[i] = java.SourceFile{Path: p}
	}
	return java.NewSession(classpath.New(roots, classpath.DefaultOptions()), files, nil)
}

// JavaDumpClass appends the dump of one class (`== id`, then the rendered class, `absent` or
// `error`) and returns the class (nil when absent or failed).
func JavaDumpClass(b *strings.Builder, s *java.Session, id string) *java.Class {
	b.WriteString("== ")
	b.WriteString(id)
	b.WriteByte('\n')
	c, err := s.FindClass(sema.ParseClassId(id))
	switch {
	case err != nil:
		b.WriteString("error\n")
		return nil
	case c == nil:
		b.WriteString("absent\n")
		return nil
	}
	b.WriteString(java.RenderClass(c))
	return c
}

// JavaClassIds lists the class ids of the class files of roots: every file as a top-level
// class (names with '$' included: the session decides whether they are nested), sorted by
// path per root.
func JavaClassIds(roots []string) ([]string, error) {
	var ids []string
	seen := map[string]bool{}
	for _, r := range roots {
		root, err := classpath.OpenRoot(r, classpath.DefaultOptions())
		if err != nil {
			return nil, err
		}
		root.Files(func(p string) bool {
			if !strings.HasSuffix(p, ".class") || strings.HasSuffix(p, "module-info.class") {
				return true
			}
			p = strings.TrimSuffix(p, ".class")
			if !seen[p] {
				seen[p] = true
				ids = append(ids, p)
			}
			return true
		})
		if err := root.Close(); err != nil {
			return nil, err
		}
	}
	return ids, nil
}

// JavaDumpAll dumps ids and, breadth first, the nested classes the found classes declare.
// It returns the dump blocks by id and the full id list in dump order.
func JavaDumpAll(s *java.Session, ids []string) (map[string]string, []string) {
	blocks := make(map[string]string, len(ids))
	queue := append([]string(nil), ids...)
	for i := 0; i < len(queue); i++ {
		id := queue[i]
		if _, ok := blocks[id]; ok {
			continue
		}
		var b strings.Builder
		c := JavaDumpClass(&b, s, id)
		blocks[id] = b.String()
		if c != nil {
			for _, n := range c.InnerClassNames {
				queue = append(queue, c.ClassId.Nested(n).String())
			}
		}
	}
	var order []string
	done := map[string]bool{}
	for _, id := range queue {
		if !done[id] {
			done[id] = true
			order = append(order, id)
		}
	}
	return blocks, order
}

// SplitJavaDump splits an oracle dump into blocks by id.
func SplitJavaDump(out string) map[string]string {
	blocks := map[string]string{}
	rest := out
	for rest != "" {
		if !strings.HasPrefix(rest, "== ") {
			break
		}
		end := strings.Index(rest[1:], "\n== ")
		block := rest
		if end >= 0 {
			block, rest = rest[:end+2], rest[end+2:]
		} else {
			rest = ""
		}
		id, _, _ := strings.Cut(block[3:], "\n")
		blocks[id] = block
	}
	return blocks
}

// CompareJava dumps the listed classes (and their nested classes) in Go and in the Rust
// oracle over the same session inputs; it returns the ids compared and the mismatching blocks
// (Go, Rust) by id.
func CompareJava(oracle, dir string, roots, sources, ids []string) ([]string, map[string][2]string, error) {
	s := JavaSession(roots, sources)
	goBlocks, classIds := JavaDumpAll(s, ids)
	order := classIds
	if len(sources) > 0 {
		goBlocks["<sources>"] = javaSourcesBlock(s)
		errBlocks, errOrder := javaErrorBlocks(s)
		for k, v := range errBlocks {
			goBlocks[k] = v
		}
		order = append(append([]string{"<sources>"}, errOrder...), classIds...)
	}
	write := func(name string, lines []string) (string, error) {
		p := filepath.Join(dir, name)
		return p, os.WriteFile(p, []byte(strings.Join(lines, "\n")+"\n"), 0o644)
	}
	cp, err := write("classpath.txt", roots)
	if err != nil {
		return nil, nil, err
	}
	idf, err := write("ids.txt", classIds)
	if err != nil {
		return nil, nil, err
	}
	args := []string{"java", cp, idf}
	if len(sources) > 0 {
		sf, err := write("sources.txt", sources)
		if err != nil {
			return nil, nil, err
		}
		args = append(args, sf)
	}
	out, err := run(oracle, args...)
	if err != nil {
		return nil, nil, err
	}
	rust := SplitJavaDump(string(out))
	if len(rust) != len(order) {
		return nil, nil, fmt.Errorf("oracle dumped %d classes, expected %d", len(rust), len(order))
	}
	bad := map[string][2]string{}
	failed := 0
	for _, id := range order {
		if strings.HasSuffix(goBlocks[id], "\nerror\n") {
			failed++
		}
		if goBlocks[id] != rust[id] {
			bad[id] = [2]string{goBlocks[id], rust[id]}
		}
	}
	if failed > 0 {
		return order, bad, fmt.Errorf("%d classes failed to build (both sides agree)", failed)
	}
	return order, bad, nil
}

// JavaSourceClassIds are the top-level classes of Java sources (a session's index).
func JavaSourceClassIds(sources []string) ([]string, error) {
	if len(sources) == 0 {
		return nil, nil
	}
	ids, err := JavaSession(nil, sources).SourceTopLevelClasses()
	if err != nil {
		return nil, err
	}
	out := make([]string, len(ids))
	for i, id := range ids {
		out[i] = id.String()
	}
	return out, nil
}

// javaSourcesBlock is the `== <sources>` block of a dump with sources.
func javaSourcesBlock(s *java.Session) string {
	var b strings.Builder
	b.WriteString("== <sources>\n")
	ids, err := s.SourceTopLevelClasses()
	if err != nil {
		b.WriteString("error\n")
		return b.String()
	}
	for _, id := range ids {
		b.WriteString(id.String())
		b.WriteByte('\n')
	}
	return b.String()
}

// javaErrorBlocks are the `== <errors i>` blocks: the parse errors of every source file.
func javaErrorBlocks(s *java.Session) (map[string]string, []string) {
	blocks := map[string]string{}
	var order []string
	for i := range s.SourceFileCount() {
		key := fmt.Sprintf("<errors %d>", i)
		var b strings.Builder
		b.WriteString("== " + key + "\n")
		f, err := s.ParsedSourceFile(java.SourceFileId(i))
		if err != nil {
			b.WriteString("error\n")
		} else {
			for _, e := range f.Unit.Errors {
				fmt.Fprintf(&b, "%d %s\n", e.Offset, e.Message)
			}
		}
		blocks[key] = b.String()
		order = append(order, key)
	}
	return blocks, order
}
