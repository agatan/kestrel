package body

// The body resolve transformer: its state, components and the dispatcher. Port of
// FirAbstractBodyResolveTransformer(Dispatcher).kt and BodyResolveComponents.kt of kotlinc
// 2.4.21 (Kotlin project, Apache License 2.0), via crates/ktrs_resolve/src/body/transformer.rs.
//
// Transformer is the transformer, its components and its context at once (upstream they are
// three objects pointing at each other). It resolves one file; transform* functions take the
// id of a node of the current arena and return the id of its replacement (FIR's
// transformSingle), the caller stores it in the parent.

import (
	"fmt"

	"github.com/agatan/ktrs/internal/hir"
	"github.com/agatan/ktrs/internal/perfcount"
	"github.com/agatan/ktrs/internal/resolve/calls"
	"github.com/agatan/ktrs/internal/resolve/dfa"
	"github.com/agatan/ktrs/internal/resolve/memberscope"
	"github.com/agatan/ktrs/internal/resolve/resolver"
	"github.com/agatan/ktrs/internal/resolve/towerdata"
	"github.com/agatan/ktrs/internal/sema"
	ts "github.com/agatan/ktrs/internal/sema/typesystem"
)

// localSymbolList is the LocalSymbols of a body arena for type resolution.
type localSymbolList []LocalSymbol

func (l localSymbolList) TypeParameter(d sema.DeclId) (sema.TypeParamId, bool) {
	if i := d.Idx(); i >= 0 && i < len(l) && l[i].Kind == LocalTypeParameter {
		return l[i].TypeParam, true
	}
	return 0, false
}

// arenaState is the arena being resolved and its side tables.
type arenaState struct {
	body              sema.BodyId // 0: the file arena
	arena             hir.Body
	localSymbols      []LocalSymbol
	coneDiagnostics   []ConeDiagnostic
	diagnostics       []resolver.Diagnostic
	typeRefErrors     []TypeRefError
	unitCoercedBlocks map[sema.ExprId]struct{}
	syntheticCallees  map[sema.ExprId]hir.Reference
}

// declInBody is a declaration of an arena (Body 0: the file arena).
type declInBody struct {
	body sema.BodyId
	decl sema.DeclId
}

type exprInBody struct {
	body sema.BodyId
	expr sema.ExprId
}

// LambdaContextParameter is a context parameter a lambda takes from its expected function type.
type LambdaContextParameter struct {
	Symbol sema.CallableSymbol
	Type   sema.TypeId
}

