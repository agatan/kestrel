package checkers

import (
	"fmt"
	"io"
	"reflect"
	"runtime"
	"slices"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/perfcount"
)

// Per-checker time (KESTREL_PERF_COUNTERS, sampled 1/64; the Wave 2 W4 gates): by checker
// function, the calls and their time, inclusive of what a checker computes on the way (member
// scopes, supertypes).
var checkerStats sync.Map // uintptr (the function) -> *perfcount.Sampled

// timed runs call (the call of checker f), timing it when sampled.
func timed(f any, call func()) {
	start, sampled := perfcount.SampleStart()
	if !sampled {
		call()
		return
	}
	call()
	end := perfcount.Now()
	pc := reflect.ValueOf(f).Pointer()
	v, ok := checkerStats.Load(pc)
	if !ok {
		v, _ = checkerStats.LoadOrStore(pc, &perfcount.Sampled{})
	}
	v.(*perfcount.Sampled).StopAt(start, end)
}

func init() {
	perfcount.RegisterReport(53, "wave 2 gates: checkers by time (sampled 1/64; inclusive; top 40)", func(w io.Writer, cpuNanos int64) {
		type row struct {
			name         string
			calls, nanos int64
		}
		var rows []row
		var total int64
		checkerStats.Range(func(k, v any) bool {
			st := v.(*perfcount.Sampled)
			name := "?"
			if fn := runtime.FuncForPC(k.(uintptr)); fn != nil {
				name = strings.TrimPrefix(fn.Name(), "github.com/agatan/kestrel/internal/resolve/checkers.")
			}
			rows = append(rows, row{name, st.Calls(), st.Nanos()})
			total += st.Nanos()
			return true
		})
		slices.SortFunc(rows, func(a, b row) int { return int(b.nanos - a.nanos) })
		fmt.Fprintf(w, "  all checkers %.1f ms (%.1f%% of CPU)\n", float64(total)/1e6, perfcount.Pct(total, cpuNanos))
		for i, r := range rows {
			if i == 40 {
				break
			}
			fmt.Fprintf(w, "  %-60s %9d calls %8.1f ms (%4.1f%%)\n", r.name, r.calls, float64(r.nanos)/1e6, perfcount.Pct(r.nanos, cpuNanos))
		}
	})
}
