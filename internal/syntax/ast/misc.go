package ast

// Hand-written accessors of crates/kestrel_syntax/src/ast/misc.rs (the rest is generated).

import (
	"strings"

	"github.com/agatan/kestrel/internal/syntax"
)

// RootFile is KtFile.root: the file node of a tree.
func RootFile(t *syntax.Tree) (KtFile, bool) {
	if t.Len() == 0 {
		return 0, false
	}
	return AsKtFile(t, syntax.RootNode)
}

// ChildBeforeFirstDeclaration: a child of the given kind before the first declaration
// (findChildBeforeFirstDeclarationInclusiveByType).
func (x KtFile) ChildBeforeFirstDeclaration(t *syntax.Tree, kind syntax.Kind) (syntax.NodeID, bool) {
	for c, e := childrenRange(t, syntax.NodeID(x)); c < e; c = t.SubtreeEnd(c) {
		k := t.Kind(c)
		if k == kind {
			return c, true
		}
		if IsDeclarationKind(k) {
			return 0, false
		}
	}
	return 0, false
}

func (x KtFile) ImportDirectives(t *syntax.Tree) Seq[KtImportDirective] {
	s := childrenOf[KtImportDirective](t, syntax.NodeID(x), syntax.IMPORT_DIRECTIVE)
	s.descend = syntax.IMPORT_LIST
	return s
}

func (x KtScript) Declarations(t *syntax.Tree) Seq[KtDeclaration] {
	b, ok := x.BlockExpression(t)
	if !ok {
		return Seq[KtDeclaration]{}
	}
	return childrenCast[KtDeclaration](t, syntax.NodeID(b), canCastKtDeclaration)
}

func (x KtPackageDirective) PackageNames(t *syntax.Tree) []KtSimpleNameExpression {
	e, ok := x.PackageNameExpression(t)
	if !ok {
		return nil
	}
	return collectQualifiedNames(t, syntax.NodeID(e), nil)
}

func collectQualifiedNames(t *syntax.Tree, n syntax.NodeID, out []KtSimpleNameExpression) []KtSimpleNameExpression {
	switch t.Kind(n) {
	case syntax.DOT_QUALIFIED_EXPRESSION:
		q := KtQualifiedExpression(n)
		if r, ok := q.ReceiverExpression(t); ok {
			out = collectQualifiedNames(t, syntax.NodeID(r), out)
		}
		if s, ok := q.SelectorExpression(t); ok {
			out = collectQualifiedNames(t, syntax.NodeID(s), out)
		}
	case syntax.REFERENCE_EXPRESSION:
		out = append(out, KtSimpleNameExpression(n))
	}
	return out
}

func (x KtPackageDirective) QualifiedName(t *syntax.Tree) string {
	var b strings.Builder
	for i, n := range x.PackageNames(t) {
		if i > 0 {
			b.WriteByte('.')
		}
		b.WriteString(n.ReferencedName(t))
	}
	return b.String()
}

func (x KtImportDirective) AliasName(t *syntax.Tree) (string, bool) {
	a, ok := x.Alias(t)
	if !ok {
		return "", false
	}
	return a.Name(t)
}

// ImportedFqNameSegments is getImportedFqName(): false when the reference is not a chain of
// simple names.
func (x KtImportDirective) ImportedFqNameSegments(t *syntax.Tree) ([]string, bool) {
	r, ok := x.ImportedReference(t)
	if !ok {
		return nil, false
	}
	return fqNameSegments(t, syntax.NodeID(r), nil)
}

func fqNameSegments(t *syntax.Tree, n syntax.NodeID, out []string) ([]string, bool) {
	switch t.Kind(n) {
	case syntax.DOT_QUALIFIED_EXPRESSION:
		q := KtQualifiedExpression(n)
		r, ok := q.ReceiverExpression(t)
		if !ok {
			return nil, false
		}
		if out, ok = fqNameSegments(t, syntax.NodeID(r), out); !ok {
			return nil, false
		}
		s, ok := q.SelectorExpression(t)
		if !ok {
			return nil, false
		}
		return fqNameSegments(t, syntax.NodeID(s), out)
	case syntax.REFERENCE_EXPRESSION:
		return append(out, KtSimpleNameExpression(n).ReferencedName(t)), true
	}
	return nil, false
}

