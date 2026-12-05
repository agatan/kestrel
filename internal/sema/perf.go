package sema

import (
	"fmt"
	"io"
	"unsafe"

	"github.com/agatan/ktrs/internal/perfcount"
)

// typeCensus splits the type table (KTRS_PERF_COUNTERS) into the types of inference variables
// (type variables and stub types), the types that contain one (not through a captured type,
// whose constructor stays global), captured types, and the rest: the share a table local to
// inference would take off the global one.
func typeCensus(w io.Writer) {
	n := typeTable.next.Load()
	inference := make([]bool, n)
	var direct, transitive, captured, other int64
	contains := func(t TypeId) bool { return !t.IsGlobal() || uint32(t) < n && inference[t] }
	for id := uint32(firstIndex); id < n; id++ {
		d := typeTable.Get(id)
		var inf bool
		switch d.Kind {
		case KTypeVariable, KStub:
			direct++
			inference[id] = true
			continue
		case KCaptured:
			captured++
			continue
		case KClass:
			for _, a := range d.Args() {
				inf = inf || contains(a.Type)
			}
		case KIntersection:
			for _, t := range d.Types() {
				inf = inf || contains(t)
			}
			inf = inf || contains(d.Upper)
		default:
			inf = contains(d.Lower) || contains(d.Upper)
		}
		if a := d.Attrs(); a != nil && contains(a.Abbreviation) {
			inf = true
		}
		if inf {
			transitive++
			inference[id] = true
		} else {
			other++
		}
	}
	total := direct + transitive + captured + other
	size := int64(unsafe.Sizeof(TypeData{}))
	fmt.Fprintf(w, "  types %d (%.1f MiB of TypeData at %d B)\n", total, float64(total*size)/(1<<20), size)
	for _, r := range []struct {
		name string
		n    int64
	}{{"type variable / stub", direct}, {"containing one", transitive}, {"captured", captured}, {"other", other}} {
		fmt.Fprintf(w, "  %-22s %9d (%5.1f%%)\n", r.name, r.n, perfcount.Pct(r.n, total))
	}
	fmt.Fprintf(w, "  inference-only (local candidates) %d (%.1f%%)\n", direct+transitive, perfcount.Pct(direct+transitive, total))
}

func init() {
	perfcount.RegisterReport(10, "type table", func(w io.Writer, _ int64) { typeCensus(w) })
}
