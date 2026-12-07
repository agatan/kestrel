package lint

// detekt rule NoNameShadowing (see typed_util.go for the license).

import (
	"slices"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	register("NoNameShadowing", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		detekt1 := emulatesDetekt1(cfg)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			var found []nodeMessage
			if detekt1 {
				found = shadowingFindings1x(ctx, s)
			} else {
				found = shadowingFindings(ctx, s)
			}
			for _, f := range found {
				if t.Kind(f.node) == IDENTIFIER {
					owner, ok := t.ParentOK(f.node)
					if !ok {
						owner = f.node
					}
					ctx.ReportRange(owner, t.Start(f.node), t.End(f.node), f.msg)
				} else {
					ctx.Report(f.node, f.msg)
				}
			}
		}), nil
	})
}

const implicitItShadowed = "Name shadowed: implicit lambda parameter 'it'"

func shadowingFindings(ctx *FileContext, s sem.Semantic) []nodeMessage {
	t := ctx.Tree
	var found []nodeMessage
	for _, p := range ctx.Nodes(PROPERTY) {
		checkNameShadowing(t, s, p, p, &found)
	}
	for _, e := range ctx.Nodes(DESTRUCTURING_DECLARATION_ENTRY) {
		if p, ok := t.ParentOK(e); ok {
			checkNameShadowing(t, s, e, p, &found)
		}
	}
	for _, param := range ctx.Nodes(VALUE_PARAMETER) {
		start := none
		if l, ok := t.ParentOK(param); ok {
			if f, ok := t.ParentOK(l); ok {
				if lam, ok := t.ParentOK(f); ok && t.Kind(lam) == LAMBDA_EXPRESSION {
					start = lam
				}
			}
		}
		if start == none {
			for a := range ancestors(t, param) {
				if k := t.Kind(a); k == FUN || k == FUNCTION_LITERAL || k == PRIMARY_CONSTRUCTOR || k == SECONDARY_CONSTRUCTOR {
					start = a
					if k == PRIMARY_CONSTRUCTOR {
						start = none
						for c := range ancestors(t, param) {
							if t.Kind(c) == CLASS {
								start = c
								break
							}
						}
					}
					break
				}
			}
		}
		if start != none {
			checkNameShadowing(t, s, param, start, &found)
		}
	}
	for _, lambda := range ctx.Nodes(LAMBDA_EXPRESSION) {
		if !hasImplicitParameterReference(t, s, lambda, false) {
			continue
		}
		if p := strictParentOfKinds(t, lambda, LAMBDA_EXPRESSION); p != none && hasImplicitParameter(t, s, p) {
			found = append(found, nodeMessage{lambda, implicitItShadowed})
		}
	}
	return found
}

// shadowingFindings1x is detekt 1.23.8's NoNameShadowing (K1's NAME_SHADOWING).
func shadowingFindings1x(ctx *FileContext, s sem.Semantic) []nodeMessage {
	t := ctx.Tree
	var found []nodeMessage
	check := func(d NodeID) {
		id := nameIdentifier(t, d)
		if id == none {
			return
		}
		nm := t.Str(id)
		if nm != "_" && k1Shadows(t, s, d, nm) {
			found = append(found, nodeMessage{id, "Name shadowed: " + nm})
		}
	}
	for _, p := range ctx.Nodes(PROPERTY) {
		if isLocal(t, p) {
			check(p)
		}
	}
	for _, e := range ctx.Nodes(DESTRUCTURING_DECLARATION_ENTRY) {
		d, ok := t.ParentOK(e)
		if !ok {
			continue
		}
		h, ok := t.ParentOK(d)
		if !ok {
			continue
		}
		if t.Kind(h) == BLOCK || (t.Kind(h) == VALUE_PARAMETER && parentKind(t, h) == FOR) {
			check(e)
		}
	}
	for _, param := range ctx.Nodes(VALUE_PARAMETER) {
		p, ok := t.ParentOK(param)
		if ok && (t.Kind(p) == FOR || (t.Kind(p) == VALUE_PARAMETER_LIST && parentKind(t, p) == FUNCTION_LITERAL)) {
			check(param)
		}
	}
	for _, lambda := range ctx.Nodes(LAMBDA_EXPRESSION) {
		if !hasImplicitParameterReference(t, s, lambda, true) {
			continue
		}
		if p := strictParentOfKinds(t, lambda, LAMBDA_EXPRESSION); p != none && hasImplicitParameter(t, s, p) {
			found = append(found, nodeMessage{lambda, implicitItShadowed})
		}
	}
	return found
}

