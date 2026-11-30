package lint

// Helpers shared by the ports of detekt rules that require type resolution (detekt-psi-utils'
// Analysis API extensions, Copyright detekt contributors, Apache License 2.0; modified:
// translated to Rust, then to Go): port of rules/detekt/typed_util.rs.

import (
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"

	sem "github.com/agatan/ktrs/go/internal/semantic"
	. "github.com/agatan/ktrs/go/internal/syntax"
)

// typedSimple registers a typed rule without configuration: check runs only with a semantic
// model.
func typedSimple(id string, check func(ctx *FileContext, s sem.Semantic)) {
	register(id, func(meta *RuleMeta, cfg *Config) (Rule, error) {
		return ruleFunc(func(ctx *FileContext) {
			if s, ok := ctx.Semantic(); ok {
				check(ctx, s)
			}
		}), nil
	})
}

// isCalling is KtCallExpression.isCalling(callableIds).
func isCalling(s sem.Semantic, call NodeID, fqNames ...string) bool {
	c, ok := s.Call(call)
	return ok && c.Kind() == sem.CallFunction && slices.Contains(fqNames, c.FqName())
}

// isStringArgument is KtValueArgument.isString().
func isStringArgument(t *Tree, s sem.Semantic, arg NodeID) bool {
	e := argumentExpression(t, arg)
	if e == none {
		return false
	}
	if t.Kind(e) == STRING_TEMPLATE {
		return true
	}
	ty, ok := s.ExpressionType(e)
	return ok && ty.IsString()
}

func isEmptyOrSingleStringArgument(t *Tree, s sem.Semantic, args []NodeID) bool {
	return len(args) == 0 || (len(args) == 1 && isStringArgument(t, s, args[0]))
}

// isExceptionOfType: the first call below the throw names simpleName.
func isExceptionOfType(t *Tree, throw NodeID, simpleName string) bool {
	c := firstCall(t, throw)
	if c == none {
		return false
	}
	f, ok := t.FirstChild(c)
	return ok && t.Str(f) == simpleName
}

// firstCall is findDescendantOfType<KtCallExpression>().
func firstCall(t *Tree, n NodeID) NodeID {
	for d, end := n+1, t.SubtreeEnd(n); d < end; d++ {
		if t.Kind(d) == CALL_EXPRESSION {
			return d
		}
	}
	return none
}

func throwArguments(t *Tree, throw NodeID) []NodeID {
	if c := firstCall(t, throw); c != none {
		return valueArguments(t, c)
	}
	return nil
}

// isEnclosedByConditionalStatement is KtThrowExpression.isEnclosedByConditionalStatement().
func isEnclosedByConditionalStatement(t *Tree, throw NodeID) bool {
	p, ok := t.ParentOK(throw)
	if !ok {
		return false
	}
	switch t.Kind(p) {
	case THEN, ELSE, BODY:
		return true
	case BLOCK:
		k := parentKind(t, p)
		return k == THEN || k == ELSE || k == BODY
	}
	return false
}

// isNonNullCheck is KtBinaryExpression.isNonNullCheck().
func isNonNullCheck(t *Tree, binary NodeID) bool {
	if t.Kind(binary) != BINARY_EXPRESSION || operationToken(t, binary) != EXCLEQ {
		return false
	}
	l, r := binaryLeft(t, binary), binaryRight(t, binary)
	return (l != none && t.Str(l) == "null") || (r != none && t.Str(r) == "null")
}

// functionMatcher is detekt-psi-utils FunctionMatcher: `a.b.f` matches by name,
// `a.b.f(kotlin.String, vararg kotlin.Int)` by name and parameter types (receiver first).
type functionMatcher struct {
	fullyQualifiedName string
	parameters         []string
	hasParameters      bool
}

// functionMatcherFromSignature is FunctionMatcher.fromFunctionSignature (false: malformed).
func functionMatcherFromSignature(signature string) (functionMatcher, bool) {
	name, params, hasParams := signature, "", false
	if i := strings.IndexByte(signature, '('); i >= 0 && (!strings.HasPrefix(signature, "`") || strings.Count(signature, "`")%2 == 0) {
		if !strings.HasSuffix(signature, ")") {
			return functionMatcher{}, false
		}
		name, params, hasParams = signature[:i], signature[i+1:len(signature)-1], true
	}
	m := functionMatcher{fullyQualifiedName: strings.ReplaceAll(name, "`", ""), hasParameters: hasParams}
	if hasParams {
		ps, ok := splitParams(params)
		if !ok {
			return functionMatcher{}, false
		}
		for _, p := range ps {
			if l, ok := changeIfLambda(p); ok {
				p = l
			}
			m.parameters = append(m.parameters, p)
		}
	}
	return m, true
}

