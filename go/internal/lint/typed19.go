package lint

// detekt rule CanBeNonNullable (see typed_util.go for the license).

import (
	"sort"

	sem "github.com/agatan/ktrs/go/internal/semantic"
	. "github.com/agatan/ktrs/go/internal/syntax"
)

func init() {
	typedSimple("CanBeNonNullable", func(ctx *FileContext, s sem.Semantic) {
		nonNullableProperties(ctx, s)
		nonNullableParameters(ctx, s)
	})
}

// variableOf is singleVariableAccessCall()?.symbol.
func variableOf(s sem.Semantic, n NodeID) (sem.SymbolHandle, bool) {
	c, ok := s.Call(n)
	if !ok || c.Kind() != sem.CallVariableAccess {
		return sem.SymbolHandle{}, false
	}
	return c.Info.Symbol, true
}

func nonNullableProperties(ctx *FileContext, s sem.Semantic) {
	t := ctx.Tree
	candidates := map[sem.SymbolHandle]NodeID{}
	for _, p := range ctx.Nodes(PROPERTY) {
		if (isLocal(t, p) || hasFqNameProperty(t, p)) && isNonNullableCandidate(t, s, p) {
			if d, ok := s.Declaration(p); ok {
				candidates[d.H] = p
			}
		}
	}
	for _, e := range ctx.Nodes(BINARY_EXPRESSION) {
		if operationToken(t, e) != EQ {
			continue
		}
		l := binaryLeft(t, e)
		if l == none {
			continue
		}
		assigned, ok := variableOf(s, l)
		if !ok {
			continue
		}
		if _, ok := candidates[assigned]; ok {
			if r := binaryRight(t, e); r != none && isNullableTypeExpr(t, s, r) {
				delete(candidates, assigned)
			}
		}
	}
	remaining := make([]NodeID, 0, len(candidates))
	for _, p := range candidates {
		remaining = append(remaining, p)
	}
	sortNodes(remaining)
	for _, p := range remaining {
		ctx.Report(p, "The nullable variable '"+nameOf(t, p)+"' can be made non-nullable.")
	}
}

// hasFqNameProperty is KtProperty.fqName != null.
func hasFqNameProperty(t *Tree, p NodeID) bool {
	for a := range ancestors(t, p) {
		switch t.Kind(a) {
		case CLASS_BODY, CLASS, OBJECT_DECLARATION, ENUM_ENTRY, KT_FILE:
		default:
			return false
		}
	}
	return true
}

func isNonNullableCandidate(t *Tree, s sem.Semantic, p NodeID) bool {
	excluded := isOpen(t, p) || isAbstract(t, p)
	if !excluded {
		for a := range ancestors(t, p) {
			if k := t.Kind(a); k == CLASS || k == ENUM_ENTRY {
				excluded = isInterface(t, a)
				break
			}
		}
	}
	if !isLocal(t, p) && excluded {
		return false
	}
	tr := typeReference(t, p)
	if tr == none {
		return false
	}
	if ty, ok := s.TypeReference(tr); !ok || !ty.IsMarkedNullable() {
		return false
	}
	if i := initializer(t, p); i != none && isNullableTypeExpr(t, s, i) {
		return false
	}
	if g := propertyAccessor(t, p, true); g != none && accessorReturnsNullable(t, s, g) {
		return false
	}
	if d := propertyDelegate(t, p); d != none && delegateReturnsNullable(s, d) {
		return false
	}
	if isLocal(t, p) || !isVar(t, p) || isPrivate(t, p) {
		return true
	}
	setter := propertyAccessor(t, p, false)
	return setter != none && isPrivate(t, setter)
}

func delegateReturnsNullable(s sem.Semantic, delegate NodeID) bool {
	for _, c := range s.PropertyDelegateCalls(delegate) {
		if c.Symbol().Info().Name != "getValue" {
			continue
		}
		ty, ok := c.Symbol().ReturnType()
		if !ok {
			return true
		}
		if ty.Kind().Tag == sem.TypeTypeParameter {
			return ty.CanBeNull()
		}
		return ty.IsMarkedNullable()
	}
	return true
}

