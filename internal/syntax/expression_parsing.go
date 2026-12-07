package syntax

// Port of KotlinExpressionParsing.java (and the precedence table of
// BinaryOperationPrecedence.kt) via crates/kestrel_syntax/src/parsing/expression_parsing.rs.

// precedence is BinaryOperationPrecedence, ordered from the highest-binding (AS) to the
// lowest-binding (ASSIGNMENT); the value is the enum ordinal and higherPriority is ordinal - 1.
type precedence int8

const (
	precAS                 precedence = 0
	precINFIX              precedence = 4
	precINOrIS             precedence = 6
	minBinaryOperationPrec            = precAS
	maxBinaryOperationPrec precedence = 11
	noPrecedence           precedence = -1
)

// binaryPrecedence is TOKEN_TO_BINARY_PRECEDENCE_MAP_WITH_SOFT_IDENTIFIERS.
func binaryPrecedence(token Kind) precedence {
	switch token {
	case AS_KEYWORD, AS_SAFE:
		return precAS
	case MUL, DIV, PERC:
		return 1
	case PLUS, MINUS:
		return 2
	case RANGE, RANGE_UNTIL:
		return 3
	case IDENTIFIER:
		return precINFIX
	case ELVIS:
		return 5
	case IN_KEYWORD, NOT_IN, IS_KEYWORD, NOT_IS:
		return precINOrIS
	case LT, GT, LTEQ, GTEQ:
		return 7
	case EQEQ, EXCLEQ, EQEQEQ, EXCLEQEQEQ:
		return 8
	case ANDAND:
		return 9
	case OROR:
		return 10
	case EQ, PLUSEQ, MINUSEQ, MULTEQ, DIVEQ, PERCEQ:
		return 11
	}
	if token.IsSoftKeyword() {
		return precINFIX
	}
	return noPrecedence
}

// element : annotations element | "(" element ")" | literalConstant | functionLiteral
//
//	| tupleLiteral | "null" | "this" ("<" type ">")? | expressionWithPrecedences | if | try
//	| "typeof" "(" element ")" | "new" constructorInvocation | objectLiteral | declaration
//	| jump | loop
func (p *Parser) parseExpression() { p.parseExpressionWithMessage("Expecting an expression") }

func (p *Parser) parseExpressionWithMessage(messageIfNotExpressionFirst string) {
	if !p.atSet(EXPRESSION_FIRST) {
		p.error(messageIfNotExpressionFirst)
		return
	}
	p.parseBinaryExpression(maxBinaryOperationPrec)
}

// parseBinaryExpression: element (operation element)*. It returns the minimum precedence to
// consider in further parsing (for `is`, which does not parse its right side recursively).
func (p *Parser) parseBinaryExpression(maxPrecedence precedence) precedence {
	expression := p.mark()
	p.parsePrefixExpression()
	minPrecedence := minBinaryOperationPrec
	for !p.interruptedWithNewLine() {
		operation := p.tt()
		if operation == EOF {
			break
		}
		// Match all operations of the current or a higher priority at once; all Kotlin binary
		// operations are left-associative, so the recursive call uses the next higher priority.
		next := binaryPrecedence(operation)
		if next == noPrecedence || next > maxPrecedence || next < minPrecedence {
			break
		}
		if next == precINFIX && operation.IsSoftKeyword() {
			// Soft keywords and modifiers used as infix functions.
			p.b.remapCurrentToken(IDENTIFIER)
		}
		p.parseOperationReference()
		var resultType Kind
		switch operation {
		case AS_KEYWORD, AS_SAFE:
			p.parseTypeRefWithoutIntersectionsOrUnions()
			minPrecedence = precAS
			resultType = BINARY_WITH_TYPE
		case IS_KEYWORD, NOT_IS:
			p.parseTypeRefWithoutIntersectionsOrUnions()
			// `is` does not parse its right side greedily: minPrecedence keeps operations of a
			// higher priority (INFIX, RANGE, ...) out of it.
			minPrecedence = precINOrIS
			resultType = IS_EXPRESSION
		default:
			minPrecedence = p.parseBinaryExpression(next - 1)
			resultType = BINARY_EXPRESSION
		}
		p.b.done(expression, resultType)
		expression = p.b.precede(expression)
	}
	p.b.drop(expression)
	return minPrecedence
}

// label prefixExpression
func (p *Parser) parseLabeledExpression() {
	expression := p.mark()
	p.parseLabelDefinition()
	p.parsePrefixExpression()
	p.b.done(expression, LABELED_EXPRESSION)
}

// operation? prefixExpression
// parsePrefixExpression is guarded against nesting deeper than MaxNesting.
func (p *Parser) parsePrefixExpression() {
	p.enterNesting()
	p.parsePrefixExpressionUnguarded()
	p.leaveNesting()
}

func (p *Parser) parsePrefixExpressionUnguarded() {
	if p.at(AT) {
		if !p.parseLocalDeclaration(false, false) {
			expression := p.mark()
			p.parseAnnotations(annDefault)
			p.parsePrefixExpression()
			p.b.done(expression, ANNOTATED_EXPRESSION)
		}
		return
	}
	p.b.disableJoiningComplexTokens()
	switch {
	case p.isAtLabelDefinitionOrMissingIdentifier():
		p.b.restoreJoiningComplexTokensState()
		p.parseLabeledExpression()
	case p.atSet(PREFIX_OPERATIONS):
		expression := p.mark()
		p.parseOperationReference()
		p.b.restoreJoiningComplexTokensState()
		p.parsePrefixExpression()
		p.b.done(expression, PREFIX_EXPRESSION)
	default:
		p.b.restoreJoiningComplexTokensState()
		p.parsePostfixExpression()
	}
}

