package body

import (
	"fmt"
	"os"

	"github.com/agatan/ktrs/internal/hir"
	"github.com/agatan/ktrs/internal/sema"
)

// Releasing the bodies of a file once it is done (the pipelined check: its checkers and typed
// lint ran in RunPipelined's after). A file's raw and resolved bodies are most of the live heap
// and nothing reads most of them afterwards. What other files read later stays: every body
// but function, constructor and anonymous initializer bodies (property initializers and
// delegates for the constant evaluator and initializer kinds, accessors for the backing field
// check, parameter defaults, annotation arguments, enum entries, field initializers) and
// the bodies of functions with a legacy contract (their contracts are read from the raw body).
// Released bodies read again panic (hir.File.Body, Phase.Resolved): an unknown reader is a
// crash, never a silently wrong result.
//
// Synchronization with readers: TryEvict releases only a done file (stageDone) without a
// lease, and the release takes the lease lock. Every path reading a file's releasable bodies
// holds a lease while it reads: the producers (ResolveFile, ResolveDesignated: an evicted file
// is done without failure, its declarations resolved and published, so a designated
// resolution has nothing to do) and the semantic models (semantic.New, until Release). Published bodies are read through
// atomics (Resolved), and a published ResolvedBody is never mutated: a reader holding one keeps
// a valid body. Checkers read only kept bodies of other files.
//
// KTRS_DISABLE_BODY_EVICT=1 keeps every body (the oracle for the release).

var bodyEvictDisabled = os.Getenv("KTRS_DISABLE_BODY_EVICT") != ""

// Residency of a file's bodies (FileBodies.res).
const (
	resResident uint8 = iota
	resRetiring
	resEvicted
)

// releasedBody marks a released published body.
var releasedBody = &ResolvedBody{}

// BodyLease keeps a file's bodies from being released while held (Release ends it).
type BodyLease struct{ fb *FileBodies }

// Release ends the lease.
func (l BodyLease) Release() {
	if l.fb == nil {
		return
	}
	l.fb.resMu.Lock()
	l.fb.pins--
	l.fb.resMu.Unlock()
}

// AcquireBody leases the bodies of file: false once they were released.
func (p *Phase) AcquireBody(file sema.FileId) (BodyLease, bool) {
	fb := p.fileBodies(file)
	fb.resMu.Lock()
	defer fb.resMu.Unlock()
	if fb.res != resResident {
		return BodyLease{}, false
	}
	fb.pins++
	return BodyLease{fb}, true
}

// EvictionEnabled reports whether TryEvict releases bodies (not with KTRS_DISABLE_BODY_EVICT).
func EvictionEnabled() bool { return !bodyEvictDisabled }

// TryEvict releases the bodies of a done file that nothing reads afterwards (see above),
// unless they are leased or its resolution failed (its declarations may be unresolved, and a
// designated resolution of it reads its bodies); it reports whether it did. Call it once the file's consumers in the
// pipelined phase are done.
func (p *Phase) TryEvict(file sema.FileId) bool {
	if bodyEvictDisabled {
		return false
	}
	fb := p.fileBodies(file)
	fb.resMu.Lock()
	if fb.res != resResident || fb.pins > 0 || fb.stage.Load() != stageDone || fb.failed {
		fb.resMu.Unlock()
		return false
	}
	fb.res = resRetiring
	fb.resMu.Unlock()
	h := p.R.HirFile(file)
	for _, id := range releasableBodies(h) {
		i := id.Idx()
		fb.bodies[i].Store(releasedBody)
		h.Bodies[i] = hir.Body{Released: true}
	}
	fb.resMu.Lock()
	fb.res = resEvicted
	fb.resMu.Unlock()
	return true
}

// releasableBodies are the function, constructor and anonymous initializer bodies of a file
// (not those of functions with a legacy contract): the arenas
// nothing reads once the file is done.
func releasableBodies(h *hir.File) []sema.BodyId {
	var out []sema.BodyId
	for i := range h.Arena.Decls {
		var code *hir.Code
		switch k := h.Arena.Decls[i].Kind.(type) {
		case *hir.FunctionDecl:
			if k.Contract == nil {
				code = k.Body
			}
		case *hir.ConstructorDecl:
			if k.Contract == nil {
				code = k.Body
			}
		case *hir.AnonymousInitializerDecl:
			code = k.Body
		}
		if code != nil && code.Body != 0 {
			out = append(out, code.Body)
		}
	}
	return out
}

// checkResident panics for a released body (r: a published one, or nil).
func checkResident(r *ResolvedBody, file sema.FileId, body sema.BodyId) {
	if r == releasedBody {
		panic(fmt.Sprintf("body: the resolved body %d of file %d was released after its file was done (a reader the release does not know)", body, file))
	}
}
