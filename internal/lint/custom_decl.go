package lint

// Declaration and literal predicates of custom rules: declared types (returnType,
// parameterType, propertyType), parameter defaults, string literal values, written arguments,
// the direct parent and children, loops and written supertypes. All of them work on the syntax
// tree alone; the type forms of returnType/parameterType/propertyType also use the semantic
// model. Regexes are Go RE2; compileCustomRegex explains the Java/PCRE constructs RE2 lacks.

import (
	"errors"
	"fmt"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"unicode/utf16"
	"unicode/utf8"

	. "github.com/agatan/kestrel/internal/syntax"
)

// compileCustomRegex compiles a rule regex with RE2. A pattern RE2 rejects because it uses a
// construct of Java or PCRE regexes gets an error naming the construct and the alternative.
func compileCustomRegex(key, s string) (*regexp.Regexp, error) {
	re, err := regexp.Compile(s)
	if err == nil {
		return re, nil
	}
	if construct, hint, ok := unsupportedRegexConstruct(s); ok {
		return nil, fmt.Errorf("`%s` regex %q: %s is not supported (RE2, Go regexp syntax); %s", key, s, construct, hint)
	}
	return nil, fmt.Errorf("`%s` regex %q: %w (RE2, Go regexp syntax)", key, s, err)
}

// unsupportedRegexConstruct is the first Java/PCRE construct RE2 lacks in pattern s, outside
// character classes and escapes, with the alternative to suggest.
func unsupportedRegexConstruct(s string) (construct, hint string, ok bool) {
	const notOrScript = "use a `not:` matcher for the excluded case, or a Tier-2 script rule (JavaScript regexes support it)"
	const noBacktracking = "RE2 never backtracks"
	inClass := false
	for i := 0; i < len(s); i++ {
		rest := s[i:]
		if s[i] == '\\' {
			if len(rest) < 2 {
				return "", "", false
			}
			switch esc := rest[1]; {
			case !inClass && (esc >= '1' && esc <= '9' || strings.HasPrefix(rest, `\k<`)):
				return "a backreference", "use a pattern metavariable used twice (`$X == $X`), or a Tier-2 script rule (JavaScript regexes support it)", true
			case (esc == 'p' || esc == 'P') && (strings.HasPrefix(rest[2:], "{Is") || strings.HasPrefix(rest[2:], "{In") || strings.HasPrefix(rest[2:], "{java")):
				return "a Java Unicode class name", "write scripts and categories as `\\p{Han}`, `\\p{Hiragana}`, `\\p{Katakana}`, `\\p{Lu}`", true
			}
			i++ // the escaped character
			continue
		}
		switch {
		case inClass:
			if s[i] == ']' {
				inClass = false
			}
		case s[i] == '[':
			inClass = true
			// A `]` right after `[` or `[^` is a literal.
			if strings.HasPrefix(rest, "[^]") {
				i += 2
			} else if strings.HasPrefix(rest, "[]") {
				i++
			}
		case strings.HasPrefix(rest, "(?=") || strings.HasPrefix(rest, "(?!"):
			return "lookahead", notOrScript, true
		case strings.HasPrefix(rest, "(?<=") || strings.HasPrefix(rest, "(?<!"):
			return "lookbehind", notOrScript, true
		case strings.HasPrefix(rest, "(?>"):
			return "an atomic group", "drop the group, " + noBacktracking, true
		case strings.ContainsRune("*+?}", rune(s[i])) && strings.HasPrefix(rest[1:], "+"):
			return "a possessive quantifier", "use the plain quantifier, " + noBacktracking, true
		}
	}
	return "", "", false
}

// compileFullRegex compiles a regex that must match the whole text.
func compileFullRegex(key, s string) (*regexp.Regexp, error) {
	if _, err := compileCustomRegex(key, s); err != nil {
		return nil, err
	}
	return regexp.Compile(`\A(?:` + s + `)\z`)
}

// ----------------------------------------------------------------------------- declared types

type declTypeKind uint8

const (
	declReturnType declTypeKind = iota
	declParameterType
	declPropertyType
)