// Transformer is FirBodyResolveTransformer + BodyResolveTransformerComponents +
// BodyResolveContext.
type Transformer struct {
	Phase   *Phase
	R       *resolver.Resolver
	Session sema.SessionId
	// CallSession is Phase.CallSession(Session).
	CallSession *calls.Session
	SS          *memberscope.ScopeSession
	TC          ts.Context
	File        *hir.File
	FileIdx     uint32
	FileSymbols *resolver.FileSymbols
	// Arena is the arena being resolved (empty while visiting declarations of the file arena).
	Arena hir.Body
	// BodyId is the current arena (0 while visiting the file arena).
	BodyId sema.BodyId
	// LocalSymbols are the symbols of local declarations of the current arena, by DeclId index.
	LocalSymbols []LocalSymbol
	// ConeDiagnostics is the ConeDiagnosticId storage of the current arena.
	ConeDiagnostics []ConeDiagnostic
	// Diagnostics are created directly in the current arena (type refs).
	Diagnostics       []resolver.Diagnostic
	BodyTypeRefErrors []TypeRefError
	UnitCoercedBlocks map[sema.ExprId]struct{}
	// SyntheticCallees are the calleeReferences of synthetic calls of the current arena.
	SyntheticCallees map[sema.ExprId]hir.Reference
	// SyntheticCallsWithContradiction are written synthetic calls whose system has a
	// contradiction (their type is recomputed once their arguments are written).
	SyntheticCallsWithContradiction map[sema.ExprId]struct{}
	// SyntheticCallsWithEqualityExpectedType are written synthetic calls whose candidate got the
	// expected type as an equality constraint.
	SyntheticCallsWithEqualityExpectedType map[sema.ExprId]struct{}
	savedArenas                            []arenaState
	// lastNumCandidates is the number of candidates of the last call resolved
	// (ResolveCallAndSelectCandidate), kept for the counters only (KTRS_PERF_COUNTERS).
	lastNumCandidates int
	// ExprRefs are the expression identities for data flow analysis.
	ExprRefs ExprRefTable
	// Calls is the call resolution state (candidates, qualifiers, containing declarations).
	Calls CallState
	// ExtraDiagnostics are additional diagnostics of call errors that map to several FIR
	// diagnostics.
	ExtraDiagnostics []hir.ConeDiagnosticId
	// ImplicitValuesOf is the implicit value of materialized implicit receivers.
	ImplicitValuesOf map[dfa.ExprRef]*towerdata.ImplicitValue
	// InferenceSession is BodyResolveContext.inferenceSession (nil: DEFAULT).
	InferenceSession *calls.InferenceSession
	// PendingLambdas are lambda expressions entered in dependent mode whose body is not analyzed.
	PendingLambdas map[declInBody]struct{}
	// AnalyzedLambdas are anonymous functions whose body was analyzed.
	AnalyzedLambdas map[declInBody]struct{}
	// TopLevelLambdas are the lambdas resolved as the argument of an ACCEPT_SPECIFIC_TYPE call
	// (resolveAnonymousFunctionExpressionWithSyntheticOuterCall): an enclosing synthetic call
	// takes them as lambda arguments again.
	TopLevelLambdas map[declInBody]struct{}
	// LambdaContextParameters are the context parameters a lambda takes from its expected
	// function type (synthetic _ parameters, not part of the lambda's declaration).
	LambdaContextParameters map[declInBody][]LambdaContextParameter
	// LambdaAnalyzedReturnTypes are the expected return types lambdas were analyzed with.
	LambdaAnalyzedReturnTypes map[declInBody]sema.TypeId
	// MatchingParameterFunctionTypes of the lambdas analyzed so far, by anonymous function.
	MatchingParameterFunctionTypes map[sema.CallableSymbol]sema.TypeId
	// TrailingLambdas are the trailing lambda arguments, identified within their body arena.
	TrailingLambdas map[exprInBody]struct{}
	// LocalClassesByHirId are local classes by the ClassId the HIR builder gave them, in
	// creation order: generated type refs name them so.
	LocalClassesByHirId map[sema.ClassId][]sema.ClassSymbol
	// DFA is FirDataFlowAnalyzer + DataFlowAnalyzerContext of the file.
	DFA *dfa.DataFlowAnalyzer
	Ctx Context
	// ImplicitTypeOnly is implicitTypeOnly (IMPLICIT_TYPES_BODY_RESOLVE mode).
	ImplicitTypeOnly bool
	// DeferTypeAnnotations is set while the header of a local class or the signature of a local
	// callable is prepared.
	DeferTypeAnnotations bool
	// DeferGetterReturnType is set while the accessors of a delegated variable are resolved
	// inside its delegate inference session.
	DeferGetterReturnType bool
	// DeferredPublication: while non-nil, bodies resolved through resolveCode are collected here
	// instead of being published.
	DeferredPublication *[]*ResolvedBody
	// ContainingSafeCallExpression is FirExpressionsResolveTransformer.containingSafeCallExpression.
	ContainingSafeCallExpression sema.ExprId
	// InsideContractDescription is insideContractDescription.
	InsideContractDescription bool
	// LocalClassMembers is designationMapForLocalClasses.
	LocalClassMembers map[sema.DeclId]*LocalClassMember
	// JumpedLocalMembers are local class members already transformed by a jump of the return
	// type calculator; the class body skips them.
	JumpedLocalMembers map[declInBody]struct{}
	// Cfa is the state of the control-flow analyses.
	Cfa *CfaState
	// realVariables are the canonical real variables of DataFlowVariable keys, by hash.
	realVariables map[uint64][]*dfa.RealVariable
	// arenas allocate the transformer's calls, constraint systems and flows (reused once it is
	// released: see workerArenas).
	arenas *workerArenas
}

