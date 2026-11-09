//! Token and node kinds.
//!
//! Names and debug names mirror `KtTokens` / `KtNodeTypes` of the Kotlin compiler
//! (Apache-2.0, JetBrains s.r.o. and contributors) so that tree dumps are comparable
//! with `compiler/psi/psi-impl/testData/psi`.

macro_rules! kinds {
    (
        tokens { $($tok:ident = $tname:literal,)* }
        nodes { $($node:ident = $nname:literal,)* }
    ) => {
        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
        #[repr(u16)]
        pub enum SyntaxKind {
            $($tok,)*
            __LAST_TOKEN,
            $($node,)*
            __LAST,
        }

        impl SyntaxKind {
            /// Every kind, indexed by its discriminant (`SyntaxKind::ALL[k as usize] == k`).
            pub const ALL: &'static [SyntaxKind] = &[$(SyntaxKind::$tok,)* SyntaxKind::__LAST_TOKEN, $(SyntaxKind::$node,)* SyntaxKind::__LAST];

            pub const fn debug_name(self) -> &'static str {
                match self {
                    $(SyntaxKind::$tok => $tname,)*
                    $(SyntaxKind::$node => $nname,)*
                    SyntaxKind::__LAST_TOKEN | SyntaxKind::__LAST => "<invalid>",
                }
            }

            /// The node (non-token) kind named `name`, by its Rust name (`FUN`) or its PSI debug
            /// name (`FUNCTION`).
            pub fn node_from_name(name: &str) -> Option<SyntaxKind> {
                $(if name == stringify!($node) || name == $nname {
                    return Some(SyntaxKind::$node);
                })*
                None
            }
        }
    };
}

