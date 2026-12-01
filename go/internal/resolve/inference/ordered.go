package inference

import "slices"

// orderedMap is an insertion ordered map (the upstream LinkedHashMap / IndexMap): inserting
// an existing key keeps its position; Remove shifts the later entries (shift_remove). Small
// maps (the common case) are searched linearly; the index map is built past smallMapLimit
// entries.
type orderedMap[K comparable, V any] struct {
	keys   []K
	values []V
	index  map[K]int
}

const smallMapLimit = 8

func (m *orderedMap[K, V]) Len() int { return len(m.keys) }

func (m *orderedMap[K, V]) find(k K) int {
	if m.index != nil {
		if i, ok := m.index[k]; ok {
			return i
		}
		return -1
	}
	for i, x := range m.keys {
		if x == k {
			return i
		}
	}
	return -1
}

func (m *orderedMap[K, V]) Get(k K) (V, bool) {
	if i := m.find(k); i >= 0 {
		return m.values[i], true
	}
	var zero V
	return zero, false
}

func (m *orderedMap[K, V]) Has(k K) bool { return m.find(k) >= 0 }

// Put inserts or replaces; whether the key was new.
func (m *orderedMap[K, V]) Put(k K, v V) bool {
	if i := m.find(k); i >= 0 {
		m.values[i] = v
		return false
	}
	m.keys = append(m.keys, k)
	m.values = append(m.values, v)
	switch {
	case m.index != nil:
		m.index[k] = len(m.keys) - 1
	case len(m.keys) > smallMapLimit:
		m.index = make(map[K]int, 2*len(m.keys))
		for i, x := range m.keys {
			m.index[x] = i
		}
	}
	return true
}

// Remove removes k keeping the order of the others (shift_remove).
func (m *orderedMap[K, V]) Remove(k K) (V, bool) {
	i := m.find(k)
	var zero V
	if i < 0 {
		return zero, false
	}
	v := m.values[i]
	copy(m.keys[i:], m.keys[i+1:])
	copy(m.values[i:], m.values[i+1:])
	m.keys = m.keys[:len(m.keys)-1]
	m.values[len(m.values)-1] = zero
	m.values = m.values[:len(m.values)-1]
	if m.index != nil {
		delete(m.index, k)
		for j := i; j < len(m.keys); j++ {
			m.index[m.keys[j]] = j
		}
	}
	return v, true
}

func (m *orderedMap[K, V]) Clear() {
	clear(m.values)
	m.keys, m.values = m.keys[:0], m.values[:0]
	m.index = nil
}

// Keys are the keys in order (not to be mutated).
func (m *orderedMap[K, V]) Keys() []K { return m.keys }

// Values are the values in order (not to be mutated in length).
func (m *orderedMap[K, V]) Values() []V { return m.values }

// orderedSet is an insertion ordered set (IndexSet): the keys of an orderedMap without values
// (32 bytes instead of 56: a constraint storage has one per system).
type orderedSet[K comparable] struct {
	keys  []K
	index map[K]int // built past smallMapLimit keys
}

func (s *orderedSet[K]) Len() int { return len(s.keys) }

func (s *orderedSet[K]) find(k K) int {
	if s.index != nil {
		if i, ok := s.index[k]; ok {
			return i
		}
		return -1
	}
	for i, x := range s.keys {
		if x == k {
			return i
		}
	}
	return -1
}

func (s *orderedSet[K]) Has(k K) bool { return s.find(k) >= 0 }

// Add inserts k unless present; whether it was new.
func (s *orderedSet[K]) Add(k K) bool {
	if s.find(k) >= 0 {
		return false
	}
	s.keys = append(s.keys, k)
	switch {
	case s.index != nil:
		s.index[k] = len(s.keys) - 1
	case len(s.keys) > smallMapLimit:
		s.index = make(map[K]int, 2*len(s.keys))
		for i, x := range s.keys {
			s.index[x] = i
		}
	}
	return true
}

// Remove removes k keeping the order of the others (shift_remove).
func (s *orderedSet[K]) Remove(k K) {
	i := s.find(k)
	if i < 0 {
		return
	}
	s.keys = slices.Delete(s.keys, i, i+1)
	if s.index != nil {
		delete(s.index, k)
		for j := i; j < len(s.keys); j++ {
			s.index[s.keys[j]] = j
		}
	}
}

func (s *orderedSet[K]) Items() []K { return s.keys }

func (s *orderedSet[K]) Clear() {
	s.keys = s.keys[:0]
	s.index = nil
}

func (s *orderedSet[K]) clone() *orderedSet[K] {
	c := &orderedSet[K]{}
	for _, k := range s.keys {
		c.Add(k)
	}
	return c
}
