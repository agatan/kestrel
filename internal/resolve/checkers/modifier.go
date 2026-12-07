package checkers

// Ports of crates/kestrel_resolve/src/checkers/{declaration/modifier, types/modifiers} (kotlinc
// 2.4.21 FirModifierChecker, FirModifierCheckerUtils, FirSuspendModifierChecker,
// FirStarProjectionModifierChecker, FirInOutProjectionModifierChecker).

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

type modifierCompatibility uint8

const (
	compatCompatible modifierCompatibility = iota
	compatRedundant
	compatReverseRedundant
	compatRepeated
	compatIncompatible
	compatCompatibleForClassesOnly
)

func inGroup(group []syntax.Kind, a, b syntax.Kind) bool {
	return a != b && slices.Contains(group, a) && slices.Contains(group, b)
}

// modifierCompatibilityOf is compatibility(first, second).
func modifierCompatibilityOf(first, second syntax.Kind) modifierCompatibility {
	if first == second {
		return compatRepeated
	}
	g := func(ks ...syntax.Kind) bool { return inGroup(ks, first, second) }
	switch {
	case g(syntax.EXPECT_KEYWORD, syntax.ACTUAL_KEYWORD), g(syntax.SEALED_KEYWORD, syntax.INNER_KEYWORD), g(syntax.CROSSINLINE_KEYWORD, syntax.NOINLINE_KEYWORD):
		return compatIncompatible
	case g(syntax.PRIVATE_KEYWORD, syntax.ABSTRACT_KEYWORD), g(syntax.PRIVATE_KEYWORD, syntax.OPEN_KEYWORD):
		return compatCompatibleForClassesOnly
	case g(syntax.PRIVATE_KEYWORD, syntax.OVERRIDE_KEYWORD):
		return compatIncompatible
	case g(syntax.CONST_KEYWORD, syntax.OVERRIDE_KEYWORD), g(syntax.CONST_KEYWORD, syntax.OPEN_KEYWORD), g(syntax.CONST_KEYWORD, syntax.ABSTRACT_KEYWORD):
		return compatIncompatible
	}
	switch {
	case first == syntax.SEALED_KEYWORD && second == syntax.ABSTRACT_KEYWORD:
		return compatRedundant
	case first == syntax.ABSTRACT_KEYWORD && second == syntax.SEALED_KEYWORD:
		return compatReverseRedundant
	case first == syntax.ABSTRACT_KEYWORD && second == syntax.OPEN_KEYWORD:
		return compatRedundant
	case first == syntax.OPEN_KEYWORD && second == syntax.ABSTRACT_KEYWORD:
		return compatReverseRedundant
	}
	if g(syntax.DATA_KEYWORD, syntax.OBJECT_KEYWORD, syntax.EXPECT_KEYWORD) || g(syntax.INLINE_KEYWORD, syntax.VALUE_KEYWORD) {
		return compatIncompatible
	}
	for _, other := range []syntax.Kind{syntax.VALUE_KEYWORD, syntax.INLINE_KEYWORD, syntax.SEALED_KEYWORD, syntax.ABSTRACT_KEYWORD, syntax.INNER_KEYWORD, syntax.OPEN_KEYWORD} {
		if g(syntax.DATA_KEYWORD, other) {
			return compatIncompatible
		}
	}
	if g(syntax.ABSTRACT_KEYWORD, syntax.OPEN_KEYWORD, syntax.FINAL_KEYWORD, syntax.SEALED_KEYWORD) ||
		g(syntax.PRIVATE_KEYWORD, syntax.PROTECTED_KEYWORD, syntax.PUBLIC_KEYWORD, syntax.INTERNAL_KEYWORD) ||
		g(syntax.IN_KEYWORD, syntax.OUT_KEYWORD) {
		return compatIncompatible
	}
	return compatCompatible
}

var defaultVisibilityTargets = []kotlinTarget{tClassOnly, tObject, tInterface, tEnumClass, tAnnotationClass, tMemberFunction,
	tCompanionMemberFunction, tCompanionExtensionFunction, tTopLevelFunction, tPropertyGetter, tPropertySetter, tMemberProperty,
	tCompanionMemberProperty, tCompanionExtensionProperty, tTopLevelProperty, tConstructor, tTypealias}

