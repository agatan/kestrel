package dfa

// Persistent collections for data flow (crates/kestrel_resolve/src/dfa/pmap.rs, the counterpart of
// the kotlinx.collections.immutable maps of PersistentFlow).
//
// PMap is a hash array mapped trie whose nodes are never mutated: an update copies the path to
// the changed entry. Maps forked from a common ancestor share their untouched subtrees, so
// MergeFrom and ForEachDiff skip shared subtrees by identity and cost O(changes). Keys hash
// with their own Hash (the Rust port's FxHash order is not reproduced: iteration order is an
// implementation detail upstream too, where it follows Java hash codes).
//
// PVec is an immutable small slice: the insertion ordered sets and lists of the logic system.

import "math/bits"

const (
	pmapBits = 5
	pmapMask = 1<<pmapBits - 1
)

// pkey is a key of a PMap.
type pkey[K any] interface {
	Hash() uint64
	Equal(K) bool
}

type pentryKind uint8

const (
	pLeaf pentryKind = iota
	pSub
	pCollision
)

type pkv[K, V any] struct {
	k K
	v V
}

type pentry[K pkey[K], V any] struct {
	kind pentryKind
	hash uint64
	k    K
	v    V
	sub  *pnode[K, V]
	coll []pkv[K, V]
}

type pnode[K pkey[K], V any] struct {
	bitmap  uint32
	entries []pentry[K, V]
	// edit is the edit token of the batch of updates that created the node: updates of the same
	// batch mutate it in place (Arc::make_mut of the Rust port). A token is dropped when its
	// batch ends, so published nodes are never mutated.
	edit *pedit
}

// pedit is an edit token (not zero-sized: tokens need distinct addresses).
type pedit struct{ _ byte }

// editable is n if the batch owns it, else a copy owned by the batch (with room for extra
// entries).
func (n *pnode[K, V]) editable(edit *pedit, extra int) *pnode[K, V] {
	if edit != nil && n.edit == edit {
		return n
	}
	entries := make([]pentry[K, V], len(n.entries), len(n.entries)+extra)
	copy(entries, n.entries)
	return &pnode[K, V]{n.bitmap, entries, edit}
}

func pslot(hash uint64, shift uint) uint32 { return uint32((hash >> shift) & pmapMask) }

func pindex(bitmap, bit uint32) int { return bits.OnesCount32(bitmap & (bit - 1)) }

func (n *pnode[K, V]) get(hash uint64, k K, shift uint) (V, bool) {
	for {
		bit := uint32(1) << pslot(hash, shift)
		var zero V
		if n.bitmap&bit == 0 {
			return zero, false
		}
		e := &n.entries[pindex(n.bitmap, bit)]
		switch e.kind {
		case pLeaf:
			if e.hash == hash && e.k.Equal(k) {
				return e.v, true
			}
			return zero, false
		case pCollision:
			if e.hash == hash {
				for _, x := range e.coll {
					if x.k.Equal(k) {
						return x.v, true
					}
				}
			}
			return zero, false
		}
		n, shift = e.sub, shift+pmapBits
	}
}

func pairNode[K pkey[K], V any](shift uint, a pentry[K, V], b pentry[K, V], edit *pedit) *pnode[K, V] {
	sa, sb := pslot(a.hash, shift), pslot(b.hash, shift)
	switch {
	case sa == sb:
		return &pnode[K, V]{bitmap: 1 << sa, entries: []pentry[K, V]{{kind: pSub, hash: a.hash, sub: pairNode(shift+pmapBits, a, b, edit)}}, edit: edit}
	case sa < sb:
		return &pnode[K, V]{bitmap: 1<<sa | 1<<sb, entries: []pentry[K, V]{a, b}, edit: edit}
	}
	return &pnode[K, V]{bitmap: 1<<sa | 1<<sb, entries: []pentry[K, V]{b, a}, edit: edit}
}

