package harness

// Call resolution scripts: the Go side of `kestrel-oracle calls <script> <classpath>...`
// (crates/kestrel_resolve/src/calls/script.rs): Kotlin declarations and expressions in a tiny
// s-expression syntax resolved by a body resolution stand-in, one output line per resolved node.
// Outputs must match.

import (
	"fmt"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type exprTag uint8

const (
	eInt exprTag = iota
	eLong
	eStr
	eNull
	eName
	eProp
	eCall
	eLambda
	eKPropertyStub
	eRef
)

// sexpr is a test expression (E of the Rust driver).
type sexpr struct {
	tag            exprTag
	value          int64
	name           string
	recv           *sexpr
	args           []sexpr
	typeArgs       []string
	trailingLambda bool
	params         []string
}

type callNode struct {
	kind   calls.ExprKind
	ty     sema.TypeId
	callee *calls.CandidateSymbol
	// lambda is the unresolved lambda (params, body).
	lambda *sexpr
}

type callEnv struct {
	resolver   *resolver.Resolver
	session    *calls.Session
	file       sema.FileId
	fileScopes []*resolver.Scope
}

func buildCallEnv(source string, version ts.LanguageVersion, classpath []string) (*callEnv, error) {
	language := resolver.DefaultLanguageVersionSettings()
	language.LanguageVersion = version
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{{Name: "main", Files: []resolver.MemoryFile{{Name: "test.kt", Text: source}}, Language: language}}, classpath, resolver.HarnessOptions{})
	if err != nil {
		return nil, err
	}
	if d := p.RunHeaderPhases(); len(d) != 0 {
		return nil, fmt.Errorf("header diagnostics: %+v", d)
	}
	r := p.Resolver
	resolver.RunStatusPhase(r)
	scopes := resolver.FileScopesOf(r, 0, 0).Scopes
	fs := make([]*resolver.Scope, len(scopes))
	for i := range scopes {
		fs[i] = &scopes[i]
	}
	return &callEnv{resolver: r, session: calls.NewSession(r, r.ScopeSession(0)), file: sema.FileIdOf(0), fileScopes: fs}, nil
}

// callHost is the test driver (body resolution stand-in).
type callHost struct {
	arena    calls.Arena
	env      *callEnv
	nodes    []callNode
	tower    towerdata.Context
	errors   []string
	pcla     []*calls.PclaSession
	delegate *calls.DelegateSession
}

func newCallHost(env *callEnv) *callHost {
	var tower towerdata.Context
	elements := make([]towerdata.Element, len(env.fileScopes))
	for i := range env.fileScopes {
		elements[i] = towerdata.OfScope(towerdata.Scope{Kind: towerdata.ClassifierScope, Classifier: env.fileScopes[len(env.fileScopes)-1-i]}, false)
	}
	tower = tower.AddNonLocalTowerDataElements(elements)
	tower = tower.AddLocalScope(towerdata.NewLocalScope())
	return &callHost{env: env, tower: tower}
}

func (h *callHost) alloc(kind calls.ExprKind, ty sema.TypeId) calls.ExprRef {
	h.nodes = append(h.nodes, callNode{kind: kind, ty: ty})
	return calls.ExprRef(len(h.nodes) - 1)
}

func (h *callHost) local(name string, ty sema.TypeId) sema.CallableSymbol {
	n := sema.Identifier(name)
	s := sema.AllocCallable(sema.CallableLocalVariable, sema.CallableId{Package: sema.FqRoot, Name: n}, sema.Origin{Kind: sema.OriginLocal, Session: 0, File: h.env.file},
		func(d *sema.CallableData) { d.DispatchClass = 0; d.ReturnType.Set(ty) })
	h.tower = h.tower.AddLocalVariable(n, s)
	return s
}

func (h *callHost) typeOf(e calls.ExprRef) sema.TypeId {
	t := h.nodes[e].ty
	if t == 0 {
		panic("unresolved expression")
	}
	return t
}

func symbolPtr(s calls.CandidateSymbol) *calls.CandidateSymbol { return &s }

