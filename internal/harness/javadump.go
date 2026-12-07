package harness

// Java model dumps: the Go side of `kestrel-oracle java` (crates/kestrel_oracle/src/java_dump.rs).

import (
	"strings"

	"github.com/agatan/kestrel/internal/java"
	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/sema"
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
