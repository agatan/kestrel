package lint

// The detekt style rules without type resolution, part 10: UnusedPrivateClass (see
// rules_style1.go).

import (
	"strings"
	"unicode"

	. "github.com/agatan/kestrel/internal/syntax"
)

var upcTypeElements = []Kind{USER_TYPE, NULLABLE_TYPE, FUNCTION_TYPE, DYNAMIC_TYPE, INTERSECTION_TYPE}

// orInnerType is KtNullableType.innerType or the element itself.
func orInnerType(t *Tree, te NodeID) NodeID {
	if t.Kind(te) == NULLABLE_TYPE {
		if inner := childOfKinds(t, te, upcTypeElements...); inner != none {
			return inner
		}
	}
	return te
}

// typeArgumentsAsTypes is KtTypeElement.typeArgumentsAsTypes (none entries: star projections).
func typeArgumentsAsTypes(t *Tree, te NodeID) []NodeID {
	switch t.Kind(te) {
	case USER_TYPE:
		var out []NodeID
		if list := child(t, te, TYPE_ARGUMENT_LIST); list != none {
			for _, p := range childrenOfKind(t, list, TYPE_PROJECTION) {
				out = append(out, child(t, p, TYPE_REFERENCE))
			}
		}
		return out
	case NULLABLE_TYPE:
		if inner := childOfKinds(t, te, upcTypeElements...); inner != none {
			return typeArgumentsAsTypes(t, inner)
		}
	case FUNCTION_TYPE:
		var out []NodeID
		if r := child(t, te, FUNCTION_TYPE_RECEIVER); r != none {
			out = append(out, child(t, r, TYPE_REFERENCE))
		}
		if list := child(t, te, VALUE_PARAMETER_LIST); list != none {
			for _, p := range childrenOfKind(t, list, VALUE_PARAMETER) {
				out = append(out, child(t, p, TYPE_REFERENCE))
			}
		}
		out = append(out, child(t, te, TYPE_REFERENCE))
		var filtered []NodeID
		for _, r := range out {
			if r != none {
				filtered = append(filtered, r)
			}
		}
		return filtered
	}
	return nil
}

func registerAccess(t *Tree, typeRef NodeID, named map[string]bool) {
	te := typeElement(t, typeRef)
	// The actual type of the reference (e.g. Foo, Foo?).
	inner := typeRef
	if te != none && t.Kind(te) == NULLABLE_TYPE {
		inner = orInnerType(t, te)
	}
	named[t.Str(inner)] = true
	if te == none {
		return
	}
	// The type with generics (e.g. Foo<Any>, Foo<Any>?).
	if element := orInnerType(t, te); t.Kind(element) == USER_TYPE {
		if n, ok := userTypeReferencedName(t, element); ok {
			named[n] = true
		}
	}
	// Generic arguments of other types (e.g. List<Foo>, List<Foo?>), recursively.
	for _, arg := range typeArgumentsAsTypes(t, te) {
		if arg == none {
			continue
		}
		if e := typeElement(t, arg); e != none && t.Kind(e) == NULLABLE_TYPE {
			named[t.Str(orInnerType(t, e))] = true
		} else {
			named[t.Str(arg)] = true
			registerAccess(t, arg, named)
		}
	}
}

func looksLikeAClassName(s string) bool {
	for _, r := range s {
		return unicode.IsUpper(r) || unicode.Is(unicode.Other_Uppercase, r)
	}
	return false
}

func checkReceiverForClassUsage(t *Tree, receiver NodeID, named map[string]bool) {
	if receiver != none && t.Kind(receiver) == REFERENCE_EXPRESSION {
		if text := t.Str(receiver); looksLikeAClassName(text) {
			named[text] = true
		}
	}
}

// fqNameSegments is KtNamedDeclaration.fqName (false for local declarations).
func fqNameSegments(t *Tree, decl NodeID, pkg string) ([]string, bool) {
	nameOrCompanion := func(d NodeID) string {
		if n, ok := name(t, d); ok {
			return n
		}
		if isCompanion(t, d) {
			return "Companion"
		}
		return "<no name provided>"
	}
	names := []string{nameOrCompanion(decl)}
	for cur := decl; ; {
		p, ok := t.ParentOK(cur)
		if !ok {
			return nil, false
		}
		if t.Kind(p) == KT_FILE {
			break
		}
		if t.Kind(p) != CLASS_BODY {
			return nil, false
		}
		owner := parent(t, p)
		if owner == none || (t.Kind(owner) != CLASS && t.Kind(owner) != OBJECT_DECLARATION) || isObjectLiteral(t, owner) {
			return nil, false
		}
		names = append(names, nameOrCompanion(owner))
		cur = owner
	}
	var segments []string
	if pkg != "" {
		segments = strings.Split(pkg, ".")
	}
	for i := len(names) - 1; i >= 0; i-- {
		segments = append(segments, names[i])
	}
	return segments, true
}

