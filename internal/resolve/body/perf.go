package body

import (
	"fmt"
	"io"
	"sync/atomic"
	"time"

	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/resolve/calls"
)

// Counters of the body phase (KESTREL_PERF_COUNTERS).
var (
	// publishRace: body resolutions published or dropped because another goroutine published
	// the same body first.
	publishRace = perfcount.NewRace("body.Publish")
	// privateBodies counts the private body copies resolved (WithPrivateBody), transformers the
	// file transformers created (one per file task plus one per on-demand declaration):
	// together they bound the regions a per-body or per-transformer region allocator would
	// consume in a run.
	privateBodies = perfcount.NewCounter("body.privateBodies")
	transformers  = perfcount.NewCounter("body.transformers")
	// bodyNesting is the deepest nesting of private bodies on one transformer.
	bodyNesting perfcount.Max
)

// regionIdLimit is the number of region ids of the planned 15-bit local type region layout.
const regionIdLimit = 1<<15 - 1

func init() {
	perfcount.RegisterReport(30, "regions per run (a region per resolved body or per transformer)", func(w io.Writer, cpuNanos int64) {
		bodies, ts := privateBodies.Load(), transformers.Load()
		fmt.Fprintf(w, "  bodies %d (%.1f%% of the %d ids), transformers %d (%.1f%%), bodies+transformers %d (%.1f%%), deepest body nesting %d\n",
			bodies, perfcount.Pct(bodies, regionIdLimit), regionIdLimit, ts, perfcount.Pct(ts, regionIdLimit),
			bodies+ts, perfcount.Pct(bodies+ts, regionIdLimit), bodyNesting.Load())
	})
}

// tier0Calls and tier0Nanos are the regular function calls and the time of their resolution and
// completion (inclusive of lambdas analyzed in the completion), by the first condition of the
// direct call path they fail (calls.Tier0Eligible: none).
var tier0Calls, tier0Nanos [calls.Tier0Reasons]atomic.Int64

func recordTier0(r calls.Tier0Reason, start int64) {
	tier0Calls[r].Add(1)
	tier0Nanos[r].Add(time.Now().UnixNano() - start)
}

func init() {
	perfcount.RegisterReport(40, "direct call path (stage 4B) candidates: regular function calls by first failed condition", func(w io.Writer, cpuNanos int64) {
		var n, ns int64
		for i := range tier0Calls {
			n += tier0Calls[i].Load()
			ns += tier0Nanos[i].Load()
		}
		fmt.Fprintf(w, "  calls %d, resolve+complete %.1f ms (inclusive)\n", n, float64(ns)/1e6)
		for i := range tier0Calls {
			c, t := tier0Calls[i].Load(), tier0Nanos[i].Load()
			fmt.Fprintf(w, "  %-26s %9d (%5.1f%%)  %8.1f ms (%5.1f%%)\n", calls.Tier0Reason(i), c, perfcount.Pct(c, n), float64(t)/1e6, perfcount.Pct(t, ns))
		}
		e := tier0Nanos[calls.Tier0Eligible].Load()
		fmt.Fprintf(w, "  eligible calls' resolve+complete time: %.2f%% of the process CPU (the bound of what the path can save)\n", perfcount.Pct(e, cpuNanos))
	})
}
