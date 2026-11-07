// Port of compiler/psi/parser/src/org/jetbrains/kotlin/parsing/KotlinExpressionParsing.java (and of
// the precedence table in compiler/psi/psi-api/src/org/jetbrains/kotlin/lang/BinaryOperationPrecedence.kt)
// from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
// contributors, Apache License 2.0). Modified: translated to Rust.

use crate::builder::{Binder, Marker};
use crate::kind::SyntaxKind::{self, *};
use crate::kind::TokenSet;

use super::kotlin_parsing::{
    AnnotationParsingMode, DeclarationParsingMode, ModifierDetector, MultiDeclarationMode, NameParsingMode, EXPRESSION_FIRST,
    EXPRESSION_FOLLOW, PARAMETER_NAME_RECOVERY_SET,
};
use super::Parser;

const fn ts(kinds: &[SyntaxKind]) -> TokenSet {
    TokenSet::new(kinds)
}

const WHEN_CONDITION_RECOVERY_SET: TokenSet = ts(&[RBRACE, IN_KEYWORD, NOT_IN, IS_KEYWORD, NOT_IS, ELSE_KEYWORD]);
const WHEN_CONDITION_RECOVERY_SET_WITH_ARROW: TokenSet =
    ts(&[RBRACE, IN_KEYWORD, NOT_IN, IS_KEYWORD, NOT_IS, ELSE_KEYWORD, ARROW, DOT]);

const TOKEN_SET_TO_FOLLOW_AFTER_DESTRUCTURING_DECLARATION_IN_LAMBDA: TokenSet = ts(&[ARROW, COMMA, COLON]);
const TOKEN_SET_TO_FOLLOW_AFTER_DESTRUCTURING_DECLARATION_IN_LAMBDA_RECOVERY: TokenSet =
    TOKEN_SET_TO_FOLLOW_AFTER_DESTRUCTURING_DECLARATION_IN_LAMBDA.union(PARAMETER_NAME_RECOVERY_SET);
const EQ_RPAR_SET: TokenSet = ts(&[EQ, RPAR]);
const ARROW_SET: TokenSet = ts(&[ARROW]);
const ARROW_COMMA_SET: TokenSet = ts(&[ARROW, COMMA]);
const IN_KEYWORD_R_PAR_COLON_SET: TokenSet = ts(&[IN_KEYWORD, RPAR, COLON]);
const IN_KEYWORD_L_BRACE_SET: TokenSet = ts(&[IN_KEYWORD, LBRACE]);
const IN_KEYWORD_L_BRACE_RECOVERY_SET: TokenSet = IN_KEYWORD_L_BRACE_SET.union(PARAMETER_NAME_RECOVERY_SET);
const COLON_IN_KEYWORD_SET: TokenSet = ts(&[COLON, IN_KEYWORD]);
const L_PAR_L_BRACE_R_PAR_SET: TokenSet = ts(&[LPAR, LBRACE, RPAR]);
const IN_KEYWORD_SET: TokenSet = ts(&[IN_KEYWORD]);
const TRY_CATCH_RECOVERY_TOKEN_SET: TokenSet = ts(&[LBRACE, RBRACE, FINALLY_KEYWORD, CATCH_KEYWORD]);

const TYPE_ARGUMENT_LIST_STOPPERS: TokenSet = ts(&[
    INTEGER_LITERAL, FLOAT_LITERAL, CHARACTER_LITERAL, INTERPOLATION_PREFIX, OPEN_QUOTE,
    PACKAGE_KEYWORD, AS_KEYWORD, TYPE_ALIAS_KEYWORD, INTERFACE_KEYWORD, CLASS_KEYWORD, THIS_KEYWORD, VAL_KEYWORD, VAR_KEYWORD,
    FUN_KEYWORD, FOR_KEYWORD, NULL_KEYWORD,
    TRUE_KEYWORD, FALSE_KEYWORD, IS_KEYWORD, THROW_KEYWORD, RETURN_KEYWORD, BREAK_KEYWORD,
    CONTINUE_KEYWORD, OBJECT_KEYWORD, IF_KEYWORD, TRY_KEYWORD, ELSE_KEYWORD, WHILE_KEYWORD, DO_KEYWORD,
    WHEN_KEYWORD, RBRACKET, RBRACE, RPAR, PLUSPLUS, MINUSMINUS, EXCLEXCL,
    //            MUL,
    PLUS, MINUS, EXCL, DIV, PERC, LTEQ,
    // TODO GTEQ,   foo<bar, baz>=x
    EQEQEQ, EXCLEQEQEQ, EQEQ, EXCLEQ, ANDAND, OROR, SAFE_ACCESS, ERROR_SAFE_ACCESS, ELVIS,
    SEMICOLON, RANGE, RANGE_UNTIL, EQ, MULTEQ, DIVEQ, PERCEQ, PLUSEQ, MINUSEQ, NOT_IN, NOT_IS,
    COLONCOLON,
    COLON,
]);

pub(super) const STATEMENT_FIRST: TokenSet = EXPRESSION_FIRST
    .union(ts(&[
        // declaration
        FUN_KEYWORD, VAL_KEYWORD, VAR_KEYWORD, INTERFACE_KEYWORD, CLASS_KEYWORD, TYPE_ALIAS_KEYWORD,
    ]))
    .union(TokenSet::MODIFIER_KEYWORDS);

const STATEMENT_NEW_LINE_QUICK_RECOVERY_SET: TokenSet =
    STATEMENT_FIRST.intersect(TokenSet::KEYWORDS.minus(ts(&[IN_KEYWORD]))).union(ts(&[EOL_OR_SEMICOLON]));

const ALLOW_NEWLINE_OPERATIONS: TokenSet = ts(&[
    DOT, SAFE_ACCESS, ERROR_SAFE_ACCESS,
    COLON, AS_KEYWORD, AS_SAFE,
    ELVIS,
    // Can't allow `is` and `!is` because of when entry conditions: IS_KEYWORD, NOT_IS,
    ANDAND,
    OROR,
]);

// KtTokenSets
const POSTFIX_OPERATIONS: TokenSet = ts(&[PLUSPLUS, MINUSMINUS, EXCLEXCL, DOT, SAFE_ACCESS, ERROR_SAFE_ACCESS]);
const PREFIX_OPERATIONS: TokenSet = ts(&[MINUS, PLUS, MINUSMINUS, PLUSPLUS, EXCL]);

/// `BinaryOperationPrecedence`, ordered from the highest-binding (`AS`) to the lowest-binding
/// (`ASSIGNMENT`); the value is the enum ordinal and `higherPriority` is `ordinal - 1`.
type Precedence = u8;
const AS: Precedence = 0;
const INFIX: Precedence = 4;
const IN_OR_IS: Precedence = 6;
const MIN_BINARY_OPERATION_PRECEDENCE: Precedence = AS;
const MAX_BINARY_OPERATION_PRECEDENCE: Precedence = 11;

/// `TOKEN_TO_BINARY_PRECEDENCE_MAP_WITH_SOFT_IDENTIFIERS`
fn binary_precedence(token: SyntaxKind) -> Option<Precedence> {
    Some(match token {
        AS_KEYWORD | AS_SAFE => AS,
        MUL | DIV | PERC => 1,
        PLUS | MINUS => 2,
        RANGE | RANGE_UNTIL => 3,
        IDENTIFIER => INFIX,
        t if t.is_soft_keyword() => INFIX,
        ELVIS => 5,
        IN_KEYWORD | NOT_IN | IS_KEYWORD | NOT_IS => IN_OR_IS,
        LT | GT | LTEQ | GTEQ => 7,
        EQEQ | EXCLEQ | EQEQEQ | EXCLEQEQEQ => 8,
        ANDAND => 9,
        OROR => 10,
        EQ | PLUSEQ | MINUSEQ | MULTEQ | DIVEQ | PERCEQ => 11,
        _ => return None,
    })
}

