package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/constructor_delegation and
// expression/conditions (kotlinc 2.4.21 FirConstructorDelegationIssuesChecker,
// FirLoopConditionChecker, FirLogicExpressionTypeChecker, FirWhenConditionChecker,
// FirCommaInWhenConditionChecker), with the isEffectivelyExpect/External helpers.

import (
	"math"
	"slices"
	"strconv"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

func statusFlagsOf(ctx *Context, d *DeclNode) (uint32, bool) {
	switch d.Symbol.Kind {
	case resolver.DeclClass:
		return ctx.R.ClassStatus(d.Symbol.Class).Flags, true
	case resolver.DeclCallable:
		s, ok := d.Symbol.Callable.Data().Status.Get()
		return s.Flags, ok
	}
	return 0, false
}

// isInsideRegularClassWith: a containing regular class has the status flag.
func isInsideRegularClassWith(ctx *Context, flag uint32) bool {
	for _, c := range ctx.ContainingDeclarations {
		if k, ok := c.Decl.Kind.(*hir.ClassDecl); ok && !k.IsAnonymousObject && c.Symbol.Kind == resolver.DeclClass && ctx.R.ClassStatus(c.Symbol.Class).Has(flag) {
			return true
		}
	}
	return false
}

// isEffectivelyExpect is FirMemberDeclaration.isEffectivelyExpect(containingClass).
func isEffectivelyExpect(ctx *Context, d *DeclNode) bool {
	f, ok := statusFlagsOf(ctx, d)
	return (ok && f&sema.StatusExpect != 0) || isInsideRegularClassWith(ctx, sema.StatusExpect)
}

// isEffectivelyExternal is FirMemberDeclaration.isEffectivelyExternal(containingClass).
func isEffectivelyExternal(ctx *Context, d *DeclNode) bool {
	f, ok := statusFlagsOf(ctx, d)
	return (ok && f&sema.StatusExternal != 0) || isInsideRegularClassWith(ctx, sema.StatusExternal)
}

type delegatingConstructor struct {
	decl      *hir.Decl
	data      *hir.ConstructorDecl
	symbol    sema.CallableSymbol
	hasCall   bool
	source    sema.Source
	isThis    bool
	erroneous bool
	delegated sema.CallableSymbol
}

func (c *delegatingConstructor) isRealPrimary() bool { return c.data.IsPrimary && !c.data.IsError }

// constructorDelegationIssuesChecker is FirConstructorDelegationIssuesChecker.
func constructorDelegationIssuesChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok || k.IsAnonymousObject {
		return
	}
	any := false
	for _, id := range k.Declarations {
		if c, ok := d.Arena.Decl(id).Kind.(*hir.ConstructorDecl); ok && (!c.IsPrimary || c.IsError) {
			any = true
		}
	}
	if !any || isEffectivelyExternal(ctx, d) {
		return
	}
	expect := isEffectivelyExpect(ctx, d)
	if d.Arena.IsFile() && ctx.Bodies.Phase() == nil {
		return
	}
	var constructors []delegatingConstructor
	for _, id := range k.Declarations {
		decl := d.Arena.Decl(id)
		data, ok := decl.Kind.(*hir.ConstructorDecl)
		if !ok {
			continue
		}
		s := ctx.SymbolOf(d.Arena, id)
		if s.Kind != resolver.DeclCallable {
			continue
		}
		c := delegatingConstructor{decl: decl, data: data, symbol: s.Callable}
		if data.DelegatedCall != nil {
			if root, ok := codeRoot(ctx, d.Arena, *data.DelegatedCall); ok {
				if call, ok := root.Expr.Kind.(*hir.DelegatedConstructorCall); ok {
					c.hasCall, c.source, c.isThis = true, root.Expr.Source, call.IsThis
					if call.Callee.Kind == hir.RefResolvedNamed && call.Callee.ResolvedSymbol.Kind == hir.SymCallable {
						c.delegated = call.Callee.ResolvedSymbol.Callable
					}
					switch call.Callee.Kind {
					case hir.RefConeError, hir.RefResolvedError:
						c.erroneous = true
					case hir.RefWithCandidate:
						c.erroneous = call.Callee.ConeDiagnostic != 0
					}
				}
			}
		}
		constructors = append(constructors, c)
	}
	bySymbol := func(s sema.CallableSymbol) int {
		if s == 0 {
			return -1
		}
		for i := range constructors {
			if constructors[i].symbol == s {
				return i
			}
		}
		return -1
	}
	cyclic := make([]bool, len(constructors))
	hasPrimary := false
	for start := range constructors {
		if constructors[start].isRealPrimary() {
			hasPrimary = true
			continue
		}
		visited := []int{start}
		it := start
		next := bySymbol(constructors[it].delegated)
		found := false
		for !constructors[it].isRealPrimary() {
			if next < 0 {
				break
			}
			if slices.Contains(visited, next) || cyclic[next] {
				found = true
				break
			}
			it = next
			next = bySymbol(constructors[it].delegated)
			visited = append(visited, it)
		}
		if found {
			for _, v := range visited {
				cyclic[v] = true
			}
		}
	}
	for i := range constructors {
		c := &constructors[i]
		if c.isRealPrimary() || cyclic[i] {
			continue
		}
		if hasPrimary {
			if !expect && !(c.hasCall && c.isThis) {
				at := c.decl.Source
				if c.hasCall {
					at = c.source
				}
				r.Report(at, "PRIMARY_CONSTRUCTOR_DELEGATION_CALL_EXPECTED")
			}
		} else if c.hasCall && c.erroneous && !c.source.IsReal() {
			if st, ok := c.symbol.Data().Status.Get(); !ok || !st.Has(sema.StatusExpect) {
				r.Report(c.decl.Source, "EXPLICIT_DELEGATION_CALL_REQUIRED")
			}
		}
	}
	for i := range constructors {
		if cyclic[i] && constructors[i].hasCall {
			r.Report(constructors[i].source, "CYCLIC_CONSTRUCTOR_DELEGATION_CALL")
		}
	}
}

