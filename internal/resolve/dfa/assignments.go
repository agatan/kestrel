package dfa

// Port of FirLocalVariableAssignmentAnalyzer.kt via crates/kestrel_resolve/src/dfa/assignments.rs:
// which local variables are assigned in which lambdas, local declarations and loops (a mini CFG
// over the HIR of the root declaration, built on the first query).

import (
	"cmp"
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"slices"
)

// forkKey is FirBasedSymbol<*> | FirLoop.
type forkKey struct {
	isLoop bool
	decl   DeclKey
	loop   LoopKey
}

type assignmentId = uint32

type assignment struct {
	operatorAssignment bool
	ty                 sema.TypeId // 0: not yet resolved
}

// idSet is a shared insertion ordered set of assignments (shared between copies as upstream's
// mutable sets).
type idSet struct {
	ids []assignmentId
	// seen is a bitmap of ids once the set is large (membership in O(1); ids keeps the order).
	seen []uint64
}

const idSetLinear = 16

func (s *idSet) contains(a assignmentId) bool {
	if s.seen != nil {
		w := int(a >> 6)
		return w < len(s.seen) && s.seen[w]&(1<<(a&63)) != 0
	}
	for _, x := range s.ids {
		if x == a {
			return true
		}
	}
	return false
}

func (s *idSet) mark(a assignmentId) {
	w := int(a >> 6)
	if w >= len(s.seen) {
		s.seen = append(s.seen, make([]uint64, w+1-len(s.seen))...)
	}
	s.seen[w] |= 1 << (a & 63)
}

func (s *idSet) add(a assignmentId) bool {
	if s.contains(a) {
		return false
	}
	s.ids = append(s.ids, a)
	switch {
	case s.seen != nil:
		s.mark(a)
	case len(s.ids) > idSetLinear:
		for _, x := range s.ids {
			s.mark(x)
		}
	}
	return true
}

type propertyAssignments struct {
	property DeclKey
	set      *idSet
}

// variableAssignments is VariableAssignments (insertion ordered by property).
type variableAssignments struct{ entries []propertyAssignments }

func (v *variableAssignments) find(p DeclKey) int {
	for i, e := range v.entries {
		if e.property == p {
			return i
		}
	}
	return -1
}

func (v *variableAssignments) get(p DeclKey) []assignmentId {
	if i := v.find(p); i >= 0 {
		return v.entries[i].set.ids
	}
	return nil
}

func (v *variableAssignments) has(p DeclKey) bool { return v.find(p) >= 0 }

func (v *variableAssignments) entry(p DeclKey) *idSet {
	if i := v.find(p); i >= 0 {
		return v.entries[i].set
	}
	s := &idSet{}
	v.entries = append(v.entries, propertyAssignments{p, s})
	return s
}

func (v *variableAssignments) add(p DeclKey, a assignmentId) bool { return v.entry(p).add(a) }

// copy is copy(): the sets are shared.
func (v *variableAssignments) copy() variableAssignments {
	return variableAssignments{append([]propertyAssignments(nil), v.entries...)}
}

func (v *variableAssignments) merge(o *variableAssignments) bool {
	if o == nil || len(o.entries) == 0 {
		return false
	}
	modified := false
	for _, e := range o.entries {
		set := v.entry(e.property)
		if set == e.set {
			continue
		}
		for _, a := range e.set.ids {
			if set.add(a) {
				modified = true
			}
		}
	}
	return modified
}

func (v *variableAssignments) retain(properties []DeclKey) {
	out := v.entries[:0]
	for _, e := range v.entries {
		for _, p := range properties {
			if p == e.property {
				out = append(out, e)
				break
			}
		}
	}
	v.entries = out
}

func (v *variableAssignments) assignedProperties(arena []assignment) []DeclKey {
	var out []DeclKey
	for _, e := range v.entries {
		for _, a := range e.set.ids {
			if !arena[a].operatorAssignment {
				out = append(out, e.property)
				break
			}
		}
	}
	return out
}