func (h *callHost) apply(writes []calls.CompletionWrite) {
	for _, w := range writes {
		switch w.Kind {
		case calls.WriteCall:
			n := &h.nodes[w.Call.Expr]
			n.ty = w.Call.ResultType
			n.callee = symbolPtr(w.Call.Candidate.Symbol())
			if n.kind.Tag == calls.ExprOther {
				n.kind.Candidate = nil
			}
		case calls.WriteLambda:
			h.nodes[w.Lambda.Expr].ty = w.Lambda.FunctionType
		case calls.WriteCallableReference:
			n := &h.nodes[w.CallableReference.Expr]
			n.ty = w.CallableReference.ResolvedType
			n.callee = nil
			if c := w.CallableReference.Call; c != nil {
				n.callee = symbolPtr(c.Candidate.Symbol())
			}
		case calls.WriteExpressionType:
			h.nodes[w.Expr].ty = w.Type
		case calls.WriteSubstituteAfterPCLA:
			x := h.env.session.Ctx
			for i := range h.nodes {
				if t := h.nodes[i].ty; t != 0 {
					h.nodes[i].ty = ts.SubstituteOrSelf(w.Substitutor, x, t)
				}
			}
		}
	}
}

// complete completes a call with a candidate and stores the result.
func (h *callHost) complete(e calls.ExprRef, c *calls.Candidate, mode calls.Mode) {
	result := calls.CompleteCall(h, e, c, &mode)
	h.nodes[e].ty = result.ResultType
	h.nodes[e].callee = symbolPtr(c.Symbol())
	if len(result.Writes) == 0 {
		h.nodes[e].kind = calls.ExprKind{Tag: calls.ExprOther, Candidate: c}
	} else {
		h.apply(result.Writes)
	}
}

