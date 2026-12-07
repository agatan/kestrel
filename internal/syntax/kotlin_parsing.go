package syntax

// Port of KotlinParsing.java via crates/kestrel_syntax/src/parsing/kotlin_parsing.rs.

type nameParsingMode uint8

const (
	nameRequired nameParsingMode = iota
	nameAllowed
	nameProhibited
)

type declarationParsingMode uint8

const (
	declMemberOrToplevel declarationParsingMode = iota
	declLocal
	declScriptToplevel
)

func (m declarationParsingMode) destructuringAllowed() bool       { return m != declMemberOrToplevel }
func (m declarationParsingMode) accessorsAllowed() bool           { return m != declLocal }
func (m declarationParsingMode) canBeEnumUsedAsSoftKeyword() bool { return m == declMemberOrToplevel }

type multiDeclarationMode uint8

const (
	multiShort multiDeclarationMode = iota
	multiFull
	multiFullValOnly
)

type parseEnumEntryResult uint8

const (
	enumEntryFailed parseEnumEntryResult = iota
	enumEntryNoDelimiter
	enumEntryCommaDelimiter
	enumEntrySemicolonDelimiter
)

type propertyComponentKind uint8

const (
	componentGet propertyComponentKind = iota
	componentSet
	componentField
)

type modifierDetector struct {
	enumDetected, companionDetected bool
}

func (d *modifierDetector) consume(item Kind) {
	if item == ENUM_KEYWORD {
		d.enumDetected = true
	} else if item == COMPANION_KEYWORD {
		d.companionDetected = true
	}
}

type annotationParsingMode uint8

const (
	annDefault annotationParsingMode = iota
	annFileAnnotationsBeforePackage
	annFileAnnotationsWhenPackageOmitted
	annTypeContext
	annWithSignificantWhitespaceBeforeArguments
	annWithSignificantWhitespaceBeforeArgumentsNoContext
	annNoAnnotationsNoContext
)

// (isFileAnnotationParsingMode, allowAnnotations, allowContextList, typeContext,
// withSignificantWhitespaceBeforeArguments)
var annFlags = [...][5]bool{
	annDefault:                                           {false, true, true, false, false},
	annFileAnnotationsBeforePackage:                      {true, true, false, false, false},
	annFileAnnotationsWhenPackageOmitted:                 {true, true, false, false, false},
	annTypeContext:                                       {false, true, false, true, false},
	annWithSignificantWhitespaceBeforeArguments:          {false, true, true, true, true},
	annWithSignificantWhitespaceBeforeArgumentsNoContext: {false, true, false, true, true},
	annNoAnnotationsNoContext:                            {false, false, false, false, false},
}

func (m annotationParsingMode) isFileAnnotationParsingMode() bool { return annFlags[m][0] }
func (m annotationParsingMode) allowAnnotations() bool            { return annFlags[m][1] }
func (m annotationParsingMode) allowContextList() bool            { return annFlags[m][2] }
func (m annotationParsingMode) typeContext() bool                 { return annFlags[m][3] }
func (m annotationParsingMode) withSignificantWhitespaceBeforeArguments() bool {
	return annFlags[m][4]
}

// parameterParser is the `Supplier<Boolean> parseParameter` argument of valueParameterLoop.
type parameterParser struct {
	// valueParameterOrTypeRef when false: valueParameterList.
	list                   bool
	inFunctionType         bool
	isFunctionTypeContents bool
	typeRequired           bool
}

// lastDotAfterReceiverLParPattern
func receiverTerminatorLookFor(p *Parser, topLevel bool) bool {
	return (topLevel || !p.atSet(RECEIVER_TYPE_TERMINATORS)) && p.atSet(RECEIVER_TYPE_TERMINATORS)
}

func lparPatternStopAt(p *Parser, topLevel bool) bool {
	if topLevel && p.atSet(DEFINITELY_OUT_OF_RECEIVER_SET) {
		return true
	}
	return topLevel && !p.at(QUEST) && !p.at(LPAR) && !p.at(RPAR)
}

// lastDotAfterReceiverNotLParPattern
func notLparPatternStopAt(p *Parser, topLevel bool) bool {
	if topLevel && (p.atSet(DEFINITELY_OUT_OF_RECEIVER_SET) || p.at(LPAR)) {
		return true
	}
	if topLevel && p.at(IDENTIFIER) {
		la := p.lookahead(1)
		return la != LT && la != DOT && la != SAFE_ACCESS && la != QUEST && la != ERROR_SAFE_ACCESS && la != OR
	}
	return false
}

// kotlinFile : preamble toplevelObject* [eof]
func (p *Parser) parseFile() {
	fileMarker := p.mark()
	p.parsePreamble()
	for !p.eof() {
		p.parseTopLevelDeclaration()
	}
	p.checkUnclosedBlockComment()
	p.b.done(fileMarker, KT_FILE)
}

func (p *Parser) checkUnclosedBlockComment() {
	if BLOCK_DOC_COMMENT_SET.Contains(p.b.rawLookup(-1)) {
		startOffset := p.b.rawTokenTypeStart(-1)
		endOffset := p.b.rawTokenTypeStart(0)
		chars := p.b.text[startOffset:endOffset]
		if !(len(chars) > 2 && chars[len(chars)-2] == '*' && chars[len(chars)-1] == '/') {
			marker := p.b.mark()
			p.b.errorMarker(marker, "Unclosed comment")
			p.b.setCustomEdgeTokenBinders(marker, BinderGreedyRight, binderNone)
		}
	}
}

func (p *Parser) parseLambdaExpression() { p.parseFunctionLiteral(false, false) }

func (p *Parser) parseBlockExpression() { p.parseBlock(false) }

func (p *Parser) parseScript() {
	fileMarker := p.mark()
	p.parsePreamble()
	scriptMarker := p.mark()
	blockMarker := p.mark()
	p.parseStatements(true)
	p.checkForUnexpectedSymbols()
	p.b.done(blockMarker, BLOCK)
	p.b.setCustomEdgeTokenBinders(blockMarker, BinderPrecedingAll, BinderTrailingAll)
	p.b.done(scriptMarker, SCRIPT)
	p.b.setCustomEdgeTokenBinders(scriptMarker, BinderPrecedingAll, BinderTrailingAll)
	p.b.done(fileMarker, KT_FILE)
}

func (p *Parser) checkForUnexpectedSymbols() {
	for !p.eof() {
		p.errorAndAdvance("Unexpected symbol")
	}
}

const kindNone = LAST

const noMarker = ^Marker(0)

var emptySet TokenSet

// preamble : fileAnnotationList? packageDirective? import*
func (p *Parser) parsePreamble() {
	firstEntry := p.mark()
	p.parseFileAnnotationList(annFileAnnotationsBeforePackage)
	// packageDirective : modifiers "package" SimpleName{"."} SEMI?
	packageDirective := p.mark()
	p.parseModifierList(emptySet)
	if p.at(PACKAGE_KEYWORD) {
		p.advance()
		p.parsePackageName()
		p.b.drop(firstEntry)
		p.consumeIf(SEMICOLON)
		p.b.done(packageDirective, PACKAGE_DIRECTIVE)
	} else {
		// Without a package directive, non-file annotations at the beginning of the file are not
		// errors: roll back and reparse the file annotation list.
		p.b.rollbackTo(firstEntry)
		p.parseFileAnnotationList(annFileAnnotationsWhenPackageOmitted)
		packageDirective = p.mark()
		p.b.done(packageDirective, PACKAGE_DIRECTIVE)
		// Skip everything but a shebang comment so that comments at the start of the file bind
		// to the first declaration.
		p.b.setCustomEdgeTokenBinders(packageDirective, BinderBindFirstShebangWithWhitespaceOnly, binderNone)
	}
	p.parseImportDirectives()
}

// SimpleName{"."}
func (p *Parser) parsePackageName() {
	qualifiedExpression := p.mark()
	simpleName := true
	for {
		if p.b.newlineBeforeCurrentToken() {
			rs := PACKAGE_NAME_RECOVERY_SET
			p.errorWithRecovery("Package name must be a '.'-separated identifier list placed on a single line", &rs)
			break
		}
		if p.at(DOT) {
			p.advance()
			p.b.errorMarker(qualifiedExpression, "Package name must be a '.'-separated identifier list")
			qualifiedExpression = p.mark()
			continue
		}
		nsName := p.mark()
		simpleNameFound := p.expectRS(IDENTIFIER, "Package name must be a '.'-separated identifier list", PACKAGE_NAME_RECOVERY_SET)
		if simpleNameFound {
			p.b.done(nsName, REFERENCE_EXPRESSION)
		} else {
			p.b.drop(nsName)
		}
		if !simpleName {
			preceding := p.b.precede(qualifiedExpression)
			p.b.done(qualifiedExpression, DOT_QUALIFIED_EXPRESSION)
			qualifiedExpression = preceding
		}
		if p.at(DOT) {
			p.advance()
			if simpleName && !simpleNameFound {
				p.b.drop(qualifiedExpression)
				qualifiedExpression = p.mark()
			} else {
				simpleName = false
			}
		} else {
			break
		}
	}
	p.b.drop(qualifiedExpression)
}