// NewTransformer creates the resolver of one file.
func NewTransformer(p *Phase, session sema.SessionId, fileIdx uint32, implicitTypeOnly bool) *Transformer {
	if perfcount.On {
		transformers.Add(1)
	}
	s := p.R.Session(session)
	ss := p.ScopeSession(session)
	arenas := acquireArenas()
	t := &Transformer{
		Phase: p, R: p.R, Session: session, CallSession: p.CallSession(session), SS: ss, TC: ts.NewContext(ss.Env),
		File: s.File(fileIdx), FileIdx: fileIdx, FileSymbols: &s.Sources.FileSymbols[fileIdx],
		Calls:                                  CallState{CandidateOf: map[dfa.ExprRef]*calls.Candidate{}, Qualifiers: map[dfa.ExprRef]*calls.ResolvedQualifier{}},
		UnitCoercedBlocks:                      map[sema.ExprId]struct{}{},
		SyntheticCallees:                       map[sema.ExprId]hir.Reference{},
		SyntheticCallsWithContradiction:        map[sema.ExprId]struct{}{},
		SyntheticCallsWithEqualityExpectedType: map[sema.ExprId]struct{}{},
		ImplicitValuesOf:                       map[dfa.ExprRef]*towerdata.ImplicitValue{},
		PendingLambdas:                         map[declInBody]struct{}{},
		AnalyzedLambdas:                        map[declInBody]struct{}{},
		TopLevelLambdas:                        map[declInBody]struct{}{},
		LambdaContextParameters:                map[declInBody][]LambdaContextParameter{},
		LambdaAnalyzedReturnTypes:              map[declInBody]sema.TypeId{},
		MatchingParameterFunctionTypes:         map[sema.CallableSymbol]sema.TypeId{},
		TrailingLambdas:                        map[exprInBody]struct{}{},
		LocalClassesByHirId:                    map[sema.ClassId][]sema.ClassSymbol{},
		DFA:                                    dfa.NewDataFlowAnalyzer(),
		Ctx:                                    newContext(),
		ImplicitTypeOnly:                       implicitTypeOnly,
		LocalClassMembers:                      map[sema.DeclId]*LocalClassMember{},
		JumpedLocalMembers:                     map[declInBody]struct{}{},
		Cfa:                                    newCfaState(implicitTypeOnly),
		arenas:                                 arenas,
	}
	t.DFA.UseFlows(&arenas.flows)
	return t
}

// Builtin are the standard types.
func (b *Transformer) Builtin() *ts.StandardTypes { return ts.Standard() }

// ------------------------------------------------------------------ arenas

// WithBody resolves code on a private copy of its body arena with f and publishes the result;
// returns the published body. When another computation already published it, f is not run.
func (b *Transformer) WithBody(code hir.Code, f func(root sema.ExprId) sema.ExprId) *ResolvedBody {
	if done := b.Phase.Resolved(b.File.Id, code.Body); done != nil {
		return done
	}
	var root sema.ExprId
	start := perfcount.Now()
	resolved := b.WithPrivateBody(code, func(r sema.ExprId) { root = f(r) })
	resolved.Root = root
	published := b.Phase.Publish(b.File.Id, resolved)
	if perfcount.On {
		publishRace.Build(start, published != resolved)
	}
	return published
}

// WithAnnotationArgumentsBody is WithBody for the argument arena of an annotation call of the
// file arena: f returns the root and the resolved copy of the call; repeat is the arena's
// DiagnosticRepeat (set before publication, never after).
func (b *Transformer) WithAnnotationArgumentsBody(code hir.Code, repeat uint8, f func(root sema.ExprId) (sema.ExprId, sema.ExprId)) {
	if b.Phase.Resolved(b.File.Id, code.Body) != nil {
		return
	}
	var root, call sema.ExprId
	start := perfcount.Now()
	resolved := b.WithPrivateBody(code, func(r sema.ExprId) { root, call = f(r) })
	resolved.Root, resolved.AnnotationCall, resolved.DiagnosticRepeat = root, call, repeat
	published := b.Phase.Publish(b.File.Id, resolved)
	if perfcount.On {
		publishRace.Build(start, published != resolved)
	}
}

