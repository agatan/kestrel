// Port of compiler/psi/parser/src/org/jetbrains/kotlin/parsing/KotlinParsing.java from the Kotlin
// project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
// Apache License 2.0). Modified: translated to Rust.

use crate::builder::{Binder, Marker};
use crate::kind::SyntaxKind::{self, *};
use crate::kind::TokenSet;

use super::abstract_parsing::{FirstBefore, LastBefore, TokenStreamPattern};
use super::Parser;

const fn ts(kinds: &[SyntaxKind]) -> TokenSet {
    TokenSet::new(kinds)
}

const MODIFIER_KEYWORDS: TokenSet = TokenSet::MODIFIER_KEYWORDS;
pub(super) const VAL_VAR: TokenSet = ts(&[VAL_KEYWORD, VAR_KEYWORD]);
const TYPE_MODIFIER_KEYWORDS: TokenSet = ts(&[SUSPEND_KEYWORD]);
const TYPE_ARGUMENT_MODIFIER_KEYWORDS: TokenSet = ts(&[IN_KEYWORD, OUT_KEYWORD]);
const RESERVED_VALUE_PARAMETER_MODIFIER_KEYWORDS: TokenSet = ts(&[OUT_KEYWORD, VARARG_KEYWORD]);

const GT_COMMA_COLON_SET: TokenSet = ts(&[GT, COMMA, COLON]);

const TOP_LEVEL_DECLARATION_FIRST: TokenSet =
    ts(&[TYPE_ALIAS_KEYWORD, INTERFACE_KEYWORD, CLASS_KEYWORD, OBJECT_KEYWORD, FUN_KEYWORD, VAL_KEYWORD, VAR_KEYWORD, PACKAGE_KEYWORD]);
const TOP_LEVEL_DECLARATION_FIRST_SEMICOLON_SET: TokenSet = TOP_LEVEL_DECLARATION_FIRST.union(ts(&[SEMICOLON]));
const LT_EQ_SEMICOLON_TOP_LEVEL_DECLARATION_FIRST_SET: TokenSet = ts(&[LT, EQ, SEMICOLON]).union(TOP_LEVEL_DECLARATION_FIRST);
const DECLARATION_FIRST: TokenSet =
    TOP_LEVEL_DECLARATION_FIRST.union(ts(&[INIT_KEYWORD, GET_KEYWORD, SET_KEYWORD, CONSTRUCTOR_KEYWORD]));

const CLASS_NAME_RECOVERY_SET: TokenSet = ts(&[LT, LPAR, COLON, LBRACE]).union(TOP_LEVEL_DECLARATION_FIRST);
const TYPE_PARAMETER_GT_RECOVERY_SET: TokenSet = ts(&[WHERE_KEYWORD, LPAR, COLON, LBRACE, GT]);
pub(super) const PARAMETER_NAME_RECOVERY_SET: TokenSet = ts(&[COLON, EQ, COMMA, RPAR, VAL_KEYWORD, VAR_KEYWORD]);
const PACKAGE_NAME_RECOVERY_SET: TokenSet = ts(&[DOT, EOL_OR_SEMICOLON]);
const IMPORT_RECOVERY_SET: TokenSet = ts(&[AS_KEYWORD, DOT, EOL_OR_SEMICOLON]);
const TYPE_REF_FIRST: TokenSet = ts(&[LBRACKET, IDENTIFIER, LPAR, HASH, DYNAMIC_KEYWORD]);
const LBRACE_RBRACE_TYPE_REF_FIRST_SET: TokenSet = ts(&[LBRACE, RBRACE]).union(TYPE_REF_FIRST);
const COLON_COMMA_LBRACE_RBRACE_TYPE_REF_FIRST_SET: TokenSet = ts(&[COLON, COMMA, LBRACE, RBRACE]).union(TYPE_REF_FIRST);
const RECEIVER_TYPE_TERMINATORS: TokenSet = ts(&[DOT, SAFE_ACCESS, ERROR_SAFE_ACCESS]);
const VALUE_PARAMETER_FIRST: TokenSet =
    ts(&[IDENTIFIER, LBRACKET, VAL_KEYWORD, VAR_KEYWORD]).union(MODIFIER_KEYWORDS.minus(ts(&[FUN_KEYWORD])));
const LAMBDA_VALUE_PARAMETER_FIRST: TokenSet = ts(&[IDENTIFIER, LBRACKET]).union(MODIFIER_KEYWORDS.minus(ts(&[FUN_KEYWORD])));
const SOFT_KEYWORDS_AT_MEMBER_START: TokenSet = ts(&[CONSTRUCTOR_KEYWORD, INIT_KEYWORD]);
const ANNOTATION_TARGETS: TokenSet = ts(&[
    ALL_KEYWORD, FILE_KEYWORD, FIELD_KEYWORD, GET_KEYWORD, SET_KEYWORD, PROPERTY_KEYWORD, RECEIVER_KEYWORD, PARAM_KEYWORD,
    SETPARAM_KEYWORD, DELEGATE_KEYWORD,
]);
const BLOCK_DOC_COMMENT_SET: TokenSet = ts(&[BLOCK_COMMENT, DOC_COMMENT]);
const SEMICOLON_SET: TokenSet = ts(&[SEMICOLON]);
const COMMA_COLON_GT_SET: TokenSet = ts(&[COMMA, COLON, GT]);
const IDENTIFIER_RBRACKET_LBRACKET_SET: TokenSet = ts(&[IDENTIFIER, RBRACKET, LBRACKET]);
const LBRACE_RBRACE_SET: TokenSet = ts(&[LBRACE, RBRACE]);
const NO_MODIFIERS_BEFORE_FOR_ENUM_ENTRY: TokenSet = ts(&[COMMA, SEMICOLON, RBRACE, LPAR, LBRACE]);
const VALUE_ARGS_RECOVERY_SET: TokenSet = ts(&[LBRACE, SEMICOLON, RPAR, EOL_OR_SEMICOLON, RBRACE]);
const PROPERTY_NAME_FOLLOW_SET: TokenSet =
    ts(&[COLON, EQ, LBRACE, RBRACE, SEMICOLON, VAL_KEYWORD, VAR_KEYWORD, FUN_KEYWORD, CLASS_KEYWORD]);
const DESTRUCTURING_PROPERTY_NAME_FOLLOW_SET: TokenSet = PROPERTY_NAME_FOLLOW_SET.minus(VAL_VAR);
const PROPERTY_NAME_FOLLOW_MULTI_DECLARATION_RECOVERY_SET: TokenSet = PROPERTY_NAME_FOLLOW_SET.union(PARAMETER_NAME_RECOVERY_SET);
const PROPERTY_NAME_FOLLOW_FUNCTION_OR_PROPERTY_RECOVERY_SET: TokenSet =
    PROPERTY_NAME_FOLLOW_SET.union(LBRACE_RBRACE_SET).union(TOP_LEVEL_DECLARATION_FIRST);
const IDENTIFIER_EQ_COLON_SEMICOLON_SET: TokenSet = ts(&[IDENTIFIER, EQ, COLON, SEMICOLON]);
const COMMA_RPAR_RBRACKET_COLON_EQ_SET: TokenSet = ts(&[COMMA, RPAR, RBRACKET, COLON, EQ]);
const ACCESSOR_FIRST_OR_PROPERTY_END: TokenSet =
    MODIFIER_KEYWORDS.union(ts(&[AT, GET_KEYWORD, SET_KEYWORD, FIELD_KEYWORD, EOL_OR_SEMICOLON, RBRACE]));
const RPAR_IDENTIFIER_COLON_LBRACE_EQ_SET: TokenSet = ts(&[RPAR, IDENTIFIER, COLON, LBRACE, EQ]);
const COMMA_COLON_RPAR_SET: TokenSet = ts(&[COMMA, COLON, RPAR]);
const RPAR_COLON_LBRACE_EQ_SET: TokenSet = ts(&[RPAR, COLON, LBRACE, EQ]);
const LBRACKET_LBRACE_RBRACE_LPAR_SET: TokenSet = ts(&[LBRACKET, LBRACE, RBRACE, LPAR]);
const FUNCTION_NAME_FOLLOW_SET: TokenSet = ts(&[LT, LPAR, RPAR, COLON, EQ]);
const FUNCTION_NAME_RECOVERY_SET: TokenSet =
    ts(&[LT, LPAR, RPAR, COLON, EQ]).union(LBRACE_RBRACE_SET).union(TOP_LEVEL_DECLARATION_FIRST);
const VALUE_PARAMETERS_FOLLOW_SET: TokenSet = ts(&[EQ, LBRACE, RBRACE, SEMICOLON, RPAR]);
const CONTEXT_PARAMETERS_FOLLOW_SET: TokenSet = ts(&[CLASS_KEYWORD, OBJECT_KEYWORD, FUN_KEYWORD, VAL_KEYWORD, VAR_KEYWORD]);
const LPAR_VALUE_PARAMETERS_FOLLOW_SET: TokenSet = ts(&[LPAR]).union(VALUE_PARAMETERS_FOLLOW_SET);
const LPAR_LBRACE_COLON_CONSTRUCTOR_KEYWORD_SET: TokenSet = ts(&[LPAR, LBRACE, COLON, CONSTRUCTOR_KEYWORD]);
const DEFINITELY_OUT_OF_RECEIVER_SET: TokenSet = ts(&[EQ, COLON, LBRACE, RBRACE, BY_KEYWORD]).union(TOP_LEVEL_DECLARATION_FIRST);
const EOL_OR_SEMICOLON_RBRACE_SET: TokenSet = ts(&[EOL_OR_SEMICOLON, RBRACE]);
const CLASS_INTERFACE_SET: TokenSet = ts(&[CLASS_KEYWORD, INTERFACE_KEYWORD]);
const TYPE_EXPECTED_RECOVERY_SET: TokenSet =
    TOP_LEVEL_DECLARATION_FIRST.union(ts(&[EQ, COMMA, GT, RBRACKET, DOT, RPAR, RBRACE, LBRACE, SEMICOLON]));

const NO_MODIFIER_BEFORE_FOR_VALUE_PARAMETER: TokenSet = ts(&[COMMA, COLON, EQ, RPAR]);

pub(super) const EXPRESSION_FIRST: TokenSet = ts(&[
    // Prefix
    MINUS, PLUS, MINUSMINUS, PLUSPLUS,
    EXCL, EXCLEXCL, // Joining complex tokens makes it necessary to put EXCLEXCL here
    // Atomic
    COLONCOLON, // callable reference
    LPAR,       // parenthesized
    // literal constant
    TRUE_KEYWORD, FALSE_KEYWORD, INTERPOLATION_PREFIX, OPEN_QUOTE, INTEGER_LITERAL, CHARACTER_LITERAL, FLOAT_LITERAL,
    NULL_KEYWORD,
    LBRACE,        // functionLiteral
    FUN_KEYWORD,   // expression function
    THIS_KEYWORD,  // this
    SUPER_KEYWORD, // super
    IF_KEYWORD,     // if
    WHEN_KEYWORD,   // when
    TRY_KEYWORD,    // try
    OBJECT_KEYWORD, // object
    // jump
    THROW_KEYWORD, RETURN_KEYWORD, CONTINUE_KEYWORD, BREAK_KEYWORD,
    // loop
    FOR_KEYWORD, WHILE_KEYWORD, DO_KEYWORD,
    IDENTIFIER, // SimpleName
    AT,         // Just for better recovery and maybe for annotations
    LBRACKET,   // Collection literal expression
]);

pub(super) const EXPRESSION_FOLLOW: TokenSet = ts(&[EOL_OR_SEMICOLON, ARROW, COMMA, RBRACE, RPAR, RBRACKET]);