// import : "import" SimpleName{"."} ("." "*" | "as" SimpleName)? SEMI?
func (p *Parser) parseImportDirective() {
	importDirective := p.mark()
	p.advance() // IMPORT_KEYWORD
	if p.closeImportWithErrorIfNewline(importDirective, noMarker, "Expecting qualified name") {
		return
	}
	if !p.at(IDENTIFIER) {
		err := p.mark()
		p.skipUntil(NewTokenSet(EOL_OR_SEMICOLON))
		p.b.errorMarker(err, "Expecting qualified name")
		p.b.done(importDirective, IMPORT_DIRECTIVE)
		p.consumeIf(SEMICOLON)
		return
	}
	qualifiedName := p.mark()
	reference := p.mark()
	p.advance() // IDENTIFIER
	p.b.done(reference, REFERENCE_EXPRESSION)
	for p.at(DOT) && p.lookahead(1) != MUL {
		p.advance() // DOT
		if p.closeImportWithErrorIfNewline(importDirective, noMarker, "Import must be placed on a single line") {
			p.b.drop(qualifiedName)
			return
		}
		reference = p.mark()
		if p.expectRS(IDENTIFIER, "Qualified name must be a '.'-separated identifier list", IMPORT_RECOVERY_SET) {
			p.b.done(reference, REFERENCE_EXPRESSION)
		} else {
			p.b.drop(reference)
		}
		precede := p.b.precede(qualifiedName)
		p.b.done(qualifiedName, DOT_QUALIFIED_EXPRESSION)
		qualifiedName = precede
	}
	p.b.drop(qualifiedName)
	if p.at(DOT) {
		p.advance() // DOT
		p.advance() // MUL
		if p.at(AS_KEYWORD) {
			as := p.mark()
			p.advance() // AS_KEYWORD
			if p.closeImportWithErrorIfNewline(importDirective, noMarker, "Expecting identifier") {
				p.b.drop(as)
				return
			}
			p.consumeIf(IDENTIFIER)
			p.b.done(as, IMPORT_ALIAS)
			pm := p.b.precede(as)
			p.b.errorMarker(pm, "Cannot rename all imported items to one identifier")
		}
	}
	if p.at(AS_KEYWORD) {
		alias := p.mark()
		p.advance() // AS_KEYWORD
		if p.closeImportWithErrorIfNewline(importDirective, alias, "Expecting identifier") {
			return
		}
		p.expectRS(IDENTIFIER, "Expecting identifier", SEMICOLON_SET)
		p.b.done(alias, IMPORT_ALIAS)
	}
	p.consumeIf(SEMICOLON)
	p.b.done(importDirective, IMPORT_DIRECTIVE)
	p.b.setCustomEdgeTokenBinders(importDirective, binderNone, BinderTrailingComments)
}

func (p *Parser) closeImportWithErrorIfNewline(importDirective, importAlias Marker, errorMessage string) bool {
	if p.b.newlineBeforeCurrentToken() {
		if importAlias != noMarker {
			p.b.done(importAlias, IMPORT_ALIAS)
		}
		p.error(errorMessage)
		p.b.done(importDirective, IMPORT_DIRECTIVE)
		return true
	}
	return false
}

func (p *Parser) parseImportDirectives() {
	importList := p.mark()
	if !p.at(IMPORT_KEYWORD) {
		// Allows comments at the start of the file to bind to the first declaration.
		p.b.setCustomEdgeTokenBinders(importList, BinderDoNotBindAnything, binderNone)
	}
	for p.at(IMPORT_KEYWORD) {
		p.parseImportDirective()
	}
	p.b.done(importList, IMPORT_LIST)
}

// toplevelObject : package | class | extension | function | property | typeAlias | object
func (p *Parser) parseTopLevelDeclaration() {
	if p.at(SEMICOLON) {
		p.advance()
		return
	}
	decl := p.mark()
	var detector modifierDetector
	p.parseModifierListFull(&detector, emptySet, false)
	declType := p.parseCommonDeclaration(&detector, nameRequired, declMemberOrToplevel)
	if declType == kindNone && p.at(LBRACE) {
		p.error("Expecting a top level declaration")
		p.parseBlock(true)
		declType = FUN
	}
	if declType == kindNone && p.at(IMPORT_KEYWORD) {
		p.error("imports are only allowed in the beginning of file")
		p.parseImportDirectives()
		p.b.drop(decl)
	} else if declType != kindNone {
		p.closeDeclarationWithCommentBinders(decl, declType, true)
	} else {
		p.errorAndAdvance("Expecting a top level declaration")
		p.b.drop(decl)
	}
}

// parseCommonDeclaration returns kindNone when no declaration starts here.
func (p *Parser) parseCommonDeclaration(detector *modifierDetector, nameParsingModeForObject nameParsingMode, mode declarationParsingMode) Kind {
	switch p.tt() {
	case CLASS_KEYWORD, INTERFACE_KEYWORD:
		return p.parseClass(detector.enumDetected, true, mode)
	case FUN_KEYWORD:
		return p.parseFunction(false)
	case VAL_KEYWORD, VAR_KEYWORD:
		return p.parseProperty(mode)
	case LPAR, LBRACKET:
		if la := p.lookahead(1); la == VAL_KEYWORD || la == VAR_KEYWORD {
			return p.parseProperty(mode)
		}
		return kindNone
	case TYPE_ALIAS_KEYWORD:
		return p.parseTypeAlias()
	case OBJECT_KEYWORD:
		p.parseObject(nameParsingModeForObject, true, mode)
		return OBJECT_DECLARATION
	case IDENTIFIER:
		if detector.enumDetected && mode.canBeEnumUsedAsSoftKeyword() {
			return p.parseClass(true, false, mode)
		}
	}
	return kindNone
}

// (modifier | annotation)*
func (p *Parser) parseModifierList(noModifiersBefore TokenSet) bool {
	return p.parseModifierListFull(nil, noModifiersBefore, false)
}

func (p *Parser) parseAnnotationsList(noModifiersBefore TokenSet) {
	p.doParseModifierList(nil, emptySet, annDefault, noModifiersBefore, false)
}

// parseModifierListFull feeds modifiers (not annotations) into tokenConsumer when it is not nil.
func (p *Parser) parseModifierListFull(tokenConsumer *modifierDetector, noModifiersBefore TokenSet, localDeclaration bool) bool {
	return p.doParseModifierList(tokenConsumer, MODIFIER_KEYWORDS, annDefault, noModifiersBefore, localDeclaration)
}

func (p *Parser) parseFunctionTypeValueParameterModifierList() {
	p.doParseModifierList(nil, RESERVED_VALUE_PARAMETER_MODIFIER_KEYWORDS, annNoAnnotationsNoContext, NO_MODIFIER_BEFORE_FOR_VALUE_PARAMETER, false)
}

func (p *Parser) parseTypeModifierList() {
	p.doParseModifierList(nil, TYPE_MODIFIER_KEYWORDS, annTypeContext, emptySet, false)
}

func (p *Parser) parseTypeArgumentModifierList() {
	p.doParseModifierList(nil, TYPE_ARGUMENT_MODIFIER_KEYWORDS, annNoAnnotationsNoContext, COMMA_COLON_GT_SET, false)
}

func (p *Parser) doParseModifierListBody(tokenConsumer *modifierDetector, modifierKeywords TokenSet, mode annotationParsingMode, noModifiersBefore TokenSet, localDeclaration bool) bool {
	empty := true
	for !p.eof() {
		if p.at(AT) && mode.allowAnnotations() {
			beforeAnnotation := p.mark()
			parsed := p.parseAnnotationOrList(mode)
			if !parsed && !mode.withSignificantWhitespaceBeforeArguments() {
				p.b.rollbackTo(beforeAnnotation)
				// Try again with significant whitespace.
				newMode := annWithSignificantWhitespaceBeforeArgumentsNoContext
				if mode.allowContextList() {
					newMode = annWithSignificantWhitespaceBeforeArguments
				}
				p.doParseModifierListBody(tokenConsumer, modifierKeywords, newMode, noModifiersBefore, localDeclaration)
				empty = false
				break
			}
			p.b.drop(beforeAnnotation)
		} else if p.at(CONTEXT_KEYWORD) && mode.allowContextList() && p.lookahead(1) == LPAR {
			contextMarker := p.mark()
			if !p.parseContextParameterOrReceiverList(false) && localDeclaration {
				// Roll back the whole context declaration, so that a potential local declaration
				// that is not one can be parsed as a statement.
				p.b.rollbackTo(contextMarker)
				break
			}
			p.b.drop(contextMarker)
		} else if !p.tryParseModifier(tokenConsumer, noModifiersBefore, modifierKeywords) {
			break
		}
		empty = false
	}
	return empty
}

func (p *Parser) doParseModifierList(tokenConsumer *modifierDetector, modifierKeywords TokenSet, mode annotationParsingMode, noModifiersBefore TokenSet, localDeclaration bool) bool {
	list := p.mark()
	empty := p.doParseModifierListBody(tokenConsumer, modifierKeywords, mode, noModifiersBefore, localDeclaration)
	if empty {
		p.b.drop(list)
	} else {
		p.b.done(list, MODIFIER_LIST)
	}
	return !empty
}

func (p *Parser) tryParseModifier(tokenConsumer *modifierDetector, noModifiersBefore, modifierKeywords TokenSet) bool {
	marker := p.mark()
	if p.atSet(modifierKeywords) {
		la := p.lookahead(1)
		if p.at(FUN_KEYWORD) && la != INTERFACE_KEYWORD {
			p.b.rollbackTo(marker)
			return false
		}
		if la != EOF && !noModifiersBefore.Contains(la) {
			tt := p.tt()
			if tokenConsumer != nil {
				tokenConsumer.consume(tt)
			}
			p.advance() // MODIFIER
			p.b.collapse(marker, tt)
			return true
		}
	}
	p.b.rollbackTo(marker)
	return false
}

