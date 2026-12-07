package harness

import (
	"os"
	"runtime"
	"runtime/pprof"
	"testing"
)

// TestProfileCalls writes a CPU profile of the resolution loop only (KESTREL_CALL_PROFILE).
func TestProfileCalls(t *testing.T) {
	p := os.Getenv("KESTREL_CALL_PROFILE")
	if p == "" {
		t.Skip()
	}
	cp := callClasspath(t)
	var scripts []*CallScript
	for _, seed := range []uint64{1000003, 1000004, 1000005} {
		cs, err := PrepareCallScript(GenerateCallScript(seed, 200, 4, "2.3"), cp)
		if err != nil {
			t.Fatal(err)
		}
		scripts = append(scripts, cs.Benchmarkable())
	}
	f, err := os.Create(p)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if err := pprof.StartCPUProfile(f); err != nil {
		t.Fatal(err)
	}
	for range 300 {
		for _, cs := range scripts {
			cs.ResolveAll()
		}
	}
	pprof.StopCPUProfile()
	if h := os.Getenv("KESTREL_CALL_HEAP"); h != "" {
		runtime.GC()
		hf, err := os.Create(h)
		if err != nil {
			t.Fatal(err)
		}
		defer hf.Close()
		if err := pprof.WriteHeapProfile(hf); err != nil {
			t.Fatal(err)
		}
	}
}
