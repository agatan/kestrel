// Package lint is the Go port of crates/kestrel_lint: detekt/ktlint compatible configuration,
// rules, suppression and reporting (Phase 10 of docs/GO_REWRITE.md).
package lint

import (
	"fmt"
	"math"
	"strconv"
	"strings"
)

// YAML is a node of a YAML document, as yaml-rust2 (the Rust port's parser) builds it: plain
// scalars resolved with the core schema (null, booleans, integers, reals), quoted scalars as
// strings.
type YAML struct {
	Kind YAMLKind
	Str  string // YString; YReal: the text
	Int  int64
	Bool bool
	Seq  []*YAML
	// Keys and Values of a mapping, in document order.
	Keys, Values []*YAML
}

type YAMLKind uint8

const (
	YNull YAMLKind = iota
	YString
	YInt
	YReal
	YBool
	YSeq
	YMap
)

// Get is the value of the string key k of a mapping (nil: none).
func (y *YAML) Get(k string) *YAML {
	if y == nil || y.Kind != YMap {
		return nil
	}
	for i, key := range y.Keys {
		if key.Kind == YString && key.Str == k {
			return y.Values[i]
		}
	}
	return nil
}

// resolvePlain is Yaml::from_str of yaml-rust2: a plain scalar of the core schema.
func resolvePlain(v string) *YAML {
	if n, ok := strings.CutPrefix(v, "0x"); ok {
		if i, err := strconv.ParseInt(n, 16, 64); err == nil {
			return &YAML{Kind: YInt, Int: i}
		}
	} else if n, ok := strings.CutPrefix(v, "0o"); ok {
		if i, err := strconv.ParseInt(n, 8, 64); err == nil {
			return &YAML{Kind: YInt, Int: i}
		}
	} else if n, ok := strings.CutPrefix(v, "+"); ok {
		if i, err := strconv.ParseInt(n, 10, 64); err == nil && !strings.HasPrefix(n, "+") && !strings.HasPrefix(n, "-") {
			return &YAML{Kind: YInt, Int: i}
		}
	}
	switch v {
	case "", "~", "null":
		return &YAML{Kind: YNull}
	case "true", "True", "TRUE":
		return &YAML{Kind: YBool, Bool: true}
	case "false", "False", "FALSE":
		return &YAML{Kind: YBool, Bool: false}
	}
	if i, err := strconv.ParseInt(v, 10, 64); err == nil && !strings.HasPrefix(v, "+") {
		return &YAML{Kind: YInt, Int: i}
	}
	if isCoreFloat(v) {
		return &YAML{Kind: YReal, Str: v}
	}
	return &YAML{Kind: YString, Str: v}
}

// isCoreFloat is parse_f64 of yaml-rust2: the infinities and NaN, or text with a digit that
// Rust's f64 parser accepts.
func isCoreFloat(v string) bool {
	switch v {
	case ".inf", ".Inf", ".INF", "+.inf", "+.Inf", "+.INF", "-.inf", "-.Inf", "-.INF", ".nan", ".NaN", ".NAN":
		return true
	}
	if !strings.ContainsAny(v, "0123456789") || strings.ContainsAny(v, "_xXpP") {
		return false
	}
	f, err := strconv.ParseFloat(v, 64)
	return err == nil || (math.IsInf(f, 0) && strings.Contains(err.Error(), "range"))
}