// contextReceiverList : "context" "(" (contextReceiver{","})+ ")"
// It returns true if it parsed a context with value parameters.
func (p *Parser) parseContextParameterOrReceiverList(inFunctionType bool) bool {
	list := p.mark()
	p.advance() // CONTEXT_KEYWORD
	var noError bool
	if p.lookahead(1) == RPAR {
		p.advance() // LPAR
		p.error("Empty context parameter list")
		p.advance() // RPAR
		noError = false
	} else {
		// Context receivers (deprecated syntax) are an error, but the caller decides whether the
		// whole list is dropped.
		noError = p.valueParameterLoop(inFunctionType, CONTEXT_PARAMETERS_FOLLOW_SET, parameterParser{inFunctionType: inFunctionType})
	}
	p.b.done(list, CONTEXT_PARAMETER_LIST)
	return noError
}

// contextReceiver : label? typeReference
func (p *Parser) parseValueParameterOrTypeRef(inFunctionType bool) bool {
	if p.tryParseValueParameter(true) {
		return true
	}
	contextReceiver := p.mark()
	if !inFunctionType && p.isAtLabelDefinitionOrMissingIdentifier() {
		p.parseLabelDefinition()
	}
	p.parseTypeRef()
	p.b.done(contextReceiver, CONTEXT_RECEIVER)
	return inFunctionType
}

// fileAnnotationList : ("[" "file:" annotationEntry+ "]")*
func (p *Parser) parseFileAnnotationList(mode annotationParsingMode) {
	list := p.mark()
	if p.parseAnnotations(mode) {
		p.b.done(list, FILE_ANNOTATION_LIST)
	} else {
		p.b.drop(list)
	}
}

// annotations : (annotation | annotationList)*
func (p *Parser) parseAnnotations(mode annotationParsingMode) bool {
	if !p.parseAnnotationOrList(mode) {
		return false
	}
	for p.parseAnnotationOrList(mode) {
	}
	return true
}

// annotation : "@" (annotationUseSiteTarget ":")? unescapedAnnotation
// annotationList : "@" (annotationUseSiteTarget ":")? "[" unescapedAnnotation+ "]"
func (p *Parser) parseAnnotationOrList(mode annotationParsingMode) bool {
	if !p.at(AT) {
		return false
	}
	nextRawToken := p.b.rawLookup(1)
	tokenToMatch := nextRawToken
	isTargetedAnnotation := false
	if (nextRawToken == IDENTIFIER || ANNOTATION_TARGETS.Contains(nextRawToken)) && p.lookahead(2) == COLON {
		tokenToMatch = p.lookahead(3)
		isTargetedAnnotation = true
	} else if p.lookahead(1) == COLON {
		// recovery for "@:ann"
		isTargetedAnnotation = true
		tokenToMatch = p.lookahead(2)
	}
	switch {
	case tokenToMatch == IDENTIFIER:
		return p.parseAnnotation(mode)
	case tokenToMatch == LBRACKET:
		return p.parseAnnotationList(mode)
	case isTargetedAnnotation:
		if p.lookahead(1) == COLON {
			p.errorAndAdvanceN("Expected annotation identifier after ':'", 2) // AT, COLON
		} else {
			p.errorAndAdvanceN("Expected annotation identifier after ':'", 3) // AT, target, COLON
		}
	default:
		p.errorAndAdvanceN("Expected annotation identifier after '@'", 1) // AT
	}
	return true
}

func (p *Parser) parseAnnotationList(mode annotationParsingMode) bool {
	annotation := p.mark()
	p.b.disableNewlines()
	p.advance() // AT
	if !p.parseAnnotationTargetIfNeeded(mode) {
		p.b.rollbackTo(annotation)
		p.b.restoreNewlinesState()
		return false
	}
	p.advance() // LBRACKET
	if !p.at(IDENTIFIER) && !p.at(AT) {
		p.error("Expecting a list of annotations")
	} else {
		for p.at(IDENTIFIER) || p.at(AT) {
			if p.at(AT) {
				p.errorAndAdvance("No '@' needed in annotation list")
				continue
			}
			p.parseAnnotation(annDefault)
			for p.at(COMMA) {
				p.errorAndAdvance("No commas needed to separate annotations")
			}
		}
	}
	p.expectMsg(RBRACKET, "Expecting ']' to close the annotation list")
	p.b.restoreNewlinesState()
	p.b.done(annotation, ANNOTATION)
	return true
}

func generateAnnotationTargetErrorMessage(keyword Kind) string {
	return annotationTargetMessages[keyword]
}

// parseAnnotationTargetIfNeeded returns true when the annotation should be parsed further.
func (p *Parser) parseAnnotationTargetIfNeeded(mode annotationParsingMode) bool {
	const expectedTargetBeforeColon = "Expected annotation target before ':'"
	if p.at(COLON) {
		// recovery for "@:ann"
		p.errorAndAdvance(expectedTargetBeforeColon)
		return true
	}
	targetKeyword := kindNone
	if p.atSet(ANNOTATION_TARGETS) {
		targetKeyword = p.tt()
	}
	if mode == annFileAnnotationsWhenPackageOmitted && !(targetKeyword == FILE_KEYWORD && p.lookahead(1) == COLON) {
		return false
	}
	if p.lookahead(1) == COLON && targetKeyword == kindNone && p.at(IDENTIFIER) {
		// recovery for "@fil:ann"
		p.errorAndAdvance(expectedTargetBeforeColon)
		p.advance() // COLON
		return true
	}
	if targetKeyword == kindNone && mode.isFileAnnotationParsingMode() {
		p.parseAnnotationTarget(FILE_KEYWORD)
	} else if targetKeyword != kindNone {
		p.parseAnnotationTarget(targetKeyword)
	}
	return true
}

func (p *Parser) parseAnnotationTarget(keyword Kind) {
	marker := p.mark()
	if !p.expect(keyword) {
		p.error(generateAnnotationTargetErrorMessage(keyword))
		p.b.drop(marker)
	} else {
		p.b.done(marker, ANNOTATION_TARGET)
	}
	if !p.expect(COLON) {
		rs := IDENTIFIER_RBRACKET_LBRACKET_SET
		p.errorWithRecovery(generateAnnotationTargetErrorMessage(keyword), &rs)
	}
}

// annotation : "@" (annotationUseSiteTarget ":")? unescapedAnnotation
// unescapedAnnotation : SimpleName{"."} typeArguments? valueArguments?
func (p *Parser) parseAnnotation(mode annotationParsingMode) bool {
	annotation := p.mark()
	atAt := p.at(AT)
	if atAt {
		p.advance() // AT
	}
	if atAt && !p.parseAnnotationTargetIfNeeded(mode) {
		p.b.rollbackTo(annotation)
		return false
	}
	reference := p.mark()
	typeReference := p.mark()
	p.parseUserType()
	p.b.done(typeReference, TYPE_REFERENCE)
	p.b.done(reference, CONSTRUCTOR_CALLEE)
	p.parseTypeArgumentList()
	if p.at(LPAR) && !VAL_VAR.Contains(p.lookahead(1)) &&
		!(WHITE_SPACE_OR_COMMENT.Contains(p.b.rawLookup(-1)) && mode.withSignificantWhitespaceBeforeArguments()) {
		p.parseValueArgumentList()
		// An annotation on a functional type parsed with the parentheses of the type
		// (`@Anno () -> Unit`), or not parsed (`@Anno (x: Any) -> Unit`): the caller rolls back
		// and parses again with significant whitespace.
		if mode.typeContext() && (p.getLastToken() != RPAR || p.at(ARROW)) {
			p.b.done(annotation, ANNOTATION_ENTRY)
			return false
		}
	}
	p.b.done(annotation, ANNOTATION_ENTRY)
	return true
}

