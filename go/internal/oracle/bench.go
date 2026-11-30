package oracle

import (
	"fmt"
	"os"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/agatan/ktrs/go/internal/syntax"
)

// BenchResult is one single-threaded timing of a pass over a corpus, in the units of
// `ktrs-oracle bench`: per iteration (one pass over every file).
type BenchResult struct {
	Files, Bytes, Tokens int
	Iterations           int
	NsPerIter            int64
	BytesPerIter         uint64
	AllocsPerIter        uint64
	// Check is the checksum some benchmarks print after the measures (0 when absent).
	Check int
}

// MBPerSec is the throughput in source megabytes (10^6 bytes) per second.
func (r BenchResult) MBPerSec() float64 {
	return float64(r.Bytes) / (float64(r.NsPerIter) / 1e9) / 1e6
}

// RustBench runs `ktrs-oracle bench <what>`.
func RustBench(oracle, what string, files []string, iters int) (BenchResult, error) {
	list, err := os.CreateTemp("", "ktrs-oracle-bench-*.txt")
	if err != nil {
		return BenchResult{}, err
	}
	defer os.Remove(list.Name())
	if _, err := list.WriteString(strings.Join(files, "\n") + "\n"); err != nil {
		list.Close()
		return BenchResult{}, err
	}
	if err := list.Close(); err != nil {
		return BenchResult{}, err
	}
	out, err := run(oracle, "bench", what, list.Name(), strconv.Itoa(iters))
	if err != nil {
		return BenchResult{}, err
	}
	var r BenchResult
	dst := []any{&r.Files, &r.Bytes, &r.Tokens, &r.Iterations, &r.NsPerIter, &r.BytesPerIter, &r.AllocsPerIter}
	if len(strings.Fields(string(out))) > len(dst) {
		dst = append(dst, &r.Check)
	}
	if _, err := fmt.Sscan(string(out), dst...); err != nil {
		return BenchResult{}, fmt.Errorf("ktrs-oracle bench output %q: %w", out, err)
	}
	return r, nil
}

// LexMode selects how the Go lexer is driven.
type LexMode int

const (
	// LexFresh allocates new token arrays per file, like the Rust `tokenize`.
	LexFresh LexMode = iota
	// LexReuse keeps one Lexer and its buffers for all files (the Go port's intended use).
	LexReuse
)

// GoLexBench mirrors `ktrs-oracle bench lex`: sources in memory, one warm-up pass, then iters
// timed passes; allocations are counted with runtime.MemStats around the timed passes.
func GoLexBench(files []string, iters int, mode LexMode) (BenchResult, error) {
	srcs := make([][]byte, len(files))
	r := BenchResult{Files: len(files), Iterations: iters}
	for i, f := range files {
		b, err := os.ReadFile(f)
		if err != nil {
			return BenchResult{}, err
		}
		srcs[i] = b
		r.Bytes += len(b)
	}
	var lx syntax.Lexer
	pass := func() int {
		n := 0
		for _, s := range srcs {
			if mode == LexReuse {
				t, err := lx.Tokenize(s)
				if err != nil {
					panic(err) // the corpus was read from files, far below MaxSourceLen
				}
				n += t.Len()
			} else {
				t, err := syntax.Tokenize(s)
				if err != nil {
					panic(err)
				}
				n += t.Len()
			}
		}
		return n
	}
	r.Tokens = pass() // warm-up
	runtime.GC()
	var m0, m1 runtime.MemStats
	runtime.ReadMemStats(&m0)
	start := time.Now()
	for range iters {
		pass()
	}
	elapsed := time.Since(start)
	runtime.ReadMemStats(&m1)
	r.NsPerIter = elapsed.Nanoseconds() / int64(iters)
	r.BytesPerIter = (m1.TotalAlloc - m0.TotalAlloc) / uint64(iters)
	r.AllocsPerIter = (m1.Mallocs - m0.Mallocs) / uint64(iters)
	return r, nil
}

