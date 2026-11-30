package lint

// ktlint rules: StringTemplateIndent, NoUnusedImports (see ktlint_rules1.go for the license).

import (
	"sort"
	"strings"
	"unicode"
	"unicode/utf8"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

func init() {
	register("StringTemplateIndent", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &stringTemplateIndent{ic: indentConfigFrom(cfg), wrongChar: '\t', wrongDesc: "tab"}
		if r.ic.tab {
			r.wrongChar, r.wrongDesc = ' ', "space"
		}
		return ruleFunc(func(ctx *FileContext) {
			for _, n := range ctx.Nodes(STRING_TEMPLATE) {
				r.visit(ctx, n)
			}
		}), nil
	})
	ktSimple("NoUnusedImports", noUnusedImports)
}

const rawStringQuotes = `"""`

type stringTemplateIndent struct {
	ic        *indentConfig
	wrongChar byte
	wrongDesc string
}

// isKtWhitespace is Kotlin Char.isWhitespace().
func isKtWhitespace(r rune) bool { return isUnicodeWhiteSpace(r) || (r >= 0x1c && r <= 0x1f) }

// isKtBlank is Kotlin CharSequence.isBlank().
func isKtBlank(s string) bool {
	for _, r := range s {
		if !isKtWhitespace(r) {
			return false
		}
	}
	return true
}

func ktIndentLength(s string) int {
	n := 0
	for _, r := range s {
		if !isKtWhitespace(r) {
			break
		}
		n++
	}
	return n
}

// splitIndentAt splits at index characters or at the first non-whitespace character before.
func splitIndentAt(s string, index int) (string, string) {
	n := 0
	for i, r := range s {
		if n == index || !isKtWhitespace(r) {
			return s[:i], s[i:]
		}
		n++
	}
	return s, ""
}

func containsMixedIndentationCharacters(text string) bool {
	var lines []string
	for _, l := range strings.Split(text, "\n") {
		l = strings.TrimSuffix(strings.TrimPrefix(l, rawStringQuotes), rawStringQuotes)
		if !isKtBlank(l) {
			lines = append(lines, l)
		}
	}
	prefix := -1
	for _, l := range lines {
		if n := ktIndentLength(l); prefix < 0 || n < prefix {
			prefix = n
		}
	}
	prefix = max(prefix, 0)
	var first rune
	hasFirst := false
	for _, l := range lines {
		ind, _ := splitIndentAt(l, prefix)
		for _, c := range ind {
			if !hasFirst {
				first, hasFirst = c, true
			} else if c != first {
				return true
			}
		}
	}
	return false
}

func (r *stringTemplateIndent) visit(ctx *FileContext, st NodeID) {
	t := ctx.Tree
	withNewline := false
	for c := range children(t, st) {
		if t.Kind(c) == LITERAL_STRING_TEMPLATE_ENTRY && t.Str(c) == "\n" {
			withNewline = true
			break
		}
	}
	if !withNewline {
		return
	}
	if s, ok := t.NextSiblingMatching(st, func(s NodeID) bool { return t.Kind(s) != DOT }); !ok || t.Kind(s) != CALL_EXPRESSION || t.Str(s) != "trimIndent()" {
		return
	}
	precededByNewline := false
	if l, ok := t.KtPrevLeaf(st); ok && t.IsWhiteSpaceWithNewline(l) {
		precededByNewline = true
	}
	returnKeyword, bodyOnSameLine := false, false
	if l, ok := t.KtPrevCodeLeaf(st); ok {
		returnKeyword = t.Kind(l) == RETURN_KEYWORD
		if t.Kind(l) == EQ && parentKind(t, l) == FUN {
			if rp, ok := t.KtPrevCodeLeaf(l); ok && t.Kind(rp) == RPAR {
				if w, ok := t.KtPrevLeaf(rp); ok && t.IsWhiteSpaceWithNewline(w) {
					bodyOnSameLine = true
				}
			}
		}
	}
	if !precededByNewline && !returnKeyword && !bodyOnSameLine {
		ctx.emitFix(st, t.Start(st), "Expected newline before multiline string template", func() []Edit {
			p, ok := t.ParentOK(st)
			if !ok {
				return nil
			}
			return []Edit{upsertWhitespaceBefore(t, st, r.ic.childIndentOf(t, p))}
		})
	}
	if p, ok := t.ParentOK(st); ok {
		if next, ok := t.KtNextLeaf(t.LastLeaf(p)); ok {
			skip := t.IsWhiteSpaceWithNewline(next) || t.Kind(next) == COMMA || parentKind(t, next) == DOT_QUALIFIED_EXPRESSION
			if !skip && parentKind(t, next) == BINARY_EXPRESSION {
				if s, ok := t.NextSibling(next); ok && t.Kind(s) == OPERATION_REFERENCE {
					skip = true
				}
			}
			if !skip {
				ctx.emitFix(st, t.Start(next), "Expected newline after multiline string template", func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, next, r.ic.childIndentOf(t, p))}
				})
			}
		}
	}
	if containsMixedIndentationCharacters(t.Str(st)) {
		ctx.emit(st, t.Start(st), "Indentation of multiline raw string literal should not contain both tab(s) and space(s)")
		return
	}
	r.indentTemplate(ctx, st, r.indentOf(t, st))
}

