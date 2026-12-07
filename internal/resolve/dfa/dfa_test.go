package dfa

// Data flow tests driven by hand (port of crates/kestrel_resolve/src/dfa/tests.rs): each test
// parses a snippet (for the declarations the graph builder and the assignment analyzer read
// from HIR) and then makes the DataFlowAnalyzer calls body resolution makes for it, in
// FirExpressionsResolveTransformer order, with expression identities, types and callees
// supplied by a test host.

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/hir/rawbuilder"
	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// ------------------------------------------------------------------------------ environment

type classEntry struct {
	info   ts.ClassInfo
	supers []sema.TypeId
}

type testEnv struct {
	classes map[sema.ClassId]classEntry
	cache   *ts.CorrespondingSupertypesCache
}

func (e *testEnv) ClassInfo(c sema.ClassId) (ts.ClassInfo, bool) {
	x, ok := e.classes[c]
	return x.info, ok
}
func (e *testEnv) ClassTypeParameters(sema.ClassId) []sema.TypeParamId { return nil }
func (e *testEnv) ClassSupertypes(c sema.ClassId) ([]sema.TypeId, bool) {
	x, ok := e.classes[c]
	return x.supers, ok
}
func (e *testEnv) ExpandTypeAlias(sema.TypeId) (sema.TypeId, bool) { return 0, false }
func (e *testEnv) TypeParameterBounds(p sema.TypeParamId) []sema.TypeId {
	if b, ok := p.Data().Bounds.Get(); ok {
		return b
	}
	return []sema.TypeId{st().NullableAny}
}
func (e *testEnv) SupportsFeature(f ts.LanguageFeature) bool {
	return f.IsEnabledByDefault(ts.Kotlin23)
}
func (e *testEnv) CorrespondingSupertypesCache() *ts.CorrespondingSupertypesCache { return e.cache }

func newTestEnv() *testEnv {
	s := st()
	any := []sema.TypeId{s.Any}
	cs := sema.ParseClassId("kotlin/CharSequence")
	csT := sema.ClassType(cs, nil, false)
	info := func(kind sema.ClassKind, modality sema.Modality) ts.ClassInfo {
		return ts.ClassInfo{Like: sema.ClassLikeKind{Tag: sema.LikeClass, Class: kind}, Status: sema.Status{Visibility: sema.Public, Modality: modality}}
	}
	classes := map[sema.ClassId]classEntry{sema.ParseClassId("kotlin/Any"): {info(sema.KindClass, sema.Open), nil}}
	for _, c := range []string{"kotlin/Int", "kotlin/Boolean", "kotlin/Unit", "kotlin/Nothing"} {
		classes[sema.ParseClassId(c)] = classEntry{info(sema.KindClass, sema.Final), any}
	}
	classes[sema.ParseClassId("kotlin/String")] = classEntry{info(sema.KindClass, sema.Final), []sema.TypeId{s.Any, csT}}
	classes[cs] = classEntry{info(sema.KindInterface, sema.Abstract), any}
	return &testEnv{classes, ts.NewCorrespondingSupertypesCache()}
}

func st() *ts.StandardTypes              { return ts.Standard() }
func nullable(t sema.TypeId) sema.TypeId { return t.WithMarkedNullable(true) }
func ns() sema.TypeId                    { return nullable(st().String) }

// ------------------------------------------------------------------------------ host

type exprData struct {
	shape ExprShape
	ty    sema.TypeId // 0: unresolved
	label string
}

type callInfo struct {
	contract  *contract.ResolvedContract
	arguments []ExprRef // 0: none
}

type invocation struct {
	kind contract.EventOccurrencesRange
	has  bool
}

type testHost struct {
	file          *hir.File
	ctx           ts.Context
	exprs         []exprData
	vars          map[sema.CallableSymbol]VariableDeclInfo
	localSyms     map[DeclKey]sema.CallableSymbol
	calls         map[ExprRef]callInfo
	invocation    map[DeclKey]invocation
	lambdaParent  map[DeclKey]ExprRef
	lastStatement map[DeclKey]LambdaLastStatement
	// declLabels are renderAsCallableDeclarationString of declarations.
	declLabels map[DeclKey]string
}

// ExprRefs are exprs indices plus one.
func (h *testHost) e(r ExprRef) *exprData { return &h.exprs[r-1] }

func (h *testHost) Ctx() ts.Context { return h.ctx }
func (h *testHost) Features() Features {
	return Features{UnstableSmartcastOnDelegatedProperties: true, AllowSmartCastsOnValueClassUnderlyingProperties: true,
		ProhibitNotNullSmartCastsBasedOnFlexibleComponentsInEquality: true, ProhibitIllegalNotNullSmartCastsInEqualities: true,
		DfaBooleanVariables: true, InferMoreImplicationsFromBooleanExpressions: true}
}
func (h *testHost) HirFile() *hir.File          { return h.file }
func (h *testHost) Shape(e ExprRef) ExprShape   { return h.e(e).shape }
func (h *testHost) SourceNode(ExprRef) sema.Src { return sema.SrcNone }
func (h *testHost) ResolvedType(e ExprRef) (sema.TypeId, bool) {
	t := h.e(e).ty
	return t, t != 0
}
func (h *testHost) VariableDeclInfo(s DfaSymbol) VariableDeclInfo {
	if s.Kind == SymCallable {
		return h.vars[s.Callable]
	}
	return VariableDeclInfo{}
}
func (h *testHost) IsInCurrentOrFriendModule(DfaSymbol) bool      { return true }
func (h *testHost) IsValueClassUnderlyingProperty(DfaSymbol) bool { return false }
func (h *testHost) SymbolType(s sema.CallableSymbol) sema.TypeId {
	t, _ := s.Data().ReturnType.Get()
	return t
}
func (h *testHost) LocalPropertySymbol(d DeclKey) (sema.CallableSymbol, bool) {
	s, ok := h.localSyms[d]
	return s, ok
}
func (h *testHost) LocalPropertyDecl(s sema.CallableSymbol) (DeclKey, bool) {
	for d, x := range h.localSyms {
		if x == s {
			return d, true
		}
	}
	return DeclKey{}, false
}
func (h *testHost) SealedSiblings(sema.ClassId) []DfaSymbol              { return nil }
func (h *testHost) EnumSiblings(sema.CallableSymbol) []DfaSymbol         { return nil }
func (h *testHost) IsClassVisibleForSmartcast(sema.ClassId) (bool, bool) { return true, true }
func (h *testHost) EqualsIsSafeForSmartCast(sema.TypeId) bool            { return false }
func (h *testHost) EqualityBoundType(sema.TypeId) (sema.TypeId, bool)    { return 0, false }
func (h *testHost) ExplicitBackingFieldType(ExprRef) (sema.TypeId, bool) { return 0, false }
func (h *testHost) EqualityBoundTypeOfParameterAccess(ExprRef) (sema.TypeId, bool) {
	return 0, false
}
func (h *testHost) ReportSmartcastToTypeVariable(ExprRef)                      {}
func (h *testHost) ThisDelegationTarget(DeclKey) (DeclKey, bool)               { return DeclKey{}, false }
func (h *testHost) ReturnResult(ExprRef) (ExprRef, bool)                       { return 0, false }
func (h *testHost) ImplicitValues(buf []ImplicitValueInfo) []ImplicitValueInfo { return buf }
func (h *testHost) ImplicitUpdated(DfaSymbol, sema.TypeId)                     {}
func (h *testHost) AnonymousFunctionLastStatement(f DeclKey) LambdaLastStatement {
	return h.lastStatement[f]
}
func (h *testHost) CallContractInfo(call ExprRef) (CallContractInfo, bool) {
	c, ok := h.calls[call]
	if !ok {
		return CallContractInfo{}, false
	}
	present := make([]bool, len(c.arguments))
	for i, a := range c.arguments {
		present[i] = a != 0
	}
	return CallContractInfo{Contract: c.contract, OrderedArguments: c.arguments, OrderedArgumentSet: present, HasOrderedArguments: true}, true
}
func (h *testHost) InvocationKind(f DeclKey) (contract.EventOccurrencesRange, bool) {
	i := h.invocation[f]
	return i.kind, i.has
}