kinds! {
    tokens {
        // special
        EOF = "EOF",
        BAD_CHARACTER = "BAD_CHARACTER",
        WHITE_SPACE = "WHITE_SPACE",
        EOL_COMMENT = "EOL_COMMENT",
        BLOCK_COMMENT = "BLOCK_COMMENT",
        SHEBANG_COMMENT = "SHEBANG_COMMENT",
        DOC_COMMENT = "KDoc",
        RESERVED = "RESERVED",
        EOL_OR_SEMICOLON = "EOL_OR_SEMICOLON",
        // literals
        INTEGER_LITERAL = "INTEGER_LITERAL",
        FLOAT_LITERAL = "FLOAT_CONSTANT",
        CHARACTER_LITERAL = "CHARACTER_LITERAL",
        INTERPOLATION_PREFIX = "INTERPOLATION_PREFIX",
        CLOSING_QUOTE = "CLOSING_QUOTE",
        OPEN_QUOTE = "OPEN_QUOTE",
        REGULAR_STRING_PART = "REGULAR_STRING_PART",
        ESCAPE_SEQUENCE = "ESCAPE_SEQUENCE",
        SHORT_TEMPLATE_ENTRY_START = "SHORT_TEMPLATE_ENTRY_START",
        LONG_TEMPLATE_ENTRY_START = "LONG_TEMPLATE_ENTRY_START",
        LONG_TEMPLATE_ENTRY_END = "LONG_TEMPLATE_ENTRY_END",
        DANGLING_NEWLINE = "DANGLING_NEWLINE",
        IDENTIFIER = "IDENTIFIER",
        FIELD_IDENTIFIER = "FIELD_IDENTIFIER",
        // hard keywords
        PACKAGE_KEYWORD = "package",
        AS_KEYWORD = "as",
        TYPE_ALIAS_KEYWORD = "typealias",
        CLASS_KEYWORD = "class",
        THIS_KEYWORD = "this",
        SUPER_KEYWORD = "super",
        VAL_KEYWORD = "val",
        VAR_KEYWORD = "var",
        FUN_KEYWORD = "fun",
        FOR_KEYWORD = "for",
        NULL_KEYWORD = "null",
        TRUE_KEYWORD = "true",
        FALSE_KEYWORD = "false",
        IS_KEYWORD = "is",
        IN_KEYWORD = "in",
        THROW_KEYWORD = "throw",
        RETURN_KEYWORD = "return",
        BREAK_KEYWORD = "break",
        CONTINUE_KEYWORD = "continue",
        OBJECT_KEYWORD = "object",
        IF_KEYWORD = "if",
        TRY_KEYWORD = "try",
        ELSE_KEYWORD = "else",
        WHILE_KEYWORD = "while",
        DO_KEYWORD = "do",
        WHEN_KEYWORD = "when",
        INTERFACE_KEYWORD = "interface",
        TYPEOF_KEYWORD = "typeof",
        AS_SAFE = "AS_SAFE",
        // soft keywords
        FILE_KEYWORD = "file",
        FIELD_KEYWORD = "field",
        PROPERTY_KEYWORD = "property",
        RECEIVER_KEYWORD = "receiver",
        PARAM_KEYWORD = "param",
        SETPARAM_KEYWORD = "setparam",
        DELEGATE_KEYWORD = "delegate",
        ALL_KEYWORD = "all",
        IMPORT_KEYWORD = "import",
        WHERE_KEYWORD = "where",
        BY_KEYWORD = "by",
        GET_KEYWORD = "get",
        SET_KEYWORD = "set",
        CONSTRUCTOR_KEYWORD = "constructor",
        INIT_KEYWORD = "init",
        CONTEXT_KEYWORD = "context",
        CATCH_KEYWORD = "catch",
        DYNAMIC_KEYWORD = "dynamic",
        FINALLY_KEYWORD = "finally",
        // soft modifier keywords
        ABSTRACT_KEYWORD = "abstract",
        ENUM_KEYWORD = "enum",
        CONTRACT_KEYWORD = "contract",
        OPEN_KEYWORD = "open",
        INNER_KEYWORD = "inner",
        OVERRIDE_KEYWORD = "override",
        PRIVATE_KEYWORD = "private",
        PUBLIC_KEYWORD = "public",
        INTERNAL_KEYWORD = "internal",
        PROTECTED_KEYWORD = "protected",
        OUT_KEYWORD = "out",
        VARARG_KEYWORD = "vararg",
        REIFIED_KEYWORD = "reified",
        COMPANION_KEYWORD = "companion",
        SEALED_KEYWORD = "sealed",
        ERROR_KEYWORD = "error",
        FINAL_KEYWORD = "final",
        LATEINIT_KEYWORD = "lateinit",
        DATA_KEYWORD = "data",
        VALUE_KEYWORD = "value",
        INLINE_KEYWORD = "inline",
        NOINLINE_KEYWORD = "noinline",
        TAILREC_KEYWORD = "tailrec",
        EXTERNAL_KEYWORD = "external",
        ANNOTATION_KEYWORD = "annotation",
        CROSSINLINE_KEYWORD = "crossinline",
        OPERATOR_KEYWORD = "operator",
        INFIX_KEYWORD = "infix",
        CONST_KEYWORD = "const",
        SUSPEND_KEYWORD = "suspend",
        EXPECT_KEYWORD = "expect",
        ACTUAL_KEYWORD = "actual",
        // punctuation
        LBRACKET = "LBRACKET",
        RBRACKET = "RBRACKET",
        LBRACE = "LBRACE",
        RBRACE = "RBRACE",
        LPAR = "LPAR",
        RPAR = "RPAR",
        DOT = "DOT",
        PLUSPLUS = "PLUSPLUS",
        MINUSMINUS = "MINUSMINUS",
        MUL = "MUL",
        PLUS = "PLUS",
        MINUS = "MINUS",
        EXCL = "EXCL",
        DIV = "DIV",
        PERC = "PERC",
        LT = "LT",
        GT = "GT",
        LTEQ = "LTEQ",
        GTEQ = "GTEQ",
        EQEQEQ = "EQEQEQ",
        ARROW = "ARROW",
        DOUBLE_ARROW = "DOUBLE_ARROW",
        EXCLEQEQEQ = "EXCLEQEQEQ",
        EQEQ = "EQEQ",
        EXCLEQ = "EXCLEQ",
        EXCLEXCL = "EXCLEXCL",
        ANDAND = "ANDAND",
        AND = "AND",
        OROR = "OROR",
        OR = "OR",
        SAFE_ACCESS = "SAFE_ACCESS",
        ERROR_SAFE_ACCESS = "ERROR_SAFE_ACCESS",
        ELVIS = "ELVIS",
        QUEST = "QUEST",
        COLONCOLON = "COLONCOLON",
        COLON = "COLON",
        SEMICOLON = "SEMICOLON",
        DOUBLE_SEMICOLON = "DOUBLE_SEMICOLON",
        RANGE = "RANGE",
        RANGE_UNTIL = "RANGE_UNTIL",
        EQ = "EQ",
        MULTEQ = "MULTEQ",
        DIVEQ = "DIVEQ",
        PERCEQ = "PERCEQ",
        PLUSEQ = "PLUSEQ",
        MINUSEQ = "MINUSEQ",
        NOT_IN = "NOT_IN",
        NOT_IS = "NOT_IS",
        HASH = "HASH",
        AT = "AT",
        COMMA = "COMMA",
    }
    nodes {
        KT_FILE = "KtFile",
        ERROR_ELEMENT = "PsiErrorElement",
        CLASS = "CLASS",
        FUN = "FUNCTION",
        PROPERTY = "PROPERTY",
        DESTRUCTURING_DECLARATION = "DESTRUCTURING_DECLARATION",
        DESTRUCTURING_DECLARATION_ENTRY = "DESTRUCTURING_DECLARATION_ENTRY",
        OBJECT_DECLARATION = "OBJECT_DECLARATION",
        TYPEALIAS = "TYPEALIAS",
        COMPANION_BLOCK = "COMPANION_BLOCK",
        ENUM_ENTRY = "ENUM_ENTRY",
        CLASS_INITIALIZER = "CLASS_INITIALIZER",
        SCRIPT_INITIALIZER = "SCRIPT_INITIALIZER",
        SECONDARY_CONSTRUCTOR = "SECONDARY_CONSTRUCTOR",
        PRIMARY_CONSTRUCTOR = "PRIMARY_CONSTRUCTOR",
        CONTEXT_RECEIVER = "CONTEXT_RECEIVER",
        CONTEXT_PARAMETER_LIST = "CONTEXT_PARAMETER_LIST",
        TYPE_PARAMETER_LIST = "TYPE_PARAMETER_LIST",
        TYPE_PARAMETER = "TYPE_PARAMETER",
        SUPER_TYPE_LIST = "SUPER_TYPE_LIST",
        DELEGATED_SUPER_TYPE_ENTRY = "DELEGATED_SUPER_TYPE_ENTRY",
        SUPER_TYPE_CALL_ENTRY = "SUPER_TYPE_CALL_ENTRY",
        SUPER_TYPE_ENTRY = "SUPER_TYPE_ENTRY",
        PROPERTY_DELEGATE = "PROPERTY_DELEGATE",
        CONSTRUCTOR_CALLEE = "CONSTRUCTOR_CALLEE",
        VALUE_PARAMETER_LIST = "VALUE_PARAMETER_LIST",
        VALUE_PARAMETER = "VALUE_PARAMETER",
        CLASS_BODY = "CLASS_BODY",
        IMPORT_LIST = "IMPORT_LIST",
        FILE_ANNOTATION_LIST = "FILE_ANNOTATION_LIST",
        IMPORT_DIRECTIVE = "IMPORT_DIRECTIVE",
        IMPORT_ALIAS = "IMPORT_ALIAS",
        MODIFIER_LIST = "MODIFIER_LIST",
        ANNOTATION = "ANNOTATION",
        ANNOTATION_ENTRY = "ANNOTATION_ENTRY",
        ANNOTATION_TARGET = "ANNOTATION_TARGET",
        TYPE_ARGUMENT_LIST = "TYPE_ARGUMENT_LIST",
        VALUE_ARGUMENT_LIST = "VALUE_ARGUMENT_LIST",
        VALUE_ARGUMENT = "VALUE_ARGUMENT",
        CONTRACT_EFFECT_LIST = "CONTRACT_EFFECT_LIST",
        CONTRACT_EFFECT = "CONTRACT_EFFECT",
        LAMBDA_ARGUMENT = "LAMBDA_ARGUMENT",
        VALUE_ARGUMENT_NAME = "VALUE_ARGUMENT_NAME",
        TYPE_REFERENCE = "TYPE_REFERENCE",
        USER_TYPE = "USER_TYPE",
        DYNAMIC_TYPE = "DYNAMIC_TYPE",
        FUNCTION_TYPE = "FUNCTION_TYPE",
        FUNCTION_TYPE_RECEIVER = "FUNCTION_TYPE_RECEIVER",
        NULLABLE_TYPE = "NULLABLE_TYPE",
        INTERSECTION_TYPE = "INTERSECTION_TYPE",
        UNION_TYPE = "UNION_TYPE",
        TYPE_PROJECTION = "TYPE_PROJECTION",
        PROPERTY_ACCESSOR = "PROPERTY_ACCESSOR",
        BACKING_FIELD = "BACKING_FIELD",
        INITIALIZER_LIST = "INITIALIZER_LIST",
        TYPE_CONSTRAINT_LIST = "TYPE_CONSTRAINT_LIST",
        TYPE_CONSTRAINT = "TYPE_CONSTRAINT",
        CONSTRUCTOR_DELEGATION_CALL = "CONSTRUCTOR_DELEGATION_CALL",
        CONSTRUCTOR_DELEGATION_REFERENCE = "CONSTRUCTOR_DELEGATION_REFERENCE",
        NULL = "NULL",
        BOOLEAN_CONSTANT = "BOOLEAN_CONSTANT",
        FLOAT_CONSTANT = "FLOAT_CONSTANT",
        CHARACTER_CONSTANT = "CHARACTER_CONSTANT",
        INTEGER_CONSTANT = "INTEGER_CONSTANT",
        STRING_TEMPLATE = "STRING_TEMPLATE",
        LONG_STRING_TEMPLATE_ENTRY = "LONG_STRING_TEMPLATE_ENTRY",
        SHORT_STRING_TEMPLATE_ENTRY = "SHORT_STRING_TEMPLATE_ENTRY",
        LITERAL_STRING_TEMPLATE_ENTRY = "LITERAL_STRING_TEMPLATE_ENTRY",
        ESCAPE_STRING_TEMPLATE_ENTRY = "ESCAPE_STRING_TEMPLATE_ENTRY",
        STRING_INTERPOLATION_PREFIX = "STRING_INTERPOLATION_PREFIX",
        PARENTHESIZED = "PARENTHESIZED",
        RETURN = "RETURN",
        THROW = "THROW",
        CONTINUE = "CONTINUE",
        BREAK = "BREAK",
        IF = "IF",
        CONDITION = "CONDITION",
        THEN = "THEN",
        ELSE = "ELSE",
        TRY = "TRY",
        CATCH = "CATCH",
        FINALLY = "FINALLY",
        FOR = "FOR",
        WHILE = "WHILE",
        DO_WHILE = "DO_WHILE",
        LOOP_RANGE = "LOOP_RANGE",
        BODY = "BODY",
        BLOCK = "BLOCK",
        LAMBDA_EXPRESSION = "LAMBDA_EXPRESSION",
        FUNCTION_LITERAL = "FUNCTION_LITERAL",
        ANNOTATED_EXPRESSION = "ANNOTATED_EXPRESSION",
        REFERENCE_EXPRESSION = "REFERENCE_EXPRESSION",
        ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION = "ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION",
        OPERATION_REFERENCE = "OPERATION_REFERENCE",
        LABEL = "LABEL",
        LABEL_QUALIFIER = "LABEL_QUALIFIER",
        THIS_EXPRESSION = "THIS_EXPRESSION",
        SUPER_EXPRESSION = "SUPER_EXPRESSION",
        BINARY_EXPRESSION = "BINARY_EXPRESSION",
        BINARY_WITH_TYPE = "BINARY_WITH_TYPE",
        IS_EXPRESSION = "IS_EXPRESSION",
        PREFIX_EXPRESSION = "PREFIX_EXPRESSION",
        POSTFIX_EXPRESSION = "POSTFIX_EXPRESSION",
        LABELED_EXPRESSION = "LABELED_EXPRESSION",
        CALL_EXPRESSION = "CALL_EXPRESSION",
        ARRAY_ACCESS_EXPRESSION = "ARRAY_ACCESS_EXPRESSION",
        INDICES = "INDICES",
        DOT_QUALIFIED_EXPRESSION = "DOT_QUALIFIED_EXPRESSION",
        CALLABLE_REFERENCE_EXPRESSION = "CALLABLE_REFERENCE_EXPRESSION",
        CLASS_LITERAL_EXPRESSION = "CLASS_LITERAL_EXPRESSION",
        SAFE_ACCESS_EXPRESSION = "SAFE_ACCESS_EXPRESSION",
        ERROR_SAFE_ACCESS_EXPRESSION = "ERROR_SAFE_ACCESS_EXPRESSION",
        OBJECT_LITERAL = "OBJECT_LITERAL",
        WHEN = "WHEN",
        WHEN_ENTRY = "WHEN_ENTRY",
        WHEN_ENTRY_GUARD = "WHEN_ENTRY_GUARD",
        WHEN_CONDITION_IN_RANGE = "WHEN_CONDITION_IN_RANGE",
        WHEN_CONDITION_IS_PATTERN = "WHEN_CONDITION_IS_PATTERN",
        WHEN_CONDITION_EXPRESSION = "WHEN_CONDITION_WITH_EXPRESSION",
        COLLECTION_LITERAL_EXPRESSION = "COLLECTION_LITERAL_EXPRESSION",
        PACKAGE_DIRECTIVE = "PACKAGE_DIRECTIVE",
        SCRIPT = "SCRIPT",
    }
}