// with is n with k set to v (a copy, or n itself when the batch of edit owns it); whether k was
// absent.
func (n *pnode[K, V]) with(hash uint64, k K, v V, shift uint, edit *pedit) (*pnode[K, V], bool) {
	bit := uint32(1) << pslot(hash, shift)
	idx := pindex(n.bitmap, bit)
	if n.bitmap&bit == 0 {
		n = n.editable(edit, 1)
		n.entries = append(n.entries, pentry[K, V]{})
		copy(n.entries[idx+1:], n.entries[idx:])
		n.entries[idx] = pentry[K, V]{kind: pLeaf, hash: hash, k: k, v: v}
		n.bitmap |= bit
		return n, true
	}
	n = n.editable(edit, 0)
	e := &n.entries[idx]
	added := false
	switch e.kind {
	case pLeaf:
		switch {
		case e.hash == hash && e.k.Equal(k):
			e.v = v
		case e.hash == hash:
			*e = pentry[K, V]{kind: pCollision, hash: hash, coll: []pkv[K, V]{{e.k, e.v}, {k, v}}}
			added = true
		default:
			*e = pentry[K, V]{kind: pSub, hash: e.hash, sub: pairNode(shift+pmapBits, *e, pentry[K, V]{kind: pLeaf, hash: hash, k: k, v: v}, edit)}
			added = true
		}
	case pSub:
		e.sub, added = e.sub.with(hash, k, v, shift+pmapBits, edit)
	case pCollision:
		if e.hash != hash {
			*e = pentry[K, V]{kind: pSub, hash: e.hash, sub: pairNode(shift+pmapBits, *e, pentry[K, V]{kind: pLeaf, hash: hash, k: k, v: v}, edit)}
			added = true
			break
		}
		// Collision lists may be shared with the node this one was copied from.
		coll := append([]pkv[K, V](nil), e.coll...)
		found := false
		for i := range coll {
			if coll[i].k.Equal(k) {
				coll[i].v, found = v, true
				break
			}
		}
		if !found {
			coll = append(coll, pkv[K, V]{k, v})
			added = true
		}
		e.coll = coll
	}
	return n, added
}

// without is n without k (nil when empty); false when k is absent (n is returned).
func (n *pnode[K, V]) without(hash uint64, k K, shift uint) (*pnode[K, V], V, bool) {
	var zero V
	bit := uint32(1) << pslot(hash, shift)
	if n.bitmap&bit == 0 {
		return n, zero, false
	}
	idx := pindex(n.bitmap, bit)
	e := n.entries[idx]
	switch e.kind {
	case pLeaf:
		if e.hash != hash || !e.k.Equal(k) {
			return n, zero, false
		}
		if len(n.entries) == 1 {
			return nil, e.v, true
		}
		entries := make([]pentry[K, V], 0, len(n.entries)-1)
		entries = append(append(entries, n.entries[:idx]...), n.entries[idx+1:]...)
		return &pnode[K, V]{bitmap: n.bitmap &^ bit, entries: entries}, e.v, true
	case pSub:
		sub, old, ok := e.sub.without(hash, k, shift+pmapBits)
		if !ok {
			return n, zero, false
		}
		entries := append([]pentry[K, V](nil), n.entries...)
		switch {
		case sub == nil:
			entries = append(entries[:idx], entries[idx+1:]...)
			if len(entries) == 0 {
				return nil, old, true
			}
			return &pnode[K, V]{bitmap: n.bitmap &^ bit, entries: entries}, old, true
		case len(sub.entries) == 1 && sub.entries[0].kind != pSub:
			// Collapse a sub node holding a single leaf.
			entries[idx] = sub.entries[0]
		default:
			entries[idx].sub = sub
		}
		return &pnode[K, V]{bitmap: n.bitmap, entries: entries}, old, true
	}
	if e.hash != hash {
		return n, zero, false
	}
	pos := -1
	for i, x := range e.coll {
		if x.k.Equal(k) {
			pos = i
			break
		}
	}
	if pos < 0 {
		return n, zero, false
	}
	old := e.coll[pos].v
	entries := append([]pentry[K, V](nil), n.entries...)
	coll := append(append([]pkv[K, V](nil), e.coll[:pos]...), e.coll[pos+1:]...)
	if len(coll) == 1 {
		entries[idx] = pentry[K, V]{kind: pLeaf, hash: hash, k: coll[0].k, v: coll[0].v}
	} else {
		entries[idx].coll = coll
	}
	return &pnode[K, V]{bitmap: n.bitmap, entries: entries}, old, true
}