// fork is Fork.
type fork struct {
	// flow of the fork in builder (assignedLater is computed on use).
	flow           int
	builder        *miniCfgBuilder
	assignedInside variableAssignments
}

func (f *fork) assignedLater() variableAssignments { return f.builder.assignedLater(f.flow) }

type assignmentScope struct {
	info     *fork // nil: none
	prohibit variableAssignments
}

type postponedLambda struct {
	fork         *fork
	dataFlowOnly bool
}

// LocalVariableAssignmentAnalyzer is FirLocalVariableAssignmentAnalyzer.
type LocalVariableAssignmentAnalyzer struct {
	root                *DeclKey
	assignedByDecl      map[forkKey]*fork
	built               bool
	variableAssignments map[DeclKey][]assignmentId
	arena               []assignment
	scopes              []assignmentScope
	// postponedLambdas are the lambdas of the calls being resolved: fork → data-flow only.
	postponedLambdas [][]postponedLambda
}

func (a *LocalVariableAssignmentAnalyzer) Reset() { *a = LocalVariableAssignmentAnalyzer{} }

// IsUnstableInCurrentScope is isUnstableInCurrentScope(declaration, types): property must be a
// local var (callers check isEffectivelyLocal && isVar); types nil for none.
func (a *LocalVariableAssignmentAnalyzer) IsUnstableInCurrentScope(x ts.Context, property DeclKey, types []sema.TypeId, hasTypes bool) bool {
	if !a.built || len(a.scopes) == 0 {
		return false
	}
	top := &a.scopes[len(a.scopes)-1]
	if !a.allAssignmentsPreserveType(x, top.prohibit.get(property), types, hasTypes) {
		return true
	}
	for _, lambdas := range a.postponedLambdas {
		for _, l := range lambdas {
			if l.dataFlowOnly && l.fork.assignedInside.has(property) {
				return true
			}
		}
	}
	return false
}

func (a *LocalVariableAssignmentAnalyzer) allAssignmentsPreserveType(x ts.Context, ids []assignmentId, types []sema.TypeId, hasTypes bool) bool {
	if len(ids) == 0 {
		return true
	}
	if !hasTypes {
		return false
	}
	for _, id := range ids {
		if a.arena[id].ty == 0 {
			return false
		}
	}
	for _, id := range ids {
		for _, u := range types {
			if !ts.IsSubtypeOfCtx(x, a.arena[id].ty, u, false) {
				return false
			}
		}
	}
	return true
}

// infoForDeclaration: trigger is the syntax node whose resolution starts when the info is first
// needed.
func (a *LocalVariableAssignmentAnalyzer) infoForDeclaration(file *hir.File, key forkKey, trigger sema.Src) *fork {
	if a.root == nil || (!key.isLoop && key.decl == *a.root) {
		return nil
	}
	a.buildInfoForRoot(file, *a.root, trigger)
	return a.assignedByDecl[key]
}

func (a *LocalVariableAssignmentAnalyzer) buildInfoForRoot(file *hir.File, root DeclKey, trigger sema.Src) {
	if a.built {
		return
	}
	b := newMiniCfgBuilder(file, &a.arena, trigger)
	b.visitDeclChildren(root)
	a.assignedByDecl = make(map[forkKey]*fork, len(b.forks))
	for k, f := range b.forks {
		a.assignedByDecl[k] = &fork{flow: f.flow, builder: b, assignedInside: f.inside}
	}
	a.variableAssignments = b.assignments
	a.built = true
}