// InlineStatus: lambdas called in place are arguments of inline functions (run) in these tests.
func (h *testHost) InlineStatus(f DeclKey) InlineStatus {
	if h.invocation[f].has {
		return Inline
	}
	return NoInline
}
func (h *testHost) LambdaArgumentParent(f DeclKey) (ExprRef, bool) {
	p, ok := h.lambdaParent[f]
	return p, ok
}

// CfgRenderHost.
func (h *testHost) FileName(sema.FileId) string      { return "test.kt" }
func (h *testHost) RenderElement(e ExprRef) string   { return h.e(e).label }
func (h *testHost) Render(e ExprRef) string          { return h.e(e).label }
func (h *testHost) OperatorToken(e ExprRef) string   { return h.e(e).label }
func (h *testHost) LoopLabel(LoopRef) (string, bool) { return "", false }
func (h *testHost) RenderCalleeReference(e ExprRef) (string, bool) {
	return h.e(e).label, true
}
func (h *testHost) RenderCallableDeclaration(d DeclKey) string {
	if l, ok := h.declLabels[d]; ok {
		return l
	}
	return "lval " + HirDecl(h.file, d).Name.String() + ": R|kotlin/Nothing|"
}
func (h *testHost) ResolvedQualifierClassId(ExprRef) (sema.ClassId, bool) { return 0, false }
func (h *testHost) RenderCallableId(function DeclKey) string {
	return "/" + HirDecl(h.file, function).Name.String()
}

// ------------------------------------------------------------------------------ fixture

type fixture struct {
	t testing.TB
	h *testHost
	a *DataFlowAnalyzer
	// f is the root function, body its body arena.
	f      DeclKey
	body   sema.BodyId
	blocks []ExprRef
}

func localSymbol(name string, kind sema.CallableKind, t sema.TypeId) sema.CallableSymbol {
	id := sema.TopLevelCallableId(sema.ParseFqName(""), sema.NewName(name))
	return sema.AllocCallable(kind, id, sema.Origin{Kind: sema.OriginSource}, func(d *sema.CallableData) { d.ReturnType.Set(t) })
}

var sharedEnv = newTestEnv()

func newFixture(t testing.TB, src string) *fixture { return fixtureWithFunction(t, src, 0) }

// fixtureWithFunction is the fixture for the index-th top-level declaration (a function).
func fixtureWithFunction(t testing.TB, src string, index int) *fixture {
	tree, err := syntax.ParseFile([]byte(src))
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	file := rawbuilder.BuildFile(tree, sema.FileIdOf(0))
	h := &testHost{file: file, ctx: ts.NewContext(sharedEnv), vars: map[sema.CallableSymbol]VariableDeclInfo{},
		localSyms: map[DeclKey]sema.CallableSymbol{}, calls: map[ExprRef]callInfo{}, invocation: map[DeclKey]invocation{},
		lambdaParent: map[DeclKey]ExprRef{}, lastStatement: map[DeclKey]LambdaLastStatement{}, declLabels: map[DeclKey]string{}}
	x := &fixture{t: t, h: h, a: NewDataFlowAnalyzer()}
	x.switchTo(index)
	t.Cleanup(x.checkFlows)
	return x
}

// snakeTestName is the Rust test name of a Go test (TestIfNotNullSmartCast ->
// if_not_null_smart_cast).
func snakeTestName(name string) string {
	name = strings.TrimPrefix(name, "Test")
	var b strings.Builder
	for i, r := range name {
		if r >= 'A' && r <= 'Z' {
			if i > 0 {
				b.WriteByte('_')
			}
			r += 'a' - 'A'
		}
		b.WriteRune(r)
	}
	return b.String()
}

// flowDump is flow_dump of the Rust tests: the flows of every node, sorted per node (synthetic
// variables are named by their Rust expression index, ours minus one).
func flowDump(cfg *Cfg, h *testHost) string {
	name := func(v DataFlowVariable) string {
		if v.Real != nil {
			return v.Real.String()
		}
		return fmt.Sprintf("#%d", v.Synthetic-1)
	}
	var out strings.Builder
	for i := range cfg.Nodes {
		n := NodeId(i)
		dead := ""
		if cfg.IsDead(n) {
			dead = " (dead)"
		}
		fmt.Fprintf(&out, "%d %s%s\n", i, RenderNode(cfg, h, n), dead)
		if !cfg.FlowInitialized(n) {
			continue
		}
		flow := &cfg.Flow(n).Flow
		var lines []string
		for _, v := range flow.AllVariablesForDebug() {
			vn := name(v)
			if v.Real != nil {
				if aliased := flow.UnwrapRealVariable(v.Real); !aliased.Equal(v.Real) {
					lines = append(lines, vn+" = "+aliased.String())
				}
			}
			if s, ok := flow.TypeStatement(v); ok {
				lines = append(lines, vn+": "+s.RenderType())
			}
			if imps, ok := flow.Implications(v); ok {
				for _, i := range imps.Items() {
					var effect string
					if i.Effect.IsType {
						effect = name(i.Effect.Type.Variable) + ": " + i.Effect.Type.RenderType()
					} else {
						effect = name(i.Effect.Operation.Variable) + " " + i.Effect.Operation.Operation.String()
					}
					lines = append(lines, vn+" "+i.Condition.Operation.String()+" => "+effect)
				}
			}
		}
		slices.Sort(lines)
		lines = slices.Compact(lines)
		for _, l := range lines {
			out.WriteString("  " + l + "\n")
		}
	}
	return out.String()
}

// checkFlows compares the flows of every node with the Rust port's (testdata/flows, written by
// the Rust tests with KESTREL_DFA_FLOW_DUMP_DIR set).
func (x *fixture) checkFlows() {
	if x.t.Failed() || len(x.a.Cfg().Nodes) > 20_000 {
		return
	}
	path := filepath.Join("testdata", "flows", snakeTestName(x.t.Name())+".txt")
	want, err := os.ReadFile(path)
	if err != nil {
		x.t.Fatalf("Rust flow dump: %v", err)
	}
	got := flowDump(x.a.Cfg(), x.h)
	if got == string(want) {
		return
	}
	gl, wl := strings.Split(got, "\n"), strings.Split(string(want), "\n")
	for i := range max(len(gl), len(wl)) {
		var g, w string
		if i < len(gl) {
			g = gl[i]
		}
		if i < len(wl) {
			w = wl[i]
		}
		if g != w {
			x.t.Fatalf("flows differ from Rust (%s) at line %d:\n go:   %q\n rust: %q", path, i+1, g, w)
		}
	}
}

// switchTo switches the fixture to the index-th top-level function.
func (x *fixture) switchTo(index int) {
	id := x.h.file.Declarations[index]
	fd, ok := x.h.file.Arena.Decl(id).Kind.(*hir.FunctionDecl)
	if !ok || fd.Body == nil {
		x.t.Fatalf("expected a function with a body")
	}
	x.body = fd.Body.Body
	x.f = DeclKey{Decl: id}
}

// nthDecl is the n-th declaration named name in the current body arena.
func (x *fixture) nthDecl(name string, n int) DeclKey {
	for i, d := range x.h.file.Body(x.body).Decls {
		if d.Name.String() == name {
			if n == 0 {
				return DeclKey{x.body, sema.DeclIdOf(i)}
			}
			n--
		}
	}
	x.t.Fatalf("no declaration %s", name)
	return DeclKey{}
}

func (x *fixture) decl(name string) DeclKey { return x.nthDecl(name, 0) }

// lambda is the n-th anonymous function of the body arena.
func (x *fixture) lambda(n int) DeclKey {
	for i, d := range x.h.file.Body(x.body).Decls {
		if _, ok := d.Kind.(*hir.AnonymousFunctionDecl); ok {
			if n == 0 {
				return DeclKey{x.body, sema.DeclIdOf(i)}
			}
			n--
		}
	}
	x.t.Fatalf("no lambda")
	return DeclKey{}
}

