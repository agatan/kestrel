package flight

import (
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

// Concurrent callers of one key compute it once; the others wait and read the result.
func TestDoComputesOnce(t *testing.T) {
	var gr Group[int]
	var computed atomic.Int32
	var mu sync.Mutex
	published := false
	release := make(chan struct{})
	var wg sync.WaitGroup
	for range 8 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for {
				mu.Lock()
				done := published
				mu.Unlock()
				if done {
					return
				}
				if gr.Do(1, func() {
					computed.Add(1)
					<-release
					mu.Lock()
					published = true
					mu.Unlock()
				}) {
					return
				}
			}
		}()
	}
	time.Sleep(20 * time.Millisecond)
	close(release)
	wg.Wait()
	if n := computed.Load(); n != 1 {
		t.Fatalf("computed %d times, want 1", n)
	}
}

// A goroutine re-entering its own computation computes again instead of waiting for itself.
func TestDoReentrantComputesAgain(t *testing.T) {
	var gr Group[int]
	depth := 0
	gr.Do(1, func() {
		depth++
		if depth < 3 {
			if !gr.Do(1, func() { depth++ }) {
				t.Error("re-entrant Do waited")
			}
		}
	})
	if depth != 2 {
		t.Fatalf("depth %d, want 2", depth)
	}
}

// Two goroutines each computing one key and needing the other's (through different groups)
// would deadlock if both waited: the second wait is refused and computes instead.
func TestDoRefusesCyclicWait(t *testing.T) {
	var a, b Group[string]
	var bothStarted sync.WaitGroup
	bothStarted.Add(2)
	done := make(chan struct{})
	go func() {
		a.Do("x", func() {
			bothStarted.Done()
			bothStarted.Wait()
			b.Do("y", func() {})
		})
		done <- struct{}{}
	}()
	go func() {
		b.Do("y", func() {
			bothStarted.Done()
			bothStarted.Wait()
			a.Do("x", func() {})
		})
		done <- struct{}{}
	}()
	for range 2 {
		select {
		case <-done:
		case <-time.After(5 * time.Second):
			t.Fatal("deadlock: cyclic waits were not refused")
		}
	}
}

// Wait refuses a wait for the waiting goroutine itself.
func TestWaitSelfIsACycle(t *testing.T) {
	if Wait(7, 7, make(chan struct{})) {
		t.Fatal("waited for itself")
	}
}