func checkCondition(ctx *Context, condition ExprNode, r *Reporter) {
	if condition.Expr.Ty == 0 {
		return
	}
	t := fullyExpanded(ctx, condition.Expr.Ty).LowerBoundIfFlexible()
	boolean := ts.Standard().Boolean
	if t.IsError() || isSubtypeOf(ctx, t, boolean) {
		return
	}
	isHasNext := false
	if c, ok := condition.Expr.Kind.(*hir.Call); ok && c.Origin == hir.OriginOperator {
		if n, ok := calleeNameOfRef(&c.Callee); ok && n == "hasNext" {
			isHasNext = true
		}
	}
	if isHasNext {
		r.Report(condition.Expr.Source, "HAS_NEXT_FUNCTION_TYPE_MISMATCH", renderType(t))
		return
	}
	nullableBoolean := t.IsMarkedNullable() && t.Kind() == sema.KClass && t.ClassId() == boolean.ClassId()
	r.Report(condition.Expr.Source, "CONDITION_TYPE_MISMATCH", renderType(t), strconv.FormatBool(nullableBoolean))
}

func calleeNameOfRef(c *hir.Reference) (string, bool) {
	switch c.Kind {
	case hir.RefNamed, hir.RefConeError, hir.RefWithCandidate, hir.RefResolvedNamed:
		return c.Name.String(), true
	case hir.RefResolvedError:
		if c.ResolvedError != nil {
			return c.ResolvedError.Name.String(), true
		}
	}
	return "", false
}

// loopConditionChecker is FirLoopConditionChecker.
func loopConditionChecker(ctx *Context, e *ExprNode, r *Reporter) {
	switch k := e.Expr.Kind.(type) {
	case *hir.While:
		checkCondition(ctx, e.at(k.Condition), r)
	case *hir.DoWhile:
		checkCondition(ctx, e.at(k.Condition), r)
	}
}

// logicExpressionTypeChecker is FirLogicExpressionTypeChecker.
func logicExpressionTypeChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if k, ok := e.Expr.Kind.(*hir.BooleanOperator); ok {
		checkCondition(ctx, e.at(k.Left), r)
		checkCondition(ctx, e.at(k.Right), r)
	}
}