// declTypeMatcher matches the type of a declaration: its written text (PSI only) and/or its
// resolved type, declared or inferred (with types).
type declTypeMatcher struct {
	which declTypeKind
	text  *regexp.Regexp
	ty    *typeMatcher
}

func compileDeclType(key string, which declTypeKind, y *YAML) (*declTypeMatcher, error) {
	d := &declTypeMatcher{which: which}
	var err error
	switch y.Kind {
	case YString:
		d.text, err = compileFullRegex(key, y.Str)
		return d, err
	case YMap:
		var typeYAML *YAML
		for i, k := range y.Keys {
			v := y.Values[i]
			switch name := yamlKey(k); name {
			case "text":
				s, err := yamlStr(v, "`text` must be a regex")
				if err != nil {
					return nil, err
				}
				if d.text, err = compileFullRegex(key+".text", s); err != nil {
					return nil, err
				}
			case "is", "subtypeOf", "notSubtypeOf", "nullable", "platform":
				if typeYAML == nil {
					typeYAML = &YAML{Kind: YMap}
				}
				yamlPut(typeYAML, name, v)
			default:
				return nil, fmt.Errorf("unknown `%s` key `%s` (expected text, is, subtypeOf, notSubtypeOf, nullable, platform)", key, name)
			}
		}
		if typeYAML != nil {
			if d.ty, err = compileType(typeYAML); err != nil {
				return nil, err
			}
		}
		if d.text == nil && d.ty == nil {
			return nil, fmt.Errorf("`%s` needs `text` or a type predicate", key)
		}
		return d, nil
	}
	return nil, fmt.Errorf("`%s` must be a regex over the written type or a mapping", key)
}

func (d *declTypeMatcher) anchors() []Kind {
	switch d.which {
	case declReturnType:
		return []Kind{FUN, PROPERTY_ACCESSOR}
	case declParameterType:
		return []Kind{VALUE_PARAMETER}
	}
	return []Kind{PROPERTY, VALUE_PARAMETER}
}

// declared is the declaration whose type the matcher looks at (none: n has no such type) and its
// written type: a function, a getter (the property, and the getter's written type or else the
// property's), a value parameter, a property or a constructor property.
func (d *declTypeMatcher) declared(t *Tree, n NodeID) (decl, ref NodeID) {
	switch k := t.Kind(n); {
	case d.which == declReturnType && k == FUN:
		return n, typeReference(t, n)
	case d.which == declReturnType && k == PROPERTY_ACCESSOR:
		if child(t, n, GET_KEYWORD) == none {
			return none, none
		}
		// The getter's type is the property's: the semantic model answers for the property.
		p := parent(t, n)
		if ref := typeReference(t, n); ref != none {
			return p, ref
		}
		return p, typeReference(t, p)
	case d.which == declParameterType && k == VALUE_PARAMETER:
		return n, typeReference(t, n)
	case d.which == declPropertyType && (k == PROPERTY || (k == VALUE_PARAMETER && hasValOrVar(t, n))):
		return n, typeReference(t, n)
	}
	return none, none
}

func (d *declTypeMatcher) matches(cx *customCx, n NodeID) bool {
	t := cx.tree
	decl, ref := d.declared(t, n)
	if decl == none {
		return false
	}
	if d.text != nil && (ref == none || !d.text.MatchString(typeText(t, ref))) {
		return false
	}
	if d.ty == nil {
		return true
	}
	if !cx.hasSem {
		return false
	}
	s, ok := cx.sem.Declaration(decl)
	if !ok {
		return false
	}
	ty, ok := s.ReturnType()
	return ok && d.ty.matches(ty)
}

