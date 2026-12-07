package body

// Port of FirControlFlowStatementsResolveTransformer.kt and replaceReturnTypeIfNotExhaustive of
// BodyResolveUtils.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
// Programming Language contributors, Apache License 2.0). Modified: translated to Go.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func (b *Transformer) booleanMode() calls.Mode { return calls.WithExpectedType(b.Builtin().Boolean) }

// withExpectedTypeNullable is withExpectedType(coneType: ConeKotlinType?, lastStatementInBlock).
func withExpectedTypeNullable(t sema.TypeId, lastStatementInBlock bool) calls.Mode {
	if t == 0 {
		return calls.ContextDependent
	}
	m := calls.WithExpectedType(t)
	m.LastStatementInBlock = lastStatementInBlock
	return m
}

// transformWhileLoop is transformWhileLoop.
func (b *Transformer) transformWhileLoop(id sema.ExprId, _ calls.Mode) sema.ExprId {
	k := b.Kind(id).(*hir.While)
	condition, block := k.Condition, k.Block
	lp := dfa.LoopRef{Expr: b.Xref(id)}
	key := dfa.LoopKey{Body: b.BodyId, Expr: id}
	h := b.DfaHost()
	b.cfaEnterLoop(lp.Expr)
	b.DFA.EnterWhileLoop(h, lp, key, b.Xref(condition))
	c := b.TransformExpr(condition, b.booleanMode())
	value, known := b.booleanLiteralValue(c)
	b.DFA.ExitWhileLoopCondition(h, lp, b.Xref(c), value, known)
	blk := b.TransformExpr(block, calls.ContextIndependent)
	b.DFA.ExitWhileLoop(h, lp)
	b.cfaExitRepeatable()
	k = b.Kind(id).(*hir.While)
	k.Condition, k.Block = c, blk
	b.TransformAnnotationsOf(id)
	return id
}

// transformDoWhileLoop is transformDoWhileLoop: the block and the condition share a scope.
func (b *Transformer) transformDoWhileLoop(id sema.ExprId, _ calls.Mode) sema.ExprId {
	k := b.Kind(id).(*hir.DoWhile)
	condition, block := k.Condition, k.Block
	lp := dfa.LoopRef{Expr: b.Xref(id), IsDoWhile: true}
	key := dfa.LoopKey{Body: b.BodyId, Expr: id}
	b.forBlock(func() {
		h := b.DfaHost()
		b.cfaEnterLoop(lp.Expr)
		b.cfaEnterDoWhileLoop()
		b.DFA.EnterDoWhileLoop(h, lp, key, b.Xref(condition))
		b.transformBlockInCurrentScope(block, calls.ContextIndependent)
		b.DFA.EnterDoWhileLoopCondition(h, lp)
		b.cfaEnterDoWhileCondition()
		c := b.TransformExpr(condition, b.booleanMode())
		value, known := b.booleanLiteralValue(c)
		b.DFA.ExitDoWhileLoop(h, lp, b.Xref(c), value, known)
		b.cfaExitDoWhileLoop()
		b.cfaExitRepeatable()
		b.Kind(id).(*hir.DoWhile).Condition = c
	})
	b.TransformAnnotationsOf(id)
	return id
}

