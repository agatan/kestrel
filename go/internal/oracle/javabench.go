package oracle

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"time"

	"github.com/agatan/ktrs/go/internal/sema"
)

// JavaBenchResult is one timing of `bench java`: every pass builds the listed classes in a
// fresh session. ColdNs is the first pass (headers and shared binary models built, roots
// opened); later passes reuse the process-wide caches, as sessions of one process do.
type JavaBenchResult struct {
	Classes, Found, Iterations int
	// Errors are the classes whose build failed (Go only; both sides count them as not found).
	Errors                      int
	NsPerIter                   int64
	BytesPerIter, AllocsPerIter uint64
	ColdNs                      int64
}

func writeLines(dir, name string, lines []string) (string, error) {
	p := filepath.Join(dir, name)
	return p, os.WriteFile(p, []byte(strings.Join(lines, "\n")+"\n"), 0o644)
}

// RustJavaBench runs `ktrs-oracle bench java <iters> <classpath> <ids> [<sources>]`.
func RustJavaBench(oracle, dir string, roots, sources, ids []string, iters int) (JavaBenchResult, error) {
	cp, err := writeLines(dir, "bench-classpath.txt", roots)
	if err != nil {
		return JavaBenchResult{}, err
	}
	idf, err := writeLines(dir, "bench-ids.txt", ids)
	if err != nil {
		return JavaBenchResult{}, err
	}
	args := []string{"bench", "java", strconv.Itoa(iters), cp, idf}
	if len(sources) > 0 {
		sf, err := writeLines(dir, "bench-sources.txt", sources)
		if err != nil {
			return JavaBenchResult{}, err
		}
		args = append(args, sf)
	}
	out, err := run(oracle, args...)
	if err != nil {
		return JavaBenchResult{}, err
	}
	var r JavaBenchResult
	if _, err := fmt.Sscan(string(out), &r.Classes, &r.Found, &r.Iterations, &r.NsPerIter, &r.BytesPerIter, &r.AllocsPerIter, &r.ColdNs); err != nil {
		return r, fmt.Errorf("ktrs-oracle bench java output %q: %w", out, err)
	}
	return r, nil
}

// javaBuildAll builds every listed class in a fresh session: the numbers found and failed.
func javaBuildAll(roots, sources []string, ids []sema.ClassId) (found, failed int) {
	s := JavaSession(roots, sources)
	for _, id := range ids {
		c, err := s.FindClass(id)
		switch {
		case err != nil:
			failed++
		case c != nil:
			found++
		}
	}
	return found, failed
}

// GoJavaBench mirrors `ktrs-oracle bench java`.
func GoJavaBench(roots, sources, ids []string, iters int) (JavaBenchResult, error) {
	r := JavaBenchResult{Classes: len(ids), Iterations: iters}
	cold := time.Now()
	cids := make([]sema.ClassId, len(ids))
	for i, id := range ids {
		cids[i] = sema.ParseClassId(id)
	}
	r.Found, r.Errors = javaBuildAll(roots, sources, cids)
	r.ColdNs = time.Since(cold).Nanoseconds()
	runtime.GC()
	var m0, m1 runtime.MemStats
	runtime.ReadMemStats(&m0)
	start := time.Now()
	for range iters {
		javaBuildAll(roots, sources, cids)
	}
	elapsed := time.Since(start)
	runtime.ReadMemStats(&m1)
	r.NsPerIter = elapsed.Nanoseconds() / int64(iters)
	r.BytesPerIter = (m1.TotalAlloc - m0.TotalAlloc) / uint64(iters)
	r.AllocsPerIter = (m1.Mallocs - m0.Mallocs) / uint64(iters)
	return r, nil
}
