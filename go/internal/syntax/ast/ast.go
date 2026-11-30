// Package ast is the typed view over the CST, the Go port of crates/ktrs_syntax/src/ast (itself
// a port of the navigation accessors of the Kotlin PSI classes, org.jetbrains.kotlin.psi.Kt*,
// Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
// License 2.0; mutation APIs, stubs and references are not ported).
//
// Every PSI class is a named NodeID (KtNamedFunction), made with AsKtNamedFunction(t, n).
// Accessors keep the PSI/Rust names in PascalCase and take the tree explicitly:
// f.BodyExpression(t) is KtNamedFunction.getBodyExpression(). Rust's Option<T> is (T, bool), an
// iterator or a Vec of children is a Seq (no allocation), text is a string sharing the source.
//
// Most accessors are generated from the Rust source by astgen (nodes_gen.go,
// accessors_gen.go); the files without the _gen suffix hold the ones written by hand.
package ast

//go:generate sh -c "cd ../../../.. && python3 -I go/internal/syntax/ast/astgen/astgen.py"

import (
	"iter"
	"strings"

	"github.com/agatan/ktrs/go/internal/syntax"
)

// Seq is a lazy sequence of child nodes of one node, optionally descending one level into
// children of a given kind (for example the entries inside `@[A B]`). It is a plain value:
// building, copying and ranging over it allocate nothing.
type Seq[T ~uint32] struct {
	t             *syntax.Tree
	next, end     syntax.NodeID // the remaining outer children
	inNext, inEnd syntax.NodeID // the remaining children of the descended node
	kind          syntax.Kind   // match by kind when can is nil
	can           func(syntax.Kind) bool
	keep          func(*syntax.Tree, syntax.NodeID) bool // optional extra filter
	descend       syntax.Kind                            // 0: none
}

func (s *Seq[T]) match(c syntax.NodeID) bool {
	k := s.t.Kind(c)
	if s.can != nil {
		if !s.can(k) {
			return false
		}
	} else if k != s.kind {
		return false
	}
	return s.keep == nil || s.keep(s.t, c)
}

// Next returns the next element.
func (s *Seq[T]) Next() (T, bool) {
	for {
		if s.inNext < s.inEnd {
			c := s.inNext
			s.inNext = s.t.SubtreeEnd(c)
			if s.match(c) {
				return T(c), true
			}
			continue
		}
		if s.next >= s.end {
			return 0, false
		}
		c := s.next
		s.next = s.t.SubtreeEnd(c)
		if s.descend != 0 && s.t.Kind(c) == s.descend {
			s.inNext, s.inEnd = c+1, s.t.SubtreeEnd(c)
			continue
		}
		if s.match(c) {
			return T(c), true
		}
	}
}

// All is the sequence for `for x := range s.All()`.
func (s Seq[T]) All() iter.Seq[T] {
	return func(yield func(T) bool) {
		for {
			x, ok := s.Next()
			if !ok || !yield(x) {
				return
			}
		}
	}
}

// First is the first element.
func (s Seq[T]) First() (T, bool) { return s.Next() }

// Nth is the element at index i (0-based).
func (s Seq[T]) Nth(i int) (T, bool) {
	for {
		x, ok := s.Next()
		if !ok || i == 0 {
			return x, ok
		}
		i--
	}
}

// Count is the number of elements.
func (s Seq[T]) Count() int {
	n := 0
	for _, ok := s.Next(); ok; _, ok = s.Next() {
		n++
	}
	return n
}

// Collect appends the elements to dst.
func (s Seq[T]) Collect(dst []T) []T {
	for x, ok := s.Next(); ok; x, ok = s.Next() {
		dst = append(dst, x)
	}
	return dst
}

func childrenRange(t *syntax.Tree, n syntax.NodeID) (syntax.NodeID, syntax.NodeID) {
	return n + 1, t.SubtreeEnd(n)
}

// ------------------------------------------------------------------------------- tree helpers

// child is `findChildByType(kind)`.
func child(t *syntax.Tree, n syntax.NodeID, kind syntax.Kind) (syntax.NodeID, bool) {
	for c, e := childrenRange(t, n); c < e; c = t.SubtreeEnd(c) {
		if t.Kind(c) == kind {
			return c, true
		}
	}
	return 0, false
}

func childOf[T ~uint32](t *syntax.Tree, n syntax.NodeID, kind syntax.Kind) (T, bool) {
	c, ok := child(t, n, kind)
	return T(c), ok
}

func hasChild(t *syntax.Tree, n syntax.NodeID, kind syntax.Kind) bool {
	_, ok := child(t, n, kind)
	return ok
}