// transformWhenExpression is transformWhenExpression.
func (b *Transformer) transformWhenExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	if b.hasResolvedType(id) {
		return id
	}
	b.TransformAnnotationsOf(id)
	k := b.Kind(id).(*hir.When)
	subjectVariable, usedAsExpression := k.SubjectVariable, k.UsedAsExpression
	branches := append([]hir.WhenBranch(nil), k.Branches...)
	wr := b.Xref(id)
	b.DFA.EnterWhenExpression(b.DfaHost(), wr)
	run := func() {
		if subjectVariable != 0 {
			b.transformLocalDeclaration(subjectVariable, calls.ContextIndependent)
		}
		completionNeeded := false
		switch {
		case len(branches) == 0:
			b.SetTy(id, b.Builtin().Unit)
		case b.isOneBranch(branches) && mode.ForceFullCompletion() && mode.Kind != calls.ModeWithExpected:
			out := b.transformWhenBranches(id, branches, calls.ContextIndependent)
			t := b.ResolvedTypeOf(out[0].Result)
			b.Kind(id).(*hir.When).Branches = out
			b.SetTy(id, t)
		default:
			branchMode := calls.ContextDependent
			if mode.Kind == calls.ModeWithExpected && !mode.FromCast {
				branchMode = mode
				branchMode.ForceFullCompletion_ = false
				branchMode.HintForContextSensitiveResolution = 0
			}
			b.Kind(id).(*hir.When).Branches = b.transformWhenBranches(id, branches, branchMode)
			b.GenerateCalleeForWhenExpression(id, mode)
			completionNeeded = true
		}
		status := b.ComputeExhaustivenessStatus(id)
		isProperlyExhaustive := status.IsExhaustive()
		b.Kind(id).(*hir.When).Exhaustiveness = &status
		if completionNeeded {
			completionMode := calls.ContextIndependent
			if isProperlyExhaustive {
				completionMode = mode
			}
			b.CompleteCall(id, completionMode, false)
			if completionMode.ForceFullCompletion() {
				b.analyzeRemainingLambdaArguments(id)
			}
		}
		b.DFA.ExitWhenExpression(b.DfaHost(), wr, isProperlyExhaustive, mode.ForceFullCompletion())
		// replaceReturnTypeIfNotExhaustive
		if !isProperlyExhaustive && !usedAsExpression {
			b.SetTy(id, b.Builtin().Unit)
		}
	}
	if subjectVariable != 0 {
		b.forBlock(run)
	} else {
		run()
	}
	return id
}

// isOneBranch is isOneBranch.
func (b *Transformer) isOneBranch(branches []hir.WhenBranch) bool {
	switch {
	case len(branches) == 1:
		return true
	case len(branches) > 2:
		return false
	}
	last := branches[1]
	blk, ok := b.Kind(last.Result).(*hir.Block)
	emptyBlock := ok && len(blk.Statements) == 0
	_, isElse := b.Kind(last.Condition).(*hir.ElseIfTrue)
	return !last.Source.Src.IsNone() && isElse && emptyBlock
}

// transformWhenBranches is transformWhenBranch for each branch.
func (b *Transformer) transformWhenBranches(when sema.ExprId, branches []hir.WhenBranch, mode calls.Mode) []hir.WhenBranch {
	out := make([]hir.WhenBranch, len(branches))
	wr := b.Xref(when)
	for i, br := range branches {
		ref := dfa.BranchRef{When: wr, Index: uint32(i)}
		_, isElse := b.Kind(br.Condition).(*hir.ElseIfTrue)
		b.DFA.EnterWhenBranchCondition(b.DfaHost(), ref, isElse)
		condition := b.TransformExpr(br.Condition, b.booleanMode())
		b.DFA.ExitWhenBranchCondition(b.DfaHost(), ref, b.Xref(condition))
		result := b.TransformExpr(br.Result, mode)
		b.DFA.ExitWhenBranchResult(b.DfaHost(), ref)
		br.Condition, br.Result = condition, result
		out[i] = br
	}
	return out
}

// transformWhenSubjectExpression is transformWhenSubjectExpression.
func (b *Transformer) transformWhenSubjectExpression(id sema.ExprId, _ calls.Mode) sema.ExprId {
	k := b.Kind(id).(*hir.WhenSubject)
	var t sema.TypeId
	if k.Variable != 0 {
		if s := b.LocalSymbol(k.Variable); s.Kind == LocalCallable {
			t = b.ReturnTypeOf(s.Callable)
		}
	}
	if t == 0 {
		t = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "no when subject"})
	}
	b.SetTy(id, t)
	b.DFA.ExitWhenSubjectExpression(b.DfaHost(), b.Xref(id))
	return b.TransformExpressionUsingSmartcastInfo(id)
}