func (h *callHost) resolve(e *sexpr, mode calls.Mode) calls.ExprRef {
	ss := h.env.session
	ids := sema.StandardClassIDs()
	switch e.tag {
	case eInt:
		t := ts.CreateIntegerLiteralConstant(e.value, false, func(sema.TypeId) bool { return true })
		switch {
		case mode.Kind == calls.ModeReceiverResolution && !mode.ForCallableReference:
			t = ts.CreateIntegerLiteralOperator(false, false)
		case mode.ForceFullCompletion():
			t = ts.ApproximateIntegerLiteralType(t, mode.ExpectedType())
		}
		return h.alloc(calls.ExprKind{Tag: calls.ExprLiteral, RenderedValue: strconv.FormatInt(e.value, 10)}, t)
	case eLong:
		return h.alloc(calls.ExprKind{Tag: calls.ExprLiteral, RenderedValue: "1L"}, ss.Ctx.ClassType(ids.Long, false))
	case eStr:
		return h.alloc(calls.ExprKind{Tag: calls.ExprLiteral, RenderedValue: "s"}, ss.Ctx.ClassType(ids.String, false))
	case eNull:
		return h.alloc(calls.ExprKind{Tag: calls.ExprLiteral, RenderedValue: "null", IsNull: true}, ss.Ctx.NullableNothingType())
	case eName:
		return h.resolveAccess(0, false, e.name, mode)
	case eKPropertyStub:
		t := sema.ClassType(sema.ParseClassId("kotlin/reflect/KProperty"), []sema.Projection{{Kind: sema.ProjStar}}, false)
		return h.alloc(calls.ExprKind{Tag: calls.ExprOther}, t)
	case eProp:
		recv := h.resolve(e.recv, calls.ReceiverResolution)
		return h.resolveAccess(recv, true, e.name, mode)
	case eLambda:
		f := &calls.AnonymousFunction{Expr: calls.ExprRef(len(h.nodes)), Source: sema.SourceNone, IsLambda: true, HasExplicitParameterList: len(e.params) != 0,
			ValueParameterTypes: make([]sema.TypeId, len(e.params)), ValueParameterNames: make([]sema.Name, len(e.params))}
		for i, p := range e.params {
			f.ValueParameterNames[i] = sema.Identifier(p)
		}
		r := h.alloc(calls.ExprKind{Tag: calls.ExprAnonymousFunction, AnonymousFunction: f}, 0)
		h.nodes[r].lambda = e
		return r
	case eRef:
		var recv calls.ExprRef
		hasRecv := e.recv != nil
		if hasRecv {
			recv = h.resolve(e.recv, calls.Mode{Kind: calls.ModeReceiverResolution, ForCallableReference: true})
		}
		info := &calls.CallableReference{Expr: calls.ExprRef(len(h.nodes)), Name: sema.Identifier(e.name), CalleeSource: sema.SourceNone, ExplicitReceiver: recv, HasExplicitReceiver: hasRecv}
		return h.alloc(calls.ExprKind{Tag: calls.ExprCallableReference, CallableReference: info}, 0)
	}
	// eCall
	var recv calls.ExprRef
	hasRecv := e.recv != nil
	if hasRecv {
		recv = h.resolve(e.recv, calls.ReceiverResolution)
	}
	arguments := make([]calls.CallArgument, 0, len(e.args))
	for i := range e.args {
		ae := h.resolve(&e.args[i], calls.ContextDependent)
		trailing := e.trailingLambda && i == len(e.args)-1
		kind := hir.ArgPositional
		if trailing {
			if k := &h.nodes[ae].kind; k.Tag == calls.ExprAnonymousFunction {
				nf := *k.AnonymousFunction
				nf.IsTrailingLambda = true
				k.AnonymousFunction = &nf
			}
			kind = hir.ArgTrailingLambda
		}
		arguments = append(arguments, calls.CallArgument{Expr: ae, Kind: kind, Source: sema.SourceNone})
	}
	c := h.alloc(calls.ExprKind{Tag: calls.ExprOther}, 0)
	var typeArguments []calls.TypeArgument
	for _, t := range e.typeArgs {
		typeArguments = append(typeArguments, calls.TypeArgument{Kind: calls.TypeArgType, Type: h.parseType(t), Variance: sema.Invariant, Source: sema.SourceNone})
	}
	origin := hir.OriginRegular
	switch e.name {
	case "getValue", "setValue", "provideDelegate":
		origin = hir.OriginOperator
	}
	init := calls.CallInfoInit{CallSite: calls.CallSite{Kind: calls.SiteFunctionCall, Expr: c, Origin: origin, IsCallWithExplicitReceiver: hasRecv},
		CallKind: calls.KindFunction, Name: sema.Identifier(e.name), Arguments: arguments, TypeArguments: typeArguments, ResolutionMode: mode, Origin: origin}
	if hasRecv {
		init.ExplicitReceiver = &calls.ExplicitReceiver{Expr: recv}
	}
	result := calls.ResolveCallAndSelectCandidate(h, init, sema.SourceNone)
	switch r := result.Reference; r.Kind {
	case calls.RefWithCandidate, calls.RefResolved:
		h.complete(c, r.Candidate, mode)
	default:
		h.nodes[c].ty = ss.Ctx.CreateErrorType("call error", 0)
		h.nodes[c].callee = symbolPtr(r.Candidate.Symbol())
		h.errors = append(h.errors, diagName(r.Diagnostic))
	}
	return c
}

func (h *callHost) parseType(t string) sema.TypeId {
	ids := sema.StandardClassIDs()
	var id sema.ClassId
	switch t {
	case "Int":
		id = ids.Int
	case "String":
		id = ids.String
	case "Any":
		id = ids.Any
	default:
		panic("type " + t)
	}
	return h.env.session.Ctx.ClassType(id, false)
}

