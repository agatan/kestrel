package calls

import (
	"fmt"
	"io"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/perfcount"
)

// Counters of the Wave 2 gates (KESTREL_PERF_COUNTERS; docs/GO_REWRITE.md, "Wave 2, W0"): calls
// and time sampled on 1/64 of the calls (perfcount.Sampled). Times are inclusive of nested
// resolutions (an implicit type resolved on demand), so they bound the gain from above.
var (
	// Every tower resolution (RunResolver), and the invoke receiver tasks within (the tasks
	// looking for a variable or object named as the called function, whose invoke is called).
	towerTime, invokeTime    perfcount.Sampled
	invokeTasks, invokeEmpty atomic.Int64
	// isHiddenForThisCallSite: walks of the overridden members, and the walks finding a hidden
	// or deprecated-hidden member (exact).
	hiddenWalkTime                perfcount.Sampled
	hiddenWalks, hiddenWalksFound atomic.Int64
	// The subtype checks of shouldSkipCandidateWithInconsistentExtensionReceiver and
	// certainArgumentMismatch.
	skipCheckTime, mismatchTime perfcount.Sampled
)

func init() {
	perfcount.RegisterReport(50, "wave 2 gates: calls (sampled 1/64; times inclusive)", func(w io.Writer, cpuNanos int64) {
		row := func(name string, s *perfcount.Sampled) {
			fmt.Fprintf(w, "  %-34s ~%10d calls %8.1f ms (%4.1f%% of CPU)\n", name, s.Calls(), float64(s.Nanos())/1e6, perfcount.Pct(s.Nanos(), cpuNanos))
		}
		row("tower resolutions", &towerTime)
		row("invoke receiver task runs", &invokeTime)
		fmt.Fprintf(w, "  invoke receiver tasks %d, finding nothing %d (%.2f%%)\n", invokeTasks.Load(), invokeEmpty.Load(),
			perfcount.Pct(invokeEmpty.Load(), invokeTasks.Load()))
		row("isHidden overridden walks", &hiddenWalkTime)
		fmt.Fprintf(w, "  isHidden overridden walks %d, finding a hidden member %d\n", hiddenWalks.Load(), hiddenWalksFound.Load())
		row("shouldSkip subtype checks", &skipCheckTime)
		row("certainArgumentMismatch", &mismatchTime)
	})
}