// transformTryExpression is transformTryExpression.
func (b *Transformer) transformTryExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	if b.hasResolvedType(id) {
		return id
	}
	b.TransformAnnotationsOf(id)
	k := b.Kind(id).(*hir.Try)
	block, finally := k.Block, k.Finally
	catches := append([]hir.Catch(nil), k.Catches...)
	tr := b.Xref(id)
	b.DFA.EnterTryExpression(b.DfaHost(), tr, uint32(len(catches)), finally != 0)
	blk := b.TransformExpr(block, calls.ContextDependent)
	b.DFA.ExitTryMainBlock(b.DfaHost())
	for i, c := range catches {
		cr := dfa.CatchRef{Try: tr, Index: uint32(i)}
		b.DFA.EnterCatchClause(b.DfaHost(), cr)
		catches[i] = b.transformCatch(c)
		b.DFA.ExitCatchClause(b.DfaHost(), cr)
	}
	k = b.Kind(id).(*hir.Try)
	k.Block, k.Catches = blk, catches
	b.GenerateCalleeForTryExpression(id, mode)
	b.CompleteCall(id, mode, false)
	if mode.ForceFullCompletion() {
		b.analyzeRemainingLambdaArguments(id)
	}
	if finally != 0 {
		b.DFA.EnterFinallyBlock(b.DfaHost())
		f := b.TransformExpr(finally, calls.ContextIndependent)
		b.DFA.ExitFinallyBlock(b.DfaHost())
		b.Kind(id).(*hir.Try).Finally = f
	}
	b.DFA.ExitTryExpression(b.DfaHost(), mode.ForceFullCompletion())
	return id
}

// transformCatch is transformCatch.
func (b *Transformer) transformCatch(c hir.Catch) hir.Catch {
	b.forBlock(func() {
		b.transformLocalDeclaration(c.Parameter, calls.ContextIndependent)
		c.Block = b.TransformExpr(c.Block, calls.ContextDependent)
	})
	return c
}

// transformLoopJump is transformJump for break/continue: type Nothing.
func (b *Transformer) transformLoopJump(id sema.ExprId, _ calls.Mode) sema.ExprId {
	var target dfa.JumpTarget
	hasTarget := false
	loopRef := func(l sema.ExprId) dfa.LoopRef {
		_, isDoWhile := b.Kind(l).(*hir.DoWhile)
		return dfa.LoopRef{Expr: b.Xref(l), IsDoWhile: isDoWhile}
	}
	switch k := b.Kind(id).(type) {
	case *hir.Break:
		if k.Target.Kind == hir.LoopTargetLoop {
			target, hasTarget = dfa.JumpTarget{Kind: dfa.JumpBreak, Loop: loopRef(k.Target.Loop)}, true
		}
	case *hir.Continue:
		if k.Target.Kind == hir.LoopTargetLoop {
			target, hasTarget = dfa.JumpTarget{Kind: dfa.JumpContinue, Loop: loopRef(k.Target.Loop)}, true
		}
	}
	if hasTarget {
		b.DFA.EnterJump(target)
		b.DFA.ExitJump(b.DfaHost(), b.Xref(id), target)
	}
	b.TransformAnnotationsOf(id)
	b.SetTy(id, b.Builtin().Nothing)
	return id
}

// transformReturnExpression is transformReturnExpression.
func (b *Transformer) transformReturnExpression(id sema.ExprId, _ calls.Mode) sema.ExprId {
	k := b.Kind(id).(*hir.Return)
	target, result := k.Target, k.Result
	mode := calls.ContextIndependent
	var jump dfa.JumpTarget
	switch target.Kind {
	case hir.ReturnAnonymousFunction:
		if _, dependent := b.Ctx.AnonymousFunctionsAnalyzedInDependentContext[b.DeclRefKey(target.Function)]; dependent {
			mode = calls.ContextDependent
		} else if t, ok := b.declaredReturnTypeOfTarget(target.Function); ok {
			mode = calls.WithExpectedType(t)
		}
		jump = dfa.JumpTarget{Kind: dfa.JumpReturn, Function: b.DeclRefKey(target.Function), IsAnonymous: true}
	case hir.ReturnFunction:
		if t, ok := b.declaredReturnTypeOfTarget(target.Function); ok {
			mode = calls.WithExpectedType(t)
		}
		jump = dfa.JumpTarget{Kind: dfa.JumpReturn, Function: b.DeclRefKey(target.Function)}
	default:
		// A return to an error target is still a jump: the code after it is dead (no edge leaves
		// the node).
		jump = dfa.JumpTarget{Kind: dfa.JumpError}
	}
	b.DFA.EnterJump(jump)
	b.TransformAnnotationsOf(id)
	r := b.TransformExpr(result, mode)
	b.Kind(id).(*hir.Return).Result = r
	b.DFA.ExitJump(b.DfaHost(), b.Xref(id), jump)
	b.SetTy(id, b.Builtin().Nothing)
	return id
}

