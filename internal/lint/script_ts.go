package lint

// Type stripping for TypeScript rule files (script/typescript.rs): erases type-only syntax and
// keeps everything else byte-for-byte (blanked with spaces, so positions in error messages stay
// valid), like Node's --experimental-strip-types.
//
// Supported: type annotations on variables, parameters (also optional `x?:`) and return types;
// `as T` / `satisfies T`; generic parameter lists of functions and classes; `interface` and
// `type` declarations; `import type` / `export type`. Syntax that needs code generation (enums,
// namespaces, parameter properties, decorators) is rejected with an error.

import (
	"fmt"
	"slices"
	"strings"
)

type jsTok uint8

const (
	jsIdent jsTok = iota
	jsPunct
	jsStr
	jsNum
	jsComment
	jsSpace
)

type jsToken struct {
	kind       jsTok
	start, end int
}

func isASCIISpace(c byte) bool {
	return c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\f'
}

func isASCIIDigit(c byte) bool { return c >= '0' && c <= '9' }

func isASCIIAlnum(c byte) bool { return isASCIIAlpha(c) || isASCIIDigit(c) }

// jsTokenize splits src into tokens (byte ranges). Template literals are single tokens (their
// ${} parts are kept verbatim), which is enough for type stripping and module rewriting.
func jsTokenize(src string) ([]jsToken, error) {
	var out []jsToken
	b := src
	for i := 0; i < len(b); {
		c := b[i]
		start := i
		var kind jsTok
		switch {
		case isASCIISpace(c):
			for i < len(b) && isASCIISpace(b[i]) {
				i++
			}
			kind = jsSpace
		case strings.HasPrefix(src[i:], "//"):
			for i < len(b) && b[i] != '\n' {
				i++
			}
			kind = jsComment
		case strings.HasPrefix(src[i:], "/*"):
			e := strings.Index(src[i+2:], "*/")
			if e < 0 {
				return nil, fmt.Errorf("unterminated comment")
			}
			i = i + 2 + e + 2
			kind = jsComment
		case c == '"' || c == '\'' || c == '`':
			i++
			depth := 0
			for i < len(b) {
				if b[i] == '\\' {
					i += 2
					continue
				}
				if c == '`' && strings.HasPrefix(src[i:], "${") {
					depth++
					i += 2
					continue
				}
				if c == '`' && depth > 0 && b[i] == '}' {
					depth--
				} else if b[i] == c && depth == 0 {
					break
				}
				i++
			}
			if i >= len(b) {
				return nil, fmt.Errorf("unterminated string at offset %d", start)
			}
			i++
			kind = jsStr
		case isASCIIDigit(c):
			for i < len(b) && (isASCIIAlnum(b[i]) || b[i] == '.' || b[i] == '_') {
				i++
			}
			kind = jsNum
		case isASCIIAlpha(c) || c == '_' || c == '$' || c >= 0x80:
			for i < len(b) && (isASCIIAlnum(b[i]) || b[i] == '_' || b[i] == '$' || b[i] >= 0x80) {
				i++
			}
			kind = jsIdent
		default:
			// `=>`, `?.`, `...` matter; other punctuation is single characters.
			switch {
			case strings.HasPrefix(src[i:], "=>"), strings.HasPrefix(src[i:], "?."):
				i += 2
			case strings.HasPrefix(src[i:], "..."):
				i += 3
			default:
				i++
			}
			kind = jsPunct
		}
		out = append(out, jsToken{kind, start, i})
	}
	return out, nil
}

// jsCode are the tokens of src that are not whitespace or comments.
type jsCode struct {
	src  string
	toks []jsToken
	code []int
}

func newJSCode(src string) (*jsCode, error) {
	toks, err := jsTokenize(src)
	if err != nil {
		return nil, err
	}
	c := &jsCode{src: src, toks: toks}
	for i, t := range toks {
		if t.kind != jsSpace && t.kind != jsComment {
			c.code = append(c.code, i)
		}
	}
	return c, nil
}

// t is the text of code token k ("" out of range).
func (c *jsCode) t(k int) string {
	if k < 0 || k >= len(c.code) {
		return ""
	}
	tok := c.toks[c.code[k]]
	return c.src[tok.start:tok.end]
}

func (c *jsCode) kind(k int) jsTok { return c.toks[c.code[k]].kind }

// span is the byte range of code tokens a..b.
func (c *jsCode) span(a, b int) [2]int {
	start := c.toks[c.code[a]].start
	if b > 0 {
		return [2]int{start, c.toks[c.code[b-1]].end}
	}
	return [2]int{start, start}
}

// skipType skips a type starting at code index k; stops at depth 0 before one of stops.
func (c *jsCode) skipType(k int, stops ...string) int {
	depth := 0
	for k < len(c.code) {
		s := c.t(k)
		if depth == 0 && slices.Contains(stops, s) {
			break
		}
		switch s {
		case "(", "[", "{", "<":
			depth++
		case ")", "]", "}", ">":
			if depth == 0 {
				return k
			}
			depth--
		}
		k++
	}
	return k
}

