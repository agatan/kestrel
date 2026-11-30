package contract

import "testing"

// EventOccurrencesRange arithmetic of EventOccurrencesRange.kt.
func TestEventOccurrencesRange(t *testing.T) {
	for _, c := range []struct {
		a, b, or, plus EventOccurrencesRange
	}{
		{Zero, ExactlyOnce, AtMostOnce, ExactlyOnce},
		{ExactlyOnce, ExactlyOnce, ExactlyOnce, MoreThanOnce},
		{AtMostOnce, AtLeastOnce, Unknown, AtLeastOnce},
		{Zero, Zero, Zero, Zero},
		{MoreThanOnce, Unknown, Unknown, MoreThanOnce},
	} {
		if got := c.a.Or(c.b); got != c.or {
			t.Errorf("%v or %v = %v, want %v", c.a, c.b, got, c.or)
		}
		if got := c.a.Plus(c.b); got != c.plus {
			t.Errorf("%v + %v = %v, want %v", c.a, c.b, got, c.plus)
		}
	}
	if !Unknown.Contains(ExactlyOnce) || ExactlyOnce.Contains(AtMostOnce) || !AtLeastOnce.IsDefinitelyVisited() || Zero.CanBeVisited() || !Unknown.CanBeRevisited() {
		t.Error("range predicates")
	}
}
