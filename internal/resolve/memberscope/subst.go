package memberscope

// Substitutors used by member scopes (port of scopes/member/subst.rs): ConeSubstitutor.Empty,
// ConeSubstitutorByMap, ConeRawScopeSubstitutor and their ChainedSubstitutors, interned so that
// equal chains are the same pointer (scope cache keys contain the substitutor, like upstream's
// ConeSubstitutionScopeKey data class). ChainedSubstitutor(a, ChainedSubstitutor(b, c)) and
// ChainedSubstitutor(ChainedSubstitutor(a, b), c) behave identically, so a chain is flat.

import (
	"encoding/binary"
	"sync"

	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// link is one link of a chain: a ConeSubstitutorByMap or (raw) the ConeRawScopeSubstitutor of a
// raw type's member scope.
type link struct {
	m   *ts.ConeSubstitutorByMap
	raw bool
}

func (l link) substituteOrNull(c ts.Context, t sema.TypeId) (sema.TypeId, bool) {
	if l.raw {
		return firjava.RawScopeSubstitutor.SubstituteOrNull(c, t)
	}
	return l.m.SubstituteOrNull(c, t)
}

func (l link) substituteArgument(c ts.Context, p sema.Projection, index int) (sema.Projection, bool) {
	if l.raw {
		return firjava.RawScopeSubstitutor.SubstituteArgument(c, p, index)
	}
	return l.m.SubstituteArgument(c, p, index)
}

// Substitutor is an interned chain of links; EmptySubstitutor (no links) is
// ConeSubstitutor.Empty. Compare substitutors by pointer.
type Substitutor struct {
	chain       []link
	hasCaptured bool
}

var (
	substitutorsMu sync.Mutex
	substitutors   = map[string]*Substitutor{}
	// EmptySubstitutor is ConeSubstitutor.Empty.
	EmptySubstitutor = &Substitutor{}
)

func substitutorKey(chain []link) string {
	var b []byte
	for _, l := range chain {
		if l.raw {
			b = append(b, 'R')
			continue
		}
		b = append(b, 'M')
		b = binary.AppendUvarint(b, uint64(len(l.m.Substitution)))
		for _, p := range l.m.Substitution {
			b = binary.AppendUvarint(b, uint64(p.Param))
			b = binary.AppendUvarint(b, uint64(p.Type))
		}
	}
	return string(b)
}

func internSubstitutor(chain []link) *Substitutor {
	if len(chain) == 0 {
		return EmptySubstitutor
	}
	k := substitutorKey(chain)
	substitutorsMu.Lock()
	defer substitutorsMu.Unlock()
	if s, ok := substitutors[k]; ok {
		return s
	}
	s := &Substitutor{chain: chain}
	for _, l := range chain {
		if l.m != nil {
			for _, p := range l.m.Substitution {
				if ts.HasCapture(p.Type) {
					s.hasCaptured = true
				}
			}
		}
	}
	substitutors[k] = s
	return s
}

// SubstitutorByMap is substitutorByMap(substitution, session, allowIdenticalSubstitution).
func SubstitutorByMap(substitution []ts.ParamSubstitution, allowIdentical bool) *Substitutor {
	m := ts.CreateSubstitutorByMap(substitution, allowIdentical)
	if m == nil {
		return EmptySubstitutor
	}
	return internSubstitutor([]link{{m: m}})
}

// ChainOfMaps is a ChainedSubstitutor of ConeSubstitutorByMaps applied in order.
func ChainOfMaps(maps []*ts.ConeSubstitutorByMap) *Substitutor {
	chain := make([]link, len(maps))
	for i, m := range maps {
		chain[i] = link{m: m}
	}
	return internSubstitutor(chain)
}

// RawSubstitutor is ConeRawScopeSubstitutor(useSiteSession).
var rawSubstitutor = sync.OnceValue(func() *Substitutor { return internSubstitutor([]link{{raw: true}}) })

func RawSubstitutor() *Substitutor { return rawSubstitutor() }

// IsEmpty is this == ConeSubstitutor.Empty.
func (s *Substitutor) IsEmpty() bool { return len(s.chain) == 0 }

// Chain is first.chain(second): s is applied first.
func (s *Substitutor) Chain(second *Substitutor) *Substitutor {
	if second.IsEmpty() {
		return s
	}
	if s.IsEmpty() {
		return second
	}
	return internSubstitutor(append(append([]link(nil), s.chain...), second.chain...))
}

// HasCapturedTypes: a substituted type contains a captured type. Such substitutors come from
// capturing a type with projections (createSubstitutionForScope); every capture is a fresh
// type, so the resulting scopes are never shared between call sites.
func (s *Substitutor) HasCapturedTypes() bool { return s.hasCaptured }

// SubstituteOrNull is ChainedSubstitutor.substituteOrNull folded over the chain.
func (s *Substitutor) SubstituteOrNull(c ts.Context, t sema.TypeId) (sema.TypeId, bool) {
	cur, has := t, false
	for _, l := range s.chain {
		if r, ok := l.substituteOrNull(c, cur); ok {
			cur, has = r, true
		}
	}
	return cur, has
}

func (s *Substitutor) SubstituteArgument(c ts.Context, p sema.Projection, index int) (sema.Projection, bool) {
	cur, has := p, false
	for _, l := range s.chain {
		if r, ok := l.substituteArgument(c, cur, index); ok {
			cur, has = r, true
		}
	}
	return cur, has
}

// SubstituteOrSelf is substituteOrSelf(type).
func (s *Substitutor) SubstituteOrSelf(c ts.Context, t sema.TypeId) sema.TypeId {
	if r, ok := s.SubstituteOrNull(c, t); ok {
		return r
	}
	return t
}

var _ ts.Substitutor = (*Substitutor)(nil)
