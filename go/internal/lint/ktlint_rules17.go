package lint

// ktlint rule ClassSignature (see ktlint_rules1.go for the license).

import (
	"math"
	"strconv"
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

func init() {
	register("ClassSignature", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &classSignature{style: ktCodeStyle(cfg), ic: indentConfigFrom(cfg), maxLen: ktMaxLineLength(cfg), force: math.MaxInt}
		// POSITIVE_INT_VALUE_PARSER with unset (and an invalid value) meaning off.
		if n, err := strconv.ParseInt(strings.TrimSpace(cfg.String("forceMultilineWhenParameterCountGreaterOrEqualThan", "unset")), 10, 64); err == nil && n > 0 {
			r.force = int(n)
		}
		return ruleFunc(func(ctx *FileContext) {
			for _, n := range ctx.Nodes(CLASS) {
				r.visit(ctx, n)
			}
		}), nil
	})
}

type classSignature struct {
	style  codeStyle
	ic     *indentConfig
	maxLen int
	force  int
}

// csSink emits unless it is a dry run (ctx nil), which computes whitespace corrections.
type csSink struct {
	t   *Tree
	ctx *FileContext
}

func (s *csSink) emit(n NodeID, offset uint32, msg string, fix func() []Edit) {
	if s.ctx != nil {
		s.ctx.emitFix(n, offset, msg, fix)
	}
}

func primaryConstructorParameterList(t *Tree, class NodeID) (NodeID, bool) {
	p, ok := t.FindChild(class, PRIMARY_CONSTRUCTOR)
	if !ok {
		return 0, false
	}
	return t.FindChild(p, VALUE_PARAMETER_LIST)
}

func csParams(t *Tree, class NodeID) []NodeID {
	if l, ok := primaryConstructorParameterList(t, class); ok {
		return childrenOfKind(t, l, VALUE_PARAMETER)
	}
	return nil
}

func (r *classSignature) firstChildInSignature(t *Tree, class NodeID) (NodeID, bool) {
	if ml, ok := t.FindChild(class, MODIFIER_LIST); ok {
		for c := range children(t, ml) {
			switch t.Kind(c) {
			case ANNOTATION, ANNOTATION_ENTRY, WHITE_SPACE, EOL_COMMENT:
			default:
				return c, true
			}
		}
		return t.NextCodeSibling(ml)
	}
	return t.KtNextCodeLeaf(class)
}

func (r *classSignature) signatureNodes(t *Tree, class NodeID, excludeSuperTypes bool) []NodeID {
	first, hasFirst := r.firstChildInSignature(t, class)
	last, hasLast := NodeID(0), false
	if excludeSuperTypes {
		last, hasLast = t.FindChild(class, COLON)
	}
	if !hasLast {
		if b, ok := t.FindChild(class, CLASS_BODY); ok {
			last, hasLast = t.FirstChild(b)
		}
	}
	var out []NodeID
	started := false
	for l, end := class, t.SubtreeEnd(class); l < end; l++ {
		if !t.IsLeaf(l) {
			continue
		}
		if !started {
			if hasFirst && l == first {
				started = true
				out = append(out, l)
			}
			continue
		}
		out = append(out, l)
		if hasLast && l == last {
			break
		}
	}
	return out
}

func (r *classSignature) signatureLength(t *Tree, class NodeID, excludeSuperTypes bool) int {
	n := UTF16Len(t.KtIndentWithoutNewline(class))
	for _, l := range r.signatureNodes(t, class, excludeSuperTypes) {
		n += UTF16Len(t.Str(l))
	}
	return n
}

func (r *classSignature) visit(ctx *FileContext, n NodeID) {
	t := ctx.Tree
	list, hasList := primaryConstructorParameterList(t, n)
	params := csParams(t, n)
	maxSet := r.maxLen != maxLineLengthOff
	wrap := len(params) >= r.force
	for _, p := range params {
		if t.TextContains(p, '\n') {
			wrap = true
		}
		if r.style == styleKtlintOfficial {
			if m, ok := t.FindChild(p, MODIFIER_LIST); ok {
				if _, ok := t.FindChild(m, ANNOTATION_ENTRY); ok {
					wrap = true
				}
			}
		}
	}
	if !wrap && maxSet && r.exceedsMaxLineLength(t, n, true) {
		wrap = true
	}
	if !wrap && !maxSet {
		for _, x := range r.signatureNodes(t, n, true) {
			if t.IsWhiteSpaceWithNewline(x) {
				wrap = true
				break
			}
		}
	}
	if !wrap && hasList {
		_, wrap = t.FindChild(list, EOL_COMMENT)
	}
	r.fixParameterList(&csSink{t, ctx}, n, wrap)
	r.fixSuperTypeList(ctx, n, wrap)
	if body, ok := t.FindChild(n, CLASS_BODY); ok {
		prev, ok := t.KtPrevLeaf(body)
		if !ok || t.Str(prev) != " " {
			ctx.emitFix(n, t.Start(body), "Expected a single space before class body", func() []Edit {
				if !ok {
					return nil
				}
				return []Edit{upsertWhitespaceAfter(t, prev, " ")}
			})
		}
	}
}