// doubleColonSuffix : "::" SimpleName typeArguments?
func (p *Parser) parseDoubleColonSuffix(expression Marker) bool {
	if !p.at(COLONCOLON) {
		return false
	}
	p.advance() // COLONCOLON
	if p.at(CLASS_KEYWORD) {
		p.advance()
		p.b.done(expression, CLASS_LITERAL_EXPRESSION)
		return true
	}
	p.parseSimpleNameExpression()
	if p.at(LT) {
		typeArgumentList := p.mark()
		if p.tryParseTypeArgumentList(TYPE_ARGUMENT_LIST_STOPPERS) {
			p.b.errorMarker(typeArgumentList, "Type arguments are not allowed")
		} else {
			p.b.rollbackTo(typeArgumentList)
		}
	}
	if p.at(LPAR) && !p.b.newlineBeforeCurrentToken() {
		lpar := p.mark()
		p.parseCallSuffix()
		p.b.errorMarker(lpar, "This syntax is reserved for future use; to call a reference, enclose it in parentheses: (foo::bar)(args)")
	}
	p.b.done(expression, CALLABLE_REFERENCE_EXPRESSION)
	return true
}

func (p *Parser) skipQuestionMarksBeforeDoubleColon() {
	if p.at(QUEST) {
		k := 1
		for p.lookahead(k) == QUEST {
			k++
		}
		if p.lookahead(k) == COLONCOLON {
			for ; k > 0; k-- {
				p.advance() // QUEST
			}
		}
	}
}

// postfixUnaryExpression : atomicExpression postfixUnaryOperation*
// postfixUnaryOperation : "++" | "--" | "!!" | typeArguments? valueArguments (getEntryPoint? functionLiteral)
//
//	| typeArguments (getEntryPoint? functionLiteral) | arrayAccess
//	| memberAccessOperation postfixUnaryExpression
func (p *Parser) parsePostfixExpression() {
	expression := p.mark()
	var firstExpressionParsed bool
	if p.at(COLONCOLON) {
		firstExpressionParsed = p.parseDoubleColonSuffix(p.mark())
	} else {
		firstExpressionParsed = p.parseAtomicExpression()
	}
	for {
		if p.interruptedWithNewLine() {
			break
		} else if p.at(LBRACKET) {
			p.parseArrayAccess()
			p.b.done(expression, ARRAY_ACCESS_EXPRESSION)
		} else if p.parseCallSuffix() {
			p.b.done(expression, CALL_EXPRESSION)
		} else if p.at(DOT) || p.at(SAFE_ACCESS) || p.at(ERROR_SAFE_ACCESS) {
			expressionType := ERROR_SAFE_ACCESS_EXPRESSION
			if p.at(DOT) {
				expressionType = DOT_QUALIFIED_EXPRESSION
			} else if p.at(SAFE_ACCESS) {
				expressionType = SAFE_ACCESS_EXPRESSION
			}
			p.advance() // DOT or SAFE_ACCESS
			if !firstExpressionParsed {
				p.b.drop(expression)
				expression = p.mark()
				firstExpressionParsed = p.parseAtomicExpression()
				continue
			}
			p.parseSelectorCallExpression()
			p.b.done(expression, expressionType)
		} else if p.atSet(POSTFIX_OPERATIONS) {
			p.parseOperationReference()
			p.b.done(expression, POSTFIX_EXPRESSION)
		} else {
			p.skipQuestionMarksBeforeDoubleColon()
			if !p.parseDoubleColonSuffix(expression) {
				break
			}
		}
		expression = p.b.precede(expression)
	}
	p.b.drop(expression)
}

// callSuffix : typeArguments? valueArguments annotatedLambda | typeArguments annotatedLambda
func (p *Parser) parseCallSuffix() bool {
	switch {
	case p.parseCallWithClosure():
	case p.at(LPAR):
		p.parseValueArgumentList()
		p.parseCallWithClosure()
	case p.at(LT):
		typeArgumentList := p.mark()
		if !p.tryParseTypeArgumentList(TYPE_ARGUMENT_LIST_STOPPERS) {
			p.b.rollbackTo(typeArgumentList)
			return false
		}
		p.b.done(typeArgumentList, TYPE_ARGUMENT_LIST)
		if !p.b.newlineBeforeCurrentToken() && p.at(LPAR) {
			p.parseValueArgumentList()
		}
		p.parseCallWithClosure()
	default:
		return false
	}
	return true
}

// atomicExpression typeParameters? valueParameters? functionLiteral*
func (p *Parser) parseSelectorCallExpression() {
	mark := p.mark()
	p.parseAtomicExpression()
	if !p.b.newlineBeforeCurrentToken() && p.parseCallSuffix() {
		p.b.done(mark, CALL_EXPRESSION)
	} else {
		p.b.drop(mark)
	}
}

func (p *Parser) parseOperationReference() {
	ref := p.mark()
	p.advance() // operation
	p.b.done(ref, OPERATION_REFERENCE)
}

// annotatedLambda*
func (p *Parser) parseCallWithClosure() bool {
	// The by-clause parser (createForByClause) only allows trailing lambdas inside brackets.
	if p.byClause >= 0 && p.b.newlinesStackLen() <= p.byClause {
		return false
	}
	success := false
	for {
		argument := p.mark()
		if !p.parseAnnotatedLambda(false) {
			p.b.drop(argument)
			break
		}
		p.b.done(argument, LAMBDA_ARGUMENT)
		success = true
	}
	return success
}

// annotatedLambda : ("@" annotationEntry)* labelDefinition? functionLiteral
func (p *Parser) parseAnnotatedLambda(preferBlock bool) bool {
	annotated := p.mark()
	wereAnnotations := p.parseAnnotations(annDefault)
	labeled := p.mark()
	wasLabel := p.isAtLabelDefinitionOrMissingIdentifier()
	if wasLabel {
		p.parseLabelDefinition()
	}
	if !p.at(LBRACE) {
		p.b.rollbackTo(annotated)
		return false
	}
	p.parseFunctionLiteral(preferBlock, true)
	p.doneOrDrop(labeled, LABELED_EXPRESSION, wasLabel)
	p.doneOrDrop(annotated, ANNOTATED_EXPRESSION, wereAnnotations)
	return true
}