func (h *callHost) resolveAccess(recv calls.ExprRef, hasRecv bool, name string, mode calls.Mode) calls.ExprRef {
	e := h.alloc(calls.ExprKind{Tag: calls.ExprOther}, 0)
	init := calls.CallInfoInit{CallSite: calls.CallSite{Kind: calls.SitePropertyAccess, Expr: e}, CallKind: calls.KindVariableAccess, Name: sema.Identifier(name),
		ResolutionMode: mode, Origin: hir.OriginRegular}
	if hasRecv {
		init.ExplicitReceiver = &calls.ExplicitReceiver{Expr: recv}
	}
	r := calls.ResolveVariableAccessAndSelectCandidate(h, init, sema.SourceNone, mode.Kind == calls.ModeReceiverResolution)
	switch r.Kind {
	case calls.AccessQualifier:
		q := r.Qualifier
		h.nodes[e].kind = calls.ExprKind{Tag: calls.ExprResolvedQualifier, Qualifier: &q}
		h.nodes[e].ty = q.ResolvedType
	case calls.AccessReifiedTypeParameter:
		panic("reified type parameter")
	default:
		switch ref := r.Reference; ref.Kind {
		case calls.RefResolved:
			if ref.Symbol.Kind != calls.SymbolCallable {
				panic(fmt.Sprintf("symbol %+v", ref.Symbol))
			}
			h.nodes[e].ty = h.ReturnType(ref.Symbol.Callable)
			h.nodes[e].callee = symbolPtr(ref.Symbol)
		case calls.RefWithCandidate:
			h.complete(e, ref.Candidate, mode)
		default:
			h.nodes[e].ty = h.env.session.Ctx.CreateErrorType("unresolved", 0)
			h.errors = append(h.errors, diagName(ref.Diagnostic))
		}
	}
	return e
}

func diagName(d *calls.ConeCallDiagnostic) string {
	if d.Kind == calls.ConeInapplicableCandidate {
		var names []string
		for _, x := range d.Candidate.Diagnostics() {
			names = append(names, x.Kind.String())
		}
		return "InapplicableCandidate(" + strings.Join(names, ",") + ")"
	}
	return d.Kind.String()
}

// ----------------------------------------------------------------------------- calls.Host

func (h *callHost) WithCallableReferenceTowerDataContext(_ calls.ExprRef, f func(calls.Host)) { f(h) }
func (h *callHost) Session() *calls.Session                                                   { return h.env.session }
func (h *callHost) Arena() *calls.Arena                                                       { return &h.arena }
func (h *callHost) File() sema.FileId                                                         { return h.env.file }
func (h *callHost) ContainingDeclarations() []calls.ContainingDeclaration                     { return nil }
func (h *callHost) TowerDataContext() *towerdata.Context                                      { return &h.tower }
func (h *callHost) FileImportsScope() []*resolver.Scope                                       { return h.env.fileScopes }
func (h *callHost) ExprKind(e calls.ExprRef) calls.ExprKind                                   { return h.nodes[e].kind }
func (h *callHost) ResolvedType(e calls.ExprRef) sema.TypeId                                  { return h.typeOf(e) }
func (h *callHost) ExprSource(calls.ExprRef) sema.Source                                      { return sema.SourceNone }
func (h *callHost) CalleeSourceOfCallWith(calls.ExprRef, sema.TypeParamId) (sema.Source, bool) {
	return sema.SourceNone, false
}
func (h *callHost) AnonymousFunctionValueParameters(calls.ExprRef) ([]calls.ParameterTypeAndSource, bool) {
	return nil, false
}
func (h *callHost) IsTrailingLambdaOnNewLine(calls.ExprRef) bool    { return false }
func (h *callHost) IsImplicitUnitOfBareReturn(calls.ExprRef) bool   { return false }
func (h *callHost) IsImplicitUnitForEmptyLambda(calls.ExprRef) bool { return false }

func (h *callHost) ReturnType(s sema.CallableSymbol) sema.TypeId {
	if t, ok := s.Data().ReturnType.Get(); ok {
		return t
	}
	t, ok := memberscope.CalculateDeferredForceLazyResolution.ComputeReturnType(h.env.session.Scopes.Env, s)
	if !ok {
		panic("no return type for " + s.Name().String())
	}
	return t
}

func (h *callHost) PrepareReturnType(sema.CallableSymbol)                {}
func (h *callHost) ResolvedVariableOf(calls.ExprRef) sema.CallableSymbol { return 0 }
func (h *callHost) DataFlowVariable(calls.ExprRef) any                   { return nil }

func (h *callHost) BuildResolvedQualifier(q calls.ResolvedQualifier) calls.ExprRef {
	return h.alloc(calls.ExprKind{Tag: calls.ExprResolvedQualifier, Qualifier: &q}, q.ResolvedType)
}

func (h *callHost) MarkQualifierNotUsedAsExpression(q calls.ExprRef) {
	if k := &h.nodes[q].kind; k.Tag == calls.ExprResolvedQualifier {
		c := *k.Qualifier
		c.AccessedObjectSymbol, c.ResolvedToCompanionObject = 0, false
		k.Qualifier = &c
	}
}