func (r *classSignature) exceedsMaxLineLength(t *Tree, n NodeID, excludeSuperTypes bool) bool {
	return r.signatureLength(t, n, excludeSuperTypes)+r.fixParameterList(&csSink{t: t}, n, false) > r.maxLen
}

func (r *classSignature) fixParameterList(s *csSink, n NodeID, multiline bool) int {
	t := s.t
	if len(csParams(t, n)) == 0 {
		return r.fixEmptyParameterList(s, n)
	}
	return r.fixBeforeFirstParameter(s, n, multiline) + r.fixBetweenParameters(s, n, multiline) + r.fixBeforeClosingParenthesis(s, n, multiline)
}

func (r *classSignature) fixEmptyParameterList(s *csSink, n NodeID) int {
	t := s.t
	if t.HasModifier(n, EXPECT_KEYWORD) {
		return 0
	}
	list, ok := primaryConstructorParameterList(t, n)
	if !ok {
		return 0
	}
	for c := range children(t, list) {
		if t.IsPartOfComment(c) {
			return 0
		}
	}
	if p, ok := t.PrevCodeSibling(list); ok && t.Kind(p) == CONSTRUCTOR_KEYWORD {
		return 0
	}
	if b, ok := t.FindChild(n, CLASS_BODY); ok {
		if sc, ok := t.FindChild(b, SECONDARY_CONSTRUCTOR); ok {
			if c, ok := t.FindChild(sc, CONSTRUCTOR_DELEGATION_CALL); ok {
				if f, ok := t.FirstChild(c); ok && t.Kind(f) == CONSTRUCTOR_DELEGATION_REFERENCE {
					return 0
				}
			}
		}
	}
	if s.ctx == nil {
		return -UTF16Len(t.Str(list))
	}
	s.emit(n, t.Start(list), "No parenthesis expected", func() []Edit { return []Edit{removeEdit(t, list)} })
	return 0
}

// prevWhitespace is the whitespace leaf before n (and its UTF-16 length).
func prevWhitespace(t *Tree, n NodeID) (NodeID, bool, int) {
	if w, ok := t.KtPrevLeaf(n); ok && t.IsWhiteSpace(w) {
		return w, true, UTF16Len(t.Str(w))
	}
	return 0, false, 0
}

func (r *classSignature) fixBeforeFirstParameter(s *csSink, n NodeID, multiline bool) int {
	t := s.t
	list, ok := primaryConstructorParameterList(t, n)
	if !ok {
		return 0
	}
	params := childrenOfKind(t, list, VALUE_PARAMETER)
	if len(params) == 0 {
		return 0
	}
	first := params[0]
	fc, ok := t.FirstChild(first)
	if !ok {
		return 0
	}
	ws, hasWs, wsLen := prevWhitespace(t, fc)
	if multiline {
		if !hasWs || t.IsWhiteSpaceWithoutNewline(ws) {
			expected := r.ic.childIndentOf(t, n)
			if s.ctx == nil {
				return UTF16Len(expected) - wsLen
			}
			s.emit(n, t.Start(first), "Newline expected after opening parenthesis", func() []Edit {
				lpar, ok := t.FirstChild(list)
				if !ok {
					return nil
				}
				return []Edit{upsertWhitespaceAfter(t, lpar, expected)}
			})
		}
	} else if hasWs {
		if s.ctx == nil {
			return -wsLen
		}
		s.emit(n, t.Start(fc), "No whitespace expected between opening parenthesis and first parameter name", func() []Edit { return []Edit{removeEdit(t, ws)} })
	}
	return 0
}

func (r *classSignature) fixBetweenParameters(s *csSink, n NodeID, multiline bool) int {
	t := s.t
	params := csParams(t, n)
	correction := 0
	for i := 1; i < len(params); i++ {
		param := params[i]
		fc, ok := t.FirstChild(param)
		if !ok {
			continue
		}
		ws, hasWs, wsLen := prevWhitespace(t, fc)
		if multiline {
			if !hasWs || t.IsWhiteSpaceWithoutNewline(ws) {
				expected := r.ic.childIndentOf(t, n)
				if s.ctx == nil {
					correction += UTF16Len(expected) - wsLen
				} else {
					s.emit(n, t.Start(param), "Parameter should start on a newline", func() []Edit { return []Edit{upsertWhitespaceBefore(t, fc, expected)} })
				}
			}
		} else if !hasWs || t.Str(ws) != " " {
			if s.ctx == nil {
				correction += 1 - wsLen
			} else {
				s.emit(n, t.Start(fc), "Single whitespace expected before parameter", func() []Edit { return []Edit{upsertWhitespaceBefore(t, fc, " ")} })
			}
		}
	}
	return correction
}

