//go:build !darwin && !linux

package main

// physicalMemory is unknown here: the default GC configuration is kept.
func physicalMemory() (uint64, bool) { return 0, false }
