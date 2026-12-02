package towerdata

import "iter"

// plist is a persistent list stored innermost first: a version is its innermost node, and
// versions derived from one share its nodes. Pushing allocates one node and never copies;
// replacing an element rebuilds only the nodes inside it. Nodes never change once linked, so a
// pointer to an element stays valid as long as anything holds it, and versions are safe to share
// between goroutines (a class's context used by bodies on several of them).
//
// Tower data contexts used persistent slices before: a version appended in place when it was
// the newest one, but sibling scopes (statements of a block, members of a class) and every
// local variable (a replaced last local scope) copied the whole array: 206k copies on Exposed.
type plist[T any] struct {
	top *pnode[T]
	n   int
}

type pnode[T any] struct {
	v    T
	next *pnode[T] // the next outer element
}

// Len is the number of elements.
func (l plist[T]) Len() int { return l.n }

// push is a version with v as the new innermost element; the node holds v (its address is
// stable).
func (l plist[T]) push(v T) (plist[T], *pnode[T]) {
	node := &pnode[T]{v: v, next: l.top}
	return plist[T]{node, l.n + 1}, node
}

// innermost is the innermost element (false: empty).
func (l plist[T]) innermost() (*T, bool) {
	if l.top == nil {
		return nil, false
	}
	return &l.top.v, true
}

// innerFirst yields the elements, innermost first.
func (l plist[T]) innerFirst() iter.Seq[*T] {
	return func(yield func(*T) bool) {
		for n := l.top; n != nil; n = n.next {
			if !yield(&n.v) {
				return
			}
		}
	}
}

// replacedInnermost is a version with the innermost element for which match holds replaced by
// v (the elements inside it are relinked, their values unchanged); false: no element matches.
func (l plist[T]) replacedInnermost(match func(*T) bool, v T) (plist[T], bool) {
	var buf [8]*pnode[T]
	inside := buf[:0]
	for n := l.top; n != nil; n = n.next {
		if !match(&n.v) {
			inside = append(inside, n)
			continue
		}
		r := &pnode[T]{v: v, next: n.next}
		for i := len(inside) - 1; i >= 0; i-- {
			r = &pnode[T]{v: inside[i].v, next: r}
		}
		return plist[T]{r, l.n}, true
	}
	return l, false
}

// plistOf is the list of xs (outermost first).
func plistOf[T any](xs []T) plist[T] {
	var l plist[T]
	for _, x := range xs {
		l, _ = l.push(x)
	}
	return l
}

// outerFirst is the elements as a new slice, outermost first (tests and rare callers).
func (l plist[T]) outerFirst() []T {
	out := make([]T, l.n)
	i := l.n
	for n := l.top; n != nil; n = n.next {
		i--
		out[i] = n.v
	}
	return out
}
