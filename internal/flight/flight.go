// Package flight deduplicates concurrent computations of the same value: a goroutine that
// needs a value another goroutine is computing waits for it instead of computing it again.
//
// Waiting is safe only when it cannot close a cycle: goroutine A computing x needs y, which B
// is computing, while B needs x. Every wait therefore goes through one process-wide waits-for
// graph (Wait), shared by every Group and by the other waiting protocols of the resolver (the
// implicit return types of the body phase): a wait that would close a cycle is refused, and
// the caller computes the value itself, as it would without deduplication (the first
// publication wins). A goroutine re-entering a computation it runs itself also computes again,
// as without deduplication: the callers' recursion guards stay in charge of recursion.
package flight

import (
	"sync"

	"github.com/agatan/kestrel/internal/goroutine"
)

// graph is the waits-for relation of the goroutines blocked in Wait: each waiting goroutine's
// edge to the goroutine it waits for, with the event that ends the wait.
var graph struct {
	mu       sync.Mutex
	waitsFor map[uint64]edge
}

type edge struct {
	owner uint64
	done  <-chan struct{}
}

// ended reports whether the event of a wait happened: the waiter is about to wake and remove
// its edge, and no longer waits for anybody.
func (e edge) ended() bool {
	select {
	case <-e.done:
		return true
	default:
		return false
	}
}

// Wait blocks the calling goroutine g until done is closed, unless that would close a cycle
// of waiting goroutines (owner, the goroutine that will close done, waits for g directly or
// through others): then it returns false at once. owner == g is a cycle. Edges whose event
// already happened (their waiter has not yet woken to remove them) are no waits: the walk
// drops them, so that a finished computation never makes a later wait look cyclic.
func Wait(g, owner uint64, done <-chan struct{}) bool {
	graph.mu.Lock()
	for o, seen := owner, 0; ; seen++ {
		if o == g {
			graph.mu.Unlock()
			return false
		}
		e, waits := graph.waitsFor[o]
		if waits && e.ended() {
			delete(graph.waitsFor, o)
			waits = false
		}
		if !waits || seen > len(graph.waitsFor) {
			break
		}
		o = e.owner
	}
	if graph.waitsFor == nil {
		graph.waitsFor = map[uint64]edge{}
	}
	graph.waitsFor[g] = edge{owner, done}
	graph.mu.Unlock()
	<-done
	graph.mu.Lock()
	// A walk may have dropped the edge already (it had ended).
	if e, ok := graph.waitsFor[g]; ok && e.done == done {
		delete(graph.waitsFor, g)
	}
	graph.mu.Unlock()
	return true
}

// waiting is the number of edges in the graph (tests).
func waiting() int {
	graph.mu.Lock()
	defer graph.mu.Unlock()
	return len(graph.waitsFor)
}

// Group deduplicates the computations of values by key. The zero value is ready.
type Group[K comparable] struct {
	mu     sync.Mutex
	flying map[K]*call
}

type call struct {
	owner uint64
	done  chan struct{}
}

// Do runs compute for k and reports true, unless another goroutine is running it for k: then
// Do waits until that computation ends and reports false, and the caller reads what it
// published (and calls Do again if it published nothing usable). When the wait would close a
// cycle, or the calling goroutine is itself computing k, compute runs here too (true).
// compute publishes its result itself, before it returns.
func (gr *Group[K]) Do(k K, compute func()) bool {
	g := goroutine.Key()
	gr.mu.Lock()
	if c, ok := gr.flying[k]; ok {
		gr.mu.Unlock()
		if c.owner != g && Wait(g, c.owner, c.done) {
			return false
		}
		compute()
		return true
	}
	if gr.flying == nil {
		gr.flying = map[K]*call{}
	}
	c := &call{owner: g, done: make(chan struct{})}
	gr.flying[k] = c
	gr.mu.Unlock()
	defer func() {
		gr.mu.Lock()
		delete(gr.flying, k)
		gr.mu.Unlock()
		close(c.done)
	}()
	compute()
	return true
}