// matchesDeclaration is match(function: KtNamedFunction, fullAnalysis).
func (m *functionMatcher) matchesDeclaration(t *Tree, s sem.Semantic, hasSem bool, function NodeID) bool {
	if m.hasParameters && !hasSem {
		return false
	}
	named := nameOf(t, function) == m.fullyQualifiedName
	if !named {
		fq, ok := declaredFqName(t, function)
		named = ok && fq == m.fullyQualifiedName
	}
	if !named {
		return false
	}
	if !m.hasParameters {
		return true
	}
	symbol, ok := s.Declaration(function)
	if !ok {
		return false
	}
	return slices.Equal(encounteredParameters(s, symbol), m.parameters)
}

// matches is match(symbol: KaCallableSymbol).
func (m *functionMatcher) matches(s sem.Semantic, symbol sem.Symbol) bool {
	return m.matchesNamed(s, symbol, callableFqNameString(symbol))
}

func (m *functionMatcher) matchesNamed(s sem.Semantic, symbol sem.Symbol, fqName string) bool {
	if fqName != m.fullyQualifiedName {
		return false
	}
	return !m.hasParameters || slices.Equal(encounteredParameters(s, symbol), m.parameters)
}

// encounteredParameters are the receiver and value parameter types as detekt renders them.
func encounteredParameters(s sem.Semantic, symbol sem.Symbol) []string {
	out := []string{}
	if r, ok := symbol.ReceiverType(); ok {
		out = append(out, typeFqNameString(r))
	}
	for _, p := range symbol.ValueParameters() {
		if p.HasVarargElement {
			out = append(out, "vararg "+typeFqNameString(s.Ty(p.VarargElement)))
		} else {
			out = append(out, typeFqNameString(s.Ty(p.Ty)))
		}
	}
	return out
}

// typeFqNameString is KaType.asFqNameString().
func typeFqNameString(ty sem.Type) string {
	if c, ok := ty.ClassSymbol(); ok {
		return c.FqName()
	}
	return strings.TrimRight(strings.ReplaceAll(ty.Render(), "/", "."), "!")
}

// callableFqNameString is KaCallableSymbol.asFqNameString().
func callableFqNameString(symbol sem.Symbol) string {
	info := symbol.Info()
	if info.Kind == sem.KindConstructor {
		return info.ContainingClass + ".<init>"
	}
	if info.IsLocal {
		if r, ok := symbol.ReturnType(); ok {
			return typeFqNameString(r)
		}
	}
	return info.FqName
}

// declaredFqName is KtNamedDeclaration.fqName: the package and containing classes of a
// top-level or member declaration (false for local declarations).
func declaredFqName(t *Tree, decl NodeID) (string, bool) {
	name := nameOf(t, decl)
	if name == "" {
		if t.Kind(decl) != OBJECT_DECLARATION {
			return "", false
		}
		name = "Companion"
	}
	p, ok := t.ParentOK(decl)
	if !ok {
		return "", false
	}
	switch t.Kind(p) {
	case KT_FILE:
		if pkg := packageName(t); pkg != "" {
			return pkg + "." + name, true
		}
		return name, true
	case CLASS_BODY:
		owner, ok := t.ParentOK(p)
		if !ok || (t.Kind(owner) != CLASS && t.Kind(owner) != OBJECT_DECLARATION) {
			return "", false
		}
		o, ok := declaredFqName(t, owner)
		return o + "." + name, ok
	}
	return "", false
}

func splitParams(s string) ([]string, bool) {
	var out []string
	level := 0
	var cur strings.Builder
	for _, c := range s {
		if c == ',' && level == 0 {
			out = append(out, strings.TrimFunc(cur.String(), isUnicodeWhiteSpace))
			cur.Reset()
			continue
		}
		if c == '(' {
			level++
		}
		if c == ')' {
			level--
		}
		if level < 0 {
			return nil, false
		}
		cur.WriteRune(c)
	}
	if last := strings.TrimFunc(cur.String(), isUnicodeWhiteSpace); last != "" {
		out = append(out, last)
	}
	return out, true
}

// changeIfLambda: `(A, B) -> C` is kotlin.Function2.
func changeIfLambda(param string) (string, bool) {
	rest, ok := strings.CutPrefix(param, "(")
	if !ok {
		return "", false
	}
	level, end := 0, -1
	for i, c := range rest {
		if c == '(' {
			level++
		}
		if c == ')' {
			if level == 0 {
				end = i
				break
			}
			level--
		}
	}
	if end < 0 {
		return "", false
	}
	ps, ok := splitParams(rest[:end])
	if !ok {
		return "", false
	}
	return "kotlin.Function" + itoa(len(ps)), true
}