func (h *callHost) MarkQualifierNotFunctionAsOperator(calls.ExprRef, sema.ClassSymbol) {}
func (h *callHost) MarkQualifierResolvedToCompanionRecentlyFixed(calls.ExprRef)        {}

func (h *callHost) ImplicitReceiverExpression(v *towerdata.ImplicitValue) calls.ExprRef {
	return h.alloc(calls.ExprKind{Tag: calls.ExprThisReceiver, ImplicitValue: v, IsImplicit: true}, v.Type())
}

func (h *callHost) BuildInvokeReceiver(r calls.InvokeReceiverRequest) (calls.ExprRef, bool) {
	e := h.alloc(calls.ExprKind{Tag: calls.ExprOther}, 0)
	h.complete(e, r.Candidate, calls.ReceiverResolution)
	return e, true
}

func (h *callHost) InferenceSession() *calls.InferenceSession {
	if n := len(h.pcla); n != 0 {
		return &calls.InferenceSession{PCLA: h.pcla[n-1]}
	}
	if h.delegate != nil {
		return &calls.InferenceSession{Delegate: h.delegate}
	}
	return nil
}

func (h *callHost) MatchingParameterFunctionType(sema.CallableSymbol) sema.TypeId { return 0 }
func (h *callHost) CallableReferenceAnalyzed(calls.ExprRef, sema.TypeId)          {}

func (h *callHost) AnalyzeLambda(r calls.LambdaAnalysisRequest) calls.LambdaAnalysisResult {
	l := h.nodes[r.Lambda.Expr].lambda
	if l == nil {
		panic("lambda")
	}
	saved := h.tower
	if r.PCLASession != nil {
		h.pcla = append(h.pcla, r.PCLASession)
	}
	h.tower = h.tower.AddLocalScope(towerdata.NewLocalScope())
	if r.ReceiverType != 0 {
		owner := h.local("<anonymous>", r.ReceiverType)
		h.tower = h.tower.AddReceiver(0, towerdata.NewExtensionReceiver(owner, r.ReceiverType, sema.SourceNone))
	}
	if r.NeedItParameter {
		h.local("it", r.Parameters[0])
	} else {
		for i, p := range l.params {
			if i < len(r.Parameters) {
				h.local(p, r.Parameters[i])
			}
		}
	}
	var last calls.ExprRef
	hasLast := false
	for i := range l.args {
		mode := calls.ContextIndependent
		if i == len(l.args)-1 {
			mode = calls.ContextDependent
			if r.ExpectedReturnType != 0 {
				mode = calls.WithExpectedType(r.ExpectedReturnType)
			}
		}
		last, hasLast = h.resolve(&l.args[i], mode), true
	}
	h.tower = saved
	if r.PCLASession != nil {
		h.pcla = h.pcla[:len(h.pcla)-1]
	}
	if !hasLast {
		return calls.LambdaAnalysisResult{}
	}
	return calls.LambdaAnalysisResult{ReturnExpressions: []calls.ExprRef{last}, LastExpression: last, HasLastExpression: true}
}

func (h *callHost) renderOpt(e calls.ExprRef) string {
	if t := h.nodes[e].ty; t != 0 {
		return strings.ReplaceAll(sema.RenderType(t), "/", ".")
	}
	return "?"
}

func (h *callHost) callee(e calls.ExprRef) string {
	c := h.nodes[e].callee
	if c == nil {
		return "None"
	}
	switch c.Kind {
	case calls.SymbolCallable:
		d := c.Callable.Data()
		owner := d.Id.Package.String()
		if d.Id.Class != 0 {
			owner = d.Id.Class.String()
		}
		sig, _ := d.Signature.Get()
		receiver := ""
		var params []string
		if sig != nil {
			if sig.Receiver != 0 {
				receiver = sema.RenderType(sig.Receiver) + "."
			}
			for _, p := range sig.ValueParameters {
				params = append(params, sema.RenderType(p.Type))
			}
		}
		return strings.ReplaceAll(owner+"/"+receiver+d.Id.Name.String()+"("+strings.Join(params, ", ")+")", "/", ".")
	case calls.SymbolClass:
		return strings.ReplaceAll(c.Class.ClassId().String(), "/", ".")
	case calls.SymbolErrorFunction:
		return "Some(ErrorFunction)"
	case calls.SymbolErrorProperty:
		return "Some(ErrorProperty)"
	}
	return fmt.Sprintf("Some(TypeParameter(TypeParamId(%d)))", c.Param)
}

