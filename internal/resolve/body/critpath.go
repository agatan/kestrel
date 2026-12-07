package body

import (
	"fmt"
	"io"
	"slices"
	"sync"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/sema"
)

// The critical path of the pipelined body phase (KESTREL_PERF_COUNTERS; the Wave 2 W0 gate): the
// work items of each worker (a file's IMPLICIT_TYPES+BODY_RESOLVE, a file's after), when the
// workers ran out of work, and how long a file took from its resolution to the end of its after.
type critWork struct {
	file       sema.FileId
	resolve    bool
	start, end int64
}

type critPath struct {
	start, end int64
	mu         sync.Mutex
	workers    []*[]critWork
	// claimed: a worker found every file claimed and waited for the implicit types.
	implicitWait atomic.Int64
	// awaitNanos: consumers blocked on a file another worker was resolving (AwaitFile).
	awaitNanos, awaits atomic.Int64
}

var lastCritPath atomic.Pointer[critPath]

// worker registers a worker and returns its work log.
func (c *critPath) worker() *[]critWork {
	c.mu.Lock()
	defer c.mu.Unlock()
	log := new([]critWork)
	c.workers = append(c.workers, log)
	return log
}

// straightLine counts the bodies of resolved files without branches, jumps, smart-cast sources
// or lambdas (the W6 gate: what a DFA-less path could take), by expressions.
var straightBodies, straightExprs, allBodies, allExprs atomic.Int64

func countStraightLine(h *hir.File) {
	for i := range h.Bodies {
		b := &h.Bodies[i]
		if b.Released {
			continue
		}
		allBodies.Add(1)
		allExprs.Add(int64(len(b.Exprs)))
		straight := true
		for j := range b.Exprs {
			switch b.Exprs[j].Kind.(type) {
			case *hir.When, *hir.Try, *hir.While, *hir.DoWhile, *hir.Break, *hir.Continue, *hir.Throw, *hir.TypeOperatorCall, *hir.Equality,
				*hir.BooleanOperator, *hir.Elvis, *hir.SafeCall, *hir.CheckNotNull, *hir.AnonymousFunctionExpr, *hir.AnonymousObjectExpr,
				*hir.Assignment, *hir.AugmentedAssignment, *hir.IncrementDecrement, *hir.IndexedAccessAugmentedAssignment:
				straight = false
			}
			if !straight {
				break
			}
		}
		if straight {
			straightBodies.Add(1)
			straightExprs.Add(int64(len(b.Exprs)))
		}
	}
}

func init() {
	perfcount.RegisterReport(54, "wave 2 gates: body phase critical path", func(w io.Writer, cpuNanos int64) {
		c := lastCritPath.Load()
		if c == nil {
			return
		}
		wall := c.end - c.start
		var busy int64
		perFile := map[sema.FileId][2]int64{} // first start, last end
		var items []int64
		var lastEnds []int64
		tail := c.end - 50e6
		var tailBusy int64
		for _, log := range c.workers {
			ws := *log
			if len(ws) == 0 {
				continue
			}
			var last int64
			for _, it := range ws {
				d := it.end - it.start
				busy += d
				items = append(items, d)
				last = max(last, it.end)
				if it.end > tail {
					tailBusy += it.end - max(it.start, tail)
				}
				r, ok := perFile[it.file]
				if !ok || it.start < r[0] {
					r[0] = it.start
				}
				r[1] = max(r[1], it.end)
				perFile[it.file] = r
			}
			lastEnds = append(lastEnds, last)
		}
		slices.Sort(items)
		slices.Sort(lastEnds)
		var spans []int64
		for _, r := range perFile {
			spans = append(spans, r[1]-r[0])
		}
		slices.Sort(spans)
		q := func(xs []int64, p float64) float64 {
			if len(xs) == 0 {
				return 0
			}
			return float64(xs[int(p*float64(len(xs)-1))]) / 1e6
		}
		n := len(c.workers)
		fmt.Fprintf(w, "  wall %.1f ms, %d workers, busy %.1f ms (utilization %.1f%%)\n", float64(wall)/1e6, n, float64(busy)/1e6,
			perfcount.Pct(busy, wall*int64(n)))
		if len(lastEnds) > 0 {
			fmt.Fprintf(w, "  first worker out of work at %.1f ms, median %.1f ms, last %.1f ms (tail from the first idle worker %.1f ms)\n",
				float64(lastEnds[0]-c.start)/1e6, float64(lastEnds[len(lastEnds)/2]-c.start)/1e6, float64(lastEnds[len(lastEnds)-1]-c.start)/1e6,
				float64(c.end-lastEnds[0])/1e6)
		}
		fmt.Fprintf(w, "  busy workers in the last 50 ms %.1f of %d\n", float64(tailBusy)/50e6, n)
		fmt.Fprintf(w, "  work items %d: median %.2f ms, p95 %.2f ms, p99 %.2f ms, max %.2f ms\n", len(items), q(items, 0.5), q(items, 0.95), q(items, 0.99), q(items, 1))
		fmt.Fprintf(w, "  file span (resolution start to after end) median %.2f ms, p99 %.2f ms, max %.2f ms\n", q(spans, 0.5), q(spans, 0.99), q(spans, 1))
		fmt.Fprintf(w, "  waiting for the implicit types %.1f ms, AwaitFile waits %d for %.1f ms (summed over goroutines)\n",
			float64(c.implicitWait.Load())/1e6, c.awaits.Load(), float64(c.awaitNanos.Load())/1e6)
		fmt.Fprintf(w, "  straight-line bodies %d of %d (%.1f%%), %d of %d expressions (%.1f%%)\n", straightBodies.Load(), allBodies.Load(),
			perfcount.Pct(straightBodies.Load(), allBodies.Load()), straightExprs.Load(), allExprs.Load(), perfcount.Pct(straightExprs.Load(), allExprs.Load()))
	})
}