func (n *pnode[K, V]) each(f func(hash uint64, k K, v V)) {
	for i := range n.entries {
		e := &n.entries[i]
		switch e.kind {
		case pLeaf:
			f(e.hash, e.k, e.v)
		case pSub:
			e.sub.each(f)
		default:
			for _, x := range e.coll {
				f(e.hash, x.k, x.v)
			}
		}
	}
}

// PMap is a persistent hash map (PersistentMap; its value is immutable, updates return a new
// map).
type PMap[K pkey[K], V any] struct {
	root *pnode[K, V]
	n    int
}

func (m PMap[K, V]) Len() int { return m.n }

// Same is `===`: the same underlying storage.
func (m PMap[K, V]) Same(o PMap[K, V]) bool { return m.root == o.root }

func (m PMap[K, V]) Get(k K) (V, bool) {
	if m.root == nil {
		var zero V
		return zero, false
	}
	return m.root.get(k.Hash(), k, 0)
}

func (m PMap[K, V]) Has(k K) bool { _, ok := m.Get(k); return ok }

// Put is m with k set to v.
func (m PMap[K, V]) Put(k K, v V) PMap[K, V] { return m.putEdit(k, v, nil) }

// putEdit is Put in the batch of edit: nodes the batch created are updated in place.
func (m PMap[K, V]) putEdit(k K, v V, edit *pedit) PMap[K, V] {
	if m.root == nil {
		return PMap[K, V]{&pnode[K, V]{bitmap: 1 << pslot(k.Hash(), 0), entries: []pentry[K, V]{{kind: pLeaf, hash: k.Hash(), k: k, v: v}}, edit: edit}, 1}
	}
	root, added := m.root.with(k.Hash(), k, v, 0, edit)
	if added {
		return PMap[K, V]{root, m.n + 1}
	}
	return PMap[K, V]{root, m.n}
}

// Remove is m without k, with the removed value.
func (m PMap[K, V]) Remove(k K) (PMap[K, V], V, bool) {
	if m.root == nil {
		var zero V
		return m, zero, false
	}
	root, v, ok := m.root.without(k.Hash(), k, 0)
	if !ok {
		return m, v, false
	}
	return PMap[K, V]{root, m.n - 1}, v, true
}

// Each calls f with every entry.
func (m PMap[K, V]) Each(f func(K, V)) {
	if m.root != nil {
		m.root.each(func(_ uint64, k K, v V) { f(k, v) })
	}
}

// Keys are the keys of m.
func (m PMap[K, V]) Keys() []K {
	out := make([]K, 0, m.n)
	m.Each(func(k K, _ V) { out = append(out, k) })
	return out
}

// MergeFrom is m with all entries of o, combining values of keys present in both with
// combine(mine, theirs). Subtrees shared with o are skipped, which is only correct when
// combine(v, v) == v (putAll and set unions).
func (m PMap[K, V]) MergeFrom(o PMap[K, V], combine func(V, V) V) PMap[K, V] {
	return m.mergeFromEdit(o, combine, nil)
}

// mergeFromEdit is MergeFrom in the batch of edit: nodes the batch created are updated in
// place, so merging many maps into one copies each node at most once.
func (m PMap[K, V]) mergeFromEdit(o PMap[K, V], combine func(V, V) V, edit *pedit) PMap[K, V] {
	if o.root == m.root || o.n == 0 {
		return m
	}
	if m.n == 0 {
		return o
	}
	added := 0
	root := mergeNode(m.root, o.root, 0, combine, &added, edit)
	return PMap[K, V]{root, m.n + added}
}

