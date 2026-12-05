package resolver

import (
	"fmt"
	"io"
	"sync/atomic"

	"github.com/agatan/ktrs/internal/perfcount"
)

// The type alias lookups of ExpandTypeAlias for class types (KTRS_PERF_COUNTERS, sampled 1/64;
// the Wave 2 W1b gate): lookups, those finding an alias, and the time of those finding none
// (what a per-session "not an alias" bit set could skip).
var (
	aliasLookups, aliasHits atomic.Int64
	aliasLookupTime         perfcount.Sampled
)

func init() {
	perfcount.RegisterReport(52, "wave 2 gates: type alias lookups (sampled 1/64)", func(w io.Writer, cpuNanos int64) {
		fmt.Fprintf(w, "  ExpandTypeAlias lookups ~%d, aliases ~%d (%.2f%%), non-alias lookups %.1f ms (%.1f%% of CPU)\n", aliasLookups.Load(),
			aliasHits.Load(), perfcount.Pct(aliasHits.Load(), aliasLookups.Load()), float64(aliasLookupTime.Nanos())/1e6,
			perfcount.Pct(aliasLookupTime.Nanos(), cpuNanos))
	})
}