// class : modifiers ("class" | "interface") SimpleName typeParameters? primaryConstructor?
//
//	(":" annotations delegationSpecifier{","})? typeConstraints (classBody? | enumClassBody)
//
// primaryConstructor : (modifiers "constructor")? ("(" functionParameter{","} ")")
// object : "object" SimpleName? primaryConstructor? ":" delegationSpecifier{","}? classBody?
func (p *Parser) parseClassOrObject(object bool, nameMode nameParsingMode, optionalBody, enumClass, expectKindKeyword bool, mode declarationParsingMode) Kind {
	if expectKindKeyword {
		p.advance() // CLASS_KEYWORD, INTERFACE_KEYWORD or OBJECT_KEYWORD
	} else {
		p.error("'class' keyword is expected after 'enum'")
	}
	if nameMode == nameRequired {
		p.expectRS(IDENTIFIER, "Name expected", CLASS_NAME_RECOVERY_SET)
	} else if p.at(IDENTIFIER) {
		if nameMode == nameProhibited {
			p.errorAndAdvance("An object expression cannot bind a name")
		} else {
			p.advance()
		}
	}
	typeParametersDeclared := p.parseTypeParameterList(TYPE_PARAMETER_GT_RECOVERY_SET)
	beforeConstructorModifiers := p.mark()
	primaryConstructorMarker := p.mark()
	statementWithNewlineBeforeConstructorModifiers := mode != declMemberOrToplevel && p.b.newlineBeforeCurrentToken()
	hasConstructorModifiers := p.parseModifierList(emptySet)
	// Modifiers without parentheses after them: the class has ended. The same for local and
	// script top-level classes when the modifiers start on a new line without `constructor`:
	// they likely belong to the next statement.
	if hasConstructorModifiers &&
		(!p.atSet(LPAR_LBRACE_COLON_CONSTRUCTOR_KEYWORD_SET) || statementWithNewlineBeforeConstructorModifiers && !p.at(CONSTRUCTOR_KEYWORD)) {
		p.b.rollbackTo(beforeConstructorModifiers)
		if object {
			return OBJECT_DECLARATION
		}
		return CLASS
	}
	p.b.drop(beforeConstructorModifiers)
	hasConstructorKeyword := p.at(CONSTRUCTOR_KEYWORD)
	if hasConstructorKeyword {
		p.advance()
	}
	if p.at(LPAR) {
		p.parseValueParameterList(false, true, LBRACE_RBRACE_SET)
		p.b.done(primaryConstructorMarker, PRIMARY_CONSTRUCTOR)
	} else if hasConstructorModifiers || hasConstructorKeyword {
		p.b.done(primaryConstructorMarker, PRIMARY_CONSTRUCTOR)
		if hasConstructorKeyword {
			p.error("Expecting primary constructor parameter list")
		} else {
			p.error("Expecting 'constructor' keyword")
		}
	} else {
		p.b.drop(primaryConstructorMarker)
	}
	if p.at(COLON) {
		p.advance()
		p.parseDelegationSpecifierList()
	}
	whereMarker := p.optionalMarker(object)
	p.parseTypeConstraintsGuarded(typeParametersDeclared)
	p.optionalMarkerError(whereMarker, "Where clause is not allowed for objects")
	if p.at(LBRACE) {
		if enumClass {
			p.parseEnumClassBody()
		} else {
			p.parseClassBody()
		}
	} else if !optionalBody {
		fakeBody := p.mark()
		p.error("Expecting a class body")
		p.b.done(fakeBody, CLASS_BODY)
	}
	if object {
		return OBJECT_DECLARATION
	}
	return CLASS
}

func (p *Parser) parseClass(enumClass, expectKindKeyword bool, mode declarationParsingMode) Kind {
	return p.parseClassOrObject(false, nameRequired, true, enumClass, expectKindKeyword, mode)
}

func (p *Parser) parseObject(nameMode nameParsingMode, optionalBody bool, mode declarationParsingMode) {
	p.parseClassOrObject(true, nameMode, optionalBody, false, true, mode)
}

// enumClassBody : "{" enumEntries (";" members)? "}"
func (p *Parser) parseEnumClassBody() {
	if !p.at(LBRACE) {
		return
	}
	body := p.mark()
	p.b.enableNewlines()
	p.advance() // LBRACE
	if !p.parseEnumEntries() && !p.at(RBRACE) {
		p.error("Expecting ';' after the last enum entry or '}' to close enum class body")
	}
	p.parseMembers()
	p.expectMsg(RBRACE, "Expecting '}' to close enum class body")
	p.b.restoreNewlinesState()
	p.b.done(body, CLASS_BODY)
}

// enumEntries : enumEntry{","}?
// It returns true if regular members can follow.
func (p *Parser) parseEnumEntries() bool {
	for !p.eof() && !p.at(RBRACE) {
		switch p.parseEnumEntry() {
		case enumEntryFailed:
			// No enum entries but possibly members after a semicolon.
			if p.at(SEMICOLON) {
				p.advance()
				return true
			}
			return false
		case enumEntryNoDelimiter:
			return false
		case enumEntrySemicolonDelimiter:
			return true
		}
	}
	return false
}

// enumEntry : modifiers SimpleName ("(" arguments ")")? classBody?
func (p *Parser) parseEnumEntry() parseEnumEntryResult {
	entry := p.mark()
	p.parseModifierList(NO_MODIFIERS_BEFORE_FOR_ENUM_ENTRY)
	if !p.atSet(SOFT_KEYWORDS_AT_MEMBER_START) && p.at(IDENTIFIER) {
		p.advance() // IDENTIFIER
		if p.at(LPAR) {
			// A "fake" constructor call tree with an empty type name holds the arguments.
			initializerList := p.mark()
			delegatorSuperCall := p.mark()
			callee := p.mark()
			typeReference := p.mark()
			typ := p.mark()
			referenceExpr := p.mark()
			p.b.done(referenceExpr, ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION)
			p.b.done(typ, USER_TYPE)
			p.b.done(typeReference, TYPE_REFERENCE)
			p.b.done(callee, CONSTRUCTOR_CALLEE)
			p.parseValueArgumentList()
			p.b.done(delegatorSuperCall, SUPER_TYPE_CALL_ENTRY)
			p.b.done(initializerList, INITIALIZER_LIST)
		}
		if p.at(LBRACE) {
			p.parseClassBody()
		}
		commaFound := p.at(COMMA)
		if commaFound {
			p.advance()
		}
		semicolonFound := p.at(SEMICOLON)
		if semicolonFound {
			p.advance()
		}
		p.closeDeclarationWithCommentBinders(entry, ENUM_ENTRY, true)
		switch {
		case semicolonFound:
			return enumEntrySemicolonDelimiter
		case commaFound:
			return enumEntryCommaDelimiter
		}
		return enumEntryNoDelimiter
	}
	p.b.rollbackTo(entry)
	return enumEntryFailed
}

// classBody : ("{" members "}")?
func (p *Parser) parseClassBody() {
	body := p.mark()
	p.b.enableNewlines()
	if p.expectMsg(LBRACE, "Expecting a class body") {
		p.parseMembers()
		p.expectMsg(RBRACE, "Missing '}")
	}
	p.b.restoreNewlinesState()
	p.b.done(body, CLASS_BODY)
}

// members : memberDeclaration*
func (p *Parser) parseMembers() {
	for !p.eof() && !p.at(RBRACE) {
		p.parseMemberDeclaration()
	}
}

// memberDeclaration : modifiers memberDeclaration'
// memberDeclaration' : companionObject | secondaryConstructor | function | property | class
//
//	| extension | typeAlias | anonymousInitializer | object
//
// parseMemberDeclaration is guarded against nesting deeper than MaxNesting.
func (p *Parser) parseMemberDeclaration() {
	p.enterNesting()
	p.parseMemberDeclarationUnguarded()
	p.leaveNesting()
}

func (p *Parser) parseMemberDeclarationUnguarded() {
	if p.at(SEMICOLON) {
		p.advance()
		return
	}
	decl := p.mark()
	isCompanionBlock := p.at(COMPANION_KEYWORD) && p.lookahead(1) == LBRACE
	var detector modifierDetector
	p.parseModifierListFull(&detector, emptySet, false)
	var declType Kind
	if isCompanionBlock {
		declType = p.parseCompanionBlock()
	} else {
		declType = p.parseMemberDeclarationRest(&detector)
	}
	if declType == kindNone {
		p.errorWithRecovery("Expecting member declaration", &emptySet)
		p.b.drop(decl)
	} else {
		p.closeDeclarationWithCommentBinders(decl, declType, true)
	}
}

func (p *Parser) parseMemberDeclarationRest(detector *modifierDetector) Kind {
	nameMode := nameRequired
	if detector.companionDetected {
		nameMode = nameAllowed
	}
	declType := p.parseCommonDeclaration(detector, nameMode, declMemberOrToplevel)
	if declType != kindNone {
		return declType
	}
	switch {
	case p.at(INIT_KEYWORD):
		p.advance() // init
		if p.at(LBRACE) {
			p.parseBlock(true)
		} else {
			m := p.mark()
			p.b.errorMarker(m, "Expecting '{' after 'init'")
		}
		declType = CLASS_INITIALIZER
	case p.at(CONSTRUCTOR_KEYWORD):
		p.parseSecondaryConstructor()
		declType = SECONDARY_CONSTRUCTOR
	case p.at(LBRACE):
		p.error("Expecting member declaration")
		p.parseBlock(true)
		declType = FUN
	}
	return declType
}

func (p *Parser) parseCompanionBlock() Kind {
	p.parseClassBody()
	return COMPANION_BLOCK
}

// secondaryConstructor : modifiers "constructor" valueParameters (":" constructorDelegationCall)? block
// constructorDelegationCall : "this" valueArguments | "super" valueArguments
func (p *Parser) parseSecondaryConstructor() {
	p.advance() // CONSTRUCTOR_KEYWORD
	if p.at(LPAR) {
		p.parseValueParameterList(false, true, VALUE_ARGS_RECOVERY_SET)
	} else {
		rs := VALUE_ARGS_RECOVERY_SET.With(COLON)
		p.errorWithRecovery("Expecting '('", &rs)
	}
	if p.at(COLON) {
		p.advance() // COLON
		delegationCall := p.mark()
		if p.at(THIS_KEYWORD) || p.at(SUPER_KEYWORD) {
			p.parseThisOrSuper()
			p.parseValueArgumentList()
		} else {
			p.error("Expecting a 'this' or 'super' constructor call")
			beforeWrongCallee := noMarker
			if !p.at(LPAR) {
				beforeWrongCallee = p.mark()
				p.advance() // wrong delegation callee
			}
			p.parseValueArgumentList()
			if beforeWrongCallee != noMarker {
				if p.at(LBRACE) {
					p.b.drop(beforeWrongCallee)
				} else {
					p.b.rollbackTo(beforeWrongCallee)
				}
			}
		}
		p.b.done(delegationCall, CONSTRUCTOR_DELEGATION_CALL)
	} else {
		// empty constructor delegation call
		emptyDelegationCall := p.mark()
		m := p.mark()
		p.b.done(m, CONSTRUCTOR_DELEGATION_REFERENCE)
		p.b.done(emptyDelegationCall, CONSTRUCTOR_DELEGATION_CALL)
	}
	if p.at(LBRACE) {
		p.parseBlock(true)
	}
}

