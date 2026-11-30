package lint

import (
	"bytes"
	"regexp"
	"strings"

	"github.com/agatan/ktrs/go/internal/syntax"
)

// Suppressions are the @Suppress / @SuppressWarnings ids of a file by annotated element:
// detekt's KtElement.isSuppressedBy (detekt-core suppressors/Suppressions.kt, Apache-2.0),
// ported from suppress.rs.
type Suppressions struct {
	byOwner map[syntax.NodeID][]string
}

var detektPrefix = regexp.MustCompile(`(?i)detekt[.:]`)

func BuildSuppressions(t *syntax.Tree, kinds *KindIndex) *Suppressions {
	s := &Suppressions{}
	if !bytes.Contains(t.Text(), []byte("Suppress")) {
		return s
	}
	for _, entry := range kinds.Get(syntax.ANNOTATION_ENTRY) {
		callee, ok := t.FindChild(entry, syntax.CONSTRUCTOR_CALLEE)
		if !ok {
			continue
		}
		typeRef, ok := t.FindChild(callee, syntax.TYPE_REFERENCE)
		if !ok {
			continue
		}
		if name := t.Str(typeRef); name != "Suppress" && name != "SuppressWarnings" {
			continue
		}
		owner, ok := annotationOwner(t, entry)
		if !ok {
			continue
		}
		if s.byOwner == nil {
			s.byOwner = map[syntax.NodeID][]string{}
		}
		ids := s.byOwner[owner]
		if args, ok := t.FindChild(entry, syntax.VALUE_ARGUMENT_LIST); ok {
			for arg := range children(t, args) {
				if t.Kind(arg) != syntax.VALUE_ARGUMENT {
					continue
				}
				// getArgumentExpression(): the last code child that is not the name, `=` or `*`.
				expr, has := syntax.NodeID(0), false
				for c := range children(t, arg) {
					switch k := t.Kind(c); {
					case k.IsTrivia(), k == syntax.VALUE_ARGUMENT_NAME, k == syntax.EQ, k == syntax.MUL:
					default:
						expr, has = c, true
					}
				}
				if has {
					ids = append(ids, strings.ReplaceAll(detektPrefix.ReplaceAllString(t.Str(expr), ""), `"`, ""))
				}
			}
		}
		s.byOwner[owner] = ids
	}
	return s
}

// IsSuppressed is isSuppressedBy(id, aliases, ruleSetId) for element and its annotated parents.
func (s *Suppressions) IsSuppressed(t *syntax.Tree, element syntax.NodeID, id, ruleSet string, aliases []string) bool {
	if len(s.byOwner) == 0 || id == "ForbiddenSuppress" {
		return false
	}
	accepted := func(x string) bool {
		if x == id || x == "ALL" || x == "all" || x == "All" || x == ruleSet {
			return true
		}
		if r, ok := strings.CutPrefix(x, ruleSet); ok && len(r) > 0 && (r[0] == '.' || r[0] == ':') && r[1:] == id {
			return true
		}
		for _, a := range aliases {
			if a == x {
				return true
			}
		}
		return false
	}
	for n, ok := element, true; ok; n, ok = t.ParentOK(n) {
		for _, x := range s.byOwner[n] {
			if accepted(x) {
				return true
			}
		}
	}
	return false
}

// annotationOwner is the KtAnnotated element an annotation entry belongs to.
func annotationOwner(t *syntax.Tree, entry syntax.NodeID) (syntax.NodeID, bool) {
	p, ok := t.ParentOK(entry)
	if !ok {
		return 0, false
	}
	if t.Kind(p) == syntax.ANNOTATION {
		if p, ok = t.ParentOK(p); !ok {
			return 0, false
		}
	}
	switch t.Kind(p) {
	case syntax.MODIFIER_LIST:
		return t.ParentOK(p)
	case syntax.ANNOTATED_EXPRESSION:
		return p, true
	case syntax.FILE_ANNOTATION_LIST:
		return syntax.RootNode, true
	}
	return 0, false
}