// loopKey is the n-th loop of the body arena.
func (x *fixture) loopKey(n int) LoopKey {
	for i, e := range x.h.file.Body(x.body).Exprs {
		switch e.Kind.(type) {
		case *hir.While, *hir.DoWhile:
			if n == 0 {
				return LoopKey{x.body, sema.ExprIdOf(i)}
			}
			n--
		}
	}
	x.t.Fatalf("no loop")
	return LoopKey{}
}

func (x *fixture) expr(shape ExprShape, t sema.TypeId, label string) ExprRef {
	x.h.exprs = append(x.h.exprs, exprData{shape, t, label})
	return ExprRef(len(x.h.exprs))
}

// nextExpr is the identity the next expr call allocates.
func (x *fixture) nextExpr() ExprRef { return ExprRef(len(x.h.exprs) + 1) }

func (x *fixture) param(name string, t sema.TypeId) sema.CallableSymbol {
	s := localSymbol(name, sema.CallableValueParameter, t)
	x.h.vars[s] = VariableDeclInfo{Kind: DeclValueParameter}
	return s
}

// local declares the local property name (a decl of the body arena).
func (x *fixture) local(name string, t sema.TypeId, isVar bool) sema.CallableSymbol {
	return x.localWithInfo(x.decl(name), name, t, PropertyInfo{IsLocal: true, IsVar: isVar, IsEffectivelyLocal: true, IsFinal: true})
}

func (x *fixture) localWithInfo(d DeclKey, name string, t sema.TypeId, info PropertyInfo) sema.CallableSymbol {
	s := localSymbol(name, sema.CallableLocalVariable, t)
	x.h.vars[s] = VariableDeclInfo{Kind: DeclProperty, Property: info}
	x.h.localSyms[d] = s
	return s
}

func finalProperty(x *fixture, name string, t sema.TypeId) sema.CallableSymbol {
	s := localSymbol(name, sema.CallableProperty, t)
	x.h.vars[s] = VariableDeclInfo{Kind: DeclProperty, Property: PropertyInfo{IsFinal: true}}
	return s
}

func calleeOf(s sema.CallableSymbol) Callee { return Callee{Symbol: CallableSym(s), IsVariable: true} }

func propertyAccess(s sema.CallableSymbol) ExprShape {
	return ExprShape{Kind: ShapeResolvable, Callee: calleeOf(s), HasCallee: true, IsPropertyAccess: true}
}

func memberAccess(s sema.CallableSymbol, receiver ExprRef) ExprShape {
	sh := propertyAccess(s)
	sh.DispatchReceiver, sh.HasDispatch = receiver, true
	return sh
}

func literal(c LiteralConst) ExprShape { return ExprShape{Kind: ShapeLiteral, Literal: c} }

func returnType(s sema.CallableSymbol) sema.TypeId {
	t, _ := s.Data().ReturnType.Get()
	return t
}

// ---- transformer emulation

func (x *fixture) start() {
	x.a.EnterFunction(x.h, x.f)
	b := x.expr(ExprShape{}, 0, "block")
	x.a.EnterBlock(x.h, b)
	x.blocks = append(x.blocks, b)
}

func (x *fixture) finish() {
	b := x.blocks[len(x.blocks)-1]
	x.blocks = x.blocks[:len(x.blocks)-1]
	x.a.ExitBlock(x.h, b)
	x.a.ExitFunction(x.h, x.f)
}

// access is x (property access of a variable), with smart cast wrapping as body resolution
// does.
func (x *fixture) access(s sema.CallableSymbol) ExprRef {
	e := x.expr(propertyAccess(s), returnType(s), "R|x|")
	x.a.ExitQualifiedAccessExpression(x.h, e)
	return e
}

func (x *fixture) labeledAccess(s sema.CallableSymbol, label string) ExprRef {
	e := x.access(s)
	x.h.e(e).label = label
	return e
}

// stableTypes accesses s and returns the smart cast upper types if stable.
func (x *fixture) stableTypes(s sema.CallableSymbol) []sema.TypeId {
	sc, ok := x.a.TypeUsingSmartcastInfo(x.h, x.access(s))
	if ok && sc.UpperTypesStability == hir.StableValue {
		return sc.UpperTypes
	}
	return nil
}

// smartType is the smart cast type of a stable access (upper types intersected with the
// original type), 0 without a stable smart cast.
func (x *fixture) smartType(s sema.CallableSymbol) sema.TypeId {
	types := x.stableTypes(s)
	if len(types) == 0 {
		return 0
	}
	return x.h.ctx.IntersectTypes(append(slices.Clone(types), returnType(s)))
}

// stability: false without a smart cast.
func (x *fixture) stability(s sema.CallableSymbol) (hir.SmartcastStability, bool) {
	sc, ok := x.a.TypeUsingSmartcastInfo(x.h, x.access(s))
	if !ok || len(sc.UpperTypes) == 0 {
		return 0, false
	}
	return sc.UpperTypesStability, true
}

func (x *fixture) null() ExprRef {
	e := x.expr(literal(LiteralNull), st().NullableNothing, "Null(null)")
	x.a.ExitLiteralExpression(x.h, e)
	return e
}

func (x *fixture) boolLit(v bool) ExprRef {
	c := LiteralFalse
	if v {
		c = LiteralTrue
	}
	e := x.expr(literal(c), st().Boolean, "Boolean")
	x.a.ExitLiteralExpression(x.h, e)
	return e
}

func (x *fixture) opaqueBool() ExprRef {
	e := x.expr(ExprShape{}, st().Boolean, "cond()")
	x.a.ExitQualifiedAccessExpression(x.h, e)
	return e
}

func (x *fixture) int(v int) ExprRef {
	e := x.expr(literal(LiteralOther), st().Int, fmt.Sprintf("Int(%d)", v))
	x.a.ExitLiteralExpression(x.h, e)
	return e
}

// eqNull is x != null / x == null.
func (x *fixture) eqNull(s sema.CallableSymbol, isEq bool) ExprRef {
	x.a.EnterEqualityOperatorCall()
	l := x.access(s)
	x.a.ExitEqualityOperatorLhs()
	r := x.null()
	label, op := "!=", hir.OpNotEq
	if isEq {
		label, op = "==", hir.OpEq
	}
	e := x.expr(ExprShape{}, st().Boolean, label)
	x.a.ExitEqualityOperatorCall(x.h, e, op, l, r, true)
	return e
}

// isCheck is x is T / x !is T.
func (x *fixture) isCheck(s sema.CallableSymbol, t sema.TypeId, negated bool) ExprRef {
	op := hir.OpIs
	if negated {
		op = hir.OpNotIs
	}
	return x.typeOpOn(x.access(s), t, op)
}

func (x *fixture) typeOpOn(arg ExprRef, t sema.TypeId, op hir.TypeOperator) ExprRef {
	ty := st().Boolean
	switch op {
	case hir.OpAs:
		ty = t
	case hir.OpSafeAs:
		ty = nullable(t)
	}
	e := x.expr(ExprShape{}, ty, "is")
	x.a.ExitTypeOperatorCall(x.h, e, op, arg, t)
	return e
}

// if_ is if (cond) { then } [else { otherwise }] (otherwise nil for none).
func (x *fixture) if_(cond func() ExprRef, then func(), otherwise func()) {
	w := x.expr(ExprShape{}, st().Unit, "when")
	x.a.EnterWhenExpression(x.h, w)
	b0 := BranchRef{w, 0}
	x.a.EnterWhenBranchCondition(x.h, b0, false)
	c := cond()
	x.a.ExitWhenBranchCondition(x.h, b0, c)
	x.block(then)
	x.a.ExitWhenBranchResult(x.h, b0)
	if otherwise != nil {
		b1 := BranchRef{w, 1}
		x.a.EnterWhenBranchCondition(x.h, b1, true)
		c := x.expr(ExprShape{}, st().Boolean, "else")
		x.a.ExitWhenBranchCondition(x.h, b1, c)
		x.block(otherwise)
		x.a.ExitWhenBranchResult(x.h, b1)
	}
	x.a.ExitWhenExpression(x.h, w, otherwise != nil, true)
}