// ParseYAML parses the first document of text (an empty document is null).
func ParseYAML(text string) (*YAML, error) {
	p := &yamlParser{}
	for n, raw := range strings.Split(strings.ReplaceAll(text, "\r\n", "\n"), "\n") {
		if strings.HasPrefix(raw, "---") || strings.HasPrefix(raw, "...") {
			if len(p.lines) > 0 {
				break // only the first document
			}
			continue
		}
		if strings.HasPrefix(raw, "%") {
			continue
		}
		content := stripComment(raw)
		trimmed := strings.TrimRight(content, " \t")
		comment := trimmed != strings.TrimRight(raw, " \t")
		if strings.TrimSpace(trimmed) == "" {
			p.lines = append(p.lines, yamlLine{number: n + 1, blank: true, comment: comment, raw: raw})
			continue
		}
		if strings.Contains(trimmed[:len(trimmed)-len(strings.TrimLeft(trimmed, " \t"))], "\t") {
			return nil, fmt.Errorf("invalid YAML: line %d: tab in indentation", n+1)
		}
		indent := len(trimmed) - len(strings.TrimLeft(trimmed, " "))
		p.lines = append(p.lines, yamlLine{number: n + 1, indent: indent, content: trimmed[indent:], comment: comment, raw: raw})
	}
	p.skipBlank()
	if p.pos >= len(p.lines) {
		return &YAML{Kind: YNull}, nil
	}
	root, err := p.block(p.lines[p.pos].indent)
	if err != nil {
		return nil, err
	}
	p.skipBlank()
	if p.pos < len(p.lines) {
		return nil, fmt.Errorf("invalid YAML: line %d: unexpected content", p.lines[p.pos].number)
	}
	return root, nil
}

type yamlLine struct {
	number  int
	indent  int
	content string
	blank   bool
	// comment: the line had a `#` comment (stripped from content).
	comment bool
	raw     string
}

type yamlParser struct {
	lines []yamlLine
	pos   int
	// depth is the nesting of the node being parsed (block and flow), bounded by maxYAMLDepth.
	depth int
}

// maxYAMLDepth bounds the nesting of a document: deeper input is an error, not a stack
// overflow.
const maxYAMLDepth = 256

func (p *yamlParser) enter() error {
	p.depth++
	if p.depth > maxYAMLDepth {
		return p.errorf("nesting deeper than %d levels", maxYAMLDepth)
	}
	return nil
}

func (p *yamlParser) skipBlank() {
	for p.pos < len(p.lines) && p.lines[p.pos].blank {
		p.pos++
	}
}

func (p *yamlParser) errorf(format string, args ...any) error {
	n := 0
	if p.pos < len(p.lines) {
		n = p.lines[p.pos].number
	}
	return fmt.Errorf("invalid YAML: line %d: %s", n, fmt.Sprintf(format, args...))
}

// stripComment removes a `#` comment (at the start or after whitespace, outside quotes).
func stripComment(s string) string {
	inSingle, inDouble := false, false
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch {
		case inDouble:
			if c == '\\' {
				i++
			} else if c == '"' {
				inDouble = false
			}
		case inSingle:
			if c == '\'' {
				inSingle = false
			}
		case c == '"' && (i == 0 || isFlowStart(s, i)):
			inDouble = true
		case c == '\'' && (i == 0 || isFlowStart(s, i)):
			inSingle = true
		case c == '#' && (i == 0 || s[i-1] == ' ' || s[i-1] == '\t'):
			return s[:i]
		}
	}
	return s
}

// isFlowStart: a quote at i starts a quoted scalar (it follows a space, an indicator or a
// flow delimiter).
func isFlowStart(s string, i int) bool {
	prev := strings.TrimRight(s[:i], " \t")
	if prev == "" {
		return true
	}
	switch prev[len(prev)-1] {
	case ':', '-', '[', '{', ',', '?':
		return true
	}
	return false
}

// mappingSplit finds the `key: value` separator of a block mapping entry outside quotes and
// flow collections (-1: not an entry).
func mappingSplit(s string) int {
	inSingle, inDouble, depth := false, false, 0
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch {
		case inDouble:
			if c == '\\' {
				i++
			} else if c == '"' {
				inDouble = false
			}
		case inSingle:
			if c == '\'' {
				if i+1 < len(s) && s[i+1] == '\'' {
					i++
				} else {
					inSingle = false
				}
			}
		case c == '"' && isFlowStart(s, i):
			inDouble = true
		case c == '\'' && isFlowStart(s, i):
			inSingle = true
		case c == '[' || c == '{':
			if i == 0 {
				return -1 // a flow collection, not a key
			}
			depth++
		case c == ']' || c == '}':
			depth--
		case c == ':' && depth == 0 && (i+1 == len(s) || s[i+1] == ' ' || s[i+1] == '\t'):
			return i
		}
	}
	return -1
}

