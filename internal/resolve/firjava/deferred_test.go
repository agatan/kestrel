package firjava

import (
	"testing"
	"time"

	"github.com/agatan/kestrel/internal/sema"
)

// R106 review: the deferred return type of an enhanced Java member is not computed (nor fixed)
// while an overridden return type is unknown, and a computation re-entered from the
// enhancement does not deadlock.
func TestDeferredEnhancedReturnType(t *testing.T) {
	a, b := sema.CallableSymbol(1), sema.CallableSymbol(2)
	known := map[sema.CallableSymbol]bool{a: true}
	get := func(s sema.CallableSymbol) (sema.TypeId, bool) {
		if known[s] {
			return sema.TypeId(s), true
		}
		return 0, false
	}
	enhanced := 0
	var deferred DeferredEnhancedReturnType
	deferred = newDeferredEnhancedReturnType([]sema.CallableSymbol{a, b}, func(get func(sema.CallableSymbol) (sema.TypeId, bool)) sema.TypeId {
		enhanced++
		if enhanced == 1 {
			// Implicit type resolution reaching this member again.
			if _, ok := deferred(get); !ok {
				t.Error("re-entered computation: not computed")
			}
		}
		return sema.TypeId(42)
	})
	if _, ok := deferred(get); ok || enhanced != 0 {
		t.Fatalf("computed (%d enhancements) while an overridden return type is unknown", enhanced)
	}
	known[b] = true
	done := make(chan struct{})
	go func() {
		defer close(done)
		if r, ok := deferred(get); !ok || r != 42 {
			t.Errorf("deferred = %v %v, want 42 true", r, ok)
		}
	}()
	select {
	case <-done:
	case <-time.After(10 * time.Second):
		t.Fatal("re-entered deferred computation deadlocked")
	}
}
