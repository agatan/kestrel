package lint

// detekt rule MissingUseCall (see typed_util.go for the license).

import (
	"slices"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	register("MissingUseCall", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignore := cfg.StringList("ignoreClass", []string{"java.io.ByteArrayInputStream", "java.io.ByteArrayOutputStream"})
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			v := &missingUseVisitor{t: t, s: s, ignore: ignore, traversed: map[NodeID]bool{}, used: map[sem.SymbolHandle]bool{}}
			v.visit(RootNode)
			for _, n := range v.findings {
				text := t.Str(n)
				for r := range descendantsOfKind(t, n, REFERENCE_EXPRESSION) {
					text = t.Str(r)
					break
				}
				ctx.Report(n, text+" doesn't call `use` to access the `Closeable`")
			}
		}), nil
	})
}

type missingUseVisitor struct {
	t         *Tree
	s         sem.Semantic
	ignore    []string
	traversed map[NodeID]bool
	used      map[sem.SymbolHandle]bool
	findings  []NodeID
}

func (v *missingUseVisitor) classIsCloseable(class sem.Symbol) bool {
	if slices.Contains(v.ignore, class.FqName()) {
		return false
	}
	for _, ty := range class.Supertypes() {
		if ty.IsSubtypeOf("java.io.Closeable") || ty.IsSubtypeOf("java.lang.AutoCloseable") {
			return true
		}
	}
	return false
}

func (v *missingUseVisitor) isCloseable(n NodeID) bool {
	var class sem.Symbol
	ok := false
	if v.t.Kind(n) == OBJECT_LITERAL {
		class, ok = v.s.Declaration(n)
	} else if c, has := v.s.Call(deparenthesize(v.t, n)); has && c.Kind() == sem.CallFunction {
		if rt, has := c.Symbol().ReturnType(); has {
			class, ok = rt.ClassSymbol()
		}
	}
	return ok && v.classIsCloseable(class)
}

func (v *missingUseVisitor) endsWithUse(n NodeID) bool {
	if r := receiverExpression(v.t, n); r != none {
		if c, ok := v.s.Call(r); ok {
			v.used[c.Info.Symbol] = true
		}
	}
	sel := selectorExpression(v.t, n)
	if sel == none {
		return false
	}
	c, ok := v.s.Call(sel)
	return ok && c.Kind() == sem.CallFunction && (c.FqName() == "kotlin.io.use" || c.FqName() == "kotlin.use")
}

func (v *missingUseVisitor) firstCallableReceiver(n NodeID) NodeID {
	t := v.t
	expression := receiverExpression(t, n)
	if expression == none {
		return none
	}
	if c, ok := v.s.Call(expression); !ok || c.Kind() != sem.CallFunction {
		return none
	}
	for isQualifiedKind(t.Kind(expression)) {
		c, ok := v.s.Call(n)
		if !ok || c.Kind() != sem.CallFunction {
			break
		}
		if expression = receiverExpression(t, expression); expression == none {
			return none
		}
	}
	return expression
}

func (v *missingUseVisitor) chainParent(n NodeID) (NodeID, bool) {
	t := v.t
	for {
		p, ok := t.ParentOK(n)
		if !ok {
			return n, true
		}
		switch {
		case isQualifiedKind(t.Kind(p)):
			n = p
		case t.Kind(p) == POSTFIX_EXPRESSION && operationToken(t, p) == EXCLEXCL:
			if n, ok = t.ParentOK(p); !ok {
				return 0, false
			}
		default:
			return n, true
		}
	}
}

func (v *missingUseVisitor) inIfReturningCloseable(n NodeID) bool {
	t := v.t
	afterParens := none
	for a := range ancestors(t, n) {
		if t.Kind(a) != PARENTHESIZED {
			afterParens = a
			break
		}
	}
	if afterParens == none {
		return false
	}
	container := none
	if k := t.Kind(afterParens); k == THEN || k == ELSE {
		container = afterParens
	} else if p, ok := t.ParentOK(afterParens); ok && (t.Kind(p) == THEN || t.Kind(p) == ELSE) {
		container = p
	}
	if container == none || parentKind(t, container) != IF {
		return false
	}
	expression := firstExpressionChild(t, container)
	if expression == none {
		return false
	}
	last := expression
	if t.Kind(expression) == BLOCK {
		st := blockStatements(t, expression)
		if len(st) == 0 {
			return false
		}
		last = st[len(st)-1]
	}
	return v.isCloseable(last)
}

