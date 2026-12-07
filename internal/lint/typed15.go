package lint

// detekt rules requiring type resolution, part 15 (see typed_util.go for the license).

import (
	"regexp"
	"slices"
	"strings"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

var (
	kdocLinkRegexp = regexp.MustCompile(`\[([^\]]+)\](?:[^\[]|$)`)
	// Rust's \s is Unicode White_Space.
	kdocTagRegexp   = regexp.MustCompile(`(?m)^[\t\n\v\f\r\x{85}\p{Z}]*\*?[\t\n\v\f\r\x{85}\p{Z}]*@(see|throws|exception)[\t\n\v\f\r\x{85}\p{Z}]+([^\t\n\v\f\r\x{85}\p{Z}]+)`)
	importOperators = []string{"unaryPlus", "unaryMinus", "not", "inc", "dec", "plus", "minus", "times", "div", "mod", "rangeTo", "rangeUntil", "contains",
		"get", "set", "invoke", "plusAssign", "minusAssign", "timesAssign", "divAssign", "modAssign", "equals", "compareTo", "iterator",
		"getValue", "setValue", "provideDelegate"}
)

func init() {
	register("UnusedImport", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		additional := cfg.StringList("additionalOperatorSet", nil)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			names, staticNames, unresolved, fqNames, docs := map[string]bool{}, map[string]bool{}, map[string]bool{}, map[string]bool{}, map[string]bool{}
			for n, end := RootNode+1, NodeID(t.Len()); n < end; n++ {
				if t.Kind(n) == DOC_COMMENT {
					text := t.Str(n)
					for _, m := range kdocLinkRegexp.FindAllStringSubmatch(text, -1) {
						parts := strings.Split(m[1], ".")
						docs[parts[0]] = true
						docs[parts[len(parts)-1]] = true
					}
					for _, m := range kdocTagRegexp.FindAllStringSubmatch(text, -1) {
						docs[strings.Split(m[2], ".")[0]] = true
					}
				}
				isReference := t.Kind(n) == REFERENCE_EXPRESSION || (t.Kind(n) == OPERATION_REFERENCE && child(t, n, IDENTIFIER) != none)
				if !isReference || child(t, n, REFERENCE_EXPRESSION) != none {
					continue
				}
				inDirective := false
				for a := range ancestors(t, n) {
					if k := t.Kind(a); k == IMPORT_DIRECTIVE || k == PACKAGE_DIRECTIVE {
						inDirective = true
						break
					}
				}
				if inDirective {
					continue
				}
				text := strings.Trim(t.Str(n), "`")
				if p, ok := t.ParentOK(n); ok && t.Kind(p) == DOT_QUALIFIED_EXPRESSION && receiverExpression(t, p) == n {
					staticNames[text] = true
					continue
				}
				names[text] = true
				userType, hasUserType := t.ParentOK(n)
				hasUserType = hasUserType && t.Kind(userType) == USER_TYPE
				depth := 0
				var typeRef sem.Type
				hasTypeRef := false
				if hasUserType {
					for a := range ancestors(t, userType) {
						if t.Kind(a) != USER_TYPE {
							break
						}
						depth++
					}
					for a := range ancestors(t, userType) {
						if t.Kind(a) == TYPE_REFERENCE {
							typeRef, hasTypeRef = s.TypeReference(a)
							break
						}
					}
				}
				var found []string
				if depth > 0 {
					if hasTypeRef {
						if fq, ok := typeRef.FqName(); ok {
							parts := strings.Split(fq, ".")
							if len(parts) > depth {
								found = append(found, strings.Join(parts[:len(parts)-depth], "."))
							}
						}
					}
				} else if hasTypeRef {
					if alias, ok := typeRef.Abbreviation(); ok {
						r := alias.Render()
						if i := strings.IndexByte(r, '<'); i >= 0 {
							r = r[:i]
						}
						found = append(found, strings.TrimRight(r, "?!"))
					}
				}
				symbol, hasSymbol := s.Reference(n)
				if !hasSymbol && depth == 0 && hasTypeRef {
					symbol, hasSymbol = typeRef.ClassSymbol()
				}
				if hasSymbol {
					i := symbol.Info()
					if i.Modifiers.IsCompanion {
						if i.HasContainingClass {
							found = append(found, i.ContainingClass)
						}
					} else if !i.IsLocal && i.Kind != sem.KindConstructor {
						if i.HasContainingClass {
							found = append(found, i.ContainingClass+".Companion."+i.Name)
						}
						found = append(found, i.FqName)
					}
				}
				if len(found) == 0 {
					unresolved[text] = true
				}
				for _, f := range found {
					fqNames[f] = true
				}
			}
			pkg := packageName(t)
			for _, d := range ctx.Nodes(IMPORT_DIRECTIVE) {
				path := childOfKinds(t, d, DOT_QUALIFIED_EXPRESSION, REFERENCE_EXPRESSION)
				if path == none || child(t, d, MUL) != none {
					continue
				}
				parts := strings.Split(t.Str(path), ".")
				for i, p := range parts {
					parts[i] = strings.Trim(strings.TrimFunc(p, isUnicodeWhiteSpace), "`")
				}
				fq := strings.Join(parts, ".")
				alias, hasAlias := "", false
				if a := child(t, d, IMPORT_ALIAS); a != none {
					if i := child(t, a, IDENTIFIER); i != none {
						alias, hasAlias = strings.Trim(t.Str(i), "`"), true
					}
				}
				identifier := alias
				if !hasAlias {
					identifier = lastSegment(fq)
				}
				if slices.Contains(importOperators, identifier) || slices.Contains(additional, identifier) || isComponentN(identifier) {
					continue
				}
				fqPkg := ""
				if i := strings.LastIndexByte(fq, '.'); i >= 0 {
					fqPkg = fq[:i]
				}
				samePackage := !hasAlias && fqPkg == pkg
				used := (hasAlias && (names[alias] || docs[alias])) || docs[identifier] || staticNames[identifier] || fqNames[fq] || unresolved[identifier]
				if samePackage || !used {
					ctx.Report(d, "The import '"+fq+"' is unused.")
				}
			}
		}), nil
	})

	register("VarCouldBeVal", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignoreLateinit := cfg.Bool("ignoreLateinitVar", false)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			v := &assignmentVisitor{t: t, s: s, ignoreLateinit: ignoreLateinit, assignments: map[string][]NodeID{}, escapeCandidates: map[sem.SymbolHandle][]NodeID{}}
			// The detekt visitor handles a node after its children: postorder over non-token nodes.
			var visit func(n NodeID)
			visit = func(n NodeID) {
				for c := range children(t, n) {
					if !t.Kind(c).IsToken() {
						visit(c)
					}
				}
				v.visit(n)
			}
			visit(RootNode)
			for _, d := range v.candidates {
				if v.hasAssignments(d) {
					continue
				}
				nm, ok := name(t, d)
				if !ok {
					nm = "<no name provided>"
				}
				ctx.Report(d, "Variable '"+nm+"' could be val.")
			}
		}), nil
	})
}

