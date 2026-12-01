package sema

import (
	"sync"
	"testing"
)

func TestDenseTable(t *testing.T) {
	var tab DenseTable[uint32, int]
	if tab.Get(5) != nil {
		t.Fatal("empty table has a value")
	}
	var wg sync.WaitGroup
	for g := 0; g < 8; g++ {
		wg.Add(1)
		go func(g int) {
			defer wg.Done()
			for i := uint32(g); i < 20000; i += 8 {
				v := int(i)
				tab.Set(i, &v)
				if p := tab.Get(i); p == nil || *p != int(i) {
					t.Errorf("Get(%d) after Set: %v", i, p)
					return
				}
			}
		}(g)
	}
	wg.Wait()
	for i := uint32(0); i < 20000; i++ {
		if p := tab.Get(i); p == nil || *p != int(i) {
			t.Fatalf("Get(%d) = %v", i, p)
		}
	}
	if tab.Get(1 << 30) != nil {
		t.Fatal("value beyond the directory")
	}
	one, two := 1, 2
	if !tab.CompareAndSwap(30000, nil, &one) || tab.CompareAndSwap(30000, nil, &two) || *tab.Get(30000) != 1 {
		t.Fatal("CompareAndSwap")
	}
}
