package lint

// detekt rules requiring type resolution, part 7 (see typed_util.go for the license).

import (
	"regexp"
	"strings"

	sem "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

const (
	noConcreteMember       = "An abstract class without a concrete member can be refactored to an interface."
	sealedNoConcreteMember = "A sealed class without a concrete member can be refactored to a sealed interface."
	noAbstractMember       = "An abstract class without an abstract member can be refactored to a concrete class."
)

// unnecessaryAbstractClass1x is the 1.x config of style:UnnecessaryAbstractClass
// (excludeAnnotatedClasses, removed in 2.0: `.` literal, `*` any).
type unnecessaryAbstractClass1x struct{ exclude []*regexp.Regexp }

func unnecessaryAbstractClass1xOf(cfg *Config) *unnecessaryAbstractClass1x {
	if !emulatesDetekt1(cfg) {
		return nil
	}
	d := &unnecessaryAbstractClass1x{}
	for _, g := range cfg.StringList("excludeAnnotatedClasses", nil) {
		d.exclude = append(d.exclude, regexp.MustCompile("^(?:"+strings.ReplaceAll(strings.ReplaceAll(g, ".", "\\."), "*", ".*")+")$"))
	}
	return d
}

func (d *unnecessaryAbstractClass1x) excluder(t *Tree) *annotationExcluder {
	return newAnnotationExcluder(t, func(n string) bool {
		for _, x := range d.exclude {
			if x.MatchString(n) {
				return true
			}
		}
		return false
	})
}

type abstractVerdict int

const (
	verdictNone abstractVerdict = iota
	verdictNoConcreteMember
	verdictNoAbstractMember
)

func abstractClassMembers(t *Tree, class NodeID) []NodeID {
	var m []NodeID
	if b := classBody(t, class); b != none {
		for c := range children(t, b) {
			if k := t.Kind(c); k == FUN || k == PROPERTY {
				m = append(m, c)
			}
		}
	}
	if pc := primaryConstructor(t, class); pc != none {
		for _, p := range valueParameters(t, pc) {
			if hasValOrVar(t, p) {
				m = append(m, p)
			}
		}
	}
	return m
}

func hasConstructorParameter(t *Tree, class NodeID) bool {
	pc := primaryConstructor(t, class)
	return pc != none && len(valueParameters(t, pc)) > 0
}

func containsInternalClass(t *Tree, class NodeID) bool {
	if b := classBody(t, class); b != none {
		for c := range children(t, b) {
			if t.Kind(c) == CLASS && isInternal(t, c) {
				return true
			}
		}
	}
	return false
}

func hasInheritedMember(t *Tree, s sem.Semantic, class NodeID, abstract bool) bool {
	if len(superTypeListEntries(t, class)) == 0 {
		return false
	}
	c, ok := s.Declaration(class)
	if !ok {
		return false
	}
	for _, m := range c.MemberScopeCallables() {
		if (m.Info().Modality == sem.Abstract) == abstract {
			return true
		}
	}
	return false
}

// detekt1Verdict is detekt 1.23.8 UnnecessaryAbstractClass.check().
func detekt1Verdict(t *Tree, s sem.Semantic, excluder *annotationExcluder, class NodeID) abstractVerdict {
	if nameIdentifier(t, class) == none {
		return verdictNone
	}
	if excluder.shouldExclude(t, s, true, class) || isInterface(t, class) || !isAbstract(t, class) {
		return verdictNone
	}
	if members := abstractClassMembers(t, class); len(members) > 0 {
		var abstract, concrete []NodeID
		for _, m := range members {
			if isAbstract(t, m) {
				abstract = append(abstract, m)
			} else {
				concrete = append(concrete, m)
			}
		}
		switch {
		case len(abstract) == 0 && !hasInheritedMember(t, s, class, true):
			return verdictNoAbstractMember
		case anyInternalOrProtected(t, abstract) || hasConstructorParameter(t, class):
			return verdictNone
		case len(concrete) == 0 && !hasInheritedMember(t, s, class, false):
			return verdictNoConcreteMember
		}
		return verdictNone
	}
	anyParentAbstract := func() bool {
		c, ok := s.Declaration(class)
		if !ok {
			return false
		}
		for _, st := range c.Supertypes() {
			if k, ok := st.ClassSymbol(); !st.IsAny() && ok && k.Kind() != sem.KindInterface {
				return true
			}
		}
		return false
	}
	switch {
	case hasInheritedMember(t, s, class, true) && anyParentAbstract():
		return verdictNone
	case !hasConstructorParameter(t, class):
		return verdictNoConcreteMember
	}
	return verdictNoAbstractMember
}

func anyInternalOrProtected(t *Tree, ms []NodeID) bool {
	for _, m := range ms {
		if isInternal(t, m) || isProtected(t, m) {
			return true
		}
	}
	return false
}

func isLocalClass(t *Tree, class NodeID) bool {
	for a := range ancestors(t, class) {
		switch t.Kind(a) {
		case BLOCK, FUN, FUNCTION_LITERAL, PROPERTY_ACCESSOR, CLASS_INITIALIZER, SECONDARY_CONSTRUCTOR:
			return true
		case PROPERTY:
			if isLocal(t, a) {
				return true
			}
		}
	}
	return false
}

func hasConstOrNoBackingField(t *Tree, s sem.Semantic, member NodeID) bool {
	if t.Kind(member) != PROPERTY {
		return true
	}
	i := initializer(t, member)
	if i == none {
		return true
	}
	switch t.Kind(i) {
	case INTEGER_CONSTANT, FLOAT_CONSTANT, CHARACTER_CONSTANT, BOOLEAN_CONSTANT, NULL:
		return true
	case REFERENCE_EXPRESSION:
		r, ok := s.Reference(i)
		return ok && r.Kind() == sem.KindProperty && r.Info().Modifiers.IsConst
	}
	return false
}

func checkAbstractMembers(t *Tree, s sem.Semantic, class NodeID, members []NodeID) bool {
	var abstract, concrete []NodeID
	for _, m := range members {
		if isAbstract(t, m) || (isOpen(t, m) && hasConstOrNoBackingField(t, s, m)) {
			abstract = append(abstract, m)
		} else {
			concrete = append(concrete, m)
		}
	}
	if len(abstract) == 0 && !hasInheritedMember(t, s, class, true) {
		return false
	}
	if anyInternalOrProtected(t, abstract) || hasConstructorParameter(t, class) || containsInternalClass(t, class) {
		return false
	}
	return len(concrete) == 0 && !hasInheritedMember(t, s, class, false)
}

func isAnyParentClass(s sem.Semantic, class NodeID) bool {
	c, ok := s.Declaration(class)
	if !ok {
		return false
	}
	for _, st := range c.Supertypes() {
		if k, ok := st.ClassSymbol(); !st.IsAny() && ok && k.Kind() == sem.KindClass {
			return true
		}
	}
	return false
}

func reportAtName(ctx *FileContext, n NodeID, message string) {
	t := ctx.Tree
	if i := nameIdentifier(t, n); i != none {
		ctx.ReportRange(n, t.Start(i), t.End(i), message)
	} else {
		ctx.Report(n, message)
	}
}

func init() {
	register("AbstractClassCanBeInterface", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ignoreSealed := cfg.Bool("ignoreSealedClasses", false)
		d1 := unnecessaryAbstractClass1xOf(cfg)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			type finding struct {
				class NodeID
				msg   string
			}
			var found []finding
			if d1 != nil {
				ex := d1.excluder(t)
				for _, class := range ctx.Nodes(CLASS) {
					if detekt1Verdict(t, s, ex, class) == verdictNoConcreteMember {
						found = append(found, finding{class, noConcreteMember})
					}
				}
			} else {
				for _, class := range ctx.Nodes(CLASS) {
					if nameIdentifier(t, class) == none {
						continue
					}
					shouldCheck := false
					switch {
					case isInterface(t, class) || isLocalClass(t, class):
					case isSealed(t, class):
						shouldCheck = !ignoreSealed
					default:
						shouldCheck = isAbstract(t, class)
					}
					if !shouldCheck {
						continue
					}
					msg := noConcreteMember
					if isSealed(t, class) {
						msg = sealedNoConcreteMember
					}
					members := abstractClassMembers(t, class)
					if isAnyParentClass(s, class) {
						continue
					}
					report := false
					if len(members) > 0 {
						report = checkAbstractMembers(t, s, class, members)
					} else {
						report = !(hasConstructorParameter(t, class) || containsInternalClass(t, class))
					}
					if report {
						found = append(found, finding{class, msg})
					}
				}
			}
			for _, f := range found {
				reportAtName(ctx, f.class, f.msg)
			}
		}), nil
	})

	register("AbstractClassCanBeConcreteClass", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		d1 := unnecessaryAbstractClass1xOf(cfg)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			if d1 != nil {
				ex := d1.excluder(t)
				var found []NodeID
				for _, class := range ctx.Nodes(CLASS) {
					if detekt1Verdict(t, s, ex, class) == verdictNoAbstractMember {
						found = append(found, class)
					}
				}
				for _, c := range found {
					reportAtName(ctx, c, noAbstractMember)
				}
				return
			}
			for _, class := range ctx.Nodes(CLASS) {
				if nameIdentifier(t, class) == none || isInterface(t, class) || !isAbstract(t, class) {
					continue
				}
				members := abstractClassMembers(t, class)
				ctorParams := 0
				if pc := primaryConstructor(t, class); pc != none {
					ctorParams = len(valueParameters(t, pc))
				}
				report := false
				if len(members) > 0 {
					has := false
					for _, m := range members {
						has = has || isAbstract(t, m)
					}
					report = !has && !hasInheritedMember(t, s, class, true)
				} else {
					report = ctorParams > 0
				}
				if report {
					reportAtName(ctx, class, noAbstractMember)
				}
			}
		}), nil
	})

	register("MapGetWithNotNullAssertionOperator", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		detekt1 := emulatesDetekt1(cfg)
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			for _, e := range ctx.Nodes(POSTFIX_EXPRESSION) {
				if operationToken(t, e) != EXCLEXCL {
					continue
				}
				var hit bool
				if detekt1 {
					hit = isMapGet1x(t, s, e)
				} else {
					hit = isMapGet(t, s, e)
				}
				if hit {
					ctx.Report(e, "map.get() with not-null assertion operator (!!)")
				}
			}
		}), nil
	})

	typedSimple("Deprecation", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		last, hasLast := NodeID(0), false
		for _, d := range s.Diagnostics() {
			if d.Factory != "DEPRECATION" || (hasLast && last == d.Node) {
				continue
			}
			last, hasLast = d.Node, true
			rendered := ""
			if len(d.Args) > 1 {
				rendered = d.Args[1]
			}
			msg := t.Str(d.Node) + " is deprecated with message \"" + rawDeprecationMessage(s, d.Node, rendered) + "\""
			if i := nameIdentifier(t, d.Node); i != none && isDeclaration(t.Kind(d.Node)) {
				ctx.ReportRange(d.Node, t.Start(i), t.End(i), msg)
			} else {
				ctx.Report(d.Node, msg)
			}
		}
	})

	typedSimple("OptionalUnit", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, f := range ctx.Nodes(FUN) {
			issue := none
			if tr := typeReference(t, f); tr != none {
				if t.Str(tr) != "Unit" {
					continue
				}
				if e := bodyExpression(t, f); e != none && !hasBlockBody(t, f) {
					generic := false
					if c, ok := s.Call(e); ok {
						if rt, ok := c.Symbol().ReturnType(); ok {
							generic = rt.Kind().Tag == sem.TypeTypeParameter
						}
					}
					nothing := false
					if ty, ok := s.ExpressionType(e); ok {
						nothing = ty.IsNothing()
					}
					if generic != nothing {
						continue
					}
					if s.ExplicitAPIModeActive() && isPublic(t, f) {
						continue
					}
				}
				issue = tr
			} else if !isOverride(t, f) {
				if e := bodyExpression(t, f); e != none && t.Kind(e) == REFERENCE_EXPRESSION && t.Str(e) == "Unit" {
					issue = e
				}
			}
			if issue != none {
				nm, ok := name(t, f)
				if !ok {
					nm = "null"
				}
				ctx.Report(issue, "The function "+nm+" defines a return type of Unit. This is unnecessary and can safely be removed.")
			}
		}
		for _, b := range ctx.Nodes(BLOCK) {
			st := blockStatements(t, b)
			if len(st) == 0 {
				continue
			}
			last := st[len(st)-1]
			for i, x := range st {
				if t.Kind(x) != REFERENCE_EXPRESSION || t.Str(x) != "Unit" {
					continue
				}
				prevUnitValue := false
				if i > 0 {
					if ty, ok := s.ExpressionType(st[i-1]); ok && ty.IsUnit() && canBeValue(t, s, st[i-1]) {
						prevUnitValue = true
					}
				}
				if x != last || !isUsedAsExpression(t, s, x) || prevUnitValue {
					ctx.Report(b, "A single Unit expression is unnecessary and can safely be removed.")
				}
			}
		}
	})

	register("UnusedVariable", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed, err := NewJavaRegex(cfg.String("allowedNames", "ignored|_"))
		if err != nil {
			return nil, invalidRegexConfig(meta, "allowedNames", err.Error(), err)
		}
		return ruleFunc(func(ctx *FileContext) {
			s, ok := ctx.Semantic()
			if !ok {
				return
			}
			t := ctx.Tree
			var variables []NodeID
			for _, p := range ctx.Nodes(PROPERTY) {
				if isLocal(t, p) {
					variables = append(variables, p)
				}
			}
			variables = append(variables, ctx.Nodes(DESTRUCTURING_DECLARATION_ENTRY)...)
			for _, p := range ctx.Nodes(VALUE_PARAMETER) {
				if parentKind(t, p) == FOR && child(t, p, DESTRUCTURING_DECLARATION) == none {
					variables = append(variables, p)
				}
			}
			sortNodes(variables)
			used := map[NodeID]bool{}
			for _, r := range ctx.Nodes(REFERENCE_EXPRESSION) {
				if x, ok := s.Reference(r); ok && x.Kind().IsVariable() {
					if d, ok := x.DeclarationNode(); ok {
						used[d] = true
					}
				}
			}
			for i, v := range variables {
				if (i > 0 && variables[i-1] == v) || used[v] {
					continue
				}
				nm, ok := name(t, v)
				if !ok {
					nm = "<no name provided>"
				}
				if allowed.Matches(nm) {
					continue
				}
				reportAtName(ctx, v, "Variable `"+nm+"` is unused.")
			}
		}), nil
	})

	typedSimple("RedundantHigherOrderMapUsage", func(ctx *FileContext, s sem.Semantic) {
		t := ctx.Tree
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			callee := calleeExpression(t, call)
			if callee == none || t.Str(callee) != "map" {
				continue
			}
			lambda := mapLambda(t, call)
			if lambda == none {
				continue
			}
			fl := functionLiteral(t, lambda)
			if fl == none {
				continue
			}
			body := child(t, fl, BLOCK)
			if body == none {
				continue
			}
			st := blockStatements(t, body)
			c, ok := s.Call(call)
			if !ok || c.Kind() != sem.CallFunction {
				continue
			}
			if fq := c.FqName(); fq != "kotlin.collections.map" && fq != "kotlin.sequences.map" {
				continue
			}
			recv, ok := c.DispatchReceiver()
			if !ok {
				if recv, ok = c.ExtensionReceiver(); !ok {
					continue
				}
			}
			isList, isSet, isSeq := recv.IsSubtypeOf("kotlin.collections.List"), recv.IsSubtypeOf("kotlin.collections.Set"), recv.IsSubtypeOf("kotlin.sequences.Sequence")
			if !isList && !isSet && !isSeq {
				continue
			}
			if !isRedundantMap(t, s, lambda, fl, st) {
				continue
			}
			msg := "This 'map' call can be removed."
			if len(st) != 1 {
				msg = "This 'map' call can be replaced with 'onEach' or 'forEach'."
			} else if isSet {
				msg = "This 'map' call can be replaced with 'toList'."
			}
			ctx.Report(callee, msg)
		}
	})
}