// typeText is the written type with comments and annotations dropped and whitespace
// normalized: `Map<String, Int>`, `String?`, `(Int) -> Unit`, `suspend () -> Unit`.
func typeText(t *Tree, ref NodeID) string {
	var b strings.Builder
	prevWord := false
	for d, e := ref, t.SubtreeEnd(ref); d < e; d++ {
		k := t.Kind(d)
		if k == ANNOTATION_ENTRY || k == ANNOTATION {
			d = t.SubtreeEnd(d) - 1
			continue
		}
		if !k.IsToken() || k.IsTrivia() {
			continue
		}
		word := k == IDENTIFIER || k.IsKeyword()
		switch {
		case k == ARROW:
			b.WriteString(" -> ")
		case k == COMMA:
			b.WriteString(", ")
		default:
			if prevWord && (word || k == LPAR) {
				b.WriteByte(' ')
			}
			b.WriteString(t.Str(d))
		}
		prevWord = word
	}
	return b.String()
}

// ----------------------------------------------------------------------------- string literals

// stringValue is the content of a string literal without templates, escapes resolved; false
// for a template with `$x`/`${...}` entries.
// `\uXXXX` escapes are UTF-16 code units: a surrogate pair is one character, a lone surrogate
// is U+FFFD.
func stringValue(t *Tree, template NodeID) (string, bool) {
	var b strings.Builder
	high := rune(-1) // a high surrogate waiting for its low half
	flush := func() {
		if high >= 0 {
			b.WriteRune(utf8.RuneError)
			high = -1
		}
	}
	for _, e := range stringEntries(t, template) {
		switch t.Kind(e) {
		case LITERAL_STRING_TEMPLATE_ENTRY:
			flush()
			b.WriteString(t.Str(e))
		case ESCAPE_STRING_TEMPLATE_ENTRY:
			esc := t.Str(e)
			unit, err := strconv.ParseUint(strings.TrimPrefix(esc, `\u`), 16, 16)
			if !strings.HasPrefix(esc, `\u`) || len(esc) != 6 || err != nil {
				flush()
				b.WriteString(unescapeKotlin(esc))
				continue
			}
			r := rune(unit)
			if high >= 0 {
				if pair := utf16.DecodeRune(high, r); pair != utf8.RuneError {
					b.WriteRune(pair)
					high = -1
					continue
				}
				flush()
			}
			switch {
			case r >= 0xD800 && r < 0xDC00:
				high = r
			case utf16.IsSurrogate(r):
				b.WriteRune(utf8.RuneError)
			default:
				b.WriteRune(r)
			}
		default:
			return "", false
		}
	}
	flush()
	return b.String(), true
}

// unescapeKotlin resolves one Kotlin escape sequence other than `\uXXXX` (`\n`, `\$`, ...).
func unescapeKotlin(esc string) string {
	if len(esc) < 2 || esc[0] != '\\' {
		return esc
	}
	switch esc[1] {
	case 't':
		return "\t"
	case 'b':
		return "\b"
	case 'n':
		return "\n"
	case 'r':
		return "\r"
	}
	return esc[1:]
}

// ----------------------------------------------------------------------------- arguments

// argumentMatcher matches a written value argument of a call, annotation or constructor call.
type argumentMatcher struct {
	name  string // "": any
	index int    // -1: any
	named int8   // -1 any, 0 positional, 1 named
	value *customMatcher
}

func compileArgument(y *YAML) (*argumentMatcher, error) {
	if y.Kind != YMap {
		return nil, errors.New("`argument` must be a mapping (name, index, named, value)")
	}
	a := &argumentMatcher{index: -1, named: -1}
	for i, k := range y.Keys {
		v := y.Values[i]
		var err error
		switch key := yamlKey(k); key {
		case "name":
			a.name, err = yamlStr(v, "`argument.name` must be a parameter name")
		case "index":
			if v.Kind != YInt || v.Int < 0 {
				return nil, errors.New("`argument.index` must be a non-negative integer")
			}
			a.index = int(v.Int)
		case "named":
			a.named, err = yamlBool(v, "argument.named")
		case "value":
			a.value, err = compileMatcher(v)
		default:
			return nil, fmt.Errorf("unknown argument predicate `%s` (expected name, index, named, value)", key)
		}
		if err != nil {
			return nil, err
		}
	}
	return a, nil
}

