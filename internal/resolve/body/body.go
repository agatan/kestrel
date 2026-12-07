// Package body is body resolution: IMPLICIT_TYPES_BODY_RESOLVE and BODY_RESOLVE.
//
// Port of compiler/fir/resolve .../transformers/body/resolve/** (FirBodyResolveTransformer
// family, BodyResolveContext, FirImplicitBodyResolve), FirSyntheticCallGenerator,
// FirWhenExhaustivenessComputer, IntegerLiteralAndOperatorApproximationTransformer and the
// error-node diagnostic collector of compiler/fir/checkers (ErrorNodeDiagnosticCollectorComponent,
// coneDiagnosticToFirDiagnostic.kt) of kotlinc 2.4.21 (Kotlin project, Apache License 2.0), via
// crates/kestrel_resolve/src/body.
//
// Raw HIR is immutable and shared. Every executable body arena is resolved on a private deep
// copy (hir.Body.Clone), which becomes the FIR-equivalent resolved tree; the result, a
// ResolvedBody, is published once into the Phase store and never changes.
//
// As upstream (FirImplicitAwareBodyResolveTransformer), the IMPLICIT_TYPES phase resolves the
// bodies of declarations without explicit return type, file by file in parallel; a declaration
// of any file can be resolved on demand from any goroutine when its type is needed
// (ReturnType, ReturnTypeCalculatorWithJump), along its designation. No locks are held while
// resolving: racing computations of the same declaration publish, and the first published
// result wins. Recursion is detected per goroutine.
package body

