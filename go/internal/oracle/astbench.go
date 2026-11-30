package oracle

import (
	"fmt"
	"os"
	"runtime"
	"time"

	"github.com/agatan/ktrs/go/internal/syntax"
	"github.com/agatan/ktrs/go/internal/syntax/ast"
)

// ASTWalk is the accessor mix of `ktrs-oracle bench ast` (ast_walk in
// crates/ktrs_oracle/src/main.rs): per node, what a lint rule typically asks. It returns the
// same checksum as the Rust walk.
func ASTWalk(t *syntax.Tree) int {
	sink := 0
	low := func(n syntax.NodeID, mask int) int { return int(n) & mask }
	for i := 0; i < t.Len(); i++ {
		n := syntax.NodeID(i)
		if f, ok := ast.AsKtNamedFunction(t, n); ok {
			if name, ok := f.Name(t); ok {
				sink += len(name)
			}
			sink += f.ValueParameters(t).Count()
			if b, ok := f.BodyExpression(t); ok {
				sink += low(syntax.NodeID(b), 7)
			}
			if k, ok := f.VisibilityModifierType(t); ok {
				sink += int(k)
			}
		} else if c, ok := ast.AsKtCallExpression(t, n); ok {
			if e, ok := c.CalleeExpression(t); ok {
				sink += low(syntax.NodeID(e), 7)
			}
			sink += c.ValueArguments(t).Count()
		} else if c, ok := ast.AsKtClassOrObject(t, n); ok {
			if name, ok := c.Name(t); ok {
				sink += len(name)
			}
			sink += c.Declarations(t).Count()
			sink += c.SuperTypeListEntries(t).Count()
		} else if p, ok := ast.AsKtProperty(t, n); ok {
			if name, ok := p.Name(t); ok {
				sink += len(name)
			}
			if _, ok := p.TypeReference(t); ok {
				sink++
			}
			if _, ok := p.Initializer(t); ok {
				sink++
			}
			if p.IsLocal(t) {
				sink++
			}
		} else if b, ok := ast.AsKtBinaryExpression(t, n); ok {
			if _, ok := b.Left(t); ok {
				sink++
			}
			if _, ok := b.Right(t); ok {
				sink++
			}
			if k, ok := b.OperationToken(t); ok {
				sink += int(k)
			}
		} else if r, ok := ast.AsKtSimpleNameExpression(t, n); ok {
			sink += len(r.ReferencedName(t))
		}
		if k := t.Kind(n); k.IsToken() && !k.IsTrivia() {
			if l, ok := t.NextCodeLeaf(n); ok {
				sink += low(l, 3)
			}
			if _, ok := t.NextCodeSibling(n); ok {
				sink++
			}
		}
	}
	return sink
}

// ParsedCorpus parses the files once (kotlinc semantics) for the AST benchmarks.
func ParsedCorpus(files []string, rustCompat bool) ([]*syntax.Tree, int, int, error) {
	trees := make([]*syntax.Tree, len(files))
	var p syntax.Parser
	p.RustOracleCompat = rustCompat
	bytes, nodes := 0, 0
	for i, f := range files {
		src, err := os.ReadFile(f)
		if err != nil {
			return nil, 0, 0, err
		}
		trees[i] = new(syntax.Tree)
		if err := p.ParseInto(trees[i], src, syntax.EntryFor(f)); err != nil {
			return nil, 0, 0, fmt.Errorf("%s: %w", f, err)
		}
		bytes += len(src)
		nodes += trees[i].Len()
	}
	return trees, bytes, nodes, nil
}

// GoASTBench mirrors `ktrs-oracle bench ast`; Tokens holds the node count and the checksum is
// returned to be compared with Rust's.
func GoASTBench(files []string, iters int) (BenchResult, int, error) {
	trees, bytes, nodes, err := ParsedCorpus(files, true)
	if err != nil {
		return BenchResult{}, 0, err
	}
	pass := func() int {
		s := 0
		for _, t := range trees {
			s += ASTWalk(t)
		}
		return s
	}
	check := pass()
	runtime.GC()
	var m0, m1 runtime.MemStats
	runtime.ReadMemStats(&m0)
	start := time.Now()
	for range iters {
		pass()
	}
	elapsed := time.Since(start)
	runtime.ReadMemStats(&m1)
	return BenchResult{Files: len(files), Bytes: bytes, Tokens: nodes, Iterations: iters,
		NsPerIter: elapsed.Nanoseconds() / int64(iters), BytesPerIter: (m1.TotalAlloc - m0.TotalAlloc) / uint64(iters),
		AllocsPerIter: (m1.Mallocs - m0.Mallocs) / uint64(iters)}, check, nil
}
