// Command kestrel is the Go port of the kestrel CLI (see docs/GO_REWRITE.md).
package main

import (
	"errors"
	"fmt"
	"os"
	"runtime"
	"runtime/debug"
	"runtime/pprof"
	"runtime/trace"
	"strconv"

	"github.com/agatan/kestrel/internal/cli"
	"github.com/agatan/kestrel/internal/perfcount"
)

func main() {
	os.Exit(run())
}

func run() int {
	// KESTREL_MEMSTATS=1 also follows the runtime's heap in use (peakHeapInuse).
	memstats := os.Getenv("KESTREL_MEMSTATS") != ""
	if memstats {
		watchGC(observeHeapInuse)
	}
	if err := applyBatchGCPolicy(); err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		return 2
	}
	// KESTREL_CPUPROFILE=<file> writes a CPU profile of the run (go tool pprof).
	if path := os.Getenv("KESTREL_CPUPROFILE"); path != "" {
		f, err := os.Create(path)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: KESTREL_CPUPROFILE: %v\n", err)
			return 2
		}
		if err := pprof.StartCPUProfile(f); err != nil {
			fmt.Fprintf(os.Stderr, "error: KESTREL_CPUPROFILE: %v\n", errors.Join(err, f.Close()))
			return 2
		}
		defer func() {
			pprof.StopCPUProfile()
			if err := f.Close(); err != nil {
				fmt.Fprintf(os.Stderr, "error: KESTREL_CPUPROFILE: %v\n", err)
			}
		}()
	}
	// KESTREL_TRACE=<file> writes an execution trace (go tool trace; -pprof=sync shows where
	// goroutines wait).
	if path := os.Getenv("KESTREL_TRACE"); path != "" {
		f, err := os.Create(path)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: KESTREL_TRACE: %v\n", err)
			return 2
		}
		if err := trace.Start(f); err != nil {
			fmt.Fprintf(os.Stderr, "error: KESTREL_TRACE: %v\n", errors.Join(err, f.Close()))
			return 2
		}
		defer func() {
			trace.Stop()
			if err := f.Close(); err != nil {
				fmt.Fprintf(os.Stderr, "error: KESTREL_TRACE: %v\n", err)
			}
		}()
	}
	// KESTREL_PERF_COUNTERS=1 prints the measurement counters of the run to stderr at exit
	// (internal/perfcount).
	if perfcount.On {
		defer func() { perfcount.Write(os.Stderr, perfcount.ProcessCPU()) }()
	}
	// KESTREL_MEMSTATS=1 prints the run's allocation totals and GC cycles to stderr at exit (exact,
	// unlike the sampled heap profile).
	if memstats {
		defer func() {
			var m runtime.MemStats
			runtime.ReadMemStats(&m)
			fmt.Fprintf(os.Stderr, "memstats: allocated %.1f MB in %d objects, %d GC cycles, GC CPU %.1f%%\n",
				float64(m.TotalAlloc)/1e6, m.Mallocs, m.NumGC, 100*m.GCCPUFraction)
			// The runtime's memory: peak HeapInuse at the end of a collection, and at exit
			// HeapSys (heap address space obtained from the OS, never returned) and
			// HeapReleased (returned to the OS).
			fmt.Fprintf(os.Stderr, "memstats: heap inuse peak %.1f MB, sys %.1f MB, released %.1f MB, limit %.1f MB\n",
				float64(max(peakHeapInuse.Load(), m.HeapInuse))/1e6, float64(m.HeapSys)/1e6, float64(m.HeapReleased)/1e6,
				float64(debug.SetMemoryLimit(-1))/1e6)
		}()
	}
	// KESTREL_MUTEXPROFILE=<file> writes the mutex contention profile of the run.
	if path := os.Getenv("KESTREL_MUTEXPROFILE"); path != "" {
		runtime.SetMutexProfileFraction(1)
		defer func() {
			f, err := os.Create(path)
			if err == nil {
				err = errors.Join(pprof.Lookup("mutex").WriteTo(f, 0), f.Close())
			}
			if err != nil {
				fmt.Fprintf(os.Stderr, "error: KESTREL_MUTEXPROFILE: %v\n", err)
			}
		}()
	}
	// KESTREL_MEMPROFILE=<file> writes the heap profile at the end of the run (alloc_space shows
	// what the run allocated, inuse_space what it retains), or at KESTREL_MEMPROFILE_AT=body-end
	// (the end of the body phase, where the live heap peaks). KESTREL_MEMPROFILE_RATE=<bytes> sets
	// the sampling rate (default 64 KiB; a few hundred bytes for exact per-site object counts).
	if path := os.Getenv("KESTREL_MEMPROFILE"); path != "" {
		runtime.MemProfileRate = 64 << 10
		if r := os.Getenv("KESTREL_MEMPROFILE_RATE"); r != "" {
			rate, err := strconv.Atoi(r)
			if err != nil || rate <= 0 {
				fmt.Fprintf(os.Stderr, "error: KESTREL_MEMPROFILE_RATE=%q: want a positive byte count\n", r)
				return 2
			}
			runtime.MemProfileRate = rate
		}
		defer func() {
			if !perfcount.HeapProfileAtExit() {
				return // written at KESTREL_MEMPROFILE_AT's point (perfcount.HeapSnapshot)
			}
			// The profile is as of the last completed GC: without one here, everything
			// allocated after it (with the batch GC policy, often the whole body phase) is
			// missing.
			runtime.GC()
			f, err := os.Create(path)
			if err == nil {
				err = errors.Join(pprof.Lookup("heap").WriteTo(f, 0), f.Close())
			}
			if err != nil {
				fmt.Fprintf(os.Stderr, "error: KESTREL_MEMPROFILE: %v\n", err)
			}
		}()
	}
	return cli.Run(cli.Env{Args: os.Args[1:], Stdout: os.Stdout, Stderr: os.Stderr})
}