func (p *Parser) parseThisOrSuper() {
	mark := p.mark()
	p.advance() // THIS_KEYWORD | SUPER_KEYWORD
	p.b.done(mark, CONSTRUCTOR_DELEGATION_REFERENCE)
}

// typeAlias : modifiers "typealias" SimpleName typeParameters? "=" type
func (p *Parser) parseTypeAlias() Kind {
	p.advance() // TYPE_ALIAS_KEYWORD
	p.expectRS(IDENTIFIER, "Type name expected", LT_EQ_SEMICOLON_TOP_LEVEL_DECLARATION_FIRST_SET)
	p.parseTypeParameterList(TYPE_PARAMETER_GT_RECOVERY_SET)
	if p.at(WHERE_KEYWORD) {
		err := p.mark()
		p.parseTypeConstraints()
		p.b.errorMarker(err, "Type alias parameters can't have bounds")
	}
	p.expectRS(EQ, "Expecting '='", TOP_LEVEL_DECLARATION_FIRST_SEMICOLON_SET)
	p.parseTypeRef()
	p.consumeIf(SEMICOLON)
	return TYPEALIAS
}

// variableDeclarationEntry : SimpleName (":" type)?
// property : modifiers ("val" | "var") typeParameters? (type ".")?
//
//	("(" variableDeclarationEntry{","} ")" | variableDeclarationEntry) typeConstraints
//	("by" | "=" expression SEMI?)? (getter? setter? | setter? getter?) SEMI?
func (p *Parser) parseProperty(mode declarationParsingMode) Kind {
	isShortForm := p.at(VAL_KEYWORD) || p.at(VAR_KEYWORD)
	if isShortForm {
		p.advance()
	}
	typeParametersDeclared := p.at(LT) && p.parseTypeParameterList(IDENTIFIER_EQ_COLON_SEMICOLON_SET)
	p.b.disableJoiningComplexTokens()
	receiver := p.mark()
	receiverTypeDeclared := p.parseReceiverType("property", PROPERTY_NAME_FOLLOW_SET)
	multiDeclaration := p.at(LPAR) || p.at(LBRACKET)
	p.errorIf(receiver, multiDeclaration && receiverTypeDeclared, "Receiver type is not allowed on a destructuring declaration")
	isNameOnTheNextLine := p.eol()
	beforeName := p.mark()
	if multiDeclaration {
		multiDecl := p.mark()
		follow, mm := DESTRUCTURING_PROPERTY_NAME_FOLLOW_SET, multiFull
		if isShortForm {
			follow, mm = PROPERTY_NAME_FOLLOW_SET, multiShort
		}
		p.parseMultiDeclarationEntry(follow, PROPERTY_NAME_FOLLOW_MULTI_DECLARATION_RECOVERY_SET, mm)
		p.errorIf(multiDecl, !mode.destructuringAllowed(), "Destructuring declarations are only allowed for local variables/values")
	} else {
		p.parseFunctionOrPropertyName(receiverTypeDeclared, "property", PROPERTY_NAME_FOLLOW_SET, PROPERTY_NAME_FOLLOW_FUNCTION_OR_PROPERTY_RECOVERY_SET, true)
	}
	p.b.restoreJoiningComplexTokensState()
	noTypeReference := true
	if p.at(COLON) {
		noTypeReference = false
		typ := p.mark()
		p.advance() // COLON
		p.parseTypeRef()
		p.errorIf(typ, multiDeclaration, "Type annotations are not allowed on destructuring declarations")
	}
	p.parseTypeConstraintsGuarded(typeParametersDeclared)
	if !p.parsePropertyDelegateOrAssignment() && isNameOnTheNextLine && noTypeReference && !receiverTypeDeclared {
		// An identifier on the next line of an invalid declaration most likely belongs to the
		// next statement or declaration.
		if !multiDeclaration || isShortForm {
			p.b.rollbackTo(beforeName)
			p.error("Expecting property name or receiver type")
		} else {
			p.b.drop(beforeName)
		}
		if multiDeclaration {
			return DESTRUCTURING_DECLARATION
		}
		return PROPERTY
	}
	p.b.drop(beforeName)
	// kotlinc 2.4.21 parses accessors after member destructuring declarations too
	// (testData/psi/destructuring/ktij23263.txt: "Property getter or setter expected"). The
	// Rust kestrel does not (deviation R2 of docs/GO_REWRITE.md), reproduced only for its oracle.
	if mode.accessorsAllowed() && !(multiDeclaration && p.RustOracleCompat) {
		// Only for non-local properties: in local ones "val a = 1; b" must not be an infix call.
		p.b.enableNewlines()
		hasNewLineWithSemicolon := p.consumeIf(SEMICOLON) && p.b.newlineBeforeCurrentToken()
		p.b.restoreNewlinesState()
		if !hasNewLineWithSemicolon {
			var alreadyRead [3]bool
			for {
				kind, ok := p.parsePropertyComponent(&alreadyRead)
				if !ok {
					break
				}
				alreadyRead[kind] = true
			}
			if !p.atSet(EOL_OR_SEMICOLON_RBRACE_SET) {
				if p.getLastToken() != SEMICOLON {
					p.errorUntil("Property getter or setter expected", DECLARATION_FIRST.Union(NewTokenSet(EOL_OR_SEMICOLON, LBRACE, RBRACE)))
				}
			} else {
				p.consumeIf(SEMICOLON)
			}
		}
	}
	if multiDeclaration {
		return DESTRUCTURING_DECLARATION
	}
	return PROPERTY
}

func (p *Parser) parsePropertyDelegateOrAssignment() bool {
	if p.at(BY_KEYWORD) {
		p.parsePropertyDelegate()
		return true
	}
	if p.at(EQ) {
		p.advance() // EQ
		p.parseExpression()
		return true
	}
	return false
}

// propertyDelegate : "by" expression
func (p *Parser) parsePropertyDelegate() {
	delegate := p.mark()
	p.advance() // BY_KEYWORD
	p.parseExpression()
	p.b.done(delegate, PROPERTY_DELEGATE)
}

// (SimpleName (":" type){","}), e.g. `val (a, b) = foo()`, `(val a: X = aa, var b) = foo()`,
// `val [a, b] = foo()`, `[val a: X, var b] = foo()`.
func (p *Parser) parseMultiDeclarationEntry(follow, recoverySet TokenSet, mode multiDeclarationMode) {
	p.b.disableNewlines()
	isParentheses := p.at(LPAR)
	closingBrace := RBRACKET
	if isParentheses {
		closingBrace = RPAR
	}
	p.advance() // LPAR | LBRACKET
	if !p.atSet(follow) {
		for {
			if p.at(COMMA) {
				p.errorAndAdvance("Expecting a name")
			} else if p.at(closingBrace) {
				// `val () = somethingCall()`
				p.error("Expecting a name")
				break
			}
			property := p.mark()
			switch mode {
			case multiFull:
				if p.at(VAL_KEYWORD) || p.at(VAR_KEYWORD) {
					p.advance()
				} else {
					p.errorWithRecovery("Expecting val or var keyword", &recoverySet)
				}
			case multiFullValOnly:
				if p.at(VAL_KEYWORD) {
					p.advance()
				} else {
					p.errorWithRecovery("Expecting val keyword", &recoverySet)
				}
			case multiShort:
				p.parseModifierList(COMMA_RPAR_RBRACKET_COLON_EQ_SET)
			}
			p.expectRS(IDENTIFIER, "Expecting a name", recoverySet)
			if p.at(COLON) {
				p.advance() // COLON
				p.parseTypeRefWithRecovery(follow)
			}
			// Renaming is only allowed in name-based destructuring.
			if p.at(EQ) && closingBrace == RPAR {
				p.advance()
				p.parseSimpleNameExpression()
			}
			p.b.done(property, DESTRUCTURING_DECLARATION_ENTRY)
			if !p.at(COMMA) {
				break
			}
			p.advance() // COMMA
			if p.at(closingBrace) {
				break
			}
		}
	}
	msg := "Expecting ']'"
	if isParentheses {
		msg = "Expecting ')'"
	}
	p.expectRS(closingBrace, msg, follow)
	p.b.restoreNewlinesState()
}