func accessorReturnsNullable(t *Tree, s sem.Semantic, accessor NodeID) bool {
	if i := initializer(t, accessor); i != none {
		return isNullableExpression(t, s, i, true)
	}
	body := bodyExpression(t, accessor)
	if body == none {
		return false
	}
	for r := range descendantsOfKind(t, body, RETURN) {
		e := returnedExpression(t, r)
		if e == none || isNullableTypeExpr(t, s, e) {
			return true
		}
	}
	return false
}

// isNullableTypeExpr is isNullableType() of an expression.
func isNullableTypeExpr(t *Tree, s sem.Semantic, e NodeID) bool {
	if ty, ok := s.ExpressionType(e); ok && ty.Kind().Tag == sem.TypeTypeParameter {
		return ty.IsMarkedNullable()
	}
	return isNullableExpression(t, s, e, true)
}

type nullableParam struct {
	node                                                               NodeID
	isNullChecked, isNonNullChecked, isNonNullForced, nullCheckReturns bool
}

type nullableParams map[sem.SymbolHandle]*nullableParam

func nonNullableParameters(ctx *FileContext, s sem.Semantic) {
	t := ctx.Tree
	for _, function := range ctx.Nodes(FUN) {
		if isOverride(t, function) {
			continue
		}
		insideOverride := false
		for a := range ancestors(t, function) {
			if t.Kind(a) == FUN && isOverride(t, a) {
				insideOverride = true
				break
			}
		}
		if insideOverride {
			continue
		}
		params := nullableParams{}
		for _, p := range valueParameters(t, function) {
			r := typeReference(t, p)
			if r == none {
				continue
			}
			nullable := false
			for c := range children(t, r) {
				switch t.Kind(c) {
				case NULLABLE_TYPE, USER_TYPE, FUNCTION_TYPE, DYNAMIC_TYPE, INTERSECTION_TYPE:
					nullable = t.Kind(c) == NULLABLE_TYPE
				default:
					continue
				}
				break
			}
			if !nullable {
				continue
			}
			if d, ok := s.Declaration(p); ok {
				params[d.H] = &nullableParam{node: p}
			}
		}
		if len(params) == 0 {
			continue
		}
		validSingle := false
		if b := bodyBlockExpression(t, function); b != none {
			st := blockStatements(t, b)
			validSingle = len(st) == 1 && t.Kind(st[0]) != RETURN && t.Kind(st[0]) != DOT_QUALIFIED_EXPRESSION && t.Kind(st[0]) != CALL_EXPRESSION
		}
		for c := range children(t, function) {
			visitNullable(t, s, c, params)
		}
		found := make([]*nullableParam, 0, len(params))
		for _, p := range params {
			found = append(found, p)
		}
		sort.Slice(found, func(i, j int) bool { return found[i].node < found[j].node })
		for _, p := range found {
			onlyNonNullCheck := validSingle && p.isNonNullChecked && !p.isNullChecked
			if p.isNonNullForced || p.nullCheckReturns || onlyNonNullCheck {
				ctx.Report(p.node, "The nullable parameter '"+nameOf(t, p.node)+"' can be made non-nullable.")
			}
		}
	}
}

func (ps nullableParams) update(s sem.Semantic, e NodeID, f func(*nullableParam)) {
	if h, ok := variableOf(s, e); ok {
		if p, ok := ps[h]; ok {
			f(p)
		}
	}
}

func chainRoot(t *Tree, e NodeID) NodeID {
	for isQualifiedKind(t.Kind(e)) {
		r := receiverExpression(t, e)
		if r == none {
			break
		}
		e = r
	}
	return e
}

func isValidElseExpression(t *Tree, e NodeID) bool {
	return e != none && t.Kind(e) != IF && t.Kind(e) != WHEN
}

func nullableDescriptor(t *Tree, s sem.Semantic, left, right NodeID) (sem.SymbolHandle, bool) {
	for _, n := range []NodeID{left, right} {
		if n != none && t.Kind(n) == REFERENCE_EXPRESSION {
			return variableOf(s, n)
		}
	}
	return sem.SymbolHandle{}, false
}

