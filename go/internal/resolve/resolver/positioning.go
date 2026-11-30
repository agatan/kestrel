package resolver

// Positioning strategies of crates/ktrs_resolve/src/checkers/positioning.rs ported so far
// (PositioningStrategies.kt / LightTreePositioningStrategies.kt): the modifier strategies.

import "github.com/agatan/ktrs/go/internal/syntax"

var (
	visibilityModifierTokens = []syntax.Kind{syntax.PRIVATE_KEYWORD, syntax.PUBLIC_KEYWORD, syntax.INTERNAL_KEYWORD, syntax.PROTECTED_KEYWORD}
	modalityModifierTokens   = []syntax.Kind{syntax.ABSTRACT_KEYWORD, syntax.FINAL_KEYWORD, syntax.SEALED_KEYWORD, syntax.OPEN_KEYWORD}
)

// modifierStrategyTokens are the strategies that mark a modifier (modifierSetPosition), by
// the tokens they look for in order.
var modifierStrategyTokens = map[Strategy][]syntax.Kind{
	StrategyAbstractModifier:        {syntax.ABSTRACT_KEYWORD},
	StrategyOpenModifier:            {syntax.OPEN_KEYWORD},
	StrategyOverrideModifier:        {syntax.OVERRIDE_KEYWORD},
	StrategyPrivateModifier:         {syntax.PRIVATE_KEYWORD},
	StrategyLateinitModifier:        {syntax.LATEINIT_KEYWORD},
	StrategyConstModifier:           {syntax.CONST_KEYWORD},
	StrategyFunModifier:             {syntax.FUN_KEYWORD},
	StrategySuspendModifier:         {syntax.SUSPEND_KEYWORD},
	StrategyDataModifier:            {syntax.DATA_KEYWORD},
	StrategyOperatorModifier:        {syntax.OPERATOR_KEYWORD},
	StrategyInfixModifier:           {syntax.INFIX_KEYWORD},
	StrategyEnumModifier:            {syntax.ENUM_KEYWORD},
	StrategyTailrecModifier:         {syntax.TAILREC_KEYWORD},
	StrategyExternalModifier:        {syntax.EXTERNAL_KEYWORD},
	StrategyExpectActualModifier:    {syntax.EXPECT_KEYWORD, syntax.ACTUAL_KEYWORD},
	StrategyVisibilityModifier:      visibilityModifierTokens,
	StrategyModalityModifier:        modalityModifierTokens,
	StrategyInlineOrValueModifier:   {syntax.INLINE_KEYWORD, syntax.VALUE_KEYWORD},
	StrategyValueModifier:           {syntax.VALUE_KEYWORD},
	StrategyInnerModifier:           {syntax.INNER_KEYWORD},
	StrategyInlineParameterModifier: {syntax.NOINLINE_KEYWORD, syntax.CROSSINLINE_KEYWORD},
	StrategyCompanionObject:         {syntax.COMPANION_KEYWORD},
	StrategyReifiedModifier:         {syntax.REIFIED_KEYWORD},
	StrategyNonFinalModifierOrName:  {syntax.ABSTRACT_KEYWORD, syntax.OPEN_KEYWORD, syntax.SEALED_KEYWORD},
}

// positionNameIdentifier is KtNamedDeclaration.nameIdentifier.
func positionNameIdentifier(tree *syntax.Tree, n syntax.NodeID) (syntax.NodeID, bool) {
	switch tree.Kind(n) {
	case syntax.CLASS, syntax.OBJECT_DECLARATION, syntax.FUN, syntax.PROPERTY, syntax.VALUE_PARAMETER, syntax.TYPE_PARAMETER, syntax.TYPEALIAS,
		syntax.ENUM_ENTRY, syntax.DESTRUCTURING_DECLARATION_ENTRY, syntax.LABEL:
		return firstChildOfKind(tree, n, syntax.IDENTIFIER)
	case syntax.LABEL_QUALIFIER:
		if l, ok := firstChildOfKind(tree, n, syntax.LABEL); ok {
			return firstChildOfKind(tree, l, syntax.IDENTIFIER)
		}
	}
	return 0, false
}

// positionNamePlaceholder is KtPropertyAccessor.namePlaceholder (the get/set keyword).
func positionNamePlaceholder(tree *syntax.Tree, n syntax.NodeID) syntax.NodeID {
	if c, ok := firstChildOfKind(tree, n, syntax.GET_KEYWORD); ok {
		return c
	}
	if c, ok := firstChildOfKind(tree, n, syntax.SET_KEYWORD); ok {
		return c
	}
	return n
}

// markModifierSet is modifierSetPosition: the first modifier of tokens, else the name, else
// the `object` keyword / accessor keyword / element.
func markModifierSet(tree *syntax.Tree, n syntax.NodeID, tokens []syntax.Kind) (uint32, uint32) {
	if list, ok := firstChildOfKind(tree, n, syntax.MODIFIER_LIST); ok {
		for _, t := range tokens {
			if m, ok := firstChildOfKind(tree, list, t); ok {
				return MarkElement(tree, m)
			}
		}
	}
	if id, ok := positionNameIdentifier(tree, n); ok {
		return MarkElement(tree, id)
	}
	target := n
	switch tree.Kind(n) {
	case syntax.OBJECT_DECLARATION:
		if c, ok := firstChildOfKind(tree, n, syntax.OBJECT_KEYWORD); ok {
			target = c
		}
	case syntax.PROPERTY_ACCESSOR:
		target = positionNamePlaceholder(tree, n)
	}
	return MarkElement(tree, target)
}
