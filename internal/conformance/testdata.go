// Package conformance runs the Kotlin compiler's diagnostic test data
// (compiler/testData/diagnostics of third_party/kotlin, kotlinc 2.4.21) through the Go kestrel and
// scores it against the expected diagnostics: the Go form of crates/kestrel_conformance and the
// checker suite crates/kestrel_resolve/tests/conformance_checkers.rs.
package conformance

import (
	"fmt"
	"path/filepath"
	"slices"
	"strings"
)

// Diag is one expected diagnostic: its name, the rendered arguments of the markup (HasArgs) and
// the byte range in the markup-free file text.
type Diag struct {
	File       int
	Start, End uint32
	Name       string
	Args       string
	HasArgs    bool
	// LightTreeOnly: tagged `{LT}`, a diagnostic of the light-tree configuration only, whose
	// position is the light tree's. An untagged marker holds in both configurations.
	LightTreeOnly bool
}

// TestFile is a file section of a test.
type TestFile struct {
	Name string
	// Module is the module the file belongs to ("": the first).
	Module string
	// Text is the source text without diagnostic markup.
	Text string
}

// Module is a `// MODULE: name(dependencies)` section.
type Module struct {
	Name         string
	Dependencies []string
}

// TestCase is a parsed diagnostic test.
type TestCase struct {
	Files   []TestFile
	Modules []Module
	// Directives are `// NAME: value` or `// NAME` lines of any file section, in order.
	Directives [][2]string
	Expected   []Diag
}

func (c *TestCase) Directive(name string) (string, bool) {
	for _, d := range c.Directives {
		if d[0] == name {
			return d[1], true
		}
	}
	return "", false
}

// DirectiveValues are the values of every `// NAME: value` line of name, in order.
func (c *TestCase) DirectiveValues(name string) []string {
	var out []string
	for _, d := range c.Directives {
		if d[0] == name {
			out = append(out, d[1])
		}
	}
	return out
}

func (c *TestCase) HasDirective(name string) bool {
	_, ok := c.Directive(name)
	return ok
}

func isDirectiveName(s string) bool {
	if s == "" {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !(c >= 'A' && c <= 'Z') && c != '_' && !(c >= '0' && c <= '9') {
			return false
		}
	}
	return true
}

// onlyComments: text before a `// MODULE:` that holds only directives and comments is not a
// file.
func onlyComments(text string) bool {
	for _, l := range strings.Split(text, "\n") {
		if t := strings.TrimSpace(l); t != "" && !strings.HasPrefix(t, "//") {
			return false
		}
	}
	return true
}

// ParseTest parses a test file (default name: the file name of a test without FILE sections).
func ParseTest(source, defaultName string) (*TestCase, error) {
	c := &TestCase{}
	type section struct{ name, module, text string }
	var sections []section
	curName, curModule := defaultName, ""
	var cur strings.Builder
	seenFile := false
	for len(source) > 0 {
		line := source
		if i := strings.IndexByte(source, '\n'); i >= 0 {
			line = source[:i+1]
		}
		source = source[len(line):]
		trimmed := strings.TrimRight(line, " \t\r\n")
		if rest, ok := strings.CutPrefix(trimmed, "// MODULE:"); ok {
			if seenFile || !onlyComments(cur.String()) {
				sections = append(sections, section{curName, curModule, cur.String()})
				cur.Reset()
				curName = defaultName
				seenFile = false
			}
			spec := strings.TrimSpace(rest)
			name := spec
			var deps []string
			if i := strings.IndexByte(spec, '('); i >= 0 {
				name = strings.TrimSpace(spec[:i])
				for _, d := range strings.Split(strings.TrimRight(spec[i+1:], ")"), ",") {
					if d = strings.TrimSpace(d); d != "" {
						deps = append(deps, d)
					}
				}
			}
			if f := strings.Fields(name); len(f) > 0 {
				name = f[0]
			} else {
				name = ""
			}
			c.Modules = append(c.Modules, Module{name, deps})
			curModule = name
			continue
		}
		if rest, ok := strings.CutPrefix(trimmed, "// FILE:"); ok {
			if seenFile {
				sections = append(sections, section{curName, curModule, cur.String()})
				cur.Reset()
			}
			curName = strings.TrimSpace(rest)
			// The name becomes a path when a module is compiled: it must stay below the
			// module's source directory.
			if !filepath.IsLocal(filepath.FromSlash(curName)) {
				return nil, fmt.Errorf("// FILE: %q is not a relative path inside the test", curName)
			}
			seenFile = true
			continue
		}
		// RegisteredDirectivesParser.DIRECTIVE_PATTERN: `^//\s*([A-Z0-9_]+)(:[ \t]*(.*))? *$`.
		if rest, ok := strings.CutPrefix(trimmed, "//"); ok {
			rest = strings.TrimLeft(rest, " \t")
			if colon := strings.IndexByte(rest, ':'); colon >= 0 {
				if name := rest[:colon]; isDirectiveName(name) {
					c.Directives = append(c.Directives, [2]string{name, strings.TrimSpace(rest[colon+1:])})
				}
			} else if isDirectiveName(rest) {
				c.Directives = append(c.Directives, [2]string{rest, ""})
			}
		}
		cur.WriteString(line)
	}
	sections = append(sections, section{curName, curModule, cur.String()})
	for _, s := range sections {
		clean, diags, err := StripMarkup(s.text, len(c.Files))
		if err != nil {
			return nil, err
		}
		c.Expected = append(c.Expected, diags...)
		c.Files = append(c.Files, TestFile{s.name, s.module, clean})
	}
	slices.SortFunc(c.Expected, compareDiags)
	return c, nil
}