// stripTypeScript returns src with TypeScript type syntax replaced by spaces.
func stripTypeScript(src string) (string, error) {
	c, err := newJSCode(src)
	if err != nil {
		return "", err
	}
	n := len(c.code)
	t := c.t
	var erase [][2]int
	// Open brackets: `(` of a parameter list is true, any other bracket false.
	var parenIsParams []bool
	afterGenerics := -1
	pop := func() {
		if len(parenIsParams) > 0 {
			parenIsParams = parenIsParams[:len(parenIsParams)-1]
		}
	}
	for k := 0; k < n; {
		s := t(k)
		nextIsIdent := k+1 < n && c.kind(k+1) == jsIdent
		prevIs := func(xs ...string) bool { return k > 0 && slices.Contains(xs, t(k-1)) }
		switch {
		case (s == "enum" || s == "namespace" || s == "declare" || s == "abstract") && nextIsIdent:
			return "", fmt.Errorf("`%s` declarations are not supported in TypeScript rules (offset %d)", s, c.toks[c.code[k]].start)
		case s == "@":
			return "", fmt.Errorf("decorators are not supported in TypeScript rules (offset %d)", c.toks[c.code[k]].start)
		case s == "interface" && nextIsIdent && (k == 0 || prevIs(";", "}", "export")):
			// `interface X ... { ... }`
			j := k
			for j < n && t(j) != "{" {
				j++
			}
			depth := 0
			for ; j < n; j++ {
				if t(j) == "{" {
					depth++
				} else if t(j) == "}" {
					depth--
					if depth == 0 {
						break
					}
				}
			}
			from := k
			if prevIs("export") {
				from = k - 1
			}
			erase = append(erase, c.span(from, j+1))
			k = j + 1
			continue
		case s == "type" && k+1 < n && (c.kind(k+1) == jsIdent || t(k+1) == "{") && (k == 0 || prevIs(";", "}", "export", "import")):
			from := k
			if prevIs("export", "import") {
				from = k - 1
			}
			j, depth := k, 0
			for ; j < n; j++ {
				switch t(j) {
				case "(", "[", "{", "<":
					depth++
				case ")", "]", "}", ">":
					depth--
				case ";":
					if depth == 0 {
						goto typeEnd
					}
				}
			}
		typeEnd:
			erase = append(erase, c.span(from, min(j+1, n)))
			k = j + 1
			continue
		case s == "(":
			// A parameter list: after `function name`, `function`, a method name in a class or
			// object (`name(` followed later by `{`), or an arrow function `(...) =>`.
			depth, j := 0, k
			for ; j < n; j++ {
				if t(j) == "(" {
					depth++
				} else if t(j) == ")" {
					depth--
					if depth == 0 {
						break
					}
				}
			}
			after := t(j + 1)
			arrowWithReturnType := after == ":" && t(c.skipType(j+2, "=>", "{", ";", ")")) == "=>"
			prevIdent := k > 0 && c.kind(k-1) == jsIdent
			isParams := after == "=>" || arrowWithReturnType || k == afterGenerics ||
				(after == "{" && prevIdent && !prevIs("if", "for", "while", "switch", "catch", "with")) ||
				(after == ":" && (prevIdent || prevIs("function"))) ||
				prevIs("function") ||
				(k > 1 && t(k-2) == "function")
			parenIsParams = append(parenIsParams, isParams)
			if isParams && after == ":" {
				// Return type: up to `{` or `=>`.
				end := c.skipType(j+2, "{", "=>")
				erase = append(erase, c.span(j+1, end))
			}
		case s == ")":
			pop()
		case s == "{" || s == "[":
			parenIsParams = append(parenIsParams, false)
		case s == "}" || s == "]":
			pop()
		case s == "<" && k > 0 && (t(k-1) == "function" || (k > 1 && (t(k-2) == "function" || t(k-2) == "class")) || (c.kind(k-1) == jsIdent && t(k+1) != "" && c.isGenericParams(k))):
			// Generic parameter list of a function or class.
			depth, j := 0, k
			for ; j < n; j++ {
				if t(j) == "<" {
					depth++
				} else if t(j) == ">" {
					depth--
					if depth == 0 {
						break
					}
				}
			}
			erase = append(erase, c.span(k, j+1))
			k = j + 1
			afterGenerics = k
			continue
		case s == ":":
			inParams := len(parenIsParams) > 0 && parenIsParams[len(parenIsParams)-1]
			prev := t(k - 1)
			isDeclaration := k >= 2 && (t(k-2) == "let" || t(k-2) == "const" || t(k-2) == "var")
			isParam := inParams && k >= 1 && (c.kind(k-1) == jsIdent || prev == "?" || prev == "]" || prev == "}")
			if isDeclaration || isParam {
				from := k
				if prev == "?" && isParam {
					from = k - 1
				}
				end := c.skipType(k+1, ",", ")", "=", ";", "{")
				erase = append(erase, c.span(from, end))
				k = end
				continue
			}
		case (s == "as" || s == "satisfies") && ((k > 0 && c.kind(k-1) != jsPunct) || prevIs(")", "]", "}")):
			// `import { a as b }` / `export { a as b }`: the enclosing brace follows the keyword.
			depth, open := 0, -1
		scan:
			for x := k - 1; x >= 0; x-- {
				switch t(x) {
				case "}":
					depth++
				case "{":
					if depth == 0 {
						open = x
						break scan
					}
					depth--
				case ";":
					if depth == 0 {
						break scan
					}
				}
			}
			inImport := open > 0 && (t(open-1) == "import" || t(open-1) == "export" || t(open-1) == "type")
			if !inImport && c.kind(k) == jsIdent {
				end := c.skipType(k+1, ",", ")", ";", "]", "}", "?", ":", "==")
				erase = append(erase, c.span(k, end))
				k = end
				continue
			}
		case s == "!" && k > 0 && c.kind(k-1) == jsIdent && slices.Contains([]string{".", ")", ";", ",", "]", "}", ""}, t(k+1)):
			// Non-null assertion `x!.y`.
			erase = append(erase, c.span(k, k+1))
		}
		k++
	}
	out := []byte(src)
	for _, e := range erase {
		for i := e[0]; i < e[1]; i++ {
			if out[i] != '\n' {
				out[i] = ' '
			}
		}
	}
	return string(out), nil
}

