package main

import (
	"os"
	"runtime/debug"
	"strconv"
	"strings"
)

// batchGCPercent is the GC target of a run whose user set no GC configuration. A check is a
// short batch run whose heap only grows: with the default 100 the collector runs about 18-20
// times over a heap it mostly keeps, and 400 cuts the wall time of a cold check by 8-11% (see
// docs/GO_REWRITE.md, "Faster than Rust" part 7).
const batchGCPercent = 400

// applyBatchGCPolicy raises the GC target unless GOGC or GOMEMLIMIT is set, with a soft memory
// limit of half the available memory (the physical memory, or a smaller cgroup limit on Linux), so that a very large heap is collected (more often) before
// it presses the machine instead of growing to 5x its live size. Without a known physical
// memory size nothing changes.
func applyBatchGCPolicy() {
	if os.Getenv("GOGC") != "" || os.Getenv("GOMEMLIMIT") != "" {
		return
	}
	total, ok := physicalMemory()
	if !ok || !plausibleMemory(total) {
		return
	}
	debug.SetMemoryLimit(int64(total / 2))
	debug.SetGCPercent(batchGCPercent)
}

// plausibleMemory: a memory size the policy trusts (a misread or absurd value keeps the
// defaults).
func plausibleMemory(total uint64) bool { return total >= minPolicyMemory && total <= maxPolicyMemory }

const (
	minPolicyMemory = 512 << 20 // below, the default GC configuration is kept
	maxPolicyMemory = 1 << 46   // 64 TiB
)

// parseCgroupLimit reads a cgroup memory limit file (v2 memory.max: a byte count or "max"; v1
// memory.limit_in_bytes: a byte count, a value near 2^63 meaning none). false: no limit.
func parseCgroupLimit(content string) (uint64, bool) {
	s := strings.TrimSpace(content)
	if s == "" || s == "max" {
		return 0, false
	}
	v, err := strconv.ParseUint(s, 10, 64)
	if err != nil || v == 0 || v >= 1<<62 {
		return 0, false
	}
	return v, true
}