func (a *LocalVariableAssignmentAnalyzer) enterScope(file *hir.File, key forkKey, evaluatedInPlace bool) {
	var trigger sema.Src
	if key.isLoop {
		trigger = file.Body(key.loop.Body).Expr(key.loop.Expr).Source.Src
	} else {
		trigger = HirDecl(file, key.decl).Source.Src
	}
	current := a.infoForDeclaration(file, key, trigger)
	if len(a.scopes) == 0 {
		panic("dfa: no assignment scope")
	}
	prohibit := a.scopes[len(a.scopes)-1].prohibit.copy()
	if !evaluatedInPlace {
		var inside, later *variableAssignments
		if current != nil {
			l := current.assignedLater()
			inside, later = &current.assignedInside, &l
		}
		for i := len(a.scopes) - 1; i >= 0; i-- {
			// The callable may be stored and called later: accesses of variables it touches are
			// no longer smartcastable, and writes outside invalidate smart casts inside it.
			a.scopes[i].prohibit.merge(inside)
			if outer := a.scopes[i].info; outer != nil {
				l := outer.assignedLater()
				prohibit.merge(&l)
			}
		}
		// The new scope is pushed after iterating; upstream pushes first and scopes.all()
		// includes the new scope itself.
		prohibit.merge(inside)
		prohibit.merge(later)
	}
	a.scopes = append(a.scopes, assignmentScope{current, prohibit})
}

// EnterFunction is enterFunction: properties declared outside and assigned inside.
func (a *LocalVariableAssignmentAnalyzer) EnterFunction(file *hir.File, function DeclKey, isAnonymousInPlace bool) []DeclKey {
	if a.root == nil {
		r := function
		a.root = &r
		a.scopes = append(a.scopes, assignmentScope{})
		return nil
	}
	a.enterScope(file, forkKey{decl: function}, isAnonymousInPlace)
	info := a.scopes[len(a.scopes)-1].info
	var toMerge []*fork
	for _, concurrent := range a.postponedLambdas {
		for _, o := range concurrent {
			if !o.dataFlowOnly && o.fork != info {
				toMerge = append(toMerge, o.fork)
			}
		}
	}
	top := &a.scopes[len(a.scopes)-1].prohibit
	for _, o := range toMerge {
		top.merge(&o.assignedInside)
	}
	if info == nil {
		return nil
	}
	return info.assignedInside.assignedProperties(a.arena)
}

func (a *LocalVariableAssignmentAnalyzer) ExitFunction() {
	a.scopes = a.scopes[:len(a.scopes)-1]
	if len(a.scopes) == 0 {
		a.root, a.assignedByDecl, a.variableAssignments, a.built = nil, nil, nil, false
	}
}

func (a *LocalVariableAssignmentAnalyzer) EnterAnonymousInitializer(init DeclKey) {
	if a.root != nil {
		return
	}
	a.root = &init
	a.scopes = append(a.scopes, assignmentScope{})
}

func (a *LocalVariableAssignmentAnalyzer) ExitAnonymousInitializer(init DeclKey) {
	if a.root != nil && *a.root == init {
		a.root = nil
		a.scopes = a.scopes[:len(a.scopes)-1]
		a.assignedByDecl, a.variableAssignments, a.built = nil, nil, false
	}
}

func (a *LocalVariableAssignmentAnalyzer) EnterClass(file *hir.File, class DeclKey, isAnonymousObject bool) {
	if a.root == nil {
		return
	}
	a.enterScope(file, forkKey{decl: class}, isAnonymousObject)
	if isAnonymousObject {
		if info := a.scopes[len(a.scopes)-1].info; info != nil {
			// Assignments in initializers and methods invalidate smart casts in other members.
			a.scopes[len(a.scopes)-1].prohibit.merge(&info.assignedInside)
		}
	}
}

func (a *LocalVariableAssignmentAnalyzer) ExitClass() {
	if a.root != nil {
		a.scopes = a.scopes[:len(a.scopes)-1]
	}
}

