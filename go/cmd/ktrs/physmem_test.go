package main

import "testing"

// The memory size read on this platform, if any, is one the policy can judge.
func TestPhysicalMemory(t *testing.T) {
	total, ok := physicalMemory()
	if !ok {
		t.Skip("physical memory unknown on this platform")
	}
	if total == 0 {
		t.Fatal("physical memory read as 0")
	}
	t.Logf("%d bytes, policy applies: %v", total, plausibleMemory(total))
}

func TestPlausibleMemory(t *testing.T) {
	for _, c := range []struct {
		total uint64
		want  bool
	}{{0, false}, {100 << 20, false}, {512 << 20, true}, {32 << 30, true}, {1 << 47, false}} {
		if got := plausibleMemory(c.total); got != c.want {
			t.Errorf("plausibleMemory(%d) = %v, want %v", c.total, got, c.want)
		}
	}
}

func TestParseCgroupLimit(t *testing.T) {
	for _, c := range []struct {
		in   string
		want uint64
		ok   bool
	}{
		{"max\n", 0, false},
		{"2147483648\n", 2 << 30, true},
		{"9223372036854771712\n", 0, false}, // v1 without a limit
		{"0", 0, false},
		{"", 0, false},
		{"garbage", 0, false},
	} {
		got, ok := parseCgroupLimit(c.in)
		if got != c.want || ok != c.ok {
			t.Errorf("parseCgroupLimit(%q) = %d, %v; want %d, %v", c.in, got, ok, c.want, c.ok)
		}
	}
}