func isSeqEntry(content string) bool { return content == "-" || strings.HasPrefix(content, "- ") }

// block parses the node whose lines start at the current line, indented by indent.
func (p *yamlParser) block(indent int) (*YAML, error) {
	if err := p.enter(); err != nil {
		return nil, err
	}
	defer func() { p.depth-- }()
	p.skipBlank()
	if p.pos >= len(p.lines) {
		return &YAML{Kind: YNull}, nil
	}
	l := p.lines[p.pos]
	switch {
	case isSeqEntry(l.content):
		return p.sequence(l.indent)
	case mappingSplit(l.content) >= 0:
		return p.mapping(l.indent)
	}
	// A scalar or flow collection, possibly over several lines.
	var parts []string
	for p.pos < len(p.lines) && (p.lines[p.pos].blank || p.lines[p.pos].indent >= indent) {
		if !p.lines[p.pos].blank {
			parts = append(parts, p.lines[p.pos].content)
		}
		p.pos++
	}
	return p.inline(strings.Join(parts, " "))
}

func (p *yamlParser) mapping(indent int) (*YAML, error) {
	m := &YAML{Kind: YMap}
	for {
		p.skipBlank()
		if p.pos >= len(p.lines) || p.lines[p.pos].indent != indent {
			break
		}
		l := p.lines[p.pos]
		i := mappingSplit(l.content)
		if i < 0 || isSeqEntry(l.content) {
			break
		}
		key, err := p.inline(strings.TrimSpace(l.content[:i]))
		if err != nil {
			return nil, err
		}
		if key.Kind != YString && key.Kind != YInt && key.Kind != YBool && key.Kind != YReal && key.Kind != YNull {
			return nil, p.errorf("unsupported mapping key")
		}
		for _, k := range m.Keys {
			if k.Kind == key.Kind && k.Str == key.Str && k.Int == key.Int && k.Bool == key.Bool {
				return nil, p.errorf("duplicated key in mapping")
			}
		}
		rest := strings.TrimSpace(l.content[i+1:])
		p.pos++
		value, err := p.value(rest, indent)
		if err != nil {
			return nil, err
		}
		m.Keys, m.Values = append(m.Keys, key), append(m.Values, value)
	}
	return m, nil
}

// value is the value after `key:` or `- ` at indent: inline text, a block scalar, or the
// nested block on the following lines.
func (p *yamlParser) value(rest string, indent int) (*YAML, error) {
	if strings.HasPrefix(rest, "|") || strings.HasPrefix(rest, ">") {
		return p.blockScalar(rest, indent)
	}
	if rest != "" {
		// A multi-line flow collection continues on deeper lines.
		if (rest[0] == '[' || rest[0] == '{') && !balanced(rest) {
			parts := []string{rest}
			var b flowBalance
			b.feed(rest)
			for p.pos < len(p.lines) && !b.closed() {
				if l := p.lines[p.pos]; !l.blank {
					b.feed(" ")
					b.feed(l.content)
					parts = append(parts, l.content)
				}
				p.pos++
			}
			return p.inline(strings.Join(parts, " "))
		}
		v, err := p.inline(rest)
		if err != nil {
			return nil, err
		}
		// A plain scalar (null-led ones included) continues on the deeper lines that follow
		// (multi-line plain scalar), unless a comment ended it on its first line.
		if c := rest[0]; !p.lines[p.pos-1].comment && c != '"' && c != '\'' && c != '[' && c != '{' && c != '&' && c != '*' && c != '!' {
			if folded, ok := p.plainContinuation(rest, indent); ok {
				return &YAML{Kind: YString, Str: folded}, nil
			}
		}
		return v, nil
	}
	p.skipBlank()
	if p.pos >= len(p.lines) {
		return &YAML{Kind: YNull}, nil
	}
	next := p.lines[p.pos]
	switch {
	case next.indent > indent:
		return p.block(next.indent)
	case next.indent == indent && isSeqEntry(next.content):
		// `key:` followed by a sequence at the key's indentation.
		return p.sequence(indent)
	}
	return &YAML{Kind: YNull}, nil
}

