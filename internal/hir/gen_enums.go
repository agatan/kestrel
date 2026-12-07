package hir

// Generated from crates/kestrel_sema/src/hir.rs (DiagnosticKind, the modifier bits).

// DiagnosticKind is the DiagnosticKind / ConeDiagnostic of raw FIR error nodes.
type DiagnosticKind uint8

const (
	DiagSyntax DiagnosticKind = iota
	DiagExpressionExpected
	DiagIllegalSelector
	DiagNoReceiverAllowed
	DiagReturnNotAllowed
	DiagNotAFunctionLabel
	DiagUnresolvedLabel
	DiagJumpOutsideLoop
	DiagNotLoopLabel
	DiagIllegalUnderscore
	DiagIntLiteralOutOfRange
	DiagWrongLongSuffix
	DiagUnsignedNumbersAreNotPresent
	DiagIntLiteralWithLeadingZeros
	DiagFloatLiteralOutOfRange
	DiagIllegalConstExpression
	DiagIncorrectCharacterLiteral
	DiagEmptyCharacterLiteral
	DiagTooManyCharactersInCharacterLiteral
	DiagIllegalEscape
	DiagSuperNotAllowed
	DiagUnderscoreIsReserved
	DiagMultipleLabelsAreForbidden
	DiagNotAnnotationContainer
	DiagUnsupportedClassLiteralsWithEmptyLhs
	DiagValueParameterWithNoTypeAnnotation
	DiagUnderscoreWithoutRenamingInDestructuring
	DiagContextParameterWithDefaultValue
	DiagDanglingModifierOnTopLevel
	DiagNoConstructor
	DiagAnnotationInWhereClause
	DiagMultipleAnnotationWithAllTarget
	DiagContractShouldBeFirstStatement
	DiagContractMayNotHaveLabel
	DiagOther
)

var diagnosticKindNames = [...]string{"Syntax", "ExpressionExpected", "IllegalSelector", "NoReceiverAllowed", "ReturnNotAllowed", "NotAFunctionLabel", "UnresolvedLabel", "JumpOutsideLoop", "NotLoopLabel", "IllegalUnderscore", "IntLiteralOutOfRange", "WrongLongSuffix", "UnsignedNumbersAreNotPresent", "IntLiteralWithLeadingZeros", "FloatLiteralOutOfRange", "IllegalConstExpression", "IncorrectCharacterLiteral", "EmptyCharacterLiteral", "TooManyCharactersInCharacterLiteral", "IllegalEscape", "SuperNotAllowed", "UnderscoreIsReserved", "MultipleLabelsAreForbidden", "NotAnnotationContainer", "UnsupportedClassLiteralsWithEmptyLhs", "ValueParameterWithNoTypeAnnotation", "UnderscoreWithoutRenamingInDestructuring", "ContextParameterWithDefaultValue", "DanglingModifierOnTopLevel", "NoConstructor", "AnnotationInWhereClause", "MultipleAnnotationWithAllTarget", "ContractShouldBeFirstStatement", "ContractMayNotHaveLabel", "Other"}

func (k DiagnosticKind) String() string { return diagnosticKindNames[k] }

// Modifier bits (the declared FirDeclarationStatus, plus the bits the raw builder sets).
const (
	ModPublic           Modifiers = 1 << 0
	ModProtected        Modifiers = 1 << 1
	ModPrivate          Modifiers = 1 << 2
	ModInternal         Modifiers = 1 << 3
	ModExpect           Modifiers = 1 << 4
	ModActual           Modifiers = 1 << 5
	ModFinal            Modifiers = 1 << 6
	ModOpen             Modifiers = 1 << 7
	ModAbstract         Modifiers = 1 << 8
	ModSealed           Modifiers = 1 << 9
	ModConst            Modifiers = 1 << 10
	ModExternal         Modifiers = 1 << 11
	ModOverride         Modifiers = 1 << 12
	ModLateinit         Modifiers = 1 << 13
	ModTailrec          Modifiers = 1 << 14
	ModVararg           Modifiers = 1 << 15
	ModSuspend          Modifiers = 1 << 16
	ModInner            Modifiers = 1 << 17
	ModEnum             Modifiers = 1 << 18
	ModAnnotation       Modifiers = 1 << 19
	ModFun              Modifiers = 1 << 20
	ModCompanion        Modifiers = 1 << 21
	ModInline           Modifiers = 1 << 22
	ModValue            Modifiers = 1 << 23
	ModInfix            Modifiers = 1 << 24
	ModOperator         Modifiers = 1 << 25
	ModData             Modifiers = 1 << 26
	ModOut              Modifiers = 1 << 27
	ModIn               Modifiers = 1 << 28
	ModReified          Modifiers = 1 << 29
	ModNoinline         Modifiers = 1 << 30
	ModCrossinline      Modifiers = 1 << 31
	ModError            Modifiers = 1 << 32
	ModStatic           Modifiers = 1 << 33
	ModLocal            Modifiers = 1 << 34
	ModInCompanionBlock Modifiers = 1 << 35
)

var modifierNames = [...]struct {
	bit  Modifiers
	name string
}{{ModPublic, "PUBLIC"}, {ModProtected, "PROTECTED"}, {ModPrivate, "PRIVATE"}, {ModInternal, "INTERNAL"}, {ModExpect, "EXPECT"}, {ModActual, "ACTUAL"}, {ModFinal, "FINAL"}, {ModOpen, "OPEN"}, {ModAbstract, "ABSTRACT"}, {ModSealed, "SEALED"}, {ModConst, "CONST"}, {ModExternal, "EXTERNAL"}, {ModOverride, "OVERRIDE"}, {ModLateinit, "LATEINIT"}, {ModTailrec, "TAILREC"}, {ModVararg, "VARARG"}, {ModSuspend, "SUSPEND"}, {ModInner, "INNER"}, {ModEnum, "ENUM"}, {ModAnnotation, "ANNOTATION"}, {ModFun, "FUN"}, {ModCompanion, "COMPANION"}, {ModInline, "INLINE"}, {ModValue, "VALUE"}, {ModInfix, "INFIX"}, {ModOperator, "OPERATOR"}, {ModData, "DATA"}, {ModOut, "OUT"}, {ModIn, "IN"}, {ModReified, "REIFIED"}, {ModNoinline, "NOINLINE"}, {ModCrossinline, "CROSSINLINE"}, {ModError, "ERROR"}, {ModStatic, "STATIC"}, {ModLocal, "LOCAL"}, {ModInCompanionBlock, "IN_COMPANION_BLOCK"}}
