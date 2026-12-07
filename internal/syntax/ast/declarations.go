package ast

// Hand-written accessors of crates/kestrel_syntax/src/ast/declarations.rs (the rest is generated).

import "github.com/agatan/kestrel/internal/syntax"

// KtDeclarationOrCompanionBlock is an element of KtClassBody.declarationsAndCompanionBlocks:
// a declaration or a companion block.
type KtDeclarationOrCompanionBlock syntax.NodeID

func (x KtDeclarationOrCompanionBlock) Node() syntax.NodeID { return syntax.NodeID(x) }

// Declaration is the declaration, when x is not a companion block.
func (x KtDeclarationOrCompanionBlock) Declaration(t *syntax.Tree) (KtDeclaration, bool) {
	return AsKtDeclaration(t, syntax.NodeID(x))
}

// CompanionBlock is the companion block, when x is one.
func (x KtDeclarationOrCompanionBlock) CompanionBlock(t *syntax.Tree) (KtCompanionBlock, bool) {
	return AsKtCompanionBlock(t, syntax.NodeID(x))
}

func canCastDeclarationOrCompanionBlock(k syntax.Kind) bool {
	return k == syntax.COMPANION_BLOCK || IsDeclarationKind(k)
}

func (x KtDeclaration) Name(t *syntax.Tree) (string, bool) {
	if t.Kind(syntax.NodeID(x)) == syntax.OBJECT_DECLARATION {
		return KtObjectDeclaration(x).Name(t)
	}
	i, ok := x.NameIdentifier(t)
	if !ok {
		return "", false
	}
	return UnquoteIdentifier(t.Str(i)), true
}

func (x KtDeclaration) ContainingClassOrObject(t *syntax.Tree) (KtClassOrObject, bool) {
	n := syntax.NodeID(x)
	if t.Kind(n) == syntax.DESTRUCTURING_DECLARATION_ENTRY {
		d, ok := KtDestructuringDeclarationEntry(n).DestructuringDeclaration(t)
		if !ok {
			return 0, false
		}
		return KtDeclaration(d).ContainingClassOrObject(t)
	}
	parent, ok := t.ParentOK(n)
	if !ok {
		return 0, false
	}
	switch t.Kind(parent) {
	case syntax.CLASS_BODY:
		return KtClassBody(parent).ContainingClassOrObject(t)
	case syntax.CLASS, syntax.OBJECT_DECLARATION, syntax.ENUM_ENTRY:
		return KtClassOrObject(parent), true
	case syntax.VALUE_PARAMETER_LIST:
		pc, ok := t.ParentOK(parent)
		if !ok || t.Kind(pc) != syntax.PRIMARY_CONSTRUCTOR {
			return 0, false
		}
		return KtPrimaryConstructor(pc).ContainingClassOrObject(t)
	}
	return 0, false
}

func (x KtDeclaration) IsLocal(t *syntax.Tree) bool {
	_, ok := EnclosingElementForLocalDeclaration(t, syntax.NodeID(x), true)
	return ok
}

func (x KtClassOrObject) SuperTypeListEntries(t *syntax.Tree) Seq[KtSuperTypeListEntry] {
	if t.Kind(syntax.NodeID(x)) == syntax.ENUM_ENTRY {
		l, ok := KtEnumEntry(x).InitializerList(t)
		if !ok {
			return Seq[KtSuperTypeListEntry]{}
		}
		return l.Initializers(t)
	}
	l, ok := x.SuperTypeList(t)
	if !ok {
		return Seq[KtSuperTypeListEntry]{}
	}
	return l.Entries(t)
}

func (x KtClassOrObject) HasSecondaryConstructors(t *syntax.Tree) bool {
	b, ok := x.Body(t)
	if !ok {
		return false
	}
	_, ok = b.SecondaryConstructors(t).First()
	return ok
}

func (x KtObjectDeclaration) Name(t *syntax.Tree) (string, bool) {
	if i, ok := child(t, syntax.NodeID(x), syntax.IDENTIFIER); ok {
		return UnquoteIdentifier(t.Str(i)), true
	}
	if x.IsCompanion(t) && !KtClassOrObject(x).IsTopLevel(t) {
		return "Companion", true
	}
	return "", false
}

func (x KtClassBody) DeclarationsAndCompanionBlocks(t *syntax.Tree) Seq[KtDeclarationOrCompanionBlock] {
	return childrenCast[KtDeclarationOrCompanionBlock](t, syntax.NodeID(x), canCastDeclarationOrCompanionBlock)
}

func isCompanionObject(t *syntax.Tree, n syntax.NodeID) bool {
	return KtObjectDeclaration(n).IsCompanion(t)
}

func (x KtClassBody) AllCompanionObjects(t *syntax.Tree) Seq[KtObjectDeclaration] {
	s := childrenOf[KtObjectDeclaration](t, syntax.NodeID(x), syntax.OBJECT_DECLARATION)
	s.keep = isCompanionObject
	return s
}

