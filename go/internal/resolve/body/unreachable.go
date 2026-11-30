package body

// Port of UnreachableCodeChecker.kt (v2.3.21) from the Kotlin project (Copyright 2010-2026
// JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
// translated to Go.
//
// An extended ("extra") checker: kotlinc runs it only with -Wextra, the Analysis API (and so
// detekt) always. Its results are kept apart from the checker diagnostics.
//
// The control-flow graphs are not kept after body resolution, so the checker runs when the graph
// of a declaration of the file arena is completed and records the sources of its dead elements in
// the Phase. Elements nested in another unreachable element (collectInnerNodes) are dropped by
// source range when the diagnostics are rendered, where the syntax tree is known.

import (
	"github.com/agatan/ktrs/go/internal/resolve/dfa"
	"github.com/agatan/ktrs/go/internal/sema"
)

// nodeFir is CFGNode.fir for the kinds that can be reported (not AlwaysReachableNodeMarkers,
// except MustBeReachableNodeMarkers): an expression, or a declaration (isDecl).
func nodeFir(n *dfa.Node) (e dfa.ExprRef, d dfa.DeclKey, isDecl, ok bool) {
	switch n.Kind {
	case dfa.NLoopEnter, dfa.NLoopBlockEnter:
		return n.Loop.Expr, dfa.DeclKey{}, false, true
	case dfa.NTryExpressionEnter, dfa.NAnonymousFunctionCapture, dfa.NAnonymousFunctionExpression, dfa.NAnonymousObjectExpressionExit,
		dfa.NDelegateExpressionExit, dfa.NTypeOperatorCall, dfa.NComparisonExpression, dfa.NEqualityOperatorCall, dfa.NJump,
		dfa.NLiteralExpression, dfa.NCheckNotNullCall, dfa.NQualifiedAccess, dfa.NResolvedQualifier, dfa.NCallableReference,
		dfa.NGetClassCall, dfa.NDelegatedConstructorCall, dfa.NStringConcatenationCall, dfa.NThrowException, dfa.NVariableAssignment,
		dfa.NEnterSafeCall, dfa.NElvisRhsEnter, dfa.NWhenSubjectExpressionExit, dfa.NSmartCastExpressionExit, dfa.NFunctionCallEnter:
		return n.Expr, dfa.DeclKey{}, false, true
	case dfa.NLocalFunctionDeclaration, dfa.NEnterValueParameter, dfa.NExitValueParameter, dfa.NLocalClassExit, dfa.NAnonymousObjectEnter,
		dfa.NVariableDeclarationEnter, dfa.NVariableDeclarationExit:
		return 0, n.Decl, true, true
	}
	return 0, dfa.DeclKey{}, false, false
}

// isSkippedSource is skipNode by source: implicit returns of expression bodies, desugared for
// loops.
func isSkippedSource(s sema.Source) bool {
	return s.Src.IsNone() || s.IsDesugared(sema.DImplicitReturnFromExpressionBody) || s.IsDesugared(sema.DDesugaredForLoop)
}

// recordUnreachableCode is UnreachableCodeChecker.analyze on the completed graph of owner (zero:
// none) and its subgraphs, for declarations of the file arena (local declarations are subgraphs
// of those).
func (b *Transformer) recordUnreachableCode(cfg *dfa.Cfg, owner dfa.DeclKey, graph dfa.GraphId, hasGraph bool) {
	// A body resolved again for the initialization analysis was recorded the first time.
	if !hasGraph || owner.Body != 0 || b.cfaIsReplaying() {
		return
	}
	var dead []sema.Source
	for _, n := range cfg.AllNodes(graph) {
		kind := cfg.Kind(n)
		if !cfg.IsDead(n) || (kind.IsAlwaysReachable() && !kind.MustBeReachable()) {
			continue
		}
		e, d, isDecl, ok := nodeFir(kind)
		if !ok {
			continue
		}
		var source sema.Source
		if isDecl {
			source = dfa.HirDecl(b.File, d).Source
		} else if x := b.ExprOf(e); x != nil {
			source = x.Source
		} else {
			continue
		}
		if !isSkippedSource(source) {
			dead = append(dead, source)
		}
	}
	if len(dead) > 0 {
		b.Phase.recordUnreachableCode(b.File.Id, dead)
	}
}
