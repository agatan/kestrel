package dfa

// Port of Flow.kt via crates/ktrs_resolve/src/dfa/flow.rs. A Flow is a value of persistent
// maps: forking copies the handles, and a PersistentFlow is a frozen flow (identity by pointer).

type (
	statementMap   = PMap[DataFlowVariable, TypeStatement]
	implicationMap = PMap[DataFlowVariable, implicationVec]
	realSet        = PSet[*RealVariable]
)

// Flow is the state shared by PersistentFlow and MutableFlow.
type Flow struct {
	previous               *PersistentFlow
	level                  uint32
	approvedTypeStatements statementMap
	implications           implicationMap
	// assignmentIndex: a RealVariable with its assignment index at an execution point forms an
	// SSA value.
	assignmentIndex PMap[*RealVariable, int32]
	// directAliasMap maps each member of an alias set to its representative,
	// backwardsAliasMap the representative to the rest of the set.
	directAliasMap    PMap[*RealVariable, *RealVariable]
	backwardsAliasMap PMap[*RealVariable, realVarVec]
	oneWayAliasMap    PMap[*RealVariable, realVarVec]
	realVariables     PMap[*RealVariable, *RealVariable]
	memberVariables   PMap[*RealVariable, realSet]
}

// PersistentFlow is PersistentFlow (immutable; identity by pointer).
type PersistentFlow struct{ Flow }

// MutableFlow is MutableFlow.
type MutableFlow struct{ Flow }

func NewMutableFlow() *MutableFlow { return &MutableFlow{} }

// FlowSlab hands out flows from chunks: a graph makes one flow per node, all as long-lived as
// the graph (frozen flows reuse their object, see Freeze). Used by one goroutine at a time.
type FlowSlab struct{ chunk []MutableFlow }

const flowSlabChunk = 128

// flow is an empty mutable flow (s may be nil).
func (s *FlowSlab) flow() *MutableFlow {
	if s == nil {
		return &MutableFlow{}
	}
	if len(s.chunk) == 0 {
		s.chunk = make([]MutableFlow, flowSlabChunk)
	}
	f := &s.chunk[0]
	s.chunk = s.chunk[1:]
	return f
}

// fork is p.Fork() from the slab.
func (s *FlowSlab) fork(p *PersistentFlow) *MutableFlow {
	f := s.flow()
	f.Flow = p.Flow
	f.previous = p
	return f
}

// KnownVariables is knownVariables.
func (f *Flow) KnownVariables() []DataFlowVariable {
	out := f.approvedTypeStatements.Keys()
	f.directAliasMap.Each(func(k, _ *RealVariable) {
		v := RealDFV(k)
		if !f.approvedTypeStatements.Has(v) {
			out = append(out, v)
		}
	})
	return out
}

// UnwrapVariable is unwrapVariable(DataFlowVariable).
func (f *Flow) UnwrapVariable(v DataFlowVariable) DataFlowVariable {
	if v.Real != nil {
		return RealDFV(f.UnwrapRealVariable(v.Real))
	}
	return v
}

// UnwrapRealVariable is unwrapVariable(RealVariable).
func (f *Flow) UnwrapRealVariable(v *RealVariable) *RealVariable {
	if u, ok := f.directAliasMap.Get(v); ok {
		return u
	}
	return v
}

// TypeStatementWithOneWayData is getTypeStatementWithOneWayData: all smart cast information
// for v, including smart casts from one-way aliases to it.
func (f *Flow) TypeStatementWithOneWayData(v DataFlowVariable) (TypeStatement, bool) {
	unwrapped := f.UnwrapVariable(v)
	own, hasOwn := f.approvedTypeStatements.Get(unwrapped)
	var oneWay []TypeStatement
	if unwrapped.Real != nil {
		oneWay = f.transitiveClosure(unwrapped.Real, oneWay)
	}
	if len(oneWay) == 0 {
		if !hasOwn {
			return TypeStatement{}, false
		}
		return own.WithVariable(v), true
	}
	combined := NewTypeStatement(v)
	if hasOwn {
		combined.AddAll(own)
	}
	for _, s := range oneWay {
		combined.AddAll(s)
	}
	return combined, true
}

func (f *Flow) transitiveClosure(over *RealVariable, to []TypeStatement) []TypeStatement {
	aliases, ok := f.oneWayAliasMap.Get(over)
	if !ok {
		return to
	}
	for _, a := range aliases.Items() {
		if s, ok := f.approvedTypeStatements.Get(RealDFV(a)); ok {
			to = append(to, s)
		}
		to = f.transitiveClosure(a, to)
	}
	return to
}

// TypeStatement is getTypeStatement.
func (f *Flow) TypeStatement(v DataFlowVariable) (TypeStatement, bool) {
	s, ok := f.approvedTypeStatements.Get(f.UnwrapVariable(v))
	if !ok {
		return TypeStatement{}, false
	}
	return s.WithVariable(v), true
}

// Implications is getImplications.
func (f *Flow) Implications(v DataFlowVariable) (implicationVec, bool) { return f.implications.Get(v) }

// aliasUnwrapFn is the unwrapAlias of getVariable / remember (nil aborts).
type aliasUnwrapFn func(f *Flow, v *RealVariable, inReceivers bool) *RealVariable