import (
	"fmt"
	"slices"
	"sync"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// LocalSymbolKind tags a LocalSymbol.
type LocalSymbolKind uint8

const (
	LocalNone LocalSymbolKind = iota
	LocalCallable
	LocalClass
	LocalTypeParameter
)

// LocalSymbol is the symbol of a declaration created by body resolution (local declarations of
// a body arena; Kind LocalNone: not visited yet).
type LocalSymbol struct {
	Kind      LocalSymbolKind
	Callable  sema.CallableSymbol
	Class     sema.ClassSymbol
	TypeParam sema.TypeParamId
}

func callableLocal(c sema.CallableSymbol) LocalSymbol {
	return LocalSymbol{Kind: LocalCallable, Callable: c}
}
func classLocal(c sema.ClassSymbol) LocalSymbol { return LocalSymbol{Kind: LocalClass, Class: c} }

// TypeRefError is an error type ref created by resolution (FirErrorTypeRef replacing a type ref).
type TypeRefError struct {
	TypeRef    sema.TypeRefId
	Diagnostic hir.ConeDiagnosticId
}

// ResolvedBody is a resolved body arena.
type ResolvedBody struct {
	Body sema.BodyId
	// DiagnosticRepeat is added to the Repeat of the arena's diagnostics: the argument arena of a
	// copy of an annotation call kotlinc resolves and reports again (the property copy of a
	// val/var parameter annotation).
	DiagnosticRepeat uint8
	// Arena is the resolved arena (raw nodes, replaced nodes and nodes created by resolution).
	Arena hir.Body
	// Root is the root expression after resolution (Code.Root or its replacement).
	Root sema.ExprId
	// DeclSymbols are the symbols of the local declarations of the arena, by DeclId index.
	DeclSymbols []LocalSymbol
	// ConeDiagnostics is the storage of the ConeDiagnosticIds of the arena (id = index + 1).
	ConeDiagnostics []ConeDiagnostic
	// Diagnostics are created directly (type resolution of the arena's type refs).
	Diagnostics   []resolver.Diagnostic
	TypeRefErrors []TypeRefError
	// SyntheticCallees are the calleeReferences of the synthetic calls of the arena (when, try,
	// ?:, !!, == and the fake calls of callable references outside call arguments), which have
	// no callee in HIR.
	SyntheticCallees map[sema.ExprId]hir.Reference
	// UnitCoercedBlocks are the blocks with FIR block.isUnitCoerced.
	UnitCoercedBlocks map[sema.ExprId]struct{}
	// AnnotationCall: in the argument arena of an annotation call of the file arena, the
	// resolved copy of the call (0: none).
	AnnotationCall sema.ExprId
}

// Cone is the ConeDiagnostic of an id.
func (b *ResolvedBody) Cone(id hir.ConeDiagnosticId) *ConeDiagnostic { return &b.ConeDiagnostics[id-1] }

// FileBodies are the resolved bodies of one file, by BodyId.
type FileBodies struct {
	bodies []atomic.Pointer[ResolvedBody]
	mu     sync.Mutex
	// unreachableCode are the sources of the dead elements found by UnreachableCodeChecker,
	// in recording order.
	unreachableCode []sema.Source
	cfa             CfaResults
	// checkerDiagnostics is the recorded output of the JVM checkers with the settings it is
	// valid for (checkers.CheckFileSettingsIndependent), shared by the consumers of the file.
	checkerDiagnostics atomic.Pointer[recordedCheckerDiagnostics]
	// stage is the file's progress in a pipelined body phase (RunPipelined); done is closed when
	// it reaches stageDone.
	stage atomic.Uint32
	done  chan struct{}
	// body: the pipelined phase resolves the file's bodies (not only its implicit types).
	body bool
	// failed: the file's resolution panicked in the pipelined phase (set before stageDone). Its
	// declarations may be unresolved, so its bodies are never released (TryEvict): a designated
	// resolution of it must still find them.
	failed bool
	// res is the residency of the file's bodies, pins the leases (evict.go).
	resMu sync.Mutex
	res   uint8
	pins  int
}

type recordedCheckerDiagnostics struct {
	ds       []resolver.Diagnostic
	extra    any
	validFor []string
}

// LocalCyclicTypeParameterBounds are the declared bounds of a local type parameter whose bounds
// had cycles (false: none).
func (p *Phase) LocalCyclicTypeParameterBounds(t sema.TypeParamId) ([]sema.TypeId, bool) {
	v, ok := p.localCyclicBounds.Load(t)
	if !ok {
		return nil, false
	}
	return v.([]sema.TypeId), true
}

// Phase is the body resolution phases over all sessions of a resolver: scope sessions and the
// store of resolved bodies (BodyPhase).
type Phase struct {
	R             *resolver.Resolver
	ScopeSessions []*memberscope.ScopeSession
	files         []*FileBodies // by FileId index
	// staticScopes is FirClass.staticScope per use-site session (staticScopeKey -> *staticScopeEntry).
	staticScopes sync.Map
	// localCyclicBounds are the declared bounds of local type parameters whose bounds had cycles
	// (sema.TypeParamId -> []sema.TypeId).
	localCyclicBounds sync.Map
	// superTypeStaticScopes are FirNestedClassifierScopeWithSubstitution of the static scope of
	// a generic super class, per session and supertype.
	superTypeStaticScopes sync.Map
	callSessions          []lazySession
	syntheticFunctions    []lazySynthetic
	implicit              implicitState
	// pipeline is the state of RunPipelined while it runs (nil otherwise).
	pipeline atomic.Pointer[pipelineState]
}

type lazySession struct {
	once sync.Once
	s    *calls.Session
}

type lazySynthetic struct {
	once sync.Once
	s    *SyntheticFunctions
}

// NewPhase creates the phase over a resolver whose header phases ran; scope sessions are those
// of the resolver (their implicit return types come from this phase, see Install).
func NewPhase(r *resolver.Resolver) *Phase {
	max := 0
	for _, s := range r.Sessions {
		for _, f := range s.Sources.Files {
			if n := f.Id.Idx() + 1; n > max {
				max = n
			}
		}
	}
	p := &Phase{R: r, files: make([]*FileBodies, max), callSessions: make([]lazySession, len(r.Sessions)), syntheticFunctions: make([]lazySynthetic, len(r.Sessions))}
	for _, s := range r.Sessions {
		p.ScopeSessions = append(p.ScopeSessions, r.ScopeSession(s.Id))
		for _, f := range s.Sources.Files {
			p.files[f.Id.Idx()] = &FileBodies{bodies: make([]atomic.Pointer[ResolvedBody], len(f.Bodies))}
		}
	}
	return p
}

// CallSession is the call resolution session (inference components) of a use-site session.
func (p *Phase) CallSession(s sema.SessionId) *calls.Session {
	l := &p.callSessions[s]
	l.once.Do(func() { l.s = calls.NewSession(p.R, p.ScopeSession(s)) })
	return l.s
}

// Synthetic is the synthetic functions of synthetic calls in bodies of a use-site session.
func (p *Phase) Synthetic(s sema.SessionId) *SyntheticFunctions {
	l := &p.syntheticFunctions[s]
	l.once.Do(func() { l.s = newSyntheticFunctions(s) })
	return l.s
}

func (p *Phase) ScopeSession(s sema.SessionId) *memberscope.ScopeSession { return p.ScopeSessions[s] }

func (p *Phase) fileBodies(file sema.FileId) *FileBodies {
	if f := p.files[file.Idx()]; f != nil {
		return f
	}
	panic(fmt.Sprintf("body: file %v is not part of the body phase", file))
}

// Resolved is the published resolution of a body (nil: none).
func (p *Phase) Resolved(file sema.FileId, body sema.BodyId) *ResolvedBody {
	r := p.fileBodies(file).bodies[body.Idx()].Load()
	checkResident(r, file, body)
	return r
}

// ResolvedAwait is Resolved for a reader of another file's bodies in a pipelined body phase
// (AwaitFile first).
func (p *Phase) ResolvedAwait(file sema.FileId, body sema.BodyId) *ResolvedBody {
	p.AwaitFile(file)
	return p.Resolved(file, body)
}

// Publish publishes a resolved body; returns the published one (a racing computation may have
// published first).
func (p *Phase) Publish(file sema.FileId, b *ResolvedBody) *ResolvedBody {
	cell := &p.fileBodies(file).bodies[b.Body.Idx()]
	b.freeze()
	if cell.CompareAndSwap(nil, b) {
		return b
	}
	published := cell.Load()
	// A producer holds a lease on the file (ResolveFile, ResolveDesignated): nothing is
	// released under it.
	checkResident(published, file, b.Body)
	return published
}

// FileResults are the published bodies of a file, in BodyId order.
func (p *Phase) FileResults(file sema.FileId) []*ResolvedBody {
	f := p.fileBodies(file)
	var out []*ResolvedBody
	for i := range f.bodies {
		if b := f.bodies[i].Load(); b != nil {
			checkResident(b, file, sema.BodyIdOf(i))
			out = append(out, b)
		}
	}
	return out
}

func (p *Phase) recordUnreachableCode(file sema.FileId, sources []sema.Source) {
	f := p.fileBodies(file)
	f.mu.Lock()
	f.unreachableCode = append(f.unreachableCode, sources...)
	f.mu.Unlock()
}

// UnreachableCode are the dead elements recorded for a file (duplicates possible).
func (p *Phase) UnreachableCode(file sema.FileId) []sema.Source {
	f := p.fileBodies(file)
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]sema.Source(nil), f.unreachableCode...)
}

