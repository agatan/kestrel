package lint

// detekt rules requiring type resolution, part 11 (see typed_util.go for the license).

import (
	"slices"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	typedSimple("UnnecessaryLet", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if !isCalling(s, call, "kotlin.let") {
				continue
			}
			lambda := none
			if las := lambdaArguments(t, call); len(las) > 0 {
				lambda = lambdaArgumentExpression(t, las[0])
			}
			count := 0
			if lambda != none {
				count = countLetReferences(t, s, lambda)
			}
			if count > 1 {
				continue
			}
			q, hasQ := t.ParentOK(call)
			hasQ = hasQ && isQualifiedKind(t.Kind(q))
			if hasQ && t.Kind(q) == SAFE_ACCESS_EXPRESSION {
				if lambda == none {
					continue
				}
				p, ok := t.ParentOK(q)
				receiverUsed := !((!ok || t.Kind(p) == BLOCK) && !isUsedAsExpression(t, s, q))
				if count == 0 && !receiverUsed {
					ctx.Report(call, "let expression can be replaced with a simple if")
				} else if count == 1 && canReplaceLet(t, lambda) {
					ctx.Report(call, "let expression can be omitted")
				}
				continue
			}
			inChains := false
			if hasQ {
				if p, ok := t.ParentOK(q); ok && isQualifiedKind(t.Kind(p)) {
					inChains = true
				}
				if r := receiverExpression(t, q); r != none && isQualifiedKind(t.Kind(r)) {
					inChains = true
				}
			}
			if count == 0 || (lambda != none && canReplaceLet(t, lambda)) || !inChains {
				ctx.Report(call, "let expression can be omitted")
			}
		}
	})

	typedSimple("NullCheckOnMutableProperty", func(ctx *FileContext, s sem.Semantic) {
		v := &nullCheckVisitor{t: ctx.Tree, s: s, mutable: map[string]bool{}, candidates: map[string][]NodeID{}}
		v.visit(RootNode)
		for _, f := range v.findings {
			ctx.Report(f.node, "Null-check is being called on mutable property '"+f.fq+"'.")
		}
	})

	register("UseDataClass", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowVars := cfg.Bool("allowVars", false)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
		classes:
			for _, n := range ctx.Nodes(CLASS) {
				if isInterface(t, n) {
					continue
				}
				for _, k := range []Kind{DATA_KEYWORD, ENUM_KEYWORD, ANNOTATION_KEYWORD, SEALED_KEYWORD, INLINE_KEYWORD, VALUE_KEYWORD, INNER_KEYWORD, EXPECT_KEYWORD, ABSTRACT_KEYWORD, OPEN_KEYWORD} {
					if hasModifier(t, n, k) {
						continue classes
					}
				}
				primary := primaryConstructor(t, n)
				decls := bodyDeclarations(t, n)
				allSecondaryPrivate := true
				for _, d := range decls {
					if t.Kind(d) == SECONDARY_CONSTRUCTOR && !isPrivate(t, d) {
						allSecondaryPrivate = false
					}
				}
				if (primary == none || isPrivate(t, primary)) && allSecondaryPrivate {
					continue
				}
				for _, e := range superTypeListEntries(t, n) {
					if containsText(t.Str(e), " by ") {
						continue classes
					}
					r := superTypeEntryTypeReference(t, e)
					if r == none {
						continue classes
					}
					refName, hasRef := "", false
					for u := range descendantsOfKind(t, r, USER_TYPE) {
						refName, hasRef = userTypeReferencedName(t, u)
						break
					}
					found := false
					for _, c := range ctx.Nodes(CLASS) {
						if parentKind(t, c) != KT_FILE || !isInterface(t, c) {
							continue
						}
						cn, cok := name(t, c)
						if cok == hasRef && cn == refName {
							found = true
							break
						}
					}
					if !found {
						continue classes
					}
				}
				var parameters []NodeID
				if primary != none {
					parameters = valueParameters(t, primary)
				}
				var properties []NodeID
				for _, d := range decls {
					if t.Kind(d) == PROPERTY {
						properties = append(properties, d)
					}
				}
				for _, p := range parameters {
					if !hasValOrVar(t, p) {
						continue classes
					}
				}
				if len(properties) == 0 && len(parameters) == 0 {
					continue
				}
				for _, p := range properties {
					if propertyDelegate(t, p) != none || propertyAccessor(t, p, true) != none {
						continue classes
					}
					if setter := propertyAccessor(t, p, false); setter != none && bodyExpression(t, setter) != none {
						continue classes
					}
				}
				if allowVars {
					for _, p := range append(slices.Clone(properties), parameters...) {
						if isVar(t, p) {
							continue classes
						}
					}
				}
				classType, hasClassType := sem.Type{}, false
				if d, ok := s.Declaration(n); ok {
					classType, hasClassType = d.ReturnType()
				}
				for _, f := range decls {
					if t.Kind(f) != FUN {
						continue
					}
					switch nameOf(t, f) {
					case "hashCode", "equals", "toString":
					case "copy":
						if !hasClassType {
							continue
						}
						d, ok := s.Declaration(f)
						if !ok {
							continue classes
						}
						rt, ok := d.ReturnType()
						vps := d.ValueParameters()
						if !ok || rt.H != classType.H || len(vps) != len(parameters) {
							continue classes
						}
						for i, a := range vps {
							r := typeReference(t, parameters[i])
							if r == none {
								continue classes
							}
							ty, ok := s.TypeReference(r)
							if !ok || a.Ty != ty.H {
								continue classes
							}
						}
					default:
						continue classes
					}
				}
				if i := nameIdentifier(t, n); i != none {
					nm, ok := name(t, n)
					if !ok {
						nm = "<no name provided>"
					}
					ctx.ReportRange(n, t.Start(i), t.End(i), "The class "+nm+" defines no functionality and only holds data. Consider converting it to a data class.")
				}
			}
		}), nil
	})
}

