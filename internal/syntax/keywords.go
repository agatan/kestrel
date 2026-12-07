package syntax

// Keyword tables, extracted from crates/kestrel_syntax/src/kind.rs.

// SoftKeywordFromText is `AbstractKotlinParsing.SOFT_KEYWORD_TEXTS`.
func SoftKeywordFromText(text []byte) (Kind, bool) {
	switch string(text) {
	case "file":
		return FILE_KEYWORD, true
	case "field":
		return FIELD_KEYWORD, true
	case "property":
		return PROPERTY_KEYWORD, true
	case "receiver":
		return RECEIVER_KEYWORD, true
	case "param":
		return PARAM_KEYWORD, true
	case "setparam":
		return SETPARAM_KEYWORD, true
	case "delegate":
		return DELEGATE_KEYWORD, true
	case "all":
		return ALL_KEYWORD, true
	case "import":
		return IMPORT_KEYWORD, true
	case "where":
		return WHERE_KEYWORD, true
	case "by":
		return BY_KEYWORD, true
	case "get":
		return GET_KEYWORD, true
	case "set":
		return SET_KEYWORD, true
	case "constructor":
		return CONSTRUCTOR_KEYWORD, true
	case "init":
		return INIT_KEYWORD, true
	case "context":
		return CONTEXT_KEYWORD, true
	case "catch":
		return CATCH_KEYWORD, true
	case "dynamic":
		return DYNAMIC_KEYWORD, true
	case "finally":
		return FINALLY_KEYWORD, true
	case "abstract":
		return ABSTRACT_KEYWORD, true
	case "enum":
		return ENUM_KEYWORD, true
	case "contract":
		return CONTRACT_KEYWORD, true
	case "open":
		return OPEN_KEYWORD, true
	case "inner":
		return INNER_KEYWORD, true
	case "override":
		return OVERRIDE_KEYWORD, true
	case "private":
		return PRIVATE_KEYWORD, true
	case "public":
		return PUBLIC_KEYWORD, true
	case "internal":
		return INTERNAL_KEYWORD, true
	case "protected":
		return PROTECTED_KEYWORD, true
	case "out":
		return OUT_KEYWORD, true
	case "vararg":
		return VARARG_KEYWORD, true
	case "reified":
		return REIFIED_KEYWORD, true
	case "companion":
		return COMPANION_KEYWORD, true
	case "sealed":
		return SEALED_KEYWORD, true
	case "error":
		return ERROR_KEYWORD, true
	case "final":
		return FINAL_KEYWORD, true
	case "lateinit":
		return LATEINIT_KEYWORD, true
	case "data":
		return DATA_KEYWORD, true
	case "value":
		return VALUE_KEYWORD, true
	case "inline":
		return INLINE_KEYWORD, true
	case "noinline":
		return NOINLINE_KEYWORD, true
	case "tailrec":
		return TAILREC_KEYWORD, true
	case "external":
		return EXTERNAL_KEYWORD, true
	case "annotation":
		return ANNOTATION_KEYWORD, true
	case "crossinline":
		return CROSSINLINE_KEYWORD, true
	case "operator":
		return OPERATOR_KEYWORD, true
	case "infix":
		return INFIX_KEYWORD, true
	case "const":
		return CONST_KEYWORD, true
	case "suspend":
		return SUSPEND_KEYWORD, true
	case "expect":
		return EXPECT_KEYWORD, true
	case "actual":
		return ACTUAL_KEYWORD, true
	}
	return 0, false
}