// EnterFunctionCall: call is the call's syntax node (its explicit receiver and arguments are
// resolved after).
func (a *LocalVariableAssignmentAnalyzer) EnterFunctionCall(file *hir.File, call sema.Src, lambdaArgs []DeclKey) {
	if a.root == nil {
		return
	}
	var level []postponedLambda
	for _, l := range lambdaArgs {
		f := a.infoForDeclaration(file, forkKey{decl: l}, call)
		if f == nil {
			continue
		}
		dup := false
		for _, x := range level {
			if x.fork == f {
				dup = true
				break
			}
		}
		if !dup {
			level = append(level, postponedLambda{f, false})
		}
	}
	a.postponedLambdas = append(a.postponedLambdas, level)
}

func (a *LocalVariableAssignmentAnalyzer) ExitFunctionCall(callCompleted bool) {
	if a.root == nil {
		return
	}
	n := len(a.postponedLambdas)
	if n == 0 {
		panic("dfa: no postponed lambdas level")
	}
	lambdas := a.postponedLambdas[n-1]
	a.postponedLambdas = a.postponedLambdas[:n-1]
	if callCompleted || n == 1 {
		return
	}
	top := &a.postponedLambdas[n-2]
	for _, l := range lambdas {
		found := false
		for i := range *top {
			if (*top)[i].fork == l.fork {
				(*top)[i].dataFlowOnly = true
				found = true
				break
			}
		}
		if !found {
			*top = append(*top, postponedLambda{l.fork, true})
		}
	}
}

// EnterLoop is enterLoop: properties declared before the loop that are assigned inside it.
func (a *LocalVariableAssignmentAnalyzer) EnterLoop(file *hir.File, loop LoopKey) []DeclKey {
	if a.root == nil {
		return nil
	}
	a.enterScope(file, forkKey{isLoop: true, loop: loop}, true)
	if info := a.scopes[len(a.scopes)-1].info; info != nil {
		return info.assignedInside.assignedProperties(a.arena)
	}
	return nil
}

// ExitLoop is exitLoop.
func (a *LocalVariableAssignmentAnalyzer) ExitLoop() []DeclKey {
	if a.root == nil {
		return nil
	}
	info := a.scopes[len(a.scopes)-1].info
	a.scopes = a.scopes[:len(a.scopes)-1]
	if info == nil {
		return nil
	}
	return info.assignedInside.assignedProperties(a.arena)
}

// VisitAssignment is visitAssignment: records the type of the first not yet resolved assignment
// (assignment: the assignment's syntax node).
func (a *LocalVariableAssignmentAnalyzer) VisitAssignment(file *hir.File, assignmentNode sema.Src, property DeclKey, t sema.TypeId) {
	if a.root == nil {
		return
	}
	a.buildInfoForRoot(file, *a.root, assignmentNode)
	for _, id := range a.variableAssignments[property] {
		if a.arena[id].ty == 0 {
			a.arena[id].ty = t
			return
		}
	}
}

// HirDecl is the HIR declaration of a key.
func HirDecl(file *hir.File, k DeclKey) *hir.Decl { return hirBody(file, k.Body).Decl(k.Decl) }

// hirBody is the arena of a body id (0: the file arena).
func hirBody(file *hir.File, b sema.BodyId) *hir.Body {
	if b == 0 {
		return &file.Arena
	}
	return file.Body(b)
}

// ------------------------------------------------------------- MiniCfgBuilder

// miniFlow is MiniFlow. Upstream records an assignment in a flow and all its ancestors
// (assignedLater); here a flow keeps the records made in it, with a global sequence number, and
// assignedLater is computed when needed as the records of the flow and its descendants in
// sequence order, the same map in the same order. Eager propagation stores every assignment
// once per ancestor flow: quadratic in the number of loops before a run of assignments.
type miniFlow struct {
	parents  []int
	children []int
	own      []laterRecord
}

// laterRecord is an assignment recorded in a flow (id noAssignment: the property only, an empty
// set of a merged map).
type laterRecord struct {
	seq      uint32
	property DeclKey
	id       assignmentId
}

const noAssignment = ^assignmentId(0)

