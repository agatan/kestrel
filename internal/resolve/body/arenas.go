package body

import (
	"os"
	"runtime"
	"sync"

	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/slab"
)

// workerArenas are the slabs a transformer allocates its calls, constraint systems and flows
// from (calls.Arena with its inference.Arena, dfa.FlowSlab). They are reused: a transformer
// takes a set from the free list when it is created and, once its unit of work (a file, or a
// designated declaration) is done, resets it to the mark it started from and puts it back,
// so the next transformer on a worker reuses the chunks instead of allocating new ones (slabs
// keep up to slab.RetainBytes each). Within a file, the arenas are reset after each top-level
// declaration (transformFile).
//
// The contract: no pointer to an object of the arenas survives the reset. What outlives a
// transformer is its published bodies, which hold none (Phase.Publish drops the one reference
// a resolved body had: the call diagnostic of an error reference, used only while its body is
// resolved), and its types and symbols, which are global ids. The transformer's own state
// (candidates, systems, flows, graphs) dies with it. A transformer that panics never puts its
// set back. KESTREL_ARENA_POISON=1 makes a reset clear the objects and never hand their memory out
// again (slab.Poison: a missed reference reads zeros); KESTREL_DISABLE_ARENA_REUSE=1 gives every
// transformer fresh arenas, never reset (ArenaReuseDisabled).
type workerArenas struct {
	calls calls.Arena
	flows dfa.FlowSlab
	// start is the mark the transformer started from.
	start arenasMark
}

// ArenaReuseDisabled (KESTREL_DISABLE_ARENA_REUSE=1; tests set it) gives every transformer fresh
// arenas, never reset: the oracle of the reuse.
var ArenaReuseDisabled = os.Getenv("KESTREL_DISABLE_ARENA_REUSE") != ""

var freeArenas struct {
	mu   sync.Mutex
	free []*workerArenas
}

// acquireArenas is a set of arenas for one transformer, marked at its current position.
func acquireArenas() *workerArenas {
	var a *workerArenas
	if !ArenaReuseDisabled {
		freeArenas.mu.Lock()
		if n := len(freeArenas.free); n > 0 {
			a = freeArenas.free[n-1]
			freeArenas.free[n-1] = nil
			freeArenas.free = freeArenas.free[:n-1]
		}
		freeArenas.mu.Unlock()
	}
	if a == nil {
		a = &workerArenas{}
	}
	a.start = a.mark()
	return a
}

// arenasMark is a position of a set of arenas.
type arenasMark struct {
	calls calls.ArenaMark
	flows slab.Mark
}

func (a *workerArenas) mark() arenasMark { return arenasMark{a.calls.Mark(), a.flows.Mark()} }

// reset frees what was allocated since m and reports whether it did (not with
// ArenaReuseDisabled).
func (a *workerArenas) reset(m arenasMark) bool {
	if ArenaReuseDisabled {
		return false
	}
	a.calls.Reset(m.calls)
	a.flows.Reset(m.flows)
	return true
}

// release resets the arenas to their mark and puts them back on the free list (at most two
// sets per processor are kept: nested transformers of a worker take more, briefly).
func (a *workerArenas) release() {
	if ArenaReuseDisabled {
		return
	}
	a.reset(a.start)
	freeArenas.mu.Lock()
	if len(freeArenas.free) < 2*runtime.GOMAXPROCS(0) {
		freeArenas.free = append(freeArenas.free, a)
	}
	freeArenas.mu.Unlock()
}

// dropFreeArenas lets the collector have the free arenas (once a body phase is over: the
// transformers made afterwards, on demand, are few).
func dropFreeArenas() {
	freeArenas.mu.Lock()
	clear(freeArenas.free)
	freeArenas.free = freeArenas.free[:0]
	freeArenas.mu.Unlock()
}

// Release ends the transformer: its arenas are reset and reused by others. Nothing of the
// transformer but its published results may be used afterwards.
func (b *Transformer) Release() {
	b.DFA.GraphBuilder.Release()
	a := b.arenas
	b.arenas = nil
	a.release()
}

// freeze drops the references of a resolved body into its transformer's arenas (see
// workerArenas), before it is published.
func (r *ResolvedBody) freeze() {
	for i := range r.ConeDiagnostics {
		r.ConeDiagnostics[i].errorReferenceOriginal = nil
	}
}