// possibleTarget is possibleTargetPredicateMap[token]?.isAllowed(target) (false: no entry).
func possibleTarget(ctx *Context, token syntax.Kind, target kotlinTarget) (bool, bool) {
	in := func(ts ...kotlinTarget) bool { return slices.Contains(ts, target) }
	switch token {
	case syntax.ENUM_KEYWORD:
		return in(tEnumClass), true
	case syntax.ABSTRACT_KEYWORD, syntax.OPEN_KEYWORD:
		return in(tClassOnly, tLocalClass, tInterface, tMemberProperty, tMemberFunction), true
	case syntax.FINAL_KEYWORD:
		return in(tClassOnly, tLocalClass, tEnumClass, tObject, tMemberProperty, tMemberFunction), true
	case syntax.SEALED_KEYWORD:
		return in(tClassOnly, tInterface), true
	case syntax.INNER_KEYWORD:
		return in(tClassOnly), true
	case syntax.OVERRIDE_KEYWORD:
		return in(tMemberProperty, tMemberFunction), true
	case syntax.PRIVATE_KEYWORD, syntax.PUBLIC_KEYWORD, syntax.INTERNAL_KEYWORD:
		return slices.Contains(defaultVisibilityTargets, target), true
	case syntax.PROTECTED_KEYWORD:
		return in(tClassOnly, tObject, tInterface, tEnumClass, tAnnotationClass, tMemberFunction, tCompanionMemberFunction, tPropertyGetter,
			tPropertySetter, tMemberProperty, tCompanionMemberProperty, tConstructor, tTypealias), true
	case syntax.IN_KEYWORD, syntax.OUT_KEYWORD:
		return in(tTypeParameter, tTypeProjection), true
	case syntax.REIFIED_KEYWORD:
		return in(tTypeParameter), true
	case syntax.VARARG_KEYWORD:
		return in(tValueParameter, tPropertyParameter), true
	case syntax.COMPANION_KEYWORD:
		return in(tObject, tCompanionExtensionProperty, tCompanionExtensionFunction), true
	case syntax.LATEINIT_KEYWORD:
		return in(tMemberProperty, tCompanionMemberProperty, tCompanionExtensionProperty, tTopLevelProperty, tLocalVariable), true
	case syntax.DATA_KEYWORD:
		return in(tClassOnly, tLocalClass, tStandaloneObject), true
	case syntax.INLINE_KEYWORD:
		return in(tFunction, tMemberPropertyWithDelegate, tMemberPropertyWithoutFieldOrDelegate, tTopLevelProperty, tCompanionExtensionProperty,
			tPropertyGetter, tPropertySetter, tClassOnly) ||
			(!supports(ctx, FeatureForbidInlineEnumEntries) && target == tEnumEntry) ||
			(!supports(ctx, FeatureProhibitInlineModifierOnPrimaryConstructorParameters) && target == tPropertyParameter), true
	case syntax.NOINLINE_KEYWORD, syntax.CROSSINLINE_KEYWORD:
		return in(tValueParameter), true
	case syntax.TAILREC_KEYWORD, syntax.OPERATOR_KEYWORD, syntax.INFIX_KEYWORD:
		return in(tFunction), true
	case syntax.SUSPEND_KEYWORD:
		return in(tMemberFunction, tCompanionMemberFunction, tCompanionExtensionFunction, tTopLevelFunction, tLocalFunction, tAnonymousFunction), true
	case syntax.EXTERNAL_KEYWORD:
		return in(tFunction, tMemberPropertyWithBackingField, tMemberPropertyWithDelegate, tMemberPropertyWithoutFieldOrDelegate, tTopLevelProperty,
			tCompanionExtensionProperty, tPropertyGetter, tPropertySetter, tClass) ||
			(!supports(ctx, FeatureForbidExternalEnumEntriesAndPrimaryConstructorProperties) && in(tEnumEntry, tPropertyParameter)), true
	case syntax.ANNOTATION_KEYWORD:
		return in(tAnnotationClass), true
	case syntax.CONST_KEYWORD:
		return in(tMemberProperty, tCompanionMemberProperty, tCompanionExtensionProperty, tTopLevelProperty), true
	case syntax.EXPECT_KEYWORD:
		return in(tTopLevelFunction, tCompanionExtensionFunction, tTopLevelProperty, tCompanionExtensionProperty, tClassOnly, tObject, tInterface,
			tEnumClass, tAnnotationClass), true
	case syntax.ACTUAL_KEYWORD:
		return in(tTopLevelFunction, tCompanionExtensionFunction, tMemberFunction, tCompanionMemberFunction, tTopLevelProperty, tMemberProperty,
			tCompanionMemberProperty, tCompanionExtensionProperty, tConstructor, tClassOnly, tObject, tInterface, tEnumClass, tAnnotationClass, tTypealias), true
	case syntax.FUN_KEYWORD:
		return in(tInterface), true
	case syntax.VALUE_KEYWORD:
		return in(tClassOnly) || (supports(ctx, FeatureFullValueClasses) && target == tStandaloneObject), true
	case syntax.ERROR_KEYWORD:
		return in(tClassOnly, tObject), true
	}
	return false, false
}