func (x KtModifierList) ModifierKeywords(t *syntax.Tree) Seq[syntax.NodeID] {
	return childrenCast[syntax.NodeID](t, syntax.NodeID(x), syntax.Kind.IsModifierKeyword)
}

func (x KtAnnotationEntry) TypeArgumentList(t *syntax.Tree) (KtTypeArgumentList, bool) {
	u, ok := x.userType(t)
	if !ok {
		return 0, false
	}
	return u.TypeArgumentList(t)
}

// userType is `type_reference?.type_element?` when it is a KtUserType.
func (x KtAnnotationEntry) userType(t *syntax.Tree) (KtUserType, bool) {
	r, ok := x.TypeReference(t)
	if !ok {
		return 0, false
	}
	return r.userType(t)
}

func (x KtAnnotationEntry) UseSiteTarget(t *syntax.Tree) (KtAnnotationUseSiteTarget, bool) {
	if target, ok := child(t, syntax.NodeID(x), syntax.ANNOTATION_TARGET); ok {
		return KtAnnotationUseSiteTarget(target), true
	}
	parent, ok := t.ParentOK(syntax.NodeID(x))
	if ok && t.Kind(parent) == syntax.ANNOTATION {
		return KtAnnotation(parent).UseSiteTarget(t)
	}
	return 0, false
}

func (x KtAnnotationEntry) ShortName(t *syntax.Tree) (string, bool) {
	u, ok := x.userType(t)
	if !ok {
		return "", false
	}
	return u.ReferencedName(t)
}

// AnnotationUseSiteTarget is org.jetbrains.kotlin.descriptors.annotations.AnnotationUseSiteTarget.
type AnnotationUseSiteTarget uint8

const (
	UseSiteAll AnnotationUseSiteTarget = iota
	UseSiteField
	UseSiteFile
	UseSiteProperty
	UseSitePropertyGetter
	UseSitePropertySetter
	UseSiteReceiver
	UseSiteConstructorParameter
	UseSiteSetterParameter
	UseSitePropertyDelegateField
)

// String is the Rust variant name.
func (u AnnotationUseSiteTarget) String() string {
	return [...]string{"All", "Field", "File", "Property", "PropertyGetter", "PropertySetter", "Receiver",
		"ConstructorParameter", "SetterParameter", "PropertyDelegateField"}[u]
}

// AnnotationUseSiteTarget is getAnnotationUseSiteTarget(); false for an unknown target token
// (PSI throws).
func (x KtAnnotationUseSiteTarget) AnnotationUseSiteTarget(t *syntax.Tree) (AnnotationUseSiteTarget, bool) {
	first, ok := firstChildNode(t, syntax.NodeID(x))
	if !ok {
		return 0, false
	}
	switch t.Kind(first) {
	case syntax.ALL_KEYWORD:
		return UseSiteAll, true
	case syntax.FIELD_KEYWORD:
		return UseSiteField, true
	case syntax.FILE_KEYWORD:
		return UseSiteFile, true
	case syntax.PROPERTY_KEYWORD:
		return UseSiteProperty, true
	case syntax.GET_KEYWORD:
		return UseSitePropertyGetter, true
	case syntax.SET_KEYWORD:
		return UseSitePropertySetter, true
	case syntax.RECEIVER_KEYWORD:
		return UseSiteReceiver, true
	case syntax.PARAM_KEYWORD:
		return UseSiteConstructorParameter, true
	case syntax.SETPARAM_KEYWORD:
		return UseSiteSetterParameter, true
	case syntax.DELEGATE_KEYWORD:
		return UseSitePropertyDelegateField, true
	}
	return 0, false
}

func (x KtValueArgument) LambdaExpression(t *syntax.Tree) (KtLambdaExpression, bool) {
	e, ok := x.ArgumentExpression(t)
	if !ok {
		return 0, false
	}
	return AsKtLambdaExpression(t, syntax.NodeID(e.UnwrapParenthesesLabelsAndAnnotations(t)))
}

