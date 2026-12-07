// Package perfcount holds the measurement counters of a run (KESTREL_PERF_COUNTERS=1): how much
// work concurrent caches discard when goroutines race to build the same value, how the type
// table splits into inference-only and lasting types, how many body resolutions a run makes,
// which Java classes only the import checks touch, and how many calls a direct call path could
// take. They decide which of the planned optimizations are worth building (they measure, they
// change nothing).
//
// Disabled (the default), every hook is one load of a bool that never changes after start-up:
// call sites test On before doing any work.
package perfcount

import (
	"fmt"
	"io"
	"math/rand/v2"
	"os"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

// On reports whether the counters are collected (KESTREL_PERF_COUNTERS set and not "0"). It is
// fixed at start-up.
var On = enabled(os.Getenv("KESTREL_PERF_COUNTERS"))

func enabled(v string) bool { return v != "" && v != "0" }

// Now is the start of a timed section (zero when the counters are off). It inlines into a test
// of On; the clock is read only when the counters are on.
func Now() int64 {
	if On {
		return now()
	}
	return 0
}

func now() int64 { return time.Now().UnixNano() }

// Race counts the builds of a build-then-publish cache (the first publication wins, the
// other builders' values are dropped): builds, those lost, and the inclusive time of each.
type Race struct {
	name                  string
	builds, lost          atomic.Int64
	buildNanos, lostNanos atomic.Int64
}

var (
	mu      sync.Mutex
	races   []*Race
	reports []report
)

type report struct {
	order int
	name  string
	write func(w io.Writer, cpuNanos int64)
}

// NewRace registers a race counter (at package initialization).
func NewRace(name string) *Race {
	r := &Race{name: name}
	mu.Lock()
	races = append(races, r)
	mu.Unlock()
	return r
}

// Build records one build that started at start (Now) and whose value was dropped when lost.
func (r *Race) Build(start int64, lost bool) {
	d := time.Now().UnixNano() - start
	r.builds.Add(1)
	r.buildNanos.Add(d)
	if lost {
		r.lost.Add(1)
		r.lostNanos.Add(d)
	}
}

// Counter is a named event count.
type Counter struct {
	name string
	n    atomic.Int64
}

var counters []*Counter

// NewCounter registers a counter (at package initialization).
func NewCounter(name string) *Counter {
	c := &Counter{name: name}
	mu.Lock()
	counters = append(counters, c)
	mu.Unlock()
	return c
}

func (c *Counter) Add(n int64) { c.n.Add(n) }
func (c *Counter) Load() int64 { return c.n.Load() }

// Max is a running maximum.
type Max struct{ v atomic.Int64 }

func (m *Max) Observe(v int64) {
	for {
		cur := m.v.Load()
		if v <= cur || m.v.CompareAndSwap(cur, v) {
			return
		}
	}
}

func (m *Max) Load() int64 { return m.v.Load() }

// RegisterReport adds a section to the report; sections are written in order, then by name.
func RegisterReport(order int, name string, write func(w io.Writer, cpuNanos int64)) {
	mu.Lock()
	reports = append(reports, report{order, name, write})
	mu.Unlock()
}

// Write writes every counter and report section (call it once, at the end of the run).
func Write(w io.Writer, cpuNanos int64) {
	mu.Lock()
	defer mu.Unlock()
	fmt.Fprintf(w, "perfcounters: process CPU %.3f s\n", float64(cpuNanos)/1e9)
	rs := slices.Clone(races)
	slices.SortFunc(rs, func(a, b *Race) int { return strings.Compare(a.name, b.name) })
	fmt.Fprintf(w, "perfcounters: races (build-then-publish caches; times are inclusive of nested builds)\n")
	for _, r := range rs {
		b, l := r.builds.Load(), r.lost.Load()
		if b == 0 {
			continue
		}
		fmt.Fprintf(w, "  %-28s builds %9d  lost %7d (%5.2f%%)  build %8.1f ms  lost %7.1f ms (%5.2f%% of CPU)\n",
			r.name, b, l, pct(l, b), float64(r.buildNanos.Load())/1e6, float64(r.lostNanos.Load())/1e6, pct(r.lostNanos.Load(), cpuNanos))
	}
	cs := slices.Clone(counters)
	slices.SortFunc(cs, func(a, b *Counter) int { return strings.Compare(a.name, b.name) })
	fmt.Fprintf(w, "perfcounters: counts\n")
	for _, c := range cs {
		fmt.Fprintf(w, "  %-40s %12d\n", c.name, c.n.Load())
	}
	ss := slices.Clone(reports)
	slices.SortStableFunc(ss, func(a, b report) int {
		if a.order != b.order {
			return a.order - b.order
		}
		return strings.Compare(a.name, b.name)
	})
	for _, s := range ss {
		fmt.Fprintf(w, "perfcounters: %s\n", s.name)
		s.write(w, cpuNanos)
	}
}

func pct(a, b int64) float64 {
	if b == 0 {
		return 0
	}
	return 100 * float64(a) / float64(b)
}

// Pct is a percentage of b (0 for b == 0).
func Pct(a, b int64) float64 { return pct(a, b) }

// Phase is the name of the run phase that is running, for counters that attribute work to the
// phase that first asked for it (phases are separated by barriers).
var phase atomic.Pointer[string]

// SetPhase marks the start of a phase ("" when none).
func SetPhase(name string) {
	if On {
		phase.Store(&name)
	}
}

// CurrentPhase is the phase SetPhase marked last ("" when none).
func CurrentPhase() string {
	if p := phase.Load(); p != nil {
		return *p
	}
	return ""
}

// Sampled is a call count and time measured on a random 1/64 of the calls and scaled up: for
// functions called millions of times, where timing every call would distort what it measures.
type Sampled struct{ calls, nanos atomic.Int64 }

const sampleRate = 64

// Start begins a call: ok when this call is sampled (then pass start to Stop).
func (s *Sampled) Start() (start int64, ok bool) { return SampleStart() }

// SampleStart is Start for a Sampled chosen after the call.
func SampleStart() (start int64, ok bool) {
	if !On || rand.Uint32()%sampleRate != 0 {
		return 0, false
	}
	return Now(), true
}

// Stop ends a sampled call started at start (the clock reads' own time taken off).
func (s *Sampled) Stop(start int64) { s.StopAt(start, Now()) }

// StopAt is Stop with the end read before (work done after it is not counted).
func (s *Sampled) StopAt(start, end int64) {
	s.calls.Add(sampleRate)
	s.nanos.Add(sampleRate * max(end-start-clockOverhead(), 0))
}

var clockOverheadOnce = sync.OnceValue(func() int64 {
	// The median of back-to-back clock reads.
	d := make([]int64, 1001)
	for i := range d {
		a := now()
		d[i] = now() - a
	}
	slices.Sort(d)
	return d[len(d)/2]
})

func clockOverhead() int64 { return clockOverheadOnce() }

// Calls and Nanos are the estimated totals.
func (s *Sampled) Calls() int64 { return s.calls.Load() }
func (s *Sampled) Nanos() int64 { return s.nanos.Load() }