type miniFork struct {
	flow   int
	inside variableAssignments
}

type miniCfgBuilder struct {
	file                 *hir.File
	arena                *[]assignment
	flows                []miniFlow
	flow                 int
	variableDeclarations []map[sema.Name]DeclKey
	assignments          map[DeclKey][]assignmentId
	forks                map[forkKey]miniFork
	seq                  uint32
	// rawFrom is the node whose resolution triggered the build: increments from it on are
	// still raw.
	rawFrom sema.Src
}

func newMiniCfgBuilder(file *hir.File, arena *[]assignment, rawFrom sema.Src) *miniCfgBuilder {
	return &miniCfgBuilder{file: file, arena: arena, flows: []miniFlow{{}}, variableDeclarations: []map[sema.Name]DeclKey{{}},
		assignments: map[DeclKey][]assignmentId{}, forks: map[forkKey]miniFork{}, rawFrom: rawFrom}
}

func (b *miniCfgBuilder) newFlow(parents []int) int {
	b.flows = append(b.flows, miniFlow{parents: parents})
	id := len(b.flows) - 1
	for _, p := range parents {
		b.flows[p].children = append(b.flows[p].children, id)
	}
	return id
}

// assignedLater is MiniFlow.assignedLater of flow: the records of flow and its descendants.
func (b *miniCfgBuilder) assignedLater(flow int) variableAssignments {
	var records []laterRecord
	visited := map[int]struct{}{flow: {}}
	stack := []int{flow}
	for len(stack) > 0 {
		f := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		records = append(records, b.flows[f].own...)
		for _, c := range b.flows[f].children {
			if _, ok := visited[c]; !ok {
				visited[c] = struct{}{}
				stack = append(stack, c)
			}
		}
	}
	slices.SortFunc(records, func(x, y laterRecord) int { return cmp.Compare(x.seq, y.seq) })
	var out variableAssignments
	for _, r := range records {
		set := out.entry(r.property)
		if r.id != noAssignment {
			set.add(r.id)
		}
	}
	return out
}

// visitWithLexicalScope is visitElementWithLexicalScope: detach the flow so that variables
// declared inside do not leak.
func (b *miniCfgBuilder) visitWithLexicalScope(f func()) variableAssignments {
	flow := b.newFlow(nil)
	var free []DeclKey
	for _, scope := range b.variableDeclarations {
		for _, d := range scope {
			free = append(free, d)
		}
	}
	b.flow = flow
	f()
	a := b.assignedLater(flow)
	a.retain(free)
	return a
}

func (b *miniCfgBuilder) visitLocalDeclaration(d DeclKey) {
	flow := b.flow
	inside := b.visitWithLexicalScope(func() { b.visitDeclChildren(d) })
	b.recordAssignments(flow, &inside)
	forked := b.newFlow([]int{flow})
	b.flow = forked
	b.forks[forkKey{decl: d}] = miniFork{forked, inside}
}

func (b *miniCfgBuilder) join(flows []int) int {
	var unique []int
	for _, f := range flows {
		dup := false
		for _, u := range unique {
			if u == f {
				dup = true
				break
			}
		}
		if !dup {
			unique = append(unique, f)
		}
	}
	if len(unique) == 1 {
		return unique[0]
	}
	return b.newFlow(unique)
}

func (b *miniCfgBuilder) record(flow int, property DeclKey, a assignmentId) {
	b.seq++
	b.flows[flow].own = append(b.flows[flow].own, laterRecord{b.seq, property, a})
}

func (b *miniCfgBuilder) recordAssignment(flow int, property DeclKey, a assignmentId) {
	b.record(flow, property, a)
}

func (b *miniCfgBuilder) recordAssignments(flow int, properties *variableAssignments) {
	for _, e := range properties.entries {
		if len(e.set.ids) == 0 {
			b.record(flow, e.property, noAssignment)
		}
		for _, a := range e.set.ids {
			b.record(flow, e.property, a)
		}
	}
}