// KeywordFromDebugName is `KotlinExpressionParsing.KEYWORD_TEXTS` (built from KtTokens.KEYWORDS by
// toString(), hence NOT_IN/NOT_IS/AS_SAFE).
func KeywordFromDebugName(text []byte) (Kind, bool) {
	switch string(text) {
	case "package":
		return PACKAGE_KEYWORD, true
	case "as":
		return AS_KEYWORD, true
	case "typealias":
		return TYPE_ALIAS_KEYWORD, true
	case "class":
		return CLASS_KEYWORD, true
	case "this":
		return THIS_KEYWORD, true
	case "super":
		return SUPER_KEYWORD, true
	case "val":
		return VAL_KEYWORD, true
	case "var":
		return VAR_KEYWORD, true
	case "fun":
		return FUN_KEYWORD, true
	case "for":
		return FOR_KEYWORD, true
	case "null":
		return NULL_KEYWORD, true
	case "true":
		return TRUE_KEYWORD, true
	case "false":
		return FALSE_KEYWORD, true
	case "is":
		return IS_KEYWORD, true
	case "in":
		return IN_KEYWORD, true
	case "throw":
		return THROW_KEYWORD, true
	case "return":
		return RETURN_KEYWORD, true
	case "break":
		return BREAK_KEYWORD, true
	case "continue":
		return CONTINUE_KEYWORD, true
	case "object":
		return OBJECT_KEYWORD, true
	case "if":
		return IF_KEYWORD, true
	case "try":
		return TRY_KEYWORD, true
	case "else":
		return ELSE_KEYWORD, true
	case "while":
		return WHILE_KEYWORD, true
	case "do":
		return DO_KEYWORD, true
	case "when":
		return WHEN_KEYWORD, true
	case "interface":
		return INTERFACE_KEYWORD, true
	case "typeof":
		return TYPEOF_KEYWORD, true
	case "NOT_IN":
		return NOT_IN, true
	case "NOT_IS":
		return NOT_IS, true
	case "AS_SAFE":
		return AS_SAFE, true
	}
	return 0, false
}

var (
	MODIFIER_KEYWORDS      = NewTokenSet(PUBLIC_KEYWORD, PROTECTED_KEYWORD, PRIVATE_KEYWORD, INTERNAL_KEYWORD, EXPECT_KEYWORD, ACTUAL_KEYWORD, FINAL_KEYWORD, OPEN_KEYWORD, ABSTRACT_KEYWORD, SEALED_KEYWORD, CONST_KEYWORD, EXTERNAL_KEYWORD, OVERRIDE_KEYWORD, LATEINIT_KEYWORD, TAILREC_KEYWORD, VARARG_KEYWORD, SUSPEND_KEYWORD, INNER_KEYWORD, ENUM_KEYWORD, ANNOTATION_KEYWORD, FUN_KEYWORD, COMPANION_KEYWORD, INLINE_KEYWORD, VALUE_KEYWORD, INFIX_KEYWORD, OPERATOR_KEYWORD, DATA_KEYWORD, ERROR_KEYWORD, OUT_KEYWORD, IN_KEYWORD, REIFIED_KEYWORD, NOINLINE_KEYWORD, CROSSINLINE_KEYWORD)
	KEYWORDS               = NewTokenSet(PACKAGE_KEYWORD, AS_KEYWORD, TYPE_ALIAS_KEYWORD, CLASS_KEYWORD, INTERFACE_KEYWORD, THIS_KEYWORD, SUPER_KEYWORD, VAL_KEYWORD, VAR_KEYWORD, FUN_KEYWORD, FOR_KEYWORD, NULL_KEYWORD, TRUE_KEYWORD, FALSE_KEYWORD, IS_KEYWORD, IN_KEYWORD, THROW_KEYWORD, RETURN_KEYWORD, BREAK_KEYWORD, CONTINUE_KEYWORD, OBJECT_KEYWORD, IF_KEYWORD, ELSE_KEYWORD, WHILE_KEYWORD, DO_KEYWORD, TRY_KEYWORD, WHEN_KEYWORD, NOT_IN, NOT_IS, AS_SAFE, TYPEOF_KEYWORD)
	COMMENTS               = NewTokenSet(EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT, SHEBANG_COMMENT)
	WHITE_SPACE_OR_COMMENT = COMMENTS.With(WHITE_SPACE)
)

func (k Kind) IsModifierKeyword() bool { return MODIFIER_KEYWORDS.Contains(k) }
