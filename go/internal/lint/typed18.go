package lint

// detekt rule UnnecessaryFullyQualifiedName (see typed_util.go for the license).

import (
	"slices"
	"strings"

	sem "github.com/agatan/ktrs/go/internal/semantic"
	. "github.com/agatan/ktrs/go/internal/syntax"
)

type fqnResolvedKind int

const (
	fqnClass fqnResolvedKind = iota
	fqnConstructor
	fqnCallable
)

// fqnResolved is what a qualified name resolves to (for constructors: the class).
type fqnResolved struct {
	kind fqnResolvedKind
	s    sem.Symbol
}

// memberClassID is callableId.classId of a member callable in ClassId form.
func memberClassID(c sem.Symbol) (string, bool) {
	info := c.Info()
	x, ok := strings.CutSuffix(info.ID, info.Name)
	if !ok {
		return "", false
	}
	return strings.CutSuffix(x, ".")
}

func findClass(s sem.Semantic, fq string) (sem.Symbol, bool) {
	ty, ok := s.ClassType(fq)
	if !ok {
		return sem.Symbol{}, false
	}
	return ty.ClassSymbol()
}

func (r fqnResolved) ignoredCandidate() (string, bool) {
	x := r.s.FqName()
	if r.kind == fqnCallable {
		if class, ok := memberClassID(r.s); ok {
			x = strings.ReplaceAll(class, "/", ".")
		}
	}
	return x, x != ""
}

func (r fqnResolved) pkg() (string, bool) {
	id := r.s.Info().ID
	if r.kind == fqnCallable {
		if class, ok := memberClassID(r.s); ok {
			id = class
		}
	}
	i := strings.LastIndexByte(id, '/')
	if i < 0 {
		return "", false
	}
	return strings.ReplaceAll(id[:i], "/", "."), true
}

type unnecessaryFqn struct{ ignored []*JavaRegex }

func init() {
	register("UnnecessaryFullyQualifiedName", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &unnecessaryFqn{}
		var seen []string
		for _, g := range cfg.StringList("ignoredFullyQualifiedNames", nil) {
			if slices.Contains(seen, g) {
				continue
			}
			seen = append(seen, g)
			re, err := fullyQualifiedNameGlobRegex(meta, "ignoredFullyQualifiedNames", g)
			if err != nil {
				return nil, err
			}
			r.ignored = append(r.ignored, re)
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			var found []nodeMessage
			for n, end := RootNode+1, NodeID(t.Len()); n < end; n++ {
				k := t.Kind(n)
				if k != USER_TYPE && k != CLASS_LITERAL_EXPRESSION && k != DOT_QUALIFIED_EXPRESSION {
					continue
				}
				if isInImportPackageOrString(t, n) {
					continue
				}
				var f nodeMessage
				var ok bool
				switch k {
				case USER_TYPE:
					f, ok = r.userType(t, s, n)
				case CLASS_LITERAL_EXPRESSION:
					f, ok = r.classLiteral(t, s, n)
				default:
					f, ok = r.dotQualified(t, s, n)
				}
				if ok {
					found = append(found, f)
				}
			}
			for _, f := range found {
				ctx.Report(f.node, f.msg)
			}
		}), nil
	})
}

func (r *unnecessaryFqn) isIgnored(x fqnResolved) bool {
	c, ok := x.ignoredCandidate()
	if !ok {
		return false
	}
	for _, re := range r.ignored {
		if re.Matches(c) {
			return true
		}
	}
	return false
}

func (r *unnecessaryFqn) userType(t *Tree, s sem.Semantic, ty NodeID) (nodeMessage, bool) {
	if p, ok := t.ParentOK(ty); ok && t.Kind(p) == USER_TYPE && child(t, p, USER_TYPE) == ty {
		return nodeMessage{}, false
	}
	text := t.Str(ty)
	if !strings.Contains(text, ".") {
		return nodeMessage{}, false
	}
	fq, ok := userTypeFq(t, ty)
	if !ok {
		return nodeMessage{}, false
	}
	class, ok := findClass(s, fq)
	if !ok {
		return nodeMessage{}, false
	}
	res := fqnResolved{fqnClass, class}
	pkg, ok := res.pkg()
	if !ok || r.isIgnored(res) || !strings.HasPrefix(text, pkg) || hasNameCollision(t, s, ty, res) {
		return nodeMessage{}, false
	}
	qualified := text
	if i := strings.IndexByte(text, '<'); i >= 0 {
		qualified = text[:i]
	}
	return nodeMessage{ty, "Fully qualified class name '" + qualified + "' can be replaced with an import."}, true
}