// referenceName is (reference as? FirNamedReference)?.name.
func referenceName(r *hir.Reference) (sema.Name, bool) {
	switch r.Kind {
	case hir.RefNamed, hir.RefResolved, hir.RefWithCandidate, hir.RefResolvedNamed, hir.RefConeError:
		return r.Name, true
	case hir.RefResolvedError:
		if r.ResolvedError != nil {
			return r.ResolvedError.Name, true
		}
	case hir.RefError:
		return r.Name, r.HasName
	}
	return 0, false
}

func (b *miniCfgBuilder) recordAssignmentByReference(r *hir.Reference, operatorAssignment bool) {
	name, ok := referenceName(r)
	if !ok {
		return
	}
	var property DeclKey
	found := false
	for i := len(b.variableDeclarations) - 1; i >= 0 && !found; i-- {
		property, found = b.variableDeclarations[i][name]
	}
	if !found {
		return
	}
	id := assignmentId(len(*b.arena))
	*b.arena = append(*b.arena, assignment{operatorAssignment: operatorAssignment})
	b.assignments[property] = append(b.assignments[property], id)
	b.recordAssignment(b.flow, property, id)
}

func (b *miniCfgBuilder) visitDecl(d DeclKey) {
	decl := HirDecl(b.file, d)
	switch k := decl.Kind.(type) {
	case *hir.AnonymousInitializerDecl, *hir.AnonymousFunctionDecl, *hir.ClassDecl, *hir.FunctionDecl:
		b.visitLocalDeclaration(d)
	case *hir.PropertyDecl:
		b.visitDeclChildren(d)
		if k.IsLocal {
			b.variableDeclarations[len(b.variableDeclarations)-1][decl.Name] = d
		}
	default:
		b.visitDeclChildren(d)
	}
}

func (b *miniCfgBuilder) visitCode(c *hir.Code) {
	if c != nil {
		b.visitExpr(c.Body, c.Root)
	}
}

// visitDeclChildren is acceptChildren of a declaration.
func (b *miniCfgBuilder) visitDeclChildren(d DeclKey) {
	decl := HirDecl(b.file, d)
	member := func(id sema.DeclId) DeclKey { return DeclKey{d.Body, id} }
	visitAll := func(ids []sema.DeclId) {
		for _, p := range ids {
			b.visitDecl(member(p))
		}
	}
	switch k := decl.Kind.(type) {
	case *hir.ClassDecl:
		visitAll(k.Declarations)
	case *hir.FunctionDecl:
		visitAll(k.ValueParameters)
		b.visitCode(k.Body)
	case *hir.ConstructorDecl:
		visitAll(k.ValueParameters)
		b.visitCode(k.DelegatedCall)
		b.visitCode(k.Body)
	case *hir.PropertyDecl:
		b.visitCode(k.Initializer)
		b.visitCode(k.Delegate)
		for _, a := range []sema.DeclId{k.Getter, k.Setter, k.BackingField} {
			if a != 0 {
				b.visitDecl(member(a))
			}
		}
	case *hir.AccessorDecl:
		visitAll(k.ValueParameters)
		b.visitCode(k.Body)
	case *hir.BackingFieldDecl:
		b.visitCode(k.Initializer)
	case *hir.FieldDecl:
		b.visitCode(&k.Initializer)
	case *hir.ValueParameterDecl:
		b.visitCode(k.DefaultValue)
	case *hir.EnumEntryDecl:
		b.visitCode(k.Initializer)
	case *hir.AnonymousInitializerDecl:
		b.visitCode(k.Body)
	case *hir.AnonymousFunctionDecl:
		visitAll(k.ValueParameters)
		b.visitCode(k.Body)
	}
}

func (b *miniCfgBuilder) visitExprs(body sema.BodyId, es []sema.ExprId) {
	for _, e := range es {
		b.visitExpr(body, e)
	}
}

