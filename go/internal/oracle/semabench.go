package oracle

import (
	"fmt"
	"runtime"
	"strconv"
	"strings"
	"time"
)

// SemaBenchResult is one timing of `bench sema`: every pass runs all scripts (environment,
// type construction and queries).
type SemaBenchResult struct {
	Scripts, Queries, Iterations int
	NsPerIter                    int64
	BytesPerIter, AllocsPerIter  uint64
}

// RustSemaBench runs `ktrs-oracle bench sema <iters> <files>...`.
func RustSemaBench(oracle string, files []string, iters int) (SemaBenchResult, error) {
	out, err := run(oracle, append([]string{"bench", "sema", strconv.Itoa(iters)}, files...)...)
	if err != nil {
		return SemaBenchResult{}, err
	}
	var r SemaBenchResult
	if _, err := fmt.Sscan(string(out), &r.Scripts, &r.Queries, &r.Iterations, &r.NsPerIter, &r.BytesPerIter, &r.AllocsPerIter); err != nil {
		return SemaBenchResult{}, fmt.Errorf("ktrs-oracle bench sema output %q: %w", out, err)
	}
	return r, nil
}

// GoSemaBench mirrors `ktrs-oracle bench sema`: one warm-up pass, then iters timed passes.
func GoSemaBench(scripts []string, iters int) (SemaBenchResult, error) {
	r := SemaBenchResult{Scripts: len(scripts), Iterations: iters}
	for _, s := range scripts {
		out, err := RunSemaScript(s)
		if err != nil {
			return r, err
		}
		r.Queries += strings.Count(out, "\n")
	}
	runtime.GC()
	var m0, m1 runtime.MemStats
	runtime.ReadMemStats(&m0)
	start := time.Now()
	for range iters {
		for _, s := range scripts {
			if _, err := RunSemaScript(s); err != nil {
				return r, err
			}
		}
	}
	elapsed := time.Since(start)
	runtime.ReadMemStats(&m1)
	r.NsPerIter = elapsed.Nanoseconds() / int64(iters)
	r.BytesPerIter = (m1.TotalAlloc - m0.TotalAlloc) / uint64(iters)
	r.AllocsPerIter = (m1.Mallocs - m0.Mallocs) / uint64(iters)
	return r, nil
}