// deprecatedTarget is deprecatedTargetPredicateMap[token]?.isAllowed(target) == true.
func deprecatedTarget(ctx *Context, token syntax.Kind, target kotlinTarget) bool {
	switch token {
	case syntax.INLINE_KEYWORD:
		return !supports(ctx, FeatureForbidInlineEnumEntries) && target == tEnumEntry
	case syntax.EXTERNAL_KEYWORD:
		return !supports(ctx, FeatureForbidExternalEnumEntriesAndPrimaryConstructorProperties) && (target == tEnumEntry || target == tPropertyParameter)
	}
	return false
}

// possibleParent is possibleParentTargetPredicateMap[token]?.isAllowed(parent) (false: no entry).
func possibleParent(ctx *Context, token syntax.Kind, parent kotlinTarget) (bool, bool) {
	in := func(ts ...kotlinTarget) bool { return slices.Contains(ts, parent) }
	switch token {
	case syntax.INNER_KEYWORD:
		return in(tClassOnly, tLocalClass, tEnumClass, tEnumEntry), true
	case syntax.OVERRIDE_KEYWORD:
		return in(tClassOnly, tLocalClass, tObject, tObjectLiteral, tInterface, tEnumClass, tEnumEntry), true
	case syntax.PROTECTED_KEYWORD:
		return in(tClassOnly, tLocalClass, tEnumClass, tCompanionObject), true
	case syntax.INTERNAL_KEYWORD:
		return in(tClassOnly, tLocalClass, tObject, tObjectLiteral, tEnumClass, tEnumEntry, tInterface, tFile), true
	case syntax.PRIVATE_KEYWORD:
		return in(tClassOnly, tLocalClass, tObject, tObjectLiteral, tInterface, tEnumClass, tEnumEntry, tFile), true
	case syntax.COMPANION_KEYWORD:
		return in(tClassOnly, tInterface, tEnumClass, tAnnotationClass) || (supports(ctx, FeatureCompanionBlocksAndExtensions) && parent == tFile), true
	case syntax.FINAL_KEYWORD:
		return in(tClassOnly, tLocalClass, tObject, tObjectLiteral, tEnumClass, tEnumEntry, tAnnotationClass, tFile), true
	case syntax.VARARG_KEYWORD:
		return in(tConstructor, tFunction, tClass), true
	}
	return false, false
}

type modifierNode struct {
	token syntax.Kind
	node  syntax.NodeID
	text  string
}

func (m *modifierNode) source() hir.Source { return sema.RealSource(sema.Src(m.node)) }

type modifierOwner uint8

const (
	ownerOther modifierOwner = iota
	ownerRegularClass
	ownerAnonymousObject
)

// modifiersOf is source.getModifierList().modifiers.
func modifiersOf(tree *syntax.Tree, list syntax.NodeID) []modifierNode {
	var out []modifierNode
	for c, ok := tree.FirstChild(list); ok; c, ok = tree.NextSibling(c) {
		k := tree.Kind(c)
		if k.IsSoftKeyword() || k == syntax.IN_KEYWORD || k == syntax.FUN_KEYWORD {
			out = append(out, modifierNode{k, c, tree.Str(c)})
		}
	}
	return out
}