func (x KtConstructorDelegationCall) IsImplicit(t *syntax.Tree) bool {
	c, ok := x.CalleeExpression(t)
	if !ok {
		return false
	}
	_, has := firstChild(t, syntax.NodeID(c))
	return !has
}

func (x KtNamedFunction) ReceiverTypeReference(t *syntax.Tree) (KtTypeReference, bool) {
	for c, e := childrenRange(t, syntax.NodeID(x)); c < e; c = t.SubtreeEnd(c) {
		switch t.Kind(c) {
		case syntax.LPAR, syntax.COLON, syntax.VALUE_PARAMETER_LIST:
			return 0, false
		case syntax.TYPE_REFERENCE:
			return KtTypeReference(c), true
		}
	}
	return 0, false
}

func (x KtNamedFunction) IsLocal(t *syntax.Tree) bool {
	p, ok := t.ParentOK(syntax.NodeID(x))
	if !ok {
		return false
	}
	k := t.Kind(p)
	return k != syntax.KT_FILE && k != syntax.CLASS_BODY && !isScriptMember(t, syntax.NodeID(x))
}

func (x KtNamedFunction) IsAnonymous(t *syntax.Tree) bool {
	_, named := x.NameIdentifier(t)
	return !named && x.IsLocal(t)
}

func (x KtProperty) IsMember(t *syntax.Tree) bool {
	p, ok := t.ParentOK(syntax.NodeID(x))
	return (ok && t.Kind(p) == syntax.CLASS_BODY) || isScriptMember(t, syntax.NodeID(x))
}

func (x KtProperty) IsLocal(t *syntax.Tree) bool { return !x.IsTopLevel(t) && !x.IsMember(t) }

func (x KtProperty) ReceiverTypeReference(t *syntax.Tree) (KtTypeReference, bool) {
	for c, e := childrenRange(t, syntax.NodeID(x)); c < e; c = t.SubtreeEnd(c) {
		switch t.Kind(c) {
		case syntax.COLON:
			return 0, false
		case syntax.TYPE_REFERENCE:
			return KtTypeReference(c), true
		}
	}
	return 0, false
}

func (x KtParameter) Owner(t *syntax.Tree) (syntax.NodeID, bool) {
	list, ok := t.ParentOK(syntax.NodeID(x))
	if !ok {
		return 0, false
	}
	if t.Kind(list) == syntax.VALUE_PARAMETER_LIST {
		return t.ParentOK(list)
	}
	return list, true
}

func (x KtDestructuringDeclaration) Entries(t *syntax.Tree) Seq[KtDestructuringDeclarationEntry] {
	s := childrenOf[KtDestructuringDeclarationEntry](t, syntax.NodeID(x), syntax.DESTRUCTURING_DECLARATION_ENTRY)
	s.descend = syntax.ERROR_ELEMENT
	return s
}

func (x KtDestructuringDeclaration) IsFullForm(t *syntax.Tree) bool {
	e, ok := x.Entries(t).First()
	if !ok {
		return false
	}
	_, ok = e.OwnValOrVarKeyword(t)
	return ok
}

func (x KtDestructuringDeclaration) HasSquareBrackets(t *syntax.Tree) bool {
	if hasChild(t, syntax.NodeID(x), syntax.LBRACKET) {
		return true
	}
	e, ok := child(t, syntax.NodeID(x), syntax.ERROR_ELEMENT)
	return ok && hasChild(t, e, syntax.LBRACKET)
}

func (x KtDestructuringDeclarationEntry) DestructuringDeclaration(t *syntax.Tree) (KtDestructuringDeclaration, bool) {
	parent, ok := t.ParentOK(syntax.NodeID(x))
	if !ok {
		return 0, false
	}
	if t.Kind(parent) == syntax.ERROR_ELEMENT {
		if parent, ok = t.ParentOK(parent); !ok {
			return 0, false
		}
	}
	return AsKtDestructuringDeclaration(t, parent)
}

func (x KtDestructuringDeclarationEntry) IsVar(t *syntax.Tree) bool {
	if hasChild(t, syntax.NodeID(x), syntax.VAR_KEYWORD) {
		return true
	}
	d, ok := x.DestructuringDeclaration(t)
	return ok && d.IsVar(t)
}

func isReferenceExpression(k syntax.Kind) bool { return k == syntax.REFERENCE_EXPRESSION }

func (x KtDestructuringDeclarationEntry) Initializer(t *syntax.Tree) (KtSimpleNameExpression, bool) {
	eq, ok := child(t, syntax.NodeID(x), syntax.EQ)
	if !ok {
		return 0, false
	}
	return nextSiblingCast[KtSimpleNameExpression](t, eq, isReferenceExpression)
}
