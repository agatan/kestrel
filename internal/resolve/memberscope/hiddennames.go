package memberscope

import (
	"sync/atomic"

	"github.com/agatan/kestrel/internal/sema"
)

// hiddenNames are the names of the members that may hide a call (Wave 2 W2b): every member
// registered with a hidden JDK status (jdkMemberStatuses) or as a copy hidden to overcome a
// signature clash (hiddenCopies), set before the member is handed out. A member overriding
// one has its name (FIR overrides are by name), so a call of a name not in the set has no
// hidden member among its overridden ones, and isHiddenForThisCallSite skips that walk.
var hiddenNames nameBits

type nameBits struct {
	chunks [1 << 12]atomic.Pointer[[1 << 10]atomic.Uint64] // 2^16 names per chunk
}

func (b *nameBits) add(n sema.Name) {
	p := &b.chunks[uint32(n)>>16]
	c := p.Load()
	if c == nil {
		fresh := new([1 << 10]atomic.Uint64)
		if !p.CompareAndSwap(nil, fresh) {
			fresh = p.Load()
		}
		c = fresh
	}
	i := uint32(n) & (1<<16 - 1)
	c[i/64].Or(1 << (i % 64))
}

func (b *nameBits) has(n sema.Name) bool {
	c := b.chunks[uint32(n)>>16].Load()
	if c == nil {
		return false
	}
	i := uint32(n) & (1<<16 - 1)
	return c[i/64].Load()>>(i%64)&1 != 0
}

// MayHideByOverride reports whether a member named n may have a hidden member among the
// members it overrides (false: none has).
func MayHideByOverride(n sema.Name) bool { return hiddenNames.has(n) }
