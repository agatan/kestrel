package body

// Traversal of resolved bodies (the reachable part of an arena: nodes replaced during
// resolution are skipped), via crates/kestrel_resolve/src/body/model.rs.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

// IsErrorReference reports whether a call's callee is an error reference (calleeReference.isError).
func IsErrorReference(r *hir.Reference) bool {
	switch r.Kind {
	case hir.RefResolvedError, hir.RefConeError:
		return true
	case hir.RefWithCandidate:
		return r.ConeDiagnostic != 0
	}
	return false
}

// ForEachChild calls f for every child expression of a node (in evaluation order where it
// matters).
func ForEachChild(kind hir.ExprKind, f func(sema.ExprId)) {
	args := func(a []hir.Argument) {
		for _, x := range a {
			f(x.Expr)
		}
	}
	opt := func(e sema.ExprId) {
		if e != 0 {
			f(e)
		}
	}
	switch k := kind.(type) {
	case *hir.StringConcatenation:
		for _, e := range k.Arguments {
			f(e)
		}
	case *hir.QualifiedAccess:
		opt(k.ExplicitReceiver)
		if a := k.Resolved; a != nil {
			for _, r := range []sema.ExprId{a.DispatchReceiver, a.ExtensionReceiver} {
				if r != 0 && r != k.ExplicitReceiver {
					f(r)
				}
			}
			for _, r := range a.ContextArguments {
				if r != k.ExplicitReceiver {
					f(r)
				}
			}
		}
	case *hir.Call:
		opt(k.ExplicitReceiver)
		if a := k.Resolved; a != nil && a.HasArgumentMapping {
			for _, m := range a.ArgumentMapping {
				f(m.Expr)
			}
			// buildArgumentListForErrorCall: the argument list of an error call keeps the
			// arguments mapped to no parameter (passed twice, too many).
			if IsErrorReference(&k.Callee) {
				for _, x := range k.Arguments {
					mapped := false
					for _, m := range a.ArgumentMapping {
						if m.Expr == x.Expr {
							mapped = true
							break
						}
					}
					if !mapped {
						f(x.Expr)
					}
				}
			}
		} else {
			args(k.Arguments)
		}
	case *hir.ComponentCall:
		f(k.Receiver)
	case *hir.Block:
		for _, s := range k.Statements {
			if !s.IsDecl {
				f(s.Expr)
			}
		}
	case *hir.When:
		for _, br := range k.Branches {
			f(br.Condition)
			f(br.Result)
		}
	case *hir.Try:
		f(k.Block)
		for _, c := range k.Catches {
			f(c.Block)
		}
		opt(k.Finally)
	case *hir.While:
		f(k.Condition)
		f(k.Block)
	case *hir.DoWhile:
		f(k.Condition)
		f(k.Block)
	case *hir.Return:
		f(k.Result)
	case *hir.Throw:
		f(k.Exception)
	case *hir.Assignment:
		f(k.LValue)
		f(k.RValue)
	case *hir.AugmentedAssignment:
		f(k.Lhs)
		f(k.Rhs)
	case *hir.IndexedAccessAugmentedAssignment:
		f(k.LhsGetCall)
		f(k.Rhs)
	case *hir.IncrementDecrement:
		f(k.Expression)
	case *hir.TypeOperatorCall:
		f(k.Argument)
	case *hir.Equality:
		f(k.Left)
		f(k.Right)
	case *hir.BooleanOperator:
		f(k.Left)
		f(k.Right)
	case *hir.Comparison:
		f(k.CompareToCall)
	case *hir.Elvis:
		f(k.Lhs)
		f(k.Rhs)
	case *hir.SafeCall:
		f(k.Receiver)
		f(k.Selector)
	case *hir.CheckNotNull:
		f(k.Argument)
	case *hir.CallableReference:
		opt(k.ExplicitReceiver)
		if k.HasErrorArguments {
			for _, e := range k.ErrorArguments {
				f(e)
			}
		}
	case *hir.GetClass:
		f(k.Argument)
	case *hir.ResolvedQualifierExpr:
		opt(k.Q.ExplicitParent)
	case *hir.CollectionLiteral:
		for _, e := range k.Elements {
			f(e)
		}
	case *hir.DelegatedConstructorCall:
		if a := k.Resolved; a != nil && a.HasArgumentMapping {
			for _, m := range a.ArgumentMapping {
				f(m.Expr)
			}
		} else {
			args(k.Arguments)
		}
	case *hir.MultiDelegatedConstructorCall:
		for _, e := range k.Calls {
			f(e)
		}
	case *hir.WrappedDelegate:
		f(k.Expression)
	case *hir.QualifiedErrorAccess:
		f(k.Receiver)
		f(k.Selector)
	case *hir.ErrorExpr:
		opt(k.Expression)
		// nonExpressionElement: a labeled loop (a statement in FIR).
		if k.HasNonExpression && !k.NonExpression.IsDecl {
			f(k.NonExpression.Expr)
		}
	case *hir.SmartCast:
		f(k.Original)
	case *hir.VarargArguments:
		for _, e := range k.Arguments {
			f(e)
		}
	case *hir.FunctionTypeConversion:
		f(k.Expression)
	case *hir.IntegerLiteralOperatorCall:
		f(k.Call)
	}
}

