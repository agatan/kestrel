//go:build (arm64 || amd64) && !purego

// Package goroutine gives a key of the current goroutine for goroutine-local recursion guards
// (Go has no goroutine-local storage; the Rust port keeps thread-local stacks).
//
// Platform dependency (owner's decision, Phase 12): on amd64 and arm64 the key is the runtime's
// g pointer, read by two assembly stubs (key_amd64.s: the TLS slot; key_arm64.s: the g
// register R28). This relies on the Go internal ABI, which has been stable for these two
// architectures; TestKeyPerGoroutine and TestKeyAcrossStackGrowth check it with every Go
// update. Other architectures, or the build tag purego, use key_stack.go (the id parsed from
// runtime.Stack: correct but about 5x slower for a cold check). Replacing the key with an
// explicit context would mean a guard parameter on some 1,500-2,500 functions (every path from
// the type system, member scopes and providers to lazily computed declaration data) for no
// speed gain.
package goroutine

// getg is the current goroutine's g pointer (key_*.s).
func getg() uintptr

// Key is a key of the current goroutine: its g pointer. A g is reused only after its
// goroutine exited, so a guard that removes its entry before returning never sees another
// goroutine's entries under its key.
func Key() uint64 { return uint64(getg()) }