// writtenArguments are the value arguments written at a call-like node: a call (also as the
// selector of a qualified expression), an annotation, a supertype or delegation constructor
// call. The trailing lambda is the last argument.
func writtenArguments(t *Tree, n NodeID) ([]NodeID, bool) {
	if ce := customCallExpression(t, n); ce != none {
		return valueArguments(t, ce), true
	}
	switch t.Kind(n) {
	case ANNOTATION_ENTRY, SUPER_TYPE_CALL_ENTRY, CONSTRUCTOR_DELEGATION_CALL:
		return valueArguments(t, n), true
	}
	return nil, false
}

func (a *argumentMatcher) matches(cx *customCx, n NodeID, env *patternEnv) bool {
	t := cx.tree
	args, ok := writtenArguments(t, n)
	if !ok {
		return false
	}
	for i, arg := range args {
		if a.index >= 0 && i != a.index {
			continue
		}
		name, isNamed := argumentName(t, arg)
		if a.named >= 0 && isNamed != (a.named == 1) {
			continue
		}
		if a.name != "" && name != a.name {
			continue
		}
		if a.value == nil {
			return true
		}
		e := argumentExpression(t, arg)
		if e == none {
			continue
		}
		saved := env.clone()
		if a.value.matches(cx, e, env) {
			return true
		}
		*env = *saved
	}
	return false
}

// ----------------------------------------------------------------------------- structure

// isWrapperKind: nodes directlyInside and child look through, since they only group the
// children of the node that owns them (a body, an argument or parameter list, a branch).
func isWrapperKind(k Kind) bool {
	switch k {
	case BLOCK, CLASS_BODY, PRIMARY_CONSTRUCTOR, VALUE_PARAMETER_LIST, VALUE_ARGUMENT_LIST, VALUE_ARGUMENT,
		LAMBDA_ARGUMENT, FUNCTION_LITERAL, THEN, ELSE, BODY, CONDITION, LOOP_RANGE, PARENTHESIZED,
		ANNOTATED_EXPRESSION, LABELED_EXPRESSION:
		return true
	}
	return false
}

// directlyInside: the parent matches, looking through wrapper nodes: each ancestor up to and
// including the first non-wrapper one is tried.
func directlyInside(cx *customCx, sub *customMatcher, n NodeID, env *patternEnv) bool {
	for a := range ancestors(cx.tree, n) {
		if sub.matches(cx, a, env.clone()) {
			return true
		}
		if !isWrapperKind(cx.tree.Kind(a)) {
			return false
		}
	}
	return false
}

// hasChild: a child matches, looking through wrapper children (the inverse of directlyInside).
func hasChild(cx *customCx, sub *customMatcher, n NodeID, env *patternEnv) bool {
	t := cx.tree
	for c := range children(t, n) {
		if t.Kind(c).IsToken() {
			continue
		}
		if sub.matches(cx, c, env.clone()) || (isWrapperKind(t.Kind(c)) && hasChild(cx, sub, c, env)) {
			return true
		}
	}
	return false
}

// ----------------------------------------------------------------------------- loops

// defaultLoopFunctions take a lambda run once per element (or per repetition).
var defaultLoopFunctions = []string{
	"forEach", "forEachIndexed", "onEach", "onEachIndexed",
	"map", "mapIndexed", "mapNotNull", "mapIndexedNotNull", "flatMap", "flatMapIndexed", "mapTo", "mapNotNullTo", "flatMapTo",
	"filter", "filterIndexed", "filterNot", "filterTo", "filterNotTo", "partition",
	"associate", "associateBy", "associateWith", "associateTo", "associateByTo", "associateWithTo", "groupBy", "groupByTo",
	"sumOf", "fold", "foldIndexed", "foldRight", "reduce", "reduceIndexed", "runningFold", "scan",
	"any", "all", "none", "count", "find", "first", "firstOrNull", "last", "lastOrNull", "single", "singleOrNull",
	"takeWhile", "dropWhile", "sortedBy", "sortedByDescending", "maxBy", "maxByOrNull", "minBy", "minByOrNull",
	"distinctBy", "zip", "windowed", "chunked", "repeat",
}

