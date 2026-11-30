package lint

// The detekt style rules without type resolution, part 7 (see rules_style1.go).

import (
	"errors"
	"strconv"
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

func isQualifiedKind(k Kind) bool {
	return k == DOT_QUALIFIED_EXPRESSION || k == SAFE_ACCESS_EXPRESSION
}

func isElvis(t *Tree, id NodeID) bool {
	return t.Kind(id) == BINARY_EXPRESSION && operationToken(t, id) == ELVIS
}

// cascadeContainsNewline: a line break between the receiver/left and the selector/right operand.
func cascadeContainsNewline(t *Tree, e NodeID) bool {
	lhs, rhs := none, none
	switch {
	case isQualifiedKind(t.Kind(e)):
		lhs, rhs = receiverExpression(t, e), selectorExpression(t, e)
	case isElvis(t, e):
		lhs, rhs = binaryLeft(t, e), binaryRight(t, e)
	}
	if lhs == none || rhs == none {
		return false
	}
	return strings.Contains(string(t.Text()[t.End(lhs):t.Start(rhs)]), "\n")
}

func receiverContainsNewline(t *Tree, e NodeID) bool {
	lhs := none
	switch {
	case isQualifiedKind(t.Kind(e)):
		lhs = receiverExpression(t, e)
	case t.Kind(e) == BINARY_EXPRESSION:
		lhs = binaryLeft(t, e)
	}
	if lhs == none {
		return false
	}
	switch t.Kind(lhs) {
	case DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION:
		return cascadeContainsNewline(t, lhs)
	case PREFIX_EXPRESSION, POSTFIX_EXPRESSION:
		b := unaryBase(t, lhs)
		return b != none && isQualifiedKind(t.Kind(b)) && cascadeContainsNewline(t, b)
	}
	return false
}

var referenceExpressionKinds = NewKindSet(REFERENCE_EXPRESSION, OPERATION_REFERENCE, LABEL, ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION,
	CONSTRUCTOR_DELEGATION_REFERENCE, CALL_EXPRESSION, ARRAY_ACCESS_EXPRESSION)

// isAllowedToHaveUnusedParameters is isAllowedToHaveUnusedParameters().
func isAllowedToHaveUnusedParameters(t *Tree, f NodeID) bool {
	for _, k := range []Kind{ABSTRACT_KEYWORD, OPEN_KEYWORD, OVERRIDE_KEYWORD, OPERATOR_KEYWORD, EXTERNAL_KEYWORD, EXPECT_KEYWORD, ACTUAL_KEYWORD, PROTECTED_KEYWORD} {
		if hasModifier(t, f, k) {
			return true
		}
	}
	return isMainFunction(t, f)
}

func init() {
	register("CascadingCallWrapping", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		includeElvis := cfg.Bool("includeElvis", true)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			check := func(e, call NodeID) {
				if cascadeContainsNewline(t, e) || !receiverContainsNewline(t, e) {
					return
				}
				callText := ""
				if call != none {
					callText = " `" + t.Str(call) + "`"
				}
				msg := "Chained call" + callText + " should be wrapped to a new line since preceding calls were."
				if isQualifiedKind(t.Kind(e)) {
					s := selectorExpression(t, e)
					if s == none {
						s = e
					}
					ctx.Report(s, msg)
					return
				}
				op, rhs := operationReference(t, e), binaryRight(t, e)
				if op != none && rhs != none {
					ctx.ReportRange(e, t.Start(op), t.End(rhs), msg)
				} else {
					ctx.Report(e, msg)
				}
			}
			for _, kind := range []Kind{DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION} {
				for _, q := range ctx.Nodes(kind) {
					check(q, selectorExpression(t, q))
				}
			}
			if includeElvis {
				for _, b := range ctx.Nodes(BINARY_EXPRESSION) {
					if isElvis(t, b) {
						check(b, binaryRight(t, b))
					}
				}
			}
		}), nil
	})

	register("UnusedParameter", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		allowed, err := configRegex(meta, cfg, "allowedNames", "ignored|expected")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			visited := func(f NodeID) bool {
				for a := range ancestors(t, f) {
					switch t.Kind(a) {
					case CLASS, ENUM_ENTRY:
						if hasModifier(t, a, EXPECT_KEYWORD) || isInterface(t, a) || hasModifier(t, a, EXTERNAL_KEYWORD) {
							return false
						}
					case OBJECT_DECLARATION:
						if hasModifier(t, a, EXPECT_KEYWORD) {
							return false
						}
					case FUN:
						if isAllowedToHaveUnusedParameters(t, a) {
							return false
						}
					}
				}
				return true
			}
			for _, f := range ctx.Nodes(FUN) {
				if isAllowedToHaveUnusedParameters(t, f) || !visited(f) {
					continue
				}
				// Later parameters with the same name replace earlier ones, like detekt's map.
				params := map[string]NodeID{}
				for _, p := range valueParameters(t, f) {
					if n := nameAsSafeName(t, p); !allowed.Matches(n) {
						params[n] = p
					}
				}
				for d, end := f+1, t.SubtreeEnd(f); d < end && len(params) > 0; d++ {
					k := t.Kind(d)
					if k == PROPERTY && isLocal(t, d) {
						delete(params, nameAsSafeName(t, d))
					} else if referenceExpressionKinds.Contains(k) {
						if p := parent(t, d); p != none && t.Kind(p) != VALUE_ARGUMENT_NAME {
							delete(params, unquote(t.Str(d)))
						}
					}
				}
				var unused []NodeID
				for _, p := range params {
					unused = append(unused, p)
				}
				sortNodes(unused)
				for _, p := range unused {
					ctx.reportAtName(p, "Function parameter `"+nameAsSafeName(t, p)+"` is unused.")
				}
			}
		}), nil
	})

	register("UnderscoresInNumericLiterals", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		acceptable := cfg.Int("acceptableLength", 4)
		allowNonStandard := cfg.Bool("allowNonStandardGrouping", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, kind := range []Kind{INTEGER_CONSTANT, FLOAT_CONSTANT} {
				for _, e := range ctx.Nodes(kind) {
					normalized := strings.ToLower(strings.TrimSpace(t.Str(e)))
					normalized = strings.TrimSuffix(normalized, "l")
					normalized = strings.TrimSuffix(normalized, "d")
					normalized = strings.TrimSuffix(normalized, "f")
					if isNotDecimalNumber(normalized) || isSerialUIDProperty(t, e) {
						continue
					}
					number, _, _ := strings.Cut(normalized, ".")
					if !allowNonStandard && hasNonStandardGrouping(number) {
						ctx.Report(e, "The number contains a non standard grouping.")
					} else if int64(longestDigitRun(number)) > acceptable {
						ctx.Report(e, "This number should be separated by underscores in order to increase readability.")
					}
				}
			}
		}), nil
	})

	simple("NoTabs", func(ctx *FileContext) {
		t := ctx.Tree
		if !strings.Contains(t.Str(RootNode), "\t") {
			return
		}
		const msg = "Tab character is in use."
		// Whitespace tokens only occur in string templates inside ${...} entries.
		for _, ws := range ctx.Nodes(WHITE_SPACE) {
			if strings.Contains(t.Str(ws), "\t") {
				ctx.ReportRange(ktElementOrParent(t, ws), t.Start(ws), t.End(ws), msg)
			}
		}
		// KDoc is a single token here; PSI has whitespace leaves inside it.
		for _, doc := range ctx.Nodes(DOC_COMMENT) {
			text := t.Str(doc)
			if !strings.Contains(text, "\t") {
				continue
			}
			base := t.Start(doc)
			owner := ktElementOrParent(t, doc)
			for _, r := range kdocWhitespaceTokens(text) {
				if strings.Contains(text[r[0]:r[1]], "\t") {
					ctx.ReportRange(owner, base+uint32(r[0]), base+uint32(r[1]), msg)
				}
			}
		}
	})
}