// plainContinuation folds the lines deeper than indent that continue the plain scalar first
// (YAML 1.2, 7.3.3): a line break between two lines is a space, n empty lines are n line breaks.
// A comment ends the scalar: a comment-only line stops the folding, a line with a trailing
// comment is its last line. ok is false when no line continues it, or a deeper line is a mapping
// entry (`k: v` there is invalid YAML: the caller reports it as unexpected content).
func (p *yamlParser) plainContinuation(first string, indent int) (string, bool) {
	var b strings.Builder
	b.WriteString(first)
	blanks, end := 0, p.pos
	for j := p.pos; j < len(p.lines); j++ {
		l := p.lines[j]
		if l.blank {
			if l.comment {
				break
			}
			blanks++
			continue
		}
		if l.indent <= indent {
			break
		}
		if mappingSplit(l.content) >= 0 {
			return "", false
		}
		if blanks > 0 {
			b.WriteString(strings.Repeat("\n", blanks))
		} else {
			b.WriteString(" ")
		}
		b.WriteString(l.content)
		blanks, end = 0, j+1
		if l.comment {
			break
		}
	}
	if end == p.pos {
		return "", false
	}
	p.pos = end
	return b.String(), true
}

func balanced(s string) bool {
	var b flowBalance
	b.feed(s)
	return b.closed()
}

// flowBalance scans a flow collection line by line: brackets outside quotes, the quote state
// and a pending escape carry over from one fed piece to the next.
type flowBalance struct {
	depth                      int
	inSingle, inDouble, escape bool
}

func (b *flowBalance) closed() bool { return b.depth <= 0 }

func (b *flowBalance) feed(s string) {
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch {
		case b.escape:
			b.escape = false
		case b.inDouble:
			if c == '\\' {
				b.escape = true
			} else if c == '"' {
				b.inDouble = false
			}
		case b.inSingle:
			if c == '\'' {
				b.inSingle = false
			}
		case c == '"':
			b.inDouble = true
		case c == '\'':
			b.inSingle = true
		case c == '[' || c == '{':
			b.depth++
		case c == ']' || c == '}':
			b.depth--
		}
	}
}

func (p *yamlParser) sequence(indent int) (*YAML, error) {
	s := &YAML{Kind: YSeq}
	for {
		p.skipBlank()
		if p.pos >= len(p.lines) || p.lines[p.pos].indent != indent || !isSeqEntry(p.lines[p.pos].content) {
			break
		}
		l := p.lines[p.pos]
		rest := strings.TrimLeft(strings.TrimPrefix(l.content, "-"), " ")
		if rest != "" && (isSeqEntry(rest) || mappingSplit(rest) >= 0) {
			// `- key: value` (or a nested `- - x`): the rest of the line is the first line of a
			// node indented at its own column.
			col := l.indent + (len(l.content) - len(rest))
			p.lines[p.pos] = yamlLine{number: l.number, indent: col, content: rest, raw: l.raw}
			item, err := p.block(col)
			if err != nil {
				return nil, err
			}
			s.Seq = append(s.Seq, item)
			continue
		}
		p.pos++
		item, err := p.value(rest, indent)
		if err != nil {
			return nil, err
		}
		s.Seq = append(s.Seq, item)
	}
	return s, nil
}

