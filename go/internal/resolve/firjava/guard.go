package firjava

// Goroutine-local recursion guards. Header and member computations of a Java class look up
// other classes through symbol providers, which may come back to the class in progress on the
// same goroutine (such a request gets the class as it is); another goroutine computes it
// itself, the first publication winning, so goroutines never wait on each other (the Rust port
// keeps thread-local stacks). Go has no goroutine-local storage: the stacks are keyed by
// goroutine (goroutine.Key).

import (
	"sync"

	"github.com/agatan/ktrs/go/internal/goroutine"

	"github.com/agatan/ktrs/go/internal/sema"
)

// goid is a key of the current goroutine.
func goid() uint64 { return goroutine.Key() }

type progressSet struct {
	mu sync.Mutex
	m  map[uint64][]sema.ClassSymbol
}

func (p *progressSet) inProgress(g uint64, s sema.ClassSymbol) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	return contains(p.m[g], s)
}

// guarded runs f with s marked in progress on this goroutine; false when it already is (a
// recursive request).
func (p *progressSet) guarded(s sema.ClassSymbol, f func()) bool {
	g := goid()
	p.mu.Lock()
	if contains(p.m[g], s) {
		p.mu.Unlock()
		return false
	}
	if p.m == nil {
		p.m = map[uint64][]sema.ClassSymbol{}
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

var headersInProgress, membersInProgress progressSet