func (v *missingUseVisitor) usedOnSameOrNextLine(n NodeID) bool {
	t := v.t
	parent := none
	for a := range ancestors(t, n) {
		if isQualifiedKind(t.Kind(a)) || t.Kind(a) == PROPERTY {
			parent = a
			break
		}
	}
	if parent == none {
		return false
	}
	if isQualifiedKind(t.Kind(parent)) {
		return v.endsWithUse(parent)
	}
	pn, hasName := name(t, parent)
	for sib, ok := t.NextSibling(parent); ok; sib, ok = t.NextSibling(sib) {
		x := sib
		if t.Kind(x) == PARENTHESIZED {
			for a := range ancestors(t, sib) {
				if t.Kind(a) != PARENTHESIZED {
					x = a
					break
				}
			}
		}
		if isQualifiedKind(t.Kind(x)) && v.endsWithUse(x) {
			if r := receiverExpression(t, x); r != none && hasName && t.Str(r) == pn {
				return true
			}
		}
	}
	return false
}

func (v *missingUseVisitor) parentFunctionReturnsCloseable(n NodeID) bool {
	t := v.t
	for a := range ancestors(t, n) {
		switch t.Kind(a) {
		case LAMBDA_EXPRESSION, CLASS_INITIALIZER, CLASS_BODY:
			return false
		case FUN:
			d, ok := v.s.Declaration(a)
			if !ok {
				return false
			}
			rt, ok := d.ReturnType()
			if !ok {
				return false
			}
			c, ok := rt.ClassSymbol()
			return ok && v.classIsCloseable(c)
		}
	}
	return false
}

func (v *missingUseVisitor) paramOfCloseable(n NodeID) bool {
	t := v.t
	p, ok := t.ParentOK(n)
	if !ok || t.Kind(p) != VALUE_ARGUMENT {
		return false
	}
	l, ok := t.ParentOK(p)
	if !ok {
		return false
	}
	c, ok := t.ParentOK(l)
	if !ok || t.Kind(c) != CALL_EXPRESSION {
		return false
	}
	ty, ok := v.s.ExpressionType(c)
	if !ok {
		return false
	}
	cs, ok := ty.ClassSymbol()
	return ok && v.classIsCloseable(cs)
}

func (v *missingUseVisitor) shouldReport(n NodeID) bool {
	t := v.t
	parent, ok := v.chainParent(n)
	if !ok {
		return false
	}
	if p, ok := t.ParentOK(parent); ok && t.Kind(p) == PROPERTY && parentKind(t, p) == CLASS_BODY {
		return false
	}
	var report bool
	switch {
	case isQualifiedKind(t.Kind(parent)):
		report = !v.endsWithUse(parent)
		if report {
			if r := v.firstCallableReceiver(parent); r != none {
				c, ok := v.s.Call(r)
				report = ok && c.Kind() == sem.CallFunction && v.used[c.Info.Symbol]
			}
		}
	case v.inIfReturningCloseable(n):
		report = !v.usedOnSameOrNextLine(n)
	case v.parentFunctionReturnsCloseable(n) || v.paramOfCloseable(n):
		report = false
	case t.Kind(parent) == PROPERTY:
		c, ok := t.FirstChild(parent)
		report = !ok || !v.traversed[c]
	default:
		report = true
	}
	v.traversed[parent] = true
	return report
}

func (v *missingUseVisitor) visit(n NodeID) {
	t := v.t
	for c := range children(t, n) {
		v.visit(c)
	}
	if k := t.Kind(n); (k == CALL_EXPRESSION || k == OBJECT_LITERAL) && v.isCloseable(n) && v.shouldReport(n) {
		v.findings = append(v.findings, n)
	}
}
