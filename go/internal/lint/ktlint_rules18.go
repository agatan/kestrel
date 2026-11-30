package lint

// ktlint rule FunctionSignature (see ktlint_rules1.go for the license).

import (
	"math"
	"strconv"
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// parseForceMultilineThreshold: unset and invalid (non-positive or non-numeric) values mean
// "never force" (Int.MAX_VALUE).
func parseForceMultilineThreshold(v string) int {
	if n, err := strconv.ParseInt(strings.TrimSpace(v), 10, 64); err == nil && n > 0 && n <= math.MaxInt32 {
		return int(n)
	}
	return math.MaxInt32
}

type bodyWrapping int

const (
	bodyWrappingDefault bodyWrapping = iota
	bodyWrappingMultiline
	bodyWrappingAlways
)

func init() {
	register("FunctionSignature", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &functionSignature{
			style:   ktCodeStyle(cfg),
			ic:      indentConfigFrom(cfg),
			maxLen:  ktMaxLineLength(cfg),
			minimum: parseForceMultilineThreshold(cfg.String("forceMultilineWhenParameterCountGreaterOrEqualThan", "2147483647")),
		}
		switch strings.ToLower(strings.TrimSpace(cfg.String("functionBodyExpressionWrapping", "default"))) {
		case "multiline":
			r.wrapping = bodyWrappingMultiline
		case "always":
			r.wrapping = bodyWrappingAlways
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, fun := range ctx.Nodes(FUN) {
				vpl, ok := t.FindChild(fun, VALUE_PARAMETER_LIST)
				if !ok {
					continue
				}
				v := &fsVisit{r: r, t: t, ctx: ctx, fun: fun, vpl: vpl}
				v.sig, v.hasSig = fsSignature(t, fun)
				if v.hasSig {
					comment := false
					v.sig.each(t, func(l NodeID) {
						if k := t.Kind(l); k == EOL_COMMENT || k == BLOCK_COMMENT {
							comment = true
						}
					})
					if comment {
						continue
					}
				}
				v.visit()
			}
		}), nil
	})
}

type functionSignature struct {
	style    codeStyle
	ic       *indentConfig
	maxLen   int
	minimum  int
	wrapping bodyWrapping
}

// leafRange is a contiguous run of leaves (first..=last in preorder).
type leafRange struct{ first, last NodeID }

func (r leafRange) each(t *Tree, f func(NodeID)) {
	for n := r.first; n <= r.last; n++ {
		if t.IsLeaf(n) {
			f(n)
		}
	}
}

func (r leafRange) text(t *Tree) string { return t.StrRange(t.Start(r.first), t.End(r.last)) }

// leavesBetween is childrenBetween over the leaves of node: from the leaf start up to and
// including the first leaf matching end (or the last leaf of node).
func leavesBetween(t *Tree, node, start NodeID, end func(NodeID) bool) (leafRange, bool) {
	se := t.SubtreeEnd(node)
	if !(start > node && start < se && t.IsLeaf(start)) {
		return leafRange{}, false
	}
	last := start
	for n := start + 1; n < se; n++ {
		if t.IsLeaf(n) {
			last = n
			if end(n) {
				break
			}
		}
	}
	return leafRange{start, last}, true
}

func fsFirstCodeChild(t *Tree, fun NodeID) (NodeID, bool) {
	ml, ok := t.FindChild(fun, MODIFIER_LIST)
	if !ok {
		return t.KtNextCodeLeaf(fun)
	}
	for c := range children(t, ml) {
		switch t.Kind(c) {
		case CONTEXT_PARAMETER_LIST:
			after, ok := t.KtNextLeaf(t.LastLeaf(c))
			if ok && t.IsWhiteSpaceWithNewline(after) {
				return t.KtNextLeaf(after)
			}
			return c, true
		case ANNOTATION, ANNOTATION_ENTRY, WHITE_SPACE:
		default:
			return c, true
		}
	}
	return t.NextCodeSibling(ml)
}