func (r *stringTemplateIndent) indentOf(t *Tree, n NodeID) string {
	w, hasW := t.KtPrevLeafMatching(n, t.IsWhiteSpaceWithNewline)
	after := ""
	if hasW {
		s := t.Str(w)
		after = s[strings.LastIndexByte(s, '\n')+1:]
	}
	if p, ok := t.KtPrevLeaf(n); ok == hasW && (!ok || p == w) {
		return after
	}
	return after + r.ic.indent
}

func (r *stringTemplateIndent) indentTemplate(ctx *FileContext, n NodeID, newIndent string) {
	t := ctx.Tree
	prefix := -1
	for _, l := range strings.Split(t.Str(n), "\n") {
		if strings.HasPrefix(l, rawStringQuotes) {
			continue
		}
		l = strings.TrimSuffix(l, rawStringQuotes)
		if isKtBlank(l) {
			continue
		}
		if k := ktIndentLength(l); prefix < 0 || k < prefix {
			prefix = k
		}
	}
	prefix = max(prefix, 0)
	// checkAndFixNewLineAfterOpeningQuotes
	if q, ok := t.FindChild(n, OPEN_QUOTE); ok {
		if f, ok := t.KtNextLeaf(q); ok && !isKtBlank(t.Str(f)) {
			ctx.emitFix(n, t.End(f), "Missing newline after the opening quotes of the raw string literal", func() []Edit {
				return []Edit{insertAt(t.Start(f), "\n"+newIndent)}
			})
		}
	}
	for it := range children(t, n) {
		if t.Kind(it) == OPEN_QUOTE || t.Str(it) == "\n" {
			continue
		}
		if p, ok := t.KtPrevLeaf(it); !ok || t.Str(p) != "\n" {
			continue
		}
		text := t.Str(it)
		beforeClosing := false
		if isKtBlank(text) {
			if s, ok := t.NextCodeSibling(it); ok && t.Kind(s) == CLOSING_QUOTE {
				beforeClosing = true
			}
		}
		indent, content := text, ""
		if !beforeClosing {
			indent, content = splitIndentAt(text, prefix)
		}
		expected := ""
		if beforeClosing || prefix > 0 {
			expected = newIndent
		}
		if i := strings.IndexByte(indent, r.wrongChar); i >= 0 {
			ctx.emitFix(n, t.Start(it)+uint32(i), "Unexpected '"+r.wrongDesc+"' character(s) in margin of multiline string", func() []Edit {
				f, ok := t.FirstChild(it)
				if !ok {
					return nil
				}
				return []Edit{replaceEdit(t, f, expected+content)}
			})
		} else if indent != expected {
			ctx.emitFix(n, t.Start(it)+uint32(len(indent)), "Unexpected indent of raw string literal", func() []Edit {
				if t.Kind(it) == CLOSING_QUOTE {
					return []Edit{insertAt(t.Start(it), expected)}
				}
				return []Edit{replaceEdit(t, t.FirstLeaf(it), expected+content)}
			})
		}
	}
	// checkAndFixNewLineBeforeClosingQuotes
	if c, ok := t.LastChild(n); ok {
		if l, ok := t.KtPrevLeaf(c); ok && !isKtBlank(t.Str(l)) {
			ctx.emitFix(n, t.End(l), "Missing newline before the closing quotes of the raw string literal", func() []Edit {
				return []Edit{insertAt(t.End(l), "\n"+newIndent)}
			})
		}
	}
}