func isMapGet1x(t *Tree, s sem.Semantic, postfix NodeID) bool {
	b := unaryBase(t, postfix)
	if b == none {
		return false
	}
	get, ok := s.Call(b)
	if !ok || get.Kind() != sem.CallFunction || get.Symbol().Info().Name != "get" {
		return false
	}
	r, ok := get.DispatchReceiver()
	if !ok {
		return false
	}
	fq, ok := r.FqName()
	return ok && fq == "kotlin.collections.Map"
}

func isMapGet(t *Tree, s sem.Semantic, postfix NodeID) bool {
	base := unaryBase(t, postfix)
	if base == none {
		return false
	}
	receiver := none
	switch t.Kind(base) {
	case DOT_QUALIFIED_EXPRESSION:
		if sel := selectorExpression(t, base); sel != none && t.Kind(sel) == CALL_EXPRESSION {
			if c := calleeExpression(t, sel); c != none && t.Str(c) == "get" {
				receiver = receiverExpression(t, base)
			}
		}
	case ARRAY_ACCESS_EXPRESSION:
		receiver = firstExpressionChild(t, base)
	}
	if receiver == none {
		return false
	}
	rc, ok := s.Call(receiver)
	if !ok {
		return false
	}
	if rt, ok := rc.Symbol().ReturnType(); !ok || !rt.IsSubtypeOf("kotlin.collections.Map") {
		return false
	}
	get, ok := s.Call(base)
	if !ok || get.Kind() != sem.CallFunction {
		return false
	}
	sy := get.Symbol()
	paramName := func(ty sem.Type, ok bool) string {
		if !ok {
			return ""
		}
		if k := ty.Kind(); k.Tag == sem.TypeTypeParameter {
			return k.FqName
		}
		return ""
	}
	ps := sy.ValueParameters()
	return sy.Info().Name == "get" && len(ps) == 1 && paramName(s.Ty(ps[0].Ty), true) == "K" && paramName(sy.ReturnType()) == "V"
}

