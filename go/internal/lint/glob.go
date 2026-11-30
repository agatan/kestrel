package lint

import (
	"fmt"
	"regexp"
	"strings"
	"sync"
	"unicode/utf8"
)

// Glob is a Java NIO glob pattern (FileSystem.getPathMatcher("glob:...")) as used by detekt's
// includes/excludes: the port of glob.rs (sun.nio.fs.Globs.toRegexPattern, Unix flavour). `*`
// stays within a path segment, `**` crosses segments, `?` is one non-separator character,
// `{a,b}` alternation (not nested), `[...]` classes (which never match `/`).
type Glob struct {
	re *regexp.Regexp
	// fast are the alternatives of a pattern made of literals, `*`, `**`, `?` and `{a,b}` groups
	// only (the common detekt excludes), matched without the regexp engine (nil: use re).
	fast [][]globTok
}

// globTok is a literal, `*` (within a segment), `**` (anything) or `?` (one non-`/` char).
type globTok struct {
	kind byte // 'l', '*', 'D', '?'
	lit  string
}

const (
	regexMeta = ".^$+{[]|()"
	globMeta  = "\\*?[{"
)

var compiledGlobs sync.Map // pattern -> *Glob

// NewGlob compiles pattern (once per process).
func NewGlob(pattern string) (*Glob, error) {
	if g, ok := compiledGlobs.Load(pattern); ok {
		return g.(*Glob), nil
	}
	p := strings.TrimPrefix(pattern, "glob:")
	if strings.HasPrefix(p, "regex:") {
		return nil, fmt.Errorf("invalid glob: %s: only glob patterns are supported", p)
	}
	src, err := globToRegex(p)
	if err != nil {
		return nil, fmt.Errorf("invalid glob: %s", err)
	}
	re, err := regexp.Compile(src)
	if err != nil {
		return nil, fmt.Errorf("invalid glob: %s: %v", p, err)
	}
	g := &Glob{re: re, fast: fastGlob(p)}
	compiledGlobs.Store(pattern, g)
	return g, nil
}

func (g *Glob) Matches(path string) bool {
	if g.fast != nil {
		for _, alt := range g.fast {
			if matchGlobToks(alt, path) {
				return true
			}
		}
		return false
	}
	return g.re.MatchString(path)
}

