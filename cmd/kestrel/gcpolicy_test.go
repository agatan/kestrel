package main

import (
	"runtime"
	"sync/atomic"
	"testing"
	"time"
)

// The limit follows k × live between minCap and maxCap; k = 0 keeps the cap alone.
func TestGCLimit(t *testing.T) {
	p := gcPolicy{gogc: 400, k: 2, minCap: 512 << 20, maxCap: 8 << 30}
	for _, c := range []struct {
		live uint64
		want int64
	}{{0, 512 << 20}, {100 << 20, 512 << 20}, {300 << 20, 600 << 20}, {3 << 30, 6 << 30}, {5 << 30, 8 << 30}, {1 << 62, 8 << 30}} {
		if got := p.gcLimit(c.live); got != c.want {
			t.Errorf("gcLimit(%d) = %d, want %d", c.live, got, c.want)
		}
	}
	p.k = 0
	if got := p.gcLimit(1 << 30); got != 8<<30 {
		t.Errorf("k=0: gcLimit = %d, want the cap", got)
	}
}

func TestParseGCPolicy(t *testing.T) {
	p, err := parseGCPolicy("gogc=300,k=1.5,min=256", defaultGCPolicy)
	if err != nil || p.gogc != 300 || p.k != 1.5 || p.minCap != 256<<20 {
		t.Fatalf("parsed %+v, %v", p, err)
	}
	if p, err := parseGCPolicy("k=0", defaultGCPolicy); err != nil || p.k != 0 || p.gogc != defaultGCPolicy.gogc {
		t.Fatalf("k=0: %+v, %v", p, err)
	}
	for _, bad := range []string{"gogc=0", "gogc=2147483648", "gogc=9223372036854775807", "k=1", "k=-2", "k=NaN", "min=x", "min=-1", "size=3", "k"} {
		if _, err := parseGCPolicy(bad, defaultGCPolicy); err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
}

// A watcher runs after collections.
func TestWatchGC(t *testing.T) {
	var n atomic.Int32
	watchGC(func() { n.Add(1) })
	for i := 0; i < 50 && n.Load() < 2; i++ {
		runtime.GC()
		time.Sleep(10 * time.Millisecond)
	}
	if n.Load() < 2 {
		t.Fatalf("watcher ran %d times", n.Load())
	}
}

// A small container keeps the default GOGC under a limit; implausible sizes change nothing.
func TestMemoryPolicy(t *testing.T) {
	for _, c := range []struct {
		total uint64
		want  memoryPolicyKind
	}{{0, keepDefaults}, {8 << 20, keepDefaults}, {64 << 20, smallMemory}, {256 << 20, smallMemory},
		{512<<20 - 1, smallMemory}, {512 << 20, batchPolicy}, {32 << 30, batchPolicy}, {1<<46 + 1, keepDefaults}} {
		if got := memoryPolicy(c.total); got != c.want {
			t.Errorf("memoryPolicy(%d) = %d, want %d", c.total, got, c.want)
		}
	}
}