func isNullableCheckOf(t *Tree, s sem.Semantic, holder NodeID) bool {
	tr := child(t, holder, TYPE_REFERENCE)
	if tr == none {
		return false
	}
	nullable := false
	if ty, ok := s.TypeReference(tr); ok {
		nullable = ty.IsMarkedNullable()
	}
	negated := false
	if t.Kind(holder) == IS_EXPRESSION {
		negated = operationToken(t, holder) == NOT_IS
	} else {
		negated = child(t, holder, NOT_IS) != none
	}
	return nullable != negated
}

func nonNullChecks(t *Tree, s sem.Semantic, e NodeID, parent Kind, ps nullableParams) []sem.SymbolHandle {
	if e == none {
		return nil
	}
	var out []sem.SymbolHandle
	switch t.Kind(e) {
	case BINARY_EXPRESSION:
		left, right := binaryLeft(t, e), binaryRight(t, e)
		if left != none {
			left = deparenthesize(t, left)
		}
		if right != none {
			right = deparenthesize(t, right)
		}
		if isNullCheck(t, e, true) {
			if h, ok := nullableDescriptor(t, s, left, right); ok {
				if p, ok := ps[h]; ok {
					p.isNullChecked = true
				}
			}
		} else if isNullCheck(t, e, false) && parent != OROR {
			if h, ok := nullableDescriptor(t, s, left, right); ok {
				out = append(out, h)
			}
		}
		op := operationToken(t, e)
		out = append(out, nonNullChecks(t, s, left, op, ps)...)
		out = append(out, nonNullChecks(t, s, right, op, ps)...)
	case IS_EXPRESSION:
		x := firstExpressionChild(t, e)
		if x == none {
			return out
		}
		h, ok := variableOf(s, x)
		if !ok {
			return out
		}
		if isNullableCheckOf(t, s, e) {
			if p, ok := ps[h]; ok {
				p.isNullChecked = true
			}
		} else {
			out = append(out, h)
		}
	}
	return out
}

func evaluateCheckStatement(t *Tree, s sem.Semantic, e, elseExpr NodeID, ps nullableParams) {
	withElse := isValidElseExpression(t, elseExpr)
	for _, h := range nonNullChecks(t, s, e, 0, ps) {
		if p, ok := ps[h]; ok {
			p.isNonNullChecked = true
			if withElse {
				p.isNullChecked = true
			}
		}
	}
}

func isFirstStatement(t *Tree, e NodeID) bool {
	b, ok := t.ParentOK(e)
	if !ok || t.Kind(b) != BLOCK {
		return false
	}
	st := blockStatements(t, b)
	return len(st) > 0 && st[0] == e
}

func visitNullable(t *Tree, s sem.Semantic, e NodeID, ps nullableParams) {
	switch k := t.Kind(e); {
	case k == FUN && isOverride(t, e):
		return
	case k == CALL_EXPRESSION:
		if c, ok := s.Call(e); ok && c.Kind() == sem.CallFunction {
			if n := c.Symbol().Info().Name; n == "requireNotNull" || n == "checkNotNull" {
				for _, a := range valueArguments(t, e) {
					if x := argumentExpression(t, a); x != none {
						ps.update(s, x, func(p *nullableParam) { p.isNonNullForced = true })
					}
				}
			}
		}
	case k == POSTFIX_EXPRESSION && operationToken(t, e) == EXCLEXCL:
		if b := unaryBase(t, e); b != none {
			ps.update(s, b, func(p *nullableParam) { p.isNonNullForced = true })
		}
	case k == SAFE_ACCESS_EXPRESSION:
		if r := receiverExpression(t, e); r != none {
			ps.update(s, r, func(p *nullableParam) { p.isNonNullChecked = true })
		}
	case k == DOT_QUALIFIED_EXPRESSION:
		forNullable := true
		if c, ok := s.Call(e); ok && c.Kind() == sem.CallFunction {
			if rt, ok := c.Symbol().ReceiverType(); ok {
				forNullable = rt.IsMarkedNullable()
			}
		}
		if forNullable {
			if r := receiverExpression(t, e); r != none {
				ps.update(s, chainRoot(t, r), func(p *nullableParam) { p.isNullChecked = true })
			}
		}
	case k == BINARY_EXPRESSION && operationToken(t, e) == ELVIS:
		if l := binaryLeft(t, e); l != none {
			ps.update(s, chainRoot(t, l), func(p *nullableParam) { p.isNullChecked = true })
		}
	case k == IF:
		condition := ifCondition(t, e)
		evaluateCheckStatement(t, s, condition, ifElse(t, e), ps)
		if isFirstStatement(t, e) {
			evaluateNullCheckReturnsUnit(t, s, condition, ifThen(t, e), ps)
		}
	case k == WHEN:
		visitNullableWhen(t, s, e, ps)
	}
	for c := range children(t, e) {
		visitNullable(t, s, c, ps)
	}
}