// WithPrivateBody runs f on a private copy of the body arena of code (current while f runs)
// and returns the resolved arena, without publishing it (Root is code.Root).
func (b *Transformer) WithPrivateBody(code hir.Code, f func(root sema.ExprId)) *ResolvedBody {
	if perfcount.On {
		privateBodies.Add(1)
		bodyNesting.Observe(int64(len(b.savedArenas) + 1))
	}
	arena := b.File.Body(code.Body).Clone()
	resolved := &ResolvedBody{
		Body: code.Body, DeclSymbols: make([]LocalSymbol, len(arena.Decls)), Arena: arena, Root: code.Root,
		SyntheticCallees: map[sema.ExprId]hir.Reference{}, UnitCoercedBlocks: map[sema.ExprId]struct{}{},
	}
	b.WithResolvedBodyAsCurrent(resolved, func() { f(code.Root) })
	return resolved
}

// WithResolvedBodyAsCurrent runs f with the resolved (not yet published) body rb as the current
// arena.
func (b *Transformer) WithResolvedBodyAsCurrent(rb *ResolvedBody, f func()) {
	saved := arenaState{
		body: b.BodyId, arena: b.Arena, localSymbols: b.LocalSymbols, coneDiagnostics: b.ConeDiagnostics, diagnostics: b.Diagnostics,
		typeRefErrors: b.BodyTypeRefErrors, unitCoercedBlocks: b.UnitCoercedBlocks, syntheticCallees: b.SyntheticCallees,
	}
	b.BodyId, b.Arena, b.LocalSymbols, b.ConeDiagnostics, b.Diagnostics = rb.Body, rb.Arena, rb.DeclSymbols, rb.ConeDiagnostics, rb.Diagnostics
	b.BodyTypeRefErrors, b.UnitCoercedBlocks, b.SyntheticCallees = rb.TypeRefErrors, rb.UnitCoercedBlocks, rb.SyntheticCallees
	rb.Arena = hir.Body{}
	b.savedArenas = append(b.savedArenas, saved)
	f()
	b.rerenderErrorReferenceDiagnostics()
	saved = b.savedArenas[len(b.savedArenas)-1]
	b.savedArenas = b.savedArenas[:len(b.savedArenas)-1]
	rb.Arena, rb.DeclSymbols, rb.ConeDiagnostics, rb.Diagnostics = b.Arena, b.LocalSymbols, b.ConeDiagnostics, b.Diagnostics
	rb.TypeRefErrors, rb.SyntheticCallees, rb.UnitCoercedBlocks = b.BodyTypeRefErrors, b.SyntheticCallees, b.UnitCoercedBlocks
	b.Arena, b.LocalSymbols, b.ConeDiagnostics, b.Diagnostics = saved.arena, saved.localSymbols, saved.coneDiagnostics, saved.diagnostics
	b.BodyTypeRefErrors, b.SyntheticCallees, b.UnitCoercedBlocks = saved.typeRefErrors, saved.syntheticCallees, saved.unitCoercedBlocks
	b.BodyId = saved.body
}

// ArenaOf reads an arena without losing its identity: the current one, one being resolved
// further out, a deferred, replayed or published one (nil: none).
func (b *Transformer) ArenaOf(body sema.BodyId) *hir.Body {
	if body == b.BodyId {
		return &b.Arena
	}
	if a := b.SavedArena(body); a != nil {
		return a
	}
	if body == 0 {
		return nil
	}
	if d := b.DeferredPublication; d != nil {
		for _, x := range *d {
			if x.Body == body {
				return &x.Arena
			}
		}
	}
	if a := b.Cfa.replayedArena(body); a != nil {
		return a
	}
	if r := b.Phase.Resolved(b.File.Id, body); r != nil {
		return &r.Arena
	}
	return nil
}