const USER_TYPE_NAME_RECOVERY_SET: TokenSet = EXPRESSION_FIRST.union(EXPRESSION_FOLLOW).union(DECLARATION_FIRST);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum NameParsingMode {
    Required,
    Allowed,
    Prohibited,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DeclarationParsingMode {
    MemberOrToplevel,
    Local,
    ScriptToplevel,
}

impl DeclarationParsingMode {
    fn destructuring_allowed(self) -> bool {
        !matches!(self, DeclarationParsingMode::MemberOrToplevel)
    }
    fn accessors_allowed(self) -> bool {
        !matches!(self, DeclarationParsingMode::Local)
    }
    fn can_be_enum_used_as_soft_keyword(self) -> bool {
        matches!(self, DeclarationParsingMode::MemberOrToplevel)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum MultiDeclarationMode {
    Short,
    Full,
    FullValOnly,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ParseEnumEntryResult {
    Failed,
    NoDelimiter,
    CommaDelimiter,
    SemicolonDelimiter,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PropertyComponentKind {
    Get,
    Set,
    Field,
}

#[derive(Default)]
pub(super) struct ModifierDetector {
    enum_detected: bool,
    companion_detected: bool,
}

impl ModifierDetector {
    fn consume(&mut self, item: SyntaxKind) {
        if item == ENUM_KEYWORD {
            self.enum_detected = true;
        } else if item == COMPANION_KEYWORD {
            self.companion_detected = true;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum AnnotationParsingMode {
    Default,
    FileAnnotationsBeforePackage,
    FileAnnotationsWhenPackageOmitted,
    TypeContext,
    WithSignificantWhitespaceBeforeArguments,
    WithSignificantWhitespaceBeforeArgumentsNoContext,
    NoAnnotationsNoContext,
}

impl AnnotationParsingMode {
    /// (isFileAnnotationParsingMode, allowAnnotations, allowContextList, typeContext,
    /// withSignificantWhitespaceBeforeArguments)
    const fn flags(self) -> (bool, bool, bool, bool, bool) {
        use AnnotationParsingMode::*;
        match self {
            Default => (false, true, true, false, false),
            FileAnnotationsBeforePackage => (true, true, false, false, false),
            FileAnnotationsWhenPackageOmitted => (true, true, false, false, false),
            TypeContext => (false, true, false, true, false),
            WithSignificantWhitespaceBeforeArguments => (false, true, true, true, true),
            WithSignificantWhitespaceBeforeArgumentsNoContext => (false, true, false, true, true),
            NoAnnotationsNoContext => (false, false, false, false, false),
        }
    }
    fn is_file_annotation_parsing_mode(self) -> bool {
        self.flags().0
    }
    fn allow_annotations(self) -> bool {
        self.flags().1
    }
    fn allow_context_list(self) -> bool {
        self.flags().2
    }
    fn type_context(self) -> bool {
        self.flags().3
    }
    fn with_significant_whitespace_before_arguments(self) -> bool {
        self.flags().4
    }
}

/// The `Supplier<Boolean> parseParameter` argument of `valueParameterLoop`.
#[derive(Clone, Copy)]
enum ParameterParser {
    ValueParameterOrTypeRef { in_function_type: bool },
    ValueParameterList { is_function_type_contents: bool, type_required: bool },
}

// lastDotAfterReceiverLParPattern
fn receiver_terminator_look_for(p: &mut Parser<'_>, top_level: bool) -> bool {
    // AtSet(RECEIVER_TYPE_TERMINATORS)
    (top_level || !p.at_set(RECEIVER_TYPE_TERMINATORS)) && p.at_set(RECEIVER_TYPE_TERMINATORS)
}

fn lpar_pattern_stop_at(p: &mut Parser<'_>, top_level: bool) -> bool {
    if top_level && p.at_set(DEFINITELY_OUT_OF_RECEIVER_SET) {
        return true;
    }
    top_level && !p.at(QUEST) && !p.at(LPAR) && !p.at(RPAR)
}

// lastDotAfterReceiverNotLParPattern
fn not_lpar_pattern_stop_at(p: &mut Parser<'_>, top_level: bool) -> bool {
    if top_level && (p.at_set(DEFINITELY_OUT_OF_RECEIVER_SET) || p.at(LPAR)) {
        return true;
    }
    if top_level && p.at(IDENTIFIER) {
        let lookahead = p.lookahead(1);
        return lookahead != LT
            && lookahead != DOT
            && lookahead != SAFE_ACCESS
            && lookahead != QUEST
            && lookahead != ERROR_SAFE_ACCESS
            && lookahead != OR;
    }
    false
}

impl<'t> Parser<'t> {
    /*
     * [start] kotlinFile
     *   : preamble toplevelObject* [eof]
     *   ;
     */
    pub(super) fn parse_file(&mut self) {
        let file_marker = self.mark();

        self.parse_preamble();

        while !self.eof() {
            self.parse_top_level_declaration();
        }

        self.check_unclosed_block_comment();
        self.b.done(file_marker, KT_FILE);
    }

    fn check_unclosed_block_comment(&mut self) {
        if BLOCK_DOC_COMMENT_SET.contains(self.b.raw_lookup(-1)) {
            let start_offset = self.b.raw_token_type_start(-1) as usize;
            let end_offset = self.b.raw_token_type_start(0) as usize;
            let token_chars = &self.b.original_text()[start_offset..end_offset];
            if !(token_chars.len() > 2 && token_chars.ends_with("*/")) {
                let marker = self.b.mark();
                self.b.error_marker(marker, "Unclosed comment");
                self.b.set_custom_edge_token_binders(marker, Some(Binder::GreedyRight), None);
            }
        }
    }

    pub(super) fn parse_lambda_expression(&mut self) {
        self.parse_function_literal(/* preferBlock = */ false, /* collapse = */ false);
    }

    pub(super) fn parse_block_expression(&mut self) {
        self.parse_block(/* collapse = */ false);
    }

    pub(super) fn parse_script(&mut self) {
        let file_marker = self.mark();

        self.parse_preamble();

        let script_marker = self.mark();

        let block_marker = self.mark();

        self.parse_statements(/*isScriptTopLevel = */ true);

        self.check_for_unexpected_symbols();

        self.b.done(block_marker, BLOCK);
        self.b.set_custom_edge_token_binders(block_marker, Some(Binder::PrecedingAll), Some(Binder::TrailingAll));

        self.b.done(script_marker, SCRIPT);
        self.b.set_custom_edge_token_binders(script_marker, Some(Binder::PrecedingAll), Some(Binder::TrailingAll));

        self.b.done(file_marker, KT_FILE);
    }

    fn check_for_unexpected_symbols(&mut self) {
        while !self.eof() {
            self.error_and_advance("Unexpected symbol");
        }
    }

    /*
     *preamble
     *  : fileAnnotationList? packageDirective? import*
     *  ;
     */
    fn parse_preamble(&mut self) {
        let first_entry = self.mark();

        /*
         * fileAnnotationList
         *   : fileAnnotations*
         */
        self.parse_file_annotation_list(AnnotationParsingMode::FileAnnotationsBeforePackage);

        /*
         * packageDirective
         *   : modifiers "package" SimpleName{"."} SEMI?
         *   ;
         */
        let mut package_directive = self.mark();
        self.parse_modifier_list(TokenSet::EMPTY);

        if self.at(PACKAGE_KEYWORD) {
            self.advance(); // PACKAGE_KEYWORD

            self.parse_package_name();

            self.b.drop(first_entry);

            self.consume_if(SEMICOLON);

            self.b.done(package_directive, PACKAGE_DIRECTIVE);
        } else {
            // When package directive is omitted we should not report error on non-file annotations at the beginning of the file.
            // So, we rollback the parsing position and reparse file annotation list without report error on non-file annotations.
            self.b.rollback_to(first_entry);

            self.parse_file_annotation_list(AnnotationParsingMode::FileAnnotationsWhenPackageOmitted);
            package_directive = self.mark();
            self.b.done(package_directive, PACKAGE_DIRECTIVE);
            // Need to skip everything but shebang comment to allow comments at the start of the file to be bound to the first declaration.
            self.b.set_custom_edge_token_binders(package_directive, Some(Binder::BindFirstShebangWithWhitespaceOnly), None);
        }

        self.parse_import_directives();
    }

    /* SimpleName{"."} */
    fn parse_package_name(&mut self) {
        let mut qualified_expression = self.mark();
        let mut simple_name = true;
        loop {
            if self.b.newline_before_current_token() {
                self.error_with_recovery(
                    "Package name must be a '.'-separated identifier list placed on a single line",
                    Some(PACKAGE_NAME_RECOVERY_SET),
                );
                break;
            }

            if self.at(DOT) {
                self.advance(); // DOT
                self.b.error_marker(qualified_expression, "Package name must be a '.'-separated identifier list");
                qualified_expression = self.mark();
                continue;
            }

            let ns_name = self.mark();
            let simple_name_found =
                self.expect_rs(IDENTIFIER, "Package name must be a '.'-separated identifier list", PACKAGE_NAME_RECOVERY_SET);
            if simple_name_found {
                self.b.done(ns_name, REFERENCE_EXPRESSION);
            } else {
                self.b.drop(ns_name);
            }

            if !simple_name {
                let preceding_marker = self.b.precede(qualified_expression);
                self.b.done(qualified_expression, DOT_QUALIFIED_EXPRESSION);
                qualified_expression = preceding_marker;
            }

            if self.at(DOT) {
                self.advance(); // DOT

                if simple_name && !simple_name_found {
                    self.b.drop(qualified_expression);
                    qualified_expression = self.mark();
                } else {
                    simple_name = false;
                }
            } else {
                break;
            }
        }
        self.b.drop(qualified_expression);
    }

    /*
     * import
     *   : "import" SimpleName{"."} ("." "*" | "as" SimpleName)? SEMI?
     *   ;
     */
    fn parse_import_directive(&mut self) {
        debug_assert!(self._at(IMPORT_KEYWORD));
        let import_directive = self.mark();
        self.advance(); // IMPORT_KEYWORD

        if self.close_import_with_error_if_newline(import_directive, None, "Expecting qualified name") {
            return;
        }

        if !self.at(IDENTIFIER) {
            let error = self.mark();
            self.skip_until(ts(&[EOL_OR_SEMICOLON]));
            self.b.error_marker(error, "Expecting qualified name");
            self.b.done(import_directive, IMPORT_DIRECTIVE);
            self.consume_if(SEMICOLON);
            return;
        }

        let mut qualified_name = self.mark();
        let mut reference = self.mark();
        self.advance(); // IDENTIFIER
        self.b.done(reference, REFERENCE_EXPRESSION);

        while self.at(DOT) && self.lookahead(1) != MUL {
            self.advance(); // DOT

            if self.close_import_with_error_if_newline(import_directive, None, "Import must be placed on a single line") {
                self.b.drop(qualified_name);
                return;
            }

            reference = self.mark();
            if self.expect_rs(IDENTIFIER, "Qualified name must be a '.'-separated identifier list", IMPORT_RECOVERY_SET) {
                self.b.done(reference, REFERENCE_EXPRESSION);
            } else {
                self.b.drop(reference);
            }

            let precede = self.b.precede(qualified_name);
            self.b.done(qualified_name, DOT_QUALIFIED_EXPRESSION);
            qualified_name = precede;
        }
        self.b.drop(qualified_name);

        if self.at(DOT) {
            self.advance(); // DOT
            debug_assert!(self._at(MUL));
            self.advance(); // MUL
            if self.at(AS_KEYWORD) {
                let as_ = self.mark();
                self.advance(); // AS_KEYWORD
                if self.close_import_with_error_if_newline(import_directive, None, "Expecting identifier") {
                    self.b.drop(as_);
                    return;
                }
                self.consume_if(IDENTIFIER);
                self.b.done(as_, IMPORT_ALIAS);
                let p = self.b.precede(as_);
                self.b.error_marker(p, "Cannot rename all imported items to one identifier");
            }
        }
        if self.at(AS_KEYWORD) {
            let alias = self.mark();
            self.advance(); // AS_KEYWORD
            if self.close_import_with_error_if_newline(import_directive, Some(alias), "Expecting identifier") {
                return;
            }
            self.expect_rs(IDENTIFIER, "Expecting identifier", SEMICOLON_SET);
            self.b.done(alias, IMPORT_ALIAS);
        }
        self.consume_if(SEMICOLON);
        self.b.done(import_directive, IMPORT_DIRECTIVE);
        self.b.set_custom_edge_token_binders(import_directive, None, Some(Binder::TrailingComments));
    }

    fn close_import_with_error_if_newline(
        &mut self,
        import_directive: Marker,
        import_alias: Option<Marker>,
        error_message: &'static str,
    ) -> bool {
        if self.b.newline_before_current_token() {
            if let Some(alias) = import_alias {
                self.b.done(alias, IMPORT_ALIAS);
            }
            self.error(error_message);
            self.b.done(import_directive, IMPORT_DIRECTIVE);
            return true;
        }
        false
    }

    fn parse_import_directives(&mut self) {
        let import_list = self.mark();
        if !self.at(IMPORT_KEYWORD) {
            // this is necessary to allow comments at the start of the file to be bound to the first declaration
            self.b.set_custom_edge_token_binders(import_list, Some(Binder::DoNotBindAnything), None);
        }
        while self.at(IMPORT_KEYWORD) {
            self.parse_import_directive();
        }
        self.b.done(import_list, IMPORT_LIST);
    }

    /*
     * toplevelObject
     *   : package
     *   : class
     *   : extension
     *   : function
     *   : property
     *   : typeAlias
     *   : object
     *   ;
     */
    fn parse_top_level_declaration(&mut self) {
        if self.at(SEMICOLON) {
            self.advance(); // SEMICOLON
            return;
        }
        let decl = self.mark();

        let mut detector = ModifierDetector::default();
        self.parse_modifier_list_full(Some(&mut detector), TokenSet::EMPTY, /* localDeclaration = */ false);

        let mut decl_type =
            self.parse_common_declaration(&detector, NameParsingMode::Required, DeclarationParsingMode::MemberOrToplevel);

        if decl_type.is_none() && self.at(LBRACE) {
            self.error("Expecting a top level declaration");
            self.parse_block(true);
            decl_type = Some(FUN);
        }

        if decl_type.is_none() && self.at(IMPORT_KEYWORD) {
            self.error("imports are only allowed in the beginning of file");
            self.parse_import_directives();
            self.b.drop(decl);
        } else if let Some(decl_type) = decl_type {
            self.close_declaration_with_comment_binders(decl, decl_type, true);
        } else {
            self.error_and_advance("Expecting a top level declaration");
            self.b.drop(decl);
        }
    }

    pub(super) fn parse_common_declaration(
        &mut self,
        detector: &ModifierDetector,
        name_parsing_mode_for_object: NameParsingMode,
        declaration_parsing_mode: DeclarationParsingMode,
    ) -> Option<SyntaxKind> {
        match self.tt() {
            CLASS_KEYWORD | INTERFACE_KEYWORD => {
                return Some(self.parse_class(detector.enum_detected, true, declaration_parsing_mode));
            }
            FUN_KEYWORD => return self.parse_function(false),
            VAL_KEYWORD | VAR_KEYWORD => return Some(self.parse_property(declaration_parsing_mode)),
            LPAR | LBRACKET => {
                let lookahead = self.lookahead(1);
                return if lookahead == VAL_KEYWORD || lookahead == VAR_KEYWORD {
                    Some(self.parse_property(declaration_parsing_mode))
                } else {
                    None
                };
            }
            TYPE_ALIAS_KEYWORD => return Some(self.parse_type_alias()),
            OBJECT_KEYWORD => {
                self.parse_object(name_parsing_mode_for_object, true, declaration_parsing_mode);
                return Some(OBJECT_DECLARATION);
            }
            IDENTIFIER => {
                if detector.enum_detected && declaration_parsing_mode.can_be_enum_used_as_soft_keyword() {
                    return Some(self.parse_class(true, false, declaration_parsing_mode));
                }
            }
            _ => {}
        }

        None
    }

    /*
     * (modifier | annotation)*
     */
    pub(super) fn parse_modifier_list(&mut self, no_modifiers_before: TokenSet) -> bool {
        self.parse_modifier_list_full(None, no_modifiers_before, /* localDeclaration = */ false)
    }

    pub(super) fn parse_annotations_list(&mut self, no_modifiers_before: TokenSet) {
        self.do_parse_modifier_list(None, TokenSet::EMPTY, AnnotationParsingMode::Default, no_modifiers_before, false);
    }

    /// (modifier | annotation)*
    ///
    /// Feeds modifiers (not annotations) into the passed consumer, if it is not null
    pub(super) fn parse_modifier_list_full(
        &mut self,
        token_consumer: Option<&mut ModifierDetector>,
        no_modifiers_before: TokenSet,
        local_declaration: bool,
    ) -> bool {
        self.do_parse_modifier_list(token_consumer, MODIFIER_KEYWORDS, AnnotationParsingMode::Default, no_modifiers_before, local_declaration)
    }

    fn parse_function_type_value_parameter_modifier_list(&mut self) {
        self.do_parse_modifier_list(
            None,
            RESERVED_VALUE_PARAMETER_MODIFIER_KEYWORDS,
            AnnotationParsingMode::NoAnnotationsNoContext,
            NO_MODIFIER_BEFORE_FOR_VALUE_PARAMETER,
            false,
        );
    }

    fn parse_type_modifier_list(&mut self) {
        self.do_parse_modifier_list(None, TYPE_MODIFIER_KEYWORDS, AnnotationParsingMode::TypeContext, TokenSet::EMPTY, false);
    }

    fn parse_type_argument_modifier_list(&mut self) {
        self.do_parse_modifier_list(
            None,
            TYPE_ARGUMENT_MODIFIER_KEYWORDS,
            AnnotationParsingMode::NoAnnotationsNoContext,
            COMMA_COLON_GT_SET,
            false,
        );
    }

    fn do_parse_modifier_list_body(
        &mut self,
        mut token_consumer: Option<&mut ModifierDetector>,
        modifier_keywords: TokenSet,
        annotation_parsing_mode: AnnotationParsingMode,
        no_modifiers_before: TokenSet,
        local_declaration: bool,
    ) -> bool {
        let mut empty = true;
        while !self.eof() {
            if self.at(AT) && annotation_parsing_mode.allow_annotations() {
                let before_annotation_marker = self.mark();

                let is_annotation_parsed = self.parse_annotation_or_list(annotation_parsing_mode);

                if !is_annotation_parsed && !annotation_parsing_mode.with_significant_whitespace_before_arguments() {
                    self.b.rollback_to(before_annotation_marker);
                    // try parse again, but with significant whitespace
                    let new_mode = if annotation_parsing_mode.allow_context_list() {
                        AnnotationParsingMode::WithSignificantWhitespaceBeforeArguments
                    } else {
                        AnnotationParsingMode::WithSignificantWhitespaceBeforeArgumentsNoContext
                    };
                    self.do_parse_modifier_list_body(
                        token_consumer.as_deref_mut(),
                        modifier_keywords,
                        new_mode,
                        no_modifiers_before,
                        local_declaration,
                    );
                    empty = false;
                    break;
                } else {
                    self.b.drop(before_annotation_marker);
                }
            } else if self.at(CONTEXT_KEYWORD) && annotation_parsing_mode.allow_context_list() && self.lookahead(1) == LPAR {
                let context_marker = self.mark();
                if !self.parse_context_parameter_or_receiver_list(false) && local_declaration {
                    // Rollback the entire context declaration to make it possible to prevent parsing of potential local declarations
                    // that in fact are not declarations (we are trying to parse declarations at first and statements as second).
                    self.b.rollback_to(context_marker);
                    break;
                } else {
                    self.b.drop(context_marker);
                }
            } else if self.try_parse_modifier(token_consumer.as_deref_mut(), no_modifiers_before, modifier_keywords) {
                // modifier advanced
            } else {
                break;
            }
            empty = false;
        }

        empty
    }

    fn do_parse_modifier_list(
        &mut self,
        token_consumer: Option<&mut ModifierDetector>,
        modifier_keywords: TokenSet,
        annotation_parsing_mode: AnnotationParsingMode,
        no_modifiers_before: TokenSet,
        local_declaration: bool,
    ) -> bool {
        let list = self.mark();

        let empty = self.do_parse_modifier_list_body(
            token_consumer,
            modifier_keywords,
            annotation_parsing_mode,
            no_modifiers_before,
            local_declaration,
        );

        if empty {
            self.b.drop(list);
        } else {
            self.b.done(list, MODIFIER_LIST);
        }
        !empty
    }

    fn try_parse_modifier(
        &mut self,
        token_consumer: Option<&mut ModifierDetector>,
        no_modifiers_before: TokenSet,
        modifier_keywords: TokenSet,
    ) -> bool {
        let marker = self.mark();

        if self.at_set(modifier_keywords) {
            let lookahead = self.lookahead(1);

            if self.at(FUN_KEYWORD) && lookahead != INTERFACE_KEYWORD {
                self.b.rollback_to(marker);
                return false;
            }

            if lookahead != EOF && !no_modifiers_before.contains(lookahead) {
                let tt = self.tt();
                if let Some(c) = token_consumer {
                    c.consume(tt);
                }
                self.advance(); // MODIFIER
                self.b.collapse(marker, tt);
                return true;
            }
        }

        self.b.rollback_to(marker);
        false
    }

    /// contextReceiverList
    ///   : "context" "(" (contextReceiver{","})+ ")"
    ///
    /// Returns `true` if it parsed a context with value parameters.
    fn parse_context_parameter_or_receiver_list(&mut self, in_function_type: bool) -> bool {
        debug_assert!(self._at(CONTEXT_KEYWORD));
        let value_parameter_or_type_ref_list = self.mark();
        self.advance(); // CONTEXT_KEYWORD

        debug_assert!(self._at(LPAR));

        let no_error;

        if self.lookahead(1) == RPAR {
            self.advance(); // LPAR
            self.error("Empty context parameter list");
            self.advance(); // RPAR
            no_error = false;
        } else {
            // Treat parsing of context receivers (deprecated syntax) as an error,
            // But an outer caller decides if the entire list should be dropped:
            // If we're trying to parse a local declaration, we should drop it to prevent unexpected parsing of ahead declarations
            no_error = self.value_parameter_loop(
                in_function_type,
                CONTEXT_PARAMETERS_FOLLOW_SET,
                ParameterParser::ValueParameterOrTypeRef { in_function_type },
            );
        }

        self.b.done(value_parameter_or_type_ref_list, CONTEXT_PARAMETER_LIST);
        no_error
    }

    /// contextReceiver
    ///   : label? typeReference
    fn parse_value_parameter_or_type_ref(&mut self, in_function_type: bool) -> bool {
        if self.try_parse_value_parameter(true) {
            return true;
        }

        let context_receiver = self.mark();
        if !in_function_type && self.is_at_label_definition_or_missing_identifier() {
            self.parse_label_definition();
        }
        self.parse_type_ref();
        self.b.done(context_receiver, CONTEXT_RECEIVER);
        in_function_type
    }

    /*
     * fileAnnotationList
     *   : ("[" "file:" annotationEntry+ "]")*
     *   ;
     */
    fn parse_file_annotation_list(&mut self, mode: AnnotationParsingMode) {
        debug_assert!(mode.is_file_annotation_parsing_mode());

        let file_annotations_list = self.mark();

        if self.parse_annotations(mode) {
            self.b.done(file_annotations_list, FILE_ANNOTATION_LIST);
        } else {
            self.b.drop(file_annotations_list);
        }
    }

    /*
     * annotations
     *   : (annotation | annotationList)*
     *   ;
     */
    pub(super) fn parse_annotations(&mut self, mode: AnnotationParsingMode) -> bool {
        if !self.parse_annotation_or_list(mode) {
            return false;
        }

        while self.parse_annotation_or_list(mode) {
            // do nothing
        }

        true
    }

    /*
     * annotation
     *   : "@" (annotationUseSiteTarget ":")? unescapedAnnotation
     *   ;
     *
     * annotationList
     *   : "@" (annotationUseSiteTarget ":")? "[" unescapedAnnotation+ "]"
     *   ;
     */
    fn parse_annotation_or_list(&mut self, mode: AnnotationParsingMode) -> bool {
        if self.at(AT) {
            let next_raw_token = self.b.raw_lookup(1);
            let mut token_to_match = next_raw_token;
            let mut is_targeted_annotation = false;

            if (next_raw_token == IDENTIFIER || ANNOTATION_TARGETS.contains(next_raw_token)) && self.lookahead(2) == COLON {
                token_to_match = self.lookahead(3);
                is_targeted_annotation = true;
            } else if self.lookahead(1) == COLON {
                // recovery for "@:ann"
                is_targeted_annotation = true;
                token_to_match = self.lookahead(2);
            }

            if token_to_match == IDENTIFIER {
                return self.parse_annotation(mode);
            } else if token_to_match == LBRACKET {
                return self.parse_annotation_list(mode);
            } else if is_targeted_annotation {
                if self.lookahead(1) == COLON {
                    self.error_and_advance_n("Expected annotation identifier after ':'", 2); // AT, COLON
                } else {
                    self.error_and_advance_n("Expected annotation identifier after ':'", 3); // AT, (ANNOTATION TARGET KEYWORD), COLON
                }
            } else {
                self.error_and_advance_n("Expected annotation identifier after '@'", 1); // AT
            }
            return true;
        }

        false
    }

    fn parse_annotation_list(&mut self, mode: AnnotationParsingMode) -> bool {
        debug_assert!(self._at(AT));
        let annotation = self.mark();

        self.b.disable_newlines();

        self.advance(); // AT

        if !self.parse_annotation_target_if_needed(mode) {
            self.b.rollback_to(annotation);
            self.b.restore_newlines_state();
            return false;
        }

        debug_assert!(self._at(LBRACKET));
        self.advance(); // LBRACKET

        if !self.at(IDENTIFIER) && !self.at(AT) {
            self.error("Expecting a list of annotations");
        } else {
            while self.at(IDENTIFIER) || self.at(AT) {
                if self.at(AT) {
                    self.error_and_advance("No '@' needed in annotation list"); // AT
                    continue;
                }

                self.parse_annotation(AnnotationParsingMode::Default);
                while self.at(COMMA) {
                    self.error_and_advance("No commas needed to separate annotations");
                }
            }
        }

        self.expect_msg(RBRACKET, "Expecting ']' to close the annotation list");
        self.b.restore_newlines_state();

        self.b.done(annotation, ANNOTATION);
        true
    }

    // Returns true if we should continue parse annotation
    fn parse_annotation_target_if_needed(&mut self, mode: AnnotationParsingMode) -> bool {
        const EXPECTED_ANNOTATION_TARGET_BEFORE_COLON: &str = "Expected annotation target before ':'";

        if self.at(COLON) {
            // recovery for "@:ann"
            self.error_and_advance(EXPECTED_ANNOTATION_TARGET_BEFORE_COLON); // COLON
            return true;
        }

        let target_keyword = if self.at_set(ANNOTATION_TARGETS) { Some(self.tt()) } else { None };
        if mode == AnnotationParsingMode::FileAnnotationsWhenPackageOmitted
            && !(target_keyword == Some(FILE_KEYWORD) && self.lookahead(1) == COLON)
        {
            return false;
        }

        if self.lookahead(1) == COLON && target_keyword.is_none() && self.at(IDENTIFIER) {
            // recovery for "@fil:ann"
            self.error_and_advance(EXPECTED_ANNOTATION_TARGET_BEFORE_COLON); // IDENTIFIER
            self.advance(); // COLON
            return true;
        }

        if target_keyword.is_none() && mode.is_file_annotation_parsing_mode() {
            self.parse_annotation_target(FILE_KEYWORD);
        } else if let Some(target_keyword) = target_keyword {
            self.parse_annotation_target(target_keyword);
        }

        true
    }

    fn parse_annotation_target(&mut self, keyword: SyntaxKind) {
        let marker = self.mark();

        if !self.expect(keyword) {
            self.error(generate_annotation_target_error_message(keyword));
            self.b.drop(marker);
        } else {
            self.b.done(marker, ANNOTATION_TARGET);
        }

        if !self.expect(COLON) {
            self.error_with_recovery(generate_annotation_target_error_message(keyword), Some(IDENTIFIER_RBRACKET_LBRACKET_SET));
        }
    }

    /*
     * annotation
     *   : "@" (annotationUseSiteTarget ":")? unescapedAnnotation
     *   ;
     *
     * unescapedAnnotation
     *   : SimpleName{"."} typeArguments? valueArguments?
     *   ;
     */
    fn parse_annotation(&mut self, mode: AnnotationParsingMode) -> bool {
        let annotation = self.mark();

        let at_at = self.at(AT);
        if at_at {
            self.advance(); // AT
        }

        if at_at && !self.parse_annotation_target_if_needed(mode) {
            self.b.rollback_to(annotation);
            return false;
        }

        let reference = self.mark();
        let type_reference = self.mark();
        self.parse_user_type();
        self.b.done(type_reference, TYPE_REFERENCE);
        self.b.done(reference, CONSTRUCTOR_CALLEE);

        self.parse_type_argument_list();

        if self.at(LPAR)
            && !VAL_VAR.contains(self.lookahead(1))
            && !(TokenSet::WHITE_SPACE_OR_COMMENT.contains(self.b.raw_lookup(-1))
                && mode.with_significant_whitespace_before_arguments())
        {
            self.parse_value_argument_list();

            /*
             * There are two problem cases relating to parsing of annotations on a functional type:
             *  - Annotation on a functional type was parsed correctly with the capture parentheses of the functional type,
             *      e.g. @Anno () -> Unit
             *                    ^ Parse error only here: Type expected
             *  - It wasn't parsed, e.g. @Anno (x: kotlin.Any) -> Unit
             *                                           ^ Parse error: Expecting ')'
             *
             * In both cases, parser should rollback to start parsing of annotation and tries parse it with significant whitespace.
             * A marker is set here which means that we must to rollback.
             */
            if mode.type_context() && (self.get_last_token() != RPAR || self.at(ARROW)) {
                self.b.done(annotation, ANNOTATION_ENTRY);
                return false;
            }
        }
        self.b.done(annotation, ANNOTATION_ENTRY);

        true
    }

    /*
     * class
     *   : modifiers ("class" | "interface") SimpleName
     *       typeParameters?
     *       primaryConstructor?
     *       (":" annotations delegationSpecifier{","})?
     *       typeConstraints
     *       (classBody? | enumClassBody)
     *   ;
     *
     * primaryConstructor
     *   : (modifiers "constructor")? ("(" functionParameter{","} ")")
     *   ;
     *
     * object
     *   : "object" SimpleName? primaryConstructor? ":" delegationSpecifier{","}? classBody?
     *   ;
     */
    fn parse_class_or_object(
        &mut self,
        object: bool,
        name_parsing_mode: NameParsingMode,
        optional_body: bool,
        enum_class: bool,
        expect_kind_keyword: bool,
        declaration_parsing_mode: DeclarationParsingMode,
    ) -> SyntaxKind {
        if expect_kind_keyword {
            if object {
                debug_assert!(self._at(OBJECT_KEYWORD));
            } else {
                debug_assert!(self._at_set(CLASS_INTERFACE_SET));
            }
            self.advance(); // CLASS_KEYWORD, INTERFACE_KEYWORD or OBJECT_KEYWORD
        } else {
            debug_assert!(enum_class, "Currently classifiers without class/interface/object are only allowed for enums");
            self.error("'class' keyword is expected after 'enum'");
        }

        if name_parsing_mode == NameParsingMode::Required {
            self.expect_rs(IDENTIFIER, "Name expected", CLASS_NAME_RECOVERY_SET);
        } else {
            debug_assert!(object, "Must be an object to be nameless");
            if self.at(IDENTIFIER) {
                if name_parsing_mode == NameParsingMode::Prohibited {
                    self.error_and_advance("An object expression cannot bind a name");
                } else {
                    debug_assert!(name_parsing_mode == NameParsingMode::Allowed);
                    self.advance();
                }
            }
        }

        let type_parameters_declared = self.parse_type_parameter_list(TYPE_PARAMETER_GT_RECOVERY_SET);

        let before_constructor_modifiers = self.mark();
        let primary_constructor_marker = self.mark();
        let statement_with_newline_before_constructor_modifiers =
            declaration_parsing_mode != DeclarationParsingMode::MemberOrToplevel && self.b.newline_before_current_token();
        let has_constructor_modifiers = self.parse_modifier_list(TokenSet::EMPTY);

        // Some modifiers found, but no parentheses following: class has already ended, and we are looking at something else.
        // The same applies to local and script top-level classes if the modifiers start on a new line and aren't followed by
        // the `constructor` keyword because they likely belong to the next statement, e.g.
        //    class A
        //    error("")
        if has_constructor_modifiers
            && (!self.at_set(LPAR_LBRACE_COLON_CONSTRUCTOR_KEYWORD_SET)
                || statement_with_newline_before_constructor_modifiers && !self.at(CONSTRUCTOR_KEYWORD))
        {
            self.b.rollback_to(before_constructor_modifiers);
            return if object { OBJECT_DECLARATION } else { CLASS };
        }

        // We are still inside a class declaration
        self.b.drop(before_constructor_modifiers);

        let has_constructor_keyword = self.at(CONSTRUCTOR_KEYWORD);
        if has_constructor_keyword {
            self.advance(); // CONSTRUCTOR_KEYWORD
        }

        if self.at(LPAR) {
            self.parse_value_parameter_list(false, /* typeRequired  = */ true, LBRACE_RBRACE_SET);
            self.b.done(primary_constructor_marker, PRIMARY_CONSTRUCTOR);
        } else if has_constructor_modifiers || has_constructor_keyword {
            // A comprehensive error message for cases like:
            //    class A private : Foo
            // or
            //    class A private {
            self.b.done(primary_constructor_marker, PRIMARY_CONSTRUCTOR);
            if has_constructor_keyword {
                self.error("Expecting primary constructor parameter list");
            } else {
                self.error("Expecting 'constructor' keyword");
            }
        } else {
            self.b.drop(primary_constructor_marker);
        }

        if self.at(COLON) {
            self.advance(); // COLON
            self.parse_delegation_specifier_list();
        }

        let where_marker = self.optional_marker(object);
        self.parse_type_constraints_guarded(type_parameters_declared);
        self.optional_marker_error(where_marker, "Where clause is not allowed for objects");

        if self.at(LBRACE) {
            if enum_class {
                self.parse_enum_class_body();
            } else {
                self.parse_class_body();
            }
        } else if !optional_body {
            let fake_body = self.mark();
            self.error("Expecting a class body");
            self.b.done(fake_body, CLASS_BODY);
        }

        if object {
            OBJECT_DECLARATION
        } else {
            CLASS
        }
    }

    fn parse_class(&mut self, enum_class: bool, expect_kind_keyword: bool, declaration_parsing_mode: DeclarationParsingMode) -> SyntaxKind {
        self.parse_class_or_object(false, NameParsingMode::Required, true, enum_class, expect_kind_keyword, declaration_parsing_mode)
    }

    pub(super) fn parse_object(
        &mut self,
        name_parsing_mode: NameParsingMode,
        optional_body: bool,
        declaration_parsing_mode: DeclarationParsingMode,
    ) {
        self.parse_class_or_object(true, name_parsing_mode, optional_body, false, true, declaration_parsing_mode);
    }

    /*
     * enumClassBody
     *   : "{" enumEntries (";" members)? "}"
     *   ;
     */
    fn parse_enum_class_body(&mut self) {
        if !self.at(LBRACE) {
            return;
        }

        let body = self.mark();
        self.b.enable_newlines();

        self.advance(); // LBRACE

        if !self.parse_enum_entries() && !self.at(RBRACE) {
            self.error("Expecting ';' after the last enum entry or '}' to close enum class body");
        }
        self.parse_members();
        self.expect_msg(RBRACE, "Expecting '}' to close enum class body");

        self.b.restore_newlines_state();
        self.b.done(body, CLASS_BODY);
    }

    /// enumEntries
    ///   : enumEntry{","}?
    ///   ;
    ///
    /// Returns true if enum regular members can follow, false otherwise
    fn parse_enum_entries(&mut self) -> bool {
        while !self.eof() && !self.at(RBRACE) {
            match self.parse_enum_entry() {
                ParseEnumEntryResult::Failed => {
                    // Special case without any enum entries but with possible members after semicolon
                    if self.at(SEMICOLON) {
                        self.advance();
                        return true;
                    } else {
                        return false;
                    }
                }
                ParseEnumEntryResult::NoDelimiter => return false,
                ParseEnumEntryResult::CommaDelimiter => {}
                ParseEnumEntryResult::SemicolonDelimiter => return true,
            }
        }
        false
    }

    /*
     * enumEntry
     *   : modifiers SimpleName ("(" arguments ")")? classBody?
     *   ;
     */
    fn parse_enum_entry(&mut self) -> ParseEnumEntryResult {
        let entry = self.mark();

        self.parse_modifier_list(NO_MODIFIERS_BEFORE_FOR_ENUM_ENTRY);

        if !self.at_set(SOFT_KEYWORDS_AT_MEMBER_START) && self.at(IDENTIFIER) {
            self.advance(); // IDENTIFIER

            if self.at(LPAR) {
                // Arguments should be parsed here
                // Also, "fake" constructor call tree is created,
                // with empty type name inside
                let initializer_list = self.mark();
                let delegator_super_call = self.mark();

                let callee = self.mark();
                let type_reference = self.mark();
                let type_ = self.mark();
                let reference_expr = self.mark();
                self.b.done(reference_expr, ENUM_ENTRY_SUPERCLASS_REFERENCE_EXPRESSION);
                self.b.done(type_, USER_TYPE);
                self.b.done(type_reference, TYPE_REFERENCE);
                self.b.done(callee, CONSTRUCTOR_CALLEE);

                self.parse_value_argument_list();
                self.b.done(delegator_super_call, SUPER_TYPE_CALL_ENTRY);
                self.b.done(initializer_list, INITIALIZER_LIST);
            }
            if self.at(LBRACE) {
                self.parse_class_body();
            }
            let comma_found = self.at(COMMA);
            if comma_found {
                self.advance();
            }
            let semicolon_found = self.at(SEMICOLON);
            if semicolon_found {
                self.advance();
            }

            // Probably some helper function
            self.close_declaration_with_comment_binders(entry, ENUM_ENTRY, true);
            if semicolon_found {
                ParseEnumEntryResult::SemicolonDelimiter
            } else if comma_found {
                ParseEnumEntryResult::CommaDelimiter
            } else {
                ParseEnumEntryResult::NoDelimiter
            }
        } else {
            self.b.rollback_to(entry);
            ParseEnumEntryResult::Failed
        }
    }

    /*
     * classBody
     *   : ("{" members "}")?
     *   ;
     */
    fn parse_class_body(&mut self) {
        let body = self.mark();

        self.b.enable_newlines();

        if self.expect_msg(LBRACE, "Expecting a class body") {
            self.parse_members();
            self.expect_msg(RBRACE, "Missing '}");
        }

        self.b.restore_newlines_state();

        self.b.done(body, CLASS_BODY);
    }

    /// members
    ///   : memberDeclaration*
    ///   ;
    fn parse_members(&mut self) {
        while !self.eof() && !self.at(RBRACE) {
            self.parse_member_declaration();
        }
    }

    /*
     * memberDeclaration
     *   : modifiers memberDeclaration'
     *   ;
     *
     * memberDeclaration'
     *   : companionObject
     *   : secondaryConstructor
     *   : function
     *   : property
     *   : class
     *   : extension
     *   : typeAlias
     *   : anonymousInitializer
     *   : object
     *   ;
     */
    fn parse_member_declaration(&mut self) {
        if self.at(SEMICOLON) {
            self.advance(); // SEMICOLON
            return;
        }
        let decl = self.mark();

        let is_companion_block = self.at(COMPANION_KEYWORD) && self.lookahead(1) == LBRACE;

        let mut detector = ModifierDetector::default();
        self.parse_modifier_list_full(Some(&mut detector), TokenSet::EMPTY, /* localDeclaration = */ false);

        let decl_type = if is_companion_block { Some(self.parse_companion_block()) } else { self.parse_member_declaration_rest(&detector) };

        match decl_type {
            None => {
                self.error_with_recovery("Expecting member declaration", Some(TokenSet::EMPTY));
                self.b.drop(decl);
            }
            Some(decl_type) => self.close_declaration_with_comment_binders(decl, decl_type, true),
        }
    }

    fn parse_member_declaration_rest(&mut self, modifier_detector: &ModifierDetector) -> Option<SyntaxKind> {
        let mut decl_type = self.parse_common_declaration(
            modifier_detector,
            if modifier_detector.companion_detected { NameParsingMode::Allowed } else { NameParsingMode::Required },
            DeclarationParsingMode::MemberOrToplevel,
        );

        if decl_type.is_some() {
            return decl_type;
        }

        if self.at(INIT_KEYWORD) {
            self.advance(); // init
            if self.at(LBRACE) {
                self.parse_block(true);
            } else {
                let m = self.mark();
                self.b.error_marker(m, "Expecting '{' after 'init'");
            }
            decl_type = Some(CLASS_INITIALIZER);
        } else if self.at(CONSTRUCTOR_KEYWORD) {
            self.parse_secondary_constructor();
            decl_type = Some(SECONDARY_CONSTRUCTOR);
        } else if self.at(LBRACE) {
            self.error("Expecting member declaration");
            self.parse_block(true);
            decl_type = Some(FUN);
        }
        decl_type
    }

    fn parse_companion_block(&mut self) -> SyntaxKind {
        self.parse_class_body();
        COMPANION_BLOCK
    }

    /*
     * secondaryConstructor
     *   : modifiers "constructor" valueParameters (":" constructorDelegationCall)? block
     * constructorDelegationCall
     *   : "this" valueArguments
     *   : "super" valueArguments
     */
    fn parse_secondary_constructor(&mut self) {
        debug_assert!(self._at(CONSTRUCTOR_KEYWORD));

        self.advance(); // CONSTRUCTOR_KEYWORD

        if self.at(LPAR) {
            self.parse_value_parameter_list(false, /*typeRequired = */ true, VALUE_ARGS_RECOVERY_SET);
        } else {
            self.error_with_recovery("Expecting '('", Some(VALUE_ARGS_RECOVERY_SET.union(ts(&[COLON]))));
        }

        if self.at(COLON) {
            self.advance(); // COLON

            let delegation_call = self.mark();

            if self.at(THIS_KEYWORD) || self.at(SUPER_KEYWORD) {
                self.parse_this_or_super();
                self.parse_value_argument_list();
            } else {
                self.error("Expecting a 'this' or 'super' constructor call");
                let mut before_wrong_delegation_callee = None;
                if !self.at(LPAR) {
                    before_wrong_delegation_callee = Some(self.mark());
                    self.advance(); // wrong delegation callee
                }
                self.parse_value_argument_list();

                if let Some(m) = before_wrong_delegation_callee {
                    if self.at(LBRACE) {
                        self.b.drop(m);
                    } else {
                        self.b.rollback_to(m);
                    }
                }
            }

            self.b.done(delegation_call, CONSTRUCTOR_DELEGATION_CALL);
        } else {
            // empty constructor delegation call
            let empty_delegation_call = self.mark();
            let m = self.mark();
            self.b.done(m, CONSTRUCTOR_DELEGATION_REFERENCE);
            self.b.done(empty_delegation_call, CONSTRUCTOR_DELEGATION_CALL);
        }

        if self.at(LBRACE) {
            self.parse_block(true);
        }
    }

    fn parse_this_or_super(&mut self) {
        debug_assert!(self._at(THIS_KEYWORD) || self._at(SUPER_KEYWORD));
        let mark = self.mark();

        self.advance(); // THIS_KEYWORD | SUPER_KEYWORD

        self.b.done(mark, CONSTRUCTOR_DELEGATION_REFERENCE);
    }

    /*
     * typeAlias
     *   : modifiers "typealias" SimpleName typeParameters? "=" type
     *   ;
     */
    fn parse_type_alias(&mut self) -> SyntaxKind {
        debug_assert!(self._at(TYPE_ALIAS_KEYWORD));

        self.advance(); // TYPE_ALIAS_KEYWORD

        self.expect_rs(IDENTIFIER, "Type name expected", LT_EQ_SEMICOLON_TOP_LEVEL_DECLARATION_FIRST_SET);

        self.parse_type_parameter_list(TYPE_PARAMETER_GT_RECOVERY_SET);

        if self.at(WHERE_KEYWORD) {
            let error = self.mark();
            self.parse_type_constraints();
            self.b.error_marker(error, "Type alias parameters can't have bounds");
        }

        self.expect_rs(EQ, "Expecting '='", TOP_LEVEL_DECLARATION_FIRST_SEMICOLON_SET);

        self.parse_type_ref();

        self.consume_if(SEMICOLON);

        TYPEALIAS
    }

    /*
     * variableDeclarationEntry
     *   : SimpleName (":" type)?
     *   ;
     *
     * property
     *   : modifiers ("val" | "var")
     *       typeParameters?
     *       (type ".")?
     *       ("(" variableDeclarationEntry{","} ")" | variableDeclarationEntry)
     *       typeConstraints
     *       ("by" | "=" expression SEMI?)?
     *       (getter? setter? | setter? getter?) SEMI?
     *   ;
     */
    pub(super) fn parse_property(&mut self, mode: DeclarationParsingMode) -> SyntaxKind {
        let is_short_form = self.at(VAL_KEYWORD) || self.at(VAR_KEYWORD);
        if is_short_form {
            self.advance();
        }

        let type_parameters_declared = self.at(LT) && self.parse_type_parameter_list(IDENTIFIER_EQ_COLON_SEMICOLON_SET);

        self.b.disable_joining_complex_tokens();

        let receiver = self.mark();
        let receiver_type_declared = self.parse_receiver_type("property", PROPERTY_NAME_FOLLOW_SET);

        let multi_declaration = self.at(LPAR) || self.at(LBRACKET);

        self.error_if(receiver, multi_declaration && receiver_type_declared, "Receiver type is not allowed on a destructuring declaration");

        let is_name_on_the_next_line = self.eol();
        let before_name = self.mark();

        if multi_declaration {
            let multi_decl = self.mark();
            self.parse_multi_declaration_entry(
                if is_short_form { PROPERTY_NAME_FOLLOW_SET } else { DESTRUCTURING_PROPERTY_NAME_FOLLOW_SET },
                PROPERTY_NAME_FOLLOW_MULTI_DECLARATION_RECOVERY_SET,
                if is_short_form { MultiDeclarationMode::Short } else { MultiDeclarationMode::Full },
            );
            self.error_if(multi_decl, !mode.destructuring_allowed(), "Destructuring declarations are only allowed for local variables/values");
        } else {
            self.parse_function_or_property_name(
                receiver_type_declared,
                "property",
                PROPERTY_NAME_FOLLOW_SET,
                PROPERTY_NAME_FOLLOW_FUNCTION_OR_PROPERTY_RECOVERY_SET,
                /*nameRequired = */ true,
            );
        }

        self.b.restore_joining_complex_tokens_state();

        let mut no_type_reference = true;
        if self.at(COLON) {
            no_type_reference = false;
            let type_ = self.mark();
            self.advance(); // COLON
            self.parse_type_ref();
            self.error_if(type_, multi_declaration, "Type annotations are not allowed on destructuring declarations");
        }

        self.parse_type_constraints_guarded(type_parameters_declared);

        if !self.parse_property_delegate_or_assignment() && is_name_on_the_next_line && no_type_reference && !receiver_type_declared {
            // Do not parse property identifier on the next line if declaration is invalid
            // In most cases this identifier relates to next statement/declaration
            if !multi_declaration || is_short_form {
                self.b.rollback_to(before_name);
                self.error("Expecting property name or receiver type");
            } else {
                self.b.drop(before_name);
            }

            return if multi_declaration { DESTRUCTURING_DECLARATION } else { PROPERTY };
        }

        self.b.drop(before_name);

        // Destructuring declarations have no accessors or backing fields, so the following tokens are left to the caller
        if mode.accessors_allowed() && !multi_declaration {
            // It's only needed for non-local properties, because in local ones:
            // "val a = 1; b" must not be an infix call of b on "val ...;"

            self.b.enable_newlines();
            let has_new_line_with_semicolon = self.consume_if(SEMICOLON) && self.b.newline_before_current_token();
            self.b.restore_newlines_state();

            if !has_new_line_with_semicolon {
                let mut already_read = [false; 3];
                let mut property_component_kind = self.parse_property_component(&already_read);

                while let Some(kind) = property_component_kind {
                    already_read[kind as usize] = true;
                    property_component_kind = self.parse_property_component(&already_read);
                }

                if !self.at_set(EOL_OR_SEMICOLON_RBRACE_SET) {
                    if self.get_last_token() != SEMICOLON {
                        self.error_until(
                            "Property getter or setter expected",
                            DECLARATION_FIRST.union(ts(&[EOL_OR_SEMICOLON, LBRACE, RBRACE])),
                        );
                    }
                } else {
                    self.consume_if(SEMICOLON);
                }
            }
        }

        if multi_declaration {
            DESTRUCTURING_DECLARATION
        } else {
            PROPERTY
        }
    }

    fn parse_property_delegate_or_assignment(&mut self) -> bool {
        if self.at(BY_KEYWORD) {
            self.parse_property_delegate();
            return true;
        } else if self.at(EQ) {
            self.advance(); // EQ
            self.parse_expression();
            return true;
        }

        false
    }

    /*
     * propertyDelegate
     *   : "by" expression
     *   ;
     */
    fn parse_property_delegate(&mut self) {
        debug_assert!(self._at(BY_KEYWORD));
        let delegate = self.mark();
        self.advance(); // BY_KEYWORD
        self.parse_expression();
        self.b.done(delegate, PROPERTY_DELEGATE);
    }

    /*
     * (SimpleName (":" type){","})
     */
    pub(super) fn parse_multi_declaration_entry(&mut self, follow: TokenSet, recovery_set: TokenSet, mode: MultiDeclarationMode) {
        // Parsing multi-name, e.g.
        //   val (a, b) = foo()
        //   (val a: X = aa, var b) = foo()
        //   val [a, b] = foo()
        //   [val a: X, var b] = foo()
        self.b.disable_newlines();

        let is_parentheses = self.at(LPAR);
        let closing_brace = if is_parentheses { RPAR } else { RBRACKET };

        self.advance(); // LPAR | LBRACKET

        if !self.at_set(follow) {
            loop {
                if self.at(COMMA) {
                    self.error_and_advance("Expecting a name");
                } else if self.at(closing_brace) {
                    // For declaration similar to `val () = somethingCall()`
                    self.error("Expecting a name");
                    break;
                }
                let property = self.mark();

                match mode {
                    MultiDeclarationMode::Full => {
                        if self.at(VAL_KEYWORD) || self.at(VAR_KEYWORD) {
                            self.advance();
                        } else {
                            self.error_with_recovery("Expecting val or var keyword", Some(recovery_set));
                        }
                    }
                    MultiDeclarationMode::FullValOnly => {
                        if self.at(VAL_KEYWORD) {
                            self.advance();
                        } else {
                            self.error_with_recovery("Expecting val keyword", Some(recovery_set));
                        }
                    }
                    MultiDeclarationMode::Short => {
                        self.parse_modifier_list(COMMA_RPAR_RBRACKET_COLON_EQ_SET);
                    }
                }

                self.expect_rs(IDENTIFIER, "Expecting a name", recovery_set);

                if self.at(COLON) {
                    self.advance(); // COLON
                    self.parse_type_ref_with_recovery(follow);
                }

                // Renaming is only allowed in name-based destructuring
                if self.at(EQ) && closing_brace == RPAR {
                    self.advance();
                    self.parse_simple_name_expression();
                }

                self.b.done(property, DESTRUCTURING_DECLARATION_ENTRY);

                if !self.at(COMMA) {
                    break;
                }
                self.advance(); // COMMA
                if self.at(closing_brace) {
                    break;
                }
            }
        }

        self.expect_rs(closing_brace, if is_parentheses { "Expecting ')'" } else { "Expecting ']'" }, follow);
        self.b.restore_newlines_state();
    }

    /*
     * propertyComponent
     *   : modifiers ("get" | "set")
     *   :
     *        (     "get" "(" ")"
     *           |
     *              "set" "(" modifiers parameter ")"
     *           |
     *              "field"
     *        ) functionBody
     *   ;
     */
    fn parse_property_component(&mut self, not_allowed_kind: &[bool; 3]) -> Option<PropertyComponentKind> {
        let property_component = self.mark();

        self.parse_modifier_list(TokenSet::EMPTY);

        let property_component_kind = if self.at(GET_KEYWORD) {
            PropertyComponentKind::Get
        } else if self.at(SET_KEYWORD) {
            PropertyComponentKind::Set
        } else if self.at(FIELD_KEYWORD) {
            PropertyComponentKind::Field
        } else {
            self.b.rollback_to(property_component);
            return None;
        };

        if not_allowed_kind[property_component_kind as usize] {
            self.b.rollback_to(property_component);
            return None;
        }

        self.advance(); // GET_KEYWORD, SET_KEYWORD or FIELD_KEYWORD

        if !self.at(LPAR) && property_component_kind != PropertyComponentKind::Field {
            // Account for Jet-114 (val a : int get {...})
            if !self.at_set(ACCESSOR_FIRST_OR_PROPERTY_END) {
                self.error_until("Accessor body expected", ACCESSOR_FIRST_OR_PROPERTY_END.union(ts(&[LBRACE, LPAR, EQ])));
            } else {
                self.close_declaration_with_comment_binders(property_component, PROPERTY_ACCESSOR, true);
                return Some(property_component_kind);
            }
        }

        self.b.disable_newlines();

        if property_component_kind != PropertyComponentKind::Field {
            let parameter_list = self.mark();
            self.expect_rs(LPAR, "Expecting '('", RPAR_IDENTIFIER_COLON_LBRACE_EQ_SET);
            if property_component_kind == PropertyComponentKind::Set {
                let setter_parameter = self.mark();
                self.parse_modifier_list(COMMA_COLON_RPAR_SET);
                self.expect_rs(IDENTIFIER, "Expecting parameter name", RPAR_COLON_LBRACE_EQ_SET);

                if self.at(COLON) {
                    self.advance(); // COLON
                    self.parse_type_ref();
                }
                self.b.done(setter_parameter, VALUE_PARAMETER);
                if self.at(COMMA) {
                    self.advance(); // COMMA
                }
            }
            if !self.at(RPAR) {
                self.error_until("Expecting ')'", ts(&[RPAR, COLON, LBRACE, RBRACE, EQ, EOL_OR_SEMICOLON]));
            }
            if self.at(RPAR) {
                self.advance();
            }
            self.b.done(parameter_list, VALUE_PARAMETER_LIST);
        }
        self.b.restore_newlines_state();

        if self.at(COLON) {
            self.advance();

            self.parse_type_ref();
        }

        if property_component_kind != PropertyComponentKind::Field {
            self.parse_function_contract();
            self.parse_function_body();
        } else if self.at(EQ) {
            self.advance();
            self.parse_expression();
            self.consume_if(SEMICOLON);
        }

        if property_component_kind == PropertyComponentKind::Field {
            self.close_declaration_with_comment_binders(property_component, BACKING_FIELD, true);
        } else {
            self.close_declaration_with_comment_binders(property_component, PROPERTY_ACCESSOR, true);
        }

        Some(property_component_kind)
    }

    /*
     * function
     *   : modifiers "fun" typeParameters?
     *       (type ".")?
     *       SimpleName
     *       typeParameters? functionParameters (":" type)?
     *       typeConstraints
     *       functionBody?
     *   ;
     */
    /// Returns `None` only if `fail_if_identifier_exists` is set.
    pub(super) fn parse_function(&mut self, fail_if_identifier_exists: bool) -> Option<SyntaxKind> {
        debug_assert!(self._at(FUN_KEYWORD));

        self.advance(); // FUN_KEYWORD

        // Recovery for the case of class A { fun| }
        if self.at(RBRACE) {
            self.error("Function body expected");
            return Some(FUN);
        }

        let mut type_parameter_list_occurred = false;
        if self.at(LT) {
            self.parse_type_parameter_list(LBRACKET_LBRACE_RBRACE_LPAR_SET);
            type_parameter_list_occurred = true;
        }

        self.b.disable_joining_complex_tokens();

        let receiver_found = self.parse_receiver_type("function", FUNCTION_NAME_FOLLOW_SET);

        if self.at(IDENTIFIER) && fail_if_identifier_exists {
            self.b.restore_joining_complex_tokens_state();
            return None;
        }

        // function as expression has no name
        self.parse_function_or_property_name(receiver_found, "function", FUNCTION_NAME_FOLLOW_SET, FUNCTION_NAME_RECOVERY_SET, /*nameRequired = */ false);

        self.b.restore_joining_complex_tokens_state();

        if self.at(LT) {
            let mut error = self.mark();
            self.parse_type_parameter_list(LPAR_VALUE_PARAMETERS_FOLLOW_SET);
            if type_parameter_list_occurred {
                let finish_index = self.b.current_lexeme();
                self.b.rollback_to(error);
                error = self.mark();
                self.advance_n(finish_index - self.b.current_lexeme());
                self.b.error_marker(error, "Only one type parameter list is allowed for a function");
            } else {
                self.b.drop(error);
            }
            type_parameter_list_occurred = true;
        }

        if self.at(LPAR) {
            self.parse_value_parameter_list(false, /* typeRequired  = */ false, VALUE_PARAMETERS_FOLLOW_SET);
        } else {
            self.error("Expecting '('");
        }

        if self.at(COLON) {
            self.advance(); // COLON

            self.parse_type_ref();
        }

        let function_contract_occurred = self.parse_function_contract();

        self.parse_type_constraints_guarded(type_parameter_list_occurred);

        if !function_contract_occurred {
            self.parse_function_contract();
        }

        if self.at(SEMICOLON) {
            self.advance(); // SEMICOLON
        } else if self.at(EQ) || self.at(LBRACE) {
            self.parse_function_body();
        }

        Some(FUN)
    }

    /*
     *   (type "." | annotations)?
     */
    fn parse_receiver_type(&mut self, title: &str, name_follow: TokenSet) -> bool {
        let annotations = self.mark();
        let annotations_present = self.parse_annotations(AnnotationParsingMode::Default);
        let last_dot = self.last_dot_after_receiver();
        let receiver_present = last_dot != -1;
        if annotations_present {
            if receiver_present {
                self.b.rollback_to(annotations);
            } else {
                self.b.error_marker(annotations, "Annotations are not allowed in this position");
            }
        } else {
            self.b.drop(annotations);
        }

        if !receiver_present {
            return false;
        }

        self.with_truncated_builder(last_dot as u32, |p| p.parse_type_ref_without_intersections_or_unions());

        if self.at_set(RECEIVER_TYPE_TERMINATORS) {
            self.advance(); // expectation
        } else {
            self.error_with_recovery(format!("Expecting '.' before a {title} name"), Some(name_follow));
        }
        true
    }

    fn last_dot_after_receiver(&mut self) -> i64 {
        if self.at(LPAR) {
            let mut pattern = FirstBefore::new(receiver_terminator_look_for, lpar_pattern_stop_at);
            self.match_token_stream_predicate(&mut pattern as &mut dyn TokenStreamPattern)
        } else {
            let mut pattern = LastBefore::new(receiver_terminator_look_for, not_lpar_pattern_stop_at);
            self.match_token_stream_predicate(&mut pattern as &mut dyn TokenStreamPattern)
        }
    }

    /*
     * IDENTIFIER
     */
    fn parse_function_or_property_name(
        &mut self,
        receiver_found: bool,
        title: &str,
        name_follow: TokenSet,
        recovery_set: TokenSet,
        name_required: bool,
    ) {
        if !name_required && self.at_set(name_follow) {
            return; // no name
        }

        if self.expect(IDENTIFIER) {
            return;
        }

        self.error_with_recovery(
            format!("Expecting {title} name{}", if !receiver_found { " or receiver type" } else { "" }),
            Some(recovery_set),
        );
    }

    /*
     * functionBody
     *   : block
     *   : "=" element
     *   ;
     */
    fn parse_function_body(&mut self) {
        if self.at(LBRACE) {
            self.parse_block(true);
        } else if self.at(EQ) {
            self.advance(); // EQ
            self.parse_expression();
            self.consume_if(SEMICOLON);
        } else {
            self.error("Expecting function body");
        }
    }

    /*
     * block
     *   : "{" (expressions)* "}"
     *   ;
     */
    pub(super) fn parse_block(&mut self, collapse: bool) {
        let lazy_block = self.mark();

        self.b.enable_newlines();

        let has_opening_brace = self.expect_msg(LBRACE, "Expecting '{' to open a block");
        // isLazy is always true here (the PSI test data is produced by the lazy parser).
        let can_collapse = collapse && has_opening_brace;

        if can_collapse {
            self.advance_balanced_block();
        } else {
            self.parse_statements(false);
            self.expect_msg(RBRACE, "Expecting '}'");
        }

        self.b.restore_newlines_state();

        if can_collapse {
            // lazyBlock.collapse(BLOCK), then the lazy reparse of its contents.
            self.reparse_lazily(lazy_block, |p| p.parse_block_expression());
        } else {
            self.b.done(lazy_block, BLOCK);
        }
    }

    pub(super) fn advance_balanced_block(&mut self) {
        // Only used before the lazy reparse emulation rolls the element back, so the side effects
        // of `advance()` (joined token markers) do not matter and the builder can jump directly.
        if self.b.skip_balanced_block() {
            return;
        }
        let mut brace_count = 1;
        while !self.eof() {
            if self._at(LBRACE) {
                brace_count += 1;
            } else if self._at(RBRACE) {
                brace_count -= 1;
            }

            self.advance();

            if brace_count == 0 {
                break;
            }
        }
    }

    /*
     * delegationSpecifier{","}
     */
    fn parse_delegation_specifier_list(&mut self) {
        let list = self.mark();

        loop {
            if self.at(COMMA) {
                self.error_and_advance("Expecting a delegation specifier");
                continue;
            }
            self.parse_delegation_specifier();
            if !self.at(COMMA) {
                break;
            }
            self.advance(); // COMMA
        }

        self.b.done(list, SUPER_TYPE_LIST);
    }

    /*
     * delegationSpecifier
     *   : constructorInvocation // type and constructor arguments
     *   : userType
     *   : explicitDelegation
     *   ;
     *
     * explicitDelegation
     *   : userType "by" element
     *   ;
     */
    fn parse_delegation_specifier(&mut self) {
        let delegator = self.mark();
        let reference = self.mark();
        self.parse_type_ref();

        if self.at(BY_KEYWORD) {
            self.b.drop(reference);
            self.advance(); // BY_KEYWORD
            self.with_by_clause(|p| p.parse_expression());
            self.b.done(delegator, DELEGATED_SUPER_TYPE_ENTRY);
        } else if self.at(LPAR) {
            self.b.done(reference, CONSTRUCTOR_CALLEE);
            self.parse_value_argument_list();
            self.b.done(delegator, SUPER_TYPE_CALL_ENTRY);
        } else {
            self.b.drop(reference);
            self.b.done(delegator, SUPER_TYPE_ENTRY);
        }
    }

    /*
     * typeParameters
     *   : ("<" typeParameter{","} ">"
     *   ;
     */
    fn parse_type_parameter_list(&mut self, recovery_set: TokenSet) -> bool {
        let mut result = false;
        if self.at(LT) {
            let list = self.mark();

            self.b.disable_newlines();
            self.advance(); // LT

            loop {
                if self.at(COMMA) {
                    self.error_and_advance("Expecting type parameter declaration");
                }
                self.parse_type_parameter();

                if !self.at(COMMA) {
                    break;
                }
                self.advance(); // COMMA
                if self.at(GT) {
                    break;
                }
            }

            self.expect_rs(GT, "Missing '>'", recovery_set);
            self.b.restore_newlines_state();
            result = true;

            self.b.done(list, TYPE_PARAMETER_LIST);
        }
        result
    }

    /*
     * typeConstraints
     *   : ("where" typeConstraint{","})?
     *   ;
     */
    fn parse_type_constraints_guarded(&mut self, type_parameter_list_occurred: bool) {
        let error = self.mark();
        let constraints = self.parse_type_constraints();
        self.error_if(error, constraints && !type_parameter_list_occurred, "Type constraints are not allowed when no type parameters declared");
    }

    fn parse_type_constraints(&mut self) -> bool {
        if self.at(WHERE_KEYWORD) {
            self.parse_type_constraint_list();
            return true;
        }
        false
    }

    /*
     * typeConstraint{","}
     */
    fn parse_type_constraint_list(&mut self) {
        debug_assert!(self._at(WHERE_KEYWORD));

        self.advance(); // WHERE_KEYWORD

        let list = self.mark();

        loop {
            if self.at(COMMA) {
                self.error_and_advance("Type constraint expected");
            }
            self.parse_type_constraint();
            if !self.at(COMMA) {
                break;
            }
            self.advance(); // COMMA
        }

        self.b.done(list, TYPE_CONSTRAINT_LIST);
    }

    /*
     * typeConstraint
     *   : annotations SimpleName ":" type
     *   ;
     */
    fn parse_type_constraint(&mut self) {
        let constraint = self.mark();

        self.parse_annotations(AnnotationParsingMode::Default);

        let reference = self.mark();
        if self.expect_rs(IDENTIFIER, "Expecting type parameter name", COLON_COMMA_LBRACE_RBRACE_TYPE_REF_FIRST_SET) {
            self.b.done(reference, REFERENCE_EXPRESSION);
        } else {
            self.b.drop(reference);
        }

        self.expect_rs(COLON, "Expecting ':' before the upper bound", LBRACE_RBRACE_TYPE_REF_FIRST_SET);

        self.parse_type_ref();

        self.b.done(constraint, TYPE_CONSTRAINT);
    }

    fn parse_function_contract(&mut self) -> bool {
        if self.at(CONTRACT_KEYWORD) {
            self.parse_contract_description_block();
            return true;
        }
        false
    }

    /*
     * typeParameter
     *   : modifiers SimpleName (":" userType)?
     *   ;
     */
    fn parse_type_parameter(&mut self) {
        if self.at_set(TYPE_PARAMETER_GT_RECOVERY_SET) {
            self.error("Type parameter declaration expected");
            return;
        }

        let mark = self.mark();

        self.parse_modifier_list(GT_COMMA_COLON_SET);

        self.expect_rs(IDENTIFIER, "Type parameter name expected", TokenSet::EMPTY);

        if self.at(COLON) {
            self.advance(); // COLON
            self.parse_type_ref();
        }

        self.b.done(mark, TYPE_PARAMETER);
    }

    /*
     * type
     *   : typeModifiers typeReference
     *   ;
     *
     * typeReference
     *   : functionType
     *   : userType
     *   : nullableType
     *   : "dynamic"
     *   ;
     *
     * nullableType
     *   : typeReference "?"
     *   ;
     */
    pub(super) fn parse_type_ref(&mut self) {
        self.parse_type_ref_with_recovery(TokenSet::EMPTY);
    }

    pub(super) fn parse_type_ref_without_intersections_or_unions(&mut self) {
        self.parse_type_ref_full(TokenSet::EMPTY, /* allowSimpleIntersectionTypes */ false, /* allowUnionTypes */ false);
    }

    pub(super) fn parse_type_ref_with_recovery(&mut self, extra_recovery_set: TokenSet) {
        // The parser of Kotlin 2.4 has no union types (rich errors, a later version's feature):
        // `A | B` in a type is a syntax error (`catch (e: A | B)`).
        self.parse_type_ref_full(extra_recovery_set, /* allowSimpleIntersectionTypes */ true, /* allowUnionTypes */ false);
    }

    fn parse_type_ref_full(&mut self, extra_recovery_set: TokenSet, allow_simple_intersection_types: bool, allow_union_types: bool) {
        let type_ref_marker = self.parse_type_ref_contents(extra_recovery_set, allow_simple_intersection_types, allow_union_types);
        self.b.done(type_ref_marker, TYPE_REFERENCE);
    }

    // The extraRecoverySet is needed for the foo(bar<x, 1, y>(z)) case, to tell whether we should stop
    // on expression-indicating symbols or not
    fn parse_type_ref_contents(
        &mut self,
        extra_recovery_set: TokenSet,
        allow_simple_intersection_types: bool,
        allow_union_types: bool,
    ) -> Marker {
        let mut type_ref_marker = self.mark();

        self.parse_type_modifier_list();

        let lookahead = self.lookahead(1);
        let lookahead2 = self.lookahead(2);
        let mut type_before_dot = true;
        let with_context_receiver = self.at(CONTEXT_KEYWORD) && lookahead == LPAR;
        let mut was_function_type_parsed = false;

        let context_receivers_start = self.mark();

        if with_context_receiver {
            self.parse_context_parameter_or_receiver_list(true);
        }

        let mut type_element_marker = self.mark();

        if self.at(IDENTIFIER) && !(lookahead == DOT && lookahead2 == IDENTIFIER) && lookahead != LT && self.at(DYNAMIC_KEYWORD) {
            let dynamic_type = self.mark();
            self.advance(); // DYNAMIC_KEYWORD
            self.b.done(dynamic_type, DYNAMIC_TYPE);
        } else if self.at(IDENTIFIER) || self.at(PACKAGE_KEYWORD) || self.at_parenthesized_mutable_for_platform_types(0) {
            self.parse_user_type();
        } else if self.at(LPAR) {
            let function_or_parenthesized_type = self.mark();

            // This may be a function parameter list or just a parenthesized type
            self.advance(); // LPAR
            let m = self.parse_type_ref_contents(TokenSet::EMPTY, /* allowSimpleIntersectionTypes */ true, /* allowUnionTypes */ false);
            self.b.drop(m); // parenthesized types, no reference element around it is needed

            if self.at(RPAR) && self.lookahead(1) != ARROW {
                // It's a parenthesized type
                //    (A)
                self.advance();
                self.b.drop(function_or_parenthesized_type);
            } else {
                // This must be a function type
                //   (A, B) -> C
                // or
                //   (a : A) -> C
                self.b.rollback_to(function_or_parenthesized_type);
                let function_type = self.b.precede(context_receivers_start);
                self.parse_function_type(function_type);
                was_function_type_parsed = true;
            }
        } else {
            self.error_with_recovery("Type expected", Some(TYPE_EXPECTED_RECOVERY_SET.union(extra_recovery_set)));
            type_before_dot = false;
        }

        // Disabling token merge is required for cases like
        //    Int?.(Foo) -> Bar
        self.b.disable_joining_complex_tokens();
        type_element_marker = self.parse_nullable_type_suffix(type_element_marker);
        self.b.restore_joining_complex_tokens_state();

        let mut was_intersection = false;
        if allow_simple_intersection_types && self.at(AND) {
            let left_type_ref = type_element_marker;

            type_element_marker = self.b.precede(type_element_marker);
            let intersection_type = self.b.precede(left_type_ref);

            self.b.done(left_type_ref, TYPE_REFERENCE);

            self.advance(); // &
            self.parse_type_ref_full(extra_recovery_set, /* allowSimpleIntersectionTypes */ true, /* allowUnionTypes */ false);

            self.b.done(intersection_type, INTERSECTION_TYPE);
            was_intersection = true;
        }

        let mut was_union = false;
        if allow_union_types && self.at(OR) {
            let first_type_ref = type_ref_marker;

            type_ref_marker = self.b.precede(type_ref_marker);
            let union_type = self.b.precede(first_type_ref);

            self.b.done(first_type_ref, TYPE_REFERENCE);

            while self.at(OR) {
                self.advance(); // |
                self.parse_type_ref_full(extra_recovery_set, /* allowSimpleUnionTypes */ true, /* allowUnionTypes */ false);
            }

            self.b.done(union_type, UNION_TYPE);
            was_union = true;
        }

        if type_before_dot && self.at(DOT) && !was_intersection && !was_union && !was_function_type_parsed {
            // This is a receiver for a function type
            //  A.(B) -> C
            //   ^

            let function_type = self.b.precede(context_receivers_start);

            let receiver_type_ref = self.b.precede(type_element_marker);
            let receiver_type = self.b.precede(receiver_type_ref);
            self.b.done(receiver_type_ref, TYPE_REFERENCE);
            self.b.done(receiver_type, FUNCTION_TYPE_RECEIVER);

            self.advance(); // DOT

            if self.at(LPAR) {
                self.parse_function_type(function_type);
            } else {
                self.b.drop(function_type);
                self.error("Expecting function type");
            }

            was_function_type_parsed = true;
        }

        if with_context_receiver && !was_function_type_parsed {
            self.error_with_recovery("Function type expected expected", Some(TYPE_EXPECTED_RECOVERY_SET.union(extra_recovery_set)));
        }

        self.b.drop(type_element_marker);
        self.b.drop(context_receivers_start);
        type_ref_marker
    }

    fn parse_nullable_type_suffix(&mut self, mut type_element_marker: Marker) -> Marker {
        // ?: is joined regardless of joining state
        while self.at(QUEST) && self.b.raw_lookup(1) != COLON {
            let precede = self.b.precede(type_element_marker);
            self.advance(); // QUEST
            self.b.done(type_element_marker, NULLABLE_TYPE);
            type_element_marker = precede;
        }
        type_element_marker
    }

    /*
     * userType
     *   : simpleUserType{"."}
     *   ;
     *
     *   recovers on platform types:
     *    - Foo!
     *    - (Mutable)List<Foo>!
     *    - Array<(out) Foo>!
     */
    fn parse_user_type(&mut self) {
        let mut user_type = self.mark();

        if self.at(PACKAGE_KEYWORD) {
            let keyword = self.mark();
            self.advance(); // PACKAGE_KEYWORD
            self.b.error_marker(keyword, "Expecting an element");
            self.expect_rs(DOT, "Expecting '.'", ts(&[IDENTIFIER, LBRACE, RBRACE]));
        }

        let mut reference = self.mark();
        loop {
            self.recover_on_parenthesized_word_for_platform_types(0, "Mutable", true);

            if self.expect_rs(IDENTIFIER, "Expecting type name", USER_TYPE_NAME_RECOVERY_SET) {
                self.b.done(reference, REFERENCE_EXPRESSION);
            } else {
                self.b.drop(reference);
                break;
            }

            self.parse_type_argument_list();

            self.recover_on_platform_type_suffix();

            if !self.at(DOT) {
                break;
            }
            if self.lookahead(1) == LPAR && !self.at_parenthesized_mutable_for_platform_types(1) {
                // This may be a receiver for a function type
                //   Int.(Int) -> Int
                break;
            }

            let precede = self.b.precede(user_type);
            self.b.done(user_type, USER_TYPE);
            user_type = precede;

            self.advance(); // DOT
            reference = self.mark();
        }

        self.b.done(user_type, USER_TYPE);
    }

    fn at_parenthesized_mutable_for_platform_types(&mut self, offset: usize) -> bool {
        self.recover_on_parenthesized_word_for_platform_types(offset, "Mutable", false)
    }

    fn recover_on_parenthesized_word_for_platform_types(&mut self, offset: usize, word: &str, consume: bool) -> bool {
        // Array<(out) Foo>! or (Mutable)List<Bar>!
        if self.lookahead(offset) == LPAR
            && self.lookahead(offset + 1) == IDENTIFIER
            && self.lookahead(offset + 2) == RPAR
            && self.lookahead(offset + 3) == IDENTIFIER
        {
            let error = self.mark();

            self.advance_n(offset);

            self.advance(); // LPAR
            if self.b.token_text() != Some(word) {
                // something other than "out" / "Mutable"
                self.b.rollback_to(error);
                return false;
            } else {
                self.advance(); // IDENTIFIER('out')
                self.advance(); // RPAR

                if consume {
                    self.b.error_marker(error, "Unexpected tokens");
                } else {
                    self.b.rollback_to(error);
                }

                return true;
            }
        }
        false
    }

    fn recover_on_platform_type_suffix(&mut self) {
        // Recovery for platform types
        if self.at(EXCL) {
            let error = self.mark();
            self.advance(); // EXCL
            self.b.error_marker(error, "Unexpected token");
        }
    }

    /*
     *  (optionalProjection type){","}
     */
    fn parse_type_argument_list(&mut self) {
        if !self.at(LT) {
            return;
        }

        let list = self.mark();

        self.try_parse_type_argument_list(TokenSet::EMPTY);

        self.b.done(list, TYPE_ARGUMENT_LIST);
    }

    pub(super) fn try_parse_type_argument_list(&mut self, extra_recovery_set: TokenSet) -> bool {
        self.b.disable_newlines();
        self.advance(); // LT

        loop {
            let projection = self.mark();

            self.recover_on_parenthesized_word_for_platform_types(0, "out", true);

            // Currently we do not allow annotations on star projections and probably we should not
            // Annotations on other kinds of type arguments should be parsed as common type annotations (within parseTypeRef call)
            self.parse_type_argument_modifier_list();

            if self.at(MUL) {
                self.advance(); // MUL
            } else {
                self.parse_type_ref_with_recovery(extra_recovery_set);
            }
            self.b.done(projection, TYPE_PROJECTION);
            if !self.at(COMMA) {
                break;
            }
            self.advance(); // COMMA
            if self.at(GT) {
                break;
            }
        }

        let at_gt = self.at(GT);
        if !at_gt {
            self.error("Expecting a '>'");
        } else {
            self.advance(); // GT
        }
        self.b.restore_newlines_state();
        at_gt
    }

    /*
     * functionType
     *   : (type ".")? "(" parameter{","}? ")" "->" type?
     *   ;
     */
    fn parse_function_type(&mut self, function_type: Marker) {
        let m = self.parse_function_type_contents(function_type);
        self.b.done(m, FUNCTION_TYPE);
    }

    fn parse_function_type_contents(&mut self, function_type: Marker) -> Marker {
        debug_assert!(self._at(LPAR));

        self.parse_value_parameter_list(true, /* typeRequired  = */ true, TokenSet::EMPTY);

        self.expect_rs(ARROW, "Expecting '->' to specify return type of a function type", TYPE_REF_FIRST);
        self.parse_type_ref();

        function_type
    }

    /*
     * functionParameters
     *   : "(" functionParameter{","}? ")"
     *   ;
     *
     * functionParameter
     *   : modifiers functionParameterRest
     *   ;
     *
     * functionParameterRest
     *   : parameter ("=" element)?
     *   ;
     */
    fn parse_value_parameter_list(&mut self, is_function_type_contents: bool, type_required: bool, recovery_set: TokenSet) {
        debug_assert!(self._at(LPAR));
        let parameters = self.mark();

        self.b.disable_newlines();

        self.value_parameter_loop(
            is_function_type_contents,
            recovery_set,
            ParameterParser::ValueParameterList { is_function_type_contents, type_required },
        );

        self.b.restore_newlines_state();

        self.b.done(parameters, VALUE_PARAMETER_LIST);
    }

    fn parse_parameter(&mut self, parser: ParameterParser) -> bool {
        match parser {
            ParameterParser::ValueParameterOrTypeRef { in_function_type } => self.parse_value_parameter_or_type_ref(in_function_type),
            ParameterParser::ValueParameterList { is_function_type_contents, type_required } => {
                if is_function_type_contents {
                    if !self.try_parse_value_parameter(type_required) {
                        let value_parameter = self.mark();
                        self.parse_function_type_value_parameter_modifier_list();
                        self.parse_type_ref();
                        self.close_declaration_with_comment_binders(value_parameter, VALUE_PARAMETER, false);
                    }
                } else {
                    self.parse_value_parameter(type_required);
                }
                true
            }
        }
    }

    /// Returns `true` if the parsing of the entire parameter loop is correct
    fn value_parameter_loop(&mut self, in_function_type_context: bool, recovery_set: TokenSet, parse_parameter: ParameterParser) -> bool {
        self.advance(); // LPAR

        let mut no_error = true;

        if !self.at(RPAR) && !self.at_set(recovery_set) {
            loop {
                let offset_before = self.b.current_offset();
                if self.at(RPAR) {
                    break;
                }

                no_error = self.parse_parameter(parse_parameter) && no_error;

                if self.at(COMMA) {
                    self.advance(); // COMMA
                } else if self.at(COLON) {
                    // recovery for the case "fun bar(x: Array<Int> : Int)" when we've just parsed "x: Array<Int>"
                    // error should be reported in the `parseValueParameter` call
                    continue;
                } else {
                    if !self.at(RPAR) {
                        self.error("Expecting comma or ')'");
                        no_error = false;
                    }
                    if !self.at_set(if in_function_type_context { LAMBDA_VALUE_PARAMETER_FIRST } else { VALUE_PARAMETER_FIRST }) {
                        break;
                    }
                    if offset_before == self.b.current_offset() {
                        break;
                    }
                }
            }
        }

        self.expect_rs(RPAR, "Expecting ')'", recovery_set) && no_error
    }

    /*
     * functionParameter
     *   : modifiers ("val" | "var")? parameter ("=" element)?
     *   ;
     */
    fn try_parse_value_parameter(&mut self, type_required: bool) -> bool {
        self.parse_value_parameter_impl(true, type_required)
    }

    pub(super) fn parse_value_parameter(&mut self, type_required: bool) {
        self.parse_value_parameter_impl(false, type_required);
    }

    fn parse_value_parameter_impl(&mut self, rollback_on_failure: bool, type_required: bool) -> bool {
        let parameter = self.mark();

        self.parse_modifier_list(NO_MODIFIER_BEFORE_FOR_VALUE_PARAMETER);

        if self.at(VAR_KEYWORD) || self.at(VAL_KEYWORD) {
            self.advance(); // VAR_KEYWORD | VAL_KEYWORD
        }

        if !self.parse_function_parameter_rest(type_required) && rollback_on_failure {
            self.b.rollback_to(parameter);
            return false;
        }

        self.close_declaration_with_comment_binders(parameter, VALUE_PARAMETER, false);
        true
    }

    /*
     * functionParameterRest
     *   : parameter ("=" element)?
     *   ;
     */
    fn parse_function_parameter_rest(&mut self, type_required: bool) -> bool {
        let mut no_errors = true;

        if self.at(COMMA) || self.at(RPAR) {
            self.error("Expecting a parameter declaration");
            no_errors = false;
        } else if self.at(IDENTIFIER) && self.lookahead(1) == LT {
            // Recovery for the case 'fun foo(Array<String>) {}'
            self.error("Parameter name expected");
            no_errors = false;
            self.parse_type_ref();
        } else if self.at(COLON) {
            // Recovery for the case 'fun foo(: Int) {}'
            self.error("Parameter name expected");
            // We keep noErrors == true so that unnamed parameters starting with ":" are not rolled back during parsing of functional types
            self.advance(); // COLON
            self.parse_type_ref();
        } else {
            self.expect_rs(IDENTIFIER, "Parameter name expected", PARAMETER_NAME_RECOVERY_SET);

            if self.at(COLON) {
                self.advance(); // COLON

                if self.at(IDENTIFIER) && self.lookahead(1) == COLON {
                    // recovery for the case "fun foo(x: y: Int)" when we're at "y: " it's likely that this is a name of the next parameter,
                    // not a type reference of the current one
                    self.error("Type reference expected");
                    return false;
                }

                self.parse_type_ref();
            } else if type_required {
                self.error_with_recovery("Parameters must have type annotation", Some(PARAMETER_NAME_RECOVERY_SET));
                no_errors = false;
            }
        }

        if self.at(EQ) {
            self.advance(); // EQ
            self.parse_expression();
        }

        no_errors
    }
}

fn generate_annotation_target_error_message(keyword: SyntaxKind) -> String {
    let k = keyword.debug_name();
    format!("Expecting \"{k}:\" prefix for {k} annotations")
}
