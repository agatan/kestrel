package lint

import (
	"os"
	"testing"

	"github.com/agatan/kestrel/internal/syntax"
)

// BenchmarkLintProject lints the files under KESTREL_LINT_BENCH_DIR (one op: all files) with the
// default config (detekt and ktlint); KESTREL_LINT_BENCH_CONFIG is an optional user config.
func BenchmarkLintProject(b *testing.B) {
	dir := os.Getenv("KESTREL_LINT_BENCH_DIR")
	if dir == "" {
		b.Skip("KESTREL_LINT_BENCH_DIR is not set")
	}
	var sources []Source
	for _, f := range CollectFiles([]string{dir}, func(w string) { b.Log(w) }) {
		text, err := os.ReadFile(f)
		if err != nil {
			b.Fatal(err)
		}
		sources = append(sources, Source{Path: f, Text: text})
	}
	userText := ""
	if p := os.Getenv("KESTREL_LINT_BENCH_CONFIG"); p != "" {
		t, err := os.ReadFile(p)
		if err != nil {
			b.Fatal(err)
		}
		userText = string(t)
	}
	user, err := ParseConfig(userText)
	if err != nil {
		b.Fatal(err)
	}
	e, err := NewEngine(Providers(), EffectiveConfig(user, true, Providers()), dir)
	if err != nil {
		b.Fatal(err)
	}
	b.ResetTimer()
	for range b.N {
		if _, err := e.LintFiles(sources); err != nil {
			b.Fatal(err)
		}
	}
}

// BenchmarkParseProject parses the files of BenchmarkLintProject (one op: all files, one
// thread), to separate the parser from the rules.
func BenchmarkParseProject(b *testing.B) {
	dir := os.Getenv("KESTREL_LINT_BENCH_DIR")
	if dir == "" {
		b.Skip("KESTREL_LINT_BENCH_DIR is not set")
	}
	var sources []Source
	for _, f := range CollectFiles([]string{dir}, func(w string) { b.Log(w) }) {
		text, err := os.ReadFile(f)
		if err != nil {
			b.Fatal(err)
		}
		sources = append(sources, Source{Path: f, Text: text})
	}
	var p syntax.Parser
	var tree syntax.Tree
	b.ResetTimer()
	for range b.N {
		for _, s := range sources {
			if err := p.ParseInto(&tree, NormalizeLineSeparators(s.Text), syntax.EntryFor(s.Path)); err != nil {
				b.Fatal(err)
			}
		}
	}
}