func fsSignature(t *Tree, fun NodeID) (leafRange, bool) {
	fc, ok := fsFirstCodeChild(t, fun)
	if !ok {
		return leafRange{}, false
	}
	first := t.FirstLeaf(fc)
	blockStart, hasBlock := NodeID(0), false
	if b, ok := t.FindChild(fun, BLOCK); ok {
		blockStart, hasBlock = t.FirstChild(b)
	}
	eq, hasEq := t.FindChild(fun, EQ)
	return leavesBetween(t, fun, first, func(n NodeID) bool { return (hasBlock && n == blockStart) || (hasEq && n == eq) })
}

type fsVisit struct {
	r        *functionSignature
	t        *Tree
	ctx      *FileContext
	fun, vpl NodeID
	sig      leafRange
	hasSig   bool
}

func (v *fsVisit) sigText() string {
	if !v.hasSig {
		return ""
	}
	return v.sig.text(v.t)
}

func (v *fsVisit) wsLen(n NodeID, ok bool) int {
	if !ok {
		return 0
	}
	return UTF16Len(v.t.Str(n))
}

func (v *fsVisit) emit(offset uint32, msg string, fix func() []Edit) {
	v.ctx.emitFix(v.fun, offset, msg, fix)
}

func (v *fsVisit) params() []NodeID { return childrenOfKind(v.t, v.vpl, VALUE_PARAMETER) }

func (v *fsVisit) visit() {
	t, r := v.t, v.r
	params := v.params()
	force := len(params) >= r.minimum
	for _, p := range params {
		if t.TextContains(p, '\n') {
			force = true
		}
		if r.style == styleKtlintOfficial {
			if ml, ok := t.FindChild(p, MODIFIER_LIST); ok {
				if _, ok := t.FindChild(ml, ANNOTATION_ENTRY); ok {
					force = true
				}
			}
		}
	}
	_, hasEq := t.FindChild(v.fun, EQ)
	if r.maxLen == maxLineLengthOff {
		single := !strings.Contains(v.sigText(), "\n")
		v.fixParameterList(force || !single, false)
		v.fixBodyExpression(maxLineLengthOff)
		return
	}
	single := v.singleLineLength()
	if force || (len(params) > 0 && single > r.maxLen) {
		v.fixParameterList(true, false)
		if !hasEq {
			v.fixBeforeBodyBlock(false)
		} else {
			v.fixBodyExpression(r.maxLen - v.remainingLengthForFirstLineOfBody())
		}
	} else {
		v.fixParameterList(false, false)
		if !hasEq {
			v.fixBeforeBodyBlock(false)
		} else {
			v.fixBodyExpression(r.maxLen - single)
		}
	}
}

func (v *fsVisit) remainingLengthForFirstLineOfBody() int {
	t := v.t
	n := UTF16Len(t.KtIndentWithoutNewline(v.fun))
	if rp, ok := t.FindChild(v.vpl, RPAR); ok && v.hasSig && rp >= v.sig.first && rp <= v.sig.last {
		n += UTF16Len(t.StrRange(t.Start(rp), t.End(v.sig.last)))
	}
	return n
}

func (v *fsVisit) singleLineLength() int {
	t := v.t
	actual := UTF16Len(t.KtIndentWithoutNewline(v.fun)) + UTF16Len(v.sigText())
	block := 0
	if _, ok := t.FindChild(v.fun, EQ); !ok {
		block = v.fixBeforeBodyBlock(true)
	}
	return actual + v.fixParameterList(false, true) + block
}

func (v *fsVisit) fixParameterList(multiline, dry bool) int {
	params := v.params()
	if len(params) == 0 {
		return v.fixEmptyParameterList(dry)
	}
	return v.fixBeforeFirst(params[0], multiline, dry) + v.fixBetween(params, multiline, dry) + v.fixBeforeClosing(multiline, dry)
}