// ----------------------------------------------------------------------------- scripts

type sparser struct {
	s   string
	pos int
}

func (p *sparser) skip() {
	for p.pos < len(p.s) && (p.s[p.pos] == ' ' || p.s[p.pos] == '\t' || p.s[p.pos] == '\n' || p.s[p.pos] == '\r') {
		p.pos++
	}
}

func (p *sparser) peek() byte {
	p.skip()
	if p.pos < len(p.s) {
		return p.s[p.pos]
	}
	return 0
}

func (p *sparser) atom() (string, error) {
	p.skip()
	start := p.pos
	for p.pos < len(p.s) && !strings.ContainsRune(" \t\r\n()", rune(p.s[p.pos])) {
		p.pos++
	}
	if start == p.pos {
		return "", fmt.Errorf("atom expected at %d", p.pos)
	}
	return p.s[start:p.pos], nil
}

func (p *sparser) expect(c byte) error {
	if p.peek() != c {
		return fmt.Errorf("'%c' expected at %d", c, p.pos)
	}
	p.pos++
	return nil
}

func (p *sparser) exprsUntilClose() ([]sexpr, error) {
	var v []sexpr
	for p.peek() != ')' {
		if p.pos >= len(p.s) {
			return nil, fmt.Errorf("unclosed form")
		}
		e, err := p.expr()
		if err != nil {
			return nil, err
		}
		v = append(v, e)
	}
	p.pos++
	return v, nil
}

func (p *sparser) expr() (sexpr, error) {
	if p.peek() != '(' {
		a, err := p.atom()
		if err != nil {
			return sexpr{}, err
		}
		switch {
		case a == "null":
			return sexpr{tag: eNull}, nil
		case a == "kprop":
			return sexpr{tag: eKPropertyStub}, nil
		case a == `"s"`:
			return sexpr{tag: eStr}, nil
		}
		if strings.HasSuffix(a, "L") {
			if v, err := strconv.ParseInt(a[:len(a)-1], 10, 64); err == nil {
				return sexpr{tag: eLong, value: v}, nil
			}
		}
		if v, err := strconv.ParseInt(a, 10, 64); err == nil {
			return sexpr{tag: eInt, value: v}, nil
		}
		return sexpr{tag: eName, name: a}, nil
	}
	p.pos++
	head, err := p.atom()
	if err != nil {
		return sexpr{}, err
	}
	switch head {
	case ".":
		r, err := p.expr()
		if err != nil {
			return sexpr{}, err
		}
		n, err := p.atom()
		if err != nil {
			return sexpr{}, err
		}
		return sexpr{tag: eProp, recv: &r, name: n}, p.expect(')')
	case "c", "c!", "m", "m!", "ct":
		e := sexpr{tag: eCall, trailingLambda: strings.HasSuffix(head, "!")}
		if head == "ct" {
			t, err := p.atom()
			if err != nil {
				return sexpr{}, err
			}
			e.typeArgs = []string{t}
		}
		if head[0] == 'm' {
			r, err := p.expr()
			if err != nil {
				return sexpr{}, err
			}
			e.recv = &r
		}
		if e.name, err = p.atom(); err != nil {
			return sexpr{}, err
		}
		e.args, err = p.exprsUntilClose()
		return e, err
	case "fn":
		if err := p.expect('('); err != nil {
			return sexpr{}, err
		}
		e := sexpr{tag: eLambda}
		for p.peek() != ')' {
			a, err := p.atom()
			if err != nil {
				return sexpr{}, err
			}
			e.params = append(e.params, a)
		}
		p.pos++
		e.args, err = p.exprsUntilClose()
		return e, err
	case "ref":
		e := sexpr{tag: eRef}
		if p.peek() == '_' {
			if _, err := p.atom(); err != nil {
				return sexpr{}, err
			}
		} else {
			r, err := p.expr()
			if err != nil {
				return sexpr{}, err
			}
			e.recv = &r
		}
		if e.name, err = p.atom(); err != nil {
			return sexpr{}, err
		}
		return e, p.expect(')')
	}
	return sexpr{}, fmt.Errorf("unknown form %s", head)
}

