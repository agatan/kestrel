package lint

// Helpers of the style rule ports: rules/detekt/style/util_part{1,2,3}.rs (ports of
// detekt-rules-style Junk.kt, detekt-psi-utils GlobToRegex.kt and Kotlin's psiUtil
// elementsInRange; Copyright detekt contributors / JetBrains, Apache License 2.0; modified:
// translated to Rust, then to Go).

import (
	"fmt"
	"iter"
	"sort"
	"strings"
	"unicode"

	. "github.com/agatan/kestrel/internal/syntax"
)

// kotlinLine is a line of Kotlin's String.lineSequence() with its start byte offset.
type kotlinLine struct {
	start uint32
	text  string
}

// kotlinLines is String.lineSequence() (splits on \r\n, \n and \r).
func kotlinLines(text string) []kotlinLine {
	var out []kotlinLine
	for l := range kotlinLineSeq(text) {
		out = append(out, l)
	}
	return out
}

// kotlinLineSeq is kotlinLines without the slice.
func kotlinLineSeq(text string) iter.Seq[kotlinLine] {
	return func(yield func(kotlinLine) bool) {
		pos := 0
		for {
			start := pos
			for pos < len(text) && text[pos] != '\n' && text[pos] != '\r' {
				pos++
			}
			if !yield(kotlinLine{uint32(start), text[start:pos]}) || pos >= len(text) {
				return
			}
			if text[pos] == '\r' && pos+1 < len(text) && text[pos+1] == '\n' {
				pos += 2
			} else {
				pos++
			}
		}
	}
}

// isKtElement: PsiElement is KtElement (composite nodes except error elements).
func isKtElement(k Kind) bool { return !k.IsToken() && k != ERROR_ELEMENT }

// ktElementOrParent is getNonStrictParentOfType<KtElement>().
func ktElementOrParent(t *Tree, id NodeID) NodeID {
	if isKtElement(t.Kind(id)) {
		return id
	}
	for a := range ancestors(t, id) {
		if isKtElement(t.Kind(a)) {
			return a
		}
	}
	return RootNode
}

// findElementAt is PsiFile.findElementAt(offset): the non-empty leaf containing offset (false:
// none). The last non-empty leaf whose start is <= offset.
func findElementAt(t *Tree, offset uint32) (NodeID, bool) {
	n := t.Len()
	i := sort.Search(n, func(i int) bool { return t.Start(NodeID(i)) > offset })
	for i > 0 {
		i--
		id := NodeID(i)
		if t.IsLeaf(id) && t.Start(id) < t.End(id) {
			return id, offset < t.End(id) && i != 0
		}
	}
	return 0, false
}

// nextNonEmptyLeaf is nextLeaf(skipEmptyElements = true).
func nextNonEmptyLeaf(t *Tree, id NodeID) (NodeID, bool) {
	for c, ok := t.NextLeaf(id); ok; c, ok = t.NextLeaf(c) {
		if t.End(c) > t.Start(c) {
			return c, true
		}
	}
	return 0, false
}

// elementsInRange is psiUtil PsiFile.elementsInRange: the maximal elements wholly inside
// [start, end), left to right.
func elementsInRange(t *Tree, start, end uint32) []NodeID {
	var out []NodeID
	for offset := start; offset < end; {
		leaf, ok := findElementAt(t, offset)
		if !ok {
			break
		}
		if t.Start(leaf) < offset {
			if leaf, ok = nextNonEmptyLeaf(t, leaf); !ok {
				break
			}
		}
		if t.End(leaf) > end {
			break
		}
		element := leaf
		for p, ok := t.ParentOK(element); ok; p, ok = t.ParentOK(p) {
			if t.Start(p) < offset || t.End(p) > end {
				break
			}
			element = p
		}
		out = append(out, element)
		offset = t.End(element)
	}
	return out
}

// ktElementsInParents is detekt's findKtElementInParents(file, offset, line).
func ktElementsInParents(t *Tree, offset, lineLen uint32) []NodeID {
	var v []NodeID
	for _, e := range elementsInRange(t, offset, offset+lineLen) {
		v = append(v, ktElementOrParent(t, e))
	}
	if e, ok := findElementAt(t, offset); ok {
		v = append(v, ktElementOrParent(t, e))
	}
	return v
}