// DeclSymbolsOf are the symbols of the local declarations of the arena ArenaOf gives for body.
func (b *Transformer) DeclSymbolsOf(body sema.BodyId) ([]LocalSymbol, bool) {
	if body == b.BodyId {
		return b.LocalSymbols, true
	}
	for i := len(b.savedArenas) - 1; i >= 0; i-- {
		if b.savedArenas[i].body == body {
			return b.savedArenas[i].localSymbols, true
		}
	}
	if d := b.DeferredPublication; d != nil {
		for _, x := range *d {
			if x.Body == body {
				return x.DeclSymbols, true
			}
		}
	}
	if s, ok := b.Cfa.replayedSymbols(body); ok {
		return s, true
	}
	if r := b.Phase.Resolved(b.File.Id, body); r != nil {
		return r.DeclSymbols, true
	}
	return nil, false
}

// SavedArena is the arena of body when it is being resolved further out on the stack (nil:
// none).
func (b *Transformer) SavedArena(body sema.BodyId) *hir.Body {
	for i := len(b.savedArenas) - 1; i >= 0; i-- {
		if b.savedArenas[i].body == body {
			return &b.savedArenas[i].arena
		}
	}
	return nil
}

func (b *Transformer) E(id sema.ExprId) *hir.Expr       { return &b.Arena.Exprs[id.Idx()] }
func (b *Transformer) Kind(id sema.ExprId) hir.ExprKind { return b.Arena.Exprs[id.Idx()].Kind }

// Alloc allocates a node created by resolution (t 0: unresolved).
func (b *Transformer) Alloc(source sema.Source, kind hir.ExprKind, t sema.TypeId) sema.ExprId {
	b.Arena.Exprs = append(b.Arena.Exprs, hir.Expr{Source: source, Kind: kind, Ty: t})
	return sema.ExprIdOf(len(b.Arena.Exprs) - 1)
}

// AllocTypeRef allocates a type ref created by resolution.
func (b *Transformer) AllocTypeRef(tr hir.TypeRef) sema.TypeRefId {
	b.Arena.TypeRefs = append(b.Arena.TypeRefs, tr)
	return sema.TypeRefIdOf(len(b.Arena.TypeRefs) - 1)
}

// AllocDecl allocates a declaration created by resolution (e.g. it).
func (b *Transformer) AllocDecl(d hir.Decl) sema.DeclId {
	b.Arena.Decls = append(b.Arena.Decls, d)
	b.LocalSymbols = append(b.LocalSymbols, LocalSymbol{})
	return sema.DeclIdOf(len(b.Arena.Decls) - 1)
}

// Decl is the declaration in the current arena (local) or in the file arena.
func (b *Transformer) Decl(r hir.DeclRef) *hir.Decl {
	if r.IsFile {
		return b.File.Arena.Decl(r.Id)
	}
	return b.Arena.Decl(r.Id)
}

// SetTy is resultType = t.
func (b *Transformer) SetTy(id sema.ExprId, t sema.TypeId) { b.Arena.Exprs[id.Idx()].Ty = t }

// Ty is coneTypeOrNull (0: none).
func (b *Transformer) Ty(id sema.ExprId) sema.TypeId { return b.Arena.Exprs[id.Idx()].Ty }

// ResolvedType is resolvedType: an error type for expressions that were not resolved (upstream
// throws).
func (b *Transformer) ResolvedTypeOf(id sema.ExprId) sema.TypeId {
	if t := b.Ty(id); t != 0 {
		return t
	}
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: fmt.Sprintf("unresolved expression %T", b.Kind(id))})
}

func (b *Transformer) HasResolvedType(id sema.ExprId) bool { return b.Ty(id) != 0 }

// Cone stores a ConeDiagnostic of the current arena.
func (b *Transformer) Cone(d ConeDiagnostic) hir.ConeDiagnosticId {
	b.ConeDiagnostics = append(b.ConeDiagnostics, d)
	return hir.ConeDiagnosticId(len(b.ConeDiagnostics))
}

