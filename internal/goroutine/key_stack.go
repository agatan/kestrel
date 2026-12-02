//go:build (!arm64 && !amd64) || purego

// Package goroutine gives a key of the current goroutine for goroutine-local recursion guards.
package goroutine

import "runtime"

// Key is the current goroutine's id, parsed from the header of its stack trace.
func Key() uint64 {
	var buf [40]byte
	n := runtime.Stack(buf[:], false)
	const prefix = "goroutine "
	var id uint64
	for _, c := range buf[len(prefix):n] {
		if c < '0' || c > '9' {
			break
		}
		id = id*10 + uint64(c-'0')
	}
	return id
}
