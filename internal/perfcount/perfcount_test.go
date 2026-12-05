package perfcount

import (
	"bytes"
	"io"
	"strings"
	"testing"
)

func TestEnabled(t *testing.T) {
	for v, want := range map[string]bool{"": false, "0": false, "1": true, "yes": true} {
		if got := enabled(v); got != want {
			t.Errorf("enabled(%q) = %v, want %v", v, got, want)
		}
	}
}

func TestMaxKeepsTheLargest(t *testing.T) {
	var m Max
	for _, v := range []int64{3, 7, 5} {
		m.Observe(v)
	}
	if m.Load() != 7 {
		t.Fatalf("max = %d, want 7", m.Load())
	}
}

// The report lists every race and counter that saw events, and the sections in order.
func TestWriteReportsRacesCountersAndSections(t *testing.T) {
	r := NewRace("test.race")
	r.Build(Now(), false)
	r.Build(Now(), true)
	c := NewCounter("test.counter")
	c.Add(42)
	RegisterReport(2, "second", func(w io.Writer, _ int64) { io.WriteString(w, "  b\n") })
	RegisterReport(1, "first", func(w io.Writer, _ int64) { io.WriteString(w, "  a\n") })
	var buf bytes.Buffer
	Write(&buf, 1e9)
	out := buf.String()
	for _, want := range []string{"test.race", "builds         2  lost       1 (50.00%)", "test.counter", "42"} {
		if !strings.Contains(out, want) {
			t.Errorf("report lacks %q:\n%s", want, out)
		}
	}
	if strings.Index(out, "perfcounters: first") > strings.Index(out, "perfcounters: second") {
		t.Errorf("sections out of order:\n%s", out)
	}
}

// Disabled, Now reads no clock: call sites store nothing derived from it.
func TestNowIsZeroWhenOff(t *testing.T) {
	saved := On
	On = false
	defer func() { On = saved }()
	if n := Now(); n != 0 {
		t.Fatalf("Now() = %d with the counters off, want 0", n)
	}
}
