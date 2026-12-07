package lint

// The detekt style rules without type resolution, part 8 (see rules_style1.go).

import (
	"strings"
	"unicode"

	. "github.com/agatan/kestrel/internal/syntax"
)

func init() {
	register("ForbiddenComment", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		vs, err := valuesWithReason(meta, cfg, "comments", []ValueWithReason{
			{Value: "FIXME:", Reason: "Forbidden FIXME todo marker in comment, please fix the problem.", HasReason: true},
			{Value: "STOPSHIP:", Reason: "Forbidden STOPSHIP todo marker in comment, please address the problem before shipping the code.", HasReason: true},
			{Value: "TODO:", Reason: "Forbidden TODO todo marker in comment, please do the changes.", HasReason: true},
		})
		if err != nil {
			return nil, err
		}
		type forbidden struct {
			re  *JavaRegex
			msg string
		}
		var comments []forbidden
		for _, v := range vs {
			// toRegex(setOf(DOT_MATCHES_ALL, MULTILINE))
			r, err := NewJavaRegex("(?sm)" + v.Value)
			if err != nil {
				return nil, invalidRegexConfig(meta, "comments", "invalid regex "+v.Value+": "+err.Error(), err)
			}
			msg := strings.ReplaceAll("This comment contains '%s' that has been defined as forbidden.", "%s", v.Value)
			if v.HasReason {
				msg = v.Reason
			}
			comments = append(comments, forbidden{r, msg})
		}
		var allowed *JavaRegex
		if a := cfg.String("allowedPatterns", ""); a != "" {
			r, err := NewJavaRegex(a)
			if err != nil {
				return nil, invalidRegexConfig(meta, "allowedPatterns", "invalid regex: "+err.Error(), err)
			}
			allowed = r
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			check := func(text string, element NodeID, start, end uint32) {
				if allowed != nil && allowed.ContainsMatchIn(text) {
					return
				}
				for _, c := range comments {
					if c.re.ContainsMatchIn(text) {
						ctx.ReportRange(element, start, end, c.msg)
					}
				}
			}
			// visitComment: EOL/block/shebang comments (a KDoc is not visited as a PsiComment).
			for _, kind := range []Kind{EOL_COMMENT, BLOCK_COMMENT, SHEBANG_COMMENT} {
				for _, c := range ctx.Nodes(kind) {
					check(commentContent(t.Str(c)), ktElementOrParent(t, c), t.Start(c), t.End(c))
				}
			}
			// visitKtFile: every KDocSection.
			for _, doc := range ctx.Nodes(DOC_COMMENT) {
				element := ktElementOrParent(t, doc)
				for _, s := range ctx.kdoc(doc).Sections() {
					start, end := s.Range()
					check(s.Content(), element, start, end)
				}
			}
		}), nil
	})

	register("StringShouldBeRawString", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		maxEscaped := cfg.Int("maxEscapedCharacterCount", 2)
		ignored := cfg.StringList("ignoredCharacters", nil)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, template := range ctx.Nodes(STRING_TEMPLATE) {
				if call := strictParentOfKinds(t, template, CALL_EXPRESSION); call != none {
					if c := calleeExpression(t, call); c != none && (t.Str(c) == "replaceIndent" || t.Str(c) == "prependIndent") {
						continue
					}
				}
				if isOnlyEscapedQuotes(t.Str(template)) {
					continue
				}
				exprParent := none
				for a := range ancestors(t, template) {
					if t.Kind(a) != PARENTHESIZED {
						exprParent = a
						break
					}
				}
				root := rawStringRootExpression(t, template)
				// (the expression parent may be the file, the root: none here, never binary)
				if exprParent != none && t.Kind(exprParent) == BINARY_EXPRESSION && (root == none || !isPivotElement(t, template, root)) {
					continue
				}
				escapes := 0
				if root != none {
					var strs []NodeID
					strs = stringSequence(t, root, strs)
					for _, s := range strs {
						text := t.Str(s)
						if strings.HasPrefix(text, `"""`) && strings.HasSuffix(text, `"""`) {
							continue
						}
						for _, e := range escapeChars(text) {
							if !contains(ignored, e) {
								escapes++
							}
						}
					}
				}
				if int64(escapes) > maxEscaped {
					r := root
					if r == none {
						r = template
					}
					ctx.Report(r, "String with escape characters should be converted to raw string")
				}
			}
		}), nil
	})

	register("MaxLineLength", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &maxLineLength{
			max:            int(max(cfg.Int("maxLineLength", 120), 0)),
			excludePackage: cfg.Bool("excludePackageStatements", true),
			excludeImport:  cfg.Bool("excludeImportStatements", true),
			excludeComment: cfg.Bool("excludeCommentStatements", false),
			excludeRaw:     cfg.Bool("excludeRawStrings", true),
		}
		ref, err := NewJavaRegex(`\[[A-Za-z0-9_|.]*\][.,]?$`)
		if err != nil {
			return nil, err
		}
		r.kotlinReferenceURL = ref
		return r, nil
	})
}