var ktOperatorSet = []string{"unaryPlus", "unaryMinus", "not", "inc", "dec", "plus", "minus", "times", "div", "rem", "mod", "rangeTo", "rangeUntil",
	"contains", "get", "set", "invoke", "assign", "plusAssign", "minusAssign", "timesAssign", "divAssign", "modAssign",
	"equals", "compareTo", "iterator", "getValue", "setValue"}

// noUnusedImports records only the references an import can match: its imported name, or a
// suffix after a '.' of its path (the direct-call check of static imports). refs maps each such
// text to refDirect (seen outside a dot-qualified expression) and/or refQualified.
const (
	refDirect    = 1
	refQualified = 2
)

func noUnusedImports(ctx *FileContext) {
	t := ctx.Tree
	importNodes := ctx.Nodes(IMPORT_DIRECTIVE)
	if len(importNodes) == 0 {
		return
	}
	type imp struct {
		path importPath
		node NodeID
	}
	var imports []imp
	foundBy := len(ctx.Nodes(BY_KEYWORD)) > 0
	pkg := ""
	if ps := ctx.Nodes(PACKAGE_DIRECTIVE); len(ps) > 0 {
		var b strings.Builder
		for d, end := ps[0], t.SubtreeEnd(ps[0]); d < end; d++ {
			switch t.Kind(d) {
			case IDENTIFIER:
				b.WriteString(strings.Trim(t.Str(d), "`"))
			case DOT:
				if b.Len() > 0 {
					b.WriteByte('.')
				}
			}
		}
		pkg = b.String()
	}
	for _, n := range importNodes {
		p, ok := ktImportPath(t, n)
		if !ok {
			continue
		}
		dup := false
		for _, o := range imports {
			if o.path.pathStr == p.pathStr && o.path.hasAlias == p.hasAlias && o.path.alias == p.alias {
				dup = true
				break
			}
		}
		if dup {
			ctx.emitFix(n, t.Start(n), "Unused import", func() []Edit { return []Edit{removeEdit(t, n)} })
		} else {
			imports = append(imports, imp{p, n})
		}
	}
	normalized := make([]string, len(imports))
	names := make([]string, len(imports))
	refs := make(map[string]uint8, 4*len(imports))
	for i, im := range imports {
		p := strings.TrimSpace(strings.ReplaceAll(im.path.pathStr, "`", ""))
		normalized[i] = p
		for j := 0; j < len(p); j++ {
			if p[j] == '.' {
				refs[p[j+1:]] = 0
			}
		}
		name := im.path.alias
		if !im.path.hasAlias {
			name = im.path.pathStr[strings.LastIndexByte(im.path.pathStr, '.')+1:]
		}
		names[i] = strings.TrimSpace(strings.ReplaceAll(name, "`", ""))
		refs[names[i]] = 0
	}
	see := func(text string, flag uint8) {
		if f, ok := refs[text]; ok {
			refs[text] = f | flag
		}
	}
	see("*", refDirect)
	var parents []string
	for _, n := range ctx.Nodes(DOT_QUALIFIED_EXPRESSION) {
		if e, ok := staticImportWithExistingParentImport(t, n, normalized); ok {
			parents = append(parents, e)
		}
	}
	for _, n := range ctx.Nodes(DOC_COMMENT) {
		for _, link := range kdocMarkdownLinks(t.Str(n)) {
			link = strings.TrimSpace(strings.ReplaceAll(link, "`", ""))
			first := link
			if i := strings.IndexByte(link, '.'); i >= 0 {
				first = link[:i]
			}
			see(first, refDirect)
			see(link[strings.LastIndexByte(link, '.')+1:], refDirect)
		}
	}
	inImport := func(n NodeID) bool {
		i := sort.Search(len(importNodes), func(i int) bool { return importNodes[i] >= n })
		return i > 0 && n < t.SubtreeEnd(importNodes[i-1])
	}
	for _, k := range []Kind{REFERENCE_EXPRESSION, OPERATION_REFERENCE} {
		for _, n := range ctx.Nodes(k) {
			id, ok := t.FindChild(n, IDENTIFIER)
			if !ok || inImport(n) {
				continue
			}
			text := t.Str(id)
			if strings.TrimSpace(text) == "" {
				continue
			}
			if strings.IndexByte(text, '`') >= 0 {
				text = strings.ReplaceAll(text, "`", "")
			}
			text = strings.TrimSpace(text)
			if _, ok := refs[text]; !ok {
				continue
			}
			flag := uint8(refDirect)
			if isParentDotQualifiedExpression(t, n) {
				flag = refQualified
			}
			see(text, flag)
		}
	}
	var removed []NodeID
	for _, parent := range parents {
		for i, im := range imports {
			p := normalized[i]
			if !strings.HasSuffix(p, "."+parent) {
				continue
			}
			direct := false
			for j := 0; j < len(p) && !direct; j++ {
				direct = p[j] == '.' && refs[p[j+1:]]&refDirect != 0
			}
			if direct {
				continue
			}
			if !containsNode(removed, im.node) {
				removed = append(removed, im.node)
			}
			n := im.node
			ctx.emitFix(n, t.Start(n), "Unused import", func() []Edit { return removeImportDirective(t, n) })
		}
	}
	pkgChars := utf8.RuneCountInString(pkg)
	for i, im := range imports {
		if containsNode(removed, im.node) {
			continue
		}
		p := normalized[i]
		samePackage := !im.path.hasAlias && (pkg == "" || strings.HasPrefix(p, pkg+"."))
		if samePackage {
			n := 0
			for _, c := range p {
				if n > pkgChars && c == '.' {
					samePackage = false
					break
				}
				n++
			}
		}
		if samePackage || im.path.isAllUnder {
			continue
		}
		name := names[i]
		if refs[name] == 0 && !contains(ktOperatorSet, name) && !isComponentN(name) && !(strings.HasSuffix(p, ".provideDelegate") && foundBy) {
			n := im.node
			ctx.emitFix(n, t.Start(n), "Unused import", func() []Edit { return removeImport(t, n) })
		}
	}
}

