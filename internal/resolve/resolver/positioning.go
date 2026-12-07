package resolver

// Positioning strategies of diagnostic factories.
//
// Port of crates/kestrel_resolve/src/checkers/positioning.rs, itself a port of
// compiler/frontend.common-psi/src/org/jetbrains/kotlin/diagnostics/{PositioningStrategies,
// PositioningStrategy,SourceElementPositioningStrategies,PsiPositioningStrategies}.kt of kotlinc
// 2.4.21 (Kotlin project, Apache License 2.0), over the kestrel CST (which has the PSI shapes, so
// the PSI variants of the strategies are ported).
//
// Strategy lists every SourceElementPositioningStrategies entry used by a FIR factory
// (FirErrors/FirJvmErrors). markStrategy returns the first range of mark(element) when
// isValid(element) holds (the test-data view; false hides the diagnostic like upstream's
// diagnostic tests do).

import (
	"unicode/utf8"

	"github.com/agatan/kestrel/internal/syntax"
)

var (
	visibilityModifierTokens = []syntax.Kind{syntax.PRIVATE_KEYWORD, syntax.PUBLIC_KEYWORD, syntax.INTERNAL_KEYWORD, syntax.PROTECTED_KEYWORD}
	modalityModifierTokens   = []syntax.Kind{syntax.ABSTRACT_KEYWORD, syntax.FINAL_KEYWORD, syntax.SEALED_KEYWORD, syntax.OPEN_KEYWORD}
)

// modifierStrategyTokens are the strategies that mark a modifier (modifierSetPosition), by the
// tokens they look for in order.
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

// markStrategy is checkers::positioning::mark: the range of a strategy, false when the element
// is invalid (it ends in a syntax error).
func markStrategy(tree *syntax.Tree, node syntax.NodeID, s Strategy, view TreeView) (uint32, uint32, bool) {
	p := pos{tree, view}
	if !p.isValid(node, s) {
		return 0, 0, false
	}
	r := p.mark(node, s)
	return r.start, r.end, true
}

// AdditionalRangesIn are the text ranges of a diagnostic past the first (KtDiagnostic.textRanges):
// the COMMAS strategy marks every comma of the element. The diagnostic tests render each range;
// the CLI reports the first.
func (d *Diagnostic) AdditionalRangesIn(tree *syntax.Tree, view TreeView) [][2]uint32 {
	if d.Source.Src.IsNone() || d.Positioning.Kind != PositionStrategy || d.Positioning.Strategy != StrategyCommas {
		return nil
	}
	p := pos{tree, view}
	var out [][2]uint32
	first := true
	for _, c := range p.children(syntax.NodeID(d.Source.Src)) {
		if p.kind(c) != syntax.COMMA {
			continue
		}
		if first {
			first = false
			continue
		}
		r := p.el(c)
		out = append(out, [2]uint32{r.start, r.end})
	}
	return out
}