func (p *Parser) doneOrDrop(marker Marker, typ Kind, condition bool) {
	if condition {
		p.b.done(marker, typ)
	} else {
		p.b.drop(marker)
	}
}

func (p *Parser) isAtLabelDefinitionOrMissingIdentifier() bool {
	return (p.at(IDENTIFIER) && p.b.rawLookup(1) == AT) || p.at(AT)
}

// atomicExpression : "this" label? | "super" ("<" type ">")? label? | objectLiteral | jump | if
//
//	| when | try | loop | literalConstant | functionLiteral | declaration | SimpleName
//	| collectionLiteral
func (p *Parser) parseAtomicExpression() bool {
	ok := true
	switch p.tt() {
	case LPAR:
		p.parseParenthesizedExpression()
	case LBRACKET:
		p.parseCollectionLiteralExpression()
	case THIS_KEYWORD:
		p.parseThisExpression()
	case SUPER_KEYWORD:
		p.parseSuperExpression()
	case OBJECT_KEYWORD:
		p.parseObjectLiteral()
	case THROW_KEYWORD:
		p.parseThrow()
	case RETURN_KEYWORD:
		p.parseReturn()
	case CONTINUE_KEYWORD:
		p.parseJump(CONTINUE)
	case BREAK_KEYWORD:
		p.parseJump(BREAK)
	case IF_KEYWORD:
		p.parseIf()
	case WHEN_KEYWORD:
		p.parseWhen()
	case TRY_KEYWORD:
		p.parseTry()
	case FOR_KEYWORD:
		p.parseFor()
	case WHILE_KEYWORD:
		p.parseWhile()
	case DO_KEYWORD:
		p.parseDoWhile()
	case IDENTIFIER:
		// An anonymous function with context parameters?
		if p.at(CONTEXT_KEYWORD) && p.lookahead(1) == LPAR {
			if p.parseLocalDeclaration(true, false) {
				break
			}
			p.at(IDENTIFIER)
		}
		p.parseSimpleNameExpression()
	case LBRACE:
		p.parseFunctionLiteral(false, true)
	case INTERPOLATION_PREFIX, OPEN_QUOTE:
		p.parseStringTemplate()
	// literalConstant : "true" | "false" | stringTemplate | NoEscapeString | IntegerLiteral
	//   | CharacterLiteral | FloatLiteral | "null"
	case TRUE_KEYWORD, FALSE_KEYWORD:
		p.parseOneTokenExpression(BOOLEAN_CONSTANT)
	case INTEGER_LITERAL:
		p.parseOneTokenExpression(INTEGER_CONSTANT)
	case CHARACTER_LITERAL:
		p.parseOneTokenExpression(CHARACTER_CONSTANT)
	case FLOAT_LITERAL:
		p.parseOneTokenExpression(FLOAT_CONSTANT)
	case NULL_KEYWORD:
		p.parseOneTokenExpression(NULL)
	case CLASS_KEYWORD, INTERFACE_KEYWORD, FUN_KEYWORD, VAL_KEYWORD, VAR_KEYWORD, TYPE_ALIAS_KEYWORD:
		rollback := p.b.newlineBeforeCurrentToken()
		if !p.parseLocalDeclaration(rollback, false) {
			ok = false
		}
	default:
		ok = false
	}
	if !ok {
		rs := EXPRESSION_FOLLOW.With(LONG_TEMPLATE_ENTRY_END)
		p.errorWithRecovery("Expecting an element", &rs)
	}
	return ok
}

// stringTemplate : INTERPOLATION_PREFIX OPEN_QUOTE stringTemplateElement* CLOSING_QUOTE
func (p *Parser) parseStringTemplate() {
	template := p.mark()
	if p.at(INTERPOLATION_PREFIX) {
		mark := p.mark()
		p.advance()
		p.b.done(mark, STRING_INTERPOLATION_PREFIX)
	}
	p.advance() // OPEN_QUOTE
	for !p.eof() {
		if p.at(CLOSING_QUOTE) || p.at(DANGLING_NEWLINE) {
			break
		}
		p.parseStringTemplateElement()
	}
	if p.at(DANGLING_NEWLINE) {
		p.errorAndAdvance("Expecting '\"'")
	} else {
		p.expectMsg(CLOSING_QUOTE, "Expecting '\"'")
	}
	p.b.done(template, STRING_TEMPLATE)
}

// stringTemplateElement : RegularStringPart | ShortTemplateEntrySTART (SimpleName | "this")
//
//	| EscapeSequence | longTemplate
//
// longTemplate : "${" expression "}"
func (p *Parser) parseStringTemplateElement() {
	switch {
	case p.at(REGULAR_STRING_PART):
		mark := p.mark()
		p.advance()
		p.b.done(mark, LITERAL_STRING_TEMPLATE_ENTRY)
	case p.at(ESCAPE_SEQUENCE):
		mark := p.mark()
		p.advance()
		p.b.done(mark, ESCAPE_STRING_TEMPLATE_ENTRY)
	case p.at(SHORT_TEMPLATE_ENTRY_START):
		entry := p.mark()
		p.advance() // SHORT_TEMPLATE_ENTRY_START
		if p.at(THIS_KEYWORD) {
			thisExpression := p.mark()
			reference := p.mark()
			p.advance()
			p.b.done(reference, REFERENCE_EXPRESSION)
			p.b.done(thisExpression, THIS_EXPRESSION)
		} else {
			keyword, isKeyword := kindNone, false
			if text, ok := p.b.tokenText(); ok {
				keyword, isKeyword = KeywordFromDebugName(text)
			}
			if isKeyword {
				p.b.remapCurrentToken(keyword)
				p.errorAndAdvance("Keyword cannot be used as a reference")
			} else {
				reference := p.mark()
				p.expectMsg(IDENTIFIER, "Expecting a name")
				p.b.done(reference, REFERENCE_EXPRESSION)
			}
		}
		p.b.done(entry, SHORT_STRING_TEMPLATE_ENTRY)
	case p.at(LONG_TEMPLATE_ENTRY_START):
		entry := p.mark()
		p.advance() // LONG_TEMPLATE_ENTRY_START
		for !p.eof() {
			offset := p.b.currentOffset()
			p.parseExpression()
			if p._at(LONG_TEMPLATE_ENTRY_END) {
				p.advance()
				break
			}
			p.error("Expecting '}'")
			if offset == p.b.currentOffset() {
				// Prevent a hang when parseExpression cannot advance.
				p.advance()
			}
		}
		p.b.done(entry, LONG_STRING_TEMPLATE_ENTRY)
	default:
		p.errorAndAdvance("Unexpected token in a string template")
	}
}