func containsNode(list []NodeID, n NodeID) bool {
	for _, x := range list {
		if x == n {
			return true
		}
	}
	return false
}

func isComponentN(name string) bool {
	d, ok := strings.CutPrefix(name, "component")
	if !ok || d == "" {
		return false
	}
	for i := 0; i < len(d); i++ {
		if d[i] < '0' || d[i] > '9' {
			return false
		}
	}
	return true
}

func isParentDotQualifiedExpression(t *Tree, n NodeID) bool {
	target := n
	if p, ok := t.ParentOK(n); ok && t.Kind(p) == CALL_EXPRESSION {
		target = p
	}
	dqe, ok := t.ParentOK(target)
	if !ok || t.Kind(dqe) != DOT_QUALIFIED_EXPRESSION {
		return false
	}
	afterDot := false
	for c := range children(t, dqe) {
		if k := t.Kind(c); k == DOT || k == SAFE_ACCESS {
			afterDot = true
		} else if afterDot && !k.IsToken() {
			return c == target
		}
	}
	return false
}

func staticImportWithExistingParentImport(t *Tree, n NodeID, imports []string) (string, bool) {
	text := t.Str(n)
	if !strings.Contains(text[strings.LastIndexByte(text, '.')+1:], "(") {
		return "", false
	}
	call := text
	if i := strings.LastIndexByte(text, '('); i >= 0 {
		call = text[:i]
	}
	if r, _ := utf8.DecodeRuneInString(call); call != "" && !(r >= 'A' && r <= 'Z') {
		return "", false
	}
	suffix := "." + call
	for _, p := range imports {
		if !strings.HasSuffix(p, suffix) {
			continue
		}
		prefix := p
		if i := strings.Index(p, call); i >= 0 {
			prefix = p[:i]
		}
		count := 0
		for _, o := range imports {
			if strings.HasPrefix(o, prefix) {
				count++
			}
		}
		if count > 1 {
			return call, true
		}
	}
	return "", false
}

func removeImport(t *Tree, n NodeID) []Edit {
	edits := []Edit{removeEdit(t, n)}
	next, ok := t.NextSibling(n)
	switch {
	case !ok:
		if ws, ok := t.KtNextLeaf(t.LastLeaf(n)); ok && t.IsWhiteSpaceWithNewline(ws) {
			if _, ok := t.KtPrevLeaf(n); !ok {
				edits = append(edits, removeEdit(t, ws))
			} else {
				s := t.Str(ws)
				after := s[strings.IndexByte(s, '\n')+1:]
				if strings.TrimSpace(after) != "" {
					edits = append(edits, replaceEdit(t, ws, after))
				}
			}
		}
	case t.IsWhiteSpaceWithNewline(next):
		edits = append(edits, removeEdit(t, next))
	}
	return edits
}