// recordCfaDiagnostics records the diagnostics of a control-flow analysis unit of file (the
// first result of a unit wins).
func (p *Phase) recordCfaDiagnostics(file sema.FileId, unit CfaUnit, ds []resolver.Diagnostic) {
	f := p.fileBodies(file)
	f.mu.Lock()
	f.cfa.recordDiagnostics(unit, ds)
	f.mu.Unlock()
}

func (p *Phase) recordPropertyInitialization(file sema.FileId, owner InitializationOwner, facts PropertyInitialization) {
	f := p.fileBodies(file)
	f.mu.Lock()
	f.cfa.recordInitialization(owner, facts)
	f.mu.Unlock()
}

// CheckerDiagnostics is the recorded checker output of a file if it is valid for the settings
// key (false: none, or recorded for other settings). The slice is shared: callers copy it
// before changing it.
func (p *Phase) CheckerDiagnostics(file sema.FileId, settings string) ([]resolver.Diagnostic, bool) {
	if r := p.fileBodies(file).checkerDiagnostics.Load(); r != nil && slices.Contains(r.validFor, settings) {
		return r.ds, true
	}
	return nil, false
}

// RecordCheckerDiagnostics records the checker output of a file, valid for the settings keys
// validFor, with data of the recorder (extra); the first recording wins.
func (p *Phase) RecordCheckerDiagnostics(file sema.FileId, ds []resolver.Diagnostic, extra any, validFor ...string) {
	p.fileBodies(file).checkerDiagnostics.CompareAndSwap(nil, &recordedCheckerDiagnostics{ds, extra, validFor})
}

// CheckerRecord is the recorded checker output of a file whatever the settings, with the
// recorder's extra data (false: none). The slice is shared.
func (p *Phase) CheckerRecord(file sema.FileId) ([]resolver.Diagnostic, any, bool) {
	if r := p.fileBodies(file).checkerDiagnostics.Load(); r != nil {
		return r.ds, r.extra, true
	}
	return nil, nil, false
}

// CfaDiagnostics are the diagnostics of the control-flow analyses of a file.
func (p *Phase) CfaDiagnostics(file sema.FileId) []resolver.Diagnostic {
	f := p.fileBodies(file)
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.cfa.diagnostics()
}

// PropertyInitialization are the initialization facts of a class of file, or of its
// top-level properties (false when not analyzed).
func (p *Phase) PropertyInitialization(file sema.FileId, owner InitializationOwner) (PropertyInitialization, bool) {
	f := p.fileBodies(file)
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.cfa.initialization(owner)
}