func modifierListOf(ctx *Context, source hir.Source) (syntax.NodeID, bool) {
	if source.Src.IsNone() || !source.IsReal() || ctx.Tree == nil {
		return 0, false
	}
	return firstChildNode(ctx.Tree, syntax.NodeID(source.Src), func(k syntax.Kind) bool { return k == syntax.MODIFIER_LIST })
}

// modifierChecker is FirModifierChecker.
func modifierChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if p, ok := d.Decl.Kind.(*hir.ValueParameterDecl); ok && p.Kind == hir.ParamContextParameter {
		return
	}
	list, ok := modifierListOf(ctx, d.Decl.Source)
	if !ok {
		return
	}
	modifiers := modifiersOf(ctx.Tree, list)
	if len(modifiers) == 0 {
		return
	}
	n := len(ctx.ContainingDeclarations)
	var propertyWithoutField *Containing
	if _, ok := d.Decl.Kind.(*hir.BackingFieldDecl); ok && n > 0 {
		property := &ctx.ContainingDeclarations[n-1]
		if p, ok := property.Decl.Kind.(*hir.PropertyDecl); ok && property.Symbol.Kind == resolver.DeclCallable {
			if status, ok := property.Symbol.Callable.Data().Status.Get(); ok && !propertyHasBackingField(ctx, property.Arena, p, property.Symbol.Callable, status) {
				propertyWithoutField = property
			}
		}
	}
	var actual []kotlinTarget
	if propertyWithoutField != nil {
		var owner *hir.Decl
		if n >= 2 {
			owner = ctx.ContainingDeclarations[n-2].Decl
		}
		actual = actualTargetList(ctx, propertyWithoutField.Arena, propertyWithoutField.Decl, declPositionOf(ctx.R, owner, propertyWithoutField.Symbol)).defaultTargets
	} else {
		var owner *hir.Decl
		if n > 0 {
			owner = ctx.ContainingDeclarations[n-1].Decl
		}
		actual = actualTargetList(ctx, d.Arena, d.Decl, declPositionOf(ctx.R, owner, d.Symbol)).defaultTargets
	}
	owner := ownerOther
	if k, ok := d.Decl.Kind.(*hir.ClassDecl); ok {
		owner = ownerRegularClass
		if k.IsAnonymousObject {
			owner = ownerAnonymousObject
		}
	}
	checkModifiers(ctx, modifiers, actual, owner, closestModifierParent(ctx), r)
}

// packageModifierChecker is FirModifierChecker on the file.
func packageModifierChecker(ctx *Context, r *Reporter) {
	list, ok := modifierListOf(ctx, ctx.File.PackageSource)
	if !ok {
		return
	}
	checkModifiers(ctx, modifiersOf(ctx.Tree, list), fileTargetList, ownerOther, nil, r)
}

func checkModifiers(ctx *Context, modifiers []modifierNode, actual []kotlinTarget, owner modifierOwner, parent *Containing, r *Reporter) {
	var reported []syntax.NodeID
	actualParents := parentTargets(parent)
	for i := range modifiers {
		second := &modifiers[i]
		for j := range modifiers[:i] {
			checkCompatibilityType(&modifiers[j], second, &reported, owner != ownerOther, r)
		}
		if !slices.Contains(reported, second.node) {
			if !checkModifierTarget(ctx, second, actual, parent, r) || !checkModifierParent(ctx, second, actualParents, owner == ownerRegularClass, parent, r) {
				reported = append(reported, second.node)
			}
		}
	}
}

// checkProjectionModifiersCompatibility is checkModifiersCompatibility(typeArgument).
func checkProjectionModifiersCompatibility(ctx *Context, projection hir.Source, r *Reporter) {
	list, ok := modifierListOf(ctx, projection)
	if !ok {
		return
	}
	modifiers := modifiersOf(ctx.Tree, list)
	var reported []syntax.NodeID
	for i := range modifiers {
		for j := range modifiers[:i] {
			checkCompatibilityType(&modifiers[j], &modifiers[i], &reported, false, r)
		}
	}
}

