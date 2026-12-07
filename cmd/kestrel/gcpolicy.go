package main

import (
	"fmt"
	"math"
	"os"
	"runtime"
	"runtime/debug"
	"runtime/metrics"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
)

// The batch GC policy of a run whose user set no GC configuration (GOGC, GOMEMLIMIT). A check is
// a short batch run whose heap mostly grows. GOGC alone trades memory for collections: with
// the default 100 the collector runs about 18-20 times over a heap it mostly keeps, and 400 cut
// the wall time of a cold check by 8-11% (docs/GO_REWRITE.md, "Faster than Rust" part 7), but a
// heap may then grow to 5x its live size between collections, which is the peak RSS. The policy
// keeps the high GOGC and adds a soft memory limit that follows the live heap,
//
//	GOMEMLIMIT = min(maxCap, max(minCap, k × live))
//
// updated after every collection (live: the heap marked live by the last one). Before the heap
// reaches k × live, GOGC decides; past it, the limit makes the collector run earlier. minCap
// keeps small runs on GOGC alone; maxCap is half the available memory (the physical memory, or
// a smaller cgroup limit on Linux), so that a very large heap is collected before it presses the
// machine. The parameters are the Pareto choice of docs/GO_REWRITE.md ("Zero-base plan, P7"):
// the lowest peak RSS with less than 2% more wall time on the three oracle workloads.
type gcPolicy struct {
	gogc   int
	k      float64 // 0: no adaptive limit (maxCap only)
	minCap int64
	maxCap int64
}

// defaultGCPolicy: GOGC 800 with a limit of 3x the live heap, at least 1 GiB. Against GOGC
// 400 with the cap alone (the policy before), 20 interleaved cold rounds: wall +1.2% / +1.6% /
// +1.1%, peak RSS -27% / -18% / -11% (detekt-pilot / Exposed / komga).
var defaultGCPolicy = gcPolicy{gogc: 800, k: 3, minCap: 1 << 30}

// gcLimit is the memory limit for a live heap of live bytes.
func (p gcPolicy) gcLimit(live uint64) int64 {
	if p.k == 0 {
		return p.maxCap
	}
	l := p.minCap
	if f := p.k * float64(live); f > float64(l) {
		l = int64(min(f, math.MaxInt64/2))
	}
	return min(l, p.maxCap)
}

// applyBatchGCPolicy applies the policy unless GOGC or GOMEMLIMIT is set. Without a known,
// plausible memory size nothing changes (a cgroup limit of 0 or a few MiB included). A known
// size below minPolicyMemory (a small container) keeps the default GOGC, which grows the heap
// least, with half the size as the memory limit, so that the heap is collected before the
// kernel's limit is reached.
// KESTREL_GCPOLICY=gogc=<n>,k=<factor>,min=<MiB> overrides the parameters (for measurements;
// k=0: a fixed limit of maxCap).
func applyBatchGCPolicy() error {
	if os.Getenv("GOGC") != "" || os.Getenv("GOMEMLIMIT") != "" {
		return nil
	}
	total, ok := physicalMemory()
	if !ok {
		return nil
	}
	switch memoryPolicy(total) {
	case keepDefaults:
		return nil
	case smallMemory:
		debug.SetMemoryLimit(int64(total / 2))
		return nil
	}
	p := defaultGCPolicy
	if s := os.Getenv("KESTREL_GCPOLICY"); s != "" {
		var err error
		if p, err = parseGCPolicy(s, p); err != nil {
			return fmt.Errorf("KESTREL_GCPOLICY=%q: %w", s, err)
		}
	}
	p.maxCap = int64(total / 2)
	debug.SetGCPercent(p.gogc)
	debug.SetMemoryLimit(p.gcLimit(0))
	if p.k != 0 {
		watchGC(func() { debug.SetMemoryLimit(p.gcLimit(liveHeap())) })
	}
	return nil
}

