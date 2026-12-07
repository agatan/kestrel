package resolver

import (
	"fmt"
	"io"
	"math/rand/v2"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/perfcount"
)

// The ExpandTypeAlias calls on class types (KESTREL_PERF_COUNTERS, counted on 1/64 of the calls):
// by what the session's alias bits knew (aliasbits.go).
var aliasLookups [3]atomic.Int64

func countAliasLookup(state uint64) {
	if rand.Uint32()%64 == 0 {
		aliasLookups[state].Add(64)
	}
}

func init() {
	perfcount.RegisterReport(52, "wave 2 gates: type alias lookups (sampled 1/64)", func(w io.Writer, cpuNanos int64) {
		unknown, not, is := aliasLookups[aliasUnknown].Load(), aliasLookups[aliasNot].Load(), aliasLookups[aliasIs].Load()
		all := unknown + not + is
		fmt.Fprintf(w, "  ExpandTypeAlias on class types ~%d: answered by the alias bits %.2f%%, first lookups %.2f%%, aliases %.3f%%\n", all,
			perfcount.Pct(not+is, all), perfcount.Pct(unknown, all), perfcount.Pct(is, all))
	})
}
