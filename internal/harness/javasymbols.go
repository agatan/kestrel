package harness

import (
	"strings"

	"github.com/agatan/kestrel/internal/jvm/classpath"
)

// JavaSymbolQueries are `class <id>` for every class file of the roots ($ read as nesting).
func JavaSymbolQueries(roots []string) ([]string, error) {
	var out []string
	seen := map[string]bool{}
	for _, r := range roots {
		root, err := classpath.OpenRoot(r, classpath.DefaultOptions())
		if err != nil {
			return nil, err
		}
		root.Files(func(p string) bool {
			if strings.HasSuffix(p, ".class") && !strings.HasSuffix(p, "module-info.class") && !strings.HasSuffix(p, "package-info.class") &&
				!strings.Contains(p, "META-INF/") {
				q := "class " + strings.ReplaceAll(strings.TrimSuffix(p, ".class"), "$", ".")
				if !seen[q] {
					seen[q] = true
					out = append(out, q)
				}
			}
			return true
		})
		if err := root.Close(); err != nil {
			return nil, err
		}
	}
	return out, nil
}