impl<'t> Parser<'t> {
    /*
     * element
     *   : annotations element
     *   : "(" element ")" // see tupleLiteral
     *   : literalConstant
     *   : functionLiteral
     *   : tupleLiteral
     *   : "null"
     *   : "this" ("<" type ">")?
     *   : expressionWithPrecedences
     *   : if
     *   : try
     *   : "typeof" "(" element ")"
     *   : "new" constructorInvocation
     *   : objectLiteral
     *   : declaration
     *   : jump
     *   : loop
     *   // block is syntactically equivalent to a functionLiteral with no parameters
     *   ;
     */
    pub(super) fn parse_expression(&mut self) {
        self.parse_expression_with_message("Expecting an expression");
    }

    fn parse_expression_with_message(&mut self, message_if_not_expression_first: &'static str) {
        if !self.at_set(EXPRESSION_FIRST) {
            self.error(message_if_not_expression_first);
            return;
        }

        self.parse_binary_expression(MAX_BINARY_OPERATION_PRECEDENCE);
    }

    /// `element (operation element)*`
    ///
    /// Returns minPrecedence that should be considered during further parsing.
    /// It's actual for `IS` operation because it's handled in a special way since it doesn't use recursive parsing on RHS
    fn parse_binary_expression(&mut self, max_precedence: Precedence) -> Precedence {
        let mut expression = self.mark();

        self.parse_prefix_expression();

        let mut min_precedence = MIN_BINARY_OPERATION_PRECEDENCE;

        while !self.interrupted_with_new_line() {
            let operation = self.tt();
            if operation == EOF {
                break;
            }

            /*
                Match all allowed operations with the current or higher priority (lower precedence) at once.
                For instance, if the precedence is COMPARISON, we can match ADDITIVE, MULTIPLICATIVE but cannot match CONJUNCTION.
                The lowest priority is ASSIGNMENT.

                If the map doesn't contain the given token, the further parsing is not performed. Later that token either will be handled
                by an outer 'parseBinaryExpression()' call with a lower binary priority (higher precedence) or will not be handled at all
                if the expression is not binary.

                All Kotlin binary operations are syntactically left-associative.
                That's why we always use higher priority on recursive `parseBinaryExpression` call.

                If a right-associative operation is added, the same priority instead of the highest should be passed to the recursive call.
            */
            let Some(next_precedence) = binary_precedence(operation) else { break };
            if next_precedence > max_precedence || next_precedence < min_precedence {
                break;
            }

            if next_precedence == INFIX && operation.is_soft_keyword() {
                // Remap soft keywords and modifiers that are treated as infix functions since there is no mutating `atSetWithRemap` call
                self.b.remap_current_token(IDENTIFIER);
            }

            self.parse_operation_reference();

            let result_type = match operation {
                AS_KEYWORD | AS_SAFE => {
                    self.parse_type_ref_without_intersections_or_unions();
                    min_precedence = AS;
                    BINARY_WITH_TYPE
                }
                IS_KEYWORD | NOT_IS => {
                    self.parse_type_ref_without_intersections_or_unions();
                    // The handling of `is`, it doesn't parse RHS recursively and greedily.
                    // To prevent parsing of more prioritized operations next to `is` (for instance, INFIX, RANGE, and others),
                    // use the `minPrecedence` in addition to `maxPrecedence`.
                    min_precedence = IN_OR_IS;
                    IS_EXPRESSION
                }
                _ => {
                    // Parse operations with higher priorities greedily.
                    min_precedence = self.parse_binary_expression(next_precedence - 1);
                    BINARY_EXPRESSION
                }
            };

            self.b.done(expression, result_type);
            expression = self.b.precede(expression);
        }

        self.b.drop(expression);

        min_precedence
    }

    /*
     * label prefixExpression
     */
    fn parse_labeled_expression(&mut self) {
        let expression = self.mark();
        self.parse_label_definition();
        self.parse_prefix_expression();
        self.b.done(expression, LABELED_EXPRESSION);
    }

    /*
     * operation? prefixExpression
     */
    fn parse_prefix_expression(&mut self) {
        if self.at(AT) {
            if !self.parse_local_declaration(/* rollbackIfDefinitelyNotExpression = */ false, false) {
                let expression = self.mark();
                self.parse_annotations(AnnotationParsingMode::Default);
                self.parse_prefix_expression();
                self.b.done(expression, ANNOTATED_EXPRESSION);
            }
        } else {
            self.b.disable_joining_complex_tokens();
            if self.is_at_label_definition_or_missing_identifier() {
                self.b.restore_joining_complex_tokens_state();
                self.parse_labeled_expression();
            } else if self.at_set(PREFIX_OPERATIONS) {
                let expression = self.mark();

                self.parse_operation_reference();

                self.b.restore_joining_complex_tokens_state();

                self.parse_prefix_expression();
                self.b.done(expression, PREFIX_EXPRESSION);
            } else {
                self.b.restore_joining_complex_tokens_state();
                self.parse_postfix_expression();
            }
        }
    }

    /*
     * doubleColonSuffix
     *   : "::" SimpleName typeArguments?
     *   ;
     */
    fn parse_double_colon_suffix(&mut self, expression: Marker) -> bool {
        if !self.at(COLONCOLON) {
            return false;
        }

        self.advance(); // COLONCOLON

        if self.at(CLASS_KEYWORD) {
            self.advance(); // CLASS_KEYWORD

            self.b.done(expression, CLASS_LITERAL_EXPRESSION);
            return true;
        }

        self.parse_simple_name_expression();

        if self.at(LT) {
            let type_argument_list = self.mark();
            if self.try_parse_type_argument_list(TYPE_ARGUMENT_LIST_STOPPERS) {
                self.b.error_marker(type_argument_list, "Type arguments are not allowed");
            } else {
                self.b.rollback_to(type_argument_list);
            }
        }

        if self.at(LPAR) && !self.b.newline_before_current_token() {
            let lpar = self.mark();
            self.parse_call_suffix();
            self.b.error_marker(
                lpar,
                "This syntax is reserved for future use; to call a reference, enclose it in parentheses: (foo::bar)(args)",
            );
        }

        self.b.done(expression, CALLABLE_REFERENCE_EXPRESSION);
        true
    }

    fn skip_question_marks_before_double_colon(&mut self) {
        if self.at(QUEST) {
            let mut k = 1;
            while self.lookahead(k) == QUEST {
                k += 1;
            }
            if self.lookahead(k) == COLONCOLON {
                while k > 0 {
                    self.advance(); // QUEST
                    k -= 1;
                }
            }
        }
    }