// childrenOf is `findChildrenByType(kind)`.
func childrenOf[T ~uint32](t *syntax.Tree, n syntax.NodeID, kind syntax.Kind) Seq[T] {
	c, e := childrenRange(t, n)
	return Seq[T]{t: t, next: c, end: e, kind: kind}
}

// childCast is `findChildByClass(T)`.
func childCast[T ~uint32](t *syntax.Tree, n syntax.NodeID, can func(syntax.Kind) bool) (T, bool) {
	for c, e := childrenRange(t, n); c < e; c = t.SubtreeEnd(c) {
		if can(t.Kind(c)) {
			return T(c), true
		}
	}
	return 0, false
}

// childrenCast is `findChildrenByClass(T)`.
func childrenCast[T ~uint32](t *syntax.Tree, n syntax.NodeID, can func(syntax.Kind) bool) Seq[T] {
	c, e := childrenRange(t, n)
	return Seq[T]{t: t, next: c, end: e, can: can}
}

func findChild(t *syntax.Tree, n syntax.NodeID, pred func(syntax.Kind) bool) (syntax.NodeID, bool) {
	return childCast[syntax.NodeID](t, n, pred)
}

// firstChild is the first child of n, trivia included.
func firstChild(t *syntax.Tree, n syntax.NodeID) (syntax.NodeID, bool) {
	c, e := childrenRange(t, n)
	return c, c < e
}

// nextSiblingsFind is `nextSiblings(n).find_map(T::cast)`.
func nextSiblingCast[T ~uint32](t *syntax.Tree, n syntax.NodeID, can func(syntax.Kind) bool) (T, bool) {
	p, ok := t.ParentOK(n)
	if !ok {
		return 0, false
	}
	for c, e := t.SubtreeEnd(n), t.SubtreeEnd(p); c < e; c = t.SubtreeEnd(c) {
		if can(t.Kind(c)) {
			return T(c), true
		}
	}
	return 0, false
}

// lastBeforeCast is `PsiTreeUtil.getPrevSiblingOfType(n, T)`.
func lastBeforeCast[T ~uint32](t *syntax.Tree, n syntax.NodeID, can func(syntax.Kind) bool) (T, bool) {
	p, ok := t.ParentOK(n)
	if !ok {
		return 0, false
	}
	found, any := syntax.NodeID(0), false
	for c, e := childrenRange(t, p); c < e && c != n; c = t.SubtreeEnd(c) {
		if can(t.Kind(c)) {
			found, any = c, true
		}
	}
	return T(found), any
}

// nextSiblingCastAfter is `PsiTreeUtil.getNextSiblingOfType(findChildByType(kind), T)`.
func nextSiblingCastAfter[T ~uint32](t *syntax.Tree, n syntax.NodeID, kind syntax.Kind, can func(syntax.Kind) bool) (T, bool) {
	anchor, ok := child(t, n, kind)
	if !ok {
		return 0, false
	}
	return nextSiblingCast[T](t, anchor, can)
}

// firstChildNode is `t.child_nodes(n).next()`: the first non-trivia child.
func firstChildNode(t *syntax.Tree, n syntax.NodeID) (syntax.NodeID, bool) {
	return findChild(t, n, func(k syntax.Kind) bool { return !k.IsTrivia() })
}

// ------------------------------------------------------------------------------- kind sets

// IsDeclarationKind: node types whose PSI class implements KtDeclaration.
func IsDeclarationKind(k syntax.Kind) bool { return canCastKtDeclaration(k) }

// IsExpressionKind: node types whose PSI class implements KtExpression (declarations included).
func IsExpressionKind(k syntax.Kind) bool { return canCastKtExpression(k) }

// IsTypeElementKind is KtTokenSets.TYPE_ELEMENT_TYPES.
func IsTypeElementKind(k syntax.Kind) bool {
	switch k {
	case syntax.USER_TYPE, syntax.NULLABLE_TYPE, syntax.FUNCTION_TYPE, syntax.DYNAMIC_TYPE, syntax.INTERSECTION_TYPE, syntax.UNION_TYPE:
		return true
	}
	return false
}

// ------------------------------------------------------------------------------- identifiers

// UnquoteIdentifier is KtPsiUtil.unquoteIdentifier.
func UnquoteIdentifier(quoted string) string {
	if !containsBacktick(quoted) {
		return quoted
	}
	if len(quoted) >= 2 && quoted[0] == '`' && quoted[len(quoted)-1] == '`' {
		return quoted[1 : len(quoted)-1]
	}
	return quoted
}

