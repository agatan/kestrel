package body

// Control-flow analyses of the checker stage (ControlFlowAnalysisDiagnosticComponent.kt and the
// graph-reading part of FirMemberPropertiesChecker / FirTopLevelPropertiesChecker), run when a
// control flow graph is completed. The graphs live only while a file's bodies are resolved, so
// only their results are kept with the resolved bodies (CfaResults).
//
// The analyses themselves (crates/ktrs_resolve/src/body/cfa: local variable initialization,
// function return, tailrec, enum companion/entry initialization, property initialization) are
// ported in Phase 7 part 3c with the checkers that read their results. Until then the hooks keep
// the resolution-relevant behavior (no replayed bodies, nothing recorded): CfaDiagnostics and
// PropertyInitialization report no results, which the checkers treat as unknown (never as
// uninitialized).

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/dfa"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
)

// CfaAnalysis is what an analysis unit analyzes.
type CfaAnalysis uint8

const (
	// CfaLocalVariables: initialization of the local variables of a root graph
	// (FirPropertyInitializationAnalyzer).
	CfaLocalVariables CfaAnalysis = iota
	// CfaFunctionReturn: FirFunctionReturnChecker of one function.
	CfaFunctionReturn
	// CfaTailrec: FirTailrecFunctionChecker of one function.
	CfaTailrec
	// CfaEnumCompanion: FirEnumCompanionInEnumConstructorCallChecker of one class.
	CfaEnumCompanion
	// CfaEnumEntries: FirEnumEntryInitializationChecker of an enum class or of the object of one
	// entry.
	CfaEnumEntries
	// CfaProperties: initialization of the member properties of a class, or of the top-level
	// properties of a file.
	CfaProperties
)

// CfaUnit is an analysis of one declaration in one resolution phase: the unit diagnostics are
// recorded by.
type CfaUnit struct {
	// Owner is the declaration (HasOwner false: the file itself).
	Owner    dfa.DeclKey
	HasOwner bool
	Analysis CfaAnalysis
	// ImplicitPhase: analyzed by a resolver of the IMPLICIT_TYPES phase.
	ImplicitPhase bool
}

// InitializationOwner is the owner of initialized properties: a class, or the file (IsFile).
type InitializationOwner struct {
	Class  dfa.DeclKey
	IsFile bool
}

// DeadEndKind is reachedDeadEnd of checkMemberPropertyInitialization.
type DeadEndKind uint8

const (
	// NoDeadEnd: the initialization completes.
	NoDeadEnd DeadEndKind = iota
	// DeadEndEnter: the class is declared in dead code.
	DeadEndEnter
	// DeadEndAfter: the initializer of member After never completes.
	DeadEndAfter
)

// PropertyInitialization is what the initialization graph of a class or file says about its
// properties (the inputs of checkProperty: isDefinitelyAssigned and reachable).
type PropertyInitialization struct {
	// DefinitelyAssigned are the properties that are definitely assigned when the initialization
	// ends.
	DefinitelyAssigned []sema.DeclId
	DeadEnd            DeadEndKind
	After              sema.DeclId
}

// CfaResults are the results of the control-flow analyses of a file.
type CfaResults struct {
	byUnit map[CfaUnit][]resolver.Diagnostic
	units  []CfaUnit
	init   map[InitializationOwner]PropertyInitialization
}

// recordDiagnostics records the diagnostics of a unit; the first result of a unit wins.
func (r *CfaResults) recordDiagnostics(unit CfaUnit, ds []resolver.Diagnostic) {
	if len(ds) == 0 {
		return
	}
	if r.byUnit == nil {
		r.byUnit = map[CfaUnit][]resolver.Diagnostic{}
	}
	if _, ok := r.byUnit[unit]; !ok {
		r.byUnit[unit] = ds
		r.units = append(r.units, unit)
	}
}

