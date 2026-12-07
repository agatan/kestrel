package firjava

import (
	"fmt"
	"io"
	"slices"
	"sync"

	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/sema"
)

// Counters of the Java facade (KESTREL_PERF_COUNTERS): which classes are built, in which phase,
// and whether their members are ever built.
var (
	classRace   = perfcount.NewRace("firjava.getOrBuild")
	membersRace = perfcount.NewRace("firjava.members")
	// classStats: sema.ClassSymbol -> *classStat of the classes published by getOrBuild.
	classStats sync.Map
)

type classStat struct {
	binary bool
	// phase in which the class was first built.
	phase string
	// nanos is the time of the build (the class model and its binary model, inclusive).
	nanos int64
}

func recordClassBuilt(s sema.ClassSymbol, nanos int64) {
	o := s.Data().Origin
	classStats.LoadOrStore(s, &classStat{binary: o.Kind == sema.OriginJava, phase: perfcount.CurrentPhase(), nanos: nanos})
}

func init() {
	perfcount.RegisterReport(20, "java classes (published by the facade; members = declarations built)", func(w io.Writer, cpuNanos int64) {
		type row struct{ classes, withMembers, nanos, unusedNanos int64 }
		byPhase := map[string]*row{}
		var phases []string
		var all row
		classStats.Range(func(k, v any) bool {
			st := v.(*classStat)
			if !st.binary {
				return true
			}
			r := byPhase[st.phase]
			if r == nil {
				r = &row{}
				byPhase[st.phase] = r
				phases = append(phases, st.phase)
			}
			_, members := k.(sema.ClassSymbol).Data().Members.Get()
			r.classes++
			all.classes++
			r.nanos += st.nanos
			all.nanos += st.nanos
			if members {
				r.withMembers++
				all.withMembers++
			} else {
				r.unusedNanos += st.nanos
				all.unusedNanos += st.nanos
			}
			return true
		})
		slices.Sort(phases)
		fmt.Fprintf(w, "  binary classes %d, members built %d (%.1f%%), never %d (%.1f%%)\n", all.classes, all.withMembers,
			perfcount.Pct(all.withMembers, all.classes), all.classes-all.withMembers, perfcount.Pct(all.classes-all.withMembers, all.classes))
		for _, p := range phases {
			r := byPhase[p]
			name := p
			if name == "" {
				name = "(no phase)"
			}
			fmt.Fprintf(w, "  first built in %-14s %7d classes (%5.1f%%), members built %7d, never %7d (%5.1f%% of the phase's)\n", name, r.classes,
				perfcount.Pct(r.classes, all.classes), r.withMembers, r.classes-r.withMembers, perfcount.Pct(r.classes-r.withMembers, r.classes))
			fmt.Fprintf(w, "    build time %.1f ms, of the classes whose members are never built %.1f ms (%.2f%% of CPU)\n", float64(r.nanos)/1e6,
				float64(r.unusedNanos)/1e6, perfcount.Pct(r.unusedNanos, cpuNanos))
		}
	})
}