func init() {
	simple("UnusedPrivateClass", func(ctx *FileContext) {
		t := ctx.Tree
		var private []NodeID
		for _, k := range []Kind{CLASS, ENUM_ENTRY} {
			for _, c := range ctx.Nodes(k) {
				if isPrivate(t, c) {
					private = append(private, c)
				}
			}
		}
		if len(private) == 0 {
			return
		}
		named := map[string]bool{}
		for _, k := range []Kind{CLASS, OBJECT_DECLARATION} {
			for _, c := range ctx.Nodes(k) {
				for _, e := range superTypeListEntries(t, c) {
					if r := superTypeEntryTypeReference(t, e); r != none {
						registerAccess(t, r, named)
					}
				}
			}
		}
		for _, e := range ctx.Nodes(ANNOTATION_ENTRY) {
			if r := annotationTypeReference(t, e); r != none {
				named[t.Str(r)] = true
			}
		}
		for _, p := range ctx.Nodes(VALUE_PARAMETER) {
			if r := child(t, p, TYPE_REFERENCE); r != none {
				registerAccess(t, r, named)
			}
		}
		for _, k := range []Kind{FUN, PROPERTY} {
			for _, d := range ctx.Nodes(k) {
				if r := typeReference(t, d); r != none {
					registerAccess(t, r, named)
				}
			}
		}
		for _, f := range ctx.Nodes(FUNCTION_TYPE) {
			if r := child(t, f, TYPE_REFERENCE); r != none {
				registerAccess(t, r, named)
			}
		}
		for _, k := range []Kind{BINARY_WITH_TYPE, IS_EXPRESSION} {
			for _, e := range ctx.Nodes(k) {
				if r := child(t, e, TYPE_REFERENCE); r != none {
					registerAccess(t, r, named)
				}
			}
		}
		for _, call := range ctx.Nodes(CALL_EXPRESSION) {
			if c := calleeExpression(t, call); c != none {
				named[t.Str(c)] = true
			}
			if list := child(t, call, TYPE_ARGUMENT_LIST); list != none {
				for _, p := range childrenOfKind(t, list, TYPE_PROJECTION) {
					if r := child(t, p, TYPE_REFERENCE); r != none {
						registerAccess(t, r, named)
					}
				}
			}
		}
		for _, k := range []Kind{CALLABLE_REFERENCE_EXPRESSION, CLASS_LITERAL_EXPRESSION} {
			for _, e := range ctx.Nodes(k) {
				colons := child(t, e, COLONCOLON)
				receiver := none
				for c := range children(t, e) {
					if c == colons {
						break
					}
					if isExpression(t.Kind(c)) {
						receiver = c
						break
					}
				}
				checkReceiverForClassUsage(t, receiver, named)
				if k == CALLABLE_REFERENCE_EXPRESSION {
					if c := lastExpressionChild(t, e); c != none && colons != none && c > colons && t.Kind(c) == REFERENCE_EXPRESSION {
						if n := unquote(t.Str(c)); looksLikeAClassName(n) {
							named[n] = true
						}
					}
				}
			}
		}
		for _, q := range ctx.Nodes(DOT_QUALIFIED_EXPRESSION) {
			checkReceiverForClassUsage(t, receiverExpression(t, q), named)
		}
		var imported []string
		for _, d := range ctx.Nodes(IMPORT_DIRECTIVE) {
			if fq, ok := importedFqName(t, d); ok {
				imported = append(imported, fq)
			}
		}
		pkg := packageName(t)
		for _, class := range private {
			n := nameAsSafeName(t, class)
			if named[n] {
				continue
			}
			// detekt compares only the common prefix (zip) of the imported and the class fqName.
			used := false
			if segments, ok := fqNameSegments(t, class, pkg); ok && len(segments) > 0 {
				for _, imp := range imported {
					parts := strings.Split(imp, ".")
					match := true
					for i := 0; i < len(parts) && i < len(segments); i++ {
						if parts[i] != segments[i] {
							match = false
							break
						}
					}
					used = used || match
				}
			}
			if !used {
				ctx.Report(class, "Private class "+n+" is unused.")
			}
		}
	})
}
