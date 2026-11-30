package lint

// ktlint rules: ParameterListSpacing, StatementWrapping, Filename (see ktlint_rules1.go for the license).

import (
	"fmt"
	"strings"
	"unicode"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

func init() {
	register("ParameterListSpacing", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &parameterListSpacing{maxLen: ktMaxLineLength(cfg)}
		return ruleFunc(func(ctx *FileContext) {
			for _, l := range ctx.Nodes(VALUE_PARAMETER_LIST) {
				r.visitList(ctx, l)
			}
		}), nil
	})
	register("StatementWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		ic := indentConfigFrom(cfg)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, n := range ctx.Nodes(BLOCK) {
				if p, ok := t.ParentOK(n); ok && t.Kind(p) == FUNCTION_LITERAL {
					statementWrappingBlock(ctx, ic, n, p)
				} else {
					statementWrappingBlock(ctx, ic, n, n)
				}
			}
			for _, k := range []Kind{CLASS_BODY, WHEN} {
				for _, n := range ctx.Nodes(k) {
					statementWrappingBlock(ctx, ic, n, n)
				}
			}
			for _, n := range ctx.Nodes(SEMICOLON) {
				statementWrappingSemicolon(ctx, n)
			}
		}), nil
	})
	ktSimple("Filename", filenameRule)
}

type parameterListSpacing struct{ maxLen int }

func (r *parameterListSpacing) removeWS(ctx *FileContext, list, ws NodeID) {
	t := ctx.Tree
	ctx.emitFix(list, t.Start(ws), "Unexpected whitespace", func() []Edit { return []Edit{removeEdit(t, ws)} })
}

func (r *parameterListSpacing) singleSpace(ctx *FileContext, list, ws NodeID) {
	t := ctx.Tree
	ctx.emitFix(list, t.Start(ws), "Expected a single space", func() []Edit { return []Edit{replaceEdit(t, ws, " ")} })
}

func (r *parameterListSpacing) addMissingAfter(ctx *FileContext, list, n NodeID) {
	t := ctx.Tree
	ctx.emitFix(list, t.Start(n), "Whitespace after '"+t.Str(n)+"' is missing", func() []Edit { return []Edit{upsertWhitespaceAfter(t, n, " ")} })
}

func (r *parameterListSpacing) visitList(ctx *FileContext, list NodeID) {
	t := ctx.Tree
	count := 0
	noComments := true
	for c := range children(t, list) {
		if t.Kind(c) == VALUE_PARAMETER {
			count++
		}
		if t.IsPartOfComment(c) {
			noComments = false
		}
	}
	seen := 0
	for el := range children(t, list) {
		switch t.Kind(el) {
		case WHITE_SPACE:
			indent := t.IsWhiteSpaceWithNewline(el)
			switch {
			case count == 0 && noComments:
				r.removeWS(ctx, list, el)
			case seen == 0 && !indent:
				if noComments {
					r.removeWS(ctx, list, el)
				}
			case seen == count && !indent:
				if noComments {
					r.removeWS(ctx, list, el)
				}
			case kindIsOK(t, COMMA)(t.NextCodeSibling(el)):
				r.removeWS(ctx, list, el)
			case !indent && t.Str(el) != " ":
				if kindIsOK(t, COMMA)(t.PrevCodeSibling(el)) {
					r.singleSpace(ctx, list, el)
				}
			}
		case COMMA:
			if n, ok := t.KtNextLeaf(el); ok && !t.IsWhiteSpace(n) && t.Kind(n) != RPAR {
				r.addMissingAfter(ctx, list, el)
			}
		case VALUE_PARAMETER:
			seen++
			r.visitParameter(ctx, list, el)
		}
	}
}

// kindIsOK adapts an (id, ok) result to a kind test.
func kindIsOK(t *Tree, kind Kind) func(NodeID, bool) bool {
	return func(n NodeID, ok bool) bool { return ok && t.Kind(n) == kind }
}