// GoParseBench mirrors `ktrs-oracle bench parse`. With reuse, one Parser and one Tree serve all
// files (the intended use: one per worker); without, every file gets a new Parser and Tree,
// like the Rust parse_file.
func GoParseBench(files []string, iters int, reuse bool) (BenchResult, error) {
	srcs := make([][]byte, len(files))
	r := BenchResult{Files: len(files), Iterations: iters}
	for i, f := range files {
		b, err := os.ReadFile(f)
		if err != nil {
			return BenchResult{}, err
		}
		srcs[i] = b
		r.Bytes += len(b)
	}
	var p syntax.Parser
	var t syntax.Tree
	pass := func() int {
		n := 0
		for i, s := range srcs {
			entry := syntax.EntryFor(files[i])
			if reuse {
				must(p.ParseInto(&t, s, entry))
				n += t.Len()
			} else {
				var fp syntax.Parser
				ft := new(syntax.Tree)
				must(fp.ParseInto(ft, s, entry))
				n += ft.Len()
			}
		}
		return n
	}
	pass() // warm-up
	runtime.GC()
	var m0, m1 runtime.MemStats
	runtime.ReadMemStats(&m0)
	start := time.Now()
	for range iters {
		pass()
	}
	elapsed := time.Since(start)
	runtime.ReadMemStats(&m1)
	r.NsPerIter = elapsed.Nanoseconds() / int64(iters)
	r.BytesPerIter = (m1.TotalAlloc - m0.TotalAlloc) / uint64(iters)
	r.AllocsPerIter = (m1.Mallocs - m0.Mallocs) / uint64(iters)
	return r, nil
}

// GoParseParallelBench mirrors `ktrs-oracle bench parse-par`: GOMAXPROCS workers take files from
// a shared counter; each worker keeps one Parser and one Tree for all its files.
func GoParseParallelBench(files []string, iters int) (BenchResult, int, error) {
	srcs := make([][]byte, len(files))
	r := BenchResult{Files: len(files), Iterations: iters}
	for i, f := range files {
		b, err := os.ReadFile(f)
		if err != nil {
			return BenchResult{}, 0, err
		}
		srcs[i] = b
		r.Bytes += len(b)
	}
	workers := runtime.GOMAXPROCS(0)
	type worker struct {
		p syntax.Parser
		t syntax.Tree
	}
	ws := make([]worker, workers)
	pass := func() {
		var next atomic.Int64
		var wg sync.WaitGroup
		for w := range ws {
			wg.Go(func() {
				for {
					i := int(next.Add(1) - 1)
					if i >= len(srcs) {
						return
					}
					entry := syntax.EntryFor(files[i])
					must(ws[w].p.ParseInto(&ws[w].t, srcs[i], entry))
				}
			})
		}
		wg.Wait()
	}
	pass() // warm-up
	runtime.GC()
	var m0, m1 runtime.MemStats
	runtime.ReadMemStats(&m0)
	start := time.Now()
	for range iters {
		pass()
	}
	elapsed := time.Since(start)
	runtime.ReadMemStats(&m1)
	r.NsPerIter = elapsed.Nanoseconds() / int64(iters)
	r.BytesPerIter = (m1.TotalAlloc - m0.TotalAlloc) / uint64(iters)
	r.AllocsPerIter = (m1.Mallocs - m0.Mallocs) / uint64(iters)
	return r, workers, nil
}

// must fails a benchmark on a parse error: the corpus parses (TestParserMatchesRust).
func must(err error) {
	if err != nil {
		panic(err)
	}
}

// RustBenchChecksum is the checksum of one `ktrs-oracle bench ast` pass (its last column).
func RustBenchChecksum(oracle string, files []string) (int, error) {
	list, err := os.CreateTemp("", "ktrs-oracle-bench-*.txt")
	if err != nil {
		return 0, err
	}
	defer os.Remove(list.Name())
	if _, err := list.WriteString(strings.Join(files, "\n") + "\n"); err != nil {
		list.Close()
		return 0, err
	}
	if err := list.Close(); err != nil {
		return 0, err
	}
	out, err := run(oracle, "bench", "ast", list.Name(), "1")
	if err != nil {
		return 0, err
	}
	f := strings.Fields(string(out))
	if len(f) != 8 {
		return 0, fmt.Errorf("ktrs-oracle bench ast output %q", out)
	}
	return strconv.Atoi(f[7])
}
