package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/unused_expression
// (FirUnusedExpressionChecker of kotlinc 2.4.21).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// unusedExpressionChecker is FirUnusedExpressionChecker.
func unusedExpressionChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if ctx.IsContractBody {
		return
	}
	v := unusedVisitor{ctx, r}
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		v.code(d.Arena, k.Body, false)
	case *hir.ConstructorDecl:
		v.code(d.Arena, k.Body, false)
	case *hir.AccessorDecl:
		v.code(d.Arena, k.Body, false)
	case *hir.AnonymousInitializerDecl:
		v.code(d.Arena, k.Body, false)
	case *hir.PropertyDecl:
		v.code(d.Arena, k.Initializer, true)
		v.code(d.Arena, k.Delegate, true)
	case *hir.BackingFieldDecl:
		v.code(d.Arena, k.Initializer, true)
	case *hir.FieldDecl:
		init := k.Initializer
		v.code(d.Arena, &init, true)
	}
}

type unusedVisitor struct {
	ctx *Context
	r   *Reporter
}

func (v unusedVisitor) code(a Arena, code *hir.Code, used bool) {
	if code == nil {
		return
	}
	if root, ok := codeRoot(v.ctx, a, *code); ok {
		v.expr(root.Arena, root.Id, used)
	}
}

func (v unusedVisitor) expr(a Arena, id sema.ExprId, used bool) {
	e := a.Expr(id)
	switch k := e.Kind.(type) {
	case *hir.AnnotationCall:
		return
	case *hir.Block:
		if e.Source.Kind == sema.SrcDesugared && e.Source.D.Base() == sema.DDesugaredIncrementOrDecrement {
			return
		}
		coerced := false
		if p := v.ctx.Bodies.Phase(); p != nil && !a.IsFile() {
			if rb := p.Resolved(v.ctx.File.Id, a.Body); rb != nil {
				_, coerced = rb.UnitCoercedBlocks[id]
			}
		}
		for i, s := range k.Statements {
			if !s.IsDecl {
				v.expr(a, s.Expr, used && !coerced && i+1 == len(k.Statements))
			}
		}
		return
	case *hir.When:
		if k.SubjectVariable != 0 {
			if p, ok := a.Decl(k.SubjectVariable).Kind.(*hir.PropertyDecl); ok {
				v.code(a, p.Initializer, true)
			}
		}
		branchUsed := used && (k.UsedAsExpression || (k.Exhaustiveness != nil && k.Exhaustiveness.IsExhaustive()))
		for _, b := range k.Branches {
			v.expr(a, b.Condition, true)
			result := a.Expr(b.Result)
			unitBlock := false
			if result.Source.IsDesugared(sema.DSingleExpressionBlock) {
				if blk, ok := result.Kind.(*hir.Block); ok && len(blk.Statements) == 1 && !blk.Statements[0].IsDecl {
					if q, ok := a.Expr(blk.Statements[0].Expr).Kind.(*hir.ResolvedQualifierExpr); ok && q.Q.ClassId == sema.StandardClassIDs().Unit {
						unitBlock = true
					}
				}
			}
			if !unitBlock {
				v.expr(a, b.Result, branchUsed)
			}
		}
		return
	case *hir.Try:
		v.expr(a, k.Block, used)
		for _, c := range k.Catches {
			v.expr(a, c.Block, used)
		}
		if k.Finally != 0 {
			v.expr(a, k.Finally, false)
		}
		return
	case *hir.While:
		v.expr(a, k.Condition, true)
		v.expr(a, k.Block, false)
		return
	case *hir.DoWhile:
		v.expr(a, k.Condition, true)
		v.expr(a, k.Block, false)
		return
	}
	if !used && !e.Source.Src.IsNone() && !hasSideEffect(v.ctx, a, id) {
		name := "UNUSED_EXPRESSION"
		if af, ok := e.Kind.(*hir.AnonymousFunctionExpr); ok {
			if f, ok := a.Decl(af.Decl).Kind.(*hir.AnonymousFunctionDecl); ok && f.IsLambda {
				name = "UNUSED_LAMBDA_EXPRESSION"
			}
		}
		v.r.Report(e.Source, name)
	}
	if af, ok := e.Kind.(*hir.AnonymousFunctionExpr); ok {
		if f, ok := a.Decl(af.Decl).Kind.(*hir.AnonymousFunctionDecl); ok {
			v.code(a, f.Body, f.IsLambda)
		}
		return
	}
	forEachChild(e.Kind, func(c sema.ExprId) { v.expr(a, c, true) })
}

func hasSideEffect(ctx *Context, a Arena, id sema.ExprId) bool {
	e := a.Expr(id)
	switch k := e.Kind.(type) {
	case *hir.Literal, *hir.ResolvedQualifierExpr, *hir.AnonymousFunctionExpr:
		return false
	case *hir.SmartCast:
		return hasSideEffect(ctx, a, k.Original)
	case *hir.CallableReference:
		receivers := []sema.ExprId{k.ExplicitReceiver}
		if k.Resolved != nil {
			receivers = append(receivers, k.Resolved.DispatchReceiver, k.Resolved.ExtensionReceiver)
		}
		for _, x := range receivers {
			if x == 0 {
				continue
			}
			if _, isStub := a.Expr(x).Kind.(*hir.Stub); isStub {
				continue
			}
			if hasSideEffect(ctx, a, x) {
				return true
			}
		}
		return false
	case *hir.StringConcatenation, *hir.GetClass:
		effects := false
		forEachChild(e.Kind, func(c sema.ExprId) { effects = effects || hasSideEffect(ctx, a, c) })
		return effects
	case *hir.QualifiedAccess:
		if e.Source.IsDesugared(sema.DReferenceInAtomicQualifiedAccess) {
			return true
		}
		switch k.Callee.Kind {
		case hir.RefThis, hir.RefBoundThis, hir.RefImplicitThis:
			return false
		}
		symbol := resolvedCallable(newExprNode(a, id))
		if symbol == 0 {
			return true
		}
		switch symbol.Kind() {
		case sema.CallableValueParameter:
			return false
		case sema.CallableLocalVariable:
			if a.IsFile() {
				return true
			}
			for i := range a.A.Decls {
				s := ctx.Bodies.LocalSymbol(a.Body, sema.DeclId(i+1))
				if s.Kind == resolver.DeclCallable && s.Callable == symbol {
					p, ok := a.A.Decls[i].Kind.(*hir.PropertyDecl)
					return ok && p.Delegate != nil
				}
			}
			return true
		}
		return true
	}
	return true
}
