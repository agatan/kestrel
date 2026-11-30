package lint

// The detekt style rules without type resolution, part 9 (see rules_style1.go).

import (
	"errors"
	"fmt"
	"math"
	"strconv"
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// rawLine is a source line: the byte offset of its start and its text without the break.
type rawLine struct {
	start uint32
	text  string
}

func (l rawLine) indent() int64 {
	n := int64(0)
	for i := 0; i < len(l.text) && (l.text[i] == ' ' || l.text[i] == '\t'); i++ {
		n++
	}
	return n
}

// offset of the 1-based column (computed arithmetically, even past the end of the line).
func (l rawLine) offset(column int64) uint32 { return uint32(int64(l.start) + column - 1) }
func (l rawLine) end() uint32                { return l.start + uint32(len(l.text)) }

func indentMessage(desired, current int64) string {
	return fmt.Sprintf("The indentation should be %d but it is %d.", desired, current)
}

func init() {
	register("MultilineRawStringIndentation", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		indentSize := cfg.Int("indentSize", 4)
		methods := cfg.StringList("trimmingMethods", []string{"trimIndent", "trimMargin"})
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, template := range ctx.Nodes(STRING_TEMPLATE) {
				text := t.Str(template)
				if !strings.HasPrefix(text, `"""`) || !strings.HasSuffix(text, `"""`) {
					continue
				}
				lineBreak := false
				for _, e := range childrenOfKind(t, template, LITERAL_STRING_TEMPLATE_ENTRY) {
					lineBreak = lineBreak || strings.Contains(t.Str(e), "\n")
				}
				if !lineBreak || !isTrimmed(t, template, methods) {
					continue
				}
				if !isSurroundedByLineBreaks(t, template) {
					ctx.Report(template, "A multiline raw string should start with a break line and should end with another")
					continue
				}
				lines := rawLinesOf(t, template)
				base := lines[0].indent()
				content := lines[1 : len(lines)-1]
				desired := base + indentSize
				if len(content) > 0 {
					reported := false
					for _, l := range content {
						current := l.indent()
						if l.text != "" && current < desired {
							col := current + 1
							if strings.TrimSpace(l.text) == "" {
								col = 1
							}
							ctx.ReportRange(template, l.offset(col), l.end(), indentMessage(desired, current))
							reported = true
						}
					}
					any := false
					min := int64(-1)
					for _, l := range content {
						any = any || l.indent() == desired
						if min < 0 || l.indent() < min {
							min = l.indent()
						}
					}
					if !reported && !any {
						ctx.ReportRange(template, content[0].offset(desired+1), content[len(content)-1].end(), indentMessage(desired, min))
					}
				}
				closing := lines[len(lines)-1]
				if current := closing.indent(); current != base {
					if current < base {
						ctx.ReportRange(template, closing.offset(current+1), closing.offset(current+4), indentMessage(base, current))
					} else {
						ctx.ReportRange(template, closing.offset(base+1), closing.offset(current+1), indentMessage(base, current))
					}
				}
			}
		}), nil
	})

	register("MagicNumber", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		var raw []string
		if y := cfg.Raw("ignoreNumbers"); y != nil && y.Kind == YSeq {
			for _, it := range y.Seq {
				switch it.Kind {
				case YString, YReal:
					raw = append(raw, it.Str)
				case YInt:
					raw = append(raw, strconv.FormatInt(it.Int, 10))
				default:
					raw = append(raw, fmt.Sprintf("%v", it.Kind))
				}
			}
		} else {
			raw = cfg.StringList("ignoreNumbers", []string{"-1", "0", "1", "2"})
		}
		var ignore []float64
		for _, n := range raw {
			v, ok := parseAsDouble(n)
			if !ok {
				return nil, invalidConfig(meta, "ignoreNumbers", fmt.Sprintf("NumberFormatException: %q", n))
			}
			ignore = append(ignore, v)
		}
		m := &magicNumber{
			ignore:                    ignore,
			ignoreHashCode:            cfg.Bool("ignoreHashCodeFunction", true),
			ignorePropertyDeclaration: cfg.Bool("ignorePropertyDeclaration", true),
			ignoreLocalVariable:       cfg.Bool("ignoreLocalVariableDeclaration", true),
			ignoreConstant:            cfg.Bool("ignoreConstantDeclaration", true),
			ignoreCompanionProperty:   cfg.Bool("ignoreCompanionObjectPropertyDeclaration", true),
			ignoreAnnotation:          cfg.Bool("ignoreAnnotation", false),
			ignoreNamedArgument:       cfg.Bool("ignoreNamedArgument", true),
			ignoreEnums:               cfg.Bool("ignoreEnums", false),
			ignoreRanges:              cfg.Bool("ignoreRanges", false),
			ignoreExtensionFunctions:  cfg.Bool("ignoreExtensionFunctions", true),
		}
		return m, nil
	})
}