// isNotDecimalNumber is rawText.replace("_", "").toDoubleOrNull() == null || hex || binary.
func isNotDecimalNumber(raw string) bool {
	digits := strings.ReplaceAll(raw, "_", "")
	parses := false
	if digits != "" && (('0' <= digits[0] && digits[0] <= '9') || digits[0] == '.') {
		_, err := strconv.ParseFloat(digits, 64)
		parses = err == nil || errors.Is(err, strconv.ErrRange)
	}
	return !parses || strings.HasPrefix(raw, "0x") || strings.HasPrefix(raw, "0b")
}

// hasNonStandardGrouping is contains('_') && !matches("""\d{1,3}(?:_\d{3})*""").
func hasNonStandardGrouping(s string) bool {
	if !strings.Contains(s, "_") {
		return false
	}
	for i, g := range strings.Split(s, "_") {
		ok := allASCIIDigits(g) && ((i == 0 && len(g) >= 1 && len(g) <= 3) || (i > 0 && len(g) == 3))
		if !ok {
			return true
		}
	}
	return false
}

func allASCIIDigits(s string) bool {
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return false
		}
	}
	return true
}

func longestDigitRun(s string) int {
	best, cur := 0, 0
	for i := 0; i < len(s); i++ {
		if '0' <= s[i] && s[i] <= '9' {
			cur++
			best = max(best, cur)
		} else {
			cur = 0
		}
	}
	return best
}