// UnquoteIdentifierOrFieldReference is KtPsiUtil.unquoteIdentifierOrFieldReference.
func UnquoteIdentifierOrFieldReference(quoted string) string {
	if !containsBacktick(quoted) {
		return quoted
	}
	if len(quoted) > 0 && quoted[0] == '$' {
		return UnquoteIdentifier(quoted[1:])
	}
	return UnquoteIdentifier(quoted)
}

func containsBacktick(s string) bool { return strings.IndexByte(s, '`') >= 0 }

// KtElement is a generic PSI element: any node that is not a token.
type KtElement syntax.NodeID

func AsKtElement(t *syntax.Tree, n syntax.NodeID) (KtElement, bool) {
	return KtElement(n), !t.Kind(n).IsToken()
}

func (x KtElement) Node() syntax.NodeID { return syntax.NodeID(x) }

// ------------------------------------------------------------------------------- labels, annotations

// TargetLabel is KtExpressionWithLabel.getTargetLabel() for any labeled element.
func TargetLabel(t *syntax.Tree, n syntax.NodeID) (KtSimpleNameExpression, bool) {
	q, ok := child(t, n, syntax.LABEL_QUALIFIER)
	if !ok {
		return 0, false
	}
	return childOf[KtSimpleNameExpression](t, q, syntax.LABEL)
}

func targetLabel(t *syntax.Tree, n syntax.NodeID) (KtSimpleNameExpression, bool) {
	return TargetLabel(t, n)
}

// LabelName is KtExpressionWithLabel.getLabelName().
func LabelName(t *syntax.Tree, n syntax.NodeID) (string, bool) {
	l, ok := TargetLabel(t, n)
	if !ok {
		return "", false
	}
	return l.ReferencedName(t), true
}

func labelName(t *syntax.Tree, n syntax.NodeID) (string, bool) { return LabelName(t, n) }

// annotationEntriesOf: ANNOTATION_ENTRY children and the entries of ANNOTATION (`@[A B]`)
// children, in source order.
func annotationEntriesOf(t *syntax.Tree, n syntax.NodeID) Seq[KtAnnotationEntry] {
	c, e := childrenRange(t, n)
	return Seq[KtAnnotationEntry]{t: t, next: c, end: e, kind: syntax.ANNOTATION_ENTRY, descend: syntax.ANNOTATION}
}

// typeReferenceAfterColon is typeRefHelpers.getTypeReference: the first TYPE_REFERENCE sibling
// after the first `:`.
func typeReferenceAfterColon(t *syntax.Tree, n syntax.NodeID) (KtTypeReference, bool) {
	seenColon := false
	for c, e := childrenRange(t, n); c < e; c = t.SubtreeEnd(c) {
		switch k := t.Kind(c); {
		case !seenColon && k == syntax.COLON:
			seenColon = true
		case seenColon && k == syntax.TYPE_REFERENCE:
			return KtTypeReference(c), true
		}
	}
	return 0, false
}

// isScriptMember: a declaration directly inside a script block.
func isScriptMember(t *syntax.Tree, n syntax.NodeID) bool {
	p, ok := t.ParentOK(n)
	if !ok || t.Kind(p) != syntax.BLOCK {
		return false
	}
	g, ok := t.ParentOK(p)
	return ok && t.Kind(g) == syntax.SCRIPT
}

func isMemberOfObjectExpression(t *syntax.Tree, n syntax.NodeID) bool {
	p, ok := t.ParentOK(n)
	if !ok || t.Kind(p) != syntax.CLASS_BODY {
		return false
	}
	g, ok := t.ParentOK(p)
	if !ok || t.Kind(g) != syntax.OBJECT_DECLARATION {
		return false
	}
	gg, ok := t.ParentOK(g)
	return ok && t.Kind(gg) == syntax.OBJECT_LITERAL
}

// isLegacyContractPresent is isLegacyContractPresentPsiCheck: the first statement of block
// (unwrapped) is a `contract { }` or `kotlin.contracts.contract { }` call.
func isLegacyContractPresent(t *syntax.Tree, block KtBlockExpression) bool {
	first, ok := block.FirstStatement(t)
	if !ok {
		return false
	}
	return first.UnwrapParenthesesLabelsAndAnnotations(t).IsContractDescriptionCallPsiCheck(t)
}

// enclosingElementForLocalDeclaration is KtPsiUtil.getEnclosingElementForLocalDeclaration.
func enclosingElementForLocalDeclaration(t *syntax.Tree, declaration syntax.NodeID, skipParameters bool) (syntax.NodeID, bool) {
	return EnclosingElementForLocalDeclaration(t, declaration, skipParameters)
}

