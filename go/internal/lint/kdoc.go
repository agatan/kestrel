package lint

// A small KDoc model: what the comment rules use from Kotlin's KDoc PSI (port of
// rules/detekt/comments/kdoc.rs). In the CST a KDoc is a single DOC_COMMENT token, so its inner
// structure is rebuilt by porting the Kotlin KDoc lexer and parser (Copyright JetBrains s.r.o.
// and Kotlin Programming Language contributors, Apache License 2.0; modified: translated to
// Rust, then to Go):
//   - compiler/psi/parser/src/org/jetbrains/kotlin/kdoc/lexer/KDoc.flex (_KDocLexer) and
//     KDocLexer.java (token merging),
//   - compiler/psi/parser/src/org/jetbrains/kotlin/kdoc/parser/KDocParser.java,
//   - compiler/psi/psi-api/src/org/jetbrains/kotlin/kdoc/psi/impl/{KDocTag,KDocSection}.kt and
//     parser/KDocKnownTag.kt,
//   - compiler/psi/psi-api/src/org/jetbrains/kotlin/psi/FindDocComment.kt.
//
// Approximations (as in the Rust port): identifier letters use Unicode's Alphabetic property / `_` / `$`
// instead of Java's isJavaIdentifierStart, and offsets are byte based.

import (
	"strings"
	"unicode"
	"unicode/utf8"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// docComment is KtDeclaration.docComment: the first KDoc among the declaration's children,
// looking into the modifier list too.
func docComment(t *Tree, decl NodeID) NodeID {
	for c := range children(t, decl) {
		switch t.Kind(c) {
		case DOC_COMMENT:
			return c
		case MODIFIER_LIST:
			if d := child(t, c, DOC_COMMENT); d != none {
				return d
			}
		}
	}
	return none
}

// docOwner is the declaration whose docComment is doc.
func docOwner(t *Tree, doc NodeID) NodeID {
	p := parent(t, doc)
	if p != none && t.Kind(p) == MODIFIER_LIST {
		p = parent(t, p)
	}
	if p != none && isDeclaration(t.Kind(p)) && docComment(t, p) == doc {
		return p
	}
	return none
}

// KnownTag is KDocKnownTag (0: unknown).
type KnownTag uint8

const (
	tagUnknown KnownTag = iota
	TagAuthor
	TagThrows
	TagException
	TagParam
	TagReceiver
	TagReturn
	TagSee
	TagSince
	TagConstructor
	TagProperty
	TagSample
	TagSuppress
)

var knownTagNames = []string{"", "AUTHOR", "THROWS", "EXCEPTION", "PARAM", "RECEIVER", "RETURN", "SEE", "SINCE", "CONSTRUCTOR", "PROPERTY", "SAMPLE", "SUPPRESS"}

// findKnownTag is KDocKnownTag.findByTagName (optional leading `@`, ASCII case-insensitive).
func findKnownTag(n string) KnownTag {
	n = strings.TrimPrefix(n, "@")
	for i, k := range knownTagNames[1:] {
		if asciiEqualFold(k, n) {
			return KnownTag(i + 1)
		}
	}
	return tagUnknown
}

func asciiEqualFold(a, b string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := 0; i < len(a); i++ {
		x, y := a[i], b[i]
		if 'A' <= x && x <= 'Z' {
			x += 'a' - 'A'
		}
		if 'A' <= y && y <= 'Z' {
			y += 'a' - 'A'
		}
		if x != y {
			return false
		}
	}
	return true
}

func (k KnownTag) isReferenceRequired() bool {
	switch k {
	case TagThrows, TagException, TagParam, TagSee, TagProperty, TagSample:
		return true
	}
	return false
}

func (k KnownTag) isSectionStart() bool { return k == TagConstructor || k == TagProperty }

type kdocTok uint8

const (
	ktStart kdocTok = iota
	ktEnd
	ktLeadingAsterisk
	ktText
	ktCodeBlockText
	ktCodeSpanText
	ktTagName
	ktMarkdownLink
	ktEscapedChar
	ktLPar
	ktRPar
	ktWhiteSpace
	ktBadCharacter
)

// isContent is KDocTokens.CONTENT_TOKENS.
func (k kdocTok) isContent() bool {
	switch k {
	case ktText, ktCodeBlockText, ktCodeSpanText, ktTagName, ktMarkdownLink, ktEscapedChar, ktLPar, ktRPar:
		return true
	}
	return false
}

type kdocToken struct {
	kind       kdocTok
	start, end uint32
}

type tagRange struct{ first, last int }

type sectionRange struct {
	first, last int
	emptyAt     uint32
	tags        []tagRange
}

// KDoc is a parsed KDoc (KDocImpl).
type KDoc struct {
	text     string
	base     uint32
	tokens   []kdocToken
	sections []sectionRange
}

// KDocSection is a KDocSection.
type KDocSection struct {
	doc *KDoc
	s   *sectionRange
}

// KDocTag is a KDocTag (not a section).
type KDocTag struct {
	doc *KDoc
	r   tagRange
}

// kdocChild is a child token index, or -1 for a nested tag.
type kdocChild = int

func kdocOf(t *Tree, doc NodeID) *KDoc { return parseKDoc(t.Str(doc), t.Start(doc)) }

func parseKDoc(text string, base uint32) *KDoc {
	var buf []kdocToken
	return parseKDocInto(text, base, &buf)
}

// parseKDocInto parses with the tokens appended to *arena (reused between the KDocs of a file;
// the KDoc keeps a sub-slice).
func parseKDocInto(text string, base uint32, arena *[]kdocToken) *KDoc {
	start := len(*arena)
	l := &kdocLexer{s: text}
	raw := l.runInto(*arena)
	tokens := mergeKDocTokensInPlace(text, raw[start:])
	*arena = raw[:start+len(tokens)]
	tokens = tokens[:len(tokens):len(tokens)]
	return &KDoc{text: text, base: base, tokens: tokens, sections: parseKDocSections(text, tokens)}
}

func (d *KDoc) Sections() []KDocSection {
	out := make([]KDocSection, len(d.sections))
	for i := range d.sections {
		out[i] = KDocSection{d, &d.sections[i]}
	}
	return out
}

func (d *KDoc) DefaultSection() KDocSection { return KDocSection{d, &d.sections[0]} }

func (d *KDoc) tokText(i int) string {
	tk := d.tokens[i]
	return d.text[tk.start:tk.end]
}

func (d *KDoc) kind(i int) kdocTok { return d.tokens[i].kind }

func (d *KDoc) rangeOf(first, last int, emptyAt uint32) (uint32, uint32) {
	if first >= last {
		return d.base + emptyAt, d.base + emptyAt
	}
	return d.base + d.tokens[first].start, d.base + d.tokens[last-1].end
}

// tagName is KDocTag.getName() of a tag starting at token first.
func (d *KDoc) tagName(first int) (string, bool) {
	if d.kind(first) != ktTagName {
		return "", false
	}
	return d.tokText(first)[1:], true
}

// children is childrenAfterTagName() of [first, last) (tags inside are single children).
func (d *KDoc) children(first, last int, tags []tagRange) []kdocChild {
	var out []kdocChild
	ti := 0
	for i := first; i < last; {
		if ti < len(tags) && tags[ti].first == i {
			out = append(out, -1)
			i = tags[ti].last
			ti++
		} else {
			out = append(out, i)
			i++
		}
	}
	isTok := func(c kdocChild, k kdocTok) bool { return c >= 0 && d.kind(c) == k }
	skip := 0
	for skip < len(out) && isTok(out[skip], ktTagName) {
		skip++
	}
	for skip < len(out) && isTok(out[skip], ktWhiteSpace) {
		skip++
	}
	return out[skip:]
}

// hasSubject is KDocTag.hasSubject.
func (d *KDoc) hasSubject(children []kdocChild, tag string, hasName bool) bool {
	return hasName && findKnownTag(tag).isReferenceRequired() && len(children) > 0 && children[0] >= 0 && d.kind(children[0]) == ktMarkdownLink
}

// content is KDocTag.getContent() of an element with the given children and name.
func (d *KDoc) content(children []kdocChild, tag string, hasName bool) string {
	if d.hasSubject(children, tag, hasName) {
		children = children[1:]
	}
	var builder, codeBlock strings.Builder
	inCodeBlock, contentStarted, afterAsterisk, indentedCodeBlock := false, false, false, false
	flush := func() {
		if inCodeBlock {
			builder.WriteString(trimCommonIndent(codeBlock.String(), indentedCodeBlock))
			codeBlock.Reset()
			inCodeBlock = false
		}
	}
	for _, c := range children {
		if c < 0 {
			break
		}
		kind := d.kind(c)
		text := d.tokText(c)
		textIndented := strings.HasPrefix(text, "    ") || strings.HasPrefix(text, "\t")
		if kind == ktCodeBlockText {
			indentedCodeBlock = (!inCodeBlock || indentedCodeBlock) && textIndented
			inCodeBlock = true
		} else if kind.isContent() {
			flush()
			indentedCodeBlock = false
		}
		target := &builder
		if inCodeBlock {
			target = &codeBlock
		}
		if kind.isContent() {
			if (!contentStarted || afterAsterisk) && !(inCodeBlock || textIndented) {
				text = strings.TrimLeftFunc(text, ktIsWhitespace)
			}
			target.WriteString(text)
			contentStarted, afterAsterisk = true, false
		}
		if kind == ktLeadingAsterisk {
			afterAsterisk = true
		}
		if kind == ktWhiteSpace && contentStarted {
			target.WriteString(strings.Repeat("\n", strings.Count(text, "\n")))
		}
	}
	flush()
	return strings.TrimRight(builder.String(), " \t")
}

// subjectName is getSubjectName() of an element with the given children and name.
func (d *KDoc) subjectName(children []kdocChild, tag string, hasName bool) (string, bool) {
	if !d.hasSubject(children, tag, hasName) {
		return "", false
	}
	text := d.tokText(children[0])
	// KDocLink.getLinkText(): strips enclosing brackets.
	if len(text) >= 2 && text[0] == '[' && text[len(text)-1] == ']' {
		text = text[1 : len(text)-1]
	}
	return text, true
}

// firstTag is the tag that is the section's first child, if any.
func (s KDocSection) firstTag() (KDocTag, bool) {
	if len(s.s.tags) > 0 && s.s.tags[0].first == s.s.first {
		return KDocTag{s.doc, s.s.tags[0]}, true
	}
	return KDocTag{}, false
}

func (s KDocSection) Range() (uint32, uint32) { return s.doc.rangeOf(s.s.first, s.s.last, s.s.emptyAt) }

// Content is KDocSection.getContent().
func (s KDocSection) Content() string {
	if t, ok := s.firstTag(); ok {
		return t.Content()
	}
	return s.doc.content(s.doc.children(s.s.first, s.s.last, s.s.tags), "", false)
}

// Tags are the KDocTag children of the section.
func (s KDocSection) Tags() []KDocTag {
	out := make([]KDocTag, len(s.s.tags))
	for i, r := range s.s.tags {
		out[i] = KDocTag{s.doc, r}
	}
	return out
}

// FindTagsByName is findTagsByName(name).
func (s KDocSection) FindTagsByName(n string) []KDocTag {
	var out []KDocTag
	for _, t := range s.Tags() {
		if tn, ok := t.Name(); ok && tn == n {
			out = append(out, t)
		}
	}
	return out
}

func (t KDocTag) Name() (string, bool) { return t.doc.tagName(t.r.first) }

func (t KDocTag) KnownTag() KnownTag {
	n, ok := t.Name()
	if !ok {
		return tagUnknown
	}
	return findKnownTag(n)
}

func (t KDocTag) SubjectName() (string, bool) {
	n, ok := t.Name()
	return t.doc.subjectName(t.doc.children(t.r.first, t.r.last, nil), n, ok)
}

func (t KDocTag) Content() string {
	n, ok := t.Name()
	return t.doc.content(t.doc.children(t.r.first, t.r.last, nil), n, ok)
}

func (t KDocTag) Text() string {
	s, e := t.Range()
	return t.doc.text[s-t.doc.base : e-t.doc.base]
}

func (t KDocTag) Range() (uint32, uint32) { return t.doc.rangeOf(t.r.first, t.r.last, 0) }

// ------------------------------------------------------------------ parser

// parseKDocSections is KDocParser with PsiBuilder's default edge binding (elements exclude
// leading and trailing whitespace tokens; lookahead skips whitespace).
func parseKDocSections(text string, toks []kdocToken) []sectionRange {
	n := len(toks)
	nextNonWS := func(i int) int {
		for i < n && toks[i].kind == ktWhiteSpace {
			i++
		}
		return i
	}
	trimBack := func(first, i int) int {
		for i > first && toks[i-1].kind == ktWhiteSpace {
			i--
		}
		return i
	}
	kindAt := func(i int) (kdocTok, bool) {
		if i < n {
			return toks[i].kind, true
		}
		return 0, false
	}
	atEndOfTag := func(i int) bool {
		k, ok := kindAt(i)
		switch {
		case ok && k == ktEnd:
			return true
		case ok && k == ktLeadingAsterisk:
			j := nextNonWS(i + 1)
			if k, ok := kindAt(j); ok && k == ktText {
				j = nextNonWS(j + 1)
			}
			k, ok := kindAt(j)
			return ok && k == ktTagName
		}
		return false
	}
	offsetAt := func(i int) uint32 {
		if i < n {
			return toks[i].start
		}
		return uint32(len(text))
	}
	newSection := func(first int) *sectionRange {
		return &sectionRange{first: first, last: first, emptyAt: offsetAt(first)}
	}
	var sections []sectionRange
	closeSection := func(s *sectionRange, at int) {
		s.last = max(trimBack(s.first, at), s.first)
		sections = append(sections, *s)
	}
	i := 0
	if k, ok := kindAt(0); ok && k == ktStart {
		i = 1
	}
	current := newSection(nextNonWS(i))
	for {
		i = nextNonWS(i)
		kind, ok := kindAt(i)
		if !ok {
			break
		}
		switch kind {
		case ktTagName:
			if findKnownTag(text[toks[i].start:toks[i].end]).isSectionStart() {
				if current != nil {
					closeSection(current, i)
				}
				current = newSection(i)
			}
			first := i
			i++
			for {
				i = nextNonWS(i)
				if i >= n || atEndOfTag(i) {
					break
				}
				i++
			}
			if current != nil {
				current.tags = append(current.tags, tagRange{first, trimBack(first, i)})
			}
		case ktEnd:
			if current != nil {
				closeSection(current, i)
				current = nil
			}
			i++
		default:
			i++
		}
	}
	if current != nil {
		closeSection(current, n)
	}
	return sections
}

// ------------------------------------------------------------------ lexer

type kdocState uint8

const (
	ksInitial kdocState = iota
	ksLineBeginning
	ksContentsBeginning
	ksTagBeginning
	ksTagTextBeginning
	ksContents
	ksCodeBlock
	ksCodeBlockLineBeginning
	ksCodeBlockContentsBeginning
	ksIndentedCodeBlock
	ksCodeSpanContents
	ksCodeSpanLineBeginning
)

type blockType uint8

const (
	blockNone blockType = iota
	blockParagraph
	blockCode
)

// kdocLexer is the JFlex lexer _KDocLexer (longest match, ties resolved by rule order).
type kdocLexer struct {
	s                         string
	state                     kdocState
	consecutiveLineBreakCount uint32
	codeFenceChar             byte
	codeFenceLength           int
	lastBlockType             blockType
}

func isKDocWSChar(c byte) bool    { return c == ' ' || c == '\t' || c == '\f' }
func isKDocLineBreak(c byte) bool { return c == '\r' || c == '\n' }

// isJLetter approximates Character.isJavaIdentifierStart like the Rust port: `_`, `$` or a
// char with Unicode's Alphabetic property.
func isJLetter(r rune) bool {
	return r == '_' || r == '$' || unicode.In(r, unicode.L, unicode.Nl, unicode.Other_Alphabetic)
}

// javaIsWhitespace is Character.isWhitespace.
func javaIsWhitespace(r rune) bool {
	switch {
	case r == '\t' || r == '\n' || r == '\v' || r == '\f' || r == '\r' || (r >= 0x1c && r <= 0x1f):
		return true
	case r == 0x85 || r == 0xa0 || r == 0x2007 || r == 0x202f:
		return false
	}
	return unicode.Is(unicode.White_Space, r)
}

// ktIsWhitespace is Kotlin's Char.isWhitespace() (Java isWhitespace || isSpaceChar).
func ktIsWhitespace(r rune) bool {
	return javaIsWhitespace(r) || (unicode.Is(unicode.White_Space, r) && r != 0x85)
}

func (l *kdocLexer) beginAndUpdate(s kdocState) {
	if s == ksLineBeginning || s == ksCodeBlockLineBeginning {
		l.consecutiveLineBreakCount++
	} else {
		l.consecutiveLineBreakCount = 0
	}
	l.state = s
}

func (l *kdocLexer) run() []kdocToken { return l.runInto(nil) }

func (l *kdocLexer) runInto(out []kdocToken) []kdocToken {
	for p := 0; p < len(l.s); {
		kind, n := l.nextToken(p)
		out = append(out, kdocToken{kind, uint32(p), uint32(p + n)})
		p += n
	}
	return out
}

func (l *kdocLexer) charLen(p int) int {
	_, n := utf8.DecodeRuneInString(l.s[p:])
	return max(n, 1)
}

func (l *kdocLexer) at(p int) (byte, bool) {
	if p < len(l.s) {
		return l.s[p], true
	}
	return 0, false
}

func (l *kdocLexer) runOf(p int, c byte) int {
	n := 0
	for p+n < len(l.s) && l.s[p+n] == c {
		n++
	}
	return n
}

func (l *kdocLexer) wsLen(p int) int {
	n := 0
	for p+n < len(l.s) && isKDocWSChar(l.s[p+n]) {
		n++
	}
	return n
}

// kdocEndLen is KDOC_END = "*"+ "/" (0: no match).
func (l *kdocLexer) kdocEndLen(p int) int {
	stars := l.runOf(p, '*')
	if c, ok := l.at(p + stars); stars > 0 && ok && c == '/' {
		return stars + 1
	}
	return 0
}

func (l *kdocLexer) plainIdentifierLen(p int) int {
	first := true
	for i, r := range l.s[p:] {
		if first {
			if !isJLetter(r) {
				return 0
			}
			first = false
			continue
		}
		if !(isJLetter(r) || ('0' <= r && r <= '9')) {
			return i
		}
	}
	if first {
		return 0
	}
	return len(l.s) - p
}

// identifierLen is IDENTIFIER = PLAIN_IDENTIFIER | `[^`\n]+`.
func (l *kdocLexer) identifierLen(p int) int {
	if c, ok := l.at(p); ok && c == '`' {
		body := 0
		for p+1+body < len(l.s) && l.s[p+1+body] != '`' && l.s[p+1+body] != '\n' {
			body++
		}
		if c, ok := l.at(p + 1 + body); body > 0 && ok && c == '`' {
			return body + 2
		}
		return 0
	}
	return l.plainIdentifierLen(p)
}

// qualifiedNameLen is QUALIFIED_NAME = IDENTIFIER ([\.] IDENTIFIER?)*.
func (l *kdocLexer) qualifiedNameLen(p int) int {
	n := l.identifierLen(p)
	if n == 0 {
		return 0
	}
	for {
		c, ok := l.at(p + n)
		if !ok || c != '.' {
			return n
		}
		n++
		n += l.identifierLen(p + n)
	}
}

// codeLinkLen is CODE_LINK = \[ QUALIFIED_NAME \].
func (l *kdocLexer) codeLinkLen(p int) int {
	if c, ok := l.at(p); !ok || c != '[' {
		return 0
	}
	qn := l.qualifiedNameLen(p + 1)
	if c, ok := l.at(p + 1 + qn); qn > 0 && ok && c == ']' {
		return qn + 2
	}
	return 0
}

// codeFenceStartLen is CODE_FENCE_START / {LINE_BREAK_CHAR}.
func (l *kdocLexer) codeFenceStartLen(p int) int {
	c := l.s[p]
	run := l.runOf(p, c)
	if (c != '`' && c != '~') || run < 3 {
		return 0
	}
	rest := 0
	for p+run+rest < len(l.s) {
		x := l.s[p+run+rest]
		if isKDocLineBreak(x) || (c == '`' && x == '`') {
			break
		}
		rest++
	}
	if x, ok := l.at(p + run + rest); ok && isKDocLineBreak(x) {
		return run + rest
	}
	return 0
}

// codeFenceEndLen is CODE_FENCE_END / [ \t\f]* [\n].
func (l *kdocLexer) codeFenceEndLen(p int) int {
	c := l.s[p]
	if c != '`' && c != '~' {
		return 0
	}
	run := l.runOf(p, c)
	ws := l.wsLen(p + run)
	if x, ok := l.at(p + run + ws); ok && x == '\n' {
		return run
	}
	return 0
}

func (l *kdocLexer) isEscaped(p int) bool {
	if l.s[p] != '\\' {
		return false
	}
	c, ok := l.at(p + 1)
	return ok && strings.IndexByte("!#$%&'()*+,-./:;<=>?@_`{|}~\"^[\\]", c) >= 0
}

func (l *kdocLexer) hasMatchingCloseFence(from int, c byte, length int) bool {
	const (
		afterNewline = iota
		afterLeadingAsterisk
		inContent
	)
	pos, linePos := from, inContent
	for pos < len(l.s) {
		ch := l.s[pos]
		r, _ := utf8.DecodeRuneInString(l.s[pos:])
		switch {
		case ch == '\n':
			if linePos != inContent {
				return false
			}
			linePos = afterNewline
			pos++
		case javaIsWhitespace(r):
			pos += l.charLen(pos)
		case linePos == afterNewline && ch == '*':
			pos += l.runOf(pos, '*')
			if x, ok := l.at(pos); ok && x == '/' {
				return false
			}
			linePos = afterLeadingAsterisk
		case ch == c:
			run := l.runOf(pos, c)
			pos += run
			if run == length {
				return true
			}
			linePos = inContent
		default:
			linePos = inContent
			pos += l.charLen(pos)
		}
	}
	return false
}

func (l *kdocLexer) isLast(p, n int) bool { return p+n == len(l.s) }

// endToken is the token of a KDOC_END match: the end if it is last, else other.
func (l *kdocLexer) endToken(p, n int, other kdocTok) (kdocTok, int) {
	if l.isLast(p, n) {
		return ktEnd, n
	}
	return other, n
}

// backtickString is {BACKTICK_STRING}: maybe starts a code span.
func (l *kdocLexer) backtickString(p int) (kdocTok, int) {
	n := l.runOf(p, '`')
	l.codeFenceChar, l.codeFenceLength = '`', n
	if l.hasMatchingCloseFence(p+n, '`', n) {
		l.beginAndUpdate(ksCodeSpanContents)
	}
	return ktText, n
}

// contentsCommon are the rules shared by LINE_BEGINNING, CONTENTS_BEGINNING and CONTENTS.
func (l *kdocLexer) contentsCommon(p int) (kdocTok, int) {
	c := l.s[p]
	if isKDocLineBreak(c) {
		l.beginAndUpdate(ksLineBeginning)
		return ktWhiteSpace, 1
	}
	if ws := l.wsLen(p); ws > 0 {
		state := l.state
		tabOrLong := ws >= 4 || c == '\t' || l.s[p+ws-1] == '\t'
		if state == ksContentsBeginning && tabOrLong && (l.lastBlockType != blockParagraph || l.consecutiveLineBreakCount >= 2) {
			l.state = ksIndentedCodeBlock
			l.lastBlockType = blockCode
			return ktCodeBlockText, ws
		}
		if state != ksContentsBeginning {
			l.state = ksContents
		}
		return ktText, ws
	}
	l.lastBlockType = blockParagraph
	if l.isEscaped(p) {
		l.beginAndUpdate(ksContents)
		return ktEscapedChar, 2
	}
	if c == '(' || c == ')' {
		l.beginAndUpdate(ksContents)
		if c == '(' {
			return ktLPar, 1
		}
		return ktRPar, 1
	}
	if link := l.codeLinkLen(p); link > 0 {
		if n, ok := l.at(p + link); ok && n != '(' && n != '[' {
			l.beginAndUpdate(ksContents)
			return ktMarkdownLink, link
		}
	}
	l.beginAndUpdate(ksContents)
	return ktText, l.charLen(p)
}

func (l *kdocLexer) nextToken(p int) (kdocTok, int) {
	c := l.s[p]
	end := l.kdocEndLen(p)
	switch l.state {
	case ksInitial:
		if strings.HasPrefix(l.s[p:], "/**") {
			l.beginAndUpdate(ksContentsBeginning)
			return ktStart, 3
		}
		if end > 0 {
			return l.endToken(p, end, ktText)
		}
		l.lastBlockType = blockParagraph
		return ktBadCharacter, l.charLen(p)
	case ksCodeSpanContents:
		if end > 0 {
			return l.endToken(p, end, ktCodeSpanText)
		}
		if isKDocLineBreak(c) {
			l.beginAndUpdate(ksCodeSpanLineBeginning)
			return ktWhiteSpace, 1
		}
		if c == '`' {
			n := l.runOf(p, c)
			if n == l.codeFenceLength && c == l.codeFenceChar {
				l.codeFenceLength, l.codeFenceChar = 0, 0
				l.beginAndUpdate(ksContents)
				return ktText, n
			}
			return ktCodeSpanText, n
		}
		return ktCodeSpanText, l.charLen(p)
	case ksCodeSpanLineBeginning:
		if end > 0 {
			return l.endToken(p, end, ktText)
		}
		if ws := l.wsLen(p); ws > 0 {
			return ktWhiteSpace, ws
		}
		if c == '*' {
			l.beginAndUpdate(ksCodeSpanContents)
			return ktLeadingAsterisk, l.runOf(p, '*')
		}
		l.lastBlockType = blockParagraph
		return ktBadCharacter, l.charLen(p)
	case ksIndentedCodeBlock, ksCodeBlock, ksCodeBlockContentsBeginning, ksCodeBlockLineBeginning:
		lineBeginning := l.state == ksCodeBlockLineBeginning
		if end > 0 {
			if lineBeginning {
				return l.endToken(p, end, ktText)
			}
			return l.endToken(p, end, ktCodeBlockText)
		}
		ws := l.wsLen(p)
		if lineBeginning && ws > 0 {
			return ktWhiteSpace, ws
		}
		if lineBeginning && c == '*' {
			l.state = ksCodeBlockContentsBeginning
			return ktLeadingAsterisk, l.runOf(p, '*')
		}
		if l.state == ksCodeBlockLineBeginning || l.state == ksCodeBlockContentsBeginning {
			if n := l.codeFenceEndLen(p); n > 0 {
				if n == l.codeFenceLength && c == l.codeFenceChar {
					l.codeFenceChar, l.codeFenceLength = 0, 0
					l.beginAndUpdate(ksContents)
					return ktText, n
				}
				return ktCodeBlockText, n
			}
		}
		indented := l.state == ksIndentedCodeBlock
		if isKDocLineBreak(c) {
			if indented {
				l.beginAndUpdate(ksLineBeginning)
			} else {
				l.beginAndUpdate(ksCodeBlockLineBeginning)
			}
			return ktWhiteSpace, 1
		}
		if ws > 0 {
			return ktCodeBlockText, ws
		}
		if indented {
			l.beginAndUpdate(ksIndentedCodeBlock)
		} else {
			l.beginAndUpdate(ksCodeBlock)
		}
		return ktCodeBlockText, l.charLen(p)
	case ksLineBeginning:
		if end > 0 {
			return l.endToken(p, end, ktText)
		}
		if ws := l.wsLen(p); ws > 0 {
			return ktWhiteSpace, ws
		}
		if c == '*' {
			l.state = ksContentsBeginning
			return ktLeadingAsterisk, l.runOf(p, '*')
		}
		return l.contentsCommon(p)
	case ksContentsBeginning, ksContents:
		if end > 0 {
			return l.endToken(p, end, ktText)
		}
		if l.state == ksContentsBeginning {
			if c == '@' {
				if ident := l.plainIdentifierLen(p + 1); ident > 0 {
					l.lastBlockType = blockParagraph
					if findKnownTag(l.s[p : p+1+ident]).isReferenceRequired() {
						l.beginAndUpdate(ksTagBeginning)
					} else {
						l.beginAndUpdate(ksTagTextBeginning)
					}
					return ktTagName, 1 + ident
				}
			}
			if fence := l.codeFenceStartLen(p); fence > 0 {
				l.lastBlockType = blockCode
				l.codeFenceChar = c
				l.codeFenceLength = l.runOf(p, c)
				l.beginAndUpdate(ksCodeBlockLineBeginning)
				return ktText, fence
			}
		}
		if c == '`' {
			return l.backtickString(p)
		}
		return l.contentsCommon(p)
	case ksTagBeginning:
		if end > 0 {
			return l.endToken(p, end, ktText)
		}
		if isKDocLineBreak(c) {
			l.beginAndUpdate(ksLineBeginning)
			return ktWhiteSpace, 1
		}
		if ws := l.wsLen(p); ws > 0 {
			return ktWhiteSpace, ws
		}
		if link := max(l.codeLinkLen(p), l.qualifiedNameLen(p)); link > 0 {
			l.beginAndUpdate(ksTagTextBeginning)
			return ktMarkdownLink, link
		}
		l.beginAndUpdate(ksContents)
		return ktText, l.charLen(p)
	default: // ksTagTextBeginning
		if end > 0 {
			return l.endToken(p, end, ktText)
		}
		if isKDocLineBreak(c) {
			l.beginAndUpdate(ksLineBeginning)
			return ktWhiteSpace, 1
		}
		if ws := l.wsLen(p); ws > 0 {
			return ktWhiteSpace, ws
		}
		if link := l.codeLinkLen(p); link > 0 {
			l.beginAndUpdate(ksContents)
			return ktMarkdownLink, link
		}
		if c == '`' {
			return l.backtickString(p)
		}
		l.beginAndUpdate(ksContents)
		return ktText, l.charLen(p)
	}
}

// mergeKDocTokens is KDocLexer's merge: consecutive TEXT / CODE_BLOCK_TEXT / CODE_SPAN_TEXT /
// WHITE_SPACE tokens merge; a code block token followed by a closing fence becomes TEXT.
func mergeKDocTokens(text string, raw []kdocToken) []kdocToken {
	return mergeKDocTokensInPlace(text, append([]kdocToken(nil), raw...))
}

// mergeKDocTokensInPlace merges into raw's own memory (the output is never longer).
func mergeKDocTokensInPlace(text string, raw []kdocToken) []kdocToken {
	validFence := func(t kdocToken) bool {
		s := text[t.start:t.end]
		return len(s) >= 3 && (s[0] == '`' || s[0] == '~') && strings.Count(s, s[:1]) == len(s)
	}
	out := raw[:0]
	for k := 0; k < len(raw); {
		t := raw[k]
		k++
		switch {
		case t.kind == ktCodeBlockText && k < len(raw) && raw[k].kind == ktText && validFence(raw[k]):
			t.end, t.kind = raw[k].end, ktText
			k++
		case t.kind == ktCodeBlockText || t.kind == ktCodeSpanText || t.kind == ktText || t.kind == ktWhiteSpace:
			for k < len(raw) && raw[k].kind == t.kind {
				t.end = raw[k].end
				k++
			}
		}
		out = append(out, t)
	}
	return out
}

// trimCommonIndent is KDocTag.trimCommonIndent.
func trimCommonIndent(block string, prepend4Spaces bool) string {
	lines := ktLines(block)
	blank := func(l string) bool { return strings.TrimLeftFunc(l, ktIsWhitespace) == "" }
	minIndent := -1
	for _, l := range lines {
		if blank(l) {
			continue
		}
		n := 0
		for _, r := range l {
			if !ktIsWhitespace(r) {
				break
			}
			n++
		}
		if minIndent < 0 || n < minIndent {
			minIndent = n
		}
	}
	minIndent = max(minIndent, 0)
	out := make([]string, len(lines))
	for i, l := range lines {
		if blank(l) {
			continue
		}
		dropped := l
		for k := 0; k < minIndent && dropped != ""; k++ {
			_, n := utf8.DecodeRuneInString(dropped)
			dropped = dropped[n:]
		}
		if prepend4Spaces {
			dropped = "    " + dropped
		}
		out[i] = dropped
	}
	return strings.Join(out, "\n")
}

// ktLines is Kotlin's CharSequence.lines().
func ktLines(s string) []string {
	var out []string
	start := 0
	for i := 0; i < len(s); i++ {
		switch s[i] {
		case '\n':
			out = append(out, s[start:i])
			start = i + 1
		case '\r':
			out = append(out, s[start:i])
			if i+1 < len(s) && s[i+1] == '\n' {
				i++
			}
			start = i + 1
		}
	}
	return append(out, s[start:])
}