// commaInWhenConditionChecker is FirCommaInWhenConditionChecker.
func commaInWhenConditionChecker(ctx *Context, e *ExprNode, r *Reporter) {
	w, ok := e.Expr.Kind.(*hir.When)
	if !ok || w.SubjectVariable != 0 || e.Expr.Source.Src.IsNone() || ctx.Tree == nil {
		return
	}
	for _, b := range w.Branches {
		if _, isElse := e.Arena.Expr(b.Condition).Kind.(*hir.ElseIfTrue); isElse || b.Source.Src.IsNone() {
			continue
		}
		entry := syntax.NodeID(b.Source.Src)
		if ctx.Tree.Kind(entry) == syntax.WHEN_ENTRY {
			if _, ok := ctx.Tree.FindChild(entry, syntax.COMMA); ok {
				r.Report(b.Source, "COMMA_IN_WHEN_CONDITION_WITHOUT_ARGUMENT")
			}
		}
	}
}

type branchConstant struct {
	kind   uint8 // 1 literal, 2 enum entry, 3 object
	lit    hir.LiteralValueKind
	i      int64
	f      uint64
	s      string
	entry  sema.CallableSymbol
	object sema.ClassId
}

// whenConditionChecker is FirWhenConditionChecker (with duplicate branch conditions).
func whenConditionChecker(ctx *Context, e *ExprNode, r *Reporter) {
	w, ok := e.Expr.Kind.(*hir.When)
	if !ok {
		return
	}
	for _, b := range w.Branches {
		c := e.at(b.Condition)
		if _, isElse := c.Expr.Kind.(*hir.ElseIfTrue); isElse {
			continue
		}
		checkCondition(ctx, c, r)
	}
	if w.SubjectVariable == 0 {
		return
	}
	isWhenSubject := func(a ExprNode) bool {
		_, ok := unwrapSmartcastNode(a).Expr.Kind.(*hir.WhenSubject)
		return ok
	}
	type checkedType struct {
		t       sema.TypeId
		negated bool
	}
	checkedTypes := map[checkedType]bool{}
	checkedConstants := map[branchConstant]bool{}
	for _, b := range w.Branches {
		c := e.at(b.Condition)
		switch k := c.Expr.Kind.(type) {
		case *hir.Equality:
			if !isWhenSubject(e.at(k.Left)) {
				continue
			}
			target := unwrapSmartcastNode(e.at(k.Right))
			var v branchConstant
			switch tk := target.Expr.Kind.(type) {
			case *hir.Literal:
				v = branchConstant{kind: 1, lit: tk.Value.Kind, i: tk.Value.I, f: math.Float64bits(tk.Value.F), s: tk.Value.S}
			case *hir.QualifiedAccess, *hir.Call:
				entry := resolvedCallable(target)
				if entry == 0 || entry.Kind() != sema.CallableEnumEntry {
					continue
				}
				v = branchConstant{kind: 2, entry: entry}
			case *hir.ResolvedQualifierExpr:
				class := tk.Q.Symbol
				if class == 0 {
					continue
				}
				if kind, ok := ctx.R.ClassKind(class); !ok || kind != sema.KindObject {
					continue
				}
				v = branchConstant{kind: 3, object: class.ClassId()}
			default:
				continue
			}
			if checkedConstants[v] {
				r.Report(c.Expr.Source, "DUPLICATE_BRANCH_CONDITION_IN_WHEN")
			}
			checkedConstants[v] = true
		case *hir.TypeOperatorCall:
			if !isWhenSubject(e.at(k.Argument)) {
				continue
			}
			t := c.Arena.TypeRef(k.TypeRef).Ty
			if t == 0 || (k.Op != hir.OpIs && k.Op != hir.OpNotIs) {
				continue
			}
			key := checkedType{t, k.Op == hir.OpNotIs}
			if checkedTypes[key] {
				r.Report(c.Arena.TypeRef(k.TypeRef).Source, "DUPLICATE_BRANCH_CONDITION_IN_WHEN")
			}
			checkedTypes[key] = true
		}
	}
}