// isGenericParams: `name<T, U>(`, a generic parameter list directly followed by a parameter
// list.
func (c *jsCode) isGenericParams(k int) bool {
	depth := 0
	for j := k; j < len(c.code) && j < k+64; j++ {
		switch c.t(j) {
		case "<":
			depth++
		case ">":
			depth--
			if depth == 0 {
				return c.t(j+1) == "(" && j+1 < len(c.code)
			}
		case ";", "{", "}", "=":
			return false
		}
	}
	return false
}

// moduleToScript rewrites the module syntax of a rule script for a script evaluation (goja has
// no ES modules): `export default X` assigns X to the module's default export, other `export`
// keywords are dropped (`export { ... }` lists entirely), and `import` declarations are
// rejected (rule scripts have no module loader). The result evaluates to the default export.
func moduleToScript(src string) (string, error) {
	c, err := newJSCode(src)
	if err != nil {
		return "", err
	}
	out := []byte(src)
	blank := func(a, b int) {
		for i := a; i < b; i++ {
			if out[i] != '\n' {
				out[i] = ' '
			}
		}
	}
	const target = "__ktrs_default="
	var inserts []int // offsets of `export default` (rewritten to the assignment)
	depth := 0
	for k := 0; k < len(c.code); k++ {
		s := c.t(k)
		switch s {
		case "{", "(", "[":
			depth++
			continue
		case "}", ")", "]":
			depth--
			continue
		}
		if depth != 0 || c.kind(k) != jsIdent {
			continue
		}
		// `import` and `export` are reserved words: at the module's top level they start a
		// declaration unless they are a property name (`a.export`).
		if p := c.t(k - 1); p == "." || p == "?." {
			continue
		}
		switch s {
		case "import":
			if next := c.t(k + 1); next != "(" && next != "." {
				return "", fmt.Errorf("`import` is not supported in rule scripts (offset %d)", c.toks[c.code[k]].start)
			}
		case "export":
			sp := c.span(k, k+1)
			switch next := c.t(k + 1); {
			case next == "default":
				end := c.span(k+1, k+2)[1]
				blank(sp[0], end)
				inserts = append(inserts, sp[0])
				k++
			case next == "{" || next == "*":
				// `export { a, b as c }` / `export * from "m"`: up to the statement's end.
				j := k + 1
				for j < len(c.code) && c.t(j) != ";" && !(c.t(j) == "}" && next == "{") {
					j++
				}
				if next == "{" {
					for j+1 < len(c.code) && c.t(j+1) != ";" && c.kind(j+1) != jsPunct {
						j++
					}
					if c.t(j+1) == ";" {
						j++
					}
				}
				blank(sp[0], c.span(k, min(j+1, len(c.code)))[1])
				k = j
			default:
				blank(sp[0], sp[1])
			}
		}
	}
	var b strings.Builder
	b.WriteString("(function(){\"use strict\";var __ktrs_default;")
	last := 0
	for _, at := range inserts {
		b.Write(out[last:at])
		b.WriteString(target)
		last = at
	}
	b.Write(out[last:])
	b.WriteString("\n;return __ktrs_default;})()")
	return b.String(), nil
}