// Variance is org.jetbrains.kotlin.types.Variance.
type Variance uint8

const (
	Invariant Variance = iota
	InVariance
	OutVariance
)

// String is the Rust variant name.
func (v Variance) String() string { return [...]string{"Invariant", "In", "Out"}[v] }

func (x KtTypeParameter) Variance(t *syntax.Tree) Variance {
	m, ok := x.ModifierList(t)
	switch {
	case ok && m.HasModifier(t, syntax.OUT_KEYWORD):
		return OutVariance
	case ok && m.HasModifier(t, syntax.IN_KEYWORD):
		return InVariance
	}
	return Invariant
}

func (x KtTypeConstraint) AnnotationEntries(t *syntax.Tree) []KtAnnotationEntry {
	out := annotationEntriesOf(t, syntax.NodeID(x)).Collect(nil)
	if m, ok := child(t, syntax.NodeID(x), syntax.MODIFIER_LIST); ok {
		out = KtModifierList(m).AnnotationEntries(t).Collect(out)
	}
	return out
}

func (x KtSuperTypeListEntry) TypeReference(t *syntax.Tree) (KtTypeReference, bool) {
	if t.Kind(syntax.NodeID(x)) == syntax.SUPER_TYPE_CALL_ENTRY {
		return KtSuperTypeCallEntry(x).TypeReference(t)
	}
	return childOf[KtTypeReference](t, syntax.NodeID(x), syntax.TYPE_REFERENCE)
}

func (x KtConstructorCalleeExpression) ConstructorReferenceExpression(t *syntax.Tree) (KtSimpleNameExpression, bool) {
	r, ok := x.TypeReference(t)
	if !ok {
		return 0, false
	}
	u, ok := r.userType(t)
	if !ok {
		return 0, false
	}
	return u.ReferenceExpression(t)
}

func (x KtContextReceiver) TargetLabel(t *syntax.Tree) (KtSimpleNameExpression, bool) {
	q, ok := child(t, syntax.NodeID(x), syntax.LABEL_QUALIFIER)
	if !ok {
		return 0, false
	}
	return childOf[KtSimpleNameExpression](t, q, syntax.LABEL)
}

func (x KtContextReceiver) Name(t *syntax.Tree) (string, bool) {
	if n, ok := x.LabelName(t); ok {
		return n, true
	}
	r, ok := x.TypeReference(t)
	if !ok {
		return "", false
	}
	return r.NameForReceiverLabel(t)
}

// Trait functions of KtModifierListOwner without a generated body.

var visibilityModifiers = [...]syntax.Kind{syntax.PRIVATE_KEYWORD, syntax.PUBLIC_KEYWORD, syntax.PROTECTED_KEYWORD, syntax.INTERNAL_KEYWORD}
var modalityModifiers = [...]syntax.Kind{syntax.FINAL_KEYWORD, syntax.SEALED_KEYWORD, syntax.ABSTRACT_KEYWORD, syntax.OPEN_KEYWORD}

func firstModifier(t *syntax.Tree, n syntax.NodeID, kinds []syntax.Kind) (syntax.Kind, bool) {
	m, ok := child(t, n, syntax.MODIFIER_LIST)
	if !ok {
		return 0, false
	}
	for _, k := range kinds {
		if KtModifierList(m).HasModifier(t, k) {
			return k, true
		}
	}
	return 0, false
}

// modifierListOwnerVisibilityModifierType is KtModifierListOwner.visibilityModifierType().
func modifierListOwnerVisibilityModifierType(t *syntax.Tree, n syntax.NodeID) (syntax.Kind, bool) {
	return firstModifier(t, n, visibilityModifiers[:])
}

// modifierListOwnerModalityModifierType is KtDeclaration.modalityModifierType().
func modifierListOwnerModalityModifierType(t *syntax.Tree, n syntax.NodeID) (syntax.Kind, bool) {
	return firstModifier(t, n, modalityModifiers[:])
}