func (v *fsVisit) fixEmptyParameterList(dry bool) int {
	t := v.t
	var elems []NodeID
	for c := range children(t, v.vpl) {
		if k := t.Kind(c); k != LPAR && k != RPAR {
			elems = append(elems, c)
		}
	}
	if len(elems) != 1 {
		return 0
	}
	ws := elems[0]
	if dry {
		return -v.wsLen(ws, true)
	}
	v.emit(t.Start(ws), "No whitespace expected in empty parameter list", func() []Edit { return []Edit{removeEdit(t, ws)} })
	return 0
}

func (v *fsVisit) fixBeforeFirst(first NodeID, multiline, dry bool) int {
	t := v.t
	fc, ok := t.FirstChild(first)
	if !ok {
		return 0
	}
	ws, hasWs, wsLen := prevWhitespace(t, fc)
	if multiline {
		expected := v.r.ic.childIndentOf(t, v.fun)
		if !hasWs || t.Str(ws) != expected {
			if dry {
				return UTF16Len(expected) - wsLen
			}
			v.emit(t.Start(first), "Newline expected after opening parenthesis", func() []Edit {
				if l, ok := t.FirstChild(v.vpl); ok {
					return []Edit{upsertWhitespaceAfter(t, l, expected)}
				}
				return nil
			})
		}
	} else if hasWs {
		if dry {
			return -wsLen
		}
		v.emit(t.Start(fc), "No whitespace expected between opening parenthesis and first parameter name", func() []Edit { return []Edit{removeEdit(t, ws)} })
	}
	return 0
}

func (v *fsVisit) fixBetween(params []NodeID, multiline, dry bool) int {
	t := v.t
	correction := 0
	for _, p := range params[1:] {
		fc, ok := t.FirstChild(p)
		if !ok {
			continue
		}
		ws, hasWs, wsLen := prevWhitespace(t, fc)
		if multiline {
			expected := v.r.ic.childIndentOf(t, v.fun)
			if !hasWs || t.Str(ws) != expected {
				if dry {
					correction += UTF16Len(expected) - wsLen
				} else {
					v.emit(t.Start(p), "Parameter should start on a newline", func() []Edit { return []Edit{upsertWhitespaceBefore(t, fc, expected)} })
				}
			}
		} else if !hasWs || t.Str(ws) != " " {
			if dry {
				correction += 1 - wsLen
			} else {
				v.emit(t.Start(fc), "Single whitespace expected before parameter", func() []Edit { return []Edit{upsertWhitespaceBefore(t, fc, " ")} })
			}
		}
	}
	return correction
}

func (v *fsVisit) fixBeforeClosing(multiline, dry bool) int {
	t := v.t
	indent := t.KtIndent(v.fun)
	rpar, ok := t.FindChild(v.vpl, RPAR)
	if !ok {
		return 0
	}
	ws, hasWs := t.PrevSibling(rpar)
	hasWs = hasWs && t.IsWhiteSpace(ws)
	if multiline {
		if !hasWs || t.Str(ws) != indent {
			if dry {
				return UTF16Len(indent) - v.wsLen(ws, hasWs)
			}
			v.emit(t.Start(rpar), "Newline expected before closing parenthesis", func() []Edit { return []Edit{upsertWhitespaceBefore(t, rpar, indent)} })
		}
	} else if hasWs {
		if n, ok := t.KtNextLeaf(ws); ok && t.Kind(n) == RPAR {
			if dry {
				return -v.wsLen(ws, true)
			}
			v.emit(t.Start(ws), "No whitespace expected between last parameter and closing parenthesis", func() []Edit { return []Edit{removeEdit(t, ws)} })
		}
	}
	return 0
}