// rawLinesOf are the full source lines the template spans (the first includes the text before it).
func rawLinesOf(t *Tree, template NodeID) []rawLine {
	text := t.Str(RootNode)
	start := strings.LastIndexByte(text[:t.Start(template)], '\n') + 1
	count := strings.Count(t.Str(template), "\n") + 1
	lines := make([]rawLine, 0, count)
	for i := 0; i < count; i++ {
		end := len(text)
		if k := strings.IndexByte(text[start:], '\n'); k >= 0 {
			end = start + k
		}
		lines = append(lines, rawLine{uint32(start), strings.TrimSuffix(text[start:end], "\r")})
		start = min(end+1, len(text))
	}
	return lines
}

func isSurroundedByLineBreaks(t *Tree, template NodeID) bool {
	entries := stringEntries(t, template)
	blankOrBreak := func(e NodeID) bool {
		if t.Kind(e) != LITERAL_STRING_TEMPLATE_ENTRY {
			return false
		}
		text := t.Str(e)
		return strings.Trim(text, " \t") == "" || text == "\n"
	}
	front := false
	for _, e := range entries {
		if !blankOrBreak(e) {
			break
		}
		front = front || t.Str(e) == "\n"
	}
	back := false
	for i := len(entries) - 1; i >= 0 && blankOrBreak(entries[i]); i-- {
		back = back || t.Str(entries[i]) == "\n"
	}
	return front && back
}

type magicNumber struct {
	ignore []float64
	ignoreHashCode, ignorePropertyDeclaration, ignoreLocalVariable, ignoreConstant, ignoreCompanionProperty,
	ignoreAnnotation, ignoreNamedArgument, ignoreEnums, ignoreRanges, ignoreExtensionFunctions bool
}

func (m *magicNumber) Check(ctx *FileContext) {
	t := ctx.Tree
	for _, kind := range []Kind{INTEGER_CONSTANT, FLOAT_CONSTANT} {
		for _, e := range ctx.Nodes(kind) {
			p, ok := t.ParentOK(e)
			if !ok {
				continue
			}
			raw := t.Str(e)
			if hasUnaryMinusPrefix(t, p) {
				raw = t.Str(p)
			}
			n, ok := parseAsDouble(raw)
			if !ok {
				continue
			}
			// List<Double>.contains uses Double.equals (bitwise: -0.0 != 0.0, NaN == NaN).
			ignored := false
			for _, x := range m.ignore {
				ignored = ignored || math.Float64bits(x) == math.Float64bits(n)
			}
			if ignored || m.ignoredByConfig(t, e, p) || isPartOfFunctionReturnConstant(t, p) || isPartOfConstructorOrFunctionConstant(t, p) {
				continue
			}
			ctx.Report(e, "This expression contains a magic number. Consider defining it to a well named constant.")
		}
	}
}