// declaredReturnTypeOfTarget is labeledElement.returnTypeRef when resolved.
func (b *Transformer) declaredReturnTypeOfTarget(r hir.DeclRef) (sema.TypeId, bool) {
	if !r.IsFile {
		if f, ok := b.Arena.Decl(r.Id).Kind.(*hir.AnonymousFunctionDecl); ok {
			if t := b.Arena.TypeRef(f.ReturnType).Ty; t != 0 {
				return t, true
			}
		}
	}
	s := b.DeclRefSymbol(r)
	if s.Kind != LocalCallable {
		return 0, false
	}
	// Explicit return types of local functions/lambdas are resolved with their symbol; an
	// implicit one is not known while its body is being resolved.
	return s.Callable.Data().ReturnType.Get()
}

// transformThrowExpression is transformThrowExpression.
func (b *Transformer) transformThrowExpression(id sema.ExprId, _ calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	throwable := sema.ClassType(sema.StandardClassIDs().Throwable, nil, false)
	e := b.TransformExpr(b.Kind(id).(*hir.Throw).Exception, calls.WithExpectedType(throwable))
	b.Kind(id).(*hir.Throw).Exception = e
	b.DFA.ExitThrowExceptionNode(b.DfaHost(), b.Xref(id))
	b.SetTy(id, b.Builtin().Nothing)
	return id
}

// transformElvisExpression is transformElvisExpression.
func (b *Transformer) transformElvisExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	if b.hasResolvedType(id) {
		return id
	}
	b.TransformAnnotationsOf(id)
	if mode.Kind == calls.ModeWithExpected && !mode.ForceFullCompletion_ {
		mode = calls.ContextDependent
	}
	k := b.Kind(id).(*hir.Elvis)
	lhs, rhs := k.Lhs, k.Rhs
	er := b.Xref(id)
	b.DFA.EnterElvis(er, b.Xref(lhs))
	l := b.TransformExpr(lhs, b.computeResolutionModeForElvisLhs(mode))
	lr := b.Xref(l)
	b.DFA.ExitElvisLhs(b.DfaHost(), er, lr)
	lastStatement := mode.Kind == calls.ModeWithExpected && mode.LastStatementInBlock
	r := b.TransformExpr(rhs, withExpectedTypeNullable(mode.ExpectedType(), lastStatement))
	k = b.Kind(id).(*hir.Elvis)
	k.Lhs, k.Rhs = l, r
	b.GenerateCalleeForElvisExpression(id, mode)
	b.CompleteCall(id, mode, false)
	if mode.ForceFullCompletion() {
		b.analyzeRemainingLambdaArguments(id)
	}
	isLhsNotNull := false
	if t := b.Ty(r); t != 0 && ts.IsNothing(t) {
		isLhsNotNull = true
		lhsType := b.ResolvedTypeOf(l)
		b.SetTy(id, ts.ConvertToNonRawVersion(b.TC.MakeDefinitelyNotNullOrNotNull(lhsType, false)))
		// inferenceSession.updateExpressionReturnTypeWithCurrentSubstitutorInPCLA: the lhs type may
		// still contain type variables of the session.
		b.updateExpressionReturnTypeWithCurrentSubstitutorInPCLA(id, mode)
	}
	resultType := b.ResolvedTypeOf(id)
	if resultType.Kind() != sema.KTypeVariable && b.TC.CanBeNull(resultType, false) {
		rhsType := b.ResolvedTypeOf(r).RefinedTypeForDataFlowOrSelf()
		if !b.TC.CanBeNull(rhsType, false) {
			b.SetTy(id, b.TC.MakeDefinitelyNotNullOrNotNull(resultType, false))
		} else if rhsType.Kind() == sema.KFlexible && !b.TC.CanBeNull(rhsType.LowerBoundIfFlexible(), false) {
			// isFlexibleWithNotNullable: a ?: javaField keeps the flexibility of the rhs.
			b.SetTy(id, b.makeFlexibleTypeWithNotNullableLowerBound(resultType))
		}
	}
	b.DFA.ExitElvis(b.DfaHost(), er, lr, b.Xref(r), isLhsNotNull, mode.ForceFullCompletion())
	return id
}