func (r *classSignature) fixBeforeClosingParenthesis(s *csSink, n NodeID, multiline bool) int {
	t := s.t
	list, ok := primaryConstructorParameterList(t, n)
	if !ok {
		return 0
	}
	rpar, ok := t.FindChild(list, RPAR)
	if !ok {
		return 0
	}
	ws, hasWs := t.PrevSibling(rpar)
	hasWs = hasWs && t.IsWhiteSpace(ws)
	wsLen := 0
	if hasWs {
		wsLen = UTF16Len(t.Str(ws))
	}
	if multiline {
		if !hasWs || t.IsWhiteSpaceWithoutNewline(ws) {
			expected := t.KtIndent(n)
			if s.ctx == nil {
				return UTF16Len(expected) - wsLen
			}
			s.emit(n, t.Start(rpar), "Newline expected before closing parenthesis", func() []Edit { return []Edit{upsertWhitespaceBefore(t, rpar, expected)} })
		}
	} else if hasWs {
		if nl, ok := t.KtNextLeaf(ws); ok && t.Kind(nl) == RPAR {
			if s.ctx == nil {
				return -wsLen
			}
			s.emit(n, t.Start(ws), "No whitespace expected between last parameter and closing parenthesis", func() []Edit { return []Edit{removeEdit(t, ws)} })
		}
	}
	return 0
}

func (r *classSignature) fixSuperTypeList(ctx *FileContext, n NodeID, wrappedPrimaryConstructor bool) {
	t := ctx.Tree
	list, ok := t.FindChild(n, SUPER_TYPE_LIST)
	if !ok {
		return
	}
	var superTypes []NodeID
	for c := range children(t, list) {
		if t.IsCode(c) && t.Kind(c) != COMMA {
			superTypes = append(superTypes, c)
		}
	}
	if len(superTypes) == 0 {
		return
	}
	first := superTypes[0]
	if t.Kind(first) != SUPER_TYPE_CALL_ENTRY {
		for _, s := range superTypes {
			if t.Kind(s) == SUPER_TYPE_CALL_ENTRY {
				// Moving the entry is not translated to a text edit.
				ctx.emitFix(n, t.Start(s), "Super type call must be first super type", func() []Edit { return nil })
				break
			}
		}
	}
	if len(superTypes) == 1 {
		if wrappedPrimaryConstructor {
			if ws, ok := t.KtPrevLeaf(first); ok && t.IsWhiteSpaceWithNewline(ws) {
				if p, ok := t.PrevSibling(ws); !(ok && t.Kind(p) == EOL_COMMENT) && t.Str(ws) != " " {
					ctx.emitFix(n, t.Start(first), "Expected single space before the super type", func() []Edit { return []Edit{upsertWhitespaceBefore(t, first, " ")} })
				}
			}
		} else if fc, ok := t.FirstChild(first); ok {
			ws, hasWs, _ := prevWhitespace(t, fc)
			if t.TextContains(list, '\n') || (r.maxLen != maxLineLengthOff && r.exceedsMaxLineLength(t, n, false)) {
				if !hasWs || t.IsWhiteSpaceWithoutNewline(ws) {
					ctx.emitFix(n, t.Start(fc), "Super type should start on a newline", func() []Edit {
						return []Edit{upsertWhitespaceBefore(t, fc, r.ic.childIndentOf(t, n))}
					})
				}
			} else if !hasWs || t.Str(ws) != " " {
				ctx.emitFix(n, t.Start(fc), "Expected single space before the super type", func() []Edit { return []Edit{upsertWhitespaceBefore(t, fc, " ")} })
			}
		}
	} else {
		multilinePrimary := false
		if l, ok := primaryConstructorParameterList(t, n); ok {
			if rp, ok := t.FindChild(l, RPAR); ok {
				if x, ok := t.KtPrevLeafMatching(rp, func(l NodeID) bool { return !t.IsPartOfComment(l) }); ok && t.IsWhiteSpaceWithNewline(x) {
					multilinePrimary = true
				}
			}
		}
		for i, st := range superTypes {
			fc, ok := t.FirstChild(st)
			if !ok {
				continue
			}
			ws, hasWs, _ := prevWhitespace(t, fc)
			if i == 0 && multilinePrimary {
				afterEol := false
				if hasWs {
					if p, ok := t.KtPrevLeaf(ws); ok && t.Kind(p) == EOL_COMMENT {
						afterEol = true
					}
				}
				if !afterEol && (!hasWs || t.Str(ws) != " ") {
					ctx.emitFix(n, t.Start(fc), "Expected single space before the first super type", func() []Edit { return []Edit{upsertWhitespaceBefore(t, fc, " ")} })
				}
			} else if !hasWs || t.IsWhiteSpaceWithoutNewline(ws) {
				ctx.emitFix(n, t.Start(fc), "Super type should start on a newline", func() []Edit {
					return []Edit{upsertWhitespaceBefore(t, fc, r.ic.childIndentOf(t, n))}
				})
			}
		}
	}
	for _, c := range superTypes {
		if t.Kind(c) != SUPER_TYPE_CALL_ENTRY {
			continue
		}
		if ws, ok := t.FindChild(c, WHITE_SPACE); ok {
			ctx.emitFix(n, t.Start(ws), "No whitespace expected", func() []Edit { return []Edit{removeEdit(t, ws)} })
		}
	}
}