func (r *unnecessaryFqn) classLiteral(t *Tree, s sem.Semantic, literal NodeID) (nodeMessage, bool) {
	receiver := firstExpressionChild(t, literal)
	if receiver == none {
		return nodeMessage{}, false
	}
	text := t.Str(receiver)
	if !strings.Contains(text, ".") {
		return nodeMessage{}, false
	}
	ty, ok := s.ExpressionType(literal)
	if !ok {
		return nodeMessage{}, false
	}
	arg, ok := ty.Argument(0)
	if !ok {
		return nodeMessage{}, false
	}
	class, ok := arg.ClassSymbol()
	if !ok {
		return nodeMessage{}, false
	}
	res := fqnResolved{fqnClass, class}
	pkg, ok := res.pkg()
	if !ok || r.isIgnored(res) || !strings.HasPrefix(text, pkg+".") || hasNameCollision(t, s, literal, res) {
		return nodeMessage{}, false
	}
	return nodeMessage{receiver, "Fully qualified class reference '" + text + "' can be replaced with an import."}, true
}

func (r *unnecessaryFqn) dotQualified(t *Tree, s sem.Semantic, e NodeID) (nodeMessage, bool) {
	if p, ok := t.ParentOK(e); ok && t.Kind(p) == DOT_QUALIFIED_EXPRESSION && receiverExpression(t, p) == e {
		return nodeMessage{}, false
	}
	receiver, selector := receiverExpression(t, e), selectorExpression(t, e)
	if receiver == none || selector == none {
		return nodeMessage{}, false
	}
	receiverText := t.Str(receiver)
	selectorText := t.Str(selector)
	if t.Kind(selector) == CALL_EXPRESSION {
		if c := calleeExpression(t, selector); c != none {
			selectorText = t.Str(c)
		}
	}
	c, ok := s.Call(e)
	if !ok {
		return nodeMessage{}, false
	}
	symbol := c.Symbol()
	res := fqnResolved{fqnCallable, symbol}
	if symbol.Kind() == sem.KindConstructor {
		info := symbol.Info()
		if !info.HasContainingClass {
			return nodeMessage{}, false
		}
		class, ok := findClass(s, info.ContainingClass)
		if !ok {
			return nodeMessage{}, false
		}
		res = fqnResolved{fqnConstructor, class}
	}
	pkg, ok := res.pkg()
	if !ok || r.isIgnored(res) || !strings.HasPrefix(receiverText, pkg) {
		return nodeMessage{}, false
	}
	if l := leftmostReference(t, receiver); l != none {
		if x, ok := s.Reference(l); ok && x.Kind().IsVariable() {
			return nodeMessage{}, false
		}
	}
	classID, hasClassID := "", false
	if res.kind == fqnCallable {
		classID, hasClassID = memberClassID(res.s)
	}
	toCheck := res
	if hasClassID {
		if class, ok := findClass(s, strings.ReplaceAll(classID, "/", ".")); ok {
			toCheck = fqnResolved{fqnClass, class}
		}
	}
	if hasNameCollision(t, s, e, toCheck) {
		return nodeMessage{}, false
	}
	if hasClassID {
		return nodeMessage{receiver, "Fully qualified class reference '" + receiverText + "' can be replaced with an import."}, true
	}
	kind := "function call"
	if toCheck.kind == fqnConstructor {
		kind = "class reference"
	}
	return nodeMessage{e, "Fully qualified " + kind + " '" + receiverText + "." + selectorText + "' can be replaced with an import."}, true
}

func isInImportPackageOrString(t *Tree, n NodeID) bool {
	is := func(x NodeID) bool {
		k := t.Kind(x)
		return k == IMPORT_DIRECTIVE || k == PACKAGE_DIRECTIVE || k == STRING_TEMPLATE
	}
	if is(n) {
		return true
	}
	for a := range ancestors(t, n) {
		if is(a) {
			return true
		}
	}
	return false
}

// userTypeFq is the qualified name of a user type without type arguments.
func userTypeFq(t *Tree, ty NodeID) (string, bool) {
	r := child(t, ty, REFERENCE_EXPRESSION)
	if r == none {
		return "", false
	}
	i := child(t, r, IDENTIFIER)
	if i == none {
		return "", false
	}
	n := unquote(t.Str(i))
	if q := child(t, ty, USER_TYPE); q != none {
		outer, ok := userTypeFq(t, q)
		return outer + "." + n, ok
	}
	return n, true
}

func leftmostReference(t *Tree, e NodeID) NodeID {
	switch t.Kind(e) {
	case REFERENCE_EXPRESSION:
		return e
	case DOT_QUALIFIED_EXPRESSION:
		if r := receiverExpression(t, e); r != none {
			return leftmostReference(t, r)
		}
	}
	return none
}