// parameterNames are the names a parameter declares (its own or its destructured entries').
func parameterNames(t *Tree, param NodeID) []string {
	if d := child(t, param, DESTRUCTURING_DECLARATION); d != none {
		return destructuredNames(t, d)
	}
	if n, ok := name(t, param); ok {
		return []string{n}
	}
	return nil
}

func destructuredNames(t *Tree, decl NodeID) []string {
	var out []string
	for _, e := range childrenOfKind(t, decl, DESTRUCTURING_DECLARATION_ENTRY) {
		if n, ok := name(t, e); ok {
			out = append(out, n)
		}
	}
	return out
}

// k1Shadows is K1's ExpressionTypingUtils.checkVariableShadowing.
func k1Shadows(t *Tree, s sem.Semantic, declaration NodeID, nm string) bool {
	inner := declaration
	for scope := range ancestors(t, declaration) {
		visible := false
		switch k := t.Kind(scope); {
		case k == BLOCK:
			for c := range children(t, scope) {
				if c == inner {
					break
				}
				switch t.Kind(c) {
				case PROPERTY:
					visible = visible || nameOf(t, c) == nm
				case DESTRUCTURING_DECLARATION:
					visible = visible || slices.Contains(destructuredNames(t, c), nm)
				}
			}
		case (k == FUN || k == FUNCTION_LITERAL || k == PROPERTY_ACCESSOR || k == SECONDARY_CONSTRUCTOR || k == CATCH) && t.Kind(inner) != VALUE_PARAMETER_LIST:
			var params []NodeID
			if l := childOfKinds(t, scope, VALUE_PARAMETER_LIST); l != none {
				params = childrenOfKind(t, l, VALUE_PARAMETER)
			}
			if k == FUNCTION_LITERAL && len(params) == 0 {
				if l, ok := t.ParentOK(scope); ok {
					visible = nm == "it" && hasImplicitParameter(t, s, l)
				}
			} else {
				for _, p := range params {
					visible = visible || slices.Contains(parameterNames(t, p), nm)
				}
			}
		case k == FOR && t.Kind(inner) == BODY:
			if p := child(t, scope, VALUE_PARAMETER); p != none {
				visible = slices.Contains(parameterNames(t, p), nm)
			}
		case k == WHEN && t.Kind(inner) == WHEN_ENTRY:
			if p := child(t, scope, PROPERTY); p != none {
				visible = nameOf(t, p) == nm
			}
		}
		if visible {
			return true
		}
		inner = scope
	}
	return false
}

func lambdaValueParameters(t *Tree, lambda NodeID) []NodeID {
	if f := functionLiteral(t, lambda); f != none {
		return valueParameters(t, f)
	}
	return nil
}

// hasImplicitParameter is KtLambdaExpression.hasImplicitParameter().
func hasImplicitParameter(t *Tree, s sem.Semantic, lambda NodeID) bool {
	if len(lambdaValueParameters(t, lambda)) > 0 {
		return false
	}
	f := functionLiteral(t, lambda)
	if f == none {
		return false
	}
	d, ok := s.Declaration(f)
	return ok && len(d.ValueParameters()) == 1
}