// defaultLoopCallees: with types, the loop function must resolve to the standard library.
var defaultLoopCallees = []string{
	"kotlin.collections.*", "kotlin.sequences.*", "kotlin.text.*", "kotlin.repeat",
	"java.lang.Iterable.forEach", "java.util.Map.forEach",
}

type loopMatcher struct {
	want      bool
	functions []string
	callees   []*regexp.Regexp
}

func compileInsideLoop(y *YAML) (*loopMatcher, error) {
	l := &loopMatcher{want: true, functions: defaultLoopFunctions}
	callees := defaultLoopCallees
	switch y.Kind {
	case YBool:
		l.want = y.Bool
	case YMap:
		for i, k := range y.Keys {
			v := y.Values[i]
			var err error
			switch key := yamlKey(k); key {
			case "functions":
				l.functions, err = yamlStringList(v, "insideLoop.functions")
			case "callees":
				callees, err = yamlStringList(v, "insideLoop.callees")
			default:
				return nil, fmt.Errorf("unknown insideLoop key `%s` (expected functions, callees)", key)
			}
			if err != nil {
				return nil, err
			}
		}
	default:
		return nil, errors.New("`insideLoop` must be true, false or a mapping (functions, callees)")
	}
	for _, g := range callees {
		re, err := customGlob(g)
		if err != nil {
			return nil, err
		}
		l.callees = append(l.callees, re)
	}
	return l, nil
}

func (l *loopMatcher) matches(cx *customCx, n NodeID) bool { return l.insideLoop(cx, n) == l.want }

// insideLoop: n is in the body or condition of a for/while/do-while loop (not in the iterated
// expression of a for), or in a lambda or anonymous function passed to a loop function, within
// the innermost named function or class.
func (l *loopMatcher) insideLoop(cx *customCx, n NodeID) bool {
	t := cx.tree
	prev := n
	for a := range ancestors(t, n) {
		switch t.Kind(a) {
		case FOR:
			if t.Kind(prev) != LOOP_RANGE {
				return true
			}
		case WHILE, DO_WHILE:
			return true
		case LAMBDA_EXPRESSION:
			if l.isLoopFunctionArgument(cx, a) {
				return true
			}
		case FUN:
			if _, named := name(t, a); named {
				return false
			}
			if l.isLoopFunctionArgument(cx, a) {
				return true
			}
		case CLASS, OBJECT_DECLARATION:
			return false
		}
		prev = a
	}
	return false
}

// isLoopFunctionArgument: the function literal is an argument of a call of a loop function.
func (l *loopMatcher) isLoopFunctionArgument(cx *customCx, literal NodeID) bool {
	t := cx.tree
	a := parent(t, literal)
	for a != none && (t.Kind(a) == LABELED_EXPRESSION || t.Kind(a) == ANNOTATED_EXPRESSION || t.Kind(a) == PARENTHESIZED) {
		a = parent(t, a)
	}
	switch {
	case a != none && t.Kind(a) == LAMBDA_ARGUMENT:
		a = parent(t, a)
	case a != none && t.Kind(a) == VALUE_ARGUMENT:
		if a = parent(t, a); a != none {
			a = parent(t, a)
		}
	default:
		return false
	}
	if a == none || t.Kind(a) != CALL_EXPRESSION || !slices.Contains(l.functions, callName(t, a)) {
		return false
	}
	if !cx.hasSem {
		return true
	}
	call, ok := cx.sem.Call(a)
	if !ok {
		return false
	}
	return (&callMatcher{callee: l.callees}).calleeMatches(call.Symbol())
}

// ----------------------------------------------------------------------------- supertypes

// supertypeMatches: some written supertype of a class or object matches.
func supertypeMatches(t *Tree, re *regexp.Regexp, n NodeID) bool {
	if k := t.Kind(n); k != CLASS && k != OBJECT_DECLARATION {
		return false
	}
	for _, e := range superTypeListEntries(t, n) {
		if ref := superTypeEntryTypeReference(t, e); ref != none && re.MatchString(typeText(t, ref)) {
			return true
		}
	}
	return false
}