func (m *magicNumber) ignoredByConfig(t *Tree, e, p NodeID) bool {
	property, object, function, valueArgument := none, none, none, none
	annotationEntry, enumEntry, callElement := false, false, false
	for a := range ancestors(t, e) {
		switch t.Kind(a) {
		case PROPERTY:
			if property == none {
				property = a
			}
		case OBJECT_DECLARATION:
			if object == none {
				object = a
			}
		case FUN:
			if function == none {
				function = a
			}
		case VALUE_ARGUMENT:
			if valueArgument == none {
				valueArgument = a
			}
		case ANNOTATION_ENTRY:
			// KtAnnotationEntry is also a KtCallElement.
			annotationEntry, callElement = true, true
		case ENUM_ENTRY:
			enumEntry = true
		case CALL_EXPRESSION, SUPER_TYPE_CALL_ENTRY, CONSTRUCTOR_DELEGATION_CALL:
			callElement = true
		}
	}
	isProperty := property != none && !styleIsLocalProperty(t, property)
	isLocalProp := property != none && styleIsLocalProperty(t, property)
	isConstant := isProperty && hasModifier(t, property, CONST_KEYWORD)
	isCompanionProperty := isProperty && object != none && isCompanion(t, object)
	isNamedArgument := valueArgument != none && child(t, valueArgument, VALUE_ARGUMENT_NAME) != none && callElement
	return (m.ignorePropertyDeclaration && isProperty) || (m.ignoreLocalVariable && isLocalProp) ||
		(m.ignoreConstant && isConstant) || (m.ignoreCompanionProperty && isCompanionProperty) ||
		(m.ignoreAnnotation && annotationEntry) || (m.ignoreHashCode && function != none && isHashCodeFunction(t, function)) ||
		(m.ignoreEnums && enumEntry) || (m.ignoreNamedArgument && isNamedArgument) ||
		(m.ignoreRanges && isPartOfRange(t, p)) || (m.ignoreExtensionFunctions && t.Kind(p) == DOT_QUALIFIED_EXPRESSION)
}

func isMinusOperationReference(t *Tree, element NodeID) bool {
	if element == none || t.Kind(element) != OPERATION_REFERENCE {
		return false
	}
	c := firstChild(t, element)
	return c != none && t.Kind(c) == MINUS
}

func hasUnaryMinusPrefix(t *Tree, element NodeID) bool {
	return t.Kind(element) == PREFIX_EXPRESSION && isMinusOperationReference(t, firstChild(t, element))
}

// isPartOfFunctionReturnConstant: parent is KtNamedFunction || (parent is KtReturnExpression &&
// parent.parent.children.size == 1).
func isPartOfFunctionReturnConstant(t *Tree, p NodeID) bool {
	switch t.Kind(p) {
	case FUN:
		return true
	case RETURN:
		gp, ok := t.ParentOK(p)
		return ok && len(psiChildren(t, gp)) == 1
	}
	return false
}

func isPartOfConstructorOrFunctionConstant(t *Tree, p NodeID) bool {
	if t.Kind(p) != VALUE_PARAMETER {
		return false
	}
	l := parent(t, p)
	if l == none {
		return false
	}
	switch o := parent(t, l); t.Kind(o) {
	case FUN, PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR:
		return o != none
	}
	return false
}

func isRangeBinary(t *Tree, b NodeID) bool {
	if operationToken(t, b) == RANGE {
		return true
	}
	op := operationReference(t, b)
	if op == none {
		return false
	}
	switch t.Str(op) {
	case "downTo", "until", "step":
		return true
	}
	return false
}

func isPartOfRange(t *Tree, p NodeID) bool {
	switch t.Kind(p) {
	case BINARY_EXPRESSION:
		return isRangeBinary(t, p)
	case PREFIX_EXPRESSION:
		if !isMinusOperationReference(t, firstChild(t, p)) {
			return false
		}
		gp := parent(t, p)
		return gp != none && t.Kind(gp) == BINARY_EXPRESSION && isRangeBinary(t, gp)
	}
	return false
}

// parseAsDouble is detekt's parseAsDouble (false where Kotlin throws NumberFormatException).
func parseAsDouble(raw string) (float64, bool) {
	s := strings.ReplaceAll(strings.ToLower(strings.TrimSpace(raw)), "_", "")
	for _, suffix := range []string{"ul", "l", "d", "f", "u"} {
		s = strings.TrimSuffix(s, suffix)
	}
	if hex, ok := strings.CutPrefix(s, "0x"); ok {
		v, err := strconv.ParseInt(hex, 16, 64)
		return float64(v), err == nil
	}
	if bin, ok := strings.CutPrefix(s, "0b"); ok {
		v, err := strconv.ParseInt(bin, 2, 64)
		return float64(v), err == nil
	}
	// java.lang.Double.parseDouble for decimal input.
	s = strings.TrimSpace(s)
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !(('0' <= c && c <= '9') || c == '.' || c == 'e' || c == '+' || c == '-') {
			return 0, false
		}
	}
	v, err := strconv.ParseFloat(s, 64)
	return v, err == nil || errors.Is(err, strconv.ErrRange)
}
