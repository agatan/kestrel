// Command ktrs is the Go port of the ktrs CLI (see docs/GO_REWRITE.md).
package main

import (
	"errors"
	"fmt"
	"os"
	"runtime"
	"runtime/pprof"

	"github.com/agatan/ktrs/go/internal/cli"
)

func main() {
	os.Exit(run())
}

func run() int {
	// KTRS_CPUPROFILE=<file> writes a CPU profile of the run (go tool pprof).
	if path := os.Getenv("KTRS_CPUPROFILE"); path != "" {
		f, err := os.Create(path)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: KTRS_CPUPROFILE: %v\n", err)
			return 2
		}
		if err := pprof.StartCPUProfile(f); err != nil {
			fmt.Fprintf(os.Stderr, "error: KTRS_CPUPROFILE: %v\n", err)
			return 2
		}
		defer func() {
			pprof.StopCPUProfile()
			if err := f.Close(); err != nil {
				fmt.Fprintf(os.Stderr, "error: KTRS_CPUPROFILE: %v\n", err)
			}
		}()
	}
	// KTRS_MUTEXPROFILE=<file> writes the mutex contention profile of the run.
	if path := os.Getenv("KTRS_MUTEXPROFILE"); path != "" {
		runtime.SetMutexProfileFraction(1)
		defer func() {
			f, err := os.Create(path)
			if err == nil {
				err = errors.Join(pprof.Lookup("mutex").WriteTo(f, 0), f.Close())
			}
			if err != nil {
				fmt.Fprintf(os.Stderr, "error: KTRS_MUTEXPROFILE: %v\n", err)
			}
		}()
	}
	// KTRS_MEMPROFILE=<file> writes the heap profile at the end of the run (alloc_space shows
	// what the run allocated, inuse_space what it retains).
	if path := os.Getenv("KTRS_MEMPROFILE"); path != "" {
		runtime.MemProfileRate = 64 << 10
		defer func() {
			f, err := os.Create(path)
			if err == nil {
				err = errors.Join(pprof.Lookup("heap").WriteTo(f, 0), f.Close())
			}
			if err != nil {
				fmt.Fprintf(os.Stderr, "error: KTRS_MEMPROFILE: %v\n", err)
			}
		}()
	}
	return cli.Run(cli.Env{Args: os.Args[1:], Stdout: os.Stdout, Stderr: os.Stderr})
}