// blockScalar is a literal (`|`) or folded (`>`) scalar on the lines deeper than indent.
func (p *yamlParser) blockScalar(header string, indent int) (*YAML, error) {
	folded := header[0] == '>'
	chomp := byte(0)
	for _, c := range header[1:] {
		if c == '-' || c == '+' {
			chomp = byte(c)
		}
	}
	var lines []string
	textIndent := -1
	for p.pos < len(p.lines) {
		l := p.lines[p.pos]
		raw := strings.TrimRight(l.raw, " \t")
		lead := len(raw) - len(strings.TrimLeft(raw, " "))
		if raw != "" {
			if lead <= indent {
				break
			}
			if textIndent < 0 {
				textIndent = lead
			}
			if lead < textIndent {
				break
			}
			lines = append(lines, l.raw[textIndent:])
		} else {
			lines = append(lines, "")
		}
		p.pos++
	}
	trailing := 0
	for len(lines) > 0 && lines[len(lines)-1] == "" {
		lines = lines[:len(lines)-1]
		trailing++
	}
	var text string
	if folded {
		text = foldLines(lines)
	} else {
		text = strings.Join(lines, "\n")
	}
	switch chomp {
	case '-':
	case '+':
		text += strings.Repeat("\n", trailing+1)
	default:
		if len(lines) > 0 {
			text += "\n"
		}
	}
	return &YAML{Kind: YString, Str: text}, nil
}

// foldLines is the content of a folded scalar (YAML 1.2, 8.1.3): the line break between two
// text lines is a space, n empty lines between them are n line breaks; the breaks around a
// more-indented line (starting with a space or tab) are kept.
func foldLines(lines []string) string {
	var b strings.Builder
	i := 0
	for i < len(lines) && lines[i] == "" {
		b.WriteByte('\n')
		i++
	}
	moreIndented := func(l string) bool { return l[0] == ' ' || l[0] == '\t' }
	for i < len(lines) {
		b.WriteString(lines[i])
		j := i + 1
		for j < len(lines) && lines[j] == "" {
			j++
		}
		if j == len(lines) {
			break
		}
		empty := j - i - 1
		if moreIndented(lines[i]) || moreIndented(lines[j]) {
			empty++
		} else if empty == 0 {
			b.WriteByte(' ')
		}
		b.WriteString(strings.Repeat("\n", empty))
		i = j
	}
	return b.String()
}

// inline parses a scalar or a flow collection on one (joined) line.
func (p *yamlParser) inline(s string) (*YAML, error) {
	f := &flowParser{s: s, p: p}
	v, err := f.node(false)
	if err != nil {
		return nil, err
	}
	f.space()
	if f.i < len(f.s) {
		return nil, p.errorf("unexpected %q", f.s[f.i:])
	}
	return v, nil
}

type flowParser struct {
	s string
	i int
	p *yamlParser
}

func (f *flowParser) space() {
	for f.i < len(f.s) && (f.s[f.i] == ' ' || f.s[f.i] == '\t') {
		f.i++
	}
}

// node parses a node; inFlow: inside a flow collection, where `,`, `]` and `}` end a plain
// scalar.
func (f *flowParser) node(inFlow bool) (*YAML, error) {
	if err := f.p.enter(); err != nil {
		return nil, err
	}
	defer func() { f.p.depth-- }()
	f.space()
	if f.i >= len(f.s) {
		return &YAML{Kind: YNull}, nil
	}
	switch f.s[f.i] {
	case '[':
		f.i++
		seq := &YAML{Kind: YSeq, Seq: []*YAML{}}
		for {
			f.space()
			if f.i < len(f.s) && f.s[f.i] == ']' {
				f.i++
				return seq, nil
			}
			item, err := f.node(true)
			if err != nil {
				return nil, err
			}
			seq.Seq = append(seq.Seq, item)
			f.space()
			if f.i < len(f.s) && f.s[f.i] == ',' {
				f.i++
				continue
			}
			if f.i < len(f.s) && f.s[f.i] == ']' {
				f.i++
				return seq, nil
			}
			return nil, f.p.errorf("unterminated flow sequence")
		}
	case '{':
		f.i++
		m := &YAML{Kind: YMap}
		for {
			f.space()
			if f.i < len(f.s) && f.s[f.i] == '}' {
				f.i++
				return m, nil
			}
			key, err := f.scalar(true, true)
			if err != nil {
				return nil, err
			}
			f.space()
			value := &YAML{Kind: YNull}
			if f.i < len(f.s) && f.s[f.i] == ':' {
				f.i++
				if value, err = f.node(true); err != nil {
					return nil, err
				}
			}
			m.Keys, m.Values = append(m.Keys, key), append(m.Values, value)
			f.space()
			if f.i < len(f.s) && f.s[f.i] == ',' {
				f.i++
				continue
			}
			if f.i < len(f.s) && f.s[f.i] == '}' {
				f.i++
				return m, nil
			}
			return nil, f.p.errorf("unterminated flow mapping")
		}
	}
	return f.scalar(false, inFlow)
}

