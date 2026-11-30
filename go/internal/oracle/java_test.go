package oracle

import (
	"fmt"
	"strings"
	"testing"
)

// The binary Java model (class files of the JVM fixtures, the stdlib jar and the JDK image, one
// session over all of them) renders like the Rust ktrs_java, class by class.
func TestJavaBinaryMatchesRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	roots := jvmRoots(t)
	ids, err := JavaClassIds(roots)
	if err != nil {
		t.Fatal(err)
	}
	order, bad, err := CompareJava(oracle, t.TempDir(), roots, nil, ids)
	if err != nil {
		t.Fatal(err)
	}
	reportJavaMismatches(t, order, bad)
}

func reportJavaMismatches(t *testing.T, order []string, bad map[string][2]string) {
	t.Helper()
	n := 0
	for _, id := range order {
		m, ok := bad[id]
		if !ok {
			continue
		}
		if n++; n > 5 {
			continue
		}
		t.Errorf("%s:\n%s", id, lineDiff(m[0], m[1]))
	}
	if n > 5 {
		t.Errorf("... %d more", n-5)
	}
	t.Logf("%d/%d classes identical", len(order)-len(bad), len(order))
}

// lineDiff lists the lines that differ (by position) between a Go and a Rust block.
func lineDiff(goText, rustText string) string {
	g, r := strings.Split(goText, "\n"), strings.Split(rustText, "\n")
	var b strings.Builder
	n := 0
	for i := 0; i < max(len(g), len(r)) && n < 6; i++ {
		var gl, rl string
		if i < len(g) {
			gl = g[i]
		}
		if i < len(r) {
			rl = r[i]
		}
		if gl != rl {
			n++
			fmt.Fprintf(&b, "  go:   %s\n  rust: %s\n", gl, rl)
		}
	}
	return b.String()
}
