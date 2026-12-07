package harness

import (
	"os"
	"testing"

	"github.com/agatan/kestrel/internal/syntax"
)

func loadCorpus(b *testing.B) [][]byte {
	repo, err := RepoRoot()
	if err != nil {
		b.Fatal(err)
	}
	roots := DefaultRoots(repo)
	if env := os.Getenv("KESTREL_DIFF_CORPUS"); env != "" {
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
				t, err := lx.Tokenize(s)
				if err != nil {
					b.Fatal(err)
				}
				tokens += t.Len()
			} else {
				t, err := syntax.Tokenize(s)
				if err != nil {
					b.Fatal(err)
				}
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
				if err := p.ParseInto(&t, s, syntax.EntryFile); err != nil {
					b.Fatal(err)
				}
				nodes += t.Len()
			} else {
				ft, err := syntax.ParseFile(s)
				if err != nil {
					b.Fatal(err)
				}
				nodes += ft.Len()
			}
		}
	}
	b.ReportMetric(float64(nodes), "nodes/op")
}

// One op parses the whole corpus (all as .kt files).
func BenchmarkParseCorpusReuse(b *testing.B) { benchParse(b, true) }
func BenchmarkParseCorpusFresh(b *testing.B) { benchParse(b, false) }

// One op runs the accessor walk of ASTWalk over the pre-parsed corpus.
func BenchmarkASTWalk(b *testing.B) {
	repo, err := RepoRoot()
	if err != nil {
		b.Fatal(err)
	}
	c, err := Collect(DefaultRoots(repo)...)
	if err != nil {
		b.Fatal(err)
	}
	trees, bytes, _, err := ParsedCorpus(c.Files, false)
	if err != nil {
		b.Fatal(err)
	}
	b.SetBytes(int64(bytes))
	b.ReportAllocs()
	for b.Loop() {
		for _, t := range trees {
			ASTWalk(t)
		}
	}
}