func hasNameCollision(t *Tree, s sem.Semantic, element NodeID, res fqnResolved) bool {
	symbol := res.s
	nm := symbol.Info().Name
	if res.kind != fqnCallable && isShadowedByTypeParameter(t, element, nm) {
		return true
	}
	for _, h := range visibleSymbols(t, s, element, nm) {
		if h != symbol.H {
			return true
		}
	}
	if res.kind == fqnCallable {
		return false
	}
	info := symbol.Info()
	outer, has := info.ContainingClass, info.HasContainingClass
	for has {
		class, ok := findClass(s, outer)
		if !ok {
			break
		}
		if hasNameCollision(t, s, element, fqnResolved{fqnClass, class}) {
			return true
		}
		ci := class.Info()
		outer, has = ci.ContainingClass, ci.HasContainingClass
	}
	return false
}

func isShadowedByTypeParameter(t *Tree, element NodeID, nm string) bool {
	for a := range ancestors(t, element) {
		l := child(t, a, TYPE_PARAMETER_LIST)
		if l == none {
			continue
		}
		for _, p := range childrenOfKind(t, l, TYPE_PARAMETER) {
			if n, ok := name(t, p); ok && n == nm {
				return true
			}
		}
	}
	return false
}

// visibleSymbols are the classifiers and callables named nm in the scope at element, except
// default imports.
func visibleSymbols(t *Tree, s sem.Semantic, element NodeID, nm string) []sem.SymbolHandle {
	var out []sem.SymbolHandle
	packageMembers := func(pkg string) {
		fq := nm
		if pkg != "" {
			fq = pkg + "." + nm
		}
		if c, ok := findClass(s, fq); ok && c.FqName() == fq {
			out = append(out, c.H)
		}
		for _, x := range s.TopLevelCallables(pkg, nm) {
			out = append(out, x.H)
		}
	}
	for d := range descendantsOfKind(t, RootNode, IMPORT_DIRECTIVE) {
		fq, ok := importedFqName(t, d)
		if !ok {
			continue
		}
		if child(t, d, MUL) != none {
			packageMembers(fq)
			continue
		}
		pkg, imported := "", fq
		if i := strings.LastIndexByte(fq, '.'); i >= 0 {
			pkg, imported = fq[:i], fq[i+1:]
		}
		visibleName := imported
		if a := child(t, d, IMPORT_ALIAS); a != none {
			if i := child(t, a, IDENTIFIER); i != none {
				visibleName = unquote(t.Str(i))
			}
		}
		if visibleName != nm {
			continue
		}
		if c, ok := findClass(s, fq); ok && c.FqName() == fq {
			out = append(out, c.H)
		}
		for _, x := range s.TopLevelCallables(pkg, imported) {
			out = append(out, x.H)
		}
	}
	packageMembers(packageName(t))
	inner := element
	for a := range ancestors(t, element) {
		switch t.Kind(a) {
		case CLASS, OBJECT_DECLARATION:
			if t.Kind(inner) == CLASS_BODY {
				if class, ok := s.Declaration(a); ok {
					out = classScope(class, nm, out)
				}
			}
		case BLOCK:
			for c := range children(t, a) {
				if c == inner {
					break
				}
				switch t.Kind(c) {
				case PROPERTY, FUN, CLASS, OBJECT_DECLARATION, TYPEALIAS:
					if n, ok := name(t, c); ok && n == nm {
						if d, ok := s.Declaration(c); ok {
							out = append(out, d.H)
						}
					}
				}
			}
		case FUN, SECONDARY_CONSTRUCTOR, PROPERTY_ACCESSOR, FUNCTION_LITERAL:
			for _, p := range valueParameters(t, a) {
				if n, ok := name(t, p); ok && n == nm {
					if d, ok := s.Declaration(p); ok {
						out = append(out, d.H)
					}
				}
			}
		}
		inner = a
	}
	return out
}

func classScope(class sem.Symbol, nm string, out []sem.SymbolHandle) []sem.SymbolHandle {
	named := func(x sem.Symbol) bool { return x.Info().Name == nm && x.Kind() != sem.KindConstructor }
	for _, x := range class.MemberScopeCallables() {
		if named(x) {
			out = append(out, x.H)
		}
	}
	classes := []sem.Symbol{class}
	var seen []sem.SymbolHandle
	for len(classes) > 0 {
		c := classes[len(classes)-1]
		classes = classes[:len(classes)-1]
		if slices.Contains(seen, c.H) {
			continue
		}
		seen = append(seen, c.H)
		for _, m := range c.DeclaredMembers() {
			if m.Kind().IsClassLike() && named(m) {
				out = append(out, m.H)
			}
			if m.Info().Modifiers.IsCompanion {
				for _, x := range m.MemberScopeCallables() {
					if named(x) {
						out = append(out, x.H)
					}
				}
				for _, x := range m.DeclaredMembers() {
					if x.Kind().IsClassLike() && named(x) {
						out = append(out, x.H)
					}
				}
			}
		}
		for _, st := range c.Supertypes() {
			if cs, ok := st.ClassSymbol(); ok {
				classes = append(classes, cs)
			}
		}
	}
	return out
}