func itoa(n int) string {
	if n == 0 {
		return "0"
	}
	var b [20]byte
	i := len(b)
	for n > 0 {
		i--
		b[i] = byte('0' + n%10)
		n /= 10
	}
	return string(b[i:])
}

// isUsedAsExpression is the Analysis API's KtExpression.isUsedAsExpression over the
// PSI-shaped tree (see typed_util.rs for its contract).
func isUsedAsExpression(t *Tree, s sem.Semantic, e NodeID) bool {
	p, ok := t.ParentOK(e)
	if !ok {
		return false
	}
	switch t.Kind(p) {
	case PARENTHESIZED, LABELED_EXPRESSION, ANNOTATED_EXPRESSION:
		return isUsedAsExpression(t, s, p)
	case BLOCK:
		st := blockStatements(t, p)
		if len(st) == 0 || st[len(st)-1] != e {
			return false
		}
		owner, ok := t.ParentOK(p)
		if !ok {
			return false
		}
		switch t.Kind(owner) {
		case FUNCTION_LITERAL:
			d, ok := s.Declaration(owner)
			if !ok {
				return false
			}
			r, ok := d.ReturnType()
			return ok && !r.IsUnit()
		case THEN, ELSE, WHEN_ENTRY:
			i, ok := t.ParentOK(owner)
			return ok && isUsedAsExpression(t, s, i)
		case TRY, CATCH:
			tryExpr := owner
			if t.Kind(owner) != TRY {
				if x, ok := t.ParentOK(owner); ok {
					tryExpr = x
				}
			}
			return isUsedAsExpression(t, s, tryExpr)
		}
		return false
	case THEN, ELSE, WHEN_ENTRY:
		i, ok := t.ParentOK(p)
		return ok && isUsedAsExpression(t, s, i)
	case BODY:
		return false
	case DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION:
		if receiverExpression(t, p) == e {
			return true
		}
		return isUsedAsExpression(t, s, p)
	case BINARY_EXPRESSION:
		switch op := operationToken(t, p); op {
		case EQ, PLUSEQ, MINUSEQ, MULTEQ, DIVEQ, PERCEQ:
			return binaryRight(t, p) == e
		case ELVIS:
			if binaryRight(t, p) == e {
				return isUsedAsExpression(t, s, p)
			}
		}
		return true
	case FINALLY, CLASS_BODY, KT_FILE, CLASS_INITIALIZER, SCRIPT:
		return false
	}
	return true
}

func isRustLowercase(r rune) bool { return unicode.In(r, unicode.Ll, unicode.Other_Lowercase) }

func startsLowercase(s string) bool {
	r, n := utf8.DecodeRuneInString(s)
	return n > 0 && isRustLowercase(r)
}

// annotationExcluder is detekt-psi-utils AnnotationExcluder with full analysis.
type annotationExcluder struct {
	excluded    func(string) bool
	pkg         string
	imports     [][2]string // (name or alias, fq name)
	starImports []string
}

func newAnnotationExcluder(t *Tree, excluded func(string) bool) *annotationExcluder {
	x := &annotationExcluder{excluded: excluded, pkg: packageName(t)}
	for d := range descendantsOfKind(t, RootNode, IMPORT_DIRECTIVE) {
		path := childOfKinds(t, d, DOT_QUALIFIED_EXPRESSION, REFERENCE_EXPRESSION)
		if path == none {
			continue
		}
		parts := strings.Split(t.Str(path), ".")
		for i, p := range parts {
			parts[i] = strings.Trim(strings.TrimFunc(p, isUnicodeWhiteSpace), "`")
		}
		fq := strings.Join(parts, ".")
		if child(t, d, MUL) != none {
			x.starImports = append(x.starImports, fq)
			continue
		}
		name := fq[strings.LastIndexByte(fq, '.')+1:]
		if a := child(t, d, IMPORT_ALIAS); a != none {
			if i := child(t, a, IDENTIFIER); i != none {
				name = strings.Trim(t.Str(i), "`")
			}
		}
		x.imports = append(x.imports, [2]string{name, fq})
	}
	return x
}