    /*
     * postfixUnaryExpression
     *   : atomicExpression postfixUnaryOperation*
     *   ;
     *
     * postfixUnaryOperation
     *   : "++" : "--" : "!!"
     *   : typeArguments? valueArguments (getEntryPoint? functionLiteral)
     *   : typeArguments (getEntryPoint? functionLiteral)
     *   : arrayAccess
     *   : memberAccessOperation postfixUnaryExpression // TODO: Review
     *   ;
     */
    fn parse_postfix_expression(&mut self) {
        let mut expression = self.mark();

        let mut first_expression_parsed = if self.at(COLONCOLON) {
            let m = self.mark();
            self.parse_double_colon_suffix(m)
        } else {
            self.parse_atomic_expression()
        };

        loop {
            if self.interrupted_with_new_line() {
                break;
            } else if self.at(LBRACKET) {
                self.parse_array_access();
                self.b.done(expression, ARRAY_ACCESS_EXPRESSION);
            } else if self.parse_call_suffix() {
                self.b.done(expression, CALL_EXPRESSION);
            } else if self.at(DOT) || self.at(SAFE_ACCESS) || self.at(ERROR_SAFE_ACCESS) {
                let expression_type = if self.at(DOT) {
                    DOT_QUALIFIED_EXPRESSION
                } else if self.at(SAFE_ACCESS) {
                    SAFE_ACCESS_EXPRESSION
                } else {
                    ERROR_SAFE_ACCESS_EXPRESSION
                };
                self.advance(); // DOT or SAFE_ACCESS

                if !first_expression_parsed {
                    self.b.drop(expression);
                    expression = self.mark();
                    first_expression_parsed = self.parse_atomic_expression();
                    continue;
                }

                self.parse_selector_call_expression();

                self.b.done(expression, expression_type);
            } else if self.at_set(POSTFIX_OPERATIONS) {
                self.parse_operation_reference();
                self.b.done(expression, POSTFIX_EXPRESSION);
            } else {
                self.skip_question_marks_before_double_colon();
                if !self.parse_double_colon_suffix(expression) {
                    break;
                }
            }
            expression = self.b.precede(expression);
        }
        self.b.drop(expression);
    }

    /*
     * callSuffix
     *   : typeArguments? valueArguments annotatedLambda
     *   : typeArguments annotatedLambda
     *   ;
     */
    fn parse_call_suffix(&mut self) -> bool {
        if self.parse_call_with_closure() {
            // do nothing
        } else if self.at(LPAR) {
            self.parse_value_argument_list();
            self.parse_call_with_closure();
        } else if self.at(LT) {
            let type_argument_list = self.mark();
            if self.try_parse_type_argument_list(TYPE_ARGUMENT_LIST_STOPPERS) {
                self.b.done(type_argument_list, TYPE_ARGUMENT_LIST);
                if !self.b.newline_before_current_token() && self.at(LPAR) {
                    self.parse_value_argument_list();
                }
                self.parse_call_with_closure();
            } else {
                self.b.rollback_to(type_argument_list);
                return false;
            }
        } else {
            return false;
        }

        true
    }

    /*
     * atomicExpression typeParameters? valueParameters? functionLiteral*
     */
    fn parse_selector_call_expression(&mut self) {
        let mark = self.mark();
        self.parse_atomic_expression();
        if !self.b.newline_before_current_token() && self.parse_call_suffix() {
            self.b.done(mark, CALL_EXPRESSION);
        } else {
            self.b.drop(mark);
        }
    }

    fn parse_operation_reference(&mut self) {
        let operation_reference = self.mark();
        self.advance(); // operation
        self.b.done(operation_reference, OPERATION_REFERENCE);
    }

    /*
     * annotatedLambda*
     */
    fn parse_call_with_closure(&mut self) -> bool {
        // The by-clause parser (`createForByClause`) only allows trailing lambdas inside brackets.
        if let Some(base) = self.by_clause {
            if self.b.newlines_stack_len() <= base {
                return false;
            }
        }

        let mut success = false;

        loop {
            let argument = self.mark();

            if !self.parse_annotated_lambda(/* preferBlock = */ false) {
                self.b.drop(argument);
                break;
            }

            self.b.done(argument, LAMBDA_ARGUMENT);
            success = true;
        }

        success
    }

    /*
     * annotatedLambda
     *  : ("@" annotationEntry)* labelDefinition? functionLiteral
     */
    fn parse_annotated_lambda(&mut self, prefer_block: bool) -> bool {
        let annotated = self.mark();

        let were_annotations = self.parse_annotations(AnnotationParsingMode::Default);
        let labeled = self.mark();

        let was_label = self.is_at_label_definition_or_missing_identifier();
        if was_label {
            self.parse_label_definition();
        }

        if !self.at(LBRACE) {
            self.b.rollback_to(annotated);
            return false;
        }

        self.parse_function_literal(prefer_block, /* collapse = */ true);

        self.done_or_drop(labeled, LABELED_EXPRESSION, was_label);
        self.done_or_drop(annotated, ANNOTATED_EXPRESSION, were_annotations);

        true
    }

    fn done_or_drop(&mut self, marker: Marker, type_: SyntaxKind, condition: bool) {
        if condition {
            self.b.done(marker, type_);
        } else {
            self.b.drop(marker);
        }
    }

    pub(super) fn is_at_label_definition_or_missing_identifier(&mut self) -> bool {
        (self.at(IDENTIFIER) && self.b.raw_lookup(1) == AT) || self.at(AT)
    }

    /*
     * atomicExpression
     *   : "this" label?
     *   : "super" ("<" type ">")? label?
     *   : objectLiteral
     *   : jump
     *   : if
     *   : when
     *   : try
     *   : loop
     *   : literalConstant
     *   : functionLiteral
     *   : declaration
     *   : SimpleName
     *   : collectionLiteral
     *   ;
     */
    fn parse_atomic_expression(&mut self) -> bool {
        let mut ok = true;

        match self.tt() {
            LPAR => self.parse_parenthesized_expression(),
            LBRACKET => self.parse_collection_literal_expression(),
            THIS_KEYWORD => self.parse_this_expression(),
            SUPER_KEYWORD => self.parse_super_expression(),
            OBJECT_KEYWORD => self.parse_object_literal(),
            THROW_KEYWORD => self.parse_throw(),
            RETURN_KEYWORD => self.parse_return(),
            CONTINUE_KEYWORD => self.parse_jump(CONTINUE),
            BREAK_KEYWORD => self.parse_jump(BREAK),
            IF_KEYWORD => self.parse_if(),
            WHEN_KEYWORD => self.parse_when(),
            TRY_KEYWORD => self.parse_try(),
            FOR_KEYWORD => self.parse_for(),
            WHILE_KEYWORD => self.parse_while(),
            DO_KEYWORD => self.parse_do_while(),
            IDENTIFIER => 'identifier: {
                // Try to parse anonymous function with context parameters
                if self.at(CONTEXT_KEYWORD) && self.lookahead(1) == LPAR {
                    if self.parse_local_declaration(true, false) {
                        break 'identifier;
                    } else {
                        self.at(IDENTIFIER);
                    }
                }

                self.parse_simple_name_expression();
            }
            LBRACE => self.parse_function_literal(/* preferBlock = */ false, /* collapse = */ true),
            INTERPOLATION_PREFIX | OPEN_QUOTE => self.parse_string_template(),
            /*
             * literalConstant
             *   : "true" | "false"
             *   : stringTemplate
             *   : NoEscapeString
             *   : IntegerLiteral
             *   : CharacterLiteral
             *   : FloatLiteral
             *   : "null"
             *   ;
             */
            TRUE_KEYWORD | FALSE_KEYWORD => self.parse_one_token_expression(BOOLEAN_CONSTANT),
            INTEGER_LITERAL => self.parse_one_token_expression(INTEGER_CONSTANT),
            CHARACTER_LITERAL => self.parse_one_token_expression(CHARACTER_CONSTANT),
            FLOAT_LITERAL => self.parse_one_token_expression(FLOAT_CONSTANT),
            NULL_KEYWORD => self.parse_one_token_expression(NULL),
            CLASS_KEYWORD | INTERFACE_KEYWORD | FUN_KEYWORD | VAL_KEYWORD | VAR_KEYWORD | TYPE_ALIAS_KEYWORD => {
                let rollback = self.b.newline_before_current_token();
                if !self.parse_local_declaration(/* rollbackIfDefinitelyNotExpression = */ rollback, false) {
                    ok = false;
                }
                // declaration was parsed, do nothing
            }
            _ => ok = false,
        }