// rawDeprecationMessage: the compiler renders the message argument as an optional sentence;
// the Analysis API exposes the raw message (the period is removed when the declaration's
// @Deprecated message lacks it).
func rawDeprecationMessage(s sem.Semantic, node NodeID, rendered string) string {
	sentence := strings.TrimFunc(rendered, isUnicodeWhiteSpace)
	withoutPeriod, ok := strings.CutSuffix(sentence, ".")
	if !ok {
		return sentence
	}
	var symbols []sem.Symbol
	if c, ok := s.Call(node); ok {
		sy := c.Symbol()
		symbols = append(symbols, sy)
		if info := sy.Info(); info.HasContainingClass {
			if ty, ok := s.ClassType(info.ContainingClass); ok {
				if cs, ok := ty.ClassSymbol(); ok {
					symbols = append(symbols, cs)
				}
			}
		}
	}
	if r, ok := s.Reference(node); ok {
		symbols = append(symbols, r)
	}
	if ty, ok := s.TypeReference(node); ok {
		if cs, ok := ty.ClassSymbol(); ok {
			symbols = append(symbols, cs)
		}
	}
	for _, sy := range symbols {
		for _, a := range sy.Annotations() {
			if a.FqName != "kotlin.Deprecated" {
				continue
			}
			for _, arg := range a.Arguments {
				if arg.Name == "message" {
					if arg.Value.Kind == sem.ConstString && strings.TrimFunc(arg.Value.Str, isUnicodeWhiteSpace) == withoutPeriod {
						return withoutPeriod
					}
					return sentence
				}
			}
			return sentence
		}
	}
	return sentence
}

