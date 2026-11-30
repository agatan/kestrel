package oracle

import (
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"testing"
)

// typeParamIds are allocation-dependent ids in rendered error types.
var typeParamIds = regexp.MustCompile(`(TypeParamId|TypeVariable|Stub)\(\d+\)`)

// Call-like constraint systems (injection, incorporation, fork points, fixation order, result
// types, errors) completed in FULL mode agree with the Rust ktrs inference on random scripts
// (KTRS_INFER_SCRIPTS scripts per language setting, default 100; KTRS_INFER_SEED), with the
// default features of Kotlin 2.4, 2.3 and 2.2 and with all features (2.1: the pre-rework
// captured type approximation recurses without bound on some systems, in Rust and Go alike).
func TestInferenceMatchesRust(t *testing.T) {
	oracle := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	n, seed := 100, uint64(1)
	if v := os.Getenv("KTRS_INFER_SCRIPTS"); v != "" {
		var err error
		if n, err = strconv.Atoi(v); err != nil {
			t.Fatal(err)
		}
	}
	if v := os.Getenv("KTRS_INFER_SEED"); v != "" {
		var err error
		if seed, err = strconv.ParseUint(v, 10, 64); err != nil {
			t.Fatal(err)
		}
	}
	dir := t.TempDir()
	queries, differ, panics, overflows := 0, 0, 0, 0
	for li, language := range []string{"2.4", "2.3", "2.2", ""} {
		for i := range n {
			s := seed*1_000_003 + uint64(li*n+i)
			script := GenerateInferenceScript(s, 5, 30, language)
			path := filepath.Join(dir, "s.sema")
			if err := os.WriteFile(path, []byte(script), 0o644); err != nil {
				t.Fatal(err)
			}
			rust, err := run(oracle, "sema", path)
			if err != nil && strings.Contains(err.Error(), "has overflowed its stack") {
				// Some generated hierarchies make the type system's intersection / subtyping
				// recurse without bound, in Rust and Go alike (Go cannot recover from a stack
				// overflow, so the script is not run there).
				overflows++
				continue
			}
			if err != nil {
				t.Fatal(err)
			}
			goOut, err := RunSemaScript(script)
			if err != nil {
				t.Fatal(err)
			}
			rl := strings.Split(typeParamIds.ReplaceAllString(string(rust), "$1"), "\n")
			gl := strings.Split(typeParamIds.ReplaceAllString(goOut, "$1"), "\n")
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
				if rl[j] == "panic" {
					panics++
				}
				if rl[j] != gl[j] {
					differ++
					if differ <= 10 {
						t.Errorf("language %q seed %d %q:\n  rust %q\n  go   %q", language, s, qs[j], rl[j], gl[j])
					}
				}
			}
		}
	}
	t.Logf("%d queries (%d Rust panics), %d differ; %d scripts skipped (stack overflow)", queries, panics, differ, overflows)
}

// BenchmarkInference runs 200 generated inference scripts (Kotlin 2.4 features), for
// profiling.
func BenchmarkInference(b *testing.B) {
	scripts := make([]string, 200)
	for i := range scripts {
		scripts[i] = GenerateInferenceScript(1_000_003+uint64(i), 5, 30, "2.4")
	}
	b.ReportAllocs()
	b.ResetTimer()
	for range b.N {
		for _, s := range scripts {
			if _, err := RunSemaScript(s); err != nil {
				b.Fatal(err)
			}
		}
	}
}