// propertyComponent : modifiers ("get" | "set") :
//
//	("get" "(" ")" | "set" "(" modifiers parameter ")" | "field") functionBody
func (p *Parser) parsePropertyComponent(notAllowed *[3]bool) (propertyComponentKind, bool) {
	component := p.mark()
	p.parseModifierList(emptySet)
	var kind propertyComponentKind
	switch {
	case p.at(GET_KEYWORD):
		kind = componentGet
	case p.at(SET_KEYWORD):
		kind = componentSet
	case p.at(FIELD_KEYWORD):
		kind = componentField
	default:
		p.b.rollbackTo(component)
		return 0, false
	}
	if notAllowed[kind] {
		p.b.rollbackTo(component)
		return 0, false
	}
	p.advance() // GET_KEYWORD, SET_KEYWORD or FIELD_KEYWORD
	if !p.at(LPAR) && kind != componentField {
		// Account for Jet-114 (val a : int get {...})
		if !p.atSet(ACCESSOR_FIRST_OR_PROPERTY_END) {
			p.errorUntil("Accessor body expected", ACCESSOR_FIRST_OR_PROPERTY_END.Union(NewTokenSet(LBRACE, LPAR, EQ)))
		} else {
			p.closeDeclarationWithCommentBinders(component, PROPERTY_ACCESSOR, true)
			return kind, true
		}
	}
	p.b.disableNewlines()
	if kind != componentField {
		parameterList := p.mark()
		p.expectRS(LPAR, "Expecting '('", RPAR_IDENTIFIER_COLON_LBRACE_EQ_SET)
		if kind == componentSet {
			setterParameter := p.mark()
			p.parseModifierList(COMMA_COLON_RPAR_SET)
			p.expectRS(IDENTIFIER, "Expecting parameter name", RPAR_COLON_LBRACE_EQ_SET)
			if p.at(COLON) {
				p.advance()
				p.parseTypeRef()
			}
			p.b.done(setterParameter, VALUE_PARAMETER)
			if p.at(COMMA) {
				p.advance()
			}
		}
		if !p.at(RPAR) {
			p.errorUntil("Expecting ')'", NewTokenSet(RPAR, COLON, LBRACE, RBRACE, EQ, EOL_OR_SEMICOLON))
		}
		if p.at(RPAR) {
			p.advance()
		}
		p.b.done(parameterList, VALUE_PARAMETER_LIST)
	}
	p.b.restoreNewlinesState()
	if p.at(COLON) {
		p.advance()
		p.parseTypeRef()
	}
	if kind != componentField {
		p.parseFunctionContract()
		p.parseFunctionBody()
	} else if p.at(EQ) {
		p.advance()
		p.parseExpression()
		p.consumeIf(SEMICOLON)
	}
	if kind == componentField {
		p.closeDeclarationWithCommentBinders(component, BACKING_FIELD, true)
	} else {
		p.closeDeclarationWithCommentBinders(component, PROPERTY_ACCESSOR, true)
	}
	return kind, true
}

// function : modifiers "fun" typeParameters? (type ".")? SimpleName typeParameters?
//
//	functionParameters (":" type)? typeConstraints functionBody?
//
// It returns kindNone only when failIfIdentifierExists is set.
func (p *Parser) parseFunction(failIfIdentifierExists bool) Kind {
	p.advance() // FUN_KEYWORD
	// Recovery for `class A { fun| }`
	if p.at(RBRACE) {
		p.error("Function body expected")
		return FUN
	}
	typeParameterListOccurred := false
	if p.at(LT) {
		p.parseTypeParameterList(LBRACKET_LBRACE_RBRACE_LPAR_SET)
		typeParameterListOccurred = true
	}
	p.b.disableJoiningComplexTokens()
	receiverFound := p.parseReceiverType("function", FUNCTION_NAME_FOLLOW_SET)
	if p.at(IDENTIFIER) && failIfIdentifierExists {
		p.b.restoreJoiningComplexTokensState()
		return kindNone
	}
	// A function expression has no name.
	p.parseFunctionOrPropertyName(receiverFound, "function", FUNCTION_NAME_FOLLOW_SET, FUNCTION_NAME_RECOVERY_SET, false)
	p.b.restoreJoiningComplexTokensState()
	if p.at(LT) {
		err := p.mark()
		p.parseTypeParameterList(LPAR_VALUE_PARAMETERS_FOLLOW_SET)
		if typeParameterListOccurred {
			finishIndex := p.b.currentLexeme()
			p.b.rollbackTo(err)
			err = p.mark()
			p.advanceN(finishIndex - p.b.currentLexeme())
			p.b.errorMarker(err, "Only one type parameter list is allowed for a function")
		} else {
			p.b.drop(err)
		}
		typeParameterListOccurred = true
	}
	if p.at(LPAR) {
		p.parseValueParameterList(false, false, VALUE_PARAMETERS_FOLLOW_SET)
	} else {
		p.error("Expecting '('")
	}
	if p.at(COLON) {
		p.advance()
		p.parseTypeRef()
	}
	contractOccurred := p.parseFunctionContract()
	p.parseTypeConstraintsGuarded(typeParameterListOccurred)
	if !contractOccurred {
		p.parseFunctionContract()
	}
	if p.at(SEMICOLON) {
		p.advance()
	} else if p.at(EQ) || p.at(LBRACE) {
		p.parseFunctionBody()
	}
	return FUN
}

// (type "." | annotations)?
func (p *Parser) parseReceiverType(title string, nameFollow TokenSet) bool {
	annotations := p.mark()
	annotationsPresent := p.parseAnnotations(annDefault)
	lastDot := p.lastDotAfterReceiver()
	receiverPresent := lastDot != -1
	if annotationsPresent {
		if receiverPresent {
			p.b.rollbackTo(annotations)
		} else {
			p.b.errorMarker(annotations, "Annotations are not allowed in this position")
		}
	} else {
		p.b.drop(annotations)
	}
	if !receiverPresent {
		return false
	}
	p.withTruncatedBuilder(uint32(lastDot), (*Parser).parseTypeRefWithoutIntersectionsOrUnions)
	if p.atSet(RECEIVER_TYPE_TERMINATORS) {
		p.advance()
	} else {
		p.errorWithRecovery(expectingDotMessages[title], &nameFollow)
	}
	return true
}

func (p *Parser) lastDotAfterReceiver() int64 {
	if p.at(LPAR) {
		pattern := tokenStreamPattern{lookFor: receiverTerminatorLookFor, stopAt: lparPatternStopAt, lastOccurrence: -1}
		return p.matchTokenStreamPredicate(&pattern)
	}
	pattern := tokenStreamPattern{last: true, lookFor: receiverTerminatorLookFor, stopAt: notLparPatternStopAt, lastOccurrence: -1}
	return p.matchTokenStreamPredicate(&pattern)
}

// IDENTIFIER
func (p *Parser) parseFunctionOrPropertyName(receiverFound bool, title string, nameFollow, recoverySet TokenSet, nameRequired bool) {
	if !nameRequired && p.atSet(nameFollow) {
		return // no name
	}
	if p.expect(IDENTIFIER) {
		return
	}
	msg := expectingNameMessages[[2]string{title, boolKey(receiverFound)}]
	p.errorWithRecovery(msg, &recoverySet)
}

// functionBody : block | "=" element
func (p *Parser) parseFunctionBody() {
	switch {
	case p.at(LBRACE):
		p.parseBlock(true)
	case p.at(EQ):
		p.advance()
		p.parseExpression()
		p.consumeIf(SEMICOLON)
	default:
		p.error("Expecting function body")
	}
}

// block : "{" (expressions)* "}"
func (p *Parser) parseBlock(collapse bool) {
	lazyBlock := p.mark()
	p.b.enableNewlines()
	hasOpeningBrace := p.expectMsg(LBRACE, "Expecting '{' to open a block")
	// isLazy is always true here (the PSI test data is produced by the lazy parser).
	canCollapse := collapse && hasOpeningBrace
	if canCollapse {
		p.advanceBalancedBlock()
	} else {
		p.parseStatements(false)
		p.expectMsg(RBRACE, "Expecting '}'")
	}
	p.b.restoreNewlinesState()
	if canCollapse {
		// lazyBlock.collapse(BLOCK), then the lazy reparse of its contents.
		p.reparseLazily(lazyBlock, (*Parser).parseBlockExpression)
	} else {
		p.b.done(lazyBlock, BLOCK)
	}
}

func (p *Parser) advanceBalancedBlock() {
	// Only used before the lazy reparse rolls the element back, so the builder can jump.
	if p.b.skipBalancedBlock() {
		return
	}
	braceCount := 1
	for !p.eof() {
		if p._at(LBRACE) {
			braceCount++
		} else if p._at(RBRACE) {
			braceCount--
		}
		p.advance()
		if braceCount == 0 {
			break
		}
	}
}

// delegationSpecifier{","}
func (p *Parser) parseDelegationSpecifierList() {
	list := p.mark()
	for {
		if p.at(COMMA) {
			p.errorAndAdvance("Expecting a delegation specifier")
			continue
		}
		p.parseDelegationSpecifier()
		if !p.at(COMMA) {
			break
		}
		p.advance()
	}
	p.b.done(list, SUPER_TYPE_LIST)
}

// delegationSpecifier : constructorInvocation | userType | explicitDelegation
// explicitDelegation : userType "by" element
func (p *Parser) parseDelegationSpecifier() {
	delegator := p.mark()
	reference := p.mark()
	p.parseTypeRef()
	switch {
	case p.at(BY_KEYWORD):
		p.b.drop(reference)
		p.advance()
		p.withByClause((*Parser).parseExpression)
		p.b.done(delegator, DELEGATED_SUPER_TYPE_ENTRY)
	case p.at(LPAR):
		p.b.done(reference, CONSTRUCTOR_CALLEE)
		p.parseValueArgumentList()
		p.b.done(delegator, SUPER_TYPE_CALL_ENTRY)
	default:
		p.b.drop(reference)
		p.b.done(delegator, SUPER_TYPE_ENTRY)
	}
}

// typeParameters : ("<" typeParameter{","} ">"
func (p *Parser) parseTypeParameterList(recoverySet TokenSet) bool {
	if !p.at(LT) {
		return false
	}
	list := p.mark()
	p.b.disableNewlines()
	p.advance() // LT
	for {
		if p.at(COMMA) {
			p.errorAndAdvance("Expecting type parameter declaration")
		}
		p.parseTypeParameter()
		if !p.at(COMMA) {
			break
		}
		p.advance()
		if p.at(GT) {
			break
		}
	}
	p.expectRS(GT, "Missing '>'", recoverySet)
	p.b.restoreNewlinesState()
	p.b.done(list, TYPE_PARAMETER_LIST)
	return true
}