// updateExpressionReturnTypeWithCurrentSubstitutorInPCLA is
// FirPCLAInferenceSession.updateExpressionReturnTypeWithCurrentSubstitutorInPCLA (no-op outside
// PCLA).
func (b *Transformer) updateExpressionReturnTypeWithCurrentSubstitutorInPCLA(id sema.ExprId, mode calls.Mode) {
	if b.InferenceSession == nil || b.InferenceSession.PCLA == nil {
		return
	}
	session := b.InferenceSession.PCLA
	t := b.ResolvedTypeOf(id)
	receiver := mode.Kind == calls.ModeReceiverResolution
	update := func(cs *inference.System) sema.TypeId {
		var binding []inference.VarType
		if receiver {
			if vt, ok := session.SemiFixCurrentResultIfTypeVariableAndReturnBinding(t, cs, false); ok {
				binding = append(binding, vt)
			}
		}
		return ts.SubstituteOrSelf(cs.BuildCurrentSubstitutorWith(binding), b.TC, t)
	}
	var updated sema.TypeId
	if c := b.Calls.candidateOf(b.Xref(id)); c != nil {
		updated = update(c.System())
	} else {
		updated = update(session.CommonSystem())
	}
	b.SetTy(id, updated)
}

// makeFlexibleTypeWithNotNullableLowerBound is makeConeFlexibleTypeWithNotNullableLowerBound (of
// a type that can be null).
func (b *Transformer) makeFlexibleTypeWithNotNullableLowerBound(t sema.TypeId) sema.TypeId {
	switch t.Kind() {
	case sema.KDefinitelyNotNull:
		panic("body: definitely not-null elvis result type " + sema.RenderType(t) + " can be null")
	case sema.KFlexible:
		lower := t.LowerBoundIfFlexible()
		if !b.TC.CanBeNull(lower, false) {
			return t
		}
		return sema.FlexibleType(b.TC.MakeDefinitelyNotNullOrNotNull(lower, false), t.UpperBoundIfFlexible())
	case sema.KIntersection:
		return ts.IntersectionMapTypes(t, b.makeFlexibleTypeWithNotNullableLowerBound)
	}
	return sema.FlexibleType(b.TC.MakeDefinitelyNotNullOrNotNull(t, false), t)
}

// computeResolutionModeForElvisLhs is computeResolutionModeForElvisLhs.
func (b *Transformer) computeResolutionModeForElvisLhs(mode calls.Mode) calls.Mode {
	expected := mode.ExpectedType()
	lastStatement := mode.Kind == calls.ModeWithExpected && mode.LastStatementInBlock
	if lastStatement && expected != 0 && b.isUnitOrFlexibleUnit(expected) {
		if !b.Supports(ts.ElvisInferenceImprovementsIn21) {
			return withExpectedTypeNullable(expected, true)
		}
		return calls.ContextDependent
	}
	if expected != 0 {
		expected = b.TC.WithNullability(expected, true)
	}
	return withExpectedTypeNullable(expected, false)
}

// DeclRefKey is the DeclKey of a declaration reference.
func (b *Transformer) DeclRefKey(r hir.DeclRef) dfa.DeclKey {
	if r.IsFile {
		return dfa.DeclKey{Decl: r.Id}
	}
	return dfa.DeclKey{Body: b.BodyId, Decl: r.Id}
}