func (b *miniCfgBuilder) visitOpt(body sema.BodyId, e sema.ExprId) {
	if e != 0 {
		b.visitExpr(body, e)
	}
}

func (b *miniCfgBuilder) visitExpr(body sema.BodyId, e sema.ExprId) {
	arena := hirBody(b.file, body)
	expr := arena.Expr(e)
	declKey := func(d sema.DeclId) DeclKey { return DeclKey{body, d} }
	switch k := expr.Kind.(type) {
	case *hir.StringConcatenation:
		b.visitExprs(body, k.Arguments)
	case *hir.QualifiedAccess:
		b.visitOpt(body, k.ExplicitReceiver)
	case *hir.CallableReference:
		b.visitOpt(body, k.ExplicitReceiver)
	case *hir.Call:
		// Implicit dispatch/extension receivers (this) contain no assignments.
		b.visitOpt(body, k.ExplicitReceiver)
		// Delay processing of lambda args: lambda bodies are evaluated after all arguments. Raw
		// argument lists wrap named/spread arguments (not FirAnonymousFunctionExpression).
		type arg struct {
			e      sema.ExprId
			direct bool
		}
		var args []arg
		if r := k.Resolved; r != nil && r.HasArgumentMapping {
			for _, m := range r.ArgumentMapping {
				args = append(args, arg{m.Expr, true})
			}
		} else {
			for _, a := range k.Arguments {
				args = append(args, arg{a.Expr, a.Kind == hir.ArgPositional || a.Kind == hir.ArgTrailingLambda})
			}
		}
		postponed := func(a arg) bool {
			_, isLambda := arena.Expr(a.e).Kind.(*hir.AnonymousFunctionExpr)
			return a.direct && isLambda
		}
		for _, a := range args {
			if !postponed(a) {
				b.visitExpr(body, a.e)
			}
		}
		for _, a := range args {
			if postponed(a) {
				b.visitExpr(body, a.e)
			}
		}
	case *hir.SmartCast:
		b.visitExpr(body, k.Original)
	case *hir.VarargArguments:
		b.visitExprs(body, k.Arguments)
	case *hir.FunctionTypeConversion:
		b.visitExpr(body, k.Expression)
	case *hir.IntegerLiteralOperatorCall:
		b.visitExpr(body, k.Call)
	case *hir.ComponentCall:
		b.visitExpr(body, k.Receiver)
	case *hir.Block:
		b.variableDeclarations = append(b.variableDeclarations, map[sema.Name]DeclKey{})
		for _, s := range k.Statements {
			if s.IsDecl {
				b.visitDecl(declKey(s.Decl))
			} else {
				b.visitExpr(body, s.Expr)
			}
		}
		b.variableDeclarations = b.variableDeclarations[:len(b.variableDeclarations)-1]
	case *hir.When:
		if k.SubjectVariable != 0 {
			b.visitDecl(declKey(k.SubjectVariable))
		}
		flow := b.flow
		results := []int{flow}
		for _, br := range k.Branches {
			b.flow = flow
			b.visitExpr(body, br.Condition)
			b.visitExpr(body, br.Result)
			results = append(results, b.flow)
		}
		b.flow = b.join(results)
	case *hir.Try:
		b.visitExpr(body, k.Block)
		flow := b.flow
		results := []int{flow}
		for _, c := range k.Catches {
			b.flow = flow
			b.visitDecl(declKey(c.Parameter))
			b.visitExpr(body, c.Block)
			results = append(results, b.flow)
		}
		b.flow = b.join(results)
		b.visitOpt(body, k.Finally)
	case *hir.While:
		b.visitLoop(body, e, k.Condition, k.Block)
	case *hir.DoWhile:
		b.visitLoop(body, e, k.Block, k.Condition)
	case *hir.Return:
		b.visitOpt(body, k.Result)
	case *hir.Throw:
		b.visitExpr(body, k.Exception)
	case *hir.Assignment:
		b.visitExpr(body, k.LValue)
		b.visitExpr(body, k.RValue)
		if q, ok := arena.Expr(k.LValue).Kind.(*hir.QualifiedAccess); ok && q.ExplicitReceiver == 0 {
			operator := expr.Source.Kind == sema.SrcDesugared && expr.Source.D.Base() == sema.DDesugaredIncrementOrDecrement
			b.recordAssignmentByReference(&q.Callee, operator)
		}
	case *hir.AugmentedAssignment:
		b.visitExpr(body, k.Lhs)
		b.visitExpr(body, k.Rhs)
		if q, ok := arena.Expr(k.Lhs).Kind.(*hir.QualifiedAccess); ok && q.ExplicitReceiver == 0 {
			b.recordAssignmentByReference(&q.Callee, true)
		}
	case *hir.IndexedAccessAugmentedAssignment:
		b.visitExpr(body, k.LhsGetCall)
		b.visitExpr(body, k.Rhs)
	case *hir.IncrementDecrement:
		b.visitExpr(body, k.Expression)
		resolved := expr.Source.Src < b.rawFrom
		if q, ok := arena.Expr(k.Expression).Kind.(*hir.QualifiedAccess); resolved && ok && q.ExplicitReceiver == 0 {
			b.recordAssignmentByReference(&q.Callee, true)
		}
	case *hir.TypeOperatorCall:
		b.visitExpr(body, k.Argument)
	case *hir.Equality:
		b.visitExpr(body, k.Left)
		b.visitExpr(body, k.Right)
	case *hir.BooleanOperator:
		b.visitExpr(body, k.Left)
		b.visitExpr(body, k.Right)
	case *hir.Comparison:
		b.visitExpr(body, k.CompareToCall)
	case *hir.Elvis:
		b.visitExpr(body, k.Lhs)
		b.visitExpr(body, k.Rhs)
	case *hir.SafeCall:
		b.visitExpr(body, k.Receiver)
		b.visitExpr(body, k.Selector)
	case *hir.CheckNotNull:
		b.visitExpr(body, k.Argument)
	case *hir.GetClass:
		b.visitExpr(body, k.Argument)
	case *hir.AnonymousFunctionExpr:
		b.visitDecl(declKey(k.Decl))
	case *hir.AnonymousObjectExpr:
		b.visitDecl(declKey(k.Decl))
	case *hir.CollectionLiteral:
		b.visitExprs(body, k.Elements)
	case *hir.DelegatedConstructorCall:
		for _, a := range k.Arguments {
			b.visitExpr(body, a.Expr)
		}
	case *hir.MultiDelegatedConstructorCall:
		b.visitExprs(body, k.Calls)
	case *hir.WrappedDelegate:
		// Only visit expression: provideDelegateCall contains it again.
		b.visitExpr(body, k.Expression)
	case *hir.QualifiedErrorAccess:
		b.visitExpr(body, k.Receiver)
		b.visitExpr(body, k.Selector)
	case *hir.ErrorExpr:
		b.visitOpt(body, k.Expression)
		if k.HasNonExpression {
			if k.NonExpression.IsDecl {
				b.visitDecl(declKey(k.NonExpression.Decl))
			} else {
				b.visitExpr(body, k.NonExpression.Expr)
			}
		}
	}
}

func (b *miniCfgBuilder) visitLoop(body sema.BodyId, e, first, second sema.ExprId) {
	entry := b.flow
	inside := b.visitWithLexicalScope(func() {
		b.visitExpr(body, first)
		b.visitExpr(body, second)
	})
	b.recordAssignments(entry, &inside)
	// All forks in the loop should have the same set of variables assigned later.
	b.recordAssignments(b.flow, &inside)
	forked := b.newFlow([]int{entry})
	b.flow = forked
	b.forks[forkKey{isLoop: true, loop: LoopKey{body, e}}] = miniFork{forked, inside}
}