pub use SyntaxKind::*;

impl SyntaxKind {
    #[inline]
    pub const fn is_token(self) -> bool {
        (self as u16) < (SyntaxKind::__LAST_TOKEN as u16)
    }
    #[inline]
    pub const fn is_trivia(self) -> bool {
        matches!(self, WHITE_SPACE | EOL_COMMENT | BLOCK_COMMENT | SHEBANG_COMMENT | DOC_COMMENT)
    }
    #[inline]
    pub const fn is_comment(self) -> bool {
        matches!(self, EOL_COMMENT | BLOCK_COMMENT | SHEBANG_COMMENT | DOC_COMMENT)
    }
    /// Hard keyword (`KtTokens.KEYWORDS`).
    #[inline]
    pub const fn is_hard_keyword(self) -> bool {
        (self as u16) >= (PACKAGE_KEYWORD as u16) && (self as u16) <= (AS_SAFE as u16)
    }
    /// Soft keyword (`KtTokens.SOFT_KEYWORDS`), including modifier keywords.
    #[inline]
    pub const fn is_soft_keyword(self) -> bool {
        (self as u16) >= (FILE_KEYWORD as u16) && (self as u16) <= (ACTUAL_KEYWORD as u16)
    }
    #[inline]
    pub const fn is_keyword(self) -> bool {
        self.is_hard_keyword() || self.is_soft_keyword()
    }
    /// Soft keyword token with the given text (`AbstractKotlinParsing.SOFT_KEYWORD_TEXTS`).
    pub fn soft_keyword_from_text(text: &str) -> Option<SyntaxKind> {
        Some(match text {
            "file" => FILE_KEYWORD,
            "field" => FIELD_KEYWORD,
            "property" => PROPERTY_KEYWORD,
            "receiver" => RECEIVER_KEYWORD,
            "param" => PARAM_KEYWORD,
            "setparam" => SETPARAM_KEYWORD,
            "delegate" => DELEGATE_KEYWORD,
            "all" => ALL_KEYWORD,
            "import" => IMPORT_KEYWORD,
            "where" => WHERE_KEYWORD,
            "by" => BY_KEYWORD,
            "get" => GET_KEYWORD,
            "set" => SET_KEYWORD,
            "constructor" => CONSTRUCTOR_KEYWORD,
            "init" => INIT_KEYWORD,
            "context" => CONTEXT_KEYWORD,
            "catch" => CATCH_KEYWORD,
            "dynamic" => DYNAMIC_KEYWORD,
            "finally" => FINALLY_KEYWORD,
            "abstract" => ABSTRACT_KEYWORD,
            "enum" => ENUM_KEYWORD,
            "contract" => CONTRACT_KEYWORD,
            "open" => OPEN_KEYWORD,
            "inner" => INNER_KEYWORD,
            "override" => OVERRIDE_KEYWORD,
            "private" => PRIVATE_KEYWORD,
            "public" => PUBLIC_KEYWORD,
            "internal" => INTERNAL_KEYWORD,
            "protected" => PROTECTED_KEYWORD,
            "out" => OUT_KEYWORD,
            "vararg" => VARARG_KEYWORD,
            "reified" => REIFIED_KEYWORD,
            "companion" => COMPANION_KEYWORD,
            "sealed" => SEALED_KEYWORD,
            "error" => ERROR_KEYWORD,
            "final" => FINAL_KEYWORD,
            "lateinit" => LATEINIT_KEYWORD,
            "data" => DATA_KEYWORD,
            "value" => VALUE_KEYWORD,
            "inline" => INLINE_KEYWORD,
            "noinline" => NOINLINE_KEYWORD,
            "tailrec" => TAILREC_KEYWORD,
            "external" => EXTERNAL_KEYWORD,
            "annotation" => ANNOTATION_KEYWORD,
            "crossinline" => CROSSINLINE_KEYWORD,
            "operator" => OPERATOR_KEYWORD,
            "infix" => INFIX_KEYWORD,
            "const" => CONST_KEYWORD,
            "suspend" => SUSPEND_KEYWORD,
            "expect" => EXPECT_KEYWORD,
            "actual" => ACTUAL_KEYWORD,
            _ => return None,
        })
    }
    /// Hard keyword whose debug name is `text` (`KotlinExpressionParsing.KEYWORD_TEXTS`, built from
    /// `KtTokens.KEYWORDS` by `toString()`, hence `NOT_IN`/`NOT_IS`/`AS_SAFE`).
    pub fn keyword_from_debug_name(text: &str) -> Option<SyntaxKind> {
        Some(match text {
            "package" => PACKAGE_KEYWORD,
            "as" => AS_KEYWORD,
            "typealias" => TYPE_ALIAS_KEYWORD,
            "class" => CLASS_KEYWORD,
            "this" => THIS_KEYWORD,
            "super" => SUPER_KEYWORD,
            "val" => VAL_KEYWORD,
            "var" => VAR_KEYWORD,
            "fun" => FUN_KEYWORD,
            "for" => FOR_KEYWORD,
            "null" => NULL_KEYWORD,
            "true" => TRUE_KEYWORD,
            "false" => FALSE_KEYWORD,
            "is" => IS_KEYWORD,
            "in" => IN_KEYWORD,
            "throw" => THROW_KEYWORD,
            "return" => RETURN_KEYWORD,
            "break" => BREAK_KEYWORD,
            "continue" => CONTINUE_KEYWORD,
            "object" => OBJECT_KEYWORD,
            "if" => IF_KEYWORD,
            "try" => TRY_KEYWORD,
            "else" => ELSE_KEYWORD,
            "while" => WHILE_KEYWORD,
            "do" => DO_KEYWORD,
            "when" => WHEN_KEYWORD,
            "interface" => INTERFACE_KEYWORD,
            "typeof" => TYPEOF_KEYWORD,
            "NOT_IN" => NOT_IN,
            "NOT_IS" => NOT_IS,
            "AS_SAFE" => AS_SAFE,
            _ => return None,
        })
    }
    pub const fn is_modifier_keyword(self) -> bool {
        TokenSet::MODIFIER_KEYWORDS.contains(self)
    }
}