// ConeOf is the ConeDiagnostic of an id of the current arena.
func (b *Transformer) ConeOf(id hir.ConeDiagnosticId) *ConeDiagnostic {
	return &b.ConeDiagnostics[id-1]
}

// ErrorType is ConeErrorType(diagnostic).
func (b *Transformer) ErrorType(d *ConeDiagnostic) sema.TypeId {
	if k, ok := d.SimpleKind(); ok && k == DkRecursionInImplicitTypes {
		return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrRecursionInImplicitTypes})
	}
	if d.MakesReceiverUnresolvable() {
		return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrCannotBeResolved, Text: d.ReasonText()})
	}
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: d.ReasonText()})
}

// ------------------------------------------------------------------ symbols

// FileDeclSymbol is the symbol of a declaration of the file arena.
func (b *Transformer) FileDeclSymbol(d sema.DeclId) resolver.DeclSymbol { return b.FileSymbols.Get(d) }

func (b *Transformer) FileCallable(d sema.DeclId) sema.CallableSymbol {
	s := b.FileSymbols.Get(d)
	if s.Kind != resolver.DeclCallable {
		panic(fmt.Sprintf("body: declaration %v of %v has symbol %+v", d, b.File.Id, s))
	}
	return s.Callable
}

func (b *Transformer) FileClass(d sema.DeclId) sema.ClassSymbol {
	s := b.FileSymbols.Get(d)
	if s.Kind != resolver.DeclClass {
		panic(fmt.Sprintf("body: declaration %v of %v has symbol %+v", d, b.File.Id, s))
	}
	return s.Class
}

// LocalSymbol is the symbol of a local declaration of the current arena (Kind LocalNone
// before it was visited).
func (b *Transformer) LocalSymbol(d sema.DeclId) LocalSymbol {
	if i := d.Idx(); i >= 0 && i < len(b.LocalSymbols) {
		return b.LocalSymbols[i]
	}
	return LocalSymbol{}
}

// DeclRefSymbol is the symbol of the declaration referenced by a DeclRef.
func (b *Transformer) DeclRefSymbol(r hir.DeclRef) LocalSymbol {
	if !r.IsFile {
		return b.LocalSymbol(r.Id)
	}
	s := b.FileDeclSymbol(r.Id)
	switch s.Kind {
	case resolver.DeclCallable:
		return callableLocal(s.Callable)
	case resolver.DeclClass:
		return classLocal(s.Class)
	case resolver.DeclTypeParameter:
		return LocalSymbol{Kind: LocalTypeParameter, TypeParam: s.Param}
	}
	return LocalSymbol{}
}

func (b *Transformer) Supports(f ts.LanguageFeature) bool { return b.R.Language(b.Session).Supports(f) }

// ------------------------------------------------------------------ dispatcher

// TransformStmt is transformStatement: expressions are transformed, declarations are visited
// in place.
func (b *Transformer) TransformStmt(s hir.Stmt, mode calls.Mode) hir.Stmt {
	if s.IsDecl {
		b.transformLocalDeclaration(s.Decl, mode)
		return s
	}
	return hir.Stmt{Expr: b.TransformExpr(s.Expr, mode)}
}