        if !ok {
            // TODO: better recovery if FIRST(element) did not match
            self.error_with_recovery("Expecting an element", Some(EXPRESSION_FOLLOW.union(ts(&[LONG_TEMPLATE_ENTRY_END]))));
        }

        ok
    }

    /*
     * stringTemplate
     *   : INTERPOLATION_PREFIX OPEN_QUOTE stringTemplateElement* CLOSING_QUOTE
     *   ;
     */
    fn parse_string_template(&mut self) {
        debug_assert!(self._at(INTERPOLATION_PREFIX) || self._at(OPEN_QUOTE));

        let template = self.mark();

        if self.at(INTERPOLATION_PREFIX) {
            let mark = self.mark();
            self.advance(); // INTERPOLATION_PREFIX
            self.b.done(mark, STRING_INTERPOLATION_PREFIX);
        }

        debug_assert!(self._at(OPEN_QUOTE));
        self.advance(); // OPEN_QUOTE

        while !self.eof() {
            if self.at(CLOSING_QUOTE) || self.at(DANGLING_NEWLINE) {
                break;
            }
            self.parse_string_template_element();
        }

        if self.at(DANGLING_NEWLINE) {
            self.error_and_advance("Expecting '\"'");
        } else {
            self.expect_msg(CLOSING_QUOTE, "Expecting '\"'");
        }
        self.b.done(template, STRING_TEMPLATE);
    }

    /*
     * stringTemplateElement
     *   : RegularStringPart
     *   : ShortTemplateEntrySTART (SimpleName | "this")
     *   : EscapeSequence
     *   : longTemplate
     *   ;
     *
     * longTemplate
     *   : "${" expression "}"
     *   ;
     */
    fn parse_string_template_element(&mut self) {
        if self.at(REGULAR_STRING_PART) {
            let mark = self.mark();
            self.advance(); // REGULAR_STRING_PART
            self.b.done(mark, LITERAL_STRING_TEMPLATE_ENTRY);
        } else if self.at(ESCAPE_SEQUENCE) {
            let mark = self.mark();
            self.advance(); // ESCAPE_SEQUENCE
            self.b.done(mark, ESCAPE_STRING_TEMPLATE_ENTRY);
        } else if self.at(SHORT_TEMPLATE_ENTRY_START) {
            let entry = self.mark();
            self.advance(); // SHORT_TEMPLATE_ENTRY_START

            if self.at(THIS_KEYWORD) {
                let this_expression = self.mark();
                let reference = self.mark();
                self.advance(); // THIS_KEYWORD
                self.b.done(reference, REFERENCE_EXPRESSION);
                self.b.done(this_expression, THIS_EXPRESSION);
            } else {
                let keyword = self.b.token_text().and_then(SyntaxKind::keyword_from_debug_name);
                if let Some(keyword) = keyword {
                    self.b.remap_current_token(keyword);
                    self.error_and_advance("Keyword cannot be used as a reference");
                } else {
                    let reference = self.mark();
                    self.expect_msg(IDENTIFIER, "Expecting a name");
                    self.b.done(reference, REFERENCE_EXPRESSION);
                }
            }

            self.b.done(entry, SHORT_STRING_TEMPLATE_ENTRY);
        } else if self.at(LONG_TEMPLATE_ENTRY_START) {
            let long_template_entry = self.mark();

            self.advance(); // LONG_TEMPLATE_ENTRY_START

            while !self.eof() {
                let offset = self.b.current_offset();

                self.parse_expression();

                if self._at(LONG_TEMPLATE_ENTRY_END) {
                    self.advance();
                    break;
                } else {
                    self.error("Expecting '}'");
                    if offset == self.b.current_offset() {
                        // Prevent hang if can't advance with parseExpression()
                        self.advance();
                    }
                }
            }

            self.b.done(long_template_entry, LONG_STRING_TEMPLATE_ENTRY);
        } else {
            self.error_and_advance("Unexpected token in a string template");
        }
    }

    /*
     * when
     *   : "when" ("(" (modifiers "val" SimpleName "=")? element ")")? "{"
     *         whenEntry*
     *     "}"
     *   ;
     */
    fn parse_when(&mut self) {
        debug_assert!(self._at(WHEN_KEYWORD));

        let when = self.mark();

        self.advance(); // WHEN_KEYWORD

        // Parse condition
        self.b.disable_newlines();
        if self.at(LPAR) {
            self.advance_at(LPAR);

            let at_when_start = self.mark();
            self.parse_annotations_list(EQ_RPAR_SET);
            if self.at(VAL_KEYWORD) || self.at(VAR_KEYWORD) {
                let decl_type = self.parse_property(DeclarationParsingMode::Local);

                self.b.done(at_when_start, decl_type);
                self.b.set_custom_edge_token_binders(at_when_start, Some(Binder::PrecedingDocComments), Some(Binder::TrailingComments));
            } else {
                self.b.rollback_to(at_when_start);
                self.parse_expression();
            }

            self.expect_msg(RPAR, "Expecting ')'");
        }
        self.b.restore_newlines_state();

        // Parse when block
        self.b.enable_newlines();
        if self.expect_msg(LBRACE, "Expecting '{'") {
            while !self.eof() && !self.at(RBRACE) {
                self.parse_when_entry();
            }

            self.expect_msg(RBRACE, "Expecting '}'");
        }
        self.b.restore_newlines_state();

        self.b.done(when, WHEN);
    }

    /*
     * whenEntry
     *   // TODO : consider empty after ->
     *   : whenCondition{","} whenEntryGuard? "->" element SEMI
     *   : "else" whenEntryGuard? "->" element SEMI
     *   ;
     */
    fn parse_when_entry(&mut self) {
        let entry = self.mark();

        if self.at(ELSE_KEYWORD) {
            self.advance(); // ELSE_KEYWORD

            self.parse_when_entry_guard_or_suggest();

            if !self.at(ARROW) {
                self.error_until("Expecting '->'", ts(&[ARROW, LBRACE, RBRACE, EOL_OR_SEMICOLON]));
            }

            if self.at(ARROW) {
                self.advance(); // ARROW

                if self.at_set(WHEN_CONDITION_RECOVERY_SET) {
                    self.error("Expecting an element");
                } else {
                    self.parse_control_structure_body();
                }
            } else if self.at(LBRACE) {
                // no arrow, probably it's simply missing
                self.parse_control_structure_body();
            } else if !self.at_set(WHEN_CONDITION_RECOVERY_SET) {
                self.error_and_advance("Expecting '->'");
            }
        } else {
            self.parse_when_entry_not_else();
        }

        self.b.done(entry, WHEN_ENTRY);
        self.consume_if(SEMICOLON);
    }

    /*
     * : whenCondition{","} whenEntryGuard? "->" element SEMI
     */
    fn parse_when_entry_not_else(&mut self) {
        loop {
            while self.at(COMMA) {
                self.error_and_advance("Expecting a when-condition");
            }
            self.parse_when_condition();
            if !self.at(COMMA) {
                break;
            }
            self.advance(); // COMMA
            if self.at(ARROW) {
                break;
            }
        }

        self.parse_when_entry_guard_or_suggest();

        self.expect_rs(ARROW, "Expecting '->'", WHEN_CONDITION_RECOVERY_SET);
        if self.at_set(WHEN_CONDITION_RECOVERY_SET) {
            self.error("Expecting an element");
        } else {
            self.parse_control_structure_body();
        }
        // SEMI is consumed in parseWhenEntry
    }

    /*
     * whenCondition
     *   : expression
     *   : ("in" | "!in") expression
     *   : ("is" | "!is") isRHS
     *   ;
     */
    fn parse_when_condition(&mut self) {
        let condition = self.mark();
        self.b.disable_newlines();
        match self.tt() {
            IN_KEYWORD | NOT_IN => {
                let mark = self.mark();
                self.advance(); // IN_KEYWORD or NOT_IN
                self.b.done(mark, OPERATION_REFERENCE);

                if self.at_set(WHEN_CONDITION_RECOVERY_SET_WITH_ARROW) {
                    self.error("Expecting an element");
                } else {
                    self.parse_expression();
                }
                self.b.done(condition, WHEN_CONDITION_IN_RANGE);
            }
            IS_KEYWORD | NOT_IS => {
                self.advance(); // IS_KEYWORD or NOT_IS

                if self.at_set(WHEN_CONDITION_RECOVERY_SET_WITH_ARROW) {
                    self.error("Expecting a type");
                } else {
                    self.parse_type_ref();
                }
                self.b.done(condition, WHEN_CONDITION_IS_PATTERN);
            }
            RBRACE | ELSE_KEYWORD | ARROW | DOT => {
                self.error("Expecting an expression, is-condition or in-condition");
                self.b.done(condition, WHEN_CONDITION_EXPRESSION);
            }
            _ => {
                self.parse_expression();
                self.b.done(condition, WHEN_CONDITION_EXPRESSION);
            }
        }
        self.b.restore_newlines_state();
    }

    fn parse_when_entry_guard_or_suggest(&mut self) {
        if self.at(ANDAND) {
            self.error_until(
                "Unexpected '&&', use 'if' to introduce additional conditions; see https://kotl.in/guards-in-when",
                ts(&[LBRACE, RBRACE, ARROW]),
            );
        } else if self.at(IF_KEYWORD) {
            self.parse_when_entry_guard();
        }
    }

    /*
     * whenEntryGuard
     *   : "if" expression
     *   ;
     */
    fn parse_when_entry_guard(&mut self) {
        debug_assert!(self._at(IF_KEYWORD));

        let guard = self.mark();
        self.advance(); // IF_KEYWORD
        self.parse_expression();
        self.b.done(guard, WHEN_ENTRY_GUARD);
    }

    /*
     * arrayAccess
     *   : "[" element{","} "]"
     *   ;
     */
    fn parse_array_access(&mut self) {
        self.parse_as_collection_literal_expression(INDICES, false, "Expecting an index element");
    }

    /*
     * collectionLiteral
     *   : "[" element{","}? "]"
     *   ;
     */
    fn parse_collection_literal_expression(&mut self) {
        self.parse_as_collection_literal_expression(COLLECTION_LITERAL_EXPRESSION, true, "Expecting an element");
    }

    fn parse_as_collection_literal_expression(&mut self, node_type: SyntaxKind, can_be_empty: bool, missing_element_error_message: &'static str) {
        debug_assert!(self._at(LBRACKET));

        let inner_expressions = self.mark();

        self.b.disable_newlines();
        self.advance(); // LBRACKET

        if !can_be_empty && self.at(RBRACKET) {
            self.error(missing_element_error_message);
        } else {
            self.parse_inner_expressions(missing_element_error_message);
        }

        self.expect_msg(RBRACKET, "Expecting ']'");
        self.b.restore_newlines_state();

        self.b.done(inner_expressions, node_type);
    }

    fn parse_inner_expressions(&mut self, missing_element_error_message: &'static str) {
        loop {
            if self.at(RBRACKET) {
                break;
            }
            self.parse_expression_with_message(missing_element_error_message);

            if !self.at(COMMA) {
                break;
            }
            self.advance(); // COMMA
        }
    }

    pub(super) fn parse_contract_description_block(&mut self) {
        debug_assert!(self._at(CONTRACT_KEYWORD));

        self.advance(); // CONTRACT_KEYWORD

        self.parse_contract_effect_list();
    }

    fn parse_contract_effect_list(&mut self) {
        let block = self.mark();

        self.expect_msg(LBRACKET, "Expecting '['");
        self.b.enable_newlines();

        self.parse_contract_effects();

        self.expect_msg(RBRACKET, "Expecting ']'");
        self.b.restore_newlines_state();

        self.b.done(block, CONTRACT_EFFECT_LIST);
    }

    fn parse_contract_effects(&mut self) {
        loop {
            if self.at(COMMA) {
                self.error_and_advance("Expecting a contract effect");
            }
            if self.at(RBRACKET) {
                break;
            }
            let effect = self.mark();
            self.parse_expression();
            self.b.done(effect, CONTRACT_EFFECT);

            if !self.at(COMMA) {
                break;
            }
            self.advance(); // COMMA
        }
    }

    /*
     * SimpleName
     */
    pub(super) fn parse_simple_name_expression(&mut self) {
        let simple_name = self.mark();
        self.expect_msg(IDENTIFIER, "Expecting an identifier");
        self.b.done(simple_name, REFERENCE_EXPRESSION);
    }

    /*
     * modifiers declarationRest
     */
    fn parse_local_declaration(&mut self, rollback_if_definitely_not_expression: bool, is_script_top_level: bool) -> bool {
        let decl = self.mark();
        let mut detector = ModifierDetector::default();
        self.parse_modifier_list_full(Some(&mut detector), TokenSet::EMPTY, /* localDeclaration = */ true);

        let decl_type = self.parse_local_declaration_rest(&detector, rollback_if_definitely_not_expression, is_script_top_level);

        if let Some(decl_type) = decl_type {
            // we do not attach preceding comments (non-doc) to local variables because they are likely commenting a few statements below
            self.close_declaration_with_comment_binders(
                decl,
                decl_type,
                decl_type != PROPERTY && decl_type != DESTRUCTURING_DECLARATION,
            );
            true
        } else {
            self.b.rollback_to(decl);
            false
        }
    }

    /// If it has no ->, it's a block, otherwise a function literal
    pub(super) fn parse_function_literal(&mut self, prefer_block: bool, collapse: bool) {
        debug_assert!(self._at(LBRACE));

        let literal_expression = self.mark();

        let literal = self.mark();

        self.b.enable_newlines();
        self.advance(); // LBRACE

        let mut params_found = false;

        let token = self.tt();
        if token == ARROW {
            //   { -> ...}
            let m = self.mark();
            self.b.done(m, VALUE_PARAMETER_LIST);
            self.advance(); // ARROW
            params_found = true;
        } else if token == IDENTIFIER || token == COLON || token == LPAR || token == LBRACKET {
            // Try to parse a simple name list followed by an ARROW
            //   {a -> ...}
            //   {a, b -> ...}
            //   {(a, b) -> ... }
            let rollback_marker = self.mark();
            let next_token = self.lookahead(1);
            let prefer_params_to_expressions = next_token == COMMA || next_token == COLON;
            self.parse_function_literal_parameter_list();

            params_found = if prefer_params_to_expressions {
                self.rollback_or_drop(rollback_marker, ARROW, "An -> is expected", RBRACE)
            } else {
                self.rollback_or_drop_at(rollback_marker, ARROW)
            };
        }

        if !params_found && prefer_block {
            self.b.drop(literal);
            self.parse_statements(false);
            self.expect_msg(RBRACE, "Expecting '}'");
            self.b.done(literal_expression, BLOCK);
            self.b.restore_newlines_state();

            return;
        }

        // isLazy is always true here (the PSI test data is produced by the lazy parser).
        if collapse {
            self.advance_balanced_block();
            self.b.restore_newlines_state();
            // literal.done(FUNCTION_LITERAL); literalExpression.collapse(LAMBDA_EXPRESSION), then the lazy
            // reparse of the lambda.
            self.reparse_lazily(literal_expression, |p| p.parse_lambda_expression());
            return;
        }

        let body = self.mark();
        self.parse_statements(false);

        self.b.done(body, BLOCK);
        self.b.set_custom_edge_token_binders(body, Some(Binder::PrecedingAllComments), Some(Binder::TrailingAllComments));

        self.expect_msg(RBRACE, "Expecting '}'");
        self.b.done(literal, FUNCTION_LITERAL);
        self.b.done(literal_expression, LAMBDA_EXPRESSION);

        self.b.restore_newlines_state();
    }

    fn rollback_or_drop_at(&mut self, rollback_marker: Marker, drop_at: SyntaxKind) -> bool {
        if self.at(drop_at) {
            self.advance(); // dropAt
            self.b.drop(rollback_marker);
            return true;
        }
        self.b.rollback_to(rollback_marker);
        false
    }

    fn rollback_or_drop(&mut self, rollback_marker: Marker, expected: SyntaxKind, expect_message: &'static str, valid_for_drop: SyntaxKind) -> bool {
        if self.at(expected) {
            self.advance(); // dropAt
            self.b.drop(rollback_marker);
            return true;
        } else if self.at(valid_for_drop) {
            self.b.drop(rollback_marker);
            self.expect_msg(expected, expect_message);
            return true;
        }

        self.b.rollback_to(rollback_marker);
        false
    }

    /*
     * lambdaParameter{","}
     *
     * lambdaParameter
     *   : variableDeclarationEntry
     *   : multipleVariableDeclarations (":" type)?
     */
    fn parse_function_literal_parameter_list(&mut self) {
        let parameter_list = self.mark();

        while !self.eof() {
            if self.at(ARROW) {
                break;
            }
            let parameter = self.mark();

            if self.at(COLON) {
                self.error("Expecting parameter name");
            } else if self.at(LPAR) || self.at(LBRACKET) {
                let destructuring_declaration = self.mark();
                let mode = if self.lookahead(1) == VAL_KEYWORD { MultiDeclarationMode::FullValOnly } else { MultiDeclarationMode::Short };
                self.parse_multi_declaration_entry(
                    TOKEN_SET_TO_FOLLOW_AFTER_DESTRUCTURING_DECLARATION_IN_LAMBDA,
                    TOKEN_SET_TO_FOLLOW_AFTER_DESTRUCTURING_DECLARATION_IN_LAMBDA_RECOVERY,
                    // No var in lambda parameter destructuring
                    mode,
                );
                self.b.done(destructuring_declaration, DESTRUCTURING_DECLARATION);
            } else {
                self.expect_rs(IDENTIFIER, "Expecting parameter name", ARROW_SET);
            }

            if self.at(COLON) {
                self.advance(); // COLON
                self.parse_type_ref_with_recovery(ARROW_COMMA_SET);
            }
            self.b.done(parameter, VALUE_PARAMETER);

            if self.at(ARROW) {
                break;
            } else if self.at(COMMA) {
                self.advance(); // COMMA
            } else {
                self.error("Expecting '->' or ','");
                break;
            }
        }

        self.b.done(parameter_list, VALUE_PARAMETER_LIST);
    }

    /*
     * expressions
     *   : SEMI* statement{SEMI+} SEMI*
     */
    pub(super) fn parse_statements(&mut self, is_script_top_level: bool) {
        while self.at(SEMICOLON) {
            self.advance(); // SEMICOLON
        }
        while !self.eof() && !self.at(RBRACE) {
            if !self.at_set(STATEMENT_FIRST) {
                self.error_and_advance("Expecting an element");
            }
            if self.at_set(STATEMENT_FIRST) {
                self.parse_statement(is_script_top_level);
            }
            if self.at(SEMICOLON) {
                while self.at(SEMICOLON) {
                    self.advance(); // SEMICOLON
                }
            } else if self.at(RBRACE) {
                break;
            } else if !is_script_top_level && !self.b.newline_before_current_token() {
                const SEVERAL_STATEMENTS_ERROR: &str = "Unexpected tokens (use ';' to separate expressions on the same line)";

                if self.at_set(STATEMENT_NEW_LINE_QUICK_RECOVERY_SET) {
                    self.error(SEVERAL_STATEMENTS_ERROR);
                } else {
                    self.error_until(SEVERAL_STATEMENTS_ERROR, ts(&[EOL_OR_SEMICOLON, LBRACE, RBRACE]));
                }
            }
        }
    }

    /*
     * statement
     *  : declaration
     *  : blockLevelExpression
     *  ;
     */
    fn parse_statement(&mut self, is_script_top_level: bool) {
        if !self.parse_local_declaration(/* rollbackIfDefinitelyNotExpression = */ false, /* isScriptTopLevel = */ is_script_top_level) {
            if !self.at_set(EXPRESSION_FIRST) {
                self.error_and_advance("Expecting a statement");
            } else if is_script_top_level {
                let script_initializer = self.mark();
                self.parse_block_level_expression();
                self.b.done(script_initializer, SCRIPT_INITIALIZER);
            } else {
                self.parse_block_level_expression();
            }
        }
    }

    /*
     * blockLevelExpression
     *  : annotations + ("\n")+ expression
     *  ;
     */
    pub(super) fn parse_block_level_expression(&mut self) {
        if self.at(AT) {
            let expression = self.mark();
            self.parse_annotations(AnnotationParsingMode::Default);

            if !self.b.newline_before_current_token() {
                self.b.rollback_to(expression);
                self.parse_expression();
                return;
            }

            self.parse_block_level_expression();
            self.b.done(expression, ANNOTATED_EXPRESSION);
            return;
        }

        self.parse_expression();
    }

    /*
     * declaration
     *   : function
     *   : property
     *   : extension
     *   : class
     *   : typeAlias
     *   : object
     *   ;
     */
    fn parse_local_declaration_rest(
        &mut self,
        modifier_detector: &ModifierDetector,
        fail_if_definitely_not_expression: bool,
        is_script_top_level: bool,
    ) -> Option<SyntaxKind> {
        let keyword_token = self.tt();
        if fail_if_definitely_not_expression {
            if keyword_token != FUN_KEYWORD {
                return None;
            }

            return self.parse_function(/* failIfIdentifierExists = */ true);
        }

        if keyword_token == OBJECT_KEYWORD {
            // Object expression may appear at the statement position: should parse it
            // as expression instead of object declaration
            // sample:
            // {
            //   object : Thread() {
            //   }
            // }
            let lookahead = self.lookahead(1);
            if lookahead == COLON || lookahead == LBRACE {
                return None;
            }
        }

        self.parse_common_declaration(
            modifier_detector,
            NameParsingMode::Required,
            if is_script_top_level { DeclarationParsingMode::ScriptToplevel } else { DeclarationParsingMode::Local },
        )
    }

    /*
     * doWhile
     *   : "do" element "while" "(" element ")"
     *   ;
     */
    fn parse_do_while(&mut self) {
        debug_assert!(self._at(DO_KEYWORD));

        let loop_ = self.mark();

        self.advance(); // DO_KEYWORD

        if !self.at(WHILE_KEYWORD) {
            self.parse_loop_body();
        }

        if self.expect_msg(WHILE_KEYWORD, "Expecting 'while' followed by a post-condition") {
            self.parse_condition();
        }

        self.b.done(loop_, DO_WHILE);
    }

    /*
     * while
     *   : "while" "(" element ")" element
     *   ;
     */
    fn parse_while(&mut self) {
        debug_assert!(self._at(WHILE_KEYWORD));

        let loop_ = self.mark();

        self.advance(); // WHILE_KEYWORD

        self.parse_condition();

        self.parse_loop_body();

        self.b.done(loop_, WHILE);
    }

    /*
     * for
     *   : "for" "(" annotations ("val" | "var")? (multipleVariableDeclarations | variableDeclarationEntry) "in" expression ")" expression
     *   ;
     *
     *   TODO: empty loop body (at the end of the block)?
     */
    fn parse_for(&mut self) {
        debug_assert!(self._at(FOR_KEYWORD));

        let loop_ = self.mark();

        self.advance(); // FOR_KEYWORD

        if self.expect_rs(LPAR, "Expecting '(' to open a loop range", EXPRESSION_FIRST) {
            self.b.disable_newlines();

            if !self.at(RPAR) {
                let parameter = self.mark();

                if !self.at(IN_KEYWORD) {
                    self.parse_modifier_list(IN_KEYWORD_R_PAR_COLON_SET);
                }

                if self.at(VAL_KEYWORD) || self.at(VAR_KEYWORD) {
                    self.advance(); // VAL_KEYWORD or VAR_KEYWORD
                }

                if self.at(LPAR) || self.at(LBRACKET) {
                    let destructuring_declaration = self.mark();
                    let mode = if self.lookahead(1) == VAL_KEYWORD { MultiDeclarationMode::FullValOnly } else { MultiDeclarationMode::Short };
                    self.parse_multi_declaration_entry(
                        IN_KEYWORD_L_BRACE_SET,
                        IN_KEYWORD_L_BRACE_RECOVERY_SET,
                        // No var in destructured loop parameter
                        mode,
                    );
                    self.b.done(destructuring_declaration, DESTRUCTURING_DECLARATION);
                } else {
                    self.expect_rs(IDENTIFIER, "Expecting a variable name", COLON_IN_KEYWORD_SET);

                    if self.at(COLON) {
                        self.advance(); // COLON
                        self.parse_type_ref_with_recovery(IN_KEYWORD_SET);
                    }
                }
                self.b.done(parameter, VALUE_PARAMETER);

                if self.expect_rs(IN_KEYWORD, "Expecting 'in'", L_PAR_L_BRACE_R_PAR_SET) {
                    let range = self.mark();
                    self.parse_expression();
                    self.b.done(range, LOOP_RANGE);
                }
            } else {
                self.error("Expecting a variable name");
            }

            self.expect_no_advance(RPAR, "Expecting ')'");
            self.b.restore_newlines_state();
        }

        self.parse_loop_body();

        self.b.done(loop_, FOR);
    }

    fn parse_control_structure_body(&mut self) {
        if !self.parse_annotated_lambda(/* preferBlock = */ true) {
            self.parse_block_level_expression();
        }
    }

    /*
     * element
     */
    fn parse_loop_body(&mut self) {
        let body = self.mark();
        if !self.at(SEMICOLON) {
            self.parse_control_structure_body();
        }
        self.b.done(body, BODY);
    }

    /*
     * try
     *   : "try" block catchBlock* finallyBlock?
     *   ;
     * catchBlock
     *   : "catch" "(" annotations SimpleName ":" userType ")" block
     *   ;
     *
     * finallyBlock
     *   : "finally" block
     *   ;
     */
    fn parse_try(&mut self) {
        debug_assert!(self._at(TRY_KEYWORD));

        let try_expression = self.mark();

        self.advance(); // TRY_KEYWORD

        self.parse_block(true);

        let mut catch_or_finally = false;
        while self.at(CATCH_KEYWORD) {
            catch_or_finally = true;
            let catch_block = self.mark();
            self.advance(); // CATCH_KEYWORD

            if self.at_set(TRY_CATCH_RECOVERY_TOKEN_SET) {
                self.error("Expecting exception variable declaration");
            } else {
                let parameters = self.mark();
                self.expect_rs(LPAR, "Expecting '('", TRY_CATCH_RECOVERY_TOKEN_SET);
                if !self.at_set(TRY_CATCH_RECOVERY_TOKEN_SET) {
                    self.parse_value_parameter(/*typeRequired = */ true);
                    if self.at(COMMA) {
                        self.advance(); // trailing comma
                    }
                    self.expect_rs(RPAR, "Expecting ')'", TRY_CATCH_RECOVERY_TOKEN_SET);
                } else {
                    self.error("Expecting exception variable declaration");
                }
                self.b.done(parameters, VALUE_PARAMETER_LIST);
            }

            if self.at(LBRACE) {
                self.parse_block(true);
            } else {
                self.error("Expecting a block: { ... }");
            }
            self.b.done(catch_block, CATCH);
        }

        if self.at(FINALLY_KEYWORD) {
            catch_or_finally = true;
            let finally_block = self.mark();

            self.advance(); // FINALLY_KEYWORD

            self.parse_block(true);

            self.b.done(finally_block, FINALLY);
        }

        if !catch_or_finally {
            self.error("Expecting 'catch' or 'finally'");
        }

        self.b.done(try_expression, TRY);
    }

    /*
     * if
     *   : "if" "(" element ")" element SEMI? ("else" element)?
     *   ;
     */
    fn parse_if(&mut self) {
        debug_assert!(self._at(IF_KEYWORD));

        let marker = self.mark();

        self.advance(); //IF_KEYWORD

        self.parse_condition();

        let then_branch = self.mark();
        if !self.at(ELSE_KEYWORD) && !self.at(SEMICOLON) {
            self.parse_control_structure_body();
        }
        if self.at(SEMICOLON) && self.lookahead(1) == ELSE_KEYWORD {
            self.advance(); // SEMICOLON
        }
        self.b.done(then_branch, THEN);

        // lookahead for arrow is needed to prevent capturing of whenEntry like "else -> "
        if self.at(ELSE_KEYWORD) && self.lookahead(1) != ARROW {
            self.advance(); // ELSE_KEYWORD

            let else_branch = self.mark();
            if !self.at(SEMICOLON) {
                self.parse_control_structure_body();
            }
            self.b.done(else_branch, ELSE);
        }

        self.b.done(marker, IF);
    }

    /*
     * "(" element ")"
     */
    fn parse_condition(&mut self) {
        self.b.disable_newlines();

        if self.expect_rs(LPAR, "Expecting a condition in parentheses '(...)'", EXPRESSION_FIRST) {
            let condition = self.mark();
            self.parse_expression();
            self.b.done(condition, CONDITION);
            self.expect_msg(RPAR, "Expecting ')");
        }

        self.b.restore_newlines_state();
    }

    /*
     * : "continue" getEntryPoint?
     * : "break" getEntryPoint?
     */
    fn parse_jump(&mut self, type_: SyntaxKind) {
        debug_assert!(self._at(BREAK_KEYWORD) || self._at(CONTINUE_KEYWORD));

        let marker = self.mark();

        self.advance(); // BREAK_KEYWORD or CONTINUE_KEYWORD

        self.parse_label_reference_with_no_whitespace();

        self.b.done(marker, type_);
    }

    /*
     * "return" getEntryPoint? element?
     */
    fn parse_return(&mut self) {
        debug_assert!(self._at(RETURN_KEYWORD));

        let return_expression = self.mark();

        self.advance(); // RETURN_KEYWORD

        self.parse_label_reference_with_no_whitespace();

        if self.at_set(EXPRESSION_FIRST) && !self.at(EOL_OR_SEMICOLON) {
            self.parse_expression();
        }

        self.b.done(return_expression, RETURN);
    }

    /*
     * labelReference?
     */
    fn parse_label_reference_with_no_whitespace(&mut self) {
        if self.at(AT) && !self.b.newline_before_current_token() {
            if TokenSet::WHITE_SPACE_OR_COMMENT.contains(self.b.raw_lookup(-1)) {
                self.error("There should be no space or comments before '@' in label reference");
            }
            self.parse_label_reference();
        }
    }

    /*
     * IDENTIFIER "@"
     */
    pub(super) fn parse_label_definition(&mut self) {
        let label_wrap = self.mark();
        let mark = self.mark();

        if self.at(AT) {
            self.error_and_advance("Expecting identifier before '@' in label definition");
            self.b.drop(label_wrap);
            self.b.drop(mark);
            return;
        }

        self.advance(); // IDENTIFIER
        self.advance(); // AT

        self.b.done(mark, LABEL);

        self.b.done(label_wrap, LABEL_QUALIFIER);
    }

    /*
     * "@" IDENTIFIER
     */
    fn parse_label_reference(&mut self) {
        debug_assert!(self._at(AT));

        let label_wrap = self.mark();

        let mark = self.mark();

        if self.b.raw_lookup(1) != IDENTIFIER {
            self.error_and_advance("Label must be named"); // AT
            self.b.drop(label_wrap);
            self.b.drop(mark);
            return;
        }

        self.advance(); // AT
        self.advance(); // IDENTIFIER

        self.b.done(mark, LABEL);

        self.b.done(label_wrap, LABEL_QUALIFIER);
    }

    /*
     * : "throw" element
     */
    fn parse_throw(&mut self) {
        debug_assert!(self._at(THROW_KEYWORD));

        let marker = self.mark();

        self.advance(); // THROW_KEYWORD

        self.parse_expression();

        self.b.done(marker, THROW);
    }

    /*
     * "(" expression ")"
     */
    fn parse_parenthesized_expression(&mut self) {
        debug_assert!(self._at(LPAR));

        let mark = self.mark();

        self.b.disable_newlines();
        self.advance(); // LPAR
        if self.at(RPAR) {
            self.error("Expecting an expression");
        } else {
            self.parse_expression();
        }

        self.expect_msg(RPAR, "Expecting ')'");
        self.b.restore_newlines_state();

        self.b.done(mark, PARENTHESIZED);
    }

    /*
     * "this" label?
     */
    fn parse_this_expression(&mut self) {
        debug_assert!(self._at(THIS_KEYWORD));
        let mark = self.mark();

        let this_reference = self.mark();
        self.advance(); // THIS_KEYWORD
        self.b.done(this_reference, REFERENCE_EXPRESSION);

        self.parse_label_reference_with_no_whitespace();

        self.b.done(mark, THIS_EXPRESSION);
    }

    /*
     * "this" ("<" type ">")? label?
     */
    fn parse_super_expression(&mut self) {
        debug_assert!(self._at(SUPER_KEYWORD));
        let mark = self.mark();

        let super_reference = self.mark();
        self.advance(); // SUPER_KEYWORD
        self.b.done(super_reference, REFERENCE_EXPRESSION);

        if self.at(LT) {
            // This may be "super < foo" or "super<foo>", thus the backtracking
            let supertype = self.mark();

            self.b.disable_newlines();
            self.advance(); // LT

            self.parse_type_ref();

            if self.at(GT) {
                self.advance(); // GT
                self.b.drop(supertype);
            } else {
                self.b.rollback_to(supertype);
            }
            self.b.restore_newlines_state();
        }
        self.parse_label_reference_with_no_whitespace();

        self.b.done(mark, SUPER_EXPRESSION);
    }

    /*
     * valueArguments
     *   : "(" (SimpleName "=")? "*"? element{","} ")"
     *   ;
     */
    pub(super) fn parse_value_argument_list(&mut self) {
        let list = self.mark();

        self.b.disable_newlines();

        if self.expect_rs(LPAR, "Expecting an argument list", EXPRESSION_FOLLOW) {
            if !self.at(RPAR) {
                loop {
                    self.parse_value_argument();
                    if self.at(COLON) && self.lookahead(1) == IDENTIFIER {
                        self.error_and_advance_n("Unexpected type specification", 2);
                    }
                    if !self.at(COMMA) {
                        if self.at_set(EXPRESSION_FIRST) {
                            self.error("Expecting ','");
                            continue;
                        } else {
                            break;
                        }
                    }
                    self.advance(); // COMMA
                    if self.at(RPAR) {
                        break;
                    }
                }
            }

            self.expect_rs(RPAR, "Expecting ')'", EXPRESSION_FOLLOW);
        }

        self.b.restore_newlines_state();

        self.b.done(list, VALUE_ARGUMENT_LIST);
    }

    /*
     * (SimpleName "=")? "*"? element
     */
    fn parse_value_argument(&mut self) {
        let argument = self.mark();
        if self.at(IDENTIFIER) && self.lookahead(1) == EQ {
            let arg_name = self.mark();
            let reference = self.mark();
            self.advance(); // IDENTIFIER
            self.b.done(reference, REFERENCE_EXPRESSION);
            self.b.done(arg_name, VALUE_ARGUMENT_NAME);
            self.advance(); // EQ
        }
        if self.at(MUL) {
            self.advance(); // MUL
        }
        self.parse_expression_with_message("Expecting an argument");
        self.b.done(argument, VALUE_ARGUMENT);
    }

    /*
     * "object" (":" delegationSpecifier{","})? classBody // Cannot make class body optional: foo(object : F, A)
     */
    pub(super) fn parse_object_literal(&mut self) {
        let literal = self.mark();
        let declaration = self.mark();
        // Body is not optional because of foo(object : A, B).
        // Object expressions keep the regular parsing of primary constructor modifiers on the next line.
        self.parse_object(NameParsingMode::Prohibited, false, DeclarationParsingMode::MemberOrToplevel);
        self.b.done(declaration, OBJECT_DECLARATION);
        self.b.done(literal, OBJECT_LITERAL);
    }

    fn parse_one_token_expression(&mut self, type_: SyntaxKind) {
        let mark = self.mark();
        self.advance();
        self.b.done(mark, type_);
    }

    fn interrupted_with_new_line(&self) -> bool {
        !ALLOW_NEWLINE_OPERATIONS.contains(self.tt()) && self.b.newline_before_current_token()
    }
}