func mergeNode[K pkey[K], V any](mine, theirs *pnode[K, V], shift uint, combine func(V, V) V, added *int, edit *pedit) *pnode[K, V] {
	if mine == theirs {
		return mine
	}
	for i := range theirs.entries {
		e := &theirs.entries[i]
		switch e.kind {
		case pSub:
			bit := uint32(1) << pslot(e.sub.firstHash(), shift)
			if mine.bitmap&bit != 0 {
				idx := pindex(mine.bitmap, bit)
				if m := mine.entries[idx]; m.kind == pSub {
					if m.sub == e.sub {
						continue
					}
					sub := mergeNode(m.sub, e.sub, shift+pmapBits, combine, added, edit)
					if sub != m.sub {
						mine = mine.editable(edit, 0)
						mine.entries[idx].sub = sub
					}
					continue
				}
			}
			e.sub.each(func(h uint64, k K, v V) { mine = mergeOne(mine, h, k, v, shift, combine, added, edit) })
		case pLeaf:
			mine = mergeOne(mine, e.hash, e.k, e.v, shift, combine, added, edit)
		default:
			for _, x := range e.coll {
				mine = mergeOne(mine, e.hash, x.k, x.v, shift, combine, added, edit)
			}
		}
	}
	return mine
}

func mergeOne[K pkey[K], V any](mine *pnode[K, V], hash uint64, k K, v V, shift uint, combine func(V, V) V, added *int, edit *pedit) *pnode[K, V] {
	nv := v
	if existing, ok := mine.get(hash, k, shift); ok {
		nv = combine(existing, v)
	} else {
		*added++
	}
	n, _ := mine.with(hash, k, nv, shift, edit)
	return n
}

func (n *pnode[K, V]) firstHash() uint64 {
	e := &n.entries[0]
	if e.kind == pSub {
		return e.sub.firstHash()
	}
	return e.hash
}

// ForEachDiff calls f with every key whose entry differs between m and o (present in only one
// of them, or with values unequal by eq). Subtrees shared by both maps are skipped.
func (m PMap[K, V]) ForEachDiff(o PMap[K, V], eq func(V, V) bool, f func(K)) {
	switch {
	case m.root == nil && o.root == nil:
	case o.root == nil:
		m.root.each(func(_ uint64, k K, _ V) { f(k) })
	case m.root == nil:
		o.root.each(func(_ uint64, k K, _ V) { f(k) })
	default:
		diffNode(m.root, o.root, eq, f)
	}
}

func diffNode[K pkey[K], V any](a, b *pnode[K, V], eq func(V, V) bool, f func(K)) {
	if a == b {
		return
	}
	for bs := a.bitmap | b.bitmap; bs != 0; bs &= bs - 1 {
		bit := bs & -bs
		var ea, eb *pentry[K, V]
		if a.bitmap&bit != 0 {
			ea = &a.entries[pindex(a.bitmap, bit)]
		}
		if b.bitmap&bit != 0 {
			eb = &b.entries[pindex(b.bitmap, bit)]
		}
		switch {
		case ea != nil && eb != nil && ea.kind == pSub && eb.kind == pSub:
			diffNode(ea.sub, eb.sub, eq, f)
		case eb == nil:
			ea.eachKey(f)
		case ea == nil:
			eb.eachKey(f)
		case ea.kind == pLeaf:
			// The leaves of a, then those of b with other keys.
			if v, ok := eb.find(ea.k); !ok || !eq(ea.v, v) {
				f(ea.k)
			}
			eb.eachKey(func(k K) {
				if !k.Equal(ea.k) {
					f(k)
				}
			})
		case eb.kind == pLeaf:
			ea.each(func(k K, v V) {
				if !k.Equal(eb.k) || !eq(v, eb.v) {
					f(k)
				}
			})
			if _, ok := ea.find(eb.k); !ok {
				f(eb.k)
			}
		default:
			ea.each(func(k K, v V) {
				if w, ok := eb.find(k); !ok || !eq(v, w) {
					f(k)
				}
			})
			eb.eachKey(func(k K) {
				if _, ok := ea.find(k); !ok {
					f(k)
				}
			})
		}
	}
}

