package oracle

import (
	"os"
	"testing"

	"github.com/agatan/ktrs/go/internal/syntax"
)

func loadCorpus(b *testing.B) [][]byte {
	repo, err := RepoRoot()
	if err != nil {
		b.Fatal(err)
	}
	roots := DefaultRoots(repo)
	if env := os.Getenv("KTRS_DIFF_CORPUS"); env != "" {
		roots = []string{env}
	}
	c, err := Collect(roots...)
	if err != nil {
		b.Fatal(err)
	}
	srcs := make([][]byte, len(c.Files))
	for i, f := range c.Files {
		if srcs[i], err = os.ReadFile(f); err != nil {
			b.Fatal(err)
		}
	}
	return srcs
}

func benchLex(b *testing.B, reuse bool) {
	srcs := loadCorpus(b)
	total := 0
	for _, s := range srcs {
		total += len(s)
	}
	b.SetBytes(int64(total))
	b.ReportAllocs()
	var lx syntax.Lexer
	tokens := 0
	for b.Loop() {
		tokens = 0
		for _, s := range srcs {
			if reuse {
				t := lx.Tokenize(s)
				tokens += t.Len()
			} else {
				t := syntax.Tokenize(s)
				tokens += t.Len()
			}
		}
	}
	b.ReportMetric(float64(tokens), "tokens/op")
}

// One op is one pass over the whole corpus (the vendored corpora, ~15 MB).
func BenchmarkLexCorpusReuse(b *testing.B) { benchLex(b, true) }
func BenchmarkLexCorpusFresh(b *testing.B) { benchLex(b, false) }

func benchParse(b *testing.B, reuse bool) {
	srcs := loadCorpus(b)
	total := 0
	for _, s := range srcs {
		total += len(s)
	}
	b.SetBytes(int64(total))
	b.ReportAllocs()
	var p syntax.Parser
	var t syntax.Tree
	nodes := 0
	for b.Loop() {
		nodes = 0
		for _, s := range srcs {
			if reuse {
				p.ParseInto(&t, s, syntax.EntryFile)
				nodes += t.Len()
			} else {
				nodes += syntax.ParseFile(s).Len()
			}
		}
	}
	b.ReportMetric(float64(nodes), "nodes/op")
}

// One op parses the whole corpus (all as .kt files).
func BenchmarkParseCorpusReuse(b *testing.B) { benchParse(b, true) }
func BenchmarkParseCorpusFresh(b *testing.B) { benchParse(b, false) }