// when : "when" ("(" (modifiers "val" SimpleName "=")? element ")")? "{" whenEntry* "}"
func (p *Parser) parseWhen() {
	when := p.mark()
	p.advance() // WHEN_KEYWORD
	// Condition
	p.b.disableNewlines()
	if p.at(LPAR) {
		p.advanceAt(LPAR)
		atWhenStart := p.mark()
		p.parseAnnotationsList(EQ_RPAR_SET)
		if p.at(VAL_KEYWORD) || p.at(VAR_KEYWORD) {
			declType := p.parseProperty(declLocal)
			p.b.done(atWhenStart, declType)
			p.b.setCustomEdgeTokenBinders(atWhenStart, BinderPrecedingDocComments, BinderTrailingComments)
		} else {
			p.b.rollbackTo(atWhenStart)
			p.parseExpression()
		}
		p.expectMsg(RPAR, "Expecting ')'")
	}
	p.b.restoreNewlinesState()
	// Block
	p.b.enableNewlines()
	if p.expectMsg(LBRACE, "Expecting '{'") {
		for !p.eof() && !p.at(RBRACE) {
			p.parseWhenEntry()
		}
		p.expectMsg(RBRACE, "Expecting '}'")
	}
	p.b.restoreNewlinesState()
	p.b.done(when, WHEN)
}

// whenEntry : whenCondition{","} whenEntryGuard? "->" element SEMI
//
//	| "else" whenEntryGuard? "->" element SEMI
func (p *Parser) parseWhenEntry() {
	entry := p.mark()
	if p.at(ELSE_KEYWORD) {
		p.advance()
		p.parseWhenEntryGuardOrSuggest()
		if !p.at(ARROW) {
			p.errorUntil("Expecting '->'", NewTokenSet(ARROW, LBRACE, RBRACE, EOL_OR_SEMICOLON))
		}
		if p.at(ARROW) {
			p.advance()
			if p.atSet(WHEN_CONDITION_RECOVERY_SET) {
				p.error("Expecting an element")
			} else {
				p.parseControlStructureBody()
			}
		} else if p.at(LBRACE) {
			// no arrow, probably simply missing
			p.parseControlStructureBody()
		} else if !p.atSet(WHEN_CONDITION_RECOVERY_SET) {
			p.errorAndAdvance("Expecting '->'")
		}
	} else {
		p.parseWhenEntryNotElse()
	}
	p.b.done(entry, WHEN_ENTRY)
	p.consumeIf(SEMICOLON)
}

// whenCondition{","} whenEntryGuard? "->" element SEMI
func (p *Parser) parseWhenEntryNotElse() {
	for {
		for p.at(COMMA) {
			p.errorAndAdvance("Expecting a when-condition")
		}
		p.parseWhenCondition()
		if !p.at(COMMA) {
			break
		}
		p.advance()
		if p.at(ARROW) {
			break
		}
	}
	p.parseWhenEntryGuardOrSuggest()
	p.expectRS(ARROW, "Expecting '->'", WHEN_CONDITION_RECOVERY_SET)
	if p.atSet(WHEN_CONDITION_RECOVERY_SET) {
		p.error("Expecting an element")
	} else {
		p.parseControlStructureBody()
	}
	// SEMI is consumed in parseWhenEntry
}

// whenCondition : expression | ("in" | "!in") expression | ("is" | "!is") isRHS
func (p *Parser) parseWhenCondition() {
	condition := p.mark()
	p.b.disableNewlines()
	switch p.tt() {
	case IN_KEYWORD, NOT_IN:
		mark := p.mark()
		p.advance()
		p.b.done(mark, OPERATION_REFERENCE)
		if p.atSet(WHEN_CONDITION_RECOVERY_SET_WITH_ARROW) {
			p.error("Expecting an element")
		} else {
			p.parseExpression()
		}
		p.b.done(condition, WHEN_CONDITION_IN_RANGE)
	case IS_KEYWORD, NOT_IS:
		p.advance()
		if p.atSet(WHEN_CONDITION_RECOVERY_SET_WITH_ARROW) {
			p.error("Expecting a type")
		} else {
			p.parseTypeRef()
		}
		p.b.done(condition, WHEN_CONDITION_IS_PATTERN)
	case RBRACE, ELSE_KEYWORD, ARROW, DOT:
		p.error("Expecting an expression, is-condition or in-condition")
		p.b.done(condition, WHEN_CONDITION_EXPRESSION)
	default:
		p.parseExpression()
		p.b.done(condition, WHEN_CONDITION_EXPRESSION)
	}
	p.b.restoreNewlinesState()
}

func (p *Parser) parseWhenEntryGuardOrSuggest() {
	if p.at(ANDAND) {
		p.errorUntil("Unexpected '&&', use 'if' to introduce additional conditions; see https://kotl.in/guards-in-when", NewTokenSet(LBRACE, RBRACE, ARROW))
	} else if p.at(IF_KEYWORD) {
		p.parseWhenEntryGuard()
	}
}

// whenEntryGuard : "if" expression
func (p *Parser) parseWhenEntryGuard() {
	guard := p.mark()
	p.advance()
	p.parseExpression()
	p.b.done(guard, WHEN_ENTRY_GUARD)
}

