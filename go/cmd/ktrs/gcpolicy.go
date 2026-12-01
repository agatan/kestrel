package main

import (
	"os"
	"runtime/debug"
)

// batchGCPercent is the GC target of a run whose user set no GC configuration. A check is a
// short batch run whose heap only grows: with the default 100 the collector runs about 18-20
// times over a heap it mostly keeps, and 400 cuts the wall time of a cold check by 8-11% (see
// docs/GO_REWRITE.md, "Faster than Rust" part 7).
const batchGCPercent = 400

// applyBatchGCPolicy raises the GC target unless GOGC or GOMEMLIMIT is set, with a soft memory
// limit of half the physical memory, so that a very large heap is collected (more often) before
// it presses the machine instead of growing to 5x its live size. Without a known physical
// memory size nothing changes.
func applyBatchGCPolicy() {
	if os.Getenv("GOGC") != "" || os.Getenv("GOMEMLIMIT") != "" {
		return
	}
	total, ok := physicalMemory()
	if !ok || total == 0 {
		return
	}
	debug.SetMemoryLimit(int64(total / 2))
	debug.SetGCPercent(batchGCPercent)
}