// fastGlob expands the groups of a pattern without classes and escapes into token lists (nil:
// the pattern needs the regexp).
func fastGlob(p string) [][]globTok {
	if strings.ContainsAny(p, `[]\`) {
		return nil
	}
	alts := []string{""}
	for len(p) > 0 {
		open := strings.IndexByte(p, '{')
		if open < 0 {
			for i := range alts {
				alts[i] += p
			}
			break
		}
		close := strings.IndexByte(p[open:], '}')
		if close < 0 || strings.IndexByte(p[open+1:open+close], '{') >= 0 {
			return nil
		}
		var next []string
		for _, a := range alts {
			for _, o := range strings.Split(p[open+1:open+close], ",") {
				next = append(next, a+p[:open]+o)
			}
		}
		alts, p = next, p[open+close+1:]
		if len(alts) > 64 {
			return nil
		}
	}
	if strings.ContainsAny(strings.Join(alts, ""), "{}") {
		return nil
	}
	out := make([][]globTok, 0, len(alts))
	for _, a := range alts {
		var toks []globTok
		for i := 0; i < len(a); {
			switch {
			case strings.HasPrefix(a[i:], "**"):
				toks = append(toks, globTok{kind: 'D'})
				i += 2
			case a[i] == '*':
				toks = append(toks, globTok{kind: '*'})
				i++
			case a[i] == '?':
				toks = append(toks, globTok{kind: '?'})
				i++
			default:
				j := i
				for j < len(a) && a[j] != '*' && a[j] != '?' {
					j++
				}
				toks = append(toks, globTok{kind: 'l', lit: a[i:j]})
				i = j
			}
		}
		out = append(out, toks)
	}
	return out
}

// matchGlobToks matches s entirely against toks (backtracking over the stars).
func matchGlobToks(toks []globTok, s string) bool {
	for len(toks) > 0 {
		t := toks[0]
		switch t.kind {
		case 'l':
			if !strings.HasPrefix(s, t.lit) {
				return false
			}
			s = s[len(t.lit):]
		case '?':
			r, n := utf8.DecodeRuneInString(s)
			if n == 0 || r == '/' {
				return false
			}
			s = s[n:]
		case '*', 'D':
			rest := toks[1:]
			for i := 0; ; {
				if matchGlobToks(rest, s[i:]) {
					return true
				}
				if i >= len(s) || (t.kind == '*' && s[i] == '/') {
					return false
				}
				_, n := utf8.DecodeRuneInString(s[i:])
				i += n
			}
		}
		toks = toks[1:]
	}
	return s == ""
}

// globToRegex translates to Go's RE2 syntax. Java intersects every class with [^/]
// (`[[^/]&&[...]]`); RE2 has no intersection, so a negated class gets `/` added to it and the
// ranges of a positive class are split around `/`.
func globToRegex(glob string) (string, error) {
	chars := []rune(glob)
	var re strings.Builder
	re.WriteString("^")
	inGroup := false
	for i := 0; i < len(chars); {
		c := chars[i]
		i++
		switch c {
		case '\\':
			if i == len(chars) {
				return "", fmt.Errorf("no character to escape")
			}
			next := chars[i]
			if strings.ContainsRune(globMeta, next) || strings.ContainsRune(regexMeta, next) {
				re.WriteByte('\\')
			}
			re.WriteRune(next)
			i++
		case '/':
			re.WriteByte('/')
		case '[':
			// Items of the class: single characters and ranges.
			type item struct{ lo, hi rune }
			var items []item
			negated := false
			if i < len(chars) && chars[i] == '^' {
				items = append(items, item{'^', '^'})
				i++
			} else {
				if i < len(chars) && chars[i] == '!' {
					negated = true
					i++
				}
				if i < len(chars) && chars[i] == '-' {
					items = append(items, item{'-', '-'})
					i++
				}
			}
			hasRangeStart := false
			last := rune(0)
			for i < len(chars) {
				c := chars[i]
				i++
				if c == ']' {
					break
				}
				if c == '/' {
					return "", fmt.Errorf("explicit 'name separator' in class")
				}
				if c == '-' {
					if !hasRangeStart {
						return "", fmt.Errorf("invalid range")
					}
					if i >= len(chars) {
						// Java keeps a trailing `-` literally (the class is unterminated anyway).
						items = append(items, item{'-', '-'})
						break
					}
					c2 := chars[i]
					i++
					if c2 < last {
						return "", fmt.Errorf("invalid range")
					}
					items[len(items)-1].hi = c2
					hasRangeStart = false
					continue
				}
				items = append(items, item{c, c})
				hasRangeStart = true
				last = c
			}
			re.WriteByte('[')
			if negated {
				re.WriteString("^/")
			}
			for _, it := range items {
				if !negated && it.lo <= '/' && '/' <= it.hi {
					// Split around '/': the class never matches the separator.
					if it.lo < '/' {
						writeClassRange(&re, it.lo, '/'-1)
					}
					if it.hi > '/' {
						writeClassRange(&re, '/'+1, it.hi)
					}
					continue
				}
				writeClassRange(&re, it.lo, it.hi)
			}
			if len(items) == 0 && !negated {
				// Java's `[[^/]&&[]]` matches nothing.
				re.WriteString(`^\x00-\x{10FFFF}`)
			}
			re.WriteByte(']')
		case '{':
			if inGroup {
				return "", fmt.Errorf("cannot nest groups")
			}
			re.WriteString("(?:(?:")
			inGroup = true
		case '}':
			if inGroup {
				re.WriteString("))")
				inGroup = false
			} else {
				re.WriteString(`\}`)
			}
		case ',':
			if inGroup {
				re.WriteString(")|(?:")
			} else {
				re.WriteByte(',')
			}
		case '*':
			if i < len(chars) && chars[i] == '*' {
				re.WriteString(".*")
				i++
			} else {
				re.WriteString("[^/]*")
			}
		case '?':
			re.WriteString("[^/]")
		default:
			if strings.ContainsRune(regexMeta, c) {
				re.WriteByte('\\')
			}
			re.WriteRune(c)
		}
	}
	if inGroup {
		return "", fmt.Errorf("missing '}'")
	}
	re.WriteByte('$')
	return re.String(), nil
}

func writeClassRange(re *strings.Builder, lo, hi rune) {
	writeClassRune(re, lo)
	if hi != lo {
		re.WriteByte('-')
		writeClassRune(re, hi)
	}
}

func writeClassRune(re *strings.Builder, r rune) {
	if strings.ContainsRune(`\]-^[`, r) {
		re.WriteByte('\\')
	}
	re.WriteRune(r)
}
