// Package semantic is the resolver's implementation of the lint rules' semantic model
// (semantic.Backend) for one resolved file: port of crates/kestrel_resolve/src/semantic.rs.
//
// Resolved bodies are indexed once per file by CST node: the outermost expression with a real
// source per node, the expression owning each resolved callee reference, declared symbols and
// resolved type references of bodies. Compiler diagnostics (body diagnostics plus the checker
// stage) are computed on first use only.
package semantic

import (
	"fmt"
	"sort"
	"strings"
	"sync"
	"unicode"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/checkers"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/sema/typesystem"
	api "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

// exprRef is an expression of a body of the file (e 0: none).
type exprRef struct {
	b uint32
	e sema.ExprId
}

// nodeMap is a dense map keyed by syntax node index.
type nodeMap[V comparable] struct{ slots []V }

func newNodeMap[V comparable](n int) nodeMap[V] { return nodeMap[V]{make([]V, n)} }

// reuse is a zero map of n slots on the storage of slots (zeroed when it was released).
func reuse[V comparable](slots []V, n int) nodeMap[V] {
	if cap(slots) < n {
		return newNodeMap[V](n)
	}
	return nodeMap[V]{slots[:n]}
}

// calleeSlot is the callee of a node while New indexes the calls (real ones win).
type calleeSlot struct {
	ref  exprRef
	real bool
}

// tables are the slot storage of a FileSemantic, returned to tablePool by Release (zeroed)
// and reused by the next New: a file's semantic model allocates nothing per node when
// semantic models are released as files are done (the pipelined lint).
type tables struct {
	exprs, desugared, callees []exprRef
	decls                     []api.SymbolHandle
	typeRefs                  []sema.TypeId
	calleeSlots               []calleeSlot
}

var tablePool sync.Pool

// Release returns the semantic model's tables for reuse: s must not be used afterwards (nor
// anything that reads it). Semantic models that are not released are garbage collected.
func (s *FileSemantic) Release() {
	// The models of other files this one inspected declarations of (otherFile) are its own.
	for _, o := range s.others {
		if o != s {
			o.release()
		}
	}
	s.others = nil
	s.release()
}

func (s *FileSemantic) release() {
	s.lease.Release()
	s.lease = body.BodyLease{}
	t := s.tables
	if t == nil {
		t = &tables{}
	}
	t.exprs, t.desugared, t.callees = zeroed(s.exprs.slots), zeroed(s.desugared.slots), zeroed(s.callees.slots)
	t.decls, t.typeRefs = zeroed(s.decls.slots), zeroed(s.typeRefs.slots)
	s.tables = nil
	s.exprs, s.desugared, s.callees, s.decls, s.typeRefs = nodeMap[exprRef]{}, nodeMap[exprRef]{}, nodeMap[exprRef]{}, nodeMap[api.SymbolHandle]{}, nodeMap[sema.TypeId]{}
	tablePool.Put(t)
}

func zeroed[V any](slots []V) []V {
	clear(slots[:cap(slots)])
	return slots[:0]
}

func (m *nodeMap[V]) get(n NodeID) (V, bool) {
	var zero V
	if int(n) >= len(m.slots) {
		return zero, false
	}
	v := m.slots[n]
	return v, v != zero
}

func (m *nodeMap[V]) slot(n uint32) *V {
	if int(n) >= len(m.slots) {
		m.slots = append(m.slots, make([]V, int(n)+1-len(m.slots))...)
	}
	return &m.slots[n]
}

func (m *nodeMap[V]) insert(n uint32, v V) { *m.slot(n) = v }

func (m *nodeMap[V]) orInsert(n uint32, v V) {
	var zero V
	if s := m.slot(n); *s == zero {
		*s = v
	}
}

// FileSemantic is the semantic model of one file of a resolved body phase.
type FileSemantic struct {
	// tables is the storage to return on Release (nil once released).
	tables *tables
	// lease keeps the file's bodies from being released while the model reads them (until
	// Release).
	lease       body.BodyLease
	phase       *body.Phase
	session     sema.SessionId
	fileIdx     uint32
	file        sema.FileId
	tree        *Tree
	sourceTrees func(sema.FileId) *Tree
	bodies      []*body.ResolvedBody
	exprs       nodeMap[exprRef]
	// desugared is the outermost expression per node among those with a desugared source.
	desugared         nodeMap[exprRef]
	callees           nodeMap[exprRef]
	decls             nodeMap[api.SymbolHandle]
	typeRefs          nodeMap[sema.TypeId]
	headerDiagnostics []resolver.Diagnostic
	diagnosticsOnce   sync.Once
	diagnostics       []api.CompilerDiagnostic
	// others are the models of other files reached through declarations (shared along the
	// chain; a model is used by one goroutine).
	others map[sema.FileId]*FileSemantic
}

func symHandle(s hir.ResolvedSymbol) api.SymbolHandle {
	switch s.Kind {
	case hir.SymCallable:
		return api.CallableHandle(uint32(s.Callable))
	case hir.SymClass:
		return api.ClassHandle(uint32(s.Class))
	}
	return api.TypeParameterHandle(uint32(s.TypeParam))
}

func receiverOwner(o hir.ThisOwner) api.ReceiverOwner {
	switch o.Kind {
	case hir.ThisClass:
		return api.ReceiverOwner{Kind: api.OwnerClass, Symbol: api.ClassHandle(uint32(o.Class))}
	case hir.ThisExtensionReceiver:
		return api.ReceiverOwner{Kind: api.OwnerExtensionReceiverOf, Symbol: api.CallableHandle(uint32(o.Callable))}
	}
	return api.ReceiverOwner{Kind: api.OwnerContextParameterOf, Symbol: api.CallableHandle(uint32(o.Callable))}
}

// boundThis is the owner of a `this` receiver expression (implicit: only implicit receivers).
func boundThis(arena *hir.Body, e sema.ExprId, implicit bool) (api.ReceiverOwner, bool) {
	for {
		switch k := arena.Expr(e).Kind.(type) {
		case *hir.SmartCast:
			e = k.Original
			continue
		case *hir.QualifiedAccess:
			if k.Callee.Kind == hir.RefBoundThis {
				t := k.Callee.BoundThis
				if t.HasBound && (t.IsImplicit || !implicit) {
					return receiverOwner(t.Bound), true
				}
			}
		}
		return api.ReceiverOwner{}, false
	}
}

func calleeOf(kind hir.ExprKind) (*hir.Reference, bool) {
	switch k := kind.(type) {
	case *hir.QualifiedAccess:
		return &k.Callee, true
	case *hir.Call:
		return &k.Callee, true
	case *hir.CallableReference:
		return &k.Callee, true
	case *hir.ComponentCall:
		return &k.Callee, true
	case *hir.DelegatedConstructorCall:
		return &k.Callee, true
	}
	return nil, false
}

func referenceSource(r *hir.Reference) (sema.Source, bool) {
	switch r.Kind {
	case hir.RefResolvedNamed:
		return r.Source, true
	case hir.RefResolvedError:
		return r.ResolvedError.Source, true
	}
	return sema.Source{}, false
}

// psiChildren are the children of n.
func children(t *Tree, n NodeID) []NodeID {
	var out []NodeID
	for c, ok := t.FirstChild(n); ok; c, ok = t.NextSibling(c) {
		out = append(out, c)
	}
	return out
}

// expressionChildren are the children of n that are KtExpressions.
func expressionChildren(t *Tree, n NodeID) []NodeID {
	var out []NodeID
	for c, ok := t.FirstChild(n); ok; c, ok = t.NextSibling(c) {
		if IsExpressionKind(t.Kind(c)) {
			out = append(out, c)
		}
	}
	return out
}

func nthExpressionChild(t *Tree, n NodeID, i int) (NodeID, bool) {
	for c, ok := t.FirstChild(n); ok; c, ok = t.NextSibling(c) {
		if IsExpressionKind(t.Kind(c)) {
			if i == 0 {
				return c, true
			}
			i--
		}
	}
	return 0, false
}

func childOfKind(t *Tree, n NodeID, k Kind) (NodeID, bool) {
	for c, ok := t.FirstChild(n); ok; c, ok = t.NextSibling(c) {
		if t.Kind(c) == k {
			return c, true
		}
	}
	return 0, false
}

func parentOfKind(t *Tree, n NodeID, k Kind) (NodeID, bool) {
	p, ok := t.ParentOK(n)
	if !ok || t.Kind(p) != k {
		return 0, false
	}
	return p, true
}

var expressionKinds = NewKindSet(NULL, BOOLEAN_CONSTANT, FLOAT_CONSTANT, CHARACTER_CONSTANT, INTEGER_CONSTANT, STRING_TEMPLATE, PARENTHESIZED,
	RETURN, THROW, CONTINUE, BREAK, IF, TRY, FOR, WHILE, DO_WHILE, BLOCK, LAMBDA_EXPRESSION, ANNOTATED_EXPRESSION, REFERENCE_EXPRESSION,
	ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION, OPERATION_REFERENCE, LABEL, THIS_EXPRESSION, SUPER_EXPRESSION, BINARY_EXPRESSION,
	BINARY_WITH_TYPE, IS_EXPRESSION, PREFIX_EXPRESSION, POSTFIX_EXPRESSION, LABELED_EXPRESSION, CALL_EXPRESSION, ARRAY_ACCESS_EXPRESSION,
	DOT_QUALIFIED_EXPRESSION, CALLABLE_REFERENCE_EXPRESSION, CLASS_LITERAL_EXPRESSION, SAFE_ACCESS_EXPRESSION, OBJECT_LITERAL, WHEN,
	COLLECTION_LITERAL_EXPRESSION, FUNCTION_LITERAL)

// IsExpressionKind: the KtExpression node kinds (mirror of the lint psi's isExpression).
func IsExpressionKind(k Kind) bool { return expressionKinds.Contains(k) }

// New indexes a file; tree must be the tree the file's HIR was built from, header the
// diagnostics of the header phases reported for this file.
func New(phase *body.Phase, file sema.FileId, tree *Tree, header []resolver.Diagnostic) *FileSemantic {
	r := phase.R
	session, fileIdx := r.FileLoc(file)
	lease, ok := phase.AcquireBody(file)
	if !ok {
		panic(fmt.Sprintf("semantic: model of file %d after its bodies were released", file))
	}
	bodies := phase.FileResults(file)
	n := tree.Len()
	t, _ := tablePool.Get().(*tables)
	if t == nil {
		t = &tables{}
	}
	s := &FileSemantic{lease: lease, phase: phase, session: session, fileIdx: fileIdx, file: file, tree: tree, bodies: bodies,
		exprs: reuse(t.exprs, n), desugared: reuse(t.desugared, n), decls: reuse(t.decls, n),
		typeRefs: reuse(t.typeRefs, n), headerDiagnostics: header, tables: t}
	callees := reuse(t.calleeSlots, n)
	hf := r.Session(session).File(fileIdx)
	fileSymbols := &r.Session(session).Sources.FileSymbols[fileIdx]
	for i := range hf.Arena.Decls {
		d := &hf.Arena.Decls[i]
		if d.Source.Kind != sema.SrcReal || d.Source.Src.IsNone() {
			continue
		}
		ds := fileSymbols.Get(sema.DeclIdOf(i))
		var h api.SymbolHandle
		switch ds.Kind {
		case resolver.DeclClass:
			h = api.ClassHandle(uint32(ds.Class))
		case resolver.DeclCallable:
			h = api.CallableHandle(uint32(ds.Callable))
		case resolver.DeclTypeParameter:
			h = api.TypeParameterHandle(uint32(ds.Param))
		default:
			continue
		}
		s.decls.orInsert(uint32(d.Source.Src), h)
	}
	if annotations, ok := r.AnnotationClasses(session, fileIdx); ok {
		// A type ref naming a type alias resolves to the alias (KaTypeAliasSymbol).
		for e, class := range annotations {
			ac, ok := hf.Arena.Expr(e).Kind.(*hir.AnnotationCall)
			if !ok {
				continue
			}
			src := hf.Arena.TypeRef(ac.TypeRef).Source
			if src.Kind != sema.SrcReal || src.Src.IsNone() {
				continue
			}
			ty, ok := r.AliasedAnnotationType(session, fileIdx, e)
			if !ok {
				ty = sema.ClassType(class, nil, false)
			}
			s.typeRefs.insert(uint32(src.Src), ty)
		}
	}
	for bi, b := range bodies {
		bi := uint32(bi)
		arena := &b.Arena
		for i := range arena.Decls {
			d := &arena.Decls[i]
			if d.Source.Kind != sema.SrcReal || d.Source.Src.IsNone() || i >= len(b.DeclSymbols) {
				continue
			}
			ls := b.DeclSymbols[i]
			var h api.SymbolHandle
			switch ls.Kind {
			case body.LocalCallable:
				h = api.CallableHandle(uint32(ls.Callable))
			case body.LocalClass:
				h = api.ClassHandle(uint32(ls.Class))
			case body.LocalTypeParameter:
				h = api.TypeParameterHandle(uint32(ls.TypeParam))
			default:
				continue
			}
			s.decls.orInsert(uint32(d.Source.Src), h)
		}
		for i := range arena.TypeRefs {
			t := &arena.TypeRefs[i]
			if t.Ty != 0 && t.Source.Kind == sema.SrcReal && !t.Source.Src.IsNone() {
				s.typeRefs.orInsert(uint32(t.Source.Src), t.Ty)
			}
		}
		body.Walk(arena, b.Root, func(e sema.ExprId) {
			expr := arena.Expr(e)
			if !expr.Source.Src.IsNone() {
				switch expr.Source.Kind {
				case sema.SrcReal:
					// The outermost node with a source wins (e.g. a smart cast over its original).
					s.exprs.orInsert(uint32(expr.Source.Src), exprRef{bi, e})
					// A resolved qualifier has the source of the whole `a.B`; the Analysis API
					// still resolves the name `B` to it.
					node := NodeID(expr.Source.Src)
					if _, ok := expr.Kind.(*hir.ResolvedQualifierExpr); ok {
						if k := tree.Kind(node); k == DOT_QUALIFIED_EXPRESSION || k == SAFE_ACCESS_EXPRESSION {
							if sel, ok := nthExpressionChild(tree, node, 1); ok {
								s.exprs.orInsert(uint32(sel), exprRef{bi, e})
							}
						}
					}
				case sema.SrcDesugared:
					s.desugared.orInsert(uint32(expr.Source.Src), exprRef{bi, e})
				}
			}
			if c, ok := calleeOf(expr.Kind); ok {
				if src, ok := referenceSource(c); ok && !src.Src.IsNone() {
					// Several calls may share a callee node (`a !in b` is `!a.contains(b)`): the
					// one with a real source wins over desugared ones.
					real := src.Kind == sema.SrcReal
					slot := callees.slot(uint32(src.Src))
					if slot.ref.e == 0 || (real && !slot.real) {
						*slot = calleeSlot{exprRef{bi, e}, real}
					}
				}
			}
		})
		// Header annotation arguments share an arena but only the first argument is its root.
		for i := range arena.Exprs {
			expr := &arena.Exprs[i]
			if expr.Source.Kind != sema.SrcReal || expr.Source.Src.IsNone() || expr.Ty == 0 {
				continue
			}
			e := sema.ExprIdOf(i)
			s.exprs.orInsert(uint32(expr.Source.Src), exprRef{bi, e})
			if c, ok := calleeOf(expr.Kind); ok {
				if src, ok := referenceSource(c); ok && !src.Src.IsNone() {
					if slot := callees.slot(uint32(src.Src)); slot.ref.e == 0 {
						*slot = calleeSlot{exprRef{bi, e}, src.Kind == sema.SrcReal}
					}
				}
			}
		}
	}
	s.callees = reuse(t.callees, len(callees.slots))
	for i, c := range callees.slots {
		s.callees.slots[i] = c.ref
	}
	t.calleeSlots = zeroed(callees.slots)
	return s
}

// WithSourceTrees supplies the source trees for declaration inspection across files (by
// global FileId; the exact trees the project's HIR was built from).
func (s *FileSemantic) WithSourceTrees(lookup func(sema.FileId) *Tree) *FileSemantic {
	s.sourceTrees = lookup
	return s
}

func (s *FileSemantic) arena(b uint32) *hir.Body { return &s.bodies[b].Arena }

func (s *FileSemantic) env() resolver.SessionEnv { return s.phase.R.Env(s.session) }

func (s *FileSemantic) types() typesystem.Context { return s.phase.R.TypeContext(s.session) }

// unwrapCall looks through nodes that wrap the call FIR attaches the information to.
func (s *FileSemantic) unwrapCall(b uint32, e sema.ExprId) sema.ExprId {
	arena := s.arena(b)
	for {
		switch k := arena.Expr(e).Kind.(type) {
		case *hir.SmartCast:
			e = k.Original
		case *hir.IntegerLiteralOperatorCall:
			e = k.Call
		case *hir.SafeCall:
			e = k.Selector
		case *hir.Comparison:
			e = k.CompareToCall
		case *hir.FunctionTypeConversion:
			e = k.Expression
		default:
			return e
		}
	}
}

func (s *FileSemantic) isCallee(r exprRef) bool {
	_, ok := calleeOf(s.arena(r.b).Expr(r.e).Kind)
	return ok
}

func (s *FileSemantic) callExpr(node NodeID) (exprRef, bool) {
	t := s.tree
	if r, ok := s.exprs.get(node); ok {
		r.e = s.unwrapCall(r.b, r.e)
		if s.isCallee(r) {
			return r, true
		}
	}
	if r, ok := s.callees.get(node); ok {
		// `a !in b` is `!b.contains(a)`: the operator stands for `contains`.
		if t.Kind(node) == OPERATION_REFERENCE && t.Str(node) == "!in" {
			if c, ok := s.arena(r.b).Expr(r.e).Kind.(*hir.Call); ok && c.Callee.Kind == hir.RefResolvedNamed && c.Callee.Name.String() == "not" && c.ExplicitReceiver != 0 {
				return exprRef{r.b, s.unwrapCall(r.b, c.ExplicitReceiver)}, true
			}
		}
		return r, true
	}
	// The target of an assignment (`x = ...`, `a.x = ...`): the assignment's lvalue.
	if p, ok := parentOfKind(t, node, BINARY_EXPRESSION); ok {
		if first, ok := nthExpressionChild(t, p, 0); ok && first == node {
			if r, ok := s.exprs.get(p); ok {
				if a, ok := s.arena(r.b).Expr(r.e).Kind.(*hir.Assignment); ok {
					l := exprRef{r.b, s.unwrapCall(r.b, a.LValue)}
					if s.isCallee(l) {
						return l, true
					}
				}
			}
		}
	}
	// The operator of `a op= b`: `a = a.op(b)` or `a.opAssign(b)`, attached to the binary expression.
	if t.Kind(node) == OPERATION_REFERENCE {
		p, ok := t.ParentOK(node)
		if !ok {
			return exprRef{}, false
		}
		r, ok := s.exprs.get(p)
		if !ok {
			if r, ok = s.desugared.get(p); !ok {
				return exprRef{}, false
			}
		}
		e := s.unwrapCall(r.b, r.e)
		target := e
		if a, ok := s.arena(r.b).Expr(e).Kind.(*hir.Assignment); ok {
			target = s.unwrapCall(r.b, a.RValue)
		}
		x := exprRef{r.b, target}
		return x, s.isCallee(x)
	}
	switch t.Kind(node) {
	case CALL_EXPRESSION:
		callee, ok := nthExpressionChild(t, node, 0)
		if !ok {
			return exprRef{}, false
		}
		if c, ok := s.callees.get(callee); ok {
			return c, true
		}
		// The selector call of `a.f()`: FIR attaches the call to the qualified expression.
		p, ok := t.ParentOK(node)
		if !ok {
			return exprRef{}, false
		}
		if k := t.Kind(p); k != DOT_QUALIFIED_EXPRESSION && k != SAFE_ACCESS_EXPRESSION {
			return exprRef{}, false
		}
		if sel, ok := nthExpressionChild(t, p, 1); !ok || sel != node {
			return exprRef{}, false
		}
		r, ok := s.exprs.get(p)
		if !ok {
			return exprRef{}, false
		}
		x := exprRef{r.b, s.unwrapCall(r.b, r.e)}
		return x, s.isCallee(x)
	case DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION:
		sel, ok := nthExpressionChild(t, node, 1)
		if !ok || sel == node {
			return exprRef{}, false
		}
		return s.callExpr(sel)
	case BINARY_EXPRESSION, PREFIX_EXPRESSION, POSTFIX_EXPRESSION:
		op, ok := childOfKind(t, node, OPERATION_REFERENCE)
		if !ok {
			return exprRef{}, false
		}
		return s.callees.get(op)
	case PARENTHESIZED, ANNOTATED_EXPRESSION, LABELED_EXPRESSION:
		ex := expressionChildren(t, node)
		if len(ex) == 0 {
			return exprRef{}, false
		}
		return s.callExpr(ex[len(ex)-1])
	}
	return exprRef{}, false
}

// equalityOperatorCall is resolveToCall() of the operation reference of `==`/`!=`
// (FirEqualityOperatorCall): the `equals` member of the left operand's class.
func (s *FileSemantic) equalityOperatorCall(node NodeID) (api.CallInfo, bool) {
	t := s.tree
	if t.Kind(node) != OPERATION_REFERENCE {
		return api.CallInfo{}, false
	}
	binary, ok := parentOfKind(t, node, BINARY_EXPRESSION)
	if !ok {
		return api.CallInfo{}, false
	}
	eq := false
	for _, c := range children(t, node) {
		if k := t.Kind(c); k == EQEQ || k == EXCLEQ {
			eq = true
		}
	}
	if !eq {
		return api.CallInfo{}, false
	}
	left, ok1 := nthExpressionChild(t, binary, 0)
	right, ok2 := nthExpressionChild(t, binary, 1)
	if !ok1 || !ok2 {
		return api.CallInfo{}, false
	}
	lh, ok := s.ExpressionType(left)
	if !ok {
		return api.CallInfo{}, false
	}
	leftType := sema.TypeId(lh)
	expanded := leftType
	if x, ok := s.env().ExpandTypeAlias(leftType); ok {
		expanded = x
	}
	classID := expanded.LowerBoundIfFlexible().ClassId()
	if classID == 0 {
		return api.CallInfo{}, false
	}
	class, ok := s.phase.R.ClassLike(s.session, classID)
	if !ok {
		return api.CallInfo{}, false
	}
	scope := s.phase.ScopeSession(s.session).UnsubstitutedScope(class)
	name := sema.NewName("equals")
	if _, ok := scope.CallableNames()[name]; !ok {
		return api.CallInfo{}, false
	}
	var equals sema.CallableSymbol
	scope.ProcessFunctionsByName(name, func(f sema.CallableSymbol) {
		if equals != 0 || f.Kind() != sema.CallableFunction || f.Name() != name {
			return
		}
		if sig, ok := f.Data().Signature.Get(); ok && len(sig.ValueParameters) == 1 {
			equals = f
		}
	})
	if equals == 0 {
		return api.CallInfo{}, false
	}
	return api.CallInfo{Kind: api.CallFunction, Symbol: api.CallableHandle(uint32(equals)), Node: node,
		DispatchReceiver: lh, HasDispatchReceiver: true, ExplicitReceiver: left, HasExplicitReceiver: true,
		Arguments:  []api.CallArgument{{Node: right, Parameter: 0}},
		ReturnType: api.TypeHandle(typesystem.Standard().Boolean), HasReturnType: true}, true
}

// argumentNameParameter: the name of a named argument refers to the parameter of the callee.
func (s *FileSemantic) argumentNameParameter(node NodeID) (api.SymbolHandle, bool) {
	t := s.tree
	name, ok := parentOfKind(t, node, VALUE_ARGUMENT_NAME)
	if !ok {
		return api.SymbolHandle{}, false
	}
	argument, ok := parentOfKind(t, name, VALUE_ARGUMENT)
	if !ok {
		return api.SymbolHandle{}, false
	}
	list, ok := parentOfKind(t, argument, VALUE_ARGUMENT_LIST)
	if !ok {
		return api.SymbolHandle{}, false
	}
	owner, ok := t.ParentOK(list)
	if !ok {
		return api.SymbolHandle{}, false
	}
	c, ok := s.Call(owner)
	if !ok || c.Symbol.Kind != api.HandleCallable {
		return api.SymbolHandle{}, false
	}
	callee := memberscope.UnwrapSubstitutionOverrides(sema.CallableSymbol(c.Symbol.ID))
	text := t.Str(node)
	if strings.HasPrefix(text, "`") && strings.HasSuffix(text, "`") && len(text) >= 2 {
		text = text[1 : len(text)-1]
	}
	sig, ok := callee.Data().Signature.Get()
	if !ok {
		return api.SymbolHandle{}, false
	}
	for _, p := range sig.ValueParameters {
		if p.Name.String() == text {
			if p.Symbol == 0 {
				return api.SymbolHandle{}, false
			}
			return api.CallableHandle(uint32(p.Symbol)), true
		}
	}
	return api.SymbolHandle{}, false
}

func (s *FileSemantic) callInfo(node NodeID, r exprRef) (api.CallInfo, bool) {
	arena := s.arena(r.b)
	expr := arena.Expr(r.e)
	var kind api.CallKind
	var callee *hir.Reference
	var explicit sema.ExprId
	var resolved *hir.ResolvedAccess
	implicitInvoke := false
	switch k := expr.Kind.(type) {
	case *hir.Call:
		kind, callee, explicit, resolved, implicitInvoke = api.CallFunction, &k.Callee, k.ExplicitReceiver, k.Resolved, k.IsImplicitInvoke
	case *hir.QualifiedAccess:
		kind, callee, explicit, resolved = api.CallVariableAccess, &k.Callee, k.ExplicitReceiver, k.Resolved
	case *hir.CallableReference:
		kind, callee, explicit, resolved = api.CallCallableReference, &k.Callee, k.ExplicitReceiver, k.Resolved
	case *hir.ComponentCall:
		kind, callee, explicit, resolved = api.CallFunction, &k.Callee, k.Receiver, k.Resolved
	case *hir.DelegatedConstructorCall:
		kind, callee, resolved = api.CallFunction, &k.Callee, k.Resolved
	default:
		return api.CallInfo{}, false
	}
	// successfulCallOrNull: calls resolved with an error are not successful.
	if callee.Kind != hir.RefResolvedNamed || callee.ResolvedSymbol.Kind != hir.SymCallable {
		return api.CallInfo{}, false
	}
	symbol := memberscope.UnwrapSubstitutionOverrides(callee.ResolvedSymbol.Callable)
	// A qualifier that is not a value (`LocalDate` in `LocalDate.now()`) is no receiver.
	tyOf := func(x sema.ExprId) (api.TypeHandle, bool) {
		if x == 0 {
			return 0, false
		}
		if q, ok := arena.Expr(x).Kind.(*hir.ResolvedQualifierExpr); ok && q.Q.AccessedObject == 0 {
			return 0, false
		}
		t := arena.Expr(x).Ty
		return api.TypeHandle(t), t != 0
	}
	info := api.CallInfo{Kind: kind, Symbol: api.CallableHandle(uint32(symbol)), Node: node, IsImplicitInvoke: implicitInvoke}
	if resolved != nil && resolved.HasArgumentMapping {
		for _, a := range resolved.ArgumentMapping {
			push := func(x sema.ExprId) {
				src := arena.Expr(x).Source
				if src.Kind == sema.SrcReal && !src.Src.IsNone() {
					n := NodeID(src.Src)
					info.Arguments = append(info.Arguments, api.CallArgument{Node: n, Parameter: a.Parameter, IsSpread: s.isSpreadArgument(n)})
				}
			}
			if v, ok := arena.Expr(a.Expr).Kind.(*hir.VarargArguments); ok {
				for _, x := range v.Arguments {
					push(x)
				}
			} else {
				push(a.Expr)
			}
		}
	}
	if explicit != 0 {
		if src := arena.Expr(explicit).Source; src.Kind == sema.SrcReal && !src.Src.IsNone() {
			info.ExplicitReceiver, info.HasExplicitReceiver = NodeID(src.Src), true
		}
	}
	if resolved != nil {
		info.DispatchReceiver, info.HasDispatchReceiver = tyOf(resolved.DispatchReceiver)
		info.ExtensionReceiver, info.HasExtensionRecv = tyOf(resolved.ExtensionReceiver)
		for _, p := range resolved.TypeArguments {
			if ty, ok := p.TypeOrNone(); ok {
				info.TypeArguments = append(info.TypeArguments, api.TypeHandle(ty))
			}
		}
		if resolved.DispatchReceiver != 0 {
			info.DispatchReceiverOwner, _ = boundThis(arena, resolved.DispatchReceiver, true)
		}
		if resolved.ExtensionReceiver != 0 {
			info.ExtensionReceiverOwner, _ = boundThis(arena, resolved.ExtensionReceiver, true)
		}
	}
	if expr.Ty != 0 {
		info.ReturnType, info.HasReturnType = api.TypeHandle(expr.Ty), true
	}
	return info, true
}

func (s *FileSemantic) isSpreadArgument(n NodeID) bool {
	t := s.tree
	p, ok := parentOfKind(t, n, VALUE_ARGUMENT)
	if !ok {
		return false
	}
	_, ok = childOfKind(t, p, MUL)
	return ok
}

// isVarargParameter: a value parameter symbol is declared vararg (from its declaration).
func (s *FileSemantic) isVarargParameter(c sema.CallableSymbol) bool {
	isVararg := func(k hir.DeclKind) bool {
		v, ok := k.(*hir.ValueParameterDecl)
		return ok && v.IsVararg
	}
	o := c.Data().Origin
	switch o.Kind {
	case sema.OriginSource:
		sid, i := s.phase.R.FileLoc(o.File)
		return isVararg(s.phase.R.Session(sid).File(i).Arena.Decl(o.Decl).Kind)
	case sema.OriginLocal:
		b := s.resolved(o.File, o.Body)
		return b != nil && isVararg(b.Arena.Decl(o.Decl).Kind)
	}
	return false
}

// resolved is a published body, of another file once that file's bodies are all resolved (a
// lint running in the pipelined body phase may ask before that file's worker got to it).
func (s *FileSemantic) resolved(file sema.FileId, id sema.BodyId) *body.ResolvedBody {
	if file != s.file {
		return s.phase.ResolvedAwait(file, id)
	}
	return s.phase.Resolved(file, id)
}

func (s *FileSemantic) classSymbol(id sema.ClassId) (sema.ClassSymbol, bool) {
	return s.phase.R.ClassLike(s.session, id)
}

func (s *FileSemantic) classStatus(c sema.ClassSymbol) (sema.Status, bool) {
	if st, ok := c.Data().Status.Get(); ok {
		return st, true
	}
	if c.Data().Origin.IsSource() {
		return s.phase.R.ClassStatus(c), true
	}
	return sema.Status{}, false
}

func (s *FileSemantic) fileTreeNode(o sema.Origin) (NodeID, bool) {
	if o.File != s.file {
		return 0, false
	}
	switch o.Kind {
	case sema.OriginSource:
		sid, i := s.phase.R.FileLoc(o.File)
		src := s.phase.R.Session(sid).File(i).Arena.Decl(o.Decl).Source
		return NodeID(src.Src), !src.Src.IsNone()
	case sema.OriginLocal:
		b := s.phase.Resolved(o.File, o.Body)
		if b == nil {
			return 0, false
		}
		src := b.Arena.Decl(o.Decl).Source
		return NodeID(src.Src), !src.Src.IsNone()
	}
	return 0, false
}

// superclasses adds the classes that ty's classifier is or inherits from.
func (s *FileSemantic) superclasses(ty sema.TypeId, out map[sema.ClassId]bool) {
	env := s.env()
	stack := []sema.TypeId{ty}
	seen := map[sema.TypeId]bool{}
	for len(stack) > 0 {
		t := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if seen[t] {
			continue
		}
		seen[t] = true
		d := t.Value()
		switch d.Kind {
		case sema.KClass:
			if x, ok := env.ExpandTypeAlias(t); ok && x != t {
				stack = append(stack, x)
				continue
			}
			if !out[d.Class] {
				out[d.Class] = true
				if sup, ok := env.ClassSupertypes(d.Class); ok {
					stack = append(stack, sup...)
				}
			}
		case sema.KTypeParameter:
			if b, ok := d.Param.Data().Bounds.Get(); ok {
				stack = append(stack, b...)
			}
		case sema.KFlexible, sema.KDefinitelyNotNull:
			stack = append(stack, d.Lower)
		case sema.KIntersection:
			stack = append(stack, d.Types()...)
		case sema.KCaptured:
			stack = append(stack, d.Constructor.Supertypes()...)
		}
	}
}

func (s *FileSemantic) convertConst(v *sema.ConstValue) api.ConstantValue {
	switch v.Kind {
	case sema.ConstBool:
		return api.ConstantValue{Kind: api.ConstBool, Bool: v.I != 0}
	case sema.ConstChar:
		r := rune(v.I)
		if r < 0 || r > unicode.MaxRune || (r >= 0xD800 && r <= 0xDFFF) {
			r = unicode.ReplacementChar
		}
		return api.ConstantValue{Kind: api.ConstChar, Char: r}
	case sema.ConstByte, sema.ConstShort, sema.ConstInt, sema.ConstLong:
		return api.ConstantValue{Kind: api.ConstInt, Int: v.I}
	case sema.ConstUByte, sema.ConstUShort, sema.ConstUInt, sema.ConstULong:
		return api.ConstantValue{Kind: api.ConstUInt, UInt: uint64(v.I)}
	case sema.ConstFloat, sema.ConstDouble:
		return api.ConstantValue{Kind: api.ConstFloat, Float: v.F}
	case sema.ConstString:
		return api.ConstantValue{Kind: api.ConstString, Str: v.S}
	case sema.ConstNull:
		return api.ConstantValue{Kind: api.ConstNull}
	case sema.ConstEnum:
		return api.ConstantValue{Kind: api.ConstEnum, Str: v.Class.FqName().String(), Entry: v.Name.String()}
	case sema.ConstClass:
		return api.ConstantValue{Kind: api.ConstClass, Class: api.TypeHandle(v.Type)}
	case sema.ConstAnnotation:
		a := s.convertAnnotation(v.Annotation)
		return api.ConstantValue{Kind: api.ConstAnnotation, Annotation: &a}
	}
	items := make([]api.ConstantValue, len(v.Array))
	for i := range v.Array {
		items[i] = s.convertConst(&v.Array[i])
	}
	return api.ConstantValue{Kind: api.ConstArray, Array: items}
}

func (s *FileSemantic) convertAnnotation(a *sema.AnnotationValue) api.AnnotationInfo {
	info := api.AnnotationInfo{FqName: a.ClassId.FqName().String()}
	for i := range a.Arguments {
		info.Arguments = append(info.Arguments, api.AnnotationArgument{Name: a.Arguments[i].Name.String(), Value: s.convertConst(&a.Arguments[i].Value)})
	}
	return info
}

func (s *FileSemantic) computeDiagnostics() []api.CompilerDiagnostic {
	r := s.phase.R
	all := append([]resolver.Diagnostic(nil), s.headerDiagnostics...)
	for _, b := range s.bodies {
		all = body.BodyDiagnostics(s.file, b, all)
	}
	input := checkers.FileInput{R: r, Session: s.session, FileIdx: s.fileIdx, Tree: s.tree, Bodies: checkers.PhaseBodies{P: s.phase, File: s.file}, Settings: checkers.DefaultDiagnosticSettings}
	all = append(all, checkers.CheckFileSettingsIndependent(s.phase, input)...)
	all = checkers.FinishFile(input, all)
	out := make([]api.CompilerDiagnostic, 0, len(all))
	for i := range all {
		d := &all[i]
		start, end, ok := d.Range(s.tree)
		if !ok {
			continue
		}
		msg, ok := resolver.RenderMessage(d.Factory, d.Args)
		if !ok {
			msg = d.Factory
		}
		out = append(out, api.CompilerDiagnostic{Factory: d.Factory, Node: NodeID(d.Source.Src), Start: start, End: end, Args: d.Args, Message: msg})
	}
	out = append(out, s.unreachableCodeDiagnostics()...)
	sort.SliceStable(out, func(i, j int) bool { return compareDiagnostics(&out[i], &out[j]) < 0 })
	dedup := out[:0]
	for i := range out {
		if len(dedup) > 0 && diagnosticsEqual(&dedup[len(dedup)-1], &out[i]) {
			continue
		}
		dedup = append(dedup, out[i])
	}
	return dedup
}

func compareDiagnostics(a, b *api.CompilerDiagnostic) int {
	if a.Node != b.Node {
		return cmpU(uint32(a.Node), uint32(b.Node))
	}
	if a.Start != b.Start {
		return cmpU(a.Start, b.Start)
	}
	if c := strings.Compare(a.Factory, b.Factory); c != 0 {
		return c
	}
	for i := 0; i < len(a.Args) && i < len(b.Args); i++ {
		if c := strings.Compare(a.Args[i], b.Args[i]); c != 0 {
			return c
		}
	}
	return len(a.Args) - len(b.Args)
}

func cmpU(a, b uint32) int {
	if a < b {
		return -1
	}
	return 1
}

func diagnosticsEqual(a, b *api.CompilerDiagnostic) bool {
	if a.Factory != b.Factory || a.Node != b.Node || a.Start != b.Start || a.End != b.End || a.Message != b.Message || len(a.Args) != len(b.Args) {
		return false
	}
	for i := range a.Args {
		if a.Args[i] != b.Args[i] {
			return false
		}
	}
	return true
}

// unreachableCodeDiagnostics is UnreachableCodeChecker: one UNREACHABLE_CODE per dead element
// not inside another dead element (by source range).
func (s *FileSemantic) unreachableCodeDiagnostics() []api.CompilerDiagnostic {
	t := s.tree
	type rng struct {
		start, end uint32
		n          NodeID
	}
	var ranges []rng
	for _, src := range s.phase.UnreachableCode(s.file) {
		n := NodeID(src.Src)
		ranges = append(ranges, rng{t.Start(n), t.End(n), n})
	}
	sort.Slice(ranges, func(i, j int) bool {
		a, b := ranges[i], ranges[j]
		if a.start != b.start {
			return a.start < b.start
		}
		if a.end != b.end {
			return a.end > b.end
		}
		return a.n < b.n
	})
	var out []api.CompilerDiagnostic
	var outerEnd uint32
	for i, x := range ranges {
		if i > 0 && x == ranges[i-1] {
			continue
		}
		if len(out) > 0 && x.end <= outerEnd {
			continue
		}
		outerEnd = x.end
		msg, ok := resolver.RenderMessage("UNREACHABLE_CODE", nil)
		if !ok {
			msg = "Unreachable code."
		}
		out = append(out, api.CompilerDiagnostic{Factory: "UNREACHABLE_CODE", Node: x.n, Start: x.start, End: x.end, Message: msg})
	}
	return out
}