// hasImplicitParameterReference: a reference `it` in the lambda resolves to its implicit
// parameter (direct: only references whose strict parent lambda is the lambda, detekt 1.x).
func hasImplicitParameterReference(t *Tree, s sem.Semantic, lambda NodeID, direct bool) bool {
	if len(lambdaValueParameters(t, lambda)) > 0 {
		return false
	}
	f := functionLiteral(t, lambda)
	if f == none {
		return false
	}
	d, ok := s.Declaration(f)
	if !ok {
		return false
	}
	ps := d.ValueParameters()
	if len(ps) != 1 || !ps[0].HasSymbol {
		return false
	}
	for r := range descendantsOfKind(t, lambda, REFERENCE_EXPRESSION) {
		if t.Str(r) != "it" {
			continue
		}
		if direct && strictParentOfKinds(t, r, LAMBDA_EXPRESSION) != lambda {
			continue
		}
		if x, ok := s.Reference(r); ok && x.H == ps[0].Symbol {
			return true
		}
	}
	return false
}

// enclosingClassOrObject is getParentOfType<KtClassOrObject>(strict = false).
func enclosingClassOrObject(t *Tree, n NodeID) NodeID {
	check := func(x NodeID) (NodeID, bool) {
		switch t.Kind(x) {
		case CLASS, OBJECT_DECLARATION, ENUM_ENTRY:
			return x, true
		case OBJECT_LITERAL:
			if o := child(t, x, OBJECT_DECLARATION); o != none {
				return o, true
			}
			return x, true
		}
		return none, false
	}
	if x, ok := check(n); ok {
		return x
	}
	for a := range ancestors(t, n) {
		if x, ok := check(a); ok {
			return x
		}
	}
	return none
}

// accessibleClasses is KtDeclaration.accessibleClasses.
func accessibleClasses(t *Tree, declaration NodeID) []NodeID {
	var out []NodeID
	current := enclosingClassOrObject(t, declaration)
	if current != none && t.Kind(current) == CLASS {
		for current != none {
			out = append(out, current)
			if isInner(t, current) {
				current = containingClassOrObject(t, current)
			} else {
				current = none
			}
		}
		return out
	}
	if t.Kind(declaration) == OBJECT_DECLARATION {
		out = append(out, declaration)
	}
	for a := range ancestors(t, declaration) {
		if t.Kind(a) == OBJECT_DECLARATION {
			out = append(out, a)
		}
	}
	return out
}

func checkNameShadowing(t *Tree, s sem.Semantic, declaration, skipFrom NodeID, found *[]nodeMessage) {
	id := nameIdentifier(t, declaration)
	if id == none {
		return
	}
	nm := t.Str(id)
	if nm == "_" {
		return
	}
	accessible := accessibleClasses(t, declaration)
	hasName := func(ps []NodeID) bool {
		for _, p := range ps {
			if n, ok := name(t, p); ok && n == nm {
				return true
			}
		}
		return false
	}
	for parent := range ancestors(t, skipFrom) {
		container := enclosingClassOrObject(t, parent)
		isAccessible := (container == none && len(accessible) == 0) || (container != none && slices.Contains(accessible, container))
		if !isAccessible {
			continue
		}
		matched := false
		switch t.Kind(parent) {
		case CLASS:
			inInitializer := t.Kind(declaration) == CLASS_INITIALIZER
			sameClass := false
			for a := range ancestors(t, declaration) {
				if t.Kind(a) == CLASS_INITIALIZER {
					inInitializer = true
				}
			}
			for a := range ancestors(t, declaration) {
				if t.Kind(a) == CLASS {
					sameClass = a == parent
					break
				}
			}
			if inInitializer && sameClass {
				if pc := primaryConstructor(t, parent); pc != none {
					matched = hasName(valueParameters(t, pc))
				}
			}
		case FUN, FUNCTION_LITERAL, PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR:
			matched = hasName(valueParameters(t, parent))
		case LAMBDA_EXPRESSION:
			if ps := lambdaValueParameters(t, parent); len(ps) == 0 {
				matched = hasImplicitParameter(t, s, parent) && nm == "it"
			} else {
				matched = hasName(ps)
			}
		}
		if matched {
			*found = append(*found, nodeMessage{id, "Name shadowed: " + nm})
			return
		}
	}
}
