package resolver

import (
	"sync/atomic"

	"github.com/agatan/kestrel/internal/sema"
)

// aliasBits are, per class id, what the session's class lookup (classMemo) resolved it to: not
// looked up yet, not a type alias, or a type alias (two bits per id, in chunks allocated on
// first use). ExpandTypeAlias asks for every class type it sees, millions of times a run, and
// almost never meets an alias: the bits answer "not an alias" without the lookup. They mirror
// the memoized lookups, so they are cleared with them (ClearClassMemos).
type aliasBits struct {
	chunks [aliasChunks]atomic.Pointer[[aliasChunkWords]atomic.Uint64]
}

const (
	aliasChunkBits  = 16 // ids per chunk: 2^16
	aliasChunks     = 1 << (28 - aliasChunkBits)
	aliasChunkWords = 1 << aliasChunkBits * 2 / 64

	aliasUnknown uint64 = 0
	aliasNot     uint64 = 1
	aliasIs      uint64 = 2
)

func (b *aliasBits) get(id sema.ClassId) uint64 {
	c := b.chunks[uint32(id)>>aliasChunkBits].Load()
	if c == nil {
		return aliasUnknown
	}
	i := uint32(id) & (1<<aliasChunkBits - 1)
	return c[i/32].Load() >> (i % 32 * 2) & 3
}

func (b *aliasBits) set(id sema.ClassId, state uint64) {
	p := &b.chunks[uint32(id)>>aliasChunkBits]
	c := p.Load()
	if c == nil {
		fresh := new([aliasChunkWords]atomic.Uint64)
		if p.CompareAndSwap(nil, fresh) {
			c = fresh
		} else {
			c = p.Load()
		}
	}
	i := uint32(id) & (1<<aliasChunkBits - 1)
	c[i/32].Or(state << (i % 32 * 2))
}

func (b *aliasBits) clear() {
	for i := range b.chunks {
		b.chunks[i].Store(nil)
	}
}