type assignmentVisitor struct {
	t                *Tree
	s                sem.Semantic
	ignoreLateinit   bool
	candidates       []NodeID
	assignments      map[string][]NodeID
	escapeCandidates map[sem.SymbolHandle][]NodeID
}

func (v *assignmentVisitor) visit(n NodeID) {
	t := v.t
	switch t.Kind(n) {
	case FUN:
		if equalsToken(t, n) != none {
			if b := bodyExpression(t, n); b != none {
				v.evaluateReturn(b)
			}
		}
	case PROPERTY:
		if v.isDeclarationCandidate(n) && !slices.Contains(v.candidates, n) {
			v.candidates = append(v.candidates, n)
		}
		if init := initializer(t, n); init != none {
			if d, ok := v.s.Declaration(n); ok {
				v.evaluateAssignment(d.H, init)
			}
		}
	case PREFIX_EXPRESSION, POSTFIX_EXPRESSION:
		if op := operationToken(t, n); op == PLUSPLUS || op == MINUSMINUS {
			if b := unaryBase(t, n); b != none {
				v.visitAssignment(b)
			}
		}
	case BINARY_EXPRESSION:
		switch operationToken(t, n) {
		case EQ, PLUSEQ, MINUSEQ, MULTEQ, DIVEQ, PERCEQ:
			left := binaryLeft(t, n)
			if left != none {
				v.visitAssignment(left)
			}
			if right := binaryRight(t, n); left != none && t.Kind(left) == REFERENCE_EXPRESSION && right != none {
				if x, ok := v.s.Reference(left); ok {
					v.evaluateAssignment(x.H, right)
				}
			}
		}
	case RETURN:
		if r := returnedExpression(t, n); r != none {
			v.evaluateReturn(r)
		}
	}
}