// closestModifierParent is context.findClosest { !(primary constructor) && it !is FirPropertySymbol && real source }.
func closestModifierParent(ctx *Context) *Containing {
	for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		c := &ctx.ContainingDeclarations[i]
		if k, ok := c.Decl.Kind.(*hir.ConstructorDecl); ok && k.IsPrimary {
			continue
		}
		if _, ok := c.Decl.Kind.(*hir.PropertyDecl); ok {
			continue
		}
		if c.Decl.Source.IsReal() && !c.Decl.Source.Src.IsNone() {
			return c
		}
	}
	return nil
}

func parentTargets(parent *Containing) []kotlinTarget {
	if parent == nil {
		return fileTargetList
	}
	switch k := parent.Decl.Kind.(type) {
	case *hir.ClassDecl:
		if k.IsAnonymousObject {
			return localClassTargetList
		}
		return classActualTargets(k.ClassKind, parent.Decl.Modifiers.Has(hir.ModInner), parent.Decl.Modifiers.Has(hir.ModCompanion), k.IsLocal)
	case *hir.AccessorDecl:
		if k.IsGetter {
			return propertyGetterTargetList
		}
		return propertySetterTargetList
	case *hir.FunctionDecl, *hir.ConstructorDecl, *hir.AnonymousFunctionDecl:
		return functionTargetList
	case *hir.EnumEntryDecl:
		return enumEntryTargetList
	}
	return fileTargetList
}

func firstOrThis(ts []kotlinTarget) string {
	if len(ts) == 0 {
		return "this"
	}
	return ts[0].description()
}

// checkCompatibilityType is checkCompatibilityType.
func checkCompatibilityType(first, second *modifierNode, reported *[]syntax.NodeID, ownerIsClass bool, r *Reporter) {
	add := func(n syntax.NodeID) bool {
		if slices.Contains(*reported, n) {
			return false
		}
		*reported = append(*reported, n)
		return true
	}
	switch c := modifierCompatibilityOf(first.token, second.token); c {
	case compatRepeated:
		if add(second.node) {
			r.Report(second.source(), "REPEATED_MODIFIER", second.text)
		}
	case compatRedundant:
		r.Report(second.source(), "REDUNDANT_MODIFIER", second.text, first.text)
	case compatReverseRedundant:
		r.Report(first.source(), "REDUNDANT_MODIFIER", first.text, second.text)
	case compatIncompatible, compatCompatibleForClassesOnly:
		if c == compatCompatibleForClassesOnly && ownerIsClass {
			return
		}
		if add(first.node) {
			r.Report(first.source(), "INCOMPATIBLE_MODIFIERS", first.text, second.text)
		}
		if add(second.node) {
			r.Report(second.source(), "INCOMPATIBLE_MODIFIERS", second.text, first.text)
		}
	}
}

// checkModifierTarget is checkTarget.
func checkModifierTarget(ctx *Context, m *modifierNode, actual []kotlinTarget, parent *Containing, r *Reporter) bool {
	wrong := true
	for _, t := range actual {
		if ok, has := possibleTarget(ctx, m.token, t); has && ok {
			wrong = false
			break
		}
	}
	if wrong {
		r.Report(m.source(), "WRONG_MODIFIER_TARGET", m.text, firstOrThis(actual))
		return false
	}
	if parent != nil && m.token == syntax.EXPECT_KEYWORD {
		if _, ok := isRegularClassDecl(parent.Decl); ok {
			r.Report(m.source(), "WRONG_MODIFIER_TARGET", m.text, "nested class")
			return false
		}
	}
	if slices.ContainsFunc(actual, func(t kotlinTarget) bool { return deprecatedTarget(ctx, m.token, t) }) {
		r.Report(m.source(), "DEPRECATED_MODIFIER_FOR_TARGET", m.text, firstOrThis(actual))
	} else if m.token == syntax.OPEN_KEYWORD && slices.Contains(actual, tInterface) {
		r.Report(m.source(), "REDUNDANT_MODIFIER_FOR_TARGET", m.text, firstOrThis(actual))
	}
	return true
}