func containsText(s, sub string) bool {
	for i := 0; i+len(sub) <= len(s); i++ {
		if s[i:i+len(sub)] == sub {
			return true
		}
	}
	return false
}

func countLetReferences(t *Tree, s sem.Semantic, lambda NodeID) int {
	f := functionLiteral(t, lambda)
	if f == none {
		return 0
	}
	b := child(t, f, BLOCK)
	if b == none {
		return 0
	}
	var symbols []sem.SymbolHandle
	if ps := valueParameters(t, f); len(ps) > 0 {
		var entries []NodeID
		for e := range descendantsOfKind(t, ps[0], DESTRUCTURING_DECLARATION_ENTRY) {
			entries = append(entries, e)
		}
		if len(entries) == 0 {
			if d, ok := s.Declaration(ps[0]); ok {
				symbols = append(symbols, d.H)
			}
		}
		for _, e := range entries {
			if d, ok := s.Declaration(e); ok {
				symbols = append(symbols, d.H)
			}
		}
	} else if d, ok := s.Declaration(f); ok {
		if vps := d.ValueParameters(); len(vps) > 0 && vps[0].HasSymbol {
			symbols = append(symbols, vps[0].Symbol)
		}
	}
	n := 0
	for r := range descendantsOfKind(t, b, REFERENCE_EXPRESSION) {
		if x, ok := s.Reference(r); ok && slices.Contains(symbols, x.H) {
			n++
		}
	}
	return n
}