func removeImportDirective(t *Tree, n NodeID) []Edit {
	edits := []Edit{removeEdit(t, n)}
	var ws NodeID
	ok := false
	p, hasP := t.ParentOK(n)
	first, hasFirst := NodeID(0), false
	last, hasLast := NodeID(0), false
	if hasP {
		first, hasFirst = t.FirstChild(p)
		last, hasLast = t.LastChild(p)
	}
	switch {
	case hasFirst && first == n:
		ws, ok = t.NextSibling(n)
	case hasLast && last == n:
		ws, ok = t.PrevSibling(n)
	default:
		ws, ok = t.KtNextLeaf(t.LastLeaf(n))
	}
	if ok && t.IsWhiteSpaceWithNewline(ws) {
		edits = append(edits, removeEdit(t, ws))
	}
	return edits
}

// kdocMarkdownLinks are the texts of KDoc MARKDOWN_LINK tokens, ignoring code spans and fenced
// code blocks.
func kdocMarkdownLinks(text string) []string {
	var links []string
	inFence := false
	for _, line := range strings.Split(text, "\n") {
		content := strings.TrimLeftFunc(strings.TrimLeft(strings.TrimLeftFunc(line, unicode.IsSpace), "*"), unicode.IsSpace)
		if strings.HasPrefix(content, "```") || strings.HasPrefix(content, "~~~") {
			inFence = !inFence
			continue
		}
		if inFence {
			continue
		}
		i := 0
		if tag, ok := strings.CutPrefix(content, "@"); ok {
			nameLen := strings.IndexFunc(tag, func(c rune) bool { return isUnicodeWhiteSpace(c) || c == '[' })
			if nameLen < 0 {
				nameLen = len(tag)
			}
			subject := strings.TrimLeft(tag[nameLen:], " \t\f")
			start := len(line) - len(subject)
			if strings.HasPrefix(subject, "[") {
				if l, ok := qualifiedNameLen(subject[1:]); ok && strings.HasPrefix(subject[1+l:], "]") {
					links = append(links, line[start:start+l+2])
					i = start + l + 2
				}
			} else if l, ok := qualifiedNameLen(subject); ok {
				links = append(links, line[start:start+l])
				i = start + l
			}
		}
		inCode := false
		for i < len(line) {
			switch {
			case line[i] == '`' && !inCode && !(i > 0 && line[i-1] == '['):
				inCode = true
				i++
			case line[i] == '`' && inCode:
				inCode = false
				i++
			case line[i] == '[' && !inCode:
				if l, ok := qualifiedNameLen(line[i+1:]); ok {
					if after, ok := strings.CutPrefix(line[i+1+l:], "]"); ok && !strings.HasPrefix(after, "(") && !strings.HasPrefix(after, "[") {
						links = append(links, line[i:i+l+2])
						i += l + 2
						continue
					}
				}
				i++
			default:
				i++
			}
		}
	}
	for i, l := range links {
		if strings.HasPrefix(l, "[") && strings.HasSuffix(l, "]") && len(l) >= 2 {
			links[i] = l[1 : len(l)-1]
		}
	}
	return links
}

func qualifiedNameLen(s string) (int, bool) {
	pos, ok := kdocIdentifierLen(s)
	if !ok {
		return 0, false
	}
	for strings.HasPrefix(s[pos:], ".") {
		pos++
		if l, ok := kdocIdentifierLen(s[pos:]); ok {
			pos += l
		}
	}
	return pos, true
}

func kdocIdentifierLen(s string) (int, bool) {
	if rest, ok := strings.CutPrefix(s, "`"); ok {
		end := strings.IndexAny(rest, "`\n")
		if end <= 0 || rest[end] != '`' {
			return 0, false
		}
		return end + 2, true
	}
	first, size := utf8.DecodeRuneInString(s)
	if size == 0 || !(isRustAlphabetic(first) || first == '_' || first == '$') {
		return 0, false
	}
	for i, c := range s[size:] {
		if !(isRustAlphanumeric(c) || c == '_' || c == '$') {
			return size + i, true
		}
	}
	return len(s), true
}

// isRustAlphabetic is Rust's char::is_alphabetic (the Alphabetic property).
func isRustAlphabetic(r rune) bool {
	return unicode.In(r, unicode.L, unicode.Nl, unicode.Other_Alphabetic)
}
