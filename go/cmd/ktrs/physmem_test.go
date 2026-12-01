package main

import "testing"

// The physical memory of the machine running the tests is known and plausible on the
// platforms the policy applies to.
func TestPhysicalMemory(t *testing.T) {
	total, ok := physicalMemory()
	if !ok {
		t.Skip("physical memory unknown on this platform")
	}
	if total < 1<<30 || total > 1<<50 {
		t.Fatalf("implausible physical memory: %d bytes", total)
	}
}