func (r *CfaResults) recordInitialization(owner InitializationOwner, facts PropertyInitialization) {
	if r.init == nil {
		r.init = map[InitializationOwner]PropertyInitialization{}
	}
	if _, ok := r.init[owner]; !ok {
		r.init[owner] = facts
	}
}

// diagnostics are all recorded diagnostics, in recording order.
func (r *CfaResults) diagnostics() []resolver.Diagnostic {
	var out []resolver.Diagnostic
	for _, u := range r.units {
		out = append(out, r.byUnit[u]...)
	}
	return out
}

func (r *CfaResults) initialization(owner InitializationOwner) (PropertyInitialization, bool) {
	f, ok := r.init[owner]
	return f, ok
}

// cfaMarkT is CfaMark: positions in the per-root state, taken when a possible root is entered.
type cfaMarkT struct{ candidates, replayed int }

// CfaState is the state of the control-flow analyses of the file being resolved.
type CfaState struct {
	// implicitPhase: the resolver belongs to the IMPLICIT_TYPES phase.
	implicitPhase bool
	// replayed are published bodies resolved again to rebuild their graph nodes (none until the
	// analyses are ported).
	replayed []*ResolvedBody
}

func newCfaState(implicitPhase bool) *CfaState { return &CfaState{implicitPhase: implicitPhase} }

func (s *CfaState) replayedArena(body sema.BodyId) *hir.Body {
	for _, rb := range s.replayed {
		if rb.Body == body {
			return &rb.Arena
		}
	}
	return nil
}

func (s *CfaState) replayedSymbols(body sema.BodyId) ([]LocalSymbol, bool) {
	for _, rb := range s.replayed {
		if rb.Body == body {
			return rb.DeclSymbols, true
		}
	}
	return nil, false
}

// Resolution hooks (see the file comment).

func (b *Transformer) cfaMark() cfaMarkT {
	return cfaMarkT{replayed: len(b.Cfa.replayed)}
}
func (b *Transformer) cfaEnterLoop(dfa.ExprRef)                         {}
func (b *Transformer) cfaEnterAnonymousFunction(dfa.DeclKey) bool       { return false }
func (b *Transformer) cfaExitRepeatable()                               {}
func (b *Transformer) cfaEnterDoWhileLoop()                             {}
func (b *Transformer) cfaEnterDoWhileCondition()                        {}
func (b *Transformer) cfaExitDoWhileLoop()                              {}
func (b *Transformer) cfaDeclareLocal(sema.CallableSymbol)              {}
func (b *Transformer) cfaAccessInDoWhileCondition(sema.ExprId)          {}
func (b *Transformer) cfaDeclareUninitializedLocal(sema.CallableSymbol) {}
func (b *Transformer) cfaIsReplaying() bool                             { return false }
func (b *Transformer) cfaDiscard(cfaMarkT)                              {}
func (b *Transformer) cfaOpaqueDelegate(hir.DeclRef, hir.Code)          {}
func (b *Transformer) cfaInitializerNeedsReplay(hir.DeclRef, hir.Code) bool {
	return false
}

// cfaReplay resolves a published body again for the graph of its owner (unused until the
// analyses are ported: cfaInitializerNeedsReplay is false).
func (b *Transformer) cfaReplay(code hir.Code, f func(root sema.ExprId) sema.ExprId) (sema.TypeId, sema.ExprId) {
	return b.resolveCode(code, f)
}

func (b *Transformer) cfaFunctionCompleted(*dfa.Cfg, dfa.DeclKey, dfa.GraphId, bool, cfaMarkT) {}
func (b *Transformer) cfaPropertyCompleted(*dfa.Cfg, dfa.DeclKey, dfa.GraphId, bool, cfaMarkT) {}
func (b *Transformer) cfaClassCompleted(*dfa.Cfg, dfa.DeclKey, sema.ClassSymbol, dfa.CfgExitClassResult, cfaMarkT) {
}
func (b *Transformer) cfaFileCompleted(*dfa.Cfg, dfa.GraphId, bool) {}