func parseGCPolicy(s string, p gcPolicy) (gcPolicy, error) {
	for _, f := range strings.Split(s, ",") {
		k, v, ok := strings.Cut(f, "=")
		if !ok {
			return p, fmt.Errorf("%q: want name=value", f)
		}
		switch k {
		case "gogc":
			// The runtime keeps the percentage in an int32: a larger value would wrap negative
			// (a negative GOGC turns the collector off).
			n, err := strconv.ParseInt(v, 10, 32)
			if err != nil || n <= 0 {
				return p, fmt.Errorf("gogc %q: want a positive integer below 2^31", v)
			}
			p.gogc = int(n)
		case "k":
			x, err := strconv.ParseFloat(v, 64)
			if err != nil || x < 0 || (x > 0 && x < 1.1) || math.IsInf(x, 0) || math.IsNaN(x) {
				return p, fmt.Errorf("k %q: want 0 or a factor of at least 1.1", v)
			}
			p.k = x
		case "min":
			n, err := strconv.ParseInt(v, 10, 64)
			if err != nil || n < 0 || n > 1<<30 {
				return p, fmt.Errorf("min %q: want MiB", v)
			}
			p.minCap = n << 20
		default:
			return p, fmt.Errorf("unknown parameter %q", k)
		}
	}
	return p, nil
}

var liveHeapSample = []metrics.Sample{{Name: "/gc/heap/live:bytes"}}

// liveHeap is the heap marked live by the last completed collection.
func liveHeap() uint64 {
	metrics.Read(liveHeapSample)
	if liveHeapSample[0].Value.Kind() != metrics.KindUint64 {
		return 0
	}
	return liveHeapSample[0].Value.Uint64()
}

// peakHeapInuse is the largest HeapInuse seen when a collection ended (KESTREL_MEMSTATS): the
// heap just before it was swept, about the most the runtime held in spans.
var peakHeapInuse atomic.Uint64

var heapInuseSample = []metrics.Sample{{Name: "/memory/classes/heap/objects:bytes"}, {Name: "/memory/classes/heap/unused:bytes"}}

func observeHeapInuse() {
	metrics.Read(heapInuseSample)
	var n uint64
	for _, s := range heapInuseSample {
		if s.Value.Kind() == metrics.KindUint64 {
			n += s.Value.Uint64()
		}
	}
	for {
		old := peakHeapInuse.Load()
		if n <= old || peakHeapInuse.CompareAndSwap(old, n) {
			return
		}
	}
}

// gcWatchers run after every collection (on the finalizer goroutine).
var (
	gcWatchersMu sync.Mutex
	gcWatchers   atomic.Pointer[[]func()]
)

// watchGC runs f after every collection from now on. The first call arms a sentinel whose
// finalizer runs once per cycle and re-arms itself.
func watchGC(f func()) {
	gcWatchersMu.Lock()
	defer gcWatchersMu.Unlock()
	var fs []func()
	if old := gcWatchers.Load(); old != nil {
		fs = append(fs, *old...)
	}
	fs = append(fs, f)
	gcWatchers.Store(&fs)
	if len(fs) == 1 {
		armGCSentinel()
	}
}

type gcSentinel struct{ _ [16]byte }

func armGCSentinel() {
	runtime.SetFinalizer(&gcSentinel{}, func(*gcSentinel) {
		for _, f := range *gcWatchers.Load() {
			f()
		}
		armGCSentinel()
	})
}

// plausibleMemory: a memory size the policy trusts (a misread or absurd value keeps the
// defaults).
func plausibleMemory(total uint64) bool { return total >= minPolicyMemory && total <= maxPolicyMemory }

type memoryPolicyKind int

const (
	keepDefaults memoryPolicyKind = iota // implausible size: no change
	smallMemory                          // default GOGC, limit of half the size
	batchPolicy                          // the batch policy
)

// memoryPolicy is what applyBatchGCPolicy does with a known memory size.
func memoryPolicy(total uint64) memoryPolicyKind {
	switch {
	case total < minKnownMemory || total > maxPolicyMemory:
		return keepDefaults
	case total < minPolicyMemory:
		return smallMemory
	}
	return batchPolicy
}

const (
	minKnownMemory  = 64 << 20  // below, the size is taken for a misread: no change at all
	minPolicyMemory = 512 << 20 // below, the default GOGC is kept, with a limit of half the size
	maxPolicyMemory = 1 << 46   // 64 TiB
)
