package main

import (
	"os"
	"syscall"
)

// physicalMemory is the memory available to the process: sysinfo's total RAM, or the smallest
// cgroup memory limit of the process and its ancestors when that is smaller (a container's
// limit is what the kernel enforces). When the cgroups cannot be determined (unreadable
// /proc files, an unmounted or unreadable hierarchy) the size is unknown, so the GC policy keeps
// the defaults rather than size a container by the host's RAM.
func physicalMemory() (uint64, bool) {
	var info syscall.Sysinfo_t
	if err := syscall.Sysinfo(&info); err != nil {
		return 0, false
	}
	total := uint64(info.Totalram) * uint64(info.Unit)
	self, err := os.ReadFile("/proc/self/cgroup")
	if err != nil {
		return 0, false
	}
	mounts, err := os.ReadFile("/proc/self/mountinfo")
	if err != nil {
		return 0, false
	}
	limit, limited, ok := cgroupMemoryLimit(string(self), string(mounts), os.ReadFile)
	if !ok {
		return 0, false
	}
	if limited && limit < total {
		total = limit
	}
	return total, true
}