func (r *parameterListSpacing) visitParameter(ctx *FileContext, list, n NodeID) {
	t := ctx.Tree
	if ml, ok := t.FindChild(n, MODIFIER_LIST); ok {
		for ws := range children(t, ml) {
			if t.IsWhiteSpace(ws) {
				r.afterModifier(ctx, list, ws)
			}
		}
		if ws, ok := t.NextSibling(ml); ok && t.IsWhiteSpace(ws) {
			r.afterModifier(ctx, list, ws)
		}
	}
	colon, ok := t.FindChild(n, COLON)
	if !ok {
		return
	}
	if ws, ok := t.KtPrevLeaf(colon); ok && t.IsWhiteSpace(ws) {
		r.removeWS(ctx, list, ws)
	}
	ws, ok := t.KtNextLeaf(colon)
	if !ok || !t.IsWhiteSpace(ws) {
		r.addMissingAfter(ctx, list, colon)
		return
	}
	withModifiers := false
	if tr, ok := t.FindChild(n, TYPE_REFERENCE); ok {
		_, withModifiers = t.FindChild(tr, MODIFIER_LIST)
	}
	switch {
	case withModifiers && t.IsWhiteSpaceWithNewline(ws):
	case r.typeDoesNotFitAfterColon(ctx, ws):
	case t.Str(ws) != " ":
		r.singleSpace(ctx, list, ws)
	}
}

func (r *parameterListSpacing) afterModifier(ctx *FileContext, list, ws NodeID) {
	t := ctx.Tree
	if t.IsWhiteSpaceWithNewline(ws) {
		if p, ok := t.PrevCodeSibling(ws); ok {
			m, ok := p, true
			if t.Kind(p) == MODIFIER_LIST {
				m, ok = t.LastChild(p)
			}
			if ok && t.Kind(m) == ANNOTATION_ENTRY {
				return
			}
		}
	}
	if t.Str(ws) != " " {
		r.singleSpace(ctx, list, ws)
	}
}

func (r *parameterListSpacing) typeDoesNotFitAfterColon(ctx *FileContext, ws NodeID) bool {
	t := ctx.Tree
	if !t.IsWhiteSpaceWithNewline(ws) {
		return false
	}
	tr, ok := t.NextCodeSibling(ws)
	if !ok || t.Kind(tr) != TYPE_REFERENCE {
		return false
	}
	lineLength := func(n NodeID) int { return t.LineLength(ctx.lineLeaves(n)) }
	text := t.Str(ws)
	indent := text[strings.LastIndexByte(text, '\n')+1:]
	return lineLength(ws)+1+lineLength(tr)-UTF16Len(indent) > r.maxLen
}

func statementWrappingBlock(ctx *FileContext, ic *indentConfig, visited, n NodeID) {
	t := ctx.Tree
	if l, ok := t.FindChild(n, LBRACE); ok {
		if nl, ok := t.KtNextCodeLeaf(l); ok && t.Kind(nl) == RBRACE {
			return
		}
	}
	_, hasParams := t.FindChild(n, VALUE_PARAMETER_LIST)
	if t.Kind(n) == FUNCTION_LITERAL && !t.TextContains(n, '\n') {
		if b, ok := t.FindChild(n, BLOCK); ok {
			count := 0
			for c := range children(t, b) {
				if k := t.Kind(c); k != VALUE_PARAMETER_LIST && k != ARROW {
					count++
				}
			}
			if count <= 1 {
				return
			}
		}
	}
	if p, ok := t.ParentOK(n); ok && t.Kind(p) == CLASS && t.HasModifier(p, ENUM_KEYWORD) {
		if ml, ok := t.FindChild(p, MODIFIER_LIST); ok {
			for c := range children(t, ml) {
				if t.Kind(c) == ANNOTATION_ENTRY || t.IsWhiteSpace(c) {
					continue
				}
				if t.NoNewlineInClosedRange(t.FirstLeaf(c), t.LastLeaf(p)) {
					return
				}
				break
			}
		}
	}
	lbrace, ok := t.FindChild(n, LBRACE)
	if !ok {
		return
	}
	anchor := lbrace
	if t.Kind(n) == FUNCTION_LITERAL && hasParams {
		a, ok := t.FindChild(n, ARROW)
		if !ok {
			return
		}
		anchor = a
	}
	if ncl, ok := t.KtNextCodeLeaf(anchor); ok && t.NoNewlineInClosedRange(anchor, ncl) {
		ctx.emitFix(visited, t.Start(ncl), "Missing newline after '"+t.Str(anchor)+"'", func() []Edit {
			var indent string
			if t.Kind(n) == WHEN {
				indent = ic.childIndentOf(t, anchor)
			} else {
				p, ok := t.ParentOK(anchor)
				if !ok {
					return nil
				}
				indent = ic.childIndentOf(t, p)
			}
			return []Edit{upsertWhitespaceAfter(t, anchor, indent)}
		})
	}
	if rbrace, ok := t.FindChild(n, RBRACE); ok {
		if pcl, ok := t.KtPrevCodeLeaf(rbrace); ok && t.NoNewlineInClosedRange(pcl, rbrace) {
			ctx.emitFix(visited, t.Start(rbrace), "Missing newline before '}'", func() []Edit {
				p, ok := t.ParentOK(rbrace)
				if !ok {
					return nil
				}
				return []Edit{upsertWhitespaceBefore(t, rbrace, t.KtIndent(p))}
			})
		}
	}
}