// typeConstraints : ("where" typeConstraint{","})?
func (p *Parser) parseTypeConstraintsGuarded(typeParameterListOccurred bool) {
	err := p.mark()
	constraints := p.parseTypeConstraints()
	p.errorIf(err, constraints && !typeParameterListOccurred, "Type constraints are not allowed when no type parameters declared")
}

func (p *Parser) parseTypeConstraints() bool {
	if p.at(WHERE_KEYWORD) {
		p.parseTypeConstraintList()
		return true
	}
	return false
}

// typeConstraint{","}
func (p *Parser) parseTypeConstraintList() {
	p.advance() // WHERE_KEYWORD
	list := p.mark()
	for {
		if p.at(COMMA) {
			p.errorAndAdvance("Type constraint expected")
		}
		p.parseTypeConstraint()
		if !p.at(COMMA) {
			break
		}
		p.advance()
	}
	p.b.done(list, TYPE_CONSTRAINT_LIST)
}

// typeConstraint : annotations SimpleName ":" type
func (p *Parser) parseTypeConstraint() {
	constraint := p.mark()
	p.parseAnnotations(annDefault)
	reference := p.mark()
	if p.expectRS(IDENTIFIER, "Expecting type parameter name", COLON_COMMA_LBRACE_RBRACE_TYPE_REF_FIRST_SET) {
		p.b.done(reference, REFERENCE_EXPRESSION)
	} else {
		p.b.drop(reference)
	}
	p.expectRS(COLON, "Expecting ':' before the upper bound", LBRACE_RBRACE_TYPE_REF_FIRST_SET)
	p.parseTypeRef()
	p.b.done(constraint, TYPE_CONSTRAINT)
}

func (p *Parser) parseFunctionContract() bool {
	if p.at(CONTRACT_KEYWORD) {
		p.parseContractDescriptionBlock()
		return true
	}
	return false
}

// typeParameter : modifiers SimpleName (":" userType)?
func (p *Parser) parseTypeParameter() {
	if p.atSet(TYPE_PARAMETER_GT_RECOVERY_SET) {
		p.error("Type parameter declaration expected")
		return
	}
	mark := p.mark()
	p.parseModifierList(GT_COMMA_COLON_SET)
	p.expectRS(IDENTIFIER, "Type parameter name expected", emptySet)
	if p.at(COLON) {
		p.advance()
		p.parseTypeRef()
	}
	p.b.done(mark, TYPE_PARAMETER)
}

// type : typeModifiers typeReference
// typeReference : functionType | userType | nullableType | "dynamic"
// nullableType : typeReference "?"
func (p *Parser) parseTypeRef() { p.parseTypeRefWithRecovery(emptySet) }

func (p *Parser) parseTypeRefWithoutIntersectionsOrUnions() {
	p.parseTypeRefFull(emptySet, false, false)
}

func (p *Parser) parseTypeRefWithRecovery(extraRecoverySet TokenSet) {
	// Kotlin 2.4 has no union types: `A | B` in a type is a syntax error.
	p.parseTypeRefFull(extraRecoverySet, true, false)
}

func (p *Parser) parseTypeRefFull(extraRecoverySet TokenSet, allowSimpleIntersectionTypes, allowUnionTypes bool) {
	m := p.parseTypeRefContents(extraRecoverySet, allowSimpleIntersectionTypes, allowUnionTypes)
	p.b.done(m, TYPE_REFERENCE)
}

// extraRecoverySet is needed for the foo(bar<x, 1, y>(z)) case, to tell whether to stop on
// expression-indicating symbols.
// parseTypeRefContents is guarded against nesting deeper than MaxNesting.
func (p *Parser) parseTypeRefContents(extraRecoverySet TokenSet, allowSimpleIntersectionTypes, allowUnionTypes bool) Marker {
	p.enterNesting()
	m := p.parseTypeRefContentsUnguarded(extraRecoverySet, allowSimpleIntersectionTypes, allowUnionTypes)
	p.leaveNesting()
	return m
}

func (p *Parser) parseTypeRefContentsUnguarded(extraRecoverySet TokenSet, allowSimpleIntersectionTypes, allowUnionTypes bool) Marker {
	typeRefMarker := p.mark()
	p.parseTypeModifierList()
	la := p.lookahead(1)
	la2 := p.lookahead(2)
	typeBeforeDot := true
	withContextReceiver := p.at(CONTEXT_KEYWORD) && la == LPAR
	wasFunctionTypeParsed := false
	contextReceiversStart := p.mark()
	if withContextReceiver {
		p.parseContextParameterOrReceiverList(true)
	}
	typeElementMarker := p.mark()
	switch {
	case p.at(IDENTIFIER) && !(la == DOT && la2 == IDENTIFIER) && la != LT && p.at(DYNAMIC_KEYWORD):
		dynamicType := p.mark()
		p.advance()
		p.b.done(dynamicType, DYNAMIC_TYPE)
	case p.at(IDENTIFIER) || p.at(PACKAGE_KEYWORD) || p.atParenthesizedMutableForPlatformTypes(0):
		p.parseUserType()
	case p.at(LPAR):
		functionOrParenthesizedType := p.mark()
		// A function parameter list or a parenthesized type.
		p.advance() // LPAR
		m := p.parseTypeRefContents(emptySet, true, false)
		p.b.drop(m) // parenthesized types need no reference element
		if p.at(RPAR) && p.lookahead(1) != ARROW {
			// A parenthesized type: (A)
			p.advance()
			p.b.drop(functionOrParenthesizedType)
		} else {
			// A function type: (A, B) -> C or (a : A) -> C
			p.b.rollbackTo(functionOrParenthesizedType)
			functionType := p.b.precede(contextReceiversStart)
			p.parseFunctionType(functionType)
			wasFunctionTypeParsed = true
		}
	default:
		rs := TYPE_EXPECTED_RECOVERY_SET.Union(extraRecoverySet)
		p.errorWithRecovery("Type expected", &rs)
		typeBeforeDot = false
	}
	// No token joining for cases like `Int?.(Foo) -> Bar`.
	p.b.disableJoiningComplexTokens()
	typeElementMarker = p.parseNullableTypeSuffix(typeElementMarker)
	p.b.restoreJoiningComplexTokensState()
	wasIntersection := false
	if allowSimpleIntersectionTypes && p.at(AND) {
		leftTypeRef := typeElementMarker
		typeElementMarker = p.b.precede(typeElementMarker)
		intersectionType := p.b.precede(leftTypeRef)
		p.b.done(leftTypeRef, TYPE_REFERENCE)
		p.advance() // &
		p.parseTypeRefFull(extraRecoverySet, true, false)
		p.b.done(intersectionType, INTERSECTION_TYPE)
		wasIntersection = true
	}
	wasUnion := false
	if allowUnionTypes && p.at(OR) {
		firstTypeRef := typeRefMarker
		typeRefMarker = p.b.precede(typeRefMarker)
		unionType := p.b.precede(firstTypeRef)
		p.b.done(firstTypeRef, TYPE_REFERENCE)
		for p.at(OR) {
			p.advance() // |
			p.parseTypeRefFull(extraRecoverySet, true, false)
		}
		p.b.done(unionType, UNION_TYPE)
		wasUnion = true
	}
	if typeBeforeDot && p.at(DOT) && !wasIntersection && !wasUnion && !wasFunctionTypeParsed {
		// A receiver of a function type: A.(B) -> C
		functionType := p.b.precede(contextReceiversStart)
		receiverTypeRef := p.b.precede(typeElementMarker)
		receiverType := p.b.precede(receiverTypeRef)
		p.b.done(receiverTypeRef, TYPE_REFERENCE)
		p.b.done(receiverType, FUNCTION_TYPE_RECEIVER)
		p.advance() // DOT
		if p.at(LPAR) {
			p.parseFunctionType(functionType)
		} else {
			p.b.drop(functionType)
			p.error("Expecting function type")
		}
		wasFunctionTypeParsed = true
	}
	if withContextReceiver && !wasFunctionTypeParsed {
		rs := TYPE_EXPECTED_RECOVERY_SET.Union(extraRecoverySet)
		p.errorWithRecovery("Function type expected expected", &rs)
	}
	p.b.drop(typeElementMarker)
	p.b.drop(contextReceiversStart)
	return typeRefMarker
}

func (p *Parser) parseNullableTypeSuffix(typeElementMarker Marker) Marker {
	// ?: is joined regardless of the joining state
	for p.at(QUEST) && p.b.rawLookup(1) != COLON {
		precede := p.b.precede(typeElementMarker)
		p.advance() // QUEST
		p.b.done(typeElementMarker, NULLABLE_TYPE)
		typeElementMarker = precede
	}
	return typeElementMarker
}