// commentContent is detekt's String.getCommentContent().
func commentContent(text string) string {
	if rest, ok := strings.CutPrefix(text, "//"); ok {
		return strings.TrimPrefix(rest, " ")
	}
	trimmed := text
	if strings.Contains(text, "\n") {
		ls := kotlinLines(text)
		rest := make([]string, 0, len(ls)-1)
		for _, l := range ls[1:] {
			rest = append(rest, l.text)
		}
		trimmed = ls[0].text + "\n" + kotlinTrimIndent(strings.Join(rest, "\n"))
	}
	var lines []string
	started := false
	for _, l := range kotlinLines(trimmed) {
		full := l.text
		ts := strings.TrimLeftFunc(full, unicode.IsSpace)
		without := full
		if r, ok := strings.CutPrefix(ts, "/*"); ok {
			without = strings.TrimPrefix(r, " ")
		} else if strings.HasPrefix(ts, "*") && !strings.HasPrefix(ts, "*/") {
			without = strings.TrimPrefix(ts[1:], " ")
		}
		if r, ok := strings.CutSuffix(without, "*/"); ok {
			without = strings.TrimSuffix(r, " ")
		}
		if !started && without == "" {
			continue
		}
		started = true
		lines = append(lines, without)
	}
	return strings.Join(lines, "\n")
}

// isOnlyEscapedQuotes is the full match of "(?:\\")*".
func isOnlyEscapedQuotes(text string) bool {
	if len(text) < 2 || text[0] != '"' || text[len(text)-1] != '"' {
		return false
	}
	inner := text[1 : len(text)-1]
	if len(inner)%2 != 0 {
		return false
	}
	for i := 0; i < len(inner); i += 2 {
		if inner[i:i+2] != `\"` {
			return false
		}
	}
	return true
}

// escapeChars are the non-overlapping matches of \\[t"\\n], left to right.
func escapeChars(text string) []string {
	var out []string
	for i := 0; i+1 < len(text); {
		if text[i] == '\\' && strings.IndexByte(`t"\n`, text[i+1]) >= 0 {
			out = append(out, text[i:i+2])
			i += 2
			continue
		}
		i++
	}
	return out
}

// rawStringRootExpression is getRootExpression.
func rawStringRootExpression(t *Tree, template NodeID) NodeID {
	isChain := func(id NodeID) bool { k := t.Kind(id); return k == BINARY_EXPRESSION || k == PARENTHESIZED }
	for e, ok := template, true; ok; e, ok = t.ParentOK(e) {
		if !(isChain(e) || t.Kind(e) == STRING_TEMPLATE) {
			continue
		}
		if p, hasP := t.ParentOK(e); !hasP || !isChain(p) {
			return deparenthesize(t, e)
		}
	}
	return none
}

func isPivotElement(t *Tree, template, root NodeID) bool {
	pivot := mostElement(t, root, true)
	if t.Kind(pivot) != STRING_TEMPLATE {
		pivot = mostElement(t, root, false)
	}
	return pivot == template
}

func mostElement(t *Tree, e NodeID, left bool) NodeID {
	for t.Kind(e) == BINARY_EXPRESSION {
		c := binaryRight(t, e)
		if left {
			c = binaryLeft(t, e)
		}
		if c == none {
			break
		}
		e = deparenthesize(t, c)
	}
	return e
}