// arrayAccess : "[" element{","} "]"
func (p *Parser) parseArrayAccess() {
	p.parseAsCollectionLiteralExpression(INDICES, false, "Expecting an index element")
}

// collectionLiteral : "[" element{","}? "]"
func (p *Parser) parseCollectionLiteralExpression() {
	p.parseAsCollectionLiteralExpression(COLLECTION_LITERAL_EXPRESSION, true, "Expecting an element")
}

func (p *Parser) parseAsCollectionLiteralExpression(nodeType Kind, canBeEmpty bool, missingElementErrorMessage string) {
	inner := p.mark()
	p.b.disableNewlines()
	p.advance() // LBRACKET
	if !canBeEmpty && p.at(RBRACKET) {
		p.error(missingElementErrorMessage)
	} else {
		p.parseInnerExpressions(missingElementErrorMessage)
	}
	p.expectMsg(RBRACKET, "Expecting ']'")
	p.b.restoreNewlinesState()
	p.b.done(inner, nodeType)
}

func (p *Parser) parseInnerExpressions(missingElementErrorMessage string) {
	for {
		if p.at(RBRACKET) {
			break
		}
		p.parseExpressionWithMessage(missingElementErrorMessage)
		if !p.at(COMMA) {
			break
		}
		p.advance()
	}
}

func (p *Parser) parseContractDescriptionBlock() {
	p.advance() // CONTRACT_KEYWORD
	p.parseContractEffectList()
}

func (p *Parser) parseContractEffectList() {
	block := p.mark()
	p.expectMsg(LBRACKET, "Expecting '['")
	p.b.enableNewlines()
	p.parseContractEffects()
	p.expectMsg(RBRACKET, "Expecting ']'")
	p.b.restoreNewlinesState()
	p.b.done(block, CONTRACT_EFFECT_LIST)
}

func (p *Parser) parseContractEffects() {
	for {
		if p.at(COMMA) {
			p.errorAndAdvance("Expecting a contract effect")
		}
		if p.at(RBRACKET) {
			break
		}
		effect := p.mark()
		p.parseExpression()
		p.b.done(effect, CONTRACT_EFFECT)
		if !p.at(COMMA) {
			break
		}
		p.advance()
	}
}

// SimpleName
func (p *Parser) parseSimpleNameExpression() {
	simpleName := p.mark()
	p.expectMsg(IDENTIFIER, "Expecting an identifier")
	p.b.done(simpleName, REFERENCE_EXPRESSION)
}

// modifiers declarationRest
func (p *Parser) parseLocalDeclaration(rollbackIfDefinitelyNotExpression, isScriptTopLevel bool) bool {
	decl := p.mark()
	var detector modifierDetector
	p.parseModifierListFull(&detector, emptySet, true)
	declType := p.parseLocalDeclarationRest(&detector, rollbackIfDefinitelyNotExpression, isScriptTopLevel)
	if declType == kindNone {
		p.b.rollbackTo(decl)
		return false
	}
	// Preceding non-doc comments are not bound to local variables: they likely comment the
	// statements below.
	p.closeDeclarationWithCommentBinders(decl, declType, declType != PROPERTY && declType != DESTRUCTURING_DECLARATION)
	return true
}

// parseFunctionLiteral: without -> it is a block, otherwise a function literal.
func (p *Parser) parseFunctionLiteral(preferBlock, collapse bool) {
	literalExpression := p.mark()
	literal := p.mark()
	p.b.enableNewlines()
	p.advance() // LBRACE
	paramsFound := false
	token := p.tt()
	if token == ARROW {
		// { -> ...}
		m := p.mark()
		p.b.done(m, VALUE_PARAMETER_LIST)
		p.advance()
		paramsFound = true
	} else if token == IDENTIFIER || token == COLON || token == LPAR || token == LBRACKET {
		// A simple name list followed by an ARROW: {a -> ...}, {a, b -> ...}, {(a, b) -> ... }
		rollbackMarker := p.mark()
		nextToken := p.lookahead(1)
		preferParamsToExpressions := nextToken == COMMA || nextToken == COLON
		p.parseFunctionLiteralParameterList()
		if preferParamsToExpressions {
			paramsFound = p.rollbackOrDrop(rollbackMarker, ARROW, "An -> is expected", RBRACE)
		} else {
			paramsFound = p.rollbackOrDropAt(rollbackMarker, ARROW)
		}
	}
	if !paramsFound && preferBlock {
		p.b.drop(literal)
		p.parseStatements(false)
		p.expectMsg(RBRACE, "Expecting '}'")
		p.b.done(literalExpression, BLOCK)
		p.b.restoreNewlinesState()
		return
	}
	// isLazy is always true here (the PSI test data is produced by the lazy parser).
	if collapse {
		p.advanceBalancedBlock()
		p.b.restoreNewlinesState()
		// literal.done(FUNCTION_LITERAL); literalExpression.collapse(LAMBDA_EXPRESSION), then
		// the lazy reparse of the lambda.
		p.reparseLazily(literalExpression, (*Parser).parseLambdaExpression)
		return
	}
	body := p.mark()
	p.parseStatements(false)
	p.b.done(body, BLOCK)
	p.b.setCustomEdgeTokenBinders(body, BinderPrecedingAllComments, BinderTrailingAllComments)
	p.expectMsg(RBRACE, "Expecting '}'")
	p.b.done(literal, FUNCTION_LITERAL)
	p.b.done(literalExpression, LAMBDA_EXPRESSION)
	p.b.restoreNewlinesState()
}

func (p *Parser) rollbackOrDropAt(rollbackMarker Marker, dropAt Kind) bool {
	if p.at(dropAt) {
		p.advance()
		p.b.drop(rollbackMarker)
		return true
	}
	p.b.rollbackTo(rollbackMarker)
	return false
}

