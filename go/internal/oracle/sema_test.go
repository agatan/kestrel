package oracle

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
)

// The type system (subtyping, equality, common supertypes, intersection, capturing,
// approximation with every configuration, nullability) agrees with the Rust ktrs on random
// scripts (KTRS_SEMA_SCRIPTS scripts, default 200; KTRS_SEMA_SEED).
func TestSemaMatchesRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	n, seed := 200, uint64(1)
	if v := os.Getenv("KTRS_SEMA_SCRIPTS"); v != "" {
		var err error
		if n, err = strconv.Atoi(v); err != nil {
			t.Fatal(err)
		}
	}
	if v := os.Getenv("KTRS_SEMA_SEED"); v != "" {
		var err error
		if seed, err = strconv.ParseUint(v, 10, 64); err != nil {
			t.Fatal(err)
		}
	}
	dir := t.TempDir()
	queries, differ := 0, 0
	for i := range n {
		script := GenerateSemaScript(seed*1_000_003+uint64(i), 6, 40)
		path := filepath.Join(dir, "s.sema")
		if err := os.WriteFile(path, []byte(script), 0o644); err != nil {
			t.Fatal(err)
		}
		rust, err := run(oracle, "sema", path)
		if err != nil {
			t.Fatal(err)
		}
		goOut, err := RunSemaScript(script)
		if err != nil {
			t.Fatal(err)
		}
		rl, gl := strings.Split(string(rust), "\n"), strings.Split(goOut, "\n")
		queries += len(rl) - 1
		if len(rl) != len(gl) {
			t.Fatalf("script %d: %d Rust lines, %d Go lines", i, len(rl), len(gl))
		}
		var qs []string
		for _, l := range strings.Split(script, "\n") {
			if strings.HasPrefix(l, "q ") {
				qs = append(qs, l)
			}
		}
		for j := range rl {
			if rl[j] != gl[j] {
				differ++
				if differ <= 10 {
					t.Errorf("script %d (seed %d) %q:\n  rust %q\n  go   %q", i, seed*1_000_003+uint64(i), qs[j], rl[j], gl[j])
				}
			}
		}
	}
	t.Logf("%d scripts, %d queries, %d differ", n, queries, differ)
}