func (x *fixture) block(f func()) {
	b := x.expr(ExprShape{}, 0, "block")
	x.a.EnterBlock(x.h, b)
	f()
	x.a.ExitBlock(x.h, b)
}

func (x *fixture) returnTarget() JumpTarget { return JumpTarget{Kind: JumpReturn, Function: x.f} }

func (x *fixture) jump(target JumpTarget, label string) ExprRef {
	x.a.EnterJump(target)
	e := x.expr(ExprShape{}, st().Nothing, label)
	x.a.ExitJump(x.h, e, target)
	return e
}

func (x *fixture) return_() { x.jump(x.returnTarget(), "return") }

// assign is x = value for a local or parameter.
func (x *fixture) assign(s sema.CallableSymbol, value func() ExprRef) {
	rvalue := value()
	lvalue := x.expr(propertyAccess(s), returnType(s), "x")
	e := x.expr(ExprShape{}, 0, "x = ...")
	x.a.ExitVariableAssignment(x.h, e, lvalue, rvalue, CallableSym(s), true)
}

func (x *fixture) some(t sema.TypeId) ExprRef {
	e := x.expr(ExprShape{}, t, "value()")
	x.a.ExitQualifiedAccessExpression(x.h, e)
	return e
}

// declare is val/var name = init.
func (x *fixture) declare(s sema.CallableSymbol, name string, init func() ExprRef) {
	d := x.decl(name)
	x.a.EnterLocalVariableDeclaration(x.h, d)
	i := init()
	x.a.ExitLocalVariableDeclaration(x.h, d, s, i, true, false)
}

// callWithLambda is callee(lambda) where the lambda is the n-th anonymous function with the
// invocation kind (has false: not in place).
func (x *fixture) callWithLambda(n int, kind contract.EventOccurrencesRange, has bool, body func()) {
	l := x.lambda(n)
	call := x.expr(ExprShape{}, st().Unit, "call")
	x.a.EnterCallArguments(x.h, call, true, []DeclKey{l})
	le := x.expr(ExprShape{Kind: ShapeAnonymousFunction, Function: l}, 0, "lambda")
	x.a.EnterAnonymousFunctionExpression(x.h, le, l)
	x.a.ExitCallArguments(x.h)
	x.a.EnterFunctionCall(x.h, call)
	// Lambda analysis after candidate selection; the contract sets the invocation kind.
	x.h.invocation[l] = invocation{kind, has}
	x.a.EnterFunction(x.h, l)
	x.block(body)
	x.a.ExitFunction(x.h, l)
	x.a.ExitFunctionCall(x.h, call, true, true)
}

// plainCall is callee(args) without contracts: args resolves the arguments.
func (x *fixture) plainCall(label string, t sema.TypeId, args func()) ExprRef {
	call := x.expr(ExprShape{}, t, label)
	x.a.EnterCallArguments(x.h, call, true, nil)
	args()
	x.a.ExitCallArguments(x.h)
	x.a.EnterFunctionCall(x.h, call)
	x.a.ExitFunctionCall(x.h, call, true, true)
	return call
}

// contractCall is callee(args) with a contract.
func (x *fixture) contractCall(c *contract.ResolvedContract, args ...ExprRef) ExprRef {
	call := x.expr(ExprShape{}, st().Unit, "call")
	x.a.EnterCallArguments(x.h, call, true, nil)
	x.a.ExitCallArguments(x.h)
	x.a.EnterFunctionCall(x.h, call)
	x.h.calls[call] = callInfo{c, append([]ExprRef{0}, args...)}
	x.a.ExitFunctionCall(x.h, call, true, true)
	return call
}

func (x *fixture) eqTypes(got []sema.TypeId, want ...sema.TypeId) {
	x.t.Helper()
	if !slices.Equal(got, want) {
		x.t.Fatalf("types: got %v, want %v", renderTypes(got), renderTypes(want))
	}
}

func (x *fixture) eqType(got, want sema.TypeId) {
	x.t.Helper()
	if got != want {
		x.t.Fatalf("type: got %v, want %v", renderTypes([]sema.TypeId{got}), renderTypes([]sema.TypeId{want}))
	}
}

func renderTypes(ts []sema.TypeId) string {
	s := make([]string, len(ts))
	for i, t := range ts {
		if t == 0 {
			s[i] = "<none>"
		} else {
			s[i] = sema.RenderType(t)
		}
	}
	return "[" + strings.Join(s, ", ") + "]"
}

// ------------------------------------------------------------------------------ tests

func TestIfNotNullSmartCast(t *testing.T) {
	x := newFixture(t, "fun f(x: String?) { if (x != null) x.length; x }")
	p := x.param("x", ns())
	x.start()
	x.if_(func() ExprRef { return x.eqNull(p, false) }, func() { x.eqTypes(x.stableTypes(p), st().Any) }, nil)
	x.eqTypes(x.stableTypes(p))
	x.finish()
}

func TestIfNullElseBranch(t *testing.T) {
	x := newFixture(t, "fun f(x: String?) { if (x == null) {} else { x.length } }")
	p := x.param("x", ns())
	x.start()
	x.if_(func() ExprRef { return x.eqNull(p, true) }, func() { x.eqTypes(x.stableTypes(p), st().NullableNothing) },
		func() { x.eqTypes(x.stableTypes(p), st().Any) })
	x.finish()
}

func TestElvisReturn(t *testing.T) {
	x := newFixture(t, "fun f(x: String?) { x ?: return; x.length }")
	p := x.param("x", ns())
	x.start()
	elvis := x.expr(ExprShape{}, st().String, "elvis")
	// The lhs expression is resolved after enterElvis; its identity is needed upfront only for
	// safe calls.
	lhsId := x.nextExpr()
	x.a.EnterElvis(elvis, lhsId)
	lhs := x.access(p)
	if lhs != lhsId {
		t.Fatal("lhs identity")
	}
	x.a.ExitElvisLhs(x.h, elvis, lhs)
	rhs := x.jump(x.returnTarget(), "return")
	x.a.ExitElvis(x.h, elvis, lhs, rhs, false, true)
	x.eqTypes(x.stableTypes(p), st().Any)
	x.finish()
}

func TestWhenSubjectIsCheck(t *testing.T) {
	x := newFixture(t, "fun f(x: Any) { when (val s = x) { is String -> x.length } }")
	p := x.param("x", st().Any)
	s := x.localWithInfo(x.decl("s"), "s", st().Any, PropertyInfo{IsLocal: true, IsEffectivelyLocal: true, IsFinal: true})
	x.start()
	w := x.expr(ExprShape{}, st().Unit, "when")
	x.a.EnterWhenExpression(x.h, w)
	x.declare(s, "s", func() ExprRef { return x.access(p) })
	b0 := BranchRef{w, 0}
	x.a.EnterWhenBranchCondition(x.h, b0, false)
	c := x.isCheck(s, st().String, false)
	x.a.ExitWhenBranchCondition(x.h, b0, c)
	x.block(func() {
		// s aliases the stable x: both are smart cast.
		x.eqType(x.smartType(p), st().String)
		x.eqType(x.smartType(s), st().String)
	})
	x.a.ExitWhenBranchResult(x.h, b0)
	x.a.ExitWhenExpression(x.h, w, false, true)
	x.eqTypes(x.stableTypes(p))
	x.finish()
}

