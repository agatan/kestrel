package resolver

// Goroutine-local recursion guards (the thread-local stacks of the Rust port): a computation
// re-entered on the same goroutine sees the declaration as in progress; other goroutines
// compute it themselves, the first publication winning. Keyed by goroutine id, read only while
// some declaration is incomplete.

import (
	"sync"

	"github.com/agatan/ktrs/go/internal/goroutine"
)

type progressSet[T comparable] struct {
	mu sync.Mutex
	m  map[uint64][]T
}

func (p *progressSet[T]) inProgress(s T) bool {
	g := goid()
	p.mu.Lock()
	defer p.mu.Unlock()
	for _, x := range p.m[g] {
		if x == s {
			return true
		}
	}
	return false
}

// guarded runs f with s marked in progress on this goroutine; false when it already is.
func (p *progressSet[T]) guarded(s T, f func()) bool { return p.guardedOn(goid(), s, f) }

// guardedOn is guarded for the goroutine g (goid()).
func (p *progressSet[T]) guardedOn(g uint64, s T, f func()) bool {
	p.mu.Lock()
	for _, x := range p.m[g] {
		if x == s {
			p.mu.Unlock()
			return false
		}
	}
	if p.m == nil {
		p.m = map[uint64][]T{}
	}
	p.m[g] = append(p.m[g], s)
	p.mu.Unlock()
	defer func() {
		p.mu.Lock()
		st := p.m[g]
		if st = st[:len(st)-1]; len(st) == 0 {
			delete(p.m, g)
		} else {
			p.m[g] = st
		}
		p.mu.Unlock()
	}()
	f()
	return true
}

// goid is a key of the current goroutine.
func goid() uint64 { return goroutine.Key() }