func compareDiags(a, b Diag) int {
	switch {
	case a.File != b.File:
		return a.File - b.File
	case a.Start != b.Start:
		return int(a.Start) - int(b.Start)
	case a.End != b.End:
		return int(a.End) - int(b.End)
	case a.Name != b.Name:
		return strings.Compare(a.Name, b.Name)
	case a.HasArgs != b.HasArgs:
		if a.HasArgs {
			return 1
		}
		return -1
	}
	return strings.Compare(a.Args, b.Args)
}

type marker struct {
	name, args    string
	hasArgs       bool
	lightTreeOnly bool
}

// StripMarkup removes the `<!...!>` / `<!>` markup: the clean text and the diagnostics.
func StripMarkup(text string, file int) (string, []Diag, error) {
	var out strings.Builder
	var diags []Diag
	type open struct {
		start   uint32
		markers []marker
	}
	var stack []open
	b := text
	for i := 0; i < len(b); {
		if b[i] == '<' && i+1 < len(b) && b[i+1] == '!' {
			if i+2 < len(b) && b[i+2] == '>' {
				if len(stack) == 0 {
					return "", nil, fmt.Errorf("unmatched <!> at %d", i)
				}
				o := stack[len(stack)-1]
				stack = stack[:len(stack)-1]
				end := uint32(out.Len())
				for _, m := range o.markers {
					diags = append(diags, Diag{File: file, Start: o.start, End: end, Name: m.name, Args: m.args, HasArgs: m.hasArgs, LightTreeOnly: m.lightTreeOnly})
				}
				i += 3
				continue
			}
			// Opening marker `<!A, B("x")!>`: the closing `!>` outside quotes.
			j := i + 2
			inStr := false
			for j+1 < len(b) {
				switch {
				case b[j] == '"':
					inStr = !inStr
				case b[j] == '\\' && inStr:
					j++
				case b[j] == '!' && !inStr && b[j+1] == '>':
					goto found
				}
				j++
			}
			return "", nil, fmt.Errorf("unterminated marker at %d", i)
		found:
			stack = append(stack, open{uint32(out.Len()), parseMarkerList(text[i+2 : j])})
			i = j + 2
			continue
		}
		out.WriteByte(b[i])
		i++
	}
	if len(stack) > 0 {
		return "", nil, fmt.Errorf("unclosed diagnostic marker")
	}
	return out.String(), diags, nil
}

func isMarkerNameByte(c byte) bool {
	return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '.' || c == ':'
}

func parseMarkerList(inner string) []marker {
	var v []marker
	b := inner
	for i := 0; i < len(b); {
		for i < len(b) && (b[i] == ',' || b[i] == ' ') {
			i++
		}
		start := i
		for i < len(b) && isMarkerNameByte(b[i]) {
			i++
		}
		if start == i {
			break
		}
		m := marker{name: inner[start:i]}
		if i < len(b) && b[i] == '(' {
			j := i + 1
			inStr, depth := false, 1
		scan:
			for j < len(b) {
				switch {
				case b[j] == '"':
					inStr = !inStr
				case b[j] == '\\' && inStr:
					j++
				case b[j] == '(' && !inStr:
					depth++
				case b[j] == ')' && !inStr:
					depth--
					if depth == 0 {
						break scan
					}
				}
				j++
			}
			raw := strings.TrimSpace(inner[i+1 : min(j, len(b))])
			if s, ok := strings.CutPrefix(raw, `"`); ok {
				if s2, ok := strings.CutSuffix(s, `"`); ok {
					raw = s2
				}
			}
			m.args, m.hasArgs = raw, true
			i = j + 1
		}
		// `{LT}`, `{PSI}`, `{JVM}`, ...: the configurations a diagnostic is reported in. A
		// released kotlinc parses with the light tree: a diagnostic of the PSI parser only is not
		// expected; one of the light tree only is positioned on the light tree.
		psiOnly := false
		if i < len(b) && b[i] == '{' {
			end := len(b)
			if k := strings.IndexByte(inner[i:], '}'); k >= 0 {
				end = i + k
			}
			n, psi, lt := 0, 0, 0
			for _, t := range strings.Split(inner[i+1:end], ";") {
				switch t = strings.TrimSpace(t); t {
				case "":
					continue
				case "PSI":
					psi++
				case "LT":
					lt++
				}
				n++
			}
			psiOnly = n > 0 && psi == n
			m.lightTreeOnly = lt > 0 && psi == 0
			i = min(end+1, len(b))
		}
		if !psiOnly {
			v = append(v, m)
		}
	}
	return v
}