func TestAndOrImplications(t *testing.T) {
	x := newFixture(t, "fun f(x: Any, y: String?) { if (x is String && y != null) {}; if (x !is String || y == null) return; }")
	p := x.param("x", st().Any)
	y := x.param("y", ns())
	x.start()
	and := func(isAnd bool, l, r func() ExprRef) ExprRef {
		e := x.expr(ExprShape{}, st().Boolean, "&&")
		x.a.EnterBooleanOperatorExpression(x.h, e, isAnd)
		le := l()
		x.a.ExitLeftBooleanOperatorExpressionArgument(x.h, e, isAnd, le, false, false)
		re := r()
		x.a.ExitBooleanOperatorExpression(x.h, e, isAnd, le, re, false, false, false, false)
		return e
	}
	x.if_(func() ExprRef {
		return and(true, func() ExprRef { return x.isCheck(p, st().String, false) }, func() ExprRef { return x.eqNull(y, false) })
	}, func() {
		x.eqType(x.smartType(p), st().String)
		x.eqTypes(x.stableTypes(y), st().Any)
	}, nil)
	x.eqTypes(x.stableTypes(p))
	x.if_(func() ExprRef {
		return and(false, func() ExprRef { return x.isCheck(p, st().String, true) }, func() ExprRef { return x.eqNull(y, true) })
	}, x.return_, nil)
	x.eqType(x.smartType(p), st().String)
	x.eqTypes(x.stableTypes(y), st().Any)
	x.finish()
}

func TestCheckNotNull(t *testing.T) {
	x := newFixture(t, "fun f(x: String?) { x!!; x.length }")
	p := x.param("x", ns())
	x.start()
	x.a.EnterCheckNotNullCall()
	arg := x.access(p)
	e := x.expr(ExprShape{Kind: ShapeCheckNotNull, Original: arg}, st().String, "x!!")
	x.a.ExitCheckNotNullCall(x.h, e, arg, true)
	x.eqTypes(x.stableTypes(p), st().Any)
	x.finish()
}

func TestAssignmentInvalidatesSmartCast(t *testing.T) {
	x := newFixture(t, "fun f() { var x: Any = 1; if (x is String) { x = 1; x } }")
	v := x.local("x", st().Any, true)
	x.start()
	x.declare(v, "x", func() ExprRef { return x.some(st().Int) })
	x.if_(func() ExprRef { return x.isCheck(v, st().String, false) }, func() {
		x.eqType(x.smartType(v), st().String)
		x.assign(v, func() ExprRef { return x.some(st().Int) })
		x.eqTypes(x.stableTypes(v), st().Int)
	}, nil)
	x.finish()
}

func (x *fixture) whileLoop(key LoopKey, cond func() ExprRef, condValue, condKnown bool, body func(LoopRef)) {
	l := x.expr(ExprShape{}, 0, "while")
	lr := LoopRef{Expr: l}
	condId := x.nextExpr()
	x.a.EnterWhileLoop(x.h, lr, key, condId)
	if c := cond(); c != condId {
		x.t.Fatal("condition identity")
	}
	x.a.ExitWhileLoopCondition(x.h, lr, condId, condValue, condKnown)
	x.block(func() { body(lr) })
	x.a.ExitWhileLoop(x.h, lr)
}

func TestLoopInvalidatesReassignedVariable(t *testing.T) {
	x := newFixture(t, "fun f() { var x: String? = \"\"; if (x != null) { while (c) { x.length; x = null } } }")
	v := x.local("x", ns(), true)
	lk := x.loopKey(0)
	x.start()
	x.declare(v, "x", func() ExprRef { return x.some(st().String) })
	x.if_(func() ExprRef { return x.eqNull(v, false) }, func() {
		x.eqTypes(x.stableTypes(v), st().Any)
		x.whileLoop(lk, x.opaqueBool, false, false, func(LoopRef) {
			// Reassigned in the loop: the smart cast from before the loop is erased.
			x.eqTypes(x.stableTypes(v))
			x.assign(v, x.null)
		})
	}, nil)
	x.finish()
}

func TestWhileTrueWithBreak(t *testing.T) {
	x := newFixture(t, "fun f(x: String?) { while (true) { if (x != null) break }; x.length }")
	p := x.param("x", ns())
	lk := x.loopKey(0)
	x.start()
	x.whileLoop(lk, func() ExprRef { return x.boolLit(true) }, true, true, func(lr LoopRef) {
		x.if_(func() ExprRef { return x.eqNull(p, false) }, func() { x.jump(JumpTarget{Kind: JumpBreak, Loop: lr}, "break") }, nil)
	})
	x.eqTypes(x.stableTypes(p), st().Any)
	x.finish()
}

func TestContinueInLoopKeepsLoopEntryFlow(t *testing.T) {
	x := newFixture(t, "fun f(x: String?) { while (c) { if (x == null) continue; x.length } }")
	p := x.param("x", ns())
	lk := x.loopKey(0)
	x.start()
	x.whileLoop(lk, x.opaqueBool, false, false, func(lr LoopRef) {
		x.if_(func() ExprRef { return x.eqNull(p, true) }, func() { x.jump(JumpTarget{Kind: JumpContinue, Loop: lr}, "continue") }, nil)
		x.eqTypes(x.stableTypes(p), st().Any)
	})
	x.eqTypes(x.stableTypes(p))
	x.finish()
}

func (x *fixture) eqStability(s sema.CallableSymbol, want hir.SmartcastStability) {
	x.t.Helper()
	if got, ok := x.stability(s); !ok || got != want {
		x.t.Fatalf("stability: got %v (%v), want %v", got, ok, want)
	}
}

func TestCapturedVariableInConcurrentLambdaIsUnstable(t *testing.T) {
	// A lambda not called in place that reassigns x makes it unstable after its creation.
	x := newFixture(t, "fun f() { var x: String? = \"\"; if (x != null) { foo { x = null }; x.length } }")
	v := x.local("x", ns(), true)
	x.start()
	x.declare(v, "x", func() ExprRef { return x.some(st().String) })
	x.if_(func() ExprRef { return x.eqNull(v, false) }, func() {
		x.eqStability(v, hir.StableValue)
		x.callWithLambda(0, 0, false, func() { x.assign(v, x.null) })
		x.eqStability(v, hir.CapturedVariable)
	}, nil)
	x.finish()
}

func TestRunExactlyOnceLambdaKeepsStability(t *testing.T) {
	// run { x.length } with EXACTLY_ONCE: no capture instability, smart cast flows into the
	// lambda.
	x := newFixture(t, "fun f() { var x: String? = \"\"; if (x != null) { run { x.length }; x.length } }")
	v := x.local("x", ns(), true)
	x.start()
	x.declare(v, "x", func() ExprRef { return x.some(st().String) })
	x.if_(func() ExprRef { return x.eqNull(v, false) }, func() {
		x.callWithLambda(0, contract.ExactlyOnce, true, func() {
			x.eqStability(v, hir.StableValue)
			x.eqTypes(x.stableTypes(v), st().Any)
		})
		x.eqTypes(x.stableTypes(v), st().Any)
	}, nil)
	x.finish()
}

func TestExactlyOnceLambdaAssignmentFlowsOut(t *testing.T) {
	// run { x = null }: after the call, the assignment is known (x: Nothing?), no stale smart
	// cast.
	x := newFixture(t, "fun f() { var x: String? = \"\"; if (x != null) { run { x = null }; x } }")
	v := x.local("x", ns(), true)
	x.start()
	x.declare(v, "x", func() ExprRef { return x.some(st().String) })
	x.if_(func() ExprRef { return x.eqNull(v, false) }, func() {
		x.callWithLambda(0, contract.ExactlyOnce, true, func() { x.assign(v, x.null) })
		// The reassignment in the lambda erases x != null; statements made in a postponed
		// lambda do not flow into the call (PostponedPath edges only carry assignments).
		x.eqTypes(x.stableTypes(v))
	}, nil)
	x.finish()
}

func returnsImplies(condition *contract.BooleanExpression) *contract.ResolvedContract {
	return &contract.ResolvedContract{Effects: []contract.EffectDeclaration{{
		Kind: contract.EffectConditional, Effect: &contract.EffectDeclaration{Kind: contract.EffectReturns, Value: contract.Wildcard}, Condition: condition}}}
}

