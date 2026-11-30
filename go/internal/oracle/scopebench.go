package oracle

// Rust vs Go timing of the Java facade (`ktrs-oracle bench java-symbols`) and of the member
// scopes (`ktrs-oracle bench member-scopes`): fresh sessions per pass, single-threaded.

import (
	"fmt"
	"runtime"
	"strconv"
	"strings"
	"time"

	"github.com/agatan/ktrs/go/internal/resolve/firjava"
	"github.com/agatan/ktrs/go/internal/sema"
)

// RustSessionBench runs `ktrs-oracle bench <what> <iters> <classpath> <queries>` (what: java-symbols
// or member-scopes).
func RustSessionBench(oracle, dir, what string, roots, queries []string, iters int) (LibraryBenchResult, error) {
	cp, err := writeLines(dir, "bench-"+what+"-classpath.txt", roots)
	if err != nil {
		return LibraryBenchResult{}, err
	}
	qf, err := writeLines(dir, "bench-"+what+"-queries.txt", queries)
	if err != nil {
		return LibraryBenchResult{}, err
	}
	out, err := run(oracle, "bench", what, strconv.Itoa(iters), cp, qf)
	if err != nil {
		return LibraryBenchResult{}, err
	}
	var r LibraryBenchResult
	if _, err := fmt.Sscan(string(out), &r.Queries, &r.Found, &r.Iterations, &r.NsPerIter, &r.BytesPerIter, &r.AllocsPerIter, &r.ColdNs); err != nil {
		return r, fmt.Errorf("ktrs-oracle bench %s output %q: %w", what, out, err)
	}
	return r, nil
}

// JavaSymbolLoadAll loads every queried Java class with its members enhanced; the number of
// classes found (the Go form of java_load_all).
func JavaSymbolLoadAll(roots, queries []string) int {
	p := NewJavaSymbolProviders(roots)
	found := 0
	for _, q := range queries {
		id, ok := strings.CutPrefix(q, "class ")
		if !ok {
			continue
		}
		c, ok := p.classLike(sema.ParseClassId(id))
		if !ok {
			continue
		}
		found++
		if firjava.JavaClassInfo(c) == nil {
			continue
		}
		firjava.EnsureMembers(c)
		m, ok := c.Data().Members.Get()
		if !ok {
			continue
		}
		for _, s := range m.Constructors {
			p.Storage.Enhanced(s, nil)
		}
		for _, l := range m.Callables {
			for _, s := range l {
				p.Storage.Enhanced(s, nil)
			}
		}
		for _, l := range m.StaticCallables {
			for _, s := range l {
				p.Storage.Enhanced(s, nil)
			}
		}
	}
	return found
}

// GoSessionBench times load like the Rust benches: one cold pass, then iters warm passes.
func GoSessionBench(load func(roots, queries []string) int, roots, queries []string, iters int) LibraryBenchResult {
	r := LibraryBenchResult{Queries: len(queries), Iterations: iters}
	cold := time.Now()
	r.Found = load(roots, queries)
	r.ColdNs = time.Since(cold).Nanoseconds()
	runtime.GC()
	var m0, m1 runtime.MemStats
	runtime.ReadMemStats(&m0)
	start := time.Now()
	for range iters {
		load(roots, queries)
	}
	elapsed := time.Since(start)
	runtime.ReadMemStats(&m1)
	r.NsPerIter = elapsed.Nanoseconds() / int64(iters)
	r.BytesPerIter = (m1.TotalAlloc - m0.TotalAlloc) / uint64(iters)
	r.AllocsPerIter = (m1.Mallocs - m0.Mallocs) / uint64(iters)
	return r
}