// textOffset is PsiElement.getTextOffset().
func textOffset(t *Tree, id NodeID) uint32 {
	anchor := none
	switch k := t.Kind(id); {
	case k == PRIMARY_CONSTRUCTOR || k == SECONDARY_CONSTRUCTOR:
		anchor = childOfKinds(t, id, CONSTRUCTOR_KEYWORD, VALUE_PARAMETER_LIST)
	case isNamedDeclaration(k):
		anchor = nameIdentifier(t, id)
	}
	if anchor == none {
		anchor = id
	}
	return t.Start(anchor)
}

// pathGlobRegex compiles detekt's String.pathGlobToRegex() of a config value.
func pathGlobRegex(meta *RuleMeta, key, glob string) (*JavaRegex, error) {
	r, err := NewJavaRegex(pathGlobToRegex(glob))
	if err != nil {
		return nil, invalidRegexConfig(meta, key, fmt.Sprintf("invalid pattern %q: %v", glob, err), err)
	}
	return r, nil
}

// pathGlobRegexes is config(default) { it.map(String::pathGlobToRegex) }.
func pathGlobRegexes(meta *RuleMeta, cfg *Config, key string, def []string) ([]*JavaRegex, error) {
	var out []*JavaRegex
	for _, g := range cfg.StringList(key, def) {
		r, err := pathGlobRegex(meta, key, g)
		if err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	return out, nil
}

// fullyQualifiedNameGlobRegex is detekt's String.fullyQualifiedNameGlobToRegex(): `*` and `?`
// stay within a segment, `**` spans segments. detekt writes `**` as `.*(?=\.)`; RE2 has no
// lookahead, and the lookahead only constrains what follows: `\.` follows (always satisfied,
// `.*`) or anything else (never satisfied).
func fullyQualifiedNameGlobRegex(meta *RuleMeta, key, glob string) (*JavaRegex, error) {
	p := strings.NewReplacer(".", `\.`).Replace(glob)
	p = strings.ReplaceAll(p, "**", "//")
	p = strings.NewReplacer("*", "[^.]*", "?", "[^.]").Replace(p)
	var b strings.Builder
	for {
		i := strings.Index(p, "//")
		if i < 0 {
			b.WriteString(p)
			break
		}
		b.WriteString(p[:i])
		p = p[i+2:]
		if strings.HasPrefix(p, `\.`) {
			b.WriteString(".*")
		} else {
			b.WriteString(`[^\x00-\x{10FFFF}]`)
		}
	}
	r, err := NewJavaRegex(b.String())
	if err != nil {
		return nil, invalidRegexConfig(meta, key, fmt.Sprintf("invalid pattern %q: %v", glob, err), err)
	}
	return r, nil
}

// kotlinTrimIndent is Kotlin's String.trimIndent().
func kotlinTrimIndent(s string) string {
	ls := kotlinLines(s)
	blank := func(l string) bool { return strings.TrimFunc(l, unicode.IsSpace) == "" }
	min := -1
	for _, l := range ls {
		if blank(l.text) {
			continue
		}
		n := 0
		for _, r := range l.text {
			if !unicode.IsSpace(r) {
				break
			}
			n++
		}
		if min < 0 || n < min {
			min = n
		}
	}
	min = max(min, 0)
	var out []string
	for i, l := range ls {
		if (i == 0 || i == len(ls)-1) && blank(l.text) {
			continue
		}
		rs := []rune(l.text)
		if min < len(rs) {
			out = append(out, string(rs[min:]))
		} else {
			out = append(out, "")
		}
	}
	return strings.Join(out, "\n")
}

// importedFqName is KtImportDirective.importedFqName (false without an imported reference).
func importedFqName(t *Tree, directive NodeID) (string, bool) {
	ref := childOfKinds(t, directive, DOT_QUALIFIED_EXPRESSION, REFERENCE_EXPRESSION)
	if ref == none {
		return "", false
	}
	var b strings.Builder
	for id, end := ref, t.SubtreeEnd(ref); id < end; id++ {
		if t.Kind(id) == IDENTIFIER {
			if b.Len() > 0 {
				b.WriteByte('.')
			}
			b.WriteString(unquote(t.Str(id)))
		}
	}
	return b.String(), true
}

// importPathStr is KtImportDirective.importPath?.pathStr (with `.*` for star imports).
func importPathStr(t *Tree, directive NodeID) (string, bool) {
	fq, ok := importedFqName(t, directive)
	if ok && child(t, directive, MUL) != none {
		fq += ".*"
	}
	return fq, ok
}

// statementsSkippingGuardClauses is detekt's yieldStatementsSkippingGuardClauses<T>(): the body
// block's statements without leading guard clauses, super calls and local variables.
func statementsSkippingGuardClauses(t *Tree, function NodeID, guard Kind) []NodeID {
	body := bodyBlockExpression(t, function)
	if body == none {
		return nil
	}
	s := blockStatements(t, body)
	for i, x := range s {
		if !isGuardClause(t, x, guard) && !isSuperCall(t, x) && t.Kind(x) != PROPERTY {
			return s[i:]
		}
	}
	return nil
}

func isSuperCall(t *Tree, e NodeID) bool {
	if t.Kind(e) != DOT_QUALIFIED_EXPRESSION {
		return false
	}
	r := receiverExpression(t, e)
	return r != none && t.Kind(r) == SUPER_EXPRESSION
}

// isGuardClause is detekt's KtExpression.isGuardClause<T>() (guard: RETURN or THROW).
func isGuardClause(t *Tree, e NodeID, guard Kind) bool {
	descendant := none
	for d, end := e, t.SubtreeEnd(e); d < end; d++ {
		if t.Kind(d) == guard {
			descendant = d
			break
		}
	}
	if descendant == none {
		return false
	}
	if t.Kind(e) == IF && ifElse(t, e) == none {
		if then := ifThen(t, e); then != none {
			last := then
			if t.Kind(then) == BLOCK {
				if s := blockStatements(t, then); len(s) > 0 {
					last = s[len(s)-1]
				}
			}
			if last == descendant {
				return true
			}
		}
	}
	for b, end := e, t.SubtreeEnd(e); b < end; b++ {
		if t.Kind(b) == BINARY_EXPRESSION && operationToken(t, b) == ELVIS && binaryRight(t, b) == descendant {
			return true
		}
	}
	return false
}

// psiChildren is PSI getChildren(): composite children only.
func psiChildren(t *Tree, id NodeID) []NodeID {
	var out []NodeID
	for c := range children(t, id) {
		if !t.Kind(c).IsToken() {
			out = append(out, c)
		}
	}
	return out
}

func isLoopKind(k Kind) bool { return k == FOR || k == WHILE || k == DO_WHILE }

// styleIsLocalProperty is KtProperty.isLocal for the style rules (util_part2.rs).
func styleIsLocalProperty(t *Tree, property NodeID) bool {
	p, ok := t.ParentOK(property)
	if !ok {
		return false
	}
	switch t.Kind(p) {
	case KT_FILE, CLASS_BODY:
		return false
	case BLOCK:
		s, ok := t.ParentOK(p)
		return !(ok && t.Kind(s) == SCRIPT)
	}
	return true
}

// isLocalClassOrObject is KtClassOrObject.isLocal.
func isLocalClassOrObject(t *Tree, class NodeID) bool {
	for c, ok := t.ParentOK(class); ok; c, ok = t.ParentOK(c) {
		if p, ok := t.ParentOK(c); ok && t.Kind(p) == SCRIPT {
			return false
		}
		switch t.Kind(c) {
		case BLOCK, CLASS_INITIALIZER, PROPERTY, FUN, SECONDARY_CONSTRUCTOR, VALUE_PARAMETER, VALUE_ARGUMENT:
			return true
		}
	}
	return false
}

// spansMultipleCodeLines is detekt-metrics linesOfCode() > 1.
func spansMultipleCodeLines(t *Tree, id NodeID) bool {
	first, last := none, none
	for d, end := id+1, t.SubtreeEnd(id); d < end; d++ {
		if k := t.Kind(d); k.IsToken() && !k.IsTrivia() {
			if first == none {
				first = d
			}
			last = d
		}
	}
	if first == none || last == first {
		return false
	}
	return strings.Contains(string(t.Text()[t.Start(first):t.Start(last)]), "\n")
}

type bracePolicy uint8

const (
	braceAlways bracePolicy = iota
	braceConsistent
	braceNecessary
	braceNever
)

func bracePolicyFromConfig(meta *RuleMeta, cfg *Config, key, def string) (bracePolicy, error) {
	switch v := cfg.String(key, def); v {
	case "always":
		return braceAlways, nil
	case "consistent":
		return braceConsistent, nil
	case "necessary":
		return braceNecessary, nil
	case "never":
		return braceNever, nil
	default:
		return 0, invalidConfig(meta, key, "Unknown value "+v+", allowed values are: Always|Consistent|Necessary|Never")
	}
}