func TestRequireNotNullAndCheckContracts(t *testing.T) {
	x := newFixture(t, "fun f(x: String?, y: Any) { requireNotNull(x); check(y is String); x.length; y.length }")
	p := x.param("x", ns())
	y := x.param("y", st().Any)
	x.start()
	// requireNotNull: returns() implies (value != null)
	x.contractCall(returnsImplies(&contract.BooleanExpression{Kind: contract.BoolIsNull, Parameter: 0, Negated: true}), x.access(p))
	x.eqTypes(x.stableTypes(p), st().Any)
	// check: returns() implies value
	c := x.isCheck(y, st().String, false)
	x.contractCall(returnsImplies(&contract.BooleanExpression{Kind: contract.BoolParameter, Parameter: 0}), c)
	x.eqType(x.smartType(y), st().String)
	x.finish()
}

func TestTryFinallyAssignment(t *testing.T) {
	x := newFixture(t, "fun f() { var x: Any = \"\"; try { x = 1 } finally { x } }")
	v := x.local("x", st().Any, true)
	x.start()
	x.declare(v, "x", func() ExprRef { return x.some(st().String) })
	// An explicitly typed var is not smart cast by its initializer.
	x.eqTypes(x.stableTypes(v))
	tr := x.expr(ExprShape{}, st().Unit, "try")
	x.a.EnterTryExpression(x.h, tr, 0, true)
	x.block(func() { x.assign(v, func() ExprRef { return x.some(st().Int) }) })
	x.a.ExitTryMainBlock(x.h)
	x.a.EnterFinallyBlock(x.h)
	x.block(func() {
		// Either the assignment happened or not: String | Int = Any (no useful smart cast).
		if got := x.stableTypes(v); len(got) != 0 && !slices.Equal(got, []sema.TypeId{st().Any}) {
			t.Fatalf("finally: %v", renderTypes(got))
		}
	})
	x.a.ExitFinallyBlock(x.h)
	x.a.ExitTryExpression(x.h, true)
	// Normal completion: the try block completed, so x: Int.
	x.eqTypes(x.stableTypes(v), st().Int)
	x.finish()
}

func TestSafeCallChain(t *testing.T) {
	x := newFixture(t, "fun f(a: String?) { if (a?.length != null) a.length }")
	a := x.param("a", ns())
	length := finalProperty(x, "length", st().Int)
	x.start()
	x.if_(func() ExprRef {
		x.a.EnterEqualityOperatorCall()
		recv := x.access(a)
		sc := x.expr(ExprShape{}, nullable(st().Int), "a?.length")
		subj := x.expr(ExprShape{Kind: ShapeCheckedSafeCallSubject, Original: recv}, st().String, "subj")
		sel := x.expr(memberAccess(length, subj), st().Int, "length")
		x.h.e(sc).shape = ExprShape{Kind: ShapeSafeCall, Receiver: recv, Selector: sel, HasSelector: true, SafeCallKind: hir.NullSafe}
		x.a.EnterSafeCallAfterNullCheck(x.h, sc, recv, hir.NullSafe)
		x.a.ExitQualifiedAccessExpression(x.h, sel)
		x.a.ExitSafeCall(x.h, sc, hir.NullSafe)
		x.a.ExitEqualityOperatorLhs()
		n := x.null()
		e := x.expr(ExprShape{}, st().Boolean, "!=")
		x.a.ExitEqualityOperatorCall(x.h, e, hir.OpNotEq, sc, n, true)
		return e
	}, func() { x.eqTypes(x.stableTypes(a), st().Any) }, nil)
	x.finish()
}

func TestAsAndSafeAs(t *testing.T) {
	x := newFixture(t, "fun f(x: Any, y: Any) { x as String; x.length; if ((y as? String) != null) y.length }")
	p := x.param("x", st().Any)
	y := x.param("y", st().Any)
	x.start()
	x.typeOpOn(x.access(p), st().String, hir.OpAs)
	x.eqType(x.smartType(p), st().String)
	x.if_(func() ExprRef {
		x.a.EnterEqualityOperatorCall()
		sa := x.typeOpOn(x.access(y), st().String, hir.OpSafeAs)
		x.a.ExitEqualityOperatorLhs()
		n := x.null()
		e := x.expr(ExprShape{}, st().Boolean, "!=")
		x.a.ExitEqualityOperatorCall(x.h, e, hir.OpNotEq, sa, n, true)
		return e
	}, func() { x.eqType(x.smartType(y), st().String) }, nil)
	x.finish()
}

func TestValAliasSharesSmartCasts(t *testing.T) {
	x := newFixture(t, "fun f(x: String?) { val y = x; if (y != null) x.length }")
	p := x.param("x", ns())
	y := x.local("y", ns(), false)
	x.start()
	x.declare(y, "y", func() ExprRef { return x.access(p) })
	x.if_(func() ExprRef { return x.eqNull(y, false) }, func() { x.eqTypes(x.stableTypes(p), st().Any) }, nil)
	x.finish()
}

func TestBooleanVariableImplications(t *testing.T) {
	x := newFixture(t, "fun f(x: Any) { val b = x is String; if (b) x.length }")
	p := x.param("x", st().Any)
	b := x.local("b", st().Boolean, false)
	x.start()
	x.declare(b, "b", func() ExprRef { return x.isCheck(p, st().String, false) })
	x.if_(func() ExprRef { return x.access(b) }, func() { x.eqType(x.smartType(p), st().String) }, nil)
	x.finish()
}

// ------------------------------------------------------------------------------ CFG dump

func kotlinRepo() string {
	if r := os.Getenv("KOTLIN_REPO"); r != "" {
		return r
	}
	return "../../../third_party/kotlin"
}

func readKotlin(t testing.TB, rel string) string {
	t.Helper()
	b, err := os.ReadFile(filepath.Join(kotlinRepo(), rel))
	if err != nil {
		t.Fatalf("Kotlin checkout with test data: %v", err)
	}
	return string(b)
}

func (x *fixture) checkDump(name, expectedPath string) {
	x.t.Helper()
	out := RenderGraphs(x.a.Cfg(), x.h, name, RootGraphs(x.a.Cfg()), RenderOptions{})
	out = strings.ReplaceAll(out, "test.kt", name)
	expected := readKotlin(x.t, expectedPath)
	if strings.TrimRight(out, "\n ") != strings.TrimRight(expected, "\n ") {
		x.t.Fatalf("dump of %s differs:\n%s", name, out)
	}
}