// each calls f with the entries under e.
func (e *pentry[K, V]) each(f func(K, V)) {
	switch e.kind {
	case pLeaf:
		f(e.k, e.v)
	case pCollision:
		for _, x := range e.coll {
			f(x.k, x.v)
		}
	default:
		for i := range e.sub.entries {
			e.sub.entries[i].each(f)
		}
	}
}

func (e *pentry[K, V]) eachKey(f func(K)) { e.each(func(k K, _ V) { f(k) }) }

// find is the value of k under e (a linear search: only used for small subtrees of diffs).
func (e *pentry[K, V]) find(k K) (V, bool) {
	var out V
	found := false
	e.each(func(x K, v V) {
		if !found && x.Equal(k) {
			out, found = v, true
		}
	})
	return out, found
}

// PSet is a persistent hash set.
type PSet[K pkey[K]] = PMap[K, struct{}]

// equality is how PVec compares its elements (a zero-size strategy).
type equality[T any] interface{ eq(a, b T) bool }

// byValue compares with ==.
type byValue[T comparable] struct{}

func (byValue[T]) eq(a, b T) bool { return a == b }

// byEqual compares with the elements' Equal method (structural equality).
type byEqual[T interface{ Equal(T) bool }] struct{}

func (byEqual[T]) eq(a, b T) bool { return a.Equal(b) }

// PVec is an immutable slice: the insertion ordered sets (PersistentOrderedSet) and lists
// (PersistentList) of the logic system. Values are never mutated after construction.
type PVec[T any, Q equality[T]] struct{ p *[]T }

func pvecOf[T any, Q equality[T]](xs ...T) PVec[T, Q] {
	if len(xs) == 0 {
		return PVec[T, Q]{}
	}
	s := append([]T(nil), xs...)
	return PVec[T, Q]{&s}
}

// pvecOwned wraps xs without copying (xs must not be used afterwards).
func pvecOwned[T any, Q equality[T]](xs []T) PVec[T, Q] {
	if len(xs) == 0 {
		return PVec[T, Q]{}
	}
	return PVec[T, Q]{&xs}
}

func (v PVec[T, Q]) Items() []T {
	if v.p == nil {
		return nil
	}
	return *v.p
}

func (v PVec[T, Q]) Len() int { return len(v.Items()) }

// Same is `===`.
func (v PVec[T, Q]) Same(o PVec[T, Q]) bool { return v.p == o.p }

func (v PVec[T, Q]) Equal(o PVec[T, Q]) bool {
	if v.p == o.p {
		return true
	}
	a, b := v.Items(), o.Items()
	if len(a) != len(b) {
		return false
	}
	var q Q
	for i := range a {
		if !q.eq(a[i], b[i]) {
			return false
		}
	}
	return true
}

func (v PVec[T, Q]) Contains(t T) bool {
	var q Q
	for _, x := range v.Items() {
		if q.eq(x, t) {
			return true
		}
	}
	return false
}

// Pushed is list `adding`.
func (v PVec[T, Q]) Pushed(t T) PVec[T, Q] {
	s := append(append(make([]T, 0, v.Len()+1), v.Items()...), t)
	return PVec[T, Q]{&s}
}

// SetAddingAll is ordered-set addingAll: v itself (same storage) when nothing was added.
func (v PVec[T, Q]) SetAddingAll(items []T) PVec[T, Q] {
	var q Q
	var out []T
	copied := false
	for _, t := range items {
		present := false
		if copied {
			for _, x := range out {
				if q.eq(x, t) {
					present = true
					break
				}
			}
		} else {
			present = v.Contains(t)
		}
		if !present {
			if !copied {
				out, copied = append([]T(nil), v.Items()...), true
			}
			out = append(out, t)
		}
	}
	if !copied {
		return v
	}
	return PVec[T, Q]{&out}
}

// SetAdding is ordered-set adding.
func (v PVec[T, Q]) SetAdding(t T) PVec[T, Q] { return v.SetAddingAll([]T{t}) }

func (v PVec[T, Q]) SetContainsAll(other []T) bool {
	for _, t := range other {
		if !v.Contains(t) {
			return false
		}
	}
	return true
}
