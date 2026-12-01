package main

import (
	"os"
	"syscall"
)

// physicalMemory is the memory available to the process: sysinfo's total RAM, or the cgroup
// memory limit (v2, then v1) when it is smaller (a container's limit is what the kernel
// enforces).
func physicalMemory() (uint64, bool) {
	var info syscall.Sysinfo_t
	if err := syscall.Sysinfo(&info); err != nil {
		return 0, false
	}
	total := uint64(info.Totalram) * uint64(info.Unit)
	for _, path := range []string{"/sys/fs/cgroup/memory.max", "/sys/fs/cgroup/memory/memory.limit_in_bytes"} {
		b, err := os.ReadFile(path)
		if err != nil {
			continue
		}
		if limit, ok := parseCgroupLimit(string(b)); ok && limit < total {
			total = limit
		}
		break
	}
	return total, true
}