// scalar parses a quoted or plain scalar (a plain one ends at `: `, and in flow context at
// `,`, `]`, `}`, and for a flow mapping key also at `:,` / `:}`).
func (f *flowParser) scalar(key, inFlow bool) (*YAML, error) {
	f.space()
	if f.i >= len(f.s) {
		return &YAML{Kind: YNull}, nil
	}
	switch f.s[f.i] {
	case '\'':
		var b strings.Builder
		for f.i++; ; f.i++ {
			if f.i >= len(f.s) {
				return nil, f.p.errorf("unterminated quoted scalar")
			}
			if f.s[f.i] == '\'' {
				if f.i+1 < len(f.s) && f.s[f.i+1] == '\'' {
					b.WriteByte('\'')
					f.i++
					continue
				}
				f.i++
				return &YAML{Kind: YString, Str: b.String()}, nil
			}
			b.WriteByte(f.s[f.i])
		}
	case '"':
		var b strings.Builder
		for f.i++; ; f.i++ {
			if f.i >= len(f.s) {
				return nil, f.p.errorf("unterminated quoted scalar")
			}
			c := f.s[f.i]
			if c == '"' {
				f.i++
				return &YAML{Kind: YString, Str: b.String()}, nil
			}
			if c == '\\' && f.i+1 < len(f.s) {
				f.i++
				switch e := f.s[f.i]; e {
				case 'n':
					b.WriteByte('\n')
				case 't':
					b.WriteByte('\t')
				case 'r':
					b.WriteByte('\r')
				case '0':
					b.WriteByte(0)
				case '"', '\\', '/', ' ':
					b.WriteByte(e)
				case 'u', 'x', 'U':
					n := map[byte]int{'x': 2, 'u': 4, 'U': 8}[e]
					if f.i+n >= len(f.s) {
						return nil, f.p.errorf("invalid escape")
					}
					r, err := strconv.ParseUint(f.s[f.i+1:f.i+1+n], 16, 32)
					if err != nil {
						return nil, f.p.errorf("invalid escape")
					}
					b.WriteRune(rune(r))
					f.i += n
				default:
					return nil, f.p.errorf("unknown escape \\%c", e)
				}
				continue
			}
			b.WriteByte(c)
		}
	}
	switch f.s[f.i] {
	case '&', '*', '!', '@', '`', '%':
		// Anchors, aliases, tags and reserved indicators: not part of the supported subset.
		return nil, f.p.errorf("unsupported YAML syntax %q", f.s[f.i:])
	}
	start := f.i
	for f.i < len(f.s) {
		c := f.s[f.i]
		if inFlow && (c == ',' || c == ']' || c == '}') {
			break
		}
		if c == ':' && (f.i+1 == len(f.s) || f.s[f.i+1] == ' ' || (key && (f.s[f.i+1] == ',' || f.s[f.i+1] == '}'))) {
			break
		}
		f.i++
	}
	return resolvePlain(strings.TrimRight(f.s[start:f.i], " \t")), nil
}
