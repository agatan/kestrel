package lint

// Comment and file access for custom rules (Tier 1 `comment:`/`kdoc:`/`file:` matchers, the
// script API's node.comments and ctx.file). Comments are trivia tokens of the tree; which
// comments belong to a node is computed from the token stream around the node's first and last
// significant tokens, independent of where the parser bound the comment tokens. String
// templates hold no comment tokens, so `//` inside a string literal is never a comment.

import (
	"path"
	"path/filepath"
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// isAttachableComment: an EOL, block or KDoc comment (shebangs are not comments here).
func isAttachableComment(k Kind) bool {
	return k == EOL_COMMENT || k == BLOCK_COMMENT || k == DOC_COMMENT
}

// prevToken is the token before id in the text (none at the start).
func prevToken(t *Tree, id NodeID) NodeID {
	for p := int(id) - 1; p >= 0; p-- {
		if t.Kind(NodeID(p)).IsToken() {
			return NodeID(p)
		}
	}
	return none
}

// nextToken is the token after id in the text (none at the end).
func nextToken(t *Tree, id NodeID) NodeID {
	for p := int(id) + 1; p < t.Len(); p++ {
		if t.Kind(NodeID(p)).IsToken() {
			return NodeID(p)
		}
	}
	return none
}

// significantTokens are the first and last non-trivia tokens of n (none, none: only trivia).
func significantTokens(t *Tree, n NodeID) (NodeID, NodeID) {
	end := t.SubtreeEnd(n)
	first, last := none, none
	for id := n; id < end; id++ {
		if k := t.Kind(id); k.IsToken() && !k.IsTrivia() {
			if first == none {
				first = id
			}
			last = id
		}
	}
	return first, last
}

// startsLine: only spaces and tabs precede offset on its line.
func startsLine(text []byte, offset uint32) bool {
	for i := int(offset) - 1; i >= 0; i-- {
		switch text[i] {
		case '\n':
			return true
		case ' ', '\t', '\r', '\f':
		default:
			return false
		}
	}
	return true
}

// leadingComments are the comments directly before n, in text order: walking back from n's
// first significant token over whitespace and comments, a comment is taken when it is on n's
// line or starts its own line, and the walk stops at code, at a comment that ends a code line,
// and at more than maxBlankLines blank lines.
func leadingComments(t *Tree, n NodeID, maxBlankLines int) []NodeID {
	first, _ := significantTokens(t, n)
	if first == none {
		return nil
	}
	text := t.Text()
	var out []NodeID
	sawNewline := false
	for p := prevToken(t, first); p != none; p = prevToken(t, p) {
		k := t.Kind(p)
		if k == WHITE_SPACE {
			nl := strings.Count(t.Str(p), "\n")
			if nl-1 > maxBlankLines {
				break
			}
			sawNewline = sawNewline || nl > 0
			continue
		}
		if !isAttachableComment(k) || (sawNewline && !startsLine(text, t.Start(p))) {
			break
		}
		out = append(out, p)
	}
	for i, j := 0, len(out)-1; i < j; i, j = i+1, j-1 {
		out[i], out[j] = out[j], out[i]
	}
	return out
}

// trailingComments are the comments after n's last significant token on the same line (a
// separating `,` or `;` is skipped); a comment that spans lines is the last one.
func trailingComments(t *Tree, n NodeID) []NodeID {
	_, last := significantTokens(t, n)
	if last == none {
		return nil
	}
	var out []NodeID
	for p := nextToken(t, last); p != none; p = nextToken(t, p) {
		switch k := t.Kind(p); {
		case k == WHITE_SPACE:
			if strings.ContainsRune(t.Str(p), '\n') {
				return out
			}
		case k == COMMA || k == SEMICOLON:
			if len(out) > 0 {
				return out
			}
		case isAttachableComment(k):
			out = append(out, p)
			if strings.ContainsRune(t.Str(p), '\n') {
				return out
			}
		default:
			return out
		}
	}
	return out
}

// kdocOfNode is the KDoc of n: the declaration's doc comment, else the closest KDoc among the
// leading comments (none: no KDoc).
func kdocOfNode(t *Tree, n NodeID) NodeID {
	if isDeclaration(t.Kind(n)) {
		if d := docComment(t, n); d != none {
			return d
		}
	}
	leading := leadingComments(t, n, 0)
	for i := len(leading) - 1; i >= 0; i-- {
		if t.Kind(leading[i]) == DOC_COMMENT {
			return leading[i]
		}
	}
	return none
}

// fileComments are all comments of the file in text order.
func fileComments(t *Tree) []NodeID {
	var out []NodeID
	for id := 0; id < t.Len(); id++ {
		if isAttachableComment(t.Kind(NodeID(id))) {
			out = append(out, NodeID(id))
		}
	}
	return out
}

// commentKindName is the script API's Comment.kind.
func commentKindName(k Kind) string {
	switch k {
	case EOL_COMMENT:
		return "line"
	case BLOCK_COMMENT:
		return "block"
	}
	return "kdoc"
}

// attachedCommentContent is the comment's text without its markers (`//`, `/*`, `*/`, and the leading
// `*` of KDoc lines), trimmed.
func attachedCommentContent(t *Tree, c NodeID) string {
	s := t.Str(c)
	switch t.Kind(c) {
	case EOL_COMMENT:
		return strings.TrimSpace(strings.TrimPrefix(s, "//"))
	case BLOCK_COMMENT:
		return strings.TrimSpace(strings.TrimSuffix(strings.TrimPrefix(s, "/*"), "*/"))
	}
	s = strings.TrimSuffix(strings.TrimPrefix(s, "/**"), "*/")
	lines := strings.Split(s, "\n")
	for i, l := range lines {
		l = strings.TrimLeft(l, " \t\r")
		if r, ok := strings.CutPrefix(l, "*"); ok {
			l = strings.TrimPrefix(r, " ")
		}
		lines[i] = strings.TrimRight(l, " \t\r")
	}
	return strings.TrimSpace(strings.Join(lines, "\n"))
}

// kdocTag is a block tag of a KDoc (`@property name text`).
type kdocTag struct {
	tag, subject, text string
	hasSubject         bool
}

// kdocSummaryAndTags are the content before the first tag and the tags of a KDoc comment.
func kdocSummaryAndTags(ctx *FileContext, doc NodeID) (string, []kdocTag) {
	d := ctx.kdoc(doc)
	var summary string
	var tags []kdocTag
	for i, s := range d.Sections() {
		if i == 0 {
			if _, ok := s.firstTag(); !ok {
				summary = strings.TrimSpace(s.Content())
			}
		}
		for _, tg := range s.Tags() {
			name, ok := tg.Name()
			if !ok {
				continue
			}
			subject, hasSubject := tg.SubjectName()
			tags = append(tags, kdocTag{tag: name, subject: subject, hasSubject: hasSubject, text: strings.TrimSpace(tg.Content())})
		}
	}
	return summary, tags
}

// fileInfo is what rules see of the linted file (ctx.file, `file:`).
type fileInfo struct {
	// relPath: detekt's "./"-prefixed path (includes/excludes globs); path: repo-relative with
	// '/' separators.
	relPath, path, name, extension string
}

func fileInfoOf(ctx *FileContext) fileInfo {
	rel := filepath.ToSlash(ctx.RelPath)
	p := strings.TrimPrefix(rel, "./")
	if strings.HasPrefix(p, "/") {
		rel = p
	}
	name := path.Base(filepath.ToSlash(ctx.Path))
	return fileInfo{relPath: rel, path: p, name: name, extension: strings.TrimPrefix(filepath.Ext(name), ".")}
}

// isScriptFile: a Kotlin script (.kts).
func (f fileInfo) isScript() bool { return f.extension == "kts" }

// fileImport is an import directive of the file.
type fileImport struct {
	fqName, alias string
	hasAlias      bool
	star          bool
}

func fileImports(t *Tree, kinds *KindIndex) []fileImport {
	var out []fileImport
	for _, d := range kinds.Get(IMPORT_DIRECTIVE) {
		fq, ok := importedFqName(t, d)
		if !ok {
			continue
		}
		imp := fileImport{fqName: fq, star: child(t, d, MUL) != none}
		if a := child(t, d, IMPORT_ALIAS); a != none {
			if id := child(t, a, IDENTIFIER); id != none {
				imp.alias, imp.hasAlias = unquote(t.Str(id)), true
			}
		}
		out = append(out, imp)
	}
	return out
}