// Walk visits every expression reachable from root in a resolved arena, including local
// declarations (their initializers, bodies, members) and lambda/object bodies.
func Walk(arena *hir.Body, root sema.ExprId, f func(sema.ExprId)) {
	WalkWithDeclarations(arena, root, f, func(sema.DeclId) {})
}

// WalkWithDeclarations is Walk, also calling onDeclaration for every local declaration below
// root (members, parameters and accessors included).
func WalkWithDeclarations(arena *hir.Body, root sema.ExprId, f func(sema.ExprId), onDeclaration func(sema.DeclId)) {
	stack := []sema.ExprId{root}
	var decls []sema.DeclId
	push := func(c sema.ExprId) { stack = append(stack, c) }
	for len(stack) > 0 {
		e := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		f(e)
		expr := arena.Expr(e)
		stack = append(stack, arena.Annotations(e)...)
		switch k := expr.Kind.(type) {
		case *hir.Block:
			for _, s := range k.Statements {
				if s.IsDecl {
					decls = append(decls, s.Decl)
				} else {
					stack = append(stack, s.Expr)
				}
			}
		case *hir.AnonymousFunctionExpr:
			decls = append(decls, k.Decl)
		case *hir.AnonymousObjectExpr:
			decls = append(decls, k.Decl)
		case *hir.When:
			if k.SubjectVariable != 0 {
				decls = append(decls, k.SubjectVariable)
			}
			ForEachChild(k, push)
		case *hir.Try:
			for _, c := range k.Catches {
				decls = append(decls, c.Parameter)
			}
			ForEachChild(k, push)
		case *hir.ErrorExpr:
			// nonExpressionElement: also a declaration (a named function in expression position).
			if k.HasNonExpression && k.NonExpression.IsDecl {
				decls = append(decls, k.NonExpression.Decl)
			}
			ForEachChild(k, push)
		default:
			ForEachChild(k, push)
		}
		for len(decls) > 0 {
			d := decls[len(decls)-1]
			decls = decls[:len(decls)-1]
			onDeclaration(d)
			declCodes(arena.Decl(d), push, func(n sema.DeclId) { decls = append(decls, n) })
		}
	}
}

// declCodes are the code roots and nested declarations of a local declaration.
func declCodes(d *hir.Decl, code func(sema.ExprId), nested func(sema.DeclId)) {
	for _, a := range d.Annotations {
		code(a)
	}
	c := func(x *hir.Code) {
		if x != nil {
			code(x.Root)
		}
	}
	switch k := d.Kind.(type) {
	case *hir.ClassDecl:
		for _, m := range k.Declarations {
			nested(m)
		}
	case *hir.FunctionDecl:
		for _, p := range k.ValueParameters {
			nested(p)
		}
		for _, p := range k.ContextParameters {
			nested(p)
		}
		c(k.Body)
	case *hir.ConstructorDecl:
		for _, p := range k.ValueParameters {
			nested(p)
		}
		c(k.DelegatedCall)
		c(k.Body)
	case *hir.PropertyDecl:
		c(k.Initializer)
		c(k.Delegate)
		if k.Getter != 0 {
			nested(k.Getter)
		}
		if k.Setter != 0 {
			nested(k.Setter)
		}
	case *hir.AccessorDecl:
		c(k.Body)
	case *hir.ValueParameterDecl:
		c(k.DefaultValue)
	case *hir.AnonymousFunctionDecl:
		c(k.Body)
	case *hir.AnonymousInitializerDecl:
		c(k.Body)
	case *hir.EnumEntryDecl:
		c(k.Initializer)
	case *hir.BackingFieldDecl:
		c(k.Initializer)
	case *hir.FieldDecl:
		code(k.Initializer.Root)
	}
}
