package memberscope

import (
	"testing"

	"github.com/agatan/kestrel/internal/sema"
)

func TestNameBits(t *testing.T) {
	var b nameBits
	names := []sema.Name{1, 63, 64, 1<<16 - 1, 1 << 16, 1<<28 - 1}
	for _, n := range names {
		if b.has(n) {
			t.Fatalf("name %d set before add", n)
		}
		b.add(n)
	}
	for _, n := range names {
		if !b.has(n) {
			t.Errorf("name %d not set", n)
		}
	}
	if b.has(2) || b.has(65) {
		t.Error("a neighbour is set")
	}
}