func (v *fsVisit) fixBeforeBodyBlock(dry bool) int {
	t := v.t
	block, ok := t.FindChild(v.fun, BLOCK)
	if !ok {
		return 0
	}
	if _, ok := t.FindChild(block, LBRACE); !ok {
		return 0
	}
	ws, hasWs, wsLen := prevWhitespace(t, block)
	if !hasWs || t.Str(ws) != " " {
		if dry {
			return 1 - wsLen
		}
		v.emit(t.Start(block), "Expected a single space before body block", func() []Edit { return []Edit{upsertWhitespaceBefore(t, block, " ")} })
	}
	return 0
}

func (v *fsVisit) multilineSignatureWithoutReturnType() bool {
	if !v.hasSig {
		return false
	}
	s := v.sigText()
	return strings.TrimLeft(s[strings.LastIndexByte(s, '\n')+1:], " \t\n\v\f\r") == ") ="
}

func (v *fsVisit) fixBodyExpression(remaining int) {
	t, r := v.t, v.r
	eq, ok := t.FindChild(v.fun, EQ)
	if !ok {
		return
	}
	lastOfSig, ok := t.KtNextLeaf(eq)
	if !ok {
		return
	}
	body, ok := leavesBetween(t, v.fun, lastOfSig, func(NodeID) bool { return false })
	if !ok {
		return
	}
	wsBefore, hasWsBefore := body.first, t.IsWhiteSpace(body.first)
	exprFirst, found := NodeID(0), false
	body.each(t, func(l NodeID) {
		if !found && !t.IsWhiteSpace(l) {
			exprFirst, found = l, true
		}
	})
	if !found {
		return
	}
	expr := leafRange{exprFirst, body.last}
	exprText := expr.text(t)
	firstLine := exprText
	if i := strings.IndexByte(exprText, '\n'); i >= 0 {
		firstLine = exprText[:i]
	}
	firstLen := UTF16Len(firstLine)
	singleLine := !strings.Contains(exprText, "\n")
	w := r.wrapping
	if hasWsBefore && t.IsWhiteSpaceWithNewline(wsBefore) {
		if s, ok := t.NextCodeSibling(lastOfSig); ok && t.Kind(s) == ANNOTATED_EXPRESSION {
			return
		}
		merge := false
		if w != bodyWrappingAlways && firstLen < remaining {
			merge = (w == bodyWrappingDefault && !fsMultilineStringTemplate(t, expr)) ||
				(w == bodyWrappingMultiline && singleLine) || v.multilineSignatureWithoutReturnType()
		}
		if merge {
			v.emit(t.Start(wsBefore), "First line of body expression fits on same line as function signature", func() []Edit {
				return []Edit{replaceEdit(t, wsBefore, " ")}
			})
		}
	} else if !hasWsBefore || t.IsWhiteSpaceWithoutNewline(wsBefore) {
		if v.multilineSignatureWithoutReturnType() && firstLen+1 <= remaining && w != bodyWrappingAlways {
			if !hasWsBefore || t.Str(wsBefore) != " " {
				v.emit(t.Start(exprFirst), "Single whitespace expected before expression body", func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, exprFirst, " ")}
				})
			}
		} else if firstLen+1 > remaining || (w == bodyWrappingMultiline && !singleLine) || w == bodyWrappingAlways {
			indent := r.ic.childIndentOf(t, v.fun)
			v.emit(t.Start(exprFirst), "Newline expected before expression body", func() []Edit {
				return []Edit{upsertWhitespaceBefore(t, exprFirst, indent)}
			})
		}
	}
}

func fsMultilineStringTemplate(t *Tree, expr leafRange) bool {
	for n := expr.first; n <= expr.last; n++ {
		if !t.IsLeaf(n) || !t.IsCode(n) {
			continue
		}
		if t.Kind(n) != OPEN_QUOTE {
			return false
		}
		nx, ok := t.KtNextLeaf(n)
		return ok && strings.HasPrefix(t.Str(nx), "\n")
	}
	return false
}