func statementWrappingSemicolon(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	p, ok := t.KtPrevCodeLeaf(n)
	if !ok {
		return
	}
	prev := t.LastLeaf(p)
	nx, ok := t.KtNextCodeLeaf(n)
	if !ok {
		return
	}
	next := t.FirstLeaf(nx)
	if parentKind(t, prev) == ENUM_ENTRY && t.Kind(next) == RBRACE {
		return
	}
	if t.NoNewlineInClosedRange(prev, next) {
		ctx.emitFix(n, t.Start(n)+1, "Missing newline after '"+t.Str(n)+"'", func() []Edit {
			return []Edit{upsertWhitespaceAfter(t, n, t.KtIndent(prev))}
		})
	}
}

var pascalCaseRegexp = regexIgnoringDiacritics("[A-Z][A-Za-z0-9]*")

type topLevelDeclaration struct {
	kind       Kind
	identifier string
}

func filenameNotPrivate(t *Tree, n NodeID) bool {
	ml, ok := t.FindChild(n, MODIFIER_LIST)
	if !ok {
		return true
	}
	for c := range children(t, ml) {
		if t.Str(c) == "private" {
			return false
		}
	}
	return true
}

func topLevelDeclarations(t *Tree, kind Kind, any bool) []topLevelDeclaration {
	var out []topLevelDeclaration
	for c := range children(t, 0) {
		if (!any && t.Kind(c) != kind) || !filenameNotPrivate(t, c) {
			continue
		}
		id, ok := t.FindChild(c, IDENTIFIER)
		if !ok {
			continue
		}
		d := topLevelDeclaration{t.Kind(c), unquote(t.Str(id))}
		dup := false
		for _, o := range out {
			dup = dup || o == d
		}
		if !dup {
			out = append(out, d)
		}
	}
	return out
}

func filenameRule(ctx *FileContext) {
	path := ctx.Path
	if !strings.HasSuffix(path, ".kt") || strings.HasSuffix(path, "package.kt") {
		return
	}
	name := path[strings.LastIndexAny(path, "/\\")+1:]
	if i := strings.IndexByte(name, '.'); i >= 0 {
		name = name[:i]
	}
	t := ctx.Tree
	pascal := func() string {
		if pascalCaseRegexp.MatchString(name) {
			return ""
		}
		return fmt.Sprintf("File name '%s.kt' should conform PascalCase", name)
	}
	var msg string
	if classes := topLevelDeclarations(t, CLASS, false); len(classes) == 1 {
		className := classes[0].identifier
		notExtending := false
		for c := range children(t, 0) {
			if !filenameNotPrivate(t, c) {
				continue
			}
			switch k := t.Kind(c); k {
			case OBJECT_DECLARATION, TYPEALIAS, PROPERTY:
				notExtending = true
			case FUN:
				if tr, ok := t.FindChild(c, TYPE_REFERENCE); !ok || !strings.Contains(t.Str(tr), className) {
					notExtending = true
				}
			}
		}
		if notExtending {
			msg = pascal()
		} else if name != className {
			msg = fmt.Sprintf("File '%s.kt' contains a single class, and possibly related top level declarations for that class. The file should be named after the class, '%s.kt'", name, className)
		}
	} else if all := topLevelDeclarations(t, 0, true); len(all) == 1 && (all[0].kind == OBJECT_DECLARATION || all[0].kind == TYPEALIAS) {
		id := all[0].identifier
		pc := id
		for i, r := range id {
			if u := unicode.ToUpper(r); upperIsSingle(r) {
				pc = string(u) + id[i+len(string(r)):]
			}
			break
		}
		if name != pc {
			msg = fmt.Sprintf("File '%s.kt' contains a single top level declaration and should be named '%s.kt'", name, pc)
		}
	} else {
		msg = pascal()
	}
	if msg != "" {
		ctx.emit(0, 0, msg)
	}
}

// upperIsSingle: Rust's char::to_uppercase of r is one char (Kotlin uppercaseChar keeps the
// char otherwise).
func upperIsSingle(r rune) bool { return len([]rune(strings.ToUpper(string(r)))) == 1 }