// TestDumpElvisReturnSimple: compiler/testData/diagnostics/tests/elvisReturnSimple.kt,
// emulating the transformer calls.
func TestDumpElvisReturnSimple(t *testing.T) {
	src := "fun stringReturnInLeftLen(s : String?) : Int {\n    val s1 = (if (s != null) { return s.length } else { null }) ?: return 0\n}\n"
	x := newFixture(t, src)
	s := x.param("s", ns())
	s1 := x.local("s1", st().Nothing, false)
	length := finalProperty(x, "length", st().Int)
	x.a.EnterFile(x.h, true)
	x.start()
	s1Decl := x.decl("s1")
	x.a.EnterLocalVariableDeclaration(x.h, s1Decl)
	elvis := x.expr(ExprShape{}, st().Nothing, "elvis")
	whenId := x.nextExpr()
	x.a.EnterElvis(elvis, whenId)
	w := x.expr(ExprShape{}, st().NullableNothing, "when")
	x.a.EnterWhenExpression(x.h, w)
	b0 := BranchRef{w, 0}
	x.a.EnterWhenBranchCondition(x.h, b0, false)
	x.a.EnterEqualityOperatorCall()
	l := x.labeledAccess(s, "R|<local>/s|")
	x.a.ExitEqualityOperatorLhs()
	r := x.null()
	eq := x.expr(ExprShape{}, st().Boolean, "!=")
	x.a.ExitEqualityOperatorCall(x.h, eq, hir.OpNotEq, l, r, true)
	x.a.ExitWhenBranchCondition(x.h, b0, eq)
	x.block(func() {
		target := x.returnTarget()
		x.a.EnterJump(target)
		recv := x.labeledAccess(s, "R|<local>/s|")
		sc := x.expr(ExprShape{Kind: ShapeSmartCast, Original: recv}, st().String, "R|<local>/s|")
		x.a.ExitSmartCastExpression(x.h, sc)
		ln := x.expr(memberAccess(length, sc), st().Int, "R|kotlin/String.length|")
		x.a.ExitQualifiedAccessExpression(x.h, ln)
		ret := x.expr(ExprShape{}, st().Nothing, "^stringReturnInLeftLen R|<local>/s|.R|kotlin/String.length|")
		x.a.ExitJump(x.h, ret, target)
	})
	x.a.ExitWhenBranchResult(x.h, b0)
	b1 := BranchRef{w, 1}
	x.a.EnterWhenBranchCondition(x.h, b1, true)
	c := x.expr(ExprShape{}, st().Boolean, "else")
	x.a.ExitWhenBranchCondition(x.h, b1, c)
	x.block(func() { x.null() })
	x.a.ExitWhenBranchResult(x.h, b1)
	x.a.ExitWhenExpression(x.h, w, true, true)
	x.a.ExitElvisLhs(x.h, elvis, w)
	target := x.returnTarget()
	x.a.EnterJump(target)
	zero := x.expr(literal(LiteralOther), st().Int, "Int(0)")
	x.a.ExitLiteralExpression(x.h, zero)
	ret := x.expr(ExprShape{}, st().Nothing, "^stringReturnInLeftLen Int(0)")
	x.a.ExitJump(x.h, ret, target)
	x.a.ExitElvis(x.h, elvis, w, ret, false, true)
	x.a.ExitLocalVariableDeclaration(x.h, s1Decl, s1, elvis, true, false)
	x.finish()
	x.a.ExitFile(x.h)
	x.checkDump("elvisReturnSimple.kt", "compiler/testData/diagnostics/tests/elvisReturnSimple.dot")
}

// TestDumpPostponedLambdas: compiler/testData/diagnostics/tests/cfg/postponedLambdas.kt, a
// lambda argument that is not called in place.
func TestDumpPostponedLambdas(t *testing.T) {
	src := "inline fun foo(vararg x: Any) {}\n\nfun test(a: Any, b: Any, c: Any) {\n    foo(a, { \"\" }, b)\n}\n"
	x := fixtureWithFunction(t, src, 1)
	a := x.param("a", st().Any)
	b := x.param("b", st().Any)
	foo := DeclKey{Decl: x.h.file.Declarations[0]}
	x.a.EnterFile(x.h, true)
	// fun foo(vararg x: Any) {}
	x.a.EnterFunction(x.h, foo)
	x.block(func() {})
	x.a.ExitFunction(x.h, foo)
	// fun test(...) { foo(a, { "" }, b) }
	x.start()
	l := x.lambda(0)
	call := x.expr(ExprShape{}, st().Unit, "R|/foo|(...)")
	x.a.EnterCallArguments(x.h, call, true, []DeclKey{l})
	x.labeledAccess(a, "R|<local>/a|")
	le := x.expr(ExprShape{Kind: ShapeAnonymousFunction, Function: l}, 0, "lambda")
	x.a.EnterAnonymousFunctionExpression(x.h, le, l)
	x.labeledAccess(b, "R|<local>/b|")
	x.a.ExitCallArguments(x.h)
	x.a.EnterFunctionCall(x.h, call)
	x.h.invocation[l] = invocation{}
	x.a.EnterFunction(x.h, l)
	x.block(func() {
		s := x.expr(literal(LiteralOther), st().String, "String()")
		x.a.ExitLiteralExpression(x.h, s)
	})
	x.a.ExitFunction(x.h, l)
	x.a.ExitFunctionCall(x.h, call, true, true)
	x.finish()
	x.a.ExitFile(x.h)
	x.checkDump("postponedLambdas.kt", "compiler/testData/diagnostics/tests/cfg/postponedLambdas.dot")
}

// valInt is val name = <init> (the n-th declaration with that name) rendered as
// lval name: R|kotlin/Int|.
func (x *fixture) valInt(name string, n, v int) {
	d := x.nthDecl(name, n)
	x.h.declLabels[d] = "lval " + name + ": R|kotlin/Int|"
	s := x.localWithInfo(d, name, st().Int, PropertyInfo{IsLocal: true, IsEffectivelyLocal: true, IsFinal: true})
	x.a.EnterLocalVariableDeclaration(x.h, d)
	i := x.int(v)
	x.a.ExitLocalVariableDeclaration(x.h, d, s, i, true, false)
}

// catchClause is catch (e: T) { body } of the index-th catch (catch parameters are the n-th
// e).
func (x *fixture) catchClause(try ExprRef, index uint32, n int, ty string, body func()) {
	c := CatchRef{try, index}
	x.a.EnterCatchClause(x.h, c)
	d := x.nthDecl("e", n)
	x.h.declLabels[d] = fmt.Sprintf("e: R|{kotlin/%[1]s=} java/lang/%[1]s|", ty)
	s := x.localWithInfo(d, "e", st().Any, PropertyInfo{IsLocal: true, IsEffectivelyLocal: true, IsFinal: true})
	x.a.EnterLocalVariableDeclaration(x.h, d)
	x.a.ExitLocalVariableDeclaration(x.h, d, s, 0, false, true)
	x.block(body)
	x.a.ExitCatchClause(x.h, c)
}

// TestDumpTryCatch: compiler/testData/diagnostics/tests/cfg/tryCatch.kt: try/catch, loops,
// break/continue/return.
func TestDumpTryCatch(t *testing.T) {
	x := newFixture(t, readKotlin(t, "compiler/testData/diagnostics/tests/cfg/tryCatch.kt"))
	x.a.EnterFile(x.h, true)

	// test_1
	x.start()
	tr := x.expr(ExprShape{}, st().Unit, "try")
	x.a.EnterTryExpression(x.h, tr, 2, false)
	x.block(func() { x.valInt("x", 0, 1) })
	x.a.ExitTryMainBlock(x.h)
	x.catchClause(tr, 0, 0, "RuntimeException", func() { x.valInt("y", 0, 2) })
	x.catchClause(tr, 1, 1, "Exception", func() { x.valInt("z", 0, 3) })
	x.a.ExitTryExpression(x.h, true)
	x.finish()

	// test_2
	x.switchTo(1)
	x.start()
	xd := x.nthDecl("x", 0)
	x.h.declLabels[xd] = "lval x: R|kotlin/Int|"
	xs := x.localWithInfo(xd, "x", st().Int, PropertyInfo{IsLocal: true, IsEffectivelyLocal: true, IsFinal: true})
	x.a.EnterLocalVariableDeclaration(x.h, xd)
	tr = x.expr(ExprShape{}, st().Int, "try")
	x.a.EnterTryExpression(x.h, tr, 1, false)
	x.block(func() { x.int(1) })
	x.a.ExitTryMainBlock(x.h)
	x.catchClause(tr, 0, 0, "Exception", func() { x.int(2) })
	x.a.ExitTryExpression(x.h, true)
	x.a.ExitLocalVariableDeclaration(x.h, xd, xs, tr, true, false)
	x.finish()

	// test_3
	x.switchTo(2)
	b := x.param("b", st().Boolean)
	lk := x.loopKey(0)
	x.start()
	cond := func() ExprRef {
		c := x.expr(literal(LiteralTrue), st().Boolean, "Boolean(true)")
		x.a.ExitLiteralExpression(x.h, c)
		return c
	}
	x.whileLoop(lk, cond, true, true, func(lr LoopRef) {
		tr := x.expr(ExprShape{}, st().Unit, "try")
		x.a.EnterTryExpression(x.h, tr, 2, false)
		x.block(func() {
			x.if_(func() ExprRef { return x.labeledAccess(b, "R|<local>/b|") }, func() { x.jump(x.returnTarget(), "^test_3 Unit") }, nil)
			x.valInt("x", 0, 1)
			x.if_(func() ExprRef {
				call := x.expr(ExprShape{}, st().Boolean, "R|<local>/b|.R|kotlin/Boolean.not|()")
				x.a.EnterCallArguments(x.h, call, true, nil)
				x.labeledAccess(b, "R|<local>/b|")
				x.a.ExitCallExplicitReceiver()
				x.a.ExitCallArguments(x.h)
				x.a.EnterFunctionCall(x.h, call)
				x.a.ExitFunctionCall(x.h, call, true, true)
				return call
			}, func() { x.jump(JumpTarget{Kind: JumpBreak, Loop: lr}, "break@@@[Boolean(true)] ") }, nil)
		})
		x.a.ExitTryMainBlock(x.h)
		x.catchClause(tr, 0, 0, "Exception", func() { x.jump(JumpTarget{Kind: JumpContinue, Loop: lr}, "continue@@@[Boolean(true)] ") })
		x.catchClause(tr, 1, 1, "RuntimeException", func() { x.jump(JumpTarget{Kind: JumpBreak, Loop: lr}, "break@@@[Boolean(true)] ") })
		x.a.ExitTryExpression(x.h, true)
		x.valInt("y", 0, 2)
	})
	x.valInt("z", 0, 3)
	x.finish()
	x.a.ExitFile(x.h)
	x.checkDump("tryCatch.kt", "compiler/testData/diagnostics/tests/cfg/tryCatch.dot")
}

