package sema

import (
	"fmt"
	"io"
	"unsafe"

	"github.com/agatan/kestrel/internal/perfcount"
)

// typeCensus splits the type table (KESTREL_PERF_COUNTERS) into the types of inference variables
// (type variables and stub types), the types that contain one (not through a captured type,
// whose constructor stays global), captured types, and the rest: the share a table local to
// inference would take off the global one.
func typeCensus(w io.Writer) {
	n := typeTable.next.Load()
	inference := make([]bool, n)
	var direct, transitive, captured, other int64
	contains := func(t TypeId) bool { return t.IsDirect() || t.Index() < n && inference[t.Index()] }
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
	// The tags W1b would give (Wave 2 W0-a): rigid class and type parameter types with every
	// other field of the interning key at its default.
	var tags [8]int64
	for id := uint32(firstIndex); id < n; id++ {
		d := typeTable.Get(id)
		if d.attrsID != 0 || d.ErrNullable != BoolUnknown || d.ForSubtyping {
			continue
		}
		switch d.Kind {
		case KClass:
			tag := 3
			if d.Nullable {
				tag++
			}
			if d.list.n != 0 {
				tag += 2
			}
			tags[tag]++
		case KTypeParameter:
			if !d.Nullable {
				tags[7]++
			}
		}
	}
	total := direct + transitive + captured + other
	defer func() {
		fmt.Fprintf(w, "  W1b tags: 0x3 class %d (%.1f%%), 0x4 class? %d (%.1f%%), 0x5 class<..> %d (%.1f%%), 0x6 class<..>? %d (%.1f%%), 0x7 type parameter %d (%.1f%%)\n",
			tags[3], perfcount.Pct(tags[3], total), tags[4], perfcount.Pct(tags[4], total), tags[5], perfcount.Pct(tags[5], total),
			tags[6], perfcount.Pct(tags[6], total), tags[7], perfcount.Pct(tags[7], total))
	}()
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
