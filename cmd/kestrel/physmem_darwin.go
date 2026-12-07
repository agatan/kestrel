package main

import (
	"encoding/binary"
	"syscall"
)

// physicalMemory is hw.memsize.
func physicalMemory() (uint64, bool) {
	s, err := syscall.Sysctl("hw.memsize")
	if err != nil {
		return 0, false
	}
	// Sysctl drops a trailing NUL byte of the 8-byte little-endian value.
	b := append([]byte(s), make([]byte, 8)...)[:8]
	return binary.LittleEndian.Uint64(b), true
}