func evaluateNullCheckReturnsUnit(t *Tree, s sem.Semantic, condition, then NodeID, ps nullableParams) {
	if then != none && t.Kind(then) == BLOCK {
		st := blockStatements(t, then)
		then = none
		if len(st) > 0 {
			then = st[0]
		}
	}
	if then == none || t.Kind(then) != RETURN || returnedExpression(t, then) != none {
		return
	}
	if condition == none || t.Kind(condition) != BINARY_EXPRESSION || !isNullCheck(t, condition, true) {
		return
	}
	if h, ok := nullableDescriptor(t, s, binaryLeft(t, condition), binaryRight(t, condition)); ok {
		if p, ok := ps[h]; ok {
			p.nullCheckReturns = true
		}
	}
}

func visitNullableWhen(t *Tree, s sem.Semantic, e NodeID, ps nullableParams) {
	subject := none
	for c := range children(t, e) {
		if t.Kind(c) == LBRACE {
			break
		}
		if isExpression(t.Kind(c)) || t.Kind(c) == PROPERTY {
			subject = c
			break
		}
	}
	if subject != none && t.Kind(subject) == PROPERTY {
		subject = initializer(t, subject)
	}
	var subjectSymbols []sem.SymbolHandle
	if subject != none {
		for r, end := subject, t.SubtreeEnd(subject); r < end; r++ {
			if t.Kind(r) != REFERENCE_EXPRESSION {
				continue
			}
			h, ok := variableOf(s, r)
			if !ok {
				continue
			}
			if rt, ok := s.Symbol(h).ReturnType(); ok && !rt.IsMarkedNullable() {
				continue
			}
			subjectSymbols = append(subjectSymbols, h)
		}
	}
	entries := childrenOfKind(t, e, WHEN_ENTRY)
	elseExpr := none
	for _, n := range entries {
		if child(t, n, ELSE_KEYWORD) != none {
			elseExpr = firstExpressionChild(t, n)
			break
		}
	}
	var conditions []NodeID
	for _, n := range entries {
		for c := range children(t, n) {
			if k := t.Kind(c); k == WHEN_CONDITION_EXPRESSION || k == WHEN_CONDITION_IS_PATTERN || k == WHEN_CONDITION_IN_RANGE {
				conditions = append(conditions, c)
			}
		}
	}
	if len(subjectSymbols) == 0 {
		for _, c := range conditions {
			if t.Kind(c) == WHEN_CONDITION_EXPRESSION {
				evaluateCheckStatement(t, s, firstExpressionChild(t, c), elseExpr, ps)
			}
		}
		return
	}
	nullChecked, nonNullChecked := false, false
	for _, c := range conditions {
		switch t.Kind(c) {
		case WHEN_CONDITION_EXPRESSION:
			if x := firstExpressionChild(t, c); x != none && t.Str(x) == "null" {
				nullChecked = true
			}
		case WHEN_CONDITION_IS_PATTERN:
			if isNullableCheckOf(t, s, c) {
				nullChecked = true
			} else {
				nonNullChecked = true
			}
		}
	}
	if isValidElseExpression(t, elseExpr) {
		if nullChecked {
			nonNullChecked = true
		} else if nonNullChecked {
			nullChecked = true
		}
	}
	for _, h := range subjectSymbols {
		if p, ok := ps[h]; ok {
			p.isNullChecked = p.isNullChecked || nullChecked
			p.isNonNullChecked = p.isNonNullChecked || nonNullChecked
		}
	}
}
