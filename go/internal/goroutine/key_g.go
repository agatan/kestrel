//go:build (arm64 || amd64) && !purego

// Package goroutine gives a key of the current goroutine for goroutine-local recursion guards
// (Go has no goroutine-local storage; the Rust port keeps thread-local stacks).
package goroutine

// getg is the current goroutine's g pointer (key_*.s).
func getg() uintptr

// Key is a key of the current goroutine: its g pointer. A g is reused only after its
// goroutine exited, so a guard that removes its entry before returning never sees another
// goroutine's entries under its key.
func Key() uint64 { return uint64(getg()) }