/// Bit set over token kinds (equivalent of IntelliJ `TokenSet`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct TokenSet([u64; 3]);

const _: () = assert!((SyntaxKind::__LAST_TOKEN as u16) <= 192);

impl TokenSet {
    pub const EMPTY: TokenSet = TokenSet([0; 3]);

    pub const fn new(kinds: &[SyntaxKind]) -> TokenSet {
        let mut bits = [0u64; 3];
        let mut i = 0;
        while i < kinds.len() {
            let k = kinds[i] as u16;
            assert!(k < 192, "TokenSet only contains tokens");
            bits[(k / 64) as usize] |= 1u64 << (k % 64);
            i += 1;
        }
        TokenSet(bits)
    }
    #[inline]
    pub const fn contains(self, kind: SyntaxKind) -> bool {
        let k = kind as u16;
        if k >= 192 {
            return false;
        }
        self.0[(k / 64) as usize] & (1u64 << (k % 64)) != 0
    }
    pub const fn union(self, other: TokenSet) -> TokenSet {
        TokenSet([self.0[0] | other.0[0], self.0[1] | other.0[1], self.0[2] | other.0[2]])
    }
    pub const fn with(self, kind: SyntaxKind) -> TokenSet {
        self.union(TokenSet::new(&[kind]))
    }
    pub const fn intersect(self, other: TokenSet) -> TokenSet {
        TokenSet([self.0[0] & other.0[0], self.0[1] & other.0[1], self.0[2] & other.0[2]])
    }
    pub const fn minus(self, other: TokenSet) -> TokenSet {
        TokenSet([self.0[0] & !other.0[0], self.0[1] & !other.0[1], self.0[2] & !other.0[2]])
    }