func (x *fixture) labelDecl(name, label string, t sema.TypeId) (DeclKey, sema.CallableSymbol) {
	d := x.nthDecl(name, 0)
	x.h.declLabels[d] = label
	return d, x.localWithInfo(d, name, t, PropertyInfo{IsLocal: true, IsEffectivelyLocal: true, IsFinal: true})
}

// TestDumpVariableInitializedInTryBlock:
// compiler/testData/diagnostics/tests/cfg/variableInitializedInTryBlock.kt: return through
// finally.
func TestDumpVariableInitializedInTryBlock(t *testing.T) {
	x := newFixture(t, readKotlin(t, "compiler/testData/diagnostics/tests/cfg/variableInitializedInTryBlock.kt"))
	length := finalProperty(x, "length", st().Int)
	x.a.EnterFile(x.h, true)

	// fun test()
	x.start()
	bd, bs := x.labelDecl("b", "lval b: R|kotlin/Boolean|", st().Boolean)
	x.a.EnterLocalVariableDeclaration(x.h, bd)
	x.a.ExitLocalVariableDeclaration(x.h, bd, bs, 0, false, true)
	tr := x.expr(ExprShape{}, st().Unit, "try")
	x.a.EnterTryExpression(x.h, tr, 0, true)
	x.block(func() {
		sd, ss := x.labelDecl("s", "lval s: R|kotlin/String|", st().String)
		x.a.EnterLocalVariableDeclaration(x.h, sd)
		elvis := x.expr(ExprShape{}, st().String, "elvis")
		lhsId := x.nextExpr()
		x.a.EnterElvis(elvis, lhsId)
		lhs := x.plainCall("R|/getStringOrNull|()", ns(), func() {})
		if lhs != lhsId {
			t.Fatal("lhs identity")
		}
		x.a.ExitElvisLhs(x.h, elvis, lhs)
		rhs := x.jump(x.returnTarget(), "^test Unit")
		x.a.ExitElvis(x.h, elvis, lhs, rhs, false, true)
		x.a.ExitLocalVariableDeclaration(x.h, sd, ss, elvis, true, false)
		// b = s.length != 0
		x.a.EnterEqualityOperatorCall()
		recv := x.labeledAccess(ss, "R|<local>/s|")
		ln := x.expr(memberAccess(length, recv), st().Int, "R|kotlin/String.length|")
		x.a.ExitQualifiedAccessExpression(x.h, ln)
		x.a.ExitEqualityOperatorLhs()
		zero := x.int(0)
		ne := x.expr(ExprShape{}, st().Boolean, "!=")
		x.a.ExitEqualityOperatorCall(x.h, ne, hir.OpNotEq, ln, zero, true)
		lvalue := x.expr(propertyAccess(bs), st().Boolean, "b")
		assign := x.expr(ExprShape{}, 0, "R|<local>/b|")
		x.a.ExitVariableAssignment(x.h, assign, lvalue, ne, CallableSym(bs), true)
	})
	x.a.ExitTryMainBlock(x.h)
	x.a.EnterFinallyBlock(x.h)
	x.block(func() { x.plainCall("R|/test|()", st().Unit, func() {}) })
	x.a.ExitFinallyBlock(x.h)
	x.a.ExitTryExpression(x.h, true)
	x.plainCall("R|/takeBoolean|(...)", st().Unit, func() { x.labeledAccess(bs, "R|<local>/b|") })
	x.finish()

	// fun takeBoolean(b: Boolean) {}
	x.switchTo(1)
	x.start()
	x.finish()

	// fun getStringOrNull(): String? { return "hello" }
	x.switchTo(2)
	x.start()
	target := x.returnTarget()
	x.a.EnterJump(target)
	hello := x.expr(literal(LiteralOther), st().String, "String(hello)")
	x.a.ExitLiteralExpression(x.h, hello)
	ret := x.expr(ExprShape{}, st().Nothing, "^getStringOrNull String(hello)")
	x.a.ExitJump(x.h, ret, target)
	x.finish()
	x.a.ExitFile(x.h)
	x.checkDump("variableInitializedInTryBlock.kt", "compiler/testData/diagnostics/tests/cfg/variableInitializedInTryBlock.dot")
}

// TestLongFunctionScales: joins cost O(changes): a long function with many smart-cast
// variables and branches.
func TestLongFunctionScales(t *testing.T) {
	x := newFixture(t, "fun f() {}")
	const n = 2000
	vars := make([]sema.CallableSymbol, n)
	for i := range vars {
		vars[i] = x.param(fmt.Sprintf("p%d", i), ns())
	}
	x.start()
	start := time.Now()
	for _, v := range vars {
		// if (v != null) { v } else { v = ... }-like branching: two-way joins over a growing
		// flow.
		x.if_(func() ExprRef { return x.eqNull(v, false) }, func() { x.eqTypes(x.stableTypes(v), st().Any) }, func() {})
		x.if_(func() ExprRef { return x.eqNull(v, true) }, x.return_, nil)
	}
	x.eqTypes(x.stableTypes(vars[0]), st().Any)
	x.eqTypes(x.stableTypes(vars[n-1]), st().Any)
	elapsed := time.Since(start)
	// The function exit joins all return flows (quadratic upstream too); only the body is
	// timed.
	x.finish()
	if elapsed > 10*time.Second {
		t.Fatalf("took %v", elapsed)
	}
}

// longFunctionWorkload is the workload of TestLongFunctionScales, the whole function (with its
// exit join) included.
func longFunctionWorkload(t testing.TB, n int) {
	x := newFixture(t, "fun f() {}")
	vars := make([]sema.CallableSymbol, n)
	for i := range vars {
		vars[i] = x.param(fmt.Sprintf("p%d", i), ns())
	}
	x.start()
	for _, v := range vars {
		x.if_(func() ExprRef { return x.eqNull(v, false) }, func() { x.eqTypes(x.stableTypes(v), st().Any) }, func() {})
		x.if_(func() ExprRef { return x.eqNull(v, true) }, x.return_, nil)
	}
	x.eqTypes(x.stableTypes(vars[n-1]), st().Any)
	x.finish()
}

// BenchmarkLongFunction is compared with the Rust port's bench_long_function (dfa/tests.rs).
func BenchmarkLongFunction(b *testing.B) {
	for b.Loop() {
		longFunctionWorkload(b, 2000)
	}
}