func (p *Parser) rollbackOrDrop(rollbackMarker Marker, expected Kind, expectMessage string, validForDrop Kind) bool {
	if p.at(expected) {
		p.advance()
		p.b.drop(rollbackMarker)
		return true
	}
	if p.at(validForDrop) {
		p.b.drop(rollbackMarker)
		p.expectMsg(expected, expectMessage)
		return true
	}
	p.b.rollbackTo(rollbackMarker)
	return false
}

// lambdaParameter{","}
// lambdaParameter : variableDeclarationEntry | multipleVariableDeclarations (":" type)?
func (p *Parser) parseFunctionLiteralParameterList() {
	parameterList := p.mark()
	for !p.eof() {
		if p.at(ARROW) {
			break
		}
		parameter := p.mark()
		if p.at(COLON) {
			p.error("Expecting parameter name")
		} else if p.at(LPAR) || p.at(LBRACKET) {
			destructuring := p.mark()
			mode := multiShort
			if p.lookahead(1) == VAL_KEYWORD {
				mode = multiFullValOnly
			}
			// No var in lambda parameter destructuring.
			p.parseMultiDeclarationEntry(TOKEN_SET_TO_FOLLOW_AFTER_DESTRUCTURING_DECLARATION_IN_LAMBDA,
				TOKEN_SET_TO_FOLLOW_AFTER_DESTRUCTURING_DECLARATION_IN_LAMBDA_RECOVERY, mode)
			p.b.done(destructuring, DESTRUCTURING_DECLARATION)
		} else {
			p.expectRS(IDENTIFIER, "Expecting parameter name", ARROW_SET)
		}
		if p.at(COLON) {
			p.advance()
			p.parseTypeRefWithRecovery(ARROW_COMMA_SET)
		}
		p.b.done(parameter, VALUE_PARAMETER)
		if p.at(ARROW) {
			break
		} else if p.at(COMMA) {
			p.advance()
		} else {
			p.error("Expecting '->' or ','")
			break
		}
	}
	p.b.done(parameterList, VALUE_PARAMETER_LIST)
}

// expressions : SEMI* statement{SEMI+} SEMI*
// parseStatements is guarded against nesting deeper than MaxNesting.
func (p *Parser) parseStatements(isScriptTopLevel bool) {
	p.enterNesting()
	p.parseStatementsUnguarded(isScriptTopLevel)
	p.leaveNesting()
}

func (p *Parser) parseStatementsUnguarded(isScriptTopLevel bool) {
	for p.at(SEMICOLON) {
		p.advance()
	}
	for !p.eof() && !p.at(RBRACE) {
		if !p.atSet(STATEMENT_FIRST) {
			p.errorAndAdvance("Expecting an element")
		}
		if p.atSet(STATEMENT_FIRST) {
			p.parseStatement(isScriptTopLevel)
		}
		if p.at(SEMICOLON) {
			for p.at(SEMICOLON) {
				p.advance()
			}
		} else if p.at(RBRACE) {
			break
		} else if !isScriptTopLevel && !p.b.newlineBeforeCurrentToken() {
			const severalStatementsError = "Unexpected tokens (use ';' to separate expressions on the same line)"
			if p.atSet(STATEMENT_NEW_LINE_QUICK_RECOVERY_SET) {
				p.error(severalStatementsError)
			} else {
				p.errorUntil(severalStatementsError, NewTokenSet(EOL_OR_SEMICOLON, LBRACE, RBRACE))
			}
		}
	}
}

// statement : declaration | blockLevelExpression
func (p *Parser) parseStatement(isScriptTopLevel bool) {
	if p.parseLocalDeclaration(false, isScriptTopLevel) {
		return
	}
	switch {
	case !p.atSet(EXPRESSION_FIRST):
		p.errorAndAdvance("Expecting a statement")
	case isScriptTopLevel:
		scriptInitializer := p.mark()
		p.parseBlockLevelExpression()
		p.b.done(scriptInitializer, SCRIPT_INITIALIZER)
	default:
		p.parseBlockLevelExpression()
	}
}

// blockLevelExpression : annotations + ("\n")+ expression
// parseBlockLevelExpression is guarded against nesting deeper than MaxNesting.
func (p *Parser) parseBlockLevelExpression() {
	p.enterNesting()
	p.parseBlockLevelExpressionUnguarded()
	p.leaveNesting()
}

func (p *Parser) parseBlockLevelExpressionUnguarded() {
	if p.at(AT) {
		expression := p.mark()
		p.parseAnnotations(annDefault)
		if !p.b.newlineBeforeCurrentToken() {
			p.b.rollbackTo(expression)
			p.parseExpression()
			return
		}
		p.parseBlockLevelExpression()
		p.b.done(expression, ANNOTATED_EXPRESSION)
		return
	}
	p.parseExpression()
}

// declaration : function | property | extension | class | typeAlias | object
func (p *Parser) parseLocalDeclarationRest(detector *modifierDetector, failIfDefinitelyNotExpression, isScriptTopLevel bool) Kind {
	keywordToken := p.tt()
	if failIfDefinitelyNotExpression {
		if keywordToken != FUN_KEYWORD {
			return kindNone
		}
		return p.parseFunction(true)
	}
	if keywordToken == OBJECT_KEYWORD {
		// An object expression at a statement position (`object : Thread() {}`) is an expression.
		if la := p.lookahead(1); la == COLON || la == LBRACE {
			return kindNone
		}
	}
	mode := declLocal
	if isScriptTopLevel {
		mode = declScriptToplevel
	}
	return p.parseCommonDeclaration(detector, nameRequired, mode)
}

// doWhile : "do" element "while" "(" element ")"
func (p *Parser) parseDoWhile() {
	loop := p.mark()
	p.advance() // DO_KEYWORD
	if !p.at(WHILE_KEYWORD) {
		p.parseLoopBody()
	}
	if p.expectMsg(WHILE_KEYWORD, "Expecting 'while' followed by a post-condition") {
		p.parseCondition()
	}
	p.b.done(loop, DO_WHILE)
}