// userType : simpleUserType{"."}
// It recovers on platform types: Foo!, (Mutable)List<Foo>!, Array<(out) Foo>!
func (p *Parser) parseUserType() {
	userType := p.mark()
	if p.at(PACKAGE_KEYWORD) {
		keyword := p.mark()
		p.advance()
		p.b.errorMarker(keyword, "Expecting an element")
		p.expectRS(DOT, "Expecting '.'", NewTokenSet(IDENTIFIER, LBRACE, RBRACE))
	}
	reference := p.mark()
	for {
		p.recoverOnParenthesizedWordForPlatformTypes(0, "Mutable", true)
		if p.expectRS(IDENTIFIER, "Expecting type name", USER_TYPE_NAME_RECOVERY_SET) {
			p.b.done(reference, REFERENCE_EXPRESSION)
		} else {
			p.b.drop(reference)
			break
		}
		p.parseTypeArgumentList()
		p.recoverOnPlatformTypeSuffix()
		if !p.at(DOT) {
			break
		}
		if p.lookahead(1) == LPAR && !p.atParenthesizedMutableForPlatformTypes(1) {
			// Maybe a receiver of a function type: Int.(Int) -> Int
			break
		}
		precede := p.b.precede(userType)
		p.b.done(userType, USER_TYPE)
		userType = precede
		p.advance() // DOT
		reference = p.mark()
	}
	p.b.done(userType, USER_TYPE)
}

func (p *Parser) atParenthesizedMutableForPlatformTypes(offset int) bool {
	return p.recoverOnParenthesizedWordForPlatformTypes(offset, "Mutable", false)
}

func (p *Parser) recoverOnParenthesizedWordForPlatformTypes(offset int, word string, consume bool) bool {
	// Array<(out) Foo>! or (Mutable)List<Bar>!
	if p.lookahead(offset) == LPAR && p.lookahead(offset+1) == IDENTIFIER && p.lookahead(offset+2) == RPAR && p.lookahead(offset+3) == IDENTIFIER {
		err := p.mark()
		p.advanceN(offset)
		p.advance() // LPAR
		if !p.b.tokenTextIs(word) {
			p.b.rollbackTo(err)
			return false
		}
		p.advance() // IDENTIFIER
		p.advance() // RPAR
		if consume {
			p.b.errorMarker(err, "Unexpected tokens")
		} else {
			p.b.rollbackTo(err)
		}
		return true
	}
	return false
}

func (p *Parser) recoverOnPlatformTypeSuffix() {
	// Recovery for platform types
	if p.at(EXCL) {
		err := p.mark()
		p.advance() // EXCL
		p.b.errorMarker(err, "Unexpected token")
	}
}

// (optionalProjection type){","}
func (p *Parser) parseTypeArgumentList() {
	if !p.at(LT) {
		return
	}
	list := p.mark()
	p.tryParseTypeArgumentList(emptySet)
	p.b.done(list, TYPE_ARGUMENT_LIST)
}

func (p *Parser) tryParseTypeArgumentList(extraRecoverySet TokenSet) bool {
	p.b.disableNewlines()
	p.advance() // LT
	for {
		projection := p.mark()
		p.recoverOnParenthesizedWordForPlatformTypes(0, "out", true)
		// No annotations on star projections; annotations on other type arguments are type
		// annotations (parseTypeRef).
		p.parseTypeArgumentModifierList()
		if p.at(MUL) {
			p.advance()
		} else {
			p.parseTypeRefWithRecovery(extraRecoverySet)
		}
		p.b.done(projection, TYPE_PROJECTION)
		if !p.at(COMMA) {
			break
		}
		p.advance()
		if p.at(GT) {
			break
		}
	}
	atGT := p.at(GT)
	if !atGT {
		p.error("Expecting a '>'")
	} else {
		p.advance()
	}
	p.b.restoreNewlinesState()
	return atGT
}

// functionType : (type ".")? "(" parameter{","}? ")" "->" type?
func (p *Parser) parseFunctionType(functionType Marker) {
	p.b.done(p.parseFunctionTypeContents(functionType), FUNCTION_TYPE)
}

func (p *Parser) parseFunctionTypeContents(functionType Marker) Marker {
	p.parseValueParameterList(true, true, emptySet)
	p.expectRS(ARROW, "Expecting '->' to specify return type of a function type", TYPE_REF_FIRST)
	p.parseTypeRef()
	return functionType
}

// functionParameters : "(" functionParameter{","}? ")"
// functionParameter : modifiers functionParameterRest
// functionParameterRest : parameter ("=" element)?
func (p *Parser) parseValueParameterList(isFunctionTypeContents, typeRequired bool, recoverySet TokenSet) {
	parameters := p.mark()
	p.b.disableNewlines()
	p.valueParameterLoop(isFunctionTypeContents, recoverySet, parameterParser{list: true, isFunctionTypeContents: isFunctionTypeContents, typeRequired: typeRequired})
	p.b.restoreNewlinesState()
	p.b.done(parameters, VALUE_PARAMETER_LIST)
}

func (p *Parser) parseParameter(pp parameterParser) bool {
	if !pp.list {
		return p.parseValueParameterOrTypeRef(pp.inFunctionType)
	}
	if pp.isFunctionTypeContents {
		if !p.tryParseValueParameter(pp.typeRequired) {
			valueParameter := p.mark()
			p.parseFunctionTypeValueParameterModifierList()
			p.parseTypeRef()
			p.closeDeclarationWithCommentBinders(valueParameter, VALUE_PARAMETER, false)
		}
	} else {
		p.parseValueParameter(pp.typeRequired)
	}
	return true
}

// valueParameterLoop returns true when the whole parameter loop parsed without errors.
func (p *Parser) valueParameterLoop(inFunctionTypeContext bool, recoverySet TokenSet, pp parameterParser) bool {
	p.advance() // LPAR
	noError := true
	if !p.at(RPAR) && !p.atSet(recoverySet) {
		for {
			offsetBefore := p.b.currentOffset()
			if p.at(RPAR) {
				break
			}
			noError = p.parseParameter(pp) && noError
			if p.at(COMMA) {
				p.advance()
			} else if p.at(COLON) {
				// recovery for "fun bar(x: Array<Int> : Int)" after "x: Array<Int>": the error is
				// reported by parseValueParameter
				continue
			} else {
				if !p.at(RPAR) {
					p.error("Expecting comma or ')'")
					noError = false
				}
				first := VALUE_PARAMETER_FIRST
				if inFunctionTypeContext {
					first = LAMBDA_VALUE_PARAMETER_FIRST
				}
				if !p.atSet(first) {
					break
				}
				if offsetBefore == p.b.currentOffset() {
					break
				}
			}
		}
	}
	return p.expectRS(RPAR, "Expecting ')'", recoverySet) && noError
}

// functionParameter : modifiers ("val" | "var")? parameter ("=" element)?
func (p *Parser) tryParseValueParameter(typeRequired bool) bool {
	return p.parseValueParameterImpl(true, typeRequired)
}

func (p *Parser) parseValueParameter(typeRequired bool) {
	p.parseValueParameterImpl(false, typeRequired)
}

func (p *Parser) parseValueParameterImpl(rollbackOnFailure, typeRequired bool) bool {
	parameter := p.mark()
	p.parseModifierList(NO_MODIFIER_BEFORE_FOR_VALUE_PARAMETER)
	if p.at(VAR_KEYWORD) || p.at(VAL_KEYWORD) {
		p.advance()
	}
	if !p.parseFunctionParameterRest(typeRequired) && rollbackOnFailure {
		p.b.rollbackTo(parameter)
		return false
	}
	p.closeDeclarationWithCommentBinders(parameter, VALUE_PARAMETER, false)
	return true
}

// functionParameterRest : parameter ("=" element)?
func (p *Parser) parseFunctionParameterRest(typeRequired bool) bool {
	noErrors := true
	switch {
	case p.at(COMMA) || p.at(RPAR):
		p.error("Expecting a parameter declaration")
		noErrors = false
	case p.at(IDENTIFIER) && p.lookahead(1) == LT:
		// Recovery for 'fun foo(Array<String>) {}'
		p.error("Parameter name expected")
		noErrors = false
		p.parseTypeRef()
	case p.at(COLON):
		// Recovery for 'fun foo(: Int) {}'. noErrors stays true so that unnamed parameters
		// starting with ":" are not rolled back in function types.
		p.error("Parameter name expected")
		p.advance() // COLON
		p.parseTypeRef()
	default:
		p.expectRS(IDENTIFIER, "Parameter name expected", PARAMETER_NAME_RECOVERY_SET)
		if p.at(COLON) {
			p.advance() // COLON
			if p.at(IDENTIFIER) && p.lookahead(1) == COLON {
				// "fun foo(x: y: Int)": at "y: " this is likely the next parameter's name
				p.error("Type reference expected")
				return false
			}
			p.parseTypeRef()
		} else if typeRequired {
			rs := PARAMETER_NAME_RECOVERY_SET
			p.errorWithRecovery("Parameters must have type annotation", &rs)
			noErrors = false
		}
	}
	if p.at(EQ) {
		p.advance()
		p.parseExpression()
	}
	return noErrors
}

// Error messages built from the "function"/"property" titles, built once instead of per error.
var (
	expectingNameMessages    = map[[2]string]string{}
	expectingDotMessages     = map[string]string{}
	annotationTargetMessages [LAST_TOKEN]string
)

func boolKey(b bool) string {
	if b {
		return "1"
	}
	return ""
}

func init() {
	for _, title := range []string{"function", "property"} {
		expectingNameMessages[[2]string{title, "1"}] = "Expecting " + title + " name"
		expectingNameMessages[[2]string{title, ""}] = "Expecting " + title + " name or receiver type"
		expectingDotMessages[title] = "Expecting '.' before a " + title + " name"
	}
	for k := Kind(0); k < LAST_TOKEN; k++ {
		d := k.DebugName()
		annotationTargetMessages[k] = "Expecting \"" + d + ":\" prefix for " + d + " annotations"
	}
}