// checkModifierParent is checkParent.
func checkModifierParent(ctx *Context, m *modifierNode, actualParents []kotlinTarget, ownerIsRegularClass bool, parent *Containing, r *Reporter) bool {
	if m.token == syntax.COMPANION_KEYWORD && ownerIsRegularClass && slices.Contains(actualParents, tFile) {
		r.Report(m.source(), "WRONG_MODIFIER_CONTAINING_DECLARATION", m.text, firstOrThis(actualParents))
		return true
	}
	if m.token == syntax.INTERNAL_KEYWORD && slices.Contains(actualParents, tInterface) {
		r.Report(m.source(), "WRONG_MODIFIER_CONTAINING_DECLARATION", m.text, firstOrThis(actualParents))
		return true
	}
	if m.token == syntax.PROTECTED_KEYWORD && parent != nil {
		if _, ok := parent.Decl.Kind.(*hir.ClassDecl); ok {
			mods := parent.Decl.Modifiers
			modalityFinal := mods.Has(hir.ModFinal) || !(mods.Has(hir.ModOpen) || mods.Has(hir.ModAbstract) || mods.Has(hir.ModSealed))
			isFinal := modalityFinal
			if parent.Symbol.Kind == resolver.DeclClass {
				if s, ok := parent.Symbol.Class.Data().Status.Get(); ok {
					isFinal = s.Modality == sema.Final
				}
			}
			if isFinal && mods.Has(hir.ModExpect) {
				r.Report(m.source(), "WRONG_MODIFIER_CONTAINING_DECLARATION", m.text, "final expect class")
			}
		}
	}
	if _, has := possibleParent(ctx, m.token, tFile); !has {
		return true
	}
	for _, p := range actualParents {
		if ok, _ := possibleParent(ctx, m.token, p); ok {
			return true
		}
	}
	r.Report(m.source(), "WRONG_MODIFIER_CONTAINING_DECLARATION", m.text, firstOrThis(actualParents))
	return false
}

// suspendModifierChecker is FirSuspendModifierChecker.
func suspendModifierChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	isFunction, nullable := false, false
	switch k := t.TypeRef.Kind.(type) {
	case *hir.FunctionTypeRef:
		isFunction, nullable = true, k.Nullable
	case *hir.UserTypeRef, *hir.DynamicTypeRef, *hir.IntersectionTypeRef:
	default:
		return
	}
	if t.TypeRef.Source.Src.IsNone() || ctx.Tree == nil {
		return
	}
	tree := ctx.Tree
	list, ok := firstChildNode(tree, syntax.NodeID(t.TypeRef.Source.Src), func(k syntax.Kind) bool { return k == syntax.MODIFIER_LIST })
	if !ok {
		return
	}
	var suspends []syntax.NodeID
	for c, ok := tree.FirstChild(list); ok; c, ok = tree.NextSibling(c) {
		if tree.Kind(c) == syntax.SUSPEND_KEYWORD {
			suspends = append(suspends, c)
		}
	}
	if len(suspends) == 0 {
		return
	}
	first := sema.RealSource(sema.Src(suspends[0]))
	if !isFunction || nullable {
		r.Report(first, "WRONG_MODIFIER_TARGET", "suspend", "non-functional type")
	} else if len(suspends) > 1 {
		r.Report(first, "REPEATED_MODIFIER", "suspend")
	}
}

// projectionModifierChecker is FirStarProjectionModifierChecker and FirInOutProjectionModifierChecker.
func projectionModifierChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	user, ok := t.TypeRef.Kind.(*hir.UserTypeRef)
	if !ok {
		return
	}
	tree := ctx.Tree
	for _, part := range user.Qualifier {
		for _, argument := range part.TypeArguments {
			source := argument.Source
			if argument.Kind == hir.ProjStar && tree != nil && !source.Src.IsNone() && source.IsReal() {
				if list, ok := firstChildNode(tree, syntax.NodeID(source.Src), func(k syntax.Kind) bool { return k == syntax.MODIFIER_LIST }); ok {
					for _, m := range modifiersOf(tree, list) {
						r.Report(m.source(), "WRONG_MODIFIER_TARGET", m.text, "star projection")
					}
				}
			}
			checkProjectionModifiersCompatibility(ctx, source, r)
		}
	}
}
