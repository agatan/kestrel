package towerdata

import (
	"sync"
	"testing"
)

// Versions of a persistent slice keep their elements whatever is derived from them, also when
// goroutines derive versions of one shared base at once.
func TestPsliceVersions(t *testing.T) {
	base := pslice[int]{}.with(1, 2)
	a := base.with(3) // newest: may append in place
	b := base.with(4) // older base: must not overwrite a's 3
	if got := a.view(); len(got) != 3 || got[2] != 3 {
		t.Fatalf("a = %v", got)
	}
	if got := b.view(); len(got) != 3 || got[2] != 4 {
		t.Fatalf("b = %v", got)
	}
	r := a.replaced(0, 9)
	if a.view()[0] != 1 || r.view()[0] != 9 {
		t.Fatalf("replaced changed its source: a = %v, r = %v", a.view(), r.view())
	}
	if v := base.view(); cap(append(v, 7)) == cap(v) || base.view()[1] != 2 {
		t.Fatal("appending to a view wrote into the shared array")
	}
	var wg sync.WaitGroup
	results := make([]pslice[int], 8)
	for g := range results {
		wg.Add(1)
		go func() {
			defer wg.Done()
			v := base
			for i := 0; i < 100; i++ {
				v = v.with(g*1000 + i)
			}
			results[g] = v
		}()
	}
	wg.Wait()
	for g, v := range results {
		items := v.view()
		if len(items) != 102 || items[0] != 1 || items[1] != 2 {
			t.Fatalf("goroutine %d: prefix %v", g, items[:2])
		}
		for i := 0; i < 100; i++ {
			if items[2+i] != g*1000+i {
				t.Fatalf("goroutine %d: element %d = %d", g, i, items[2+i])
			}
		}
	}
}