func stringSequence(t *Tree, e NodeID, out []NodeID) []NodeID {
	switch t.Kind(e) {
	case STRING_TEMPLATE:
		out = append(out, e)
	case BINARY_EXPRESSION:
		if l := binaryLeft(t, e); l != none {
			out = stringSequence(t, deparenthesize(t, l), out)
		}
		if r := binaryRight(t, e); r != none {
			out = stringSequence(t, deparenthesize(t, r), out)
		}
	}
	return out
}

type maxLineLength struct {
	max                                                       int
	excludePackage, excludeImport, excludeComment, excludeRaw bool
	kotlinReferenceURL                                        *JavaRegex
}

func (r *maxLineLength) Check(ctx *FileContext) {
	t := ctx.Tree
	for l := range kotlinLineSeq(t.Str(RootNode)) {
		if len(l.text) <= r.max || r.isValidLine(t, l.start, l.text) {
			continue
		}
		n := uint32(len(l.text))
		// findFirstMeaningfulKtElementInParents(...) ?: file
		element := RootNode
		for _, e := range ktElementsInParents(t, l.start, n) {
			if strings.TrimFunc(t.Str(e), func(c rune) bool { return unicode.IsSpace(c) || c == '"' }) != "" {
				element = e
				break
			}
		}
		ctx.ReportRange(element, l.start, l.start+n, "Line detected, which is longer than the defined maximum line length in the code style.")
	}
}

func (r *maxLineLength) isValidLine(t *Tree, offset uint32, line string) bool {
	if UTF16Len(line) <= r.max {
		return true
	}
	ts := strings.TrimLeftFunc(line, unicode.IsSpace)
	if (r.excludePackage && strings.HasPrefix(ts, "package ")) || (r.excludeImport && strings.HasPrefix(ts, "import ")) ||
		(r.excludeComment && (strings.HasPrefix(ts, "//") || strings.HasPrefix(ts, "/*") || strings.HasPrefix(ts, "*"))) ||
		(r.excludeRaw && containsRawString(t, offset, line)) {
		return true
	}
	trimmedEnd := strings.TrimRightFunc(line, unicode.IsSpace)
	last := trimmedEnd[strings.LastIndexAny(trimmedEnd, " \t\n\x0b\x0c\r")+1:]
	return isJavaURL(last) || matchesMarkdownURL(trimmedEnd) || r.kotlinReferenceURL.ContainsMatchIn(trimmedEnd)
}

// containsRawString is findKtElementInParents(...).sortedBy { it.textOffset }.lastOrNull()?.isInsideRawString()
// (which checks for any string template).
func containsRawString(t *Tree, offset uint32, line string) bool {
	es := ktElementsInParents(t, offset, uint32(len(line)))
	if len(es) == 0 {
		return false
	}
	// The last of a stable sort by textOffset: the last element with the largest offset.
	last := es[0]
	for _, e := range es[1:] {
		if textOffset(t, e) >= textOffset(t, last) {
			last = e
		}
	}
	return t.Kind(last) == STRING_TEMPLATE || strictParentOfKinds(t, last, STRING_TEMPLATE) != none
}

// isJavaURL approximates java.net.URL(spec).toURI() succeeding.
func isJavaURL(spec string) bool {
	colon := strings.IndexByte(spec, ':')
	if colon < 0 {
		return false
	}
	protocol := strings.ToLower(spec[:colon])
	switch protocol {
	case "http", "https", "ftp", "file", "jar", "mailto", "jrt":
	default:
		return false
	}
	rest := spec[colon+1:]
	if rest == "" || rest == "//" || (protocol == "jar" && !strings.Contains(rest, "!/")) {
		return false
	}
	authorityEnd := 0
	if a, ok := strings.CutPrefix(rest, "//"); ok {
		e := strings.IndexAny(a, "/?#")
		if e < 0 {
			e = len(a)
		}
		authorityEnd = 2 + e
	}
	seenFragment := false
	for i := 0; i < len(rest); {
		c := rest[i]
		switch {
		case isASCIILetter(c) || ('0' <= c && c <= '9'):
		case strings.IndexByte("-_.!~*'();/?:@&=+$,", c) >= 0:
		case (c == '[' || c == ']') && i < authorityEnd:
		case c == '#' && !seenFragment:
			seenFragment = true
		case c == '%':
			if !(i+2 < len(rest) && isHex(rest[i+1]) && isHex(rest[i+2])) {
				return false
			}
			i += 3
			continue
		case c >= 0x80:
			r, n := decodeRune(rest[i:])
			if unicode.IsControl(r) || unicode.Is(unicode.White_Space, r) {
				return false
			}
			i += n
			continue
		default:
			return false
		}
		i++
	}
	return true
}

