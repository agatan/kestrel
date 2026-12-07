package lint

// detekt's entity signatures (Entity.signature), the second half of a baseline id
// (<rule>:<file name>:<signature>). Port of signature.rs, itself of
// detekt-api/src/main/kotlin/dev/detekt/api/internal/Signatures.kt (Copyright detekt
// contributors, Apache License 2.0; modified: translated to Rust over the flat CST, then to Go).

import (
	"slices"
	"strings"
	"unicode"

	. "github.com/agatan/kestrel/internal/syntax"
)

// fullSignature is PsiElement.buildFullSignature() of element in the file named fileName.
func fullSignature(t *Tree, element NodeID, fileName string) string {
	own := searchSignature(t, element, fileName)
	var classes []string
	for p := range ancestors(t, element) {
		if isClassOrObject(t.Kind(p)) {
			classes = append(classes, safeName(t, p))
		}
	}
	if len(classes) == 0 {
		return own
	}
	slices.Reverse(classes)
	parents := strings.Join(classes, ".")
	if own == "" {
		return parents
	}
	return parents + "$" + own
}

// safeName is nameAsSafeName.asString().
func safeName(t *Tree, class NodeID) string {
	if n, ok := name(t, class); ok {
		return n
	}
	return "<no name provided>"
}

func searchSignature(t *Tree, element NodeID, fileName string) string {
	var raw string
	switch k := t.Kind(element); {
	case k == FUN:
		raw = entityFunctionSignature(t, element)
	case isClassOrObject(k):
		raw = entityClassSignature(t, element)
	case element == RootNode:
		raw = fileSignature(t, fileName)
	case k == SECONDARY_CONSTRUCTOR:
		raw = "constructor"
	case k == PRIMARY_CONSTRUCTOR, k == FUNCTION_LITERAL:
		// KtFunction: function literals have no name.
		raw = ""
	default:
		raw = t.Str(element)
	}
	return normalizeWhitespace(strings.ReplaceAll(raw, "\n", " "))
}

// normalizeWhitespace is replace(Regex("\\s{2,}"), " ").
func normalizeWhitespace(s string) string {
	var out strings.Builder
	out.Grow(len(s))
	runStart, runChars := -1, 0
	flush := func(end int) {
		if runStart < 0 {
			return
		}
		if runChars >= 2 {
			out.WriteByte(' ')
		} else {
			out.WriteString(s[runStart:end])
		}
		runStart, runChars = -1, 0
	}
	for i, r := range s {
		if unicode.IsSpace(r) {
			if runStart < 0 {
				runStart = i
			}
			runChars++
			continue
		}
		flush(i)
		out.WriteRune(r)
	}
	flush(len(s))
	return out.String()
}

// fileSignature is KtFile.fileSignature(): <package fq name>.<file name>.
func fileSignature(t *Tree, fileName string) string {
	pkg := ""
	if d := child(t, RootNode, PACKAGE_DIRECTIVE); d != none {
		if q := childOfKinds(t, d, DOT_QUALIFIED_EXPRESSION, REFERENCE_EXPRESSION); q != none {
			parts := strings.Split(t.Str(q), ".")
			for i, p := range parts {
				parts[i] = unquote(strings.TrimSpace(p))
			}
			pkg = strings.Join(parts, ".")
		}
	}
	return pkg + "." + fileName
}

func entityClassSignature(t *Tree, class NodeID) string {
	var s strings.Builder
	s.WriteString(safeName(t, class))
	if list := child(t, class, TYPE_PARAMETER_LIST); list != none {
		var params []string
		for _, p := range childrenOfKind(t, list, TYPE_PARAMETER) {
			params = append(params, t.Str(p))
		}
		if len(params) > 0 {
			s.WriteString("<" + strings.Join(params, ", ") + ">")
		}
	}
	entries := superTypeListEntries(t, class)
	if len(entries) > 0 {
		s.WriteString(" : ")
	}
	for _, e := range entries {
		// typeAsUserType?.referencedName
		if r := superTypeEntryTypeReference(t, e); r != none {
			if u := typeElement(t, r); u != none && t.Kind(u) == USER_TYPE {
				if n, ok := userTypeReferencedName(t, u); ok {
					s.WriteString(n)
				}
			}
		}
	}
	return s.String()
}

// entityFunctionSignature is buildFunctionSignature: from the first non-comment child to the end of
// the return type (or of the parameter list), without the parameter list itself.
func entityFunctionSignature(t *Tree, fun NodeID) string {
	nodeStart := t.Start(fun)
	text := t.Str(fun)
	start := nodeStart
	for c := range children(t, fun) {
		if !t.Kind(c).IsTrivia() {
			start = t.Start(c)
			break
		}
	}
	params := child(t, fun, VALUE_PARAMETER_LIST)
	end := nodeStart
	if r := typeReference(t, fun); r != none {
		end = t.End(r)
	} else if params != none {
		end = t.End(params)
	}
	// detekt requires a non-empty range (require(startOffset < endOffset)); a function without
	// a parameter list is a syntax error, which detekt does not analyze either.
	if start >= end {
		return text
	}
	s, e := start-nodeStart, end-nodeStart
	if params == none {
		return text[s:e]
	}
	ps, pe := t.Start(params)-nodeStart, t.End(params)-nodeStart
	return text[s:ps] + text[pe:e]
}