func (v *assignmentVisitor) hasAssignments(d NodeID) bool {
	nm, ok := name(v.t, d)
	if !ok {
		nm = "<no name provided>"
	}
	as := v.assignments[nm]
	if len(as) == 0 {
		return false
	}
	symbol, ok := v.s.Declaration(d)
	if !ok {
		return false
	}
	for _, a := range as {
		if c, ok := v.s.Call(a); ok && c.Kind() == sem.CallVariableAccess && c.Symbol().H == symbol.H {
			return true
		}
	}
	return false
}

func (v *assignmentVisitor) visitAssignment(assigned NodeID) {
	t := v.t
	n := assigned
	if isQualifiedKind(t.Kind(assigned)) {
		n = selectorExpression(t, assigned)
	}
	if n == none {
		return
	}
	v.assignments[t.Str(n)] = append(v.assignments[t.Str(n)], assigned)
}

func (v *assignmentVisitor) lastBlockStatementOrThis(e NodeID) NodeID {
	if v.t.Kind(e) == BLOCK {
		if st := blockStatements(v.t, e); len(st) > 0 {
			return st[len(st)-1]
		}
	}
	return e
}

func (v *assignmentVisitor) escaping(root NodeID) []NodeID {
	var out []NodeID
	for d := range descendantsOfKind(v.t, root, PROPERTY) {
		if v.isEscapeCandidate(d) {
			out = append(out, d)
		}
	}
	return out
}

func (v *assignmentVisitor) evaluateAssignment(symbol sem.SymbolHandle, right NodeID) {
	t := v.t
	switch t.Kind(right) {
	case OBJECT_LITERAL:
		v.escapeCandidates[symbol] = v.escaping(right)
	case IF:
		for _, b := range []NodeID{ifThen(t, right), ifElse(t, right)} {
			if b != none {
				v.evaluateAssignment(symbol, b)
			}
		}
	case BLOCK:
		if last := v.lastBlockStatementOrThis(right); last != right {
			v.evaluateAssignment(symbol, last)
		}
	}
}

func (v *assignmentVisitor) removeCandidates(escaping []NodeID) {
	v.candidates = slices.DeleteFunc(v.candidates, func(c NodeID) bool { return slices.Contains(escaping, c) })
}

func (v *assignmentVisitor) evaluateReturn(returned NodeID) {
	t := v.t
	switch t.Kind(returned) {
	case OBJECT_LITERAL:
		v.removeCandidates(v.escaping(returned))
	case REFERENCE_EXPRESSION:
		if x, ok := v.s.Reference(returned); ok {
			if esc, ok := v.escapeCandidates[x.H]; ok {
				v.removeCandidates(slices.Clone(esc))
			}
		}
	case IF:
		for _, b := range []NodeID{ifThen(t, returned), ifElse(t, returned)} {
			if b != none {
				v.evaluateReturn(b)
			}
		}
	case BLOCK:
		if last := v.lastBlockStatementOrThis(returned); last != returned {
			v.evaluateReturn(last)
		}
	}
}

func (v *assignmentVisitor) objectLiteralOf(p NodeID) NodeID {
	t := v.t
	c := containingClassOrObject(t, p)
	if c == none || t.Kind(c) != OBJECT_DECLARATION || parentKind(t, c) != OBJECT_LITERAL {
		return none
	}
	return c
}

func (v *assignmentVisitor) isDeclarationCandidate(p NodeID) bool {
	t := v.t
	if !isVar(t, p) || isOverride(t, p) || (v.ignoreLateinit && hasModifier(t, p, LATEINIT_KEYWORD)) {
		return false
	}
	if isLocal(t, p) || isPrivate(t, p) {
		return true
	}
	o := v.objectLiteralOf(p)
	if o == none {
		return false
	}
	for a := range ancestors(t, o) {
		if isDeclaration(t.Kind(a)) && !isLocal(t, a) {
			return true
		}
	}
	return false
}

func (v *assignmentVisitor) isEscapeCandidate(p NodeID) bool {
	return !isPrivate(v.t, p) && v.objectLiteralOf(p) != none
}