func canReplaceLet(t *Tree, lambda NodeID) bool {
	f := functionLiteral(t, lambda)
	if f == none {
		return false
	}
	b := child(t, f, BLOCK)
	if b == none {
		return false
	}
	st := blockStatements(t, b)
	if len(st) != 1 || !isQualifiedKind(t.Kind(st[0])) {
		return false
	}
	root := st[0]
	for isQualifiedKind(t.Kind(root)) {
		if root = receiverExpression(t, root); root == none {
			return false
		}
	}
	text := t.Str(root)
	if ps := valueParameters(t, f); len(ps) > 0 {
		if n, ok := name(t, ps[0]); ok && n == text {
			return true
		}
		for e := range descendantsOfKind(t, ps[0], DESTRUCTURING_DECLARATION_ENTRY) {
			if n, ok := name(t, e); ok && n == text {
				return true
			}
		}
		return false
	}
	return text == "it"
}

type nullCheckFinding struct {
	node NodeID
	fq   string
}

type nullCheckVisitor struct {
	t          *Tree
	s          sem.Semantic
	mutable    map[string]bool
	candidates map[string][]NodeID
	findings   []nullCheckFinding
}

func (v *nullCheckVisitor) nonNullChecks(n NodeID, out *[]NodeID) {
	t := v.t
	if t.Kind(n) != BINARY_EXPRESSION {
		return
	}
	if isNullCheck(t, n, false) {
		*out = append(*out, n)
		return
	}
	if l := binaryLeft(t, n); l != none {
		v.nonNullChecks(l, out)
	}
	if r := binaryRight(t, n); r != none {
		v.nonNullChecks(r, out)
	}
}

func (v *nullCheckVisitor) visit(node NodeID) {
	t, s := v.t, v.s
	var added []string
	if t.Kind(node) == IF {
		var checks []NodeID
		if c := ifCondition(t, node); c != none {
			v.nonNullChecks(c, &checks)
		}
		for _, check := range checks {
			reference := binaryLeft(t, check)
			if l := binaryLeft(t, check); l != none && t.Kind(l) == NULL {
				reference = binaryRight(t, check)
			}
			if reference == none || t.Kind(reference) != REFERENCE_EXPRESSION {
				continue
			}
			x, ok := s.Reference(reference)
			if !ok {
				continue
			}
			fq := x.FqName()
			if !x.Info().IsLocal && v.mutable[fq] {
				v.candidates[fq] = append(v.candidates[fq], node)
				added = append(added, fq)
			}
		}
	}
	for c := range children(t, node) {
		v.visit(c)
	}
	if t.Kind(node) == PRIMARY_CONSTRUCTOR {
		// Constructor parameters and their generated properties are distinct symbols.
		for a := range ancestors(t, node) {
			if t.Kind(a) != CLASS {
				continue
			}
			if class, ok := s.Declaration(a); ok {
				for _, m := range class.DeclaredMembers() {
					if !m.Info().Modifiers.IsVar {
						continue
					}
					if n, ok := m.DeclarationNode(); ok && t.Kind(n) == VALUE_PARAMETER && n != node && t.Contains(node, n) {
						v.mutable[m.FqName()] = true
					}
				}
			}
			break
		}
	}
	if t.Kind(node) == PROPERTY && (isVar(t, node) || propertyAccessor(t, node, true) != none) {
		if d, ok := s.Declaration(node); ok && !d.Info().IsLocal {
			v.mutable[d.FqName()] = true
		}
	}
	if t.Kind(node) == REFERENCE_EXPRESSION {
		if x, ok := s.Reference(node); ok && !x.Info().IsLocal {
			fq := x.FqName()
			isCheck := false
			if p, ok := t.ParentOK(node); ok && t.Kind(p) == BINARY_EXPRESSION && (isNullCheck(t, p, true) || isNullCheck(t, p, false)) {
				isCheck = true
			}
			if !isCheck {
				if cs := v.candidates[fq]; len(cs) > 0 {
					f := nullCheckFinding{cs[len(cs)-1], fq}
					if !slices.Contains(v.findings, f) {
						v.findings = append(v.findings, f)
					}
				}
			}
		}
	}
	for _, fq := range added {
		cs := v.candidates[fq]
		v.candidates[fq] = cs[:len(cs)-1]
	}
}
