package resolver

import (
	"testing"

	"github.com/agatan/kestrel/internal/sema"
)

// The bits keep one state per id (also across chunks and at the ends of a word), and clear
// forgets them all.
func TestAliasBits(t *testing.T) {
	var b aliasBits
	ids := []sema.ClassId{1, 31, 32, 33, 1<<16 - 1, 1 << 16, 1<<28 - 1}
	for i, id := range ids {
		if b.get(id) != aliasUnknown {
			t.Fatalf("id %d known before set", id)
		}
		state := aliasNot
		if i%2 == 1 {
			state = aliasIs
		}
		b.set(id, state)
	}
	for i, id := range ids {
		want := aliasNot
		if i%2 == 1 {
			want = aliasIs
		}
		if got := b.get(id); got != want {
			t.Errorf("id %d: state %d, want %d", id, got, want)
		}
	}
	if b.get(2) != aliasUnknown || b.get(30) != aliasUnknown {
		t.Error("a neighbour of a set id is known")
	}
	b.clear()
	for _, id := range ids {
		if b.get(id) != aliasUnknown {
			t.Errorf("id %d known after clear", id)
		}
	}
}