// positionNameIdentifier is KtNamedDeclaration.nameIdentifier.
func positionNameIdentifier(tree *syntax.Tree, n syntax.NodeID) (syntax.NodeID, bool) {
	switch tree.Kind(n) {
	case syntax.CLASS, syntax.OBJECT_DECLARATION, syntax.FUN, syntax.PROPERTY, syntax.VALUE_PARAMETER, syntax.TYPE_PARAMETER, syntax.TYPEALIAS,
		syntax.ENUM_ENTRY, syntax.DESTRUCTURING_DECLARATION_ENTRY, syntax.LABEL:
		// LABEL: KtLabelReferenceExpression.getReferencedNameElement() (light tree: the
		// LABEL_QUALIFIER without `@`).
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

// markModifierSet is modifierSetPosition (ModifierSetBasedPositioningStrategy): the first
// modifier of tokens, else the name, else the `object` keyword / accessor keyword / element.
func markModifierSet(tree *syntax.Tree, n syntax.NodeID, tokens []syntax.Kind) (uint32, uint32) {
	r := pos{tree: tree}.modifierSet(n, tokens)
	return r.start, r.end
}

type rng struct{ start, end uint32 }

// pos is the strategy implementation over one tree.
type pos struct {
	tree *syntax.Tree
	view TreeView
}

func (p pos) kind(n syntax.NodeID) syntax.Kind { return p.tree.Kind(n) }

// child is the first child (tokens and trivia included) of kind k.
func (p pos) child(n syntax.NodeID, k syntax.Kind) (syntax.NodeID, bool) {
	return firstChildOfKind(p.tree, n, k)
}

// childOr is child, or def when there is none.
func (p pos) childOr(n syntax.NodeID, k syntax.Kind, def syntax.NodeID) syntax.NodeID {
	if c, ok := p.child(n, k); ok {
		return c
	}
	return def
}

// children are all children of n (tokens and trivia included).
func (p pos) children(n syntax.NodeID) []syntax.NodeID {
	var out []syntax.NodeID
	for c, ok := p.tree.FirstChild(n); ok; c, ok = p.tree.NextSibling(c) {
		out = append(out, c)
	}
	return out
}

// lastChildOfKind is the last child of kind k.
func (p pos) lastChildOfKind(n syntax.NodeID, k syntax.Kind) (syntax.NodeID, bool) {
	var last syntax.NodeID
	found := false
	for c, ok := p.tree.FirstChild(n); ok; c, ok = p.tree.NextSibling(c) {
		if p.kind(c) == k {
			last, found = c, true
		}
	}
	return last, found
}

// firstChildNode is the first non-trivia child matching pred.
func (p pos) firstChildNode(n syntax.NodeID, pred func(syntax.Kind) bool) (syntax.NodeID, bool) {
	for _, c := range childNodes(p.tree, n) {
		if pred(p.kind(c)) {
			return c, true
		}
	}
	return 0, false
}

// lastChildNode is the last non-trivia child matching pred.
func (p pos) lastChildNode(n syntax.NodeID, pred func(syntax.Kind) bool) (syntax.NodeID, bool) {
	var last syntax.NodeID
	found := false
	for _, c := range childNodes(p.tree, n) {
		if pred(p.kind(c)) {
			last, found = c, true
		}
	}
	return last, found
}

func (p pos) el(n syntax.NodeID) rng {
	s, e := MarkElement(p.tree, n)
	return rng{s, e}
}

func (p pos) rangeOf(from, to syntax.NodeID) rng { return rng{p.el(from).start, p.el(to).end} }

func (p pos) nameIdentifier(n syntax.NodeID) (syntax.NodeID, bool) {
	return positionNameIdentifier(p.tree, n)
}

// modifier is modifierList.getModifier(token).
func (p pos) modifier(n syntax.NodeID, token syntax.Kind) (syntax.NodeID, bool) {
	list, ok := p.child(n, syntax.MODIFIER_LIST)
	if !ok {
		return 0, false
	}
	return p.child(list, token)
}

// typeReference is KtCallableDeclaration.typeReference: the type after the colon following the
// name / parameter list.
func (p pos) typeReference(n syntax.NodeID) (syntax.NodeID, bool) {
	afterColon := false
	for _, c := range childNodes(p.tree, n) {
		switch k := p.kind(c); {
		case k == syntax.COLON:
			afterColon = true
		case k == syntax.TYPE_REFERENCE && afterColon:
			return c, true
		case k == syntax.EQ || k == syntax.BLOCK || k == syntax.PROPERTY_DELEGATE:
			return 0, false
		}
	}
	return 0, false
}

func (p pos) valueParameterList(n syntax.NodeID) (syntax.NodeID, bool) {
	if p.kind(n) == syntax.CLASS {
		c, ok := p.child(n, syntax.PRIMARY_CONSTRUCTOR)
		if !ok {
			return 0, false
		}
		return p.child(c, syntax.VALUE_PARAMETER_LIST)
	}
	return p.child(n, syntax.VALUE_PARAMETER_LIST)
}

func (p pos) namePlaceholder(n syntax.NodeID) syntax.NodeID {
	return positionNamePlaceholder(p.tree, n)
}

func (p pos) valOrVar(n syntax.NodeID) (syntax.NodeID, bool) {
	if c, ok := p.child(n, syntax.VAL_KEYWORD); ok {
		return c, true
	}
	return p.child(n, syntax.VAR_KEYWORD)
}

func (p pos) isDeclaration(n syntax.NodeID) bool {
	switch p.kind(n) {
	case syntax.CLASS, syntax.OBJECT_DECLARATION, syntax.FUN, syntax.PROPERTY, syntax.VALUE_PARAMETER, syntax.TYPE_PARAMETER, syntax.TYPEALIAS,
		syntax.ENUM_ENTRY, syntax.DESTRUCTURING_DECLARATION_ENTRY, syntax.DESTRUCTURING_DECLARATION, syntax.PRIMARY_CONSTRUCTOR,
		syntax.SECONDARY_CONSTRUCTOR, syntax.PROPERTY_ACCESSOR, syntax.CLASS_INITIALIZER, syntax.SCRIPT, syntax.FUNCTION_LITERAL,
		syntax.BACKING_FIELD:
		return true
	}
	return false
}

func (p pos) selector(n syntax.NodeID) (syntax.NodeID, bool) { return strategySelector(p.tree, n) }

func (p pos) receiver(n syntax.NodeID) (syntax.NodeID, bool) {
	if cs := childNodes(p.tree, n); len(cs) > 0 {
		return cs[0], true
	}
	return 0, false
}

func (p pos) operationReference(n syntax.NodeID) (syntax.NodeID, bool) {
	return p.child(n, syntax.OPERATION_REFERENCE)
}

func isAssignmentToken(k syntax.Kind) bool {
	switch k {
	case syntax.EQ, syntax.PLUSEQ, syntax.MINUSEQ, syntax.MULTEQ, syntax.DIVEQ, syntax.PERCEQ:
		return true
	}
	return false
}

func (p pos) isAssignment(n syntax.NodeID) bool {
	if p.kind(n) != syntax.BINARY_EXPRESSION {
		return false
	}
	op, ok := p.operationReference(n)
	if !ok {
		return false
	}
	cs := childNodes(p.tree, op)
	return len(cs) > 0 && isAssignmentToken(p.kind(cs[0]))
}

func (p pos) binaryLeft(n syntax.NodeID) (syntax.NodeID, bool) {
	cs := childNodes(p.tree, n)
	if len(cs) > 0 && p.kind(cs[0]) != syntax.OPERATION_REFERENCE {
		return cs[0], true
	}
	return 0, false
}

func (p pos) binaryRight(n syntax.NodeID) (syntax.NodeID, bool) {
	seen := false
	for _, c := range childNodes(p.tree, n) {
		if p.kind(c) == syntax.OPERATION_REFERENCE {
			seen = true
		} else if seen {
			return c, true
		}
	}
	return 0, false
}

// psiIsExpression is kestrel_lint_psi_is_expression (KtExpression node kinds).
func psiIsExpression(k syntax.Kind) bool {
	switch k {
	case syntax.NULL, syntax.BOOLEAN_CONSTANT, syntax.FLOAT_CONSTANT, syntax.CHARACTER_CONSTANT, syntax.INTEGER_CONSTANT, syntax.STRING_TEMPLATE,
		syntax.PARENTHESIZED, syntax.RETURN, syntax.THROW, syntax.CONTINUE, syntax.BREAK, syntax.IF, syntax.TRY, syntax.FOR, syntax.WHILE,
		syntax.DO_WHILE, syntax.BLOCK, syntax.LAMBDA_EXPRESSION, syntax.ANNOTATED_EXPRESSION, syntax.REFERENCE_EXPRESSION,
		syntax.ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION, syntax.OPERATION_REFERENCE, syntax.LABEL, syntax.THIS_EXPRESSION,
		syntax.SUPER_EXPRESSION, syntax.BINARY_EXPRESSION, syntax.BINARY_WITH_TYPE, syntax.IS_EXPRESSION, syntax.PREFIX_EXPRESSION,
		syntax.POSTFIX_EXPRESSION, syntax.LABELED_EXPRESSION, syntax.CALL_EXPRESSION, syntax.ARRAY_ACCESS_EXPRESSION,
		syntax.DOT_QUALIFIED_EXPRESSION, syntax.CALLABLE_REFERENCE_EXPRESSION, syntax.CLASS_LITERAL_EXPRESSION,
		syntax.SAFE_ACCESS_EXPRESSION, syntax.OBJECT_LITERAL, syntax.WHEN, syntax.COLLECTION_LITERAL_EXPRESSION, syntax.FUNCTION_LITERAL:
		return true
	}
	return false
}

// valueArguments is VALUE_ARGUMENTS (compilers before 2.4.20 for NO_VALUE_FOR_PARAMETER /
// NONE_APPLICABLE): the last argument to the closing parenthesis, `()` without arguments, else
// the callee.
func (p pos) valueArguments(n syntax.NodeID) rng {
	if p.kind(n) == syntax.BINARY_EXPRESSION {
		if op, ok := p.operationReference(n); ok {
			isAssignment := false
			for _, c := range p.children(op) {
				if isAssignmentToken(p.kind(c)) {
					isAssignment = true
				}
			}
			if isAssignment {
				if lhs, ok := p.firstChildNode(n, psiIsExpression); ok {
					return p.el(lhs)
				}
			}
		}
	}
	start := n
	switch p.kind(n) {
	case syntax.DOT_QUALIFIED_EXPRESSION, syntax.SAFE_ACCESS_EXPRESSION:
		if c, ok := p.lastChildNode(n, func(k syntax.Kind) bool { return k == syntax.CALL_EXPRESSION }); ok {
			start = c
		}
	case syntax.CLASS:
		if c, ok := p.lastChildNode(n, func(k syntax.Kind) bool { return k == syntax.SUPER_TYPE_LIST }); ok {
			start = c
		}
	}
	list, hasList := start, p.kind(start) == syntax.VALUE_ARGUMENT_LIST
	if !hasList {
		list, hasList = p.child(start, syntax.VALUE_ARGUMENT_LIST)
	}
	if hasList {
		rpar, ok := p.lastChildOfKind(list, syntax.RPAR)
		if !ok {
			return p.el(start)
		}
		if last, ok := p.lastChildOfKind(list, syntax.VALUE_ARGUMENT); ok {
			return p.rangeOf(last, rpar)
		}
		lpar, ok := p.lastChildOfKind(list, syntax.LPAR)
		if !ok {
			lpar = start
		}
		return p.rangeOf(lpar, rpar)
	}
	if p.kind(start) == syntax.CALL_EXPRESSION {
		return p.el(p.childOr(start, syntax.REFERENCE_EXPRESSION, start))
	}
	return p.el(start)
}

// ------------------------------------------------------------------------------ validity

func (p pos) isValid(n syntax.NodeID, s Strategy) bool {
	switch s {
	case StrategyCommas:
		return true
	case StrategyDeclarationReturnType:
		return !HasSyntaxErrors(p.tree, p.declarationReturnTypeTarget(n), p.view)
	}
	return !HasSyntaxErrors(p.tree, n, p.view)
}

// ------------------------------------------------------------------------------ marks

func (p pos) mark(n syntax.NodeID, s Strategy) rng {
	if tokens, ok := modifierStrategyTokens[s]; ok {
		return p.modifierSet(n, tokens)
	}
	switch s {
	case StrategyDefault:
		return p.defaultRange(n)
	case StrategyWholeElement, StrategyOutermostParenthesesInAssignmentLhs, StrategyUnreachableCode:
		return p.el(n)
	case StrategyDeclarationName:
		return p.declarationName(n)
	case StrategyActualDeclarationName:
		// PsiPositioningStrategies.ACTUAL_DECLARATION_NAME: the name identifier alone, also of
		// classes.
		if id, ok := p.nameIdentifier(n); ok {
			return p.el(id)
		}
		return p.el(n)
	case StrategyDeclarationNameOnly:
		if id, ok := p.nameIdentifier(n); ok {
			return p.el(id)
		}
		if p.kind(n) == syntax.FUN {
			return p.declarationSignature(n)
		}
		return p.defaultRange(n)
	case StrategyDeclarationSignature:
		return p.declarationSignature(n)
	case StrategyDeclarationSignatureOrDefault:
		if p.isDeclaration(n) {
			return p.declarationSignature(n)
		}
		return p.defaultRange(n)
	case StrategyCallableDeclarationSignatureNoModifiers:
		return p.callableSignatureNoModifiers(n)
	case StrategyDeclarationReturnType:
		return p.el(p.declarationReturnTypeTarget(n))
	case StrategyDeclarationStartToName:
		return p.declarationStartToName(n)
	case StrategyNameIdentifier:
		if id, ok := p.nameIdentifier(n); ok {
			return p.el(id)
		}
		if p.kind(n) == syntax.PACKAGE_DIRECTIVE {
			if e, ok := p.packageNameExpression(n); ok {
				return p.el(e)
			}
		}
		return p.defaultRange(n)
	case StrategyInlineFunModifier:
		if p.kind(n) == syntax.PROPERTY {
			for _, acc := range childNodes(p.tree, n) {
				if p.kind(acc) != syntax.PROPERTY_ACCESSOR {
					continue
				}
				if m, ok := p.modifier(acc, syntax.INLINE_KEYWORD); ok {
					return p.el(m)
				}
			}
		}
		return p.modifierSet(n, []syntax.Kind{syntax.INLINE_KEYWORD})
	case StrategyVarianceModifier:
		if p.kind(n) == syntax.TYPE_PROJECTION {
			if _, ok := p.child(n, syntax.MUL); ok {
				return p.el(n)
			}
		}
		if m, ok := p.modifier(n, syntax.IN_KEYWORD); ok {
			return p.el(m)
		}
		if m, ok := p.modifier(n, syntax.OUT_KEYWORD); ok {
			return p.el(m)
		}
		return p.el(n)
	case StrategyFieldKeyword:
		return p.el(p.childOr(n, syntax.FIELD_KEYWORD, n))
	case StrategyPropertyDelegate:
		if d, ok := p.child(n, syntax.PROPERTY_DELEGATE); ok {
			return p.el(d)
		}
		return p.defaultRange(n)
	case StrategyArrayAccess:
		return p.el(p.childOr(n, syntax.INDICES, n))
	case StrategySafeAccess:
		if c, ok := p.child(n, syntax.SAFE_ACCESS); ok {
			return p.el(c)
		}
		return p.el(p.childOr(n, syntax.ERROR_SAFE_ACCESS, n))
	case StrategyAsType:
		if op, ok := p.operationReference(n); ok {
			return rng{p.el(op).start, p.el(n).end}
		}
		return p.el(n)
	case StrategyUselessElvis:
		if op, ok := p.operationReference(n); ok {
			return rng{p.tree.Start(op), p.tree.End(n)}
		}
		return p.el(n)
	case StrategyUselessElvisLeft:
		if op, ok := p.operationReference(n); ok {
			return rng{p.tree.Start(n), p.tree.End(op)}
		}
		return p.el(n)
	case StrategyValOrVarNode:
		switch p.kind(n) {
		case syntax.VALUE_PARAMETER, syntax.PROPERTY, syntax.DESTRUCTURING_DECLARATION:
			if v, ok := p.valOrVar(n); ok {
				return p.el(v)
			}
		}
		return p.el(n)
	case StrategyElseEntry:
		return p.el(p.childOr(n, syntax.ELSE_KEYWORD, n))
	case StrategyWhenExpression:
		return p.el(p.childOr(n, syntax.WHEN_KEYWORD, n))
	case StrategyWhenGuard:
		return p.el(p.childOr(n, syntax.WHEN_ENTRY_GUARD, n))
	case StrategyIfExpression:
		return p.el(p.childOr(n, syntax.IF_KEYWORD, n))
	case StrategyRedundantNullable:
		return p.redundantNullable(n)
	case StrategyQuestionMarkByType:
		if t, ok := p.firstChildNode(n, func(k syntax.Kind) bool { return k == syntax.NULLABLE_TYPE }); ok {
			return p.el(p.childOr(t, syntax.QUEST, t))
		}
		return p.el(n)
	case StrategyParameterDefaultValue:
		if d, ok := p.parameterDefaultValue(n); ok {
			return p.el(d)
		}
		return p.el(n)
	case StrategyParametersWithDefaultValue:
		list, hasList := p.valueParameterList(n)
		if hasList {
			for _, c := range childNodes(p.tree, list) {
				if p.kind(c) == syntax.VALUE_PARAMETER {
					if _, ok := p.parameterDefaultValue(c); ok {
						return p.el(c)
					}
				}
			}
			return p.el(list)
		}
		if id, ok := p.nameIdentifier(n); ok {
			return p.el(id)
		}
		return p.el(n)
	case StrategyParameterVarargModifier:
		if m, ok := p.modifier(n, syntax.VARARG_KEYWORD); ok {
			return p.el(m)
		}
		return p.el(n)
	case StrategyNameOfNamedArgument:
		return p.el(p.childOr(n, syntax.VALUE_ARGUMENT_NAME, n))
	case StrategyValueArgumentsList:
		return p.el(p.childOr(n, syntax.VALUE_ARGUMENT_LIST, n))
	case StrategyValueArguments:
		return p.valueArguments(n)
	case StrategySupertypesList:
		l, ok := p.child(n, syntax.SUPER_TYPE_LIST)
		if !ok {
			return p.el(n)
		}
		var entries []syntax.NodeID
		for _, c := range childNodes(p.tree, l) {
			if p.kind(c) != syntax.COMMA {
				entries = append(entries, c)
			}
		}
		if len(entries) == 0 {
			return p.el(n)
		}
		return p.rangeOf(entries[0], entries[len(entries)-1])
	case StrategyDotByQualified:
		return p.dotByQualified(n)
	case StrategySelectorByQualified:
		return p.selectorByQualified(n)
	case StrategyReferenceByQualified:
		return p.findReference(n, false)
	case StrategyReferencedNameByQualified:
		return p.findReference(n, true)
	case StrategyDeprecation:
		if p.kind(n) == syntax.CONSTRUCTOR_CALLEE {
			if t, ok := p.child(n, syntax.TYPE_REFERENCE); ok {
				return p.selectorByQualified(t)
			}
		}
		if p.kind(n) == syntax.TYPE_REFERENCE {
			return p.selectorByQualified(n)
		}
		return p.findReference(n, true)
	case StrategyOperator:
		return p.operator(n)
	case StrategyReferenceOrOperator:
		if p.kind(n) == syntax.BINARY_EXPRESSION {
			if r, ok := p.binaryRight(n); ok {
				if ref, ok := p.referenceIfShort(r); ok {
					return p.el(ref)
				}
			}
		}
		return p.operator(n)
	case StrategyReturnWithLabel:
		if l, ok := p.child(n, syntax.LABEL_QUALIFIER); ok {
			return p.rangeOf(n, l)
		}
		return p.el(p.childOr(n, syntax.RETURN_KEYWORD, n))
	case StrategyVariableInitializer:
		return p.el(p.variableInitializer(n))
	case StrategyLongLiteralSuffix:
		if p.kind(n) == syntax.INTEGER_CONSTANT {
			end := p.tree.End(n)
			return rng{end - 1, end}
		}
		return p.el(n)
	case StrategyTypeParametersList:
		return p.el(p.childOr(n, syntax.TYPE_PARAMETER_LIST, n))
	case StrategyTypeArgumentListOrSelf:
		el := n
		if s, ok := p.selector(n); ok {
			el = s
		}
		if l, ok := p.child(el, syntax.TYPE_ARGUMENT_LIST); ok {
			return p.el(l)
		}
		return p.el(n)
	case StrategyTypeArgumentListOrWithoutReceiver:
		el := n
		if s, ok := p.selector(n); ok {
			el = s
		}
		if l, ok := p.child(el, syntax.TYPE_ARGUMENT_LIST); ok {
			return p.el(l)
		}
		return p.el(el)
	case StrategyImportLastName:
		if p.kind(n) != syntax.IMPORT_DIRECTIVE {
			return p.el(n)
		}
		r, ok := importedReference(p.tree, n)
		if !ok {
			return p.el(n)
		}
		if p.kind(r) == syntax.DOT_QUALIFIED_EXPRESSION {
			if s, ok := p.selector(r); ok {
				return p.el(s)
			}
		}
		return p.el(r)
	case StrategyImportLastButOneName:
		target := n
		if r, ok := importedReference(p.tree, n); ok && p.kind(r) == syntax.DOT_QUALIFIED_EXPRESSION {
			if rcv, ok := p.receiver(r); ok && p.kind(rcv) == syntax.DOT_QUALIFIED_EXPRESSION {
				if s, ok := p.selector(rcv); ok {
					target = s
				}
			}
		}
		return p.el(target)
	case StrategyImportAlias:
		if a, ok := p.child(n, syntax.IMPORT_ALIAS); ok {
			if id, ok := p.child(a, syntax.IDENTIFIER); ok {
				return p.el(id)
			}
		}
		if r, ok := importedReference(p.tree, n); ok {
			if s, ok := p.selector(r); ok {
				return p.el(s)
			}
			return p.el(r)
		}
		return p.el(n)
	case StrategyLabel:
		return p.el(p.childOr(n, syntax.LABEL_QUALIFIER, n))
	case StrategyCommas:
		return p.el(p.childOr(n, syntax.COMMA, n))
	case StrategyAnnotationUseSite:
		return p.el(p.childOr(n, syntax.ANNOTATION_TARGET, n))
	case StrategyPackageDirectiveNameExpression:
		if e, ok := p.packageNameExpression(n); ok {
			return p.el(e)
		}
		return p.el(n)
	case StrategySpreadOperator:
		if p.kind(n) == syntax.VALUE_ARGUMENT {
			return p.el(p.childOr(n, syntax.MUL, n))
		}
		return p.el(n)
	case StrategyTypealiasTypeReference:
		return p.el(p.childOr(n, syntax.TYPE_REFERENCE, n))
	case StrategyDeclarationWithBody:
		return p.declarationWithBody(n)
	case StrategySecondaryConstructorDelegationCall:
		return p.secondaryConstructorDelegationCall(n)
	case StrategyFunInterface:
		switch p.kind(n) {
		case syntax.CLASS:
			return p.modifierSet(n, []syntax.Kind{syntax.FUN_KEYWORD})
		case syntax.PROPERTY:
			if v, ok := p.valOrVar(n); ok {
				return p.el(v)
			}
			return p.el(n)
		case syntax.FUN:
			if l, ok := p.child(n, syntax.TYPE_PARAMETER_LIST); ok {
				return p.el(l)
			}
			if _, ok := p.modifier(n, syntax.SUSPEND_KEYWORD); ok {
				return p.modifierSet(n, []syntax.Kind{syntax.SUSPEND_KEYWORD})
			}
			return p.el(p.childOr(n, syntax.FUN_KEYWORD, n))
		}
		return p.el(n)
	case StrategyNotSupportedInInlineMostRelevant:
		switch p.kind(n) {
		case syntax.CLASS, syntax.OBJECT_DECLARATION:
			for _, k := range []syntax.Kind{syntax.CLASS_KEYWORD, syntax.INTERFACE_KEYWORD, syntax.OBJECT_KEYWORD} {
				if c, ok := p.child(n, k); ok {
					return p.el(c)
				}
			}
			if id, ok := p.nameIdentifier(n); ok {
				return p.el(id)
			}
			return p.el(n)
		case syntax.FUN:
			if m, ok := p.modifier(n, syntax.INLINE_KEYWORD); ok {
				return p.el(m)
			}
			return p.el(p.childOr(n, syntax.FUN_KEYWORD, n))
		}
		return p.el(n)
	case StrategyContextKeyword:
		if l, ok := p.tree.FindDescendant(n, syntax.CONTEXT_PARAMETER_LIST); ok {
			if c, ok := p.tree.FirstChild(l); ok {
				return p.el(c)
			}
			return p.el(l)
		}
		return p.defaultRange(n)
	case StrategyPropertyDelegateByKeyword:
		if parent, ok := p.tree.ParentOK(n); ok && p.kind(parent) == syntax.PROPERTY_DELEGATE {
			return p.el(p.childOr(parent, syntax.BY_KEYWORD, n))
		}
		return p.el(n)
	case StrategySupertypeInitializedInExpectedClassDiagnostic:
		if p.kind(n) == syntax.ENUM_ENTRY {
			return p.el(p.childOr(n, syntax.INITIALIZER_LIST, n))
		}
		return p.el(n)
	}
	panic("resolver: positioning strategy " + s.String() + " has no mark")
}

// declarationWithBody is DECLARATION_WITH_BODY: the closing brace of the body.
func (p pos) declarationWithBody(n syntax.NodeID) rng {
	body, hasBody := n, p.kind(n) == syntax.BLOCK
	if !hasBody {
		body, hasBody = p.child(n, syntax.BLOCK)
	}
	if hasBody {
		if r, ok := p.lastChildOfKind(body, syntax.RBRACE); ok {
			return p.el(r)
		}
		// The light-tree strategy marks the last symbol of a block without `}`.
		if p.view == ViewLightTree {
			r := p.el(body)
			text := p.tree.Text()[r.start:r.end]
			if _, size := utf8.DecodeLastRune(text); size > 0 {
				return rng{r.end - uint32(size), r.end}
			}
			return r
		}
	}
	return p.el(n)
}

// defaultRange is DEFAULT.
func (p pos) defaultRange(n syntax.NodeID) rng {
	switch p.kind(n) {
	case syntax.OBJECT_LITERAL:
		decl, ok := p.child(n, syntax.OBJECT_DECLARATION)
		if !ok {
			return p.el(n)
		}
		kw, ok := p.child(decl, syntax.OBJECT_KEYWORD)
		if !ok {
			return p.el(n)
		}
		if l, ok := p.child(decl, syntax.SUPER_TYPE_LIST); ok {
			return p.rangeOf(kw, l)
		}
		return p.el(kw)
	case syntax.OBJECT_DECLARATION:
		kw, ok := p.child(n, syntax.OBJECT_KEYWORD)
		if !ok {
			return p.el(n)
		}
		return p.rangeOf(kw, p.childOr(n, syntax.IDENTIFIER, kw))
	case syntax.CONSTRUCTOR_DELEGATION_CALL:
		return p.secondaryConstructorDelegationCall(n)
	}
	return p.el(n)
}

func (p pos) secondaryConstructorDelegationCall(n syntax.NodeID) rng {
	switch p.kind(n) {
	case syntax.SECONDARY_CONSTRUCTOR:
		kw, okKw := p.child(n, syntax.CONSTRUCTOR_KEYWORD)
		l, okL := p.child(n, syntax.VALUE_PARAMETER_LIST)
		if okKw && okL {
			last := l
			if c, ok := p.tree.LastChild(l); ok {
				last = c
			}
			return rng{p.el(kw).start, p.el(last).end}
		}
		return p.el(n)
	case syntax.CONSTRUCTOR_DELEGATION_CALL:
		// Implicit delegation calls have an empty text range.
		if p.tree.Start(n) == p.tree.End(n) {
			if c, ok := p.tree.AncestorOfKind(n, syntax.SECONDARY_CONSTRUCTOR); ok {
				return p.secondaryConstructorDelegationCall(c)
			}
			return p.el(n)
		}
		return p.el(p.childOr(n, syntax.CONSTRUCTOR_DELEGATION_REFERENCE, n))
	}
	return p.el(n)
}

// declarationNameStart is findStartingPsiElementForDeclarationName.
func (p pos) declarationNameStart(n syntax.NodeID) syntax.NodeID {
	if m, ok := p.modifier(n, syntax.ENUM_KEYWORD); ok {
		return m
	}
	if c, ok := p.child(n, syntax.CLASS_KEYWORD); ok {
		return c
	}
	return p.childOr(n, syntax.OBJECT_KEYWORD, n)
}

// declarationName is DeclarationName.
func (p pos) declarationName(n syntax.NodeID) rng {
	if id, ok := p.nameIdentifier(n); ok {
		if k := p.kind(n); k == syntax.CLASS || k == syntax.OBJECT_DECLARATION {
			return p.rangeOf(p.declarationNameStart(n), id)
		}
		return p.el(id)
	}
	switch p.kind(n) {
	case syntax.FUN:
		return p.declarationSignature(n)
	case syntax.PROPERTY_ACCESSOR:
		return p.el(p.namePlaceholder(n))
	}
	return p.defaultRange(n)
}

// firstOf is the first present node of the candidates (def when none).
func firstOf(def syntax.NodeID, candidates ...func() (syntax.NodeID, bool)) syntax.NodeID {
	for _, c := range candidates {
		if n, ok := c(); ok {
			return n
		}
	}
	return def
}

// declarationSignature is DeclarationSignature.
func (p pos) declarationSignature(n syntax.NodeID) rng {
	switch p.kind(n) {
	case syntax.PRIMARY_CONSTRUCTOR, syntax.SECONDARY_CONSTRUCTOR:
		kw, okKw := p.child(n, syntax.CONSTRUCTOR_KEYWORD)
		params, okP := p.child(n, syntax.VALUE_PARAMETER_LIST)
		switch {
		case okKw && okP:
			return p.rangeOf(kw, params)
		case okKw:
			return p.rangeOf(kw, kw)
		case okP:
			return p.rangeOf(params, params)
		}
		return p.el(n)
	case syntax.FUN, syntax.FUNCTION_LITERAL:
		end := firstOf(n, func() (syntax.NodeID, bool) { return p.typeReference(n) },
			func() (syntax.NodeID, bool) { return p.child(n, syntax.VALUE_PARAMETER_LIST) },
			func() (syntax.NodeID, bool) { return p.nameIdentifier(n) })
		start := n
		if p.kind(n) == syntax.FUNCTION_LITERAL {
			start = p.childOr(n, syntax.VALUE_PARAMETER_LIST, n)
		}
		return p.rangeOf(start, end)
	case syntax.PROPERTY:
		end := firstOf(n, func() (syntax.NodeID, bool) { return p.typeReference(n) }, func() (syntax.NodeID, bool) { return p.nameIdentifier(n) })
		return p.rangeOf(n, end)
	case syntax.PROPERTY_ACCESSOR:
		end := firstOf(p.namePlaceholder(n), func() (syntax.NodeID, bool) { return p.typeReference(n) },
			func() (syntax.NodeID, bool) { return p.child(n, syntax.VALUE_PARAMETER_LIST) })
		return p.rangeOf(n, end)
	case syntax.CLASS:
		id, ok := p.nameIdentifier(n)
		if !ok {
			return p.el(n)
		}
		if l, ok := p.valueParameterList(n); ok {
			return p.rangeOf(id, l)
		}
		return p.el(id)
	case syntax.OBJECT_DECLARATION:
		return p.declarationName(n)
	case syntax.CLASS_INITIALIZER:
		return p.el(p.childOr(n, syntax.INIT_KEYWORD, n))
	}
	return p.el(n)
}

// callableSignatureNoModifiers is CALLABLE_DECLARATION_SIGNATURE_NO_MODIFIERS.
func (p pos) callableSignatureNoModifiers(n syntax.NodeID) rng {
	switch p.kind(n) {
	case syntax.FUN:
		start := p.childOr(n, syntax.FUN_KEYWORD, n)
		end := firstOf(n, func() (syntax.NodeID, bool) { return p.typeReference(n) },
			func() (syntax.NodeID, bool) { return p.child(n, syntax.VALUE_PARAMETER_LIST) },
			func() (syntax.NodeID, bool) { return p.nameIdentifier(n) })
		return p.rangeOf(start, end)
	case syntax.PROPERTY:
		end := firstOf(n, func() (syntax.NodeID, bool) { return p.typeReference(n) }, func() (syntax.NodeID, bool) { return p.nameIdentifier(n) })
		start := n
		if v, ok := p.valOrVar(n); ok {
			start = v
		}
		return p.rangeOf(start, end)
	case syntax.PROPERTY_ACCESSOR:
		ph := p.namePlaceholder(n)
		end := firstOf(ph, func() (syntax.NodeID, bool) { return p.typeReference(n) },
			func() (syntax.NodeID, bool) { return p.child(n, syntax.VALUE_PARAMETER_LIST) })
		return p.rangeOf(ph, end)
	}
	if p.isDeclaration(n) {
		return p.declarationSignature(n)
	}
	return p.defaultRange(n)
}

func (p pos) declarationReturnTypeTarget(n syntax.NodeID) syntax.NodeID {
	switch p.kind(n) {
	case syntax.FUN, syntax.PROPERTY, syntax.VALUE_PARAMETER, syntax.DESTRUCTURING_DECLARATION_ENTRY:
		return firstOf(n, func() (syntax.NodeID, bool) { return p.typeReference(n) }, func() (syntax.NodeID, bool) { return p.nameIdentifier(n) })
	case syntax.PROPERTY_ACCESSOR:
		if t, ok := p.typeReference(n); ok {
			return t
		}
		return p.namePlaceholder(n)
	}
	return n
}

// declarationStartToName is DECLARATION_START_TO_NAME.
func (p pos) declarationStartToName(n syntax.NodeID) rng {
	start, ok := p.firstNonCommentNonAnnotationLeaf(n)
	if !ok {
		start = n
	}
	if id, ok := p.nameIdentifier(n); ok {
		return p.rangeOf(start, id)
	}
	switch p.kind(n) {
	case syntax.PRIMARY_CONSTRUCTOR, syntax.SECONDARY_CONSTRUCTOR:
		return p.rangeOf(start, p.childOr(n, syntax.CONSTRUCTOR_KEYWORD, n))
	case syntax.OBJECT_DECLARATION:
		return p.rangeOf(start, p.childOr(n, syntax.OBJECT_KEYWORD, n))
	}
	return p.defaultRange(n)
}

func (p pos) firstNonCommentNonAnnotationLeaf(n syntax.NodeID) (syntax.NodeID, bool) {
	children := p.children(n)
	if len(children) == 0 {
		return n, true
	}
	for _, c := range children {
		k := p.kind(c)
		if k.IsTrivia() || k == syntax.ANNOTATION_ENTRY || k == syntax.ANNOTATION {
			continue
		}
		if l, ok := p.firstNonCommentNonAnnotationLeaf(c); ok {
			return l, true
		}
	}
	return 0, false
}

// modifierSet is ModifierSetBasedPositioningStrategy.
func (p pos) modifierSet(n syntax.NodeID, tokens []syntax.Kind) rng {
	for _, t := range tokens {
		if m, ok := p.modifier(n, t); ok {
			return p.el(m)
		}
	}
	if id, ok := p.nameIdentifier(n); ok {
		return p.el(id)
	}
	target := n
	switch p.kind(n) {
	case syntax.OBJECT_DECLARATION:
		target = p.childOr(n, syntax.OBJECT_KEYWORD, n)
	case syntax.PROPERTY_ACCESSOR:
		target = p.namePlaceholder(n)
	}
	return p.el(target)
}

// redundantNullable is REDUNDANT_NULLABLE: the last two `?` of a type reference (or the only
// one).
func (p pos) redundantNullable(n syntax.NodeID) rng {
	t, hasT := p.firstChildNode(n, func(k syntax.Kind) bool { return k != syntax.MODIFIER_LIST })
	var question, prevQuestion, lastQuestion syntax.NodeID
	hasQuestion, hasPrev, hasLast := false, false, false
	for hasT && p.kind(t) == syntax.NULLABLE_TYPE {
		prevQuestion, hasPrev = question, hasQuestion
		question, hasQuestion = p.child(t, syntax.QUEST)
		if !hasLast {
			lastQuestion, hasLast = question, hasQuestion
		}
		t, hasT = p.firstChildNode(t, func(k syntax.Kind) bool {
			return k != syntax.QUEST && k != syntax.LPAR && k != syntax.RPAR && k != syntax.MODIFIER_LIST
		})
	}
	if !hasLast {
		return p.el(n)
	}
	if hasPrev {
		return p.rangeOf(prevQuestion, lastQuestion)
	}
	return p.rangeOf(lastQuestion, lastQuestion)
}

func (p pos) parameterDefaultValue(n syntax.NodeID) (syntax.NodeID, bool) {
	afterEq := false
	for _, c := range childNodes(p.tree, n) {
		if p.kind(c) == syntax.EQ {
			afterEq = true
		} else if afterEq {
			return c, true
		}
	}
	return 0, false
}

func (p pos) packageNameExpression(n syntax.NodeID) (syntax.NodeID, bool) {
	return p.firstChildNode(n, func(k syntax.Kind) bool {
		return k == syntax.DOT_QUALIFIED_EXPRESSION || k == syntax.REFERENCE_EXPRESSION
	})
}

func isQualifiedKind(k syntax.Kind) bool {
	return k == syntax.DOT_QUALIFIED_EXPRESSION || k == syntax.SAFE_ACCESS_EXPRESSION || k == syntax.ERROR_SAFE_ACCESS_EXPRESSION
}

// dotByQualified is DOT_BY_QUALIFIED.
func (p pos) dotByQualified(n syntax.NodeID) rng {
	if p.isAssignment(n) {
		if left, ok := p.binaryLeft(n); ok {
			for d := left; d < p.tree.SubtreeEnd(left); d++ {
				if p.kind(d) == syntax.DOT_QUALIFIED_EXPRESSION {
					return p.dotByQualified(d)
				}
			}
		}
	}
	if isQualifiedKind(p.kind(n)) {
		if op, ok := p.firstChildNode(n, func(k syntax.Kind) bool {
			return k == syntax.DOT || k == syntax.SAFE_ACCESS || k == syntax.ERROR_SAFE_ACCESS
		}); ok {
			return p.el(op)
		}
	}
	return p.findReference(n, false)
}

// selectorByQualified is SELECTOR_BY_QUALIFIED.
func (p pos) selectorByQualified(n syntax.NodeID) rng {
	if p.isAssignment(n) {
		if left, ok := p.binaryLeft(n); ok {
			return p.selectorByQualified(left)
		}
	}
	if s, ok := p.selector(n); ok {
		return p.selectorByQualified(s)
	}
	switch p.kind(n) {
	case syntax.IMPORT_DIRECTIVE:
		if a, ok := p.child(n, syntax.IMPORT_ALIAS); ok {
			if id, ok := p.child(a, syntax.IDENTIFIER); ok {
				return p.el(id)
			}
		}
		if r, ok := importedReference(p.tree, n); ok {
			return p.selectorByQualified(r)
		}
		return p.el(n)
	case syntax.TYPE_REFERENCE:
		isType := func(k syntax.Kind) bool { return k == syntax.USER_TYPE || k == syntax.NULLABLE_TYPE }
		el, ok := p.firstChildNode(n, isType)
		for ok {
			if p.kind(el) == syntax.USER_TYPE {
				return p.el(p.childOr(el, syntax.REFERENCE_EXPRESSION, n))
			}
			el, ok = p.firstChildNode(el, isType)
		}
		return p.el(n)
	}
	return p.el(n)
}

func (p pos) callCallee(call syntax.NodeID) (syntax.NodeID, bool) {
	cs := childNodes(p.tree, call)
	if len(cs) == 0 {
		return 0, false
	}
	switch p.kind(cs[0]) {
	case syntax.TYPE_ARGUMENT_LIST, syntax.VALUE_ARGUMENT_LIST, syntax.LAMBDA_ARGUMENT:
		return 0, false
	}
	return cs[0], true
}

// findReference is FindReferencePositioningStrategy.
func (p pos) findReference(n syntax.NodeID, locateReferencedName bool) rng {
	switch p.kind(n) {
	case syntax.OBJECT_LITERAL:
		return p.defaultRange(n)
	case syntax.BINARY_EXPRESSION:
		if p.isAssignment(n) && p.binaryAssignmentIsEq(n) {
			if left, ok := p.binaryLeft(n); ok {
				return p.findReference(left, locateReferencedName)
			}
		}
	case syntax.CLASS, syntax.OBJECT_DECLARATION:
		if id, ok := p.nameIdentifier(n); ok {
			return p.rangeOf(p.declarationNameStart(n), id)
		}
	case syntax.ENUM_ENTRY:
		// The reference of an enum entry (its constructor call) is its name.
		if id, ok := p.nameIdentifier(n); ok {
			return p.el(id)
		}
	}
	result := n
	switch k := p.kind(n); k {
	case syntax.DOT_QUALIFIED_EXPRESSION, syntax.SAFE_ACCESS_EXPRESSION, syntax.ERROR_SAFE_ACCESS_EXPRESSION:
		if s, ok := p.selector(n); ok {
			switch p.kind(s) {
			case syntax.CALL_EXPRESSION:
				result = s
				if c, ok := p.callCallee(s); ok {
					result = c
				}
			case syntax.REFERENCE_EXPRESSION, syntax.ARRAY_ACCESS_EXPRESSION:
				result = s
			}
		}
	case syntax.CALLABLE_REFERENCE_EXPRESSION:
		if c, ok := p.lastChildNode(n, func(k syntax.Kind) bool { return k != syntax.COLONCOLON }); ok {
			result = c
		}
	case syntax.CALL_EXPRESSION:
		if c, ok := p.callCallee(n); ok {
			result = c
		}
	case syntax.CONSTRUCTOR_DELEGATION_CALL:
		result = p.childOr(n, syntax.CONSTRUCTOR_DELEGATION_REFERENCE, n)
	case syntax.SUPER_TYPE_CALL_ENTRY:
		callee := p.childOr(n, syntax.CONSTRUCTOR_CALLEE, n)
		if p.tree.Start(callee) == p.tree.End(callee) {
			if parent, ok := p.tree.ParentOK(n); ok {
				if gp, ok := p.tree.ParentOK(parent); ok && p.kind(gp) == syntax.ENUM_ENTRY {
					return p.findReference(gp, locateReferencedName)
				}
			}
		}
		result = callee
	case syntax.CONSTRUCTOR_CALLEE:
		if p.tree.Start(n) == p.tree.End(n) {
			if a, ok := p.tree.ParentOK(n); ok {
				if b, ok := p.tree.ParentOK(a); ok {
					if c, ok := p.tree.ParentOK(b); ok && p.kind(c) == syntax.ENUM_ENTRY {
						return p.findReference(c, locateReferencedName)
					}
				}
			}
		}
	case syntax.BINARY_EXPRESSION, syntax.PREFIX_EXPRESSION, syntax.POSTFIX_EXPRESSION, syntax.BINARY_WITH_TYPE, syntax.IS_EXPRESSION,
		syntax.WHEN_CONDITION_IN_RANGE:
		if op, ok := p.operationReference(n); ok {
			result = op
		}
	case syntax.ANNOTATION_ENTRY:
		result = p.childOr(n, syntax.CONSTRUCTOR_CALLEE, n)
	case syntax.TYPE_REFERENCE:
		if t, ok := p.firstChildNode(n, func(k syntax.Kind) bool { return k == syntax.NULLABLE_TYPE }); ok {
			if c, ok := p.firstChildNode(t, func(k syntax.Kind) bool {
				return k == syntax.USER_TYPE || k == syntax.FUNCTION_TYPE || k == syntax.DYNAMIC_TYPE
			}); ok {
				result = c
			}
		}
	case syntax.IMPORT_DIRECTIVE:
		if r, ok := importedReference(p.tree, n); ok {
			result = r
		}
	case syntax.IMPORT_ALIAS, syntax.DESTRUCTURING_DECLARATION_ENTRY:
		result = p.childOr(n, syntax.IDENTIFIER, n)
	}
	for locateReferencedName && p.kind(result) == syntax.PARENTHESIZED {
		inner, ok := p.firstChildNode(result, func(k syntax.Kind) bool { return k != syntax.LPAR && k != syntax.RPAR })
		if !ok {
			break
		}
		result = inner
	}
	return p.el(result)
}

func (p pos) binaryAssignmentIsEq(n syntax.NodeID) bool {
	op, ok := p.operationReference(n)
	if !ok {
		return false
	}
	cs := childNodes(p.tree, op)
	return len(cs) > 0 && p.kind(cs[0]) == syntax.EQ
}

// operator is OPERATOR.
func (p pos) operator(n syntax.NodeID) rng {
	switch p.kind(n) {
	case syntax.BINARY_EXPRESSION, syntax.BINARY_WITH_TYPE, syntax.PREFIX_EXPRESSION, syntax.POSTFIX_EXPRESSION, syntax.IS_EXPRESSION:
		if op, ok := p.operationReference(n); ok {
			return p.el(op)
		}
	}
	return p.el(n)
}

// referenceIfShort is referenceIfShort.
func (p pos) referenceIfShort(n syntax.NodeID) (syntax.NodeID, bool) {
	switch p.kind(n) {
	case syntax.CALLABLE_REFERENCE_EXPRESSION:
		r, ok := p.lastChildNode(n, func(k syntax.Kind) bool { return k != syntax.COLONCOLON })
		if !ok {
			return 0, false
		}
		return p.referenceIfShort(r)
	case syntax.DOT_QUALIFIED_EXPRESSION, syntax.SAFE_ACCESS_EXPRESSION:
		s, ok := p.selector(n)
		if !ok {
			return 0, false
		}
		return p.referenceIfShort(s)
	case syntax.CALL_EXPRESSION:
		return p.callCallee(n)
	case syntax.REFERENCE_EXPRESSION, syntax.THIS_EXPRESSION:
		return n, true
	}
	return 0, false
}

// variableInitializer is VARIABLE_INITIALIZER.
func (p pos) variableInitializer(n syntax.NodeID) syntax.NodeID {
	switch p.kind(n) {
	case syntax.PROPERTY, syntax.DESTRUCTURING_DECLARATION_ENTRY, syntax.BACKING_FIELD, syntax.VALUE_PARAMETER:
		init, hasInit := p.parameterDefaultValue(n)
		if hasInit {
			if r, ok := p.referenceIfShort(init); ok {
				return r
			}
		}
		if eq, ok := p.child(n, syntax.EQ); ok {
			return eq
		}
		if hasInit {
			return init
		}
		if k := p.kind(n); k == syntax.VALUE_PARAMETER || k == syntax.DESTRUCTURING_DECLARATION_ENTRY {
			if t, ok := p.child(n, syntax.TYPE_REFERENCE); ok {
				return t
			}
		}
	}
	return n
}