// shouldExclude is shouldExclude(annotationEntries) of owner's annotations.
func (x *annotationExcluder) shouldExclude(t *Tree, s sem.Semantic, hasSem bool, owner NodeID) bool {
	entries := annotationEntries(t, owner)
	if len(entries) == 0 {
		return false
	}
	var resolved []string
	if hasSem {
		if d, ok := s.Declaration(owner); ok {
			for _, a := range d.Annotations() {
				resolved = append(resolved, a.FqName)
			}
		}
	}
	for _, e := range entries {
		r := annotationTypeReference(t, e)
		if r == none {
			continue
		}
		text := t.Str(r)
		short := text[strings.LastIndexByte(text, '.')+1:]
		var candidates []string
		for _, f := range resolved {
			if f[strings.LastIndexByte(f, '.')+1:] == short {
				candidates = append(candidates, f)
			}
		}
		var names []string
		if len(candidates) == 1 {
			names = suffixesOfResolved(s, hasSem, candidates[0])
		} else {
			names = x.guessedNames(text)
		}
		for _, n := range names {
			if x.excluded(n) {
				return true
			}
		}
	}
	return false
}

func (x *annotationExcluder) guessedNames(name string) []string {
	first := name
	if i := strings.IndexByte(name, '.'); i >= 0 {
		first = name[:i]
	}
	var full []string
	found := false
	for _, imp := range x.imports {
		if imp[0] == first {
			if name == first {
				full = []string{imp[1]}
			} else {
				full = []string{imp[1] + "." + name[len(first)+1:]}
			}
			found = true
			break
		}
	}
	if !found {
		if x.pkg != "" {
			full = append(full, x.pkg+"."+name)
		}
		if startsLowercase(name) {
			full = append(full, name)
		}
		for _, s := range x.starImports {
			full = append(full, s+"."+name)
		}
	}
	var out []string
	for _, fq := range full {
		var pkgParts []string
		for _, s := range strings.Split(fq, ".") {
			if !startsLowercase(s) {
				break
			}
			pkgParts = append(pkgParts, s)
		}
		rest, _ := strings.CutPrefix(fq, strings.Join(pkgParts, ".")+".")
		if !strings.HasPrefix(fq, strings.Join(pkgParts, ".")+".") {
			rest = ""
		}
		var parts []string
		for _, s := range strings.Split(rest, ".") {
			if s != "" {
				parts = append(parts, s)
			}
		}
		for i := len(parts) - 1; i >= 0; i-- {
			out = append(out, strings.Join(parts[i:], "."))
		}
		out = append(out, fq)
	}
	return out
}

// suffixesOfResolved are the FQ name and the class-name suffixes of a resolved annotation.
func suffixesOfResolved(s sem.Semantic, hasSem bool, fq string) []string {
	relative := ""
	found := false
	if hasSem {
		if ty, ok := s.ClassType(fq); ok {
			if c, ok := ty.ClassSymbol(); ok {
				id := c.Info().ID
				if i := strings.LastIndexByte(id, '/'); i >= 0 {
					relative = id[i+1:]
				} else {
					relative = id
				}
				found = true
			}
		}
	}
	if !found {
		relative = fq[strings.LastIndexByte(fq, '.')+1:]
	}
	parts := strings.Split(relative, ".")
	out := []string{fq}
	for i := len(parts) - 1; i >= 0; i-- {
		out = append(out, strings.Join(parts[i:], "."))
	}
	return out
}

// labelTargetsLambda: the label of `return@l` / `break@l` names lambda.
func labelTargetsLambda(t *Tree, jump, lambda NodeID) bool {
	label, ok := targetLabel(t, jump)
	if !ok {
		return false
	}
	if p, ok := t.ParentOK(lambda); ok && t.Kind(p) == LABELED_EXPRESSION {
		if q := child(t, p, LABEL_QUALIFIER); q != none {
			return strings.Trim(strings.TrimRight(t.Str(q), "@"), "`") == label
		}
	}
	p, ok := t.ParentOK(lambda)
	if !ok || (t.Kind(p) != VALUE_ARGUMENT && t.Kind(p) != LAMBDA_ARGUMENT) {
		return false
	}
	c := strictParentOfKinds(t, p, CALL_EXPRESSION)
	if c == none {
		return false
	}
	callee := calleeExpression(t, c)
	return callee != none && strings.Trim(t.Str(callee), "`") == label
}

// isNullableExpression is KtExpression.isNullable(shouldConsiderPlatformTypeAsNullable).
func isNullableExpression(t *Tree, s sem.Semantic, e NodeID, platformIsNullable bool) bool {
	if t.Kind(e) == SAFE_ACCESS_EXPRESSION {
		for _, d := range s.DiagnosticsOn(e) {
			if d.Factory == "UNNECESSARY_SAFE_CALL" {
				return false
			}
		}
		return true
	}
	ty, ok := s.ExpressionType(e)
	if !ok {
		return false
	}
	if ty.IsFlexible() && !platformIsNullable {
		return false
	}
	return ty.CanBeNull()
}