func isSerialUIDProperty(t *Tree, e NodeID) bool {
	p := parent(t, e)
	if p == none {
		return false
	}
	property := p
	if t.Kind(p) == PREFIX_EXPRESSION {
		property = parent(t, p)
	}
	if property == none || t.Kind(property) != PROPERTY || nameOf(t, property) != "serialVersionUID" {
		return false
	}
	class := containingClassOrObject(t, property)
	if class != none && isCompanion(t, class) {
		class = containingClassOrObject(t, class)
	}
	return class != none && isImplementingSerializable(t, class)
}

// kdocWhitespaceTokens are the ranges of the [ \t\f]+ runs the KDoc lexer emits as WHITE_SPACE:
// at the beginning of a line and after a tag name / tag subject.
func kdocWhitespaceTokens(text string) [][2]int {
	const (
		lineBeginning = iota
		contentsBeginning
		tagBeginning
		tagTextBeginning
		contents
	)
	isWS := func(c byte) bool { return c == ' ' || c == '\t' || c == 0x0c }
	isAlnum := func(c byte) bool { return ('a' <= c && c <= 'z') || ('A' <= c && c <= 'Z') || ('0' <= c && c <= '9') }
	isName := func(c byte) bool { return isAlnum(c) || c == '_' || c == '$' || c == '.' || c == '`' || c >= 0x80 }
	var out [][2]int
	state := contentsBeginning
	i := 0
	if strings.HasPrefix(text, "/**") {
		i = 3
	}
	for i < len(text) {
		c := text[i]
		if c == '\n' || c == '\r' {
			state = lineBeginning
			i++
			continue
		}
		if isWS(c) {
			start := i
			for i < len(text) && isWS(text[i]) {
				i++
			}
			if state == lineBeginning || state == tagBeginning || state == tagTextBeginning {
				out = append(out, [2]int{start, i})
			}
			continue
		}
		switch {
		case state == lineBeginning && c == '*':
			for i < len(text) && text[i] == '*' {
				i++
			}
			state = contentsBeginning
		case state == contentsBeginning && c == '@' && i+1 < len(text) && (isASCIILetter(text[i+1]) || text[i+1] == '_'):
			start := i + 1
			i++
			for i < len(text) && (isAlnum(text[i]) || text[i] == '_') {
				i++
			}
			tag := text[start:i]
			state = tagTextBeginning
			for _, k := range []string{"throws", "exception", "param", "see", "property", "sample"} {
				if asciiEqualFold(k, tag) {
					state = tagBeginning
				}
			}
		case state == tagBeginning && (isName(c) || c == '['):
			closeCh := byte(0)
			if c == '[' {
				closeCh = ']'
			}
			for i < len(text) && !isWS(text[i]) && text[i] != '\n' && text[i] != '\r' {
				i++
				if closeCh != 0 && text[i-1] == closeCh {
					break
				}
			}
			state = tagTextBeginning
		default:
			i++
			state = contents
		}
	}
	return out
}