// EnclosingElementForLocalDeclaration is KtPsiUtil.getEnclosingElementForLocalDeclaration(declaration, skipParameters).
func EnclosingElementForLocalDeclaration(t *syntax.Tree, declaration syntax.NodeID, skipParameters bool) (syntax.NodeID, bool) {
	switch k := t.Kind(declaration); {
	case k == syntax.TYPE_PARAMETER && skipParameters:
		// getParentOfType(KtNamedDeclaration)
		cur, ok := t.ParentOK(declaration)
		for ok {
			switch t.Kind(cur) {
			case syntax.CLASS, syntax.OBJECT_DECLARATION, syntax.FUN, syntax.PROPERTY, syntax.TYPEALIAS, syntax.ENUM_ENTRY, syntax.VALUE_PARAMETER:
				goto found
			}
			cur, ok = t.ParentOK(cur)
		}
		return 0, false
	found:
		declaration = cur
	case k == syntax.VALUE_PARAMETER:
		for cur, ok := t.ParentOK(declaration); ok; cur, ok = t.ParentOK(cur) {
			if t.Kind(cur) == syntax.FUNCTION_TYPE {
				return cur, true
			}
		}
		parent, hasParent := t.ParentOK(declaration)
		var grand syntax.NodeID
		hasGrand := false
		if hasParent {
			grand, hasGrand = t.ParentOK(parent)
		}
		if KtParameter(declaration).HasValOrVar(t) && hasGrand && t.Kind(grand) == syntax.PRIMARY_CONSTRUCTOR {
			class, ok := KtPrimaryConstructor(grand).ContainingClassOrObject(t)
			if !ok {
				return 0, false
			}
			return EnclosingElementForLocalDeclaration(t, syntax.NodeID(class), skipParameters)
		} else if skipParameters && hasParent && t.Kind(parent) != syntax.FOR && hasGrand && t.Kind(grand) == syntax.FUN {
			declaration = grand
		}
	}
	if t.Kind(declaration) == syntax.KT_FILE {
		return declaration, true
	}
	isNonLocalCallable := false
	switch t.Kind(declaration) {
	case syntax.PROPERTY:
		isNonLocalCallable = !KtProperty(declaration).IsLocal(t)
	case syntax.FUN:
		isNonLocalCallable = !KtNamedFunction(declaration).IsLocal(t)
	}
	for cur, ok := t.ParentOK(declaration); ok; {
		ck := t.Kind(cur)
		if ck == syntax.KT_FILE {
			return 0, false
		}
		parent, hasParent := t.ParentOK(cur)
		pk := syntax.Kind(syntax.LAST) // none
		if hasParent {
			pk = t.Kind(parent)
		}
		if pk == syntax.SCRIPT {
			return 0, false
		}
		if ck == syntax.CLASS_INITIALIZER || ck == syntax.SCRIPT_INITIALIZER {
			b, ok := KtAnonymousInitializer(cur).Body(t)
			return syntax.NodeID(b), ok
		}
		if ck == syntax.PROPERTY || ck == syntax.FUN || ck == syntax.FUNCTION_LITERAL {
			switch {
			case pk == syntax.KT_FILE:
				return cur, true
			case pk == syntax.CLASS_BODY && !isMemberOfObjectExpression(t, cur):
				return parent, true
			case pk == syntax.BLOCK:
				if g, ok := t.ParentOK(parent); ok && t.Kind(g) == syntax.SCRIPT {
					return parent, true
				}
			}
		}
		if ck == syntax.VALUE_PARAMETER {
			return cur, true
		}
		if ck == syntax.VALUE_ARGUMENT && !isNonLocalCallable {
			return cur, true
		}
		if ck == syntax.BLOCK && (!isNonLocalCallable || pk != syntax.FUNCTION_LITERAL) {
			return cur, true
		}
		if (ck == syntax.DELEGATED_SUPER_TYPE_ENTRY || ck == syntax.SUPER_TYPE_CALL_ENTRY) && hasParent {
			if g, ok := t.ParentOK(parent); ok {
				switch t.Kind(g) {
				case syntax.CLASS, syntax.OBJECT_DECLARATION, syntax.ENUM_ENTRY:
					if gp, ok := t.ParentOK(g); !ok || t.Kind(gp) != syntax.OBJECT_LITERAL {
						return g, true
					}
				}
			}
		}
		if ck == syntax.CLASS_BODY && pk == syntax.ENUM_ENTRY {
			return cur, true
		}
		cur, ok = parent, hasParent
	}
	return 0, false
}