// TransformExpr is the dispatcher (FirAbstractBodyResolveTransformerDispatcher.transform* for
// expressions).
func (b *Transformer) TransformExpr(id sema.ExprId, mode calls.Mode) sema.ExprId {
	switch b.Kind(id).(type) {
	case *hir.Literal:
		return b.transformLiteralExpression(id, mode)
	case *hir.StringConcatenation:
		return b.transformStringConcatenationCall(id, mode)
	case *hir.QualifiedAccess:
		return b.transformQualifiedAccessExpression(id, mode)
	case *hir.Call:
		return b.transformFunctionCall(id, mode)
	case *hir.ComponentCall:
		return b.transformComponentCall(id, mode)
	case *hir.Block:
		return b.transformBlock(id, mode)
	case *hir.When:
		return b.transformWhenExpression(id, mode)
	case *hir.WhenSubject:
		return b.transformWhenSubjectExpression(id, mode)
	case *hir.ElseIfTrue:
		b.SetTy(id, b.Builtin().Boolean)
		return id
	case *hir.Try:
		return b.transformTryExpression(id, mode)
	case *hir.While:
		return b.transformWhileLoop(id, mode)
	case *hir.DoWhile:
		return b.transformDoWhileLoop(id, mode)
	case *hir.Break, *hir.Continue:
		return b.transformLoopJump(id, mode)
	case *hir.Return:
		return b.transformReturnExpression(id, mode)
	case *hir.Throw:
		return b.transformThrowExpression(id, mode)
	case *hir.Assignment:
		return b.transformVariableAssignment(id, mode)
	case *hir.AugmentedAssignment:
		return b.transformAugmentedAssignment(id, mode)
	case *hir.IndexedAccessAugmentedAssignment:
		return b.transformIndexedAccessAugmentedAssignment(id, mode)
	case *hir.IncrementDecrement:
		return b.transformIncrementDecrementExpression(id, mode)
	case *hir.TypeOperatorCall:
		return b.transformTypeOperatorCall(id, mode)
	case *hir.Equality:
		return b.transformEqualityOperatorCall(id, mode)
	case *hir.Comparison:
		return b.transformComparisonExpression(id, mode)
	case *hir.BooleanOperator:
		return b.transformBooleanOperatorExpression(id, mode)
	case *hir.Elvis:
		return b.transformElvisExpression(id, mode)
	case *hir.SafeCall:
		return b.transformSafeCallExpression(id, mode)
	case *hir.CheckedSafeCallSubject:
		return id
	case *hir.CheckNotNull:
		return b.transformCheckNotNullCall(id, mode)
	case *hir.AnonymousFunctionExpr:
		return b.transformAnonymousFunctionExpression(id, mode)
	case *hir.AnonymousObjectExpr:
		return b.transformAnonymousObjectExpression(id, mode)
	case *hir.CallableReference:
		return b.transformCallableReferenceAccess(id, mode)
	case *hir.GetClass:
		return b.transformGetClassCall(id, mode)
	case *hir.CollectionLiteral:
		return b.transformCollectionLiteral(id, mode)
	case *hir.DelegatedConstructorCall:
		return b.transformDelegatedConstructorCall(id, mode)
	case *hir.MultiDelegatedConstructorCall:
		return b.transformMultiDelegatedConstructorCall(id, mode)
	case *hir.AnnotationCall:
		return b.transformAnnotationCall(id, mode)
	case *hir.WrappedDelegate:
		return b.transformWrappedDelegateExpression(id, mode)
	case *hir.DesugaredAssignmentValueReference:
		return b.transformDesugaredAssignmentValueReference(id, mode)
	case *hir.Unit:
		b.SetTy(id, b.Builtin().Unit)
		return id
	case *hir.Stub:
		b.SetTy(id, sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "stub"}))
		return id
	case *hir.QualifiedErrorAccess:
		return b.transformQualifiedErrorAccessExpression(id, mode)
	case *hir.ErrorExpr:
		return b.transformErrorExpression(id, mode)
	case *hir.ResolvedQualifierExpr, *hir.SmartCast, *hir.VarargArguments, *hir.FunctionTypeConversion,
		*hir.ResolvedReifiedParameterReference, *hir.InaccessibleReceiver, *hir.IntegerLiteralOperatorCall:
		return id
	}
	panic(fmt.Sprintf("body: unknown expression %T", b.Kind(id)))
}

// TransformAnnotationsOf resolves the annotations of a node (transformAnnotations).
func (b *Transformer) TransformAnnotationsOf(id sema.ExprId) {
	annotations, ok := b.Arena.ExprAnnotations[id]
	if !ok {
		return
	}
	delete(b.Arena.ExprAnnotations, id)
	out := make([]sema.ExprId, len(annotations))
	for i, a := range annotations {
		out[i] = b.TransformExpr(a, calls.ContextIndependent)
	}
	if b.Arena.ExprAnnotations == nil {
		b.Arena.ExprAnnotations = map[sema.ExprId][]sema.ExprId{}
	}
	b.Arena.ExprAnnotations[id] = out
}