// Variable is getVariable(fir, unwrapAlias, unwrapAliasInReceivers): unknown real variables are
// created but not remembered.
func (f *Flow) Variable(h Host, fir ExprRef, unwrapAlias aliasUnwrapFn) (DataFlowVariable, bool) {
	return dataFlowVariableOf(h, fir, func(v *RealVariable, inReceivers bool) *RealVariable {
		if k, ok := f.RealVariableIfKnown(v); ok {
			v = k
		}
		return unwrapAlias(f, v, inReceivers)
	})
}

// VariableIfKnown is getVariableIfKnown(fir, ...): only real variables known by this flow.
func (f *Flow) VariableIfKnown(h Host, fir ExprRef, unwrapAlias aliasUnwrapFn) (DataFlowVariable, bool) {
	return dataFlowVariableOf(h, fir, func(v *RealVariable, inReceivers bool) *RealVariable {
		k, ok := f.RealVariableIfKnown(v)
		if !ok {
			return nil
		}
		return unwrapAlias(f, k, inReceivers)
	})
}

// RealVariableIfKnown is getVariableIfKnown(RealVariable).
func (f *Flow) RealVariableIfKnown(v *RealVariable) (*RealVariable, bool) {
	return f.realVariables.Get(v)
}

// AllVariablesForDebug is allVariablesForDebug.
func (f *Flow) AllVariablesForDebug() []DataFlowVariable {
	out := f.KnownVariables()
	push := func(v DataFlowVariable) {
		for _, x := range out {
			if x.Equal(v) {
				return
			}
		}
		out = append(out, v)
	}
	f.implications.Each(func(k DataFlowVariable, imps implicationVec) {
		push(k)
		for _, i := range imps.Items() {
			push(i.Effect.Variable())
		}
	})
	return out
}

func (p *PersistentFlow) Level() uint32 { return p.level }

// LowestCommonAncestor is lowestCommonAncestor (false: none).
func (p *PersistentFlow) LowestCommonAncestor(o *PersistentFlow) (*PersistentFlow, bool) {
	left, right := p, o
	for left.level > right.level {
		if left = left.previous; left == nil {
			return nil, false
		}
	}
	for right.level > left.level {
		if right = right.previous; right == nil {
			return nil, false
		}
	}
	for left != right {
		left, right = left.previous, right.previous
		if left == nil || right == nil {
			return nil, false
		}
	}
	return left, true
}

// Fork is fork().
func (p *PersistentFlow) Fork() *MutableFlow {
	f := p.Flow
	f.previous = p
	return &MutableFlow{f}
}

// Freeze is freeze() (m must not be used afterwards).
// The flow is reused in place (MutableFlow and PersistentFlow are the same Flow): no copy.
func (m *MutableFlow) Freeze() *PersistentFlow {
	if m.previous != nil {
		m.level = m.previous.level + 1
	} else {
		m.level = 0
	}
	return (*PersistentFlow)(m)
}

// Remember is remember(fir, unwrapAlias, unwrapAliasInReceivers): unknown real variables are
// added to the set of known variables.
func (m *MutableFlow) Remember(h Host, fir ExprRef, unwrapAlias aliasUnwrapFn) (DataFlowVariable, bool) {
	return dataFlowVariableOf(h, fir, func(v *RealVariable, inReceivers bool) *RealVariable {
		return unwrapAlias(&m.Flow, m.rememberWithReceivers(v), inReceivers)
	})
}

// RememberVariable is remember(RealVariable).
func (m *MutableFlow) RememberVariable(v *RealVariable) *RealVariable {
	return m.rememberWithReceivers(v.mapReceivers(m.RememberVariable))
}

func (m *MutableFlow) rememberWithReceivers(v *RealVariable) *RealVariable {
	if k, ok := m.realVariables.Get(v); ok {
		return k
	}
	if d := v.dispatchReceiver; d != nil {
		m.memberVariables = addToSet(m.memberVariables, d, v)
	}
	if e := v.extensionReceiver; e != nil {
		m.memberVariables = addToSet(m.memberVariables, e, v)
	}
	m.realVariables = m.realVariables.Put(v, v)
	return v
}

// replaceReceiverReferencesInMembers is replaceReceiverReferencesInMembers(from, to,
// processMember): the third argument of processMember is the member with from replaced by to in
// its receivers (nil when to is nil).
func (m *MutableFlow) replaceReceiverReferencesInMembers(from, to *RealVariable, processMember func(m *MutableFlow, member, remapped *RealVariable)) {
	set, ok := m.memberVariables.Get(from)
	if !ok {
		return
	}
	for _, member := range set.Keys() {
		var remapped *RealVariable
		if to != nil {
			remapped = m.rememberWithReceivers(member.mapReceivers(func(r *RealVariable) *RealVariable {
				if r.Equal(from) {
					return to
				}
				return r
			}))
		}
		processMember(m, member, remapped)
	}
}

func addToSet(m PMap[*RealVariable, realSet], key, value *RealVariable) PMap[*RealVariable, realSet] {
	existing, _ := m.Get(key)
	if existing.Has(value) {
		return m
	}
	return m.Put(key, existing.Put(value, struct{}{}))
}