    pub const MODIFIER_KEYWORDS: TokenSet = TokenSet::new(&[
        PUBLIC_KEYWORD, PROTECTED_KEYWORD, PRIVATE_KEYWORD, INTERNAL_KEYWORD,
        EXPECT_KEYWORD, ACTUAL_KEYWORD,
        FINAL_KEYWORD, OPEN_KEYWORD, ABSTRACT_KEYWORD, SEALED_KEYWORD,
        CONST_KEYWORD, EXTERNAL_KEYWORD, OVERRIDE_KEYWORD, LATEINIT_KEYWORD, TAILREC_KEYWORD,
        VARARG_KEYWORD, SUSPEND_KEYWORD, INNER_KEYWORD, ENUM_KEYWORD, ANNOTATION_KEYWORD,
        FUN_KEYWORD, COMPANION_KEYWORD, INLINE_KEYWORD, VALUE_KEYWORD, INFIX_KEYWORD, OPERATOR_KEYWORD,
        DATA_KEYWORD, ERROR_KEYWORD, OUT_KEYWORD, IN_KEYWORD, REIFIED_KEYWORD, NOINLINE_KEYWORD,
        CROSSINLINE_KEYWORD,
    ]);
    /// `KtTokens.KEYWORDS`.
    pub const KEYWORDS: TokenSet = TokenSet::new(&[
        PACKAGE_KEYWORD, AS_KEYWORD, TYPE_ALIAS_KEYWORD, CLASS_KEYWORD, INTERFACE_KEYWORD,
        THIS_KEYWORD, SUPER_KEYWORD, VAL_KEYWORD, VAR_KEYWORD, FUN_KEYWORD, FOR_KEYWORD, NULL_KEYWORD,
        TRUE_KEYWORD, FALSE_KEYWORD, IS_KEYWORD, IN_KEYWORD, THROW_KEYWORD, RETURN_KEYWORD, BREAK_KEYWORD,
        CONTINUE_KEYWORD, OBJECT_KEYWORD, IF_KEYWORD, ELSE_KEYWORD, WHILE_KEYWORD, DO_KEYWORD, TRY_KEYWORD,
        WHEN_KEYWORD, NOT_IN, NOT_IS, AS_SAFE, TYPEOF_KEYWORD,
    ]);
    pub const COMMENTS: TokenSet = TokenSet::new(&[EOL_COMMENT, BLOCK_COMMENT, DOC_COMMENT, SHEBANG_COMMENT]);
    pub const WHITE_SPACE_OR_COMMENT: TokenSet = TokenSet::COMMENTS.with(WHITE_SPACE);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn soft_keywords() {
        assert_eq!(SyntaxKind::soft_keyword_from_text("get"), Some(GET_KEYWORD));
        assert_eq!(SyntaxKind::soft_keyword_from_text("actual"), Some(ACTUAL_KEYWORD));
        assert_eq!(SyntaxKind::soft_keyword_from_text("class"), None);
        assert!(CLASS_KEYWORD.is_hard_keyword());
        assert!(!GET_KEYWORD.is_hard_keyword());
    }
}