// while : "while" "(" element ")" element
func (p *Parser) parseWhile() {
	loop := p.mark()
	p.advance() // WHILE_KEYWORD
	p.parseCondition()
	p.parseLoopBody()
	p.b.done(loop, WHILE)
}

// for : "for" "(" annotations ("val" | "var")? (multipleVariableDeclarations |
//
//	variableDeclarationEntry) "in" expression ")" expression
func (p *Parser) parseFor() {
	loop := p.mark()
	p.advance() // FOR_KEYWORD
	if p.expectRS(LPAR, "Expecting '(' to open a loop range", EXPRESSION_FIRST) {
		p.b.disableNewlines()
		if !p.at(RPAR) {
			parameter := p.mark()
			if !p.at(IN_KEYWORD) {
				p.parseModifierList(IN_KEYWORD_R_PAR_COLON_SET)
			}
			if p.at(VAL_KEYWORD) || p.at(VAR_KEYWORD) {
				p.advance()
			}
			if p.at(LPAR) || p.at(LBRACKET) {
				destructuring := p.mark()
				mode := multiShort
				if p.lookahead(1) == VAL_KEYWORD {
					mode = multiFullValOnly
				}
				// No var in a destructured loop parameter.
				p.parseMultiDeclarationEntry(IN_KEYWORD_L_BRACE_SET, IN_KEYWORD_L_BRACE_RECOVERY_SET, mode)
				p.b.done(destructuring, DESTRUCTURING_DECLARATION)
			} else {
				p.expectRS(IDENTIFIER, "Expecting a variable name", COLON_IN_KEYWORD_SET)
				if p.at(COLON) {
					p.advance()
					p.parseTypeRefWithRecovery(IN_KEYWORD_SET)
				}
			}
			p.b.done(parameter, VALUE_PARAMETER)
			if p.expectRS(IN_KEYWORD, "Expecting 'in'", L_PAR_L_BRACE_R_PAR_SET) {
				rng := p.mark()
				p.parseExpression()
				p.b.done(rng, LOOP_RANGE)
			}
		} else {
			p.error("Expecting a variable name")
		}
		p.expectNoAdvance(RPAR, "Expecting ')'")
		p.b.restoreNewlinesState()
	}
	p.parseLoopBody()
	p.b.done(loop, FOR)
}

func (p *Parser) parseControlStructureBody() {
	if !p.parseAnnotatedLambda(true) {
		p.parseBlockLevelExpression()
	}
}

// element
func (p *Parser) parseLoopBody() {
	body := p.mark()
	if !p.at(SEMICOLON) {
		p.parseControlStructureBody()
	}
	p.b.done(body, BODY)
}

// try : "try" block catchBlock* finallyBlock?
// catchBlock : "catch" "(" annotations SimpleName ":" userType ")" block
// finallyBlock : "finally" block
func (p *Parser) parseTry() {
	tryExpression := p.mark()
	p.advance() // TRY_KEYWORD
	p.parseBlock(true)
	catchOrFinally := false
	for p.at(CATCH_KEYWORD) {
		catchOrFinally = true
		catchBlock := p.mark()
		p.advance() // CATCH_KEYWORD
		if p.atSet(TRY_CATCH_RECOVERY_TOKEN_SET) {
			p.error("Expecting exception variable declaration")
		} else {
			parameters := p.mark()
			p.expectRS(LPAR, "Expecting '('", TRY_CATCH_RECOVERY_TOKEN_SET)
			if !p.atSet(TRY_CATCH_RECOVERY_TOKEN_SET) {
				p.parseValueParameter(true)
				if p.at(COMMA) {
					p.advance() // trailing comma
				}
				p.expectRS(RPAR, "Expecting ')'", TRY_CATCH_RECOVERY_TOKEN_SET)
			} else {
				p.error("Expecting exception variable declaration")
			}
			p.b.done(parameters, VALUE_PARAMETER_LIST)
		}
		if p.at(LBRACE) {
			p.parseBlock(true)
		} else {
			p.error("Expecting a block: { ... }")
		}
		p.b.done(catchBlock, CATCH)
	}
	if p.at(FINALLY_KEYWORD) {
		catchOrFinally = true
		finallyBlock := p.mark()
		p.advance()
		p.parseBlock(true)
		p.b.done(finallyBlock, FINALLY)
	}
	if !catchOrFinally {
		p.error("Expecting 'catch' or 'finally'")
	}
	p.b.done(tryExpression, TRY)
}

// if : "if" "(" element ")" element SEMI? ("else" element)?
func (p *Parser) parseIf() {
	marker := p.mark()
	p.advance() // IF_KEYWORD
	p.parseCondition()
	thenBranch := p.mark()
	if !p.at(ELSE_KEYWORD) && !p.at(SEMICOLON) {
		p.parseControlStructureBody()
	}
	if p.at(SEMICOLON) && p.lookahead(1) == ELSE_KEYWORD {
		p.advance()
	}
	p.b.done(thenBranch, THEN)
	// The arrow lookahead keeps a when entry like "else -> " out.
	if p.at(ELSE_KEYWORD) && p.lookahead(1) != ARROW {
		p.advance()
		elseBranch := p.mark()
		if !p.at(SEMICOLON) {
			p.parseControlStructureBody()
		}
		p.b.done(elseBranch, ELSE)
	}
	p.b.done(marker, IF)
}

// "(" element ")"
func (p *Parser) parseCondition() {
	p.b.disableNewlines()
	if p.expectRS(LPAR, "Expecting a condition in parentheses '(...)'", EXPRESSION_FIRST) {
		condition := p.mark()
		p.parseExpression()
		p.b.done(condition, CONDITION)
		p.expectMsg(RPAR, "Expecting ')")
	}
	p.b.restoreNewlinesState()
}

// "continue" getEntryPoint? | "break" getEntryPoint?
func (p *Parser) parseJump(typ Kind) {
	marker := p.mark()
	p.advance() // BREAK_KEYWORD or CONTINUE_KEYWORD
	p.parseLabelReferenceWithNoWhitespace()
	p.b.done(marker, typ)
}

