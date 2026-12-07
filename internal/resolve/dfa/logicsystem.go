package dfa

// Port of LogicSystem.kt via crates/kestrel_resolve/src/dfa/logic_system.rs. The logic system is
// stateless: the type context and the visibility check come from the host.

import (
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// isAcceptableForSmartcast is isAcceptableForSmartcast (the FirDataFlowAnalyzer override).
func isAcceptableForSmartcast(h Host, t sema.TypeId) bool {
	if ts.IsNullableNothing(t) {
		return false
	}
	x := h.Ctx()
	d := t.Value()
	switch d.Kind {
	case sema.KClass:
		e := x.FullyExpandedType(t)
		if e.Kind() != sema.KClass {
			return false
		}
		if _, ok := x.Env.ClassInfo(e.ClassId()); !ok {
			return false
		}
		visible, known := h.IsClassVisibleForSmartcast(e.ClassId())
		return !known || visible
	case sema.KTypeParameter:
		for _, b := range x.Env.TypeParameterBounds(d.Param) {
			if !isAcceptableForSmartcast(h, b) {
				return false
			}
		}
		return true
	case sema.KFlexible, sema.KDynamic:
		return isAcceptableForSmartcast(h, d.Lower) && isAcceptableForSmartcast(h, d.Upper)
	case sema.KIntersection:
		for _, y := range d.Types() {
			if !isAcceptableForSmartcast(h, y) {
				return false
			}
		}
		return true
	case sema.KDefinitelyNotNull:
		return isAcceptableForSmartcast(h, d.Lower)
	case sema.KCaptured:
		if !d.Constructor.HasSupertypes() {
			return false
		}
		for _, y := range d.Constructor.Supertypes() {
			if !isAcceptableForSmartcast(h, y) {
				return false
			}
		}
		return true
	case sema.KIntegerLiteral:
		return true
	}
	// Error types are class-like types whose symbol cannot be found; stubs and variables.
	return false
}

// JoinFlow is joinFlow(flows, statementFlows, union).
// The new flow comes from slab (nil: allocated on its own).
func JoinFlow(h Host, slab *FlowSlab, flows, statementFlows []*PersistentFlow, union bool) *MutableFlow {
	switch len(flows) {
	case 0:
		return slab.flow()
	case 1:
		return slab.fork(flows[0])
	}
	// If you're debugging this panic, most likely cause is that a node is not marked as dead
	// when all its input edges are dead.
	common := lowestCommonAncestorOf(flows)
	result := slab.fork(common)
	// The maps of result are only updated by this join until it returns: one edit batch lets
	// them update the nodes they copied in place.
	edit := new(pedit)
	mergeVariables(result, flows, edit)
	mergeAssignments(result, flows)
	if union {
		copyNonConflictingAliases(result, flows, common)
	} else {
		copyCommonAliases(result, flows)
	}
	copyStatements(h, result, statementFlows, common, union, edit)
	copyImplications(result, statementFlows)
	return result
}

// lowestCommonAncestorOf is flows.reduce(::lowestCommonAncestor). Joins of many flows (the exit
// of a function with many returns) remember the flows already walked: every one of them
// descends from the current ancestor, so a walk that reaches one stops there, and the total
// walk is linear in the flows passed instead of quadratic.
func lowestCommonAncestorOf(flows []*PersistentFlow) *PersistentFlow {
	common := flows[0]
	if len(flows) == 2 {
		c, ok := common.LowestCommonAncestor(flows[1])
		if !ok {
			panic("dfa: no common ancestor of flows")
		}
		return c
	}
	visited := map[*PersistentFlow]struct{}{}
next:
	for _, f := range flows[1:] {
		x := f
		for x.level > common.level {
			if _, ok := visited[x]; ok {
				continue next
			}
			visited[x] = struct{}{}
			if x = x.previous; x == nil {
				panic("dfa: no common ancestor of flows")
			}
		}
		c, ok := common.LowestCommonAncestor(x)
		if !ok {
			panic("dfa: no common ancestor of flows")
		}
		common = c
	}
	return common
}

// AddLocalVariableAlias is addLocalVariableAlias.
func AddLocalVariableAlias(f *MutableFlow, alias, underlying *RealVariable) {
	if underlying.Equal(alias) {
		return // x = x
	}
	f.directAliasMap = f.directAliasMap.Put(alias, underlying)
	set, ok := f.backwardsAliasMap.Get(underlying)
	if ok {
		set = set.SetAdding(alias)
	} else {
		set = pvecOf[*RealVariable, byEqual[*RealVariable]](alias)
	}
	f.backwardsAliasMap = f.backwardsAliasMap.Put(underlying, set)
}

// AddOneWayAlias is addOneWayAlias.
func AddOneWayAlias(f *MutableFlow, alias, underlying *RealVariable) {
	if underlying.Equal(alias) {
		return
	}
	set, ok := f.oneWayAliasMap.Get(underlying)
	if ok {
		set = set.SetAdding(alias)
	} else {
		set = pvecOf[*RealVariable, byEqual[*RealVariable]](alias)
	}
	f.oneWayAliasMap = f.oneWayAliasMap.Put(underlying, set)
}

// CopyImplicationsForOneWayAlias is copyImplicationsForOneWayAlias.
func CopyImplicationsForOneWayAlias(f *MutableFlow, alias, underlying *RealVariable) {
	if underlying.Equal(alias) {
		return
	}
	imps, ok := f.implications.Get(RealDFV(underlying))
	if !ok {
		return
	}
	for _, i := range imps.Items() {
		AddImplication(f, Implication{OperationStatement{RealDFV(alias), i.Condition.Operation}, i.Effect})
	}
}

// AddTypeStatement is addTypeStatement: the new statement if anything changed.
func AddTypeStatement(f *MutableFlow, s TypeStatement) (TypeStatement, bool) {
	if s.IsEmpty() {
		return TypeStatement{}, false
	}
	v := s.Variable
	n := s
	if old, ok := f.approvedTypeStatements.Get(v); ok {
		upper := old.Upper.SetAddingAll(s.Upper.Items())
		lower := old.Lower.SetAddingAll(s.Lower.Items())
		if upper.Same(old.Upper) && lower.Same(old.Lower) {
			return TypeStatement{}, false
		}
		n = TypeStatement{Variable: v, Upper: upper, Lower: lower}
	}
	f.approvedTypeStatements = f.approvedTypeStatements.Put(v, n)
	return n, true
}

// AddTypeStatements is addTypeStatements.
func AddTypeStatements(f *MutableFlow, statements *TypeStatements) []TypeStatement {
	var out []TypeStatement
	for _, s := range statements.Values() {
		if n, ok := AddTypeStatement(f, s); ok {
			out = append(out, n)
		}
	}
	return out
}

// AddImplication is addImplication.
func AddImplication(f *MutableFlow, i Implication) {
	e := i.Effect
	var redundant bool
	if e.IsType {
		redundant = e.Type.IsEmpty() || containsAlready(&f.Flow, e.Type)
	} else {
		redundant = e.Operation.Equal(i.Condition) || (e.Operation.Variable.IsSynthetic() && !f.implications.Has(e.Operation.Variable))
	}
	if redundant {
		return
	}
	v := i.Condition.Variable
	list, ok := f.implications.Get(v)
	if ok {
		list = list.Pushed(i)
	} else {
		list = pvecOf[Implication, byEqual[Implication]](i)
	}
	f.implications = f.implications.Put(v, list)
}

func containsAlready(f *Flow, effect TypeStatement) bool {
	approved, ok := f.approvedTypeStatements.Get(effect.Variable)
	return ok && approved.Upper.SetContainsAll(effect.Upper.Items()) && approved.Lower.SetContainsAll(effect.Lower.Items())
}

// TranslateVariableFromConditionInStatements is translateVariableFromConditionInStatements
// (transform returns false to drop an implication).
func TranslateVariableFromConditionInStatements(f *MutableFlow, original, n DataFlowVariable, transform func(Implication) (Implication, bool)) {
	var statements implicationVec
	var ok bool
	if original.IsSynthetic() {
		f.implications, statements, ok = f.implications.Remove(original)
	} else {
		statements, ok = f.implications.Get(original)
	}
	if !ok || statements.Len() == 0 {
		return
	}
	existing, _ := f.implications.Get(n)
	list := append([]Implication(nil), existing.Items()...)
	for _, it := range statements.Items() {
		if t, keep := transform(Implication{OperationStatement{n, it.Condition.Operation}, it.Effect}); keep {
			list = append(list, t)
		}
	}
	f.implications = f.implications.Put(n, pvecOwned[Implication, byEqual[Implication]](list))
}

// ApproveOperationStatementPersistent is approveOperationStatement(flow: PersistentFlow,
// statement).
func ApproveOperationStatementPersistent(f *Flow, s OperationStatement) TypeStatements {
	implications := f.implications
	return approveOperationStatementImpl(&implications, s, false, false)
}

// ApproveOperationStatement is approveOperationStatement(flow: MutableFlow, statement,
// removeApprovedOrImpossible).
func ApproveOperationStatement(f *MutableFlow, s OperationStatement, removeApprovedOrImpossible bool) TypeStatements {
	return approveOperationStatementImpl(&f.implications, s, removeApprovedOrImpossible, true)
}

// RecordNewAssignment is recordNewAssignment.
func RecordNewAssignment(f *MutableFlow, v *RealVariable, index int32) {
	replaceVariable(f, v, nil)
	f.assignmentIndex = f.assignmentIndex.Put(v, index)
}

// IsSameValueIn is isSameValueIn.
func IsSameValueIn(a, b *Flow, v *RealVariable) bool {
	x, okx := a.assignmentIndex.Get(v)
	y, oky := b.assignmentIndex.Get(v)
	return okx == oky && x == y
}

func mergeVariables(result *MutableFlow, flows []*PersistentFlow, edit *pedit) {
	keep := func(a, _ *RealVariable) *RealVariable { return a }
	union := func(a, b realSet) realSet {
		return a.mergeFromEdit(b, func(struct{}, struct{}) struct{} { return struct{}{} }, edit)
	}
	for _, f := range flows {
		result.realVariables = result.realVariables.mergeFromEdit(f.realVariables, keep, edit)
		result.memberVariables = result.memberVariables.mergeFromEdit(f.memberVariables, union, edit)
	}
}

func eqInt32(a, b int32) bool { return a == b }

type reassignment struct {
	v     *RealVariable
	index int32
}

func mergeAssignments(result *MutableFlow, flows []*PersistentFlow) {
	// If a variable was reassigned in one branch, it was reassigned at the join point.
	var reassigned []reassignment
	for _, f := range flows {
		if f.assignmentIndex.Same(result.assignmentIndex) {
			continue
		}
		// Only entries that differ from the common ancestor (shared subtrees are skipped).
		f.assignmentIndex.ForEachDiff(result.assignmentIndex, eqInt32, func(v *RealVariable) {
			index, ok := f.assignmentIndex.Get(v)
			if !ok {
				return
			}
			for i := range reassigned {
				if reassigned[i].v.Equal(v) {
					reassigned[i].index = max(reassigned[i].index, index)
					return
				}
			}
			reassigned = append(reassigned, reassignment{v, max(0, index)})
		})
	}
	for _, r := range reassigned {
		RecordNewAssignment(result, r.v, r.index)
	}
}

func copyCommonAliases(result *MutableFlow, flows []*PersistentFlow) {
	first := flows[0]
	type pair struct{ from, to *RealVariable }
	var direct []pair
	first.directAliasMap.Each(func(a, b *RealVariable) { direct = append(direct, pair{a, b}) })
	for _, p := range direct {
		if cur, ok := result.directAliasMap.Get(p.from); ok && cur.Equal(p.to) {
			continue
		}
		all := true
		for _, f := range flows {
			if !f.UnwrapRealVariable(p.from).Equal(p.to) {
				all = false
				break
			}
		}
		if all {
			AddLocalVariableAlias(result, p.from, p.to)
		}
	}
	type oneWay struct {
		to    *RealVariable
		froms realVarVec
	}
	var ows []oneWay
	first.oneWayAliasMap.Each(func(a *RealVariable, b realVarVec) { ows = append(ows, oneWay{a, b}) })
	for _, o := range ows {
		for _, from := range o.froms.Items() {
			all := true
			for _, f := range flows {
				s, ok := f.oneWayAliasMap.Get(o.to)
				if !ok || !s.Contains(from) {
					all = false
					break
				}
			}
			if all {
				AddOneWayAlias(result, from, o.to)
			}
		}
	}
}

type aliasCandidate struct {
	from, to *RealVariable // to nil: conflicting
}

func copyNonConflictingAliases(result *MutableFlow, flows []*PersistentFlow, common *PersistentFlow) {
	var candidates []aliasCandidate
	for _, f := range flows {
		f.directAliasMap.Each(func(from, to *RealVariable) {
			if IsSameValueIn(&common.Flow, &f.Flow, from) {
				return // f({ a = b }, { notReassigning() }) -> a = b
			}
			for i := range candidates {
				if candidates[i].from.Equal(from) {
					// f({ a = b }, { a = c }) -> a = b or c; can't express that, so just don't
					if candidates[i].to == nil || !candidates[i].to.Equal(to) {
						candidates[i].to = nil
					} else {
						candidates[i].to = to
					}
					return
				}
			}
			candidates = append(candidates, aliasCandidate{from, to})
		})
	}
	for _, c := range candidates {
		if c.to != nil {
			AddLocalVariableAlias(result, c.from, c.to)
		}
	}
}

func eqStatement(a, b TypeStatement) bool    { return a.Equal(b) }
func eqRealVariable(a, b *RealVariable) bool { return a.Equal(b) }

// dfvSet is a hash set of data flow variables.
type dfvSet map[uint64][]DataFlowVariable

func (s dfvSet) has(v DataFlowVariable) bool {
	for _, x := range s[v.Hash()] {
		if x.Equal(v) {
			return true
		}
	}
	return false
}

// add reports whether v was not in the set.
func (s dfvSet) add(v DataFlowVariable) bool {
	h := v.Hash()
	for _, x := range s[h] {
		if x.Equal(v) {
			return false
		}
	}
	s[h] = append(s[h], v)
	return true
}

func pushUniqueStatement(v []TypeStatement, s TypeStatement) []TypeStatement {
	for _, x := range v {
		if x.Equal(s) {
			return v
		}
	}
	return append(v, s)
}

func assignmentIndexOf(f *Flow, v DataFlowVariable) (int32, bool) {
	if v.Real == nil {
		return 0, false
	}
	return f.assignmentIndex.Get(v.Real)
}

func copyStatements(h Host, result *MutableFlow, flows []*PersistentFlow, common *PersistentFlow, union bool, edit *pedit) {
	// Upstream visits flows.flatMap { it.knownVariables }. A variable whose statement and alias
	// are the same in every flow and in result (forked from common) keeps its statement, so only
	// variables that differ somewhere are visited: joins are O(changes).
	var variables []DataFlowVariable
	seen := dfvSet{}
	consider := func(v DataFlowVariable) {
		if seen.has(v) {
			return
		}
		for _, f := range flows {
			if f.approvedTypeStatements.Has(v) || (v.Real != nil && f.directAliasMap.Has(v.Real)) {
				seen.add(v)
				variables = append(variables, v)
				return
			}
		}
	}
	considerReal := func(v *RealVariable) { consider(RealDFV(v)) }
	for _, f := range flows {
		f.approvedTypeStatements.ForEachDiff(common.approvedTypeStatements, eqStatement, consider)
		f.directAliasMap.ForEachDiff(common.directAliasMap, eqRealVariable, considerReal)
	}
	result.approvedTypeStatements.ForEachDiff(common.approvedTypeStatements, eqStatement, consider)
	result.directAliasMap.ForEachDiff(common.directAliasMap, eqRealVariable, considerReal)
vars:
	for _, v := range variables {
		var statement TypeStatement
		var ok bool
		switch {
		case v.Real != nil && result.directAliasMap.Has(v.Real):
			continue // statements about alias == statements about aliased variable
		case !union:
			// if (condition) { /* x: S1 */ } else { /* x: S2 */ } // -> x: S1 | S2
			var statements []TypeStatement
			for _, f := range flows {
				s, has := f.TypeStatement(v)
				if !has {
					continue vars
				}
				statements = pushUniqueStatement(statements, s)
			}
			statement, ok = or(h, statements)
		default:
			ri, rok := assignmentIndexOf(&result.Flow, v)
			ci, cok := assignmentIndexOf(&common.Flow, v)
			if rok == cok && ri == ci {
				// callAllInSomeOrder({ /* x: S1 */ }, { /* x: S2 */ }) // -> x: S1 & S2
				var statements []TypeStatement
				for _, f := range flows {
					if s, has := f.TypeStatement(v); has {
						statements = pushUniqueStatement(statements, s)
					}
				}
				statement, ok = andAll(statements)
				break
			}
			// callAllInSomeOrder({ x = ...; /* x: S1 */ }, { x = ...; /* x: S2 */ }, { /* x: S3 */ })
			// -> x: S1 | S2
			type group struct {
				index      int32
				statements []TypeStatement
				hasNone    bool
			}
			var groups []group
			for _, f := range flows {
				key, has := assignmentIndexOf(&f.Flow, v)
				if !has {
					key = -1
				}
				s, hasS := f.TypeStatement(v)
				gi := -1
				for i := range groups {
					if groups[i].index == key {
						gi = i
						break
					}
				}
				if gi < 0 {
					groups = append(groups, group{index: key})
					gi = len(groups) - 1
				}
				if hasS {
					groups[gi].statements = pushUniqueStatement(groups[gi].statements, s)
				}
			}
			commonKey := int32(-1)
			if cok {
				commonKey = ci
			}
			var ors []TypeStatement
			for _, g := range groups {
				if g.index == commonKey {
					continue
				}
				s, has := andAll(g.statements)
				if !has {
					continue vars
				}
				ors = pushUniqueStatement(ors, s)
			}
			statement, ok = or(h, ors)
		}
		if ok && !statement.IsEmpty() {
			result.approvedTypeStatements = result.approvedTypeStatements.putEdit(v, statement, edit)
		}
	}
}

func copyImplications(result *MutableFlow, flows []*PersistentFlow) {
	if len(flows) == 1 {
		// implications += flows.first().implications
		result.implications = result.implications.MergeFrom(flows[0].implications, func(_, b implicationVec) implicationVec { return b })
	}
	// else: TODO upstream (KT-65293): compute common implications?
}

// replaceVariable is MutableFlow.replaceVariable(variable, replacement).
func replaceVariable(f *MutableFlow, v, replacement *RealVariable) {
	var original *RealVariable
	var wasAlias bool
	f.directAliasMap, original, wasAlias = f.directAliasMap.Remove(v)
	if wasAlias {
		// All statements should've been made about whatever variable this is an alias to.
		siblings, ok := f.backwardsAliasMap.Get(original)
		if !ok {
			panic("dfa: alias without backwards entry")
		}
		if siblings.Len() > 1 {
			var rest []*RealVariable
			for _, s := range siblings.Items() {
				if !s.Equal(v) {
					rest = append(rest, s)
				}
			}
			f.backwardsAliasMap = f.backwardsAliasMap.Put(original, pvecOwned[*RealVariable, byEqual[*RealVariable]](rest))
		} else {
			f.backwardsAliasMap, _, _ = f.backwardsAliasMap.Remove(original)
		}
		if replacement != nil {
			AddLocalVariableAlias(f, replacement, original)
		}
		return
	}
	var backwards realVarVec
	var hasBackwards bool
	f.backwardsAliasMap, backwards, hasBackwards = f.backwardsAliasMap.Remove(v)
	// If asked to remove the variable but there are aliases, replace with a new representative.
	next := replacement
	if next == nil && hasBackwards && backwards.Len() != 0 {
		next = backwards.Items()[0]
	}
	f.replaceReceiverReferencesInMembers(v, next, func(m *MutableFlow, old, n *RealVariable) { replaceVariable(m, old, n) })
	f.implications = replaceVariableInImplications(f.implications, v, next)
	var existing TypeStatement
	var hasExisting bool
	f.approvedTypeStatements, existing, hasExisting = f.approvedTypeStatements.Remove(RealDFV(v))
	if hasExisting && next != nil {
		to := RealDFV(next)
		f.approvedTypeStatements = f.approvedTypeStatements.Put(to, existing.WithVariable(to))
	}
	without := func(xs realVarVec, drop *RealVariable) []*RealVariable {
		var out []*RealVariable
		for _, x := range xs.Items() {
			if !x.Equal(drop) {
				out = append(out, x)
			}
		}
		return out
	}
	if hasBackwards && next != nil {
		f.directAliasMap, _, _ = f.directAliasMap.Remove(next)
		if rest := without(backwards, next); len(rest) != 0 {
			for _, b := range rest {
				f.directAliasMap = f.directAliasMap.Put(b, next)
			}
			set, ok := f.backwardsAliasMap.Get(next)
			if ok {
				set = set.SetAddingAll(rest)
			} else {
				set = pvecOwned[*RealVariable, byEqual[*RealVariable]](rest)
			}
			f.backwardsAliasMap = f.backwardsAliasMap.Put(next, set)
		}
	}
	var oneWay realVarVec
	var hasOneWay bool
	f.oneWayAliasMap, oneWay, hasOneWay = f.oneWayAliasMap.Remove(v)
	if hasOneWay && next != nil {
		if rest := without(oneWay, next); len(rest) != 0 {
			set, ok := f.oneWayAliasMap.Get(next)
			if ok {
				set = set.SetAddingAll(rest)
			} else {
				set = pvecOwned[*RealVariable, byEqual[*RealVariable]](rest)
			}
			f.oneWayAliasMap = f.oneWayAliasMap.Put(next, set)
		}
	}
	type entry struct {
		another *RealVariable
		aliases realVarVec
	}
	var entries []entry
	f.oneWayAliasMap.Each(func(k *RealVariable, aliases realVarVec) {
		if aliases.Contains(v) {
			entries = append(entries, entry{k, aliases})
		}
	})
	for _, e := range entries {
		rest := without(e.aliases, v)
		switch {
		case next != nil:
			f.oneWayAliasMap = f.oneWayAliasMap.Put(e.another, pvecOwned[*RealVariable, byEqual[*RealVariable]](rest).SetAdding(next))
		case len(rest) != 0:
			f.oneWayAliasMap = f.oneWayAliasMap.Put(e.another, pvecOwned[*RealVariable, byEqual[*RealVariable]](rest))
		default:
			f.oneWayAliasMap, _, _ = f.oneWayAliasMap.Remove(e.another)
		}
	}
}

func approveOperationStatementImpl(logic *implicationMap, approvedStatement OperationStatement, removeApprovedOrImpossible, mutate bool) TypeStatements {
	var result TypeStatements
	queue := []OperationStatement{approvedStatement}
	var approved []OperationStatement
	std := ts.Standard()
	for len(queue) != 0 {
		next := queue[0]
		queue = queue[1:]
		// Defense from cycles in facts
		if !removeApprovedOrImpossible {
			seen := false
			for _, a := range approved {
				if a.Equal(next) {
					seen = true
					break
				}
			}
			if seen {
				continue
			}
			approved = append(approved, next)
		}
		operation, variable := next.Operation, next.Variable
		implied := std.Any
		switch operation {
		case EqNull:
			implied = std.NullableNothing
		case IsNullableNonError:
			// StandardTypes.NullableNonError: rich errors are not modeled, Any? is its erasure.
			implied = std.NullableAny
		}
		rs := result.entry(variable)
		rs.Upper = rs.Upper.SetAdding(implied)
		switch operation {
		case EqTrue:
			rs.Lower = rs.Lower.SetAdding(DfaType{Kind: DfaBooleanLiteral, Bool: false})
		case EqFalse:
			rs.Lower = rs.Lower.SetAdding(DfaType{Kind: DfaBooleanLiteral, Bool: true})
		}
		statements, ok := logic.Get(variable)
		if !ok {
			continue
		}
		var stillUnknown []Implication
		changed := false
		for _, it := range statements.Items() {
			value, known := it.Condition.Operation.valueIfKnown(operation)
			if known && value {
				if it.Effect.IsType {
					result.entry(it.Effect.Type.Variable).AddAll(it.Effect.Type)
				} else {
					queue = append(queue, it.Effect.Operation)
				}
			}
			if removeApprovedOrImpossible && known {
				changed = true
			} else {
				stillUnknown = append(stillUnknown, it)
			}
		}
		if changed && mutate {
			if len(stillUnknown) == 0 {
				*logic, _, _ = logic.Remove(variable)
			} else {
				*logic = logic.Put(variable, pvecOwned[Implication, byEqual[Implication]](stillUnknown))
			}
		}
	}
	return result
}

// ApproveTypeStatement is approveTypeStatement.
func ApproveTypeStatement(h Host, f *Flow, s TypeStatement) bool {
	v := s.Variable
	var fromVar sema.TypeId
	hasFromVar := true
	if v.Real != nil {
		fromVar = v.Real.originalType
	} else {
		fromVar, hasFromVar = h.ResolvedType(v.Synthetic)
	}
	known, hasKnown := f.TypeStatement(v)
	var approved TypeStatement
	switch {
	case hasKnown && hasFromVar:
		known.Upper = known.Upper.SetAdding(fromVar)
		approved = known
	case hasKnown:
		approved = known
	case hasFromVar:
		approved = TypeStatement{Variable: v, Upper: pvecOf[sema.TypeId, byValue[sema.TypeId]](fromVar)}
	default:
		return false
	}
	approvedUpper, au := unifiedUpperType(h, []TypeStatement{approved})
	approvedLower, al := intersectedLowerType(h, []TypeStatement{approved})
	statementUpper, su := unifiedUpperType(h, []TypeStatement{s})
	statementLower, sl := intersectedLowerType(h, []TypeStatement{s})
	x := h.Ctx()
	sub := func(a, b sema.TypeId) bool { return ts.IsSubtypeOfCtx(x, a, b, false) }
	return (!au || !su || sub(approvedUpper, statementUpper)) &&
		(!al || !su || !sub(statementUpper, approvedLower)) &&
		(!sl || !au || !sub(approvedUpper, statementLower))
}

// OrForTypeStatements is orForTypeStatements.
func OrForTypeStatements(h Host, left, right *TypeStatements) TypeStatements {
	if left.Len() == 0 {
		return left.clone()
	}
	if right.Len() == 0 {
		return right.clone()
	}
	var out TypeStatements
	for i, v := range left.keys {
		r, ok := right.Get(v)
		if !ok {
			continue
		}
		vs := pushUniqueStatement([]TypeStatement{left.vals[i]}, r)
		if s, ok := or(h, vs); ok {
			out.Put(v, s)
		}
	}
	return out
}

// AndForTypeStatements is andForTypeStatements.
func AndForTypeStatements(left, right *TypeStatements) TypeStatements {
	if left.Len() == 0 {
		return right.clone()
	}
	if right.Len() == 0 {
		return left.clone()
	}
	out := left.clone()
	for i, v := range right.keys {
		existing, ok := out.Get(v)
		out.Put(v, and(existing, ok, right.vals[i]))
	}
	return out
}

// and is and(a, b) (hasA false: a is null).
func and(a TypeStatement, hasA bool, b TypeStatement) TypeStatement {
	if !hasA {
		return b
	}
	a.AddAll(b)
	return a
}

// andAll is and(statements) (statements is a set: callers dedupe).
func andAll(statements []TypeStatement) (TypeStatement, bool) {
	if len(statements) == 0 {
		return TypeStatement{}, false
	}
	r := statements[0]
	for _, s := range statements[1:] {
		r.AddAll(s)
	}
	return r, true
}

// or is or(statements) (statements is a set: callers dedupe).
func or(h Host, statements []TypeStatement) (TypeStatement, bool) {
	switch len(statements) {
	case 0:
		return TypeStatement{}, false
	case 1:
		return statements[0], true
	}
	v := statements[0].Variable
	for _, s := range statements {
		if s.IsEmpty() {
			return TypeStatement{}, false
		}
	}
	x := h.Ctx()
	var upper []sema.TypeId
	if t, ok := unifiedUpperType(h, statements); ok {
		switch {
		case ts.IsNullableAny(t):
		case isAcceptableForSmartcast(h, t):
			upper = []sema.TypeId{t}
		case x.CanBeNull(t, false):
		default:
			upper = []sema.TypeId{ts.Standard().Any}
		}
	}
	var lower []DfaType
	if t, ok := intersectedLowerType(h, statements); ok {
		lower = append(lower, DfaType{Kind: DfaCone, Cone: t})
	}
	for _, s := range commonExcludedValues(statements) {
		dup := false
		for _, l := range lower {
			if l == s {
				dup = true
				break
			}
		}
		if !dup {
			lower = append(lower, s)
		}
	}
	if len(upper) == 0 && len(lower) == 0 {
		return TypeStatement{}, false
	}
	return TypeStatement{Variable: v, Upper: pvecOwned[sema.TypeId, byValue[sema.TypeId]](upper), Lower: pvecOwned[DfaType, byValue[DfaType]](lower)}, true
}

func unifiedUpperType(h Host, statements []TypeStatement) (sema.TypeId, bool) {
	x := h.Ctx()
	intersected := make([]sema.TypeId, len(statements))
	for i, s := range statements {
		if s.Upper.Len() == 0 {
			intersected[i] = ts.Standard().NullableAny
		} else {
			intersected[i] = ts.IntersectTypes(x, s.Upper.Items(), 0)
		}
	}
	return ts.CommonSuperTypeOrNull(x, intersected)
}

func intersectedLowerType(h Host, statements []TypeStatement) (sema.TypeId, bool) {
	var all []sema.TypeId
	for _, s := range statements {
		n := len(all)
		for _, t := range s.Lower.Items() {
			if t.Kind == DfaCone {
				all = append(all, t.Cone)
			}
		}
		if len(all) == n {
			all = append(all, ts.Standard().Nothing)
		}
	}
	t := ts.IntersectTypes(h.Ctx(), all, 0)
	if ts.IsNothing(t) {
		return 0, false
	}
	return t, true
}

func commonExcludedValues(statements []TypeStatement) []DfaType {
	type count struct {
		t DfaType
		n int
	}
	var counts []count
	for _, s := range statements {
		for _, t := range s.Lower.Items() {
			if t.Kind != DfaSymbolType {
				continue
			}
			found := false
			for i := range counts {
				if counts[i].t == t {
					counts[i].n++
					found = true
					break
				}
			}
			if !found {
				counts = append(counts, count{t, 1})
			}
		}
	}
	var out []DfaType
	for _, c := range counts {
		if c.n == len(statements) {
			out = append(out, c.t)
		}
	}
	return out
}

// replaceVariableInImplications is MutableMap<DataFlowVariable, PersistentList<Implication>>.
// replaceVariable(from, to).
func replaceVariableInImplications(m implicationMap, from, to *RealVariable) implicationMap {
	fromVar := RealDFV(from)
	m, existing, hasExisting := m.Remove(fromVar)
	type replacement struct {
		v    DataFlowVariable
		imps []Implication
	}
	var toReplace []replacement
	m.Each(func(v DataFlowVariable, imps implicationVec) {
		var n []Implication
		for _, i := range imps.Items() {
			if to != nil {
				n = append(n, replaceInImplication(i, from, to))
			} else if !i.Effect.Variable().Real.Equal(from) {
				n = append(n, i)
			}
		}
		if !pvecOwned[Implication, byEqual[Implication]](n).Equal(imps) {
			toReplace = append(toReplace, replacement{v, n})
		}
	})
	for _, r := range toReplace {
		if len(r.imps) == 0 {
			m, _, _ = m.Remove(r.v)
		} else {
			m = m.Put(r.v, pvecOwned[Implication, byEqual[Implication]](r.imps))
		}
	}
	if hasExisting && to != nil {
		n := make([]Implication, existing.Len())
		for i, x := range existing.Items() {
			n[i] = replaceInImplication(x, from, to)
		}
		m = m.Put(RealDFV(to), pvecOwned[Implication, byEqual[Implication]](n))
	}
	return m
}

func replaceInImplication(i Implication, from, to *RealVariable) Implication {
	switch {
	case i.Condition.Variable.Real.Equal(from):
		return Implication{OperationStatement{RealDFV(to), i.Condition.Operation}, i.Effect.replaceVariable(from, to)}
	case i.Effect.Variable().Real.Equal(from):
		return Implication{i.Condition, i.Effect.replaceVariable(from, to)}
	}
	return i
}
