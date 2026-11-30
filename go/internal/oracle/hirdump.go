package oracle

// HIR dumps: the Go side of `ktrs-oracle hir` (ktrs_hir_builder::hir_dump_with_sources).

import (
	"bytes"
	"runtime"
	"time"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/hir/rawbuilder"
	"github.com/agatan/ktrs/go/internal/sema"
	"github.com/agatan/ktrs/go/internal/syntax"
)

// HIRDumper builds the raw HIR of a file and dumps it with sources.
func HIRDumper() Dumper {
	var p syntax.Parser
	p.RustOracleCompat = true
	return func(path string, src, buf []byte) ([]byte, int, error) {
		var t syntax.Tree
		if err := p.ParseInto(&t, src, syntax.EntryFor(path)); err != nil {
			return buf, 0, err
		}
		f := rawbuilder.BuildFile(&t, sema.FileIdOf(0))
		out := append(buf[:0], rawbuilder.DumpWithSources(f, &t)...)
		return out, bytes.Count(out, []byte{'\n'}), nil
	}
}

// CompareHIR compares the raw HIR dumps.
func CompareHIR(oracle string, files []string) ([]Mismatch, error) {
	return Compare(oracle, "hir", files, HIRDumper())
}

// HIRNodes counts the nodes of a raw HIR file (all arenas), the checksum of `bench hir`.
func HIRNodes(f *hir.File) int {
	n := len(f.Arena.Exprs) + len(f.Arena.Decls) + len(f.Arena.TypeRefs)
	for i := range f.Bodies {
		n += len(f.Bodies[i].Exprs) + len(f.Bodies[i].Decls) + len(f.Bodies[i].TypeRefs)
	}
	return n
}

// GoHIRBench mirrors `ktrs-oracle bench hir`: the raw HIR of every pre-parsed file per pass.
func GoHIRBench(files []string, iters int) (BenchResult, int, error) {
	trees, bytes, nodes, err := ParsedCorpus(files, true)
	if err != nil {
		return BenchResult{}, 0, err
	}
	pass := func() int {
		s := 0
		for _, t := range trees {
			s += HIRNodes(rawbuilder.BuildFile(t, sema.FileIdOf(0)))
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