func canBeValue(t *Tree, s sem.Semantic, e NodeID) bool {
	switch t.Kind(e) {
	case IF:
		el := child(t, e, ELSE)
		if el == none {
			return false
		}
		x := firstExpressionChild(t, el)
		return x != none && (t.Kind(x) != IF || canBeValue(t, s, x))
	case WHEN:
		entries := childrenOfKind(t, e, WHEN_ENTRY)
		if len(entries) > 0 && child(t, entries[len(entries)-1], ELSE_KEYWORD) != none {
			return true
		}
		return s.IsExhaustiveWhen(e)
	}
	return true
}

// mapLambda is KtCallExpression.lambda(): the single (lambda) argument, unless its parameter
// destructures.
func mapLambda(t *Tree, call NodeID) NodeID {
	var argument NodeID
	if las := lambdaArguments(t, call); len(las) == 1 {
		argument = las[0]
	} else if vas := valueArguments(t, call); len(vas) == 1 {
		argument = vas[0]
	} else {
		return none
	}
	e := argumentExpression(t, argument)
	for e != none && (t.Kind(e) == LABELED_EXPRESSION || t.Kind(e) == ANNOTATED_EXPRESSION) {
		e = lastExpressionChild(t, e)
	}
	if e == none || t.Kind(e) != LAMBDA_EXPRESSION {
		return none
	}
	if f := functionLiteral(t, e); f != none {
		if ps := valueParameters(t, f); len(ps) > 0 && child(t, ps[0], DESTRUCTURING_DECLARATION) != none {
			return none
		}
	}
	return e
}

func isReferenceTo(t *Tree, s sem.Semantic, e NodeID, parameter sem.SymbolHandle) bool {
	n := e
	if t.Kind(e) == RETURN {
		n = returnedExpression(t, e)
	}
	if n == none || t.Kind(n) != REFERENCE_EXPRESSION {
		return false
	}
	r, ok := s.Reference(n)
	return ok && r.H == parameter
}

func isRedundantMap(t *Tree, s sem.Semantic, lambda, fl NodeID, st []NodeID) bool {
	d, ok := s.Declaration(fl)
	if !ok {
		return false
	}
	params := d.ValueParameters()
	if len(params) != 1 || !params[0].HasSymbol || len(st) == 0 {
		return false
	}
	parameter := params[0].Symbol
	last := st[len(st)-1]
	if !isReferenceTo(t, s, last, parameter) {
		return false
	}
	for r := range descendantsOfKind(t, fl, RETURN) {
		if r != last && labelTargetsLambda(t, r, lambda) && !isReferenceTo(t, s, r, parameter) {
			return false
		}
	}
	return true
}