func isJavaSpace(c byte) bool {
	return c == ' ' || c == '\t' || c == '\n' || c == 0x0b || c == 0x0c || c == '\r'
}

// matchesMarkdownURL is containsMatchIn of detekt's lastArgumentMatchesMarkdownUrlSyntax regex
// \[.+\]\((?:(?!\s).)+(?:\s+TITLE)?\s*\)[.,]?$ (\s ASCII), without a backtracking engine: the
// tail after `](` is fixed by the final `)`, the url is the leading non-space run, and the title
// (quoted, or in parentheses) runs to the last non-space character.
func matchesMarkdownURL(line string) bool {
	end := len(line)
	if end > 0 && (line[end-1] == '.' || line[end-1] == ',') && end >= 2 && line[end-2] == ')' {
		if markdownTail(line, end-2) {
			return true
		}
	}
	return end > 0 && line[end-1] == ')' && markdownTail(line, end-1)
}

// markdownTail: some `[` .+ `](` url (ws+ title)? ws* ends at the `)` at closeAt. A line has no
// line breaks, so `.` matches every character.
func markdownTail(line string, closeAt int) bool {
	open := strings.IndexByte(line, '[')
	if open < 0 {
		return false
	}
	for j := open + 2; j+1 < closeAt; j++ {
		if line[j] != ']' || line[j+1] != '(' {
			continue
		}
		if markdownURLAndTitle(line[j+2 : closeAt]) {
			return true
		}
	}
	return false
}

func markdownURLAndTitle(r string) bool {
	u := 0
	for u < len(r) && !isJavaSpace(r[u]) {
		u++
	}
	if u == 0 {
		return false
	}
	rest := r[u:]
	// Without a title: ws* to the end.
	if strings.TrimLeft(rest, " \t\n\x0b\x0c\r") == "" {
		return true
	}
	// With a title: ws+ title ws*.
	title := strings.TrimRight(strings.TrimLeft(rest, " \t\n\x0b\x0c\r"), " \t\n\x0b\x0c\r")
	if len(rest) == 0 || !isJavaSpace(rest[0]) || title == "" {
		return false
	}
	switch q := title[0]; q {
	case '"', '\'':
		// q (non-q non-\ | \ any)* q
		if len(title) < 2 || title[len(title)-1] != q {
			return false
		}
		body := title[1 : len(title)-1]
		for i := 0; i < len(body); i++ {
			switch body[i] {
			case '\\':
				if i+1 >= len(body) {
					return false
				}
				i++
			case q:
				return false
			}
		}
		return true
	case '(':
		// \( [^(\\\n]* (\\. [^)\\\n]*)* \)
		if len(title) < 2 || title[len(title)-1] != ')' {
			return false
		}
		body := title[1 : len(title)-1]
		i := 0
		for i < len(body) && body[i] != '(' && body[i] != '\\' && body[i] != '\n' {
			i++
		}
		for i < len(body) {
			if body[i] != '\\' || i+1 >= len(body) || body[i+1] == '\n' {
				return false
			}
			i += 2
			for i < len(body) && body[i] != ')' && body[i] != '\\' && body[i] != '\n' {
				i++
			}
		}
		return true
	}
	return false
}

func decodeRune(s string) (rune, int) {
	for _, r := range s {
		n := len(string(r))
		return r, n
	}
	return 0, 1
}