// "return" getEntryPoint? element?
func (p *Parser) parseReturn() {
	returnExpression := p.mark()
	p.advance() // RETURN_KEYWORD
	p.parseLabelReferenceWithNoWhitespace()
	if p.atSet(EXPRESSION_FIRST) && !p.at(EOL_OR_SEMICOLON) {
		p.parseExpression()
	}
	p.b.done(returnExpression, RETURN)
}

// labelReference?
func (p *Parser) parseLabelReferenceWithNoWhitespace() {
	if p.at(AT) && !p.b.newlineBeforeCurrentToken() {
		if WHITE_SPACE_OR_COMMENT.Contains(p.b.rawLookup(-1)) {
			p.error("There should be no space or comments before '@' in label reference")
		}
		p.parseLabelReference()
	}
}

// IDENTIFIER "@"
func (p *Parser) parseLabelDefinition() {
	labelWrap := p.mark()
	mark := p.mark()
	if p.at(AT) {
		p.errorAndAdvance("Expecting identifier before '@' in label definition")
		p.b.drop(labelWrap)
		p.b.drop(mark)
		return
	}
	p.advance() // IDENTIFIER
	p.advance() // AT
	p.b.done(mark, LABEL)
	p.b.done(labelWrap, LABEL_QUALIFIER)
}

// "@" IDENTIFIER
func (p *Parser) parseLabelReference() {
	labelWrap := p.mark()
	mark := p.mark()
	if p.b.rawLookup(1) != IDENTIFIER {
		p.errorAndAdvance("Label must be named") // AT
		p.b.drop(labelWrap)
		p.b.drop(mark)
		return
	}
	p.advance() // AT
	p.advance() // IDENTIFIER
	p.b.done(mark, LABEL)
	p.b.done(labelWrap, LABEL_QUALIFIER)
}

// "throw" element
func (p *Parser) parseThrow() {
	marker := p.mark()
	p.advance()
	p.parseExpression()
	p.b.done(marker, THROW)
}

// "(" expression ")"
func (p *Parser) parseParenthesizedExpression() {
	mark := p.mark()
	p.b.disableNewlines()
	p.advance() // LPAR
	if p.at(RPAR) {
		p.error("Expecting an expression")
	} else {
		p.parseExpression()
	}
	p.expectMsg(RPAR, "Expecting ')'")
	p.b.restoreNewlinesState()
	p.b.done(mark, PARENTHESIZED)
}

// "this" label?
func (p *Parser) parseThisExpression() {
	mark := p.mark()
	thisReference := p.mark()
	p.advance()
	p.b.done(thisReference, REFERENCE_EXPRESSION)
	p.parseLabelReferenceWithNoWhitespace()
	p.b.done(mark, THIS_EXPRESSION)
}

// "super" ("<" type ">")? label?
func (p *Parser) parseSuperExpression() {
	mark := p.mark()
	superReference := p.mark()
	p.advance()
	p.b.done(superReference, REFERENCE_EXPRESSION)
	if p.at(LT) {
		// "super < foo" or "super<foo>": backtrack.
		supertype := p.mark()
		p.b.disableNewlines()
		p.advance() // LT
		p.parseTypeRef()
		if p.at(GT) {
			p.advance()
			p.b.drop(supertype)
		} else {
			p.b.rollbackTo(supertype)
		}
		p.b.restoreNewlinesState()
	}
	p.parseLabelReferenceWithNoWhitespace()
	p.b.done(mark, SUPER_EXPRESSION)
}

// valueArguments : "(" (SimpleName "=")? "*"? element{","} ")"
func (p *Parser) parseValueArgumentList() {
	list := p.mark()
	p.b.disableNewlines()
	if p.expectRS(LPAR, "Expecting an argument list", EXPRESSION_FOLLOW) {
		if !p.at(RPAR) {
			for {
				p.parseValueArgument()
				if p.at(COLON) && p.lookahead(1) == IDENTIFIER {
					p.errorAndAdvanceN("Unexpected type specification", 2)
				}
				if !p.at(COMMA) {
					if p.atSet(EXPRESSION_FIRST) {
						p.error("Expecting ','")
						continue
					}
					break
				}
				p.advance()
				if p.at(RPAR) {
					break
				}
			}
		}
		p.expectRS(RPAR, "Expecting ')'", EXPRESSION_FOLLOW)
	}
	p.b.restoreNewlinesState()
	p.b.done(list, VALUE_ARGUMENT_LIST)
}

// (SimpleName "=")? "*"? element
func (p *Parser) parseValueArgument() {
	argument := p.mark()
	if p.at(IDENTIFIER) && p.lookahead(1) == EQ {
		argName := p.mark()
		reference := p.mark()
		p.advance()
		p.b.done(reference, REFERENCE_EXPRESSION)
		p.b.done(argName, VALUE_ARGUMENT_NAME)
		p.advance() // EQ
	}
	if p.at(MUL) {
		p.advance()
	}
	p.parseExpressionWithMessage("Expecting an argument")
	p.b.done(argument, VALUE_ARGUMENT)
}

// "object" (":" delegationSpecifier{","})? classBody. The body is not optional because of
// foo(object : A, B); object expressions keep the regular parsing of primary constructor
// modifiers on the next line.
func (p *Parser) parseObjectLiteral() {
	literal := p.mark()
	declaration := p.mark()
	p.parseObject(nameProhibited, false, declMemberOrToplevel)
	p.b.done(declaration, OBJECT_DECLARATION)
	p.b.done(literal, OBJECT_LITERAL)
}

func (p *Parser) parseOneTokenExpression(typ Kind) {
	mark := p.mark()
	p.advance()
	p.b.done(mark, typ)
}

func (p *Parser) interruptedWithNewLine() bool {
	return !ALLOW_NEWLINE_OPERATIONS.Contains(p.tt()) && p.b.newlineBeforeCurrentToken()
}