// CallScript is a parsed call resolution script.
type CallScript struct {
	env   *callEnv
	exprs []parsedExpr
}

type parsedExpr struct {
	line int
	e    sexpr
}

// PrepareCallScript builds the declarations of a script and parses its expressions.
func PrepareCallScript(script string, classpath []string) (*CallScript, error) {
	head, exprs, ok := strings.Cut(script, "\n%%\n")
	if !ok {
		return nil, fmt.Errorf("missing %%%% line")
	}
	first, source, _ := strings.Cut(head, "\n")
	v, ok := strings.CutPrefix(first, "language ")
	if !ok {
		return nil, fmt.Errorf("first line: language <major>.<minor>")
	}
	a, b, ok := strings.Cut(strings.TrimSpace(v), ".")
	major, err1 := strconv.Atoi(a)
	minor, err2 := strconv.Atoi(b)
	if !ok || err1 != nil || err2 != nil {
		return nil, fmt.Errorf("language <major>.<minor>")
	}
	env, err := buildCallEnv(source, ts.LanguageVersion{Major: uint8(major), Minor: uint8(minor)}, classpath)
	if err != nil {
		return nil, err
	}
	cs := &CallScript{env: env}
	for i, line := range strings.Split(exprs, "\n") {
		if strings.TrimSpace(line) == "" {
			continue
		}
		p := sparser{s: line}
		e, err := p.expr()
		if err != nil {
			return nil, fmt.Errorf("line %d: %w", i, err)
		}
		cs.exprs = append(cs.exprs, parsedExpr{i, e})
	}
	return cs, nil
}

// Run resolves the expressions of the script.
func (cs *CallScript) Run() string {
	var b strings.Builder
	for _, pe := range cs.exprs {
		b.WriteString(cs.runOne(pe))
	}
	return b.String()
}

func (cs *CallScript) runOne(pe parsedExpr) (out string) {
	defer func() {
		if r := recover(); r != nil {
			out = fmt.Sprintf("%d panic\n", pe.line)
		}
	}()
	h := newCallHost(cs.env)
	root := h.resolve(&pe.e, calls.ContextIndependent)
	var b strings.Builder
	fmt.Fprintf(&b, "%d type=%s callee=%s errors=[%s]\n", pe.line, h.renderOpt(root), h.callee(root), strings.Join(h.errors, ","))
	for n := range h.nodes {
		if calls.ExprRef(n) != root && h.nodes[n].callee != nil {
			fmt.Fprintf(&b, "%d.%d type=%s callee=%s\n", pe.line, n, h.renderOpt(calls.ExprRef(n)), h.callee(calls.ExprRef(n)))
		}
	}
	return b.String()
}

// RunCallScript runs a call resolution script.
func RunCallScript(script string, classpath []string) (string, error) {
	cs, err := PrepareCallScript(script, classpath)
	if err != nil {
		return "", err
	}
	return cs.Run(), nil
}

// Benchmarkable is the script restricted to the expressions the driver resolves without
// panicking (those the Rust bench_script measures too).
func (cs *CallScript) Benchmarkable() *CallScript {
	out := &CallScript{env: cs.env}
	for _, pe := range cs.exprs {
		if !strings.HasSuffix(cs.runOne(pe), " panic\n") {
			out.exprs = append(out.exprs, pe)
		}
	}
	return out
}

// Len is the number of expressions of the script.
func (cs *CallScript) Len() int { return len(cs.exprs) }

// ResolveAll resolves every expression once (the measured part of the benchmark).
func (cs *CallScript) ResolveAll() {
	for i := range cs.exprs {
		h := newCallHost(cs.env)
		h.resolve(&cs.exprs[i].e, calls.ContextIndependent)
	}
}
