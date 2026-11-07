// Port of compiler/psi/parser/src/org/jetbrains/kotlin/parsing/AbstractKotlinParsing.java,
// AbstractTokenStreamPattern.java, AbstractTokenStreamPredicate.java, TokenStreamPattern.java,
// TokenStreamPredicate.java, FirstBefore.java and LastBefore.java from the Kotlin project
// (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
// Modified: translated to Rust.

use std::borrow::Cow;

use crate::builder::{Binder, Marker};
use crate::kind::SyntaxKind::{self, *};
use crate::kind::TokenSet;

use super::Parser;

impl<'t> Parser<'t> {
    pub(super) fn get_last_token(&self) -> SyntaxKind {
        let mut i: isize = 1;
        let current_offset = self.b.current_offset() as isize;
        while i <= current_offset && TokenSet::WHITE_SPACE_OR_COMMENT.contains(self.b.raw_lookup(-i)) {
            i += 1;
        }
        self.b.raw_lookup(-i)
    }

    /// `expect(KtToken expectation, String message)`
    pub(super) fn expect_msg(&mut self, expectation: SyntaxKind, message: &'static str) -> bool {
        self.expect_with_recovery(expectation, message, None)
    }

    #[inline]
    pub(super) fn mark(&mut self) -> Marker {
        self.b.mark()
    }

    #[inline]
    pub(super) fn error(&mut self, message: impl Into<Cow<'static, str>>) {
        self.b.error(message);
    }

    /// `expect(KtToken expectation, String message, TokenSet recoverySet)`
    pub(super) fn expect_with_recovery(
        &mut self,
        expectation: SyntaxKind,
        message: impl Into<Cow<'static, str>>,
        recovery_set: Option<TokenSet>,
    ) -> bool {
        if self.expect(expectation) {
            return true;
        }

        self.error_with_recovery(message, recovery_set);

        false
    }

    /// `expect(KtToken expectation, String message, TokenSet recoverySet)` with a non-null set.
    #[inline]
    pub(super) fn expect_rs(&mut self, expectation: SyntaxKind, message: impl Into<Cow<'static, str>>, recovery_set: TokenSet) -> bool {
        self.expect_with_recovery(expectation, message, Some(recovery_set))
    }

    pub(super) fn expect(&mut self, expectation: SyntaxKind) -> bool {
        if self.at(expectation) {
            self.advance(); // expectation
            return true;
        }

        if expectation == IDENTIFIER && self.b.token_text() == Some("`") {
            self.advance();
        }

        false
    }

    pub(super) fn expect_no_advance(&mut self, expectation: SyntaxKind, message: &'static str) {
        if self.at(expectation) {
            self.advance(); // expectation
            return;
        }

        self.error(message);
    }

    pub(super) fn error_with_recovery(&mut self, message: impl Into<Cow<'static, str>>, recovery_set: Option<TokenSet>) {
        let tt = self.tt();
        let report_only = match recovery_set {
            None => true,
            Some(rs) => {
                rs.contains(tt)
                    || tt == LBRACE
                    || tt == RBRACE
                    || (rs.contains(EOL_OR_SEMICOLON)
                        && (self.eof() || tt == SEMICOLON || self.b.newline_before_current_token()))
            }
        };
        if report_only {
            self.error(message);
        } else {
            self.error_and_advance(message);
        }
    }

    pub(super) fn error_and_advance(&mut self, message: impl Into<Cow<'static, str>>) {
        self.error_and_advance_n(message, 1);
    }

    pub(super) fn error_and_advance_n(&mut self, message: impl Into<Cow<'static, str>>, advance_token_count: usize) {
        let err = self.mark();
        self.advance_n(advance_token_count);
        self.b.error_marker(err, message);
    }

    #[inline]
    pub(super) fn eof(&self) -> bool {
        self.b.eof()
    }

    #[inline]
    pub(super) fn advance(&mut self) {
        self.b.advance_lexer();
    }

    pub(super) fn advance_n(&mut self, advance_token_count: usize) {
        for _ in 0..advance_token_count {
            self.advance(); // erroneous token
        }
    }

    pub(super) fn advance_at(&mut self, current: SyntaxKind) {
        debug_assert!(self._at(current));
        self.b.advance_lexer();
    }

    #[inline]
    pub(super) fn tt(&self) -> SyntaxKind {
        self.b.tt()
    }

    /// Side-effect-free version of at()
    #[inline]
    pub(super) fn _at(&self, expectation: SyntaxKind) -> bool {
        let token = self.tt();
        self.token_matches(token, expectation)
    }

    #[inline]
    fn token_matches(&self, token: SyntaxKind, expectation: SyntaxKind) -> bool {
        if token == expectation {
            return true;
        }
        if expectation == EOL_OR_SEMICOLON {
            if self.eof() {
                return true;
            }
            if token == SEMICOLON {
                return true;
            }
            if self.b.newline_before_current_token() {
                return true;
            }
        }
        false
    }

    pub(super) fn at(&mut self, expectation: SyntaxKind) -> bool {
        if self._at(expectation) {
            return true;
        }
        let token = self.tt();
        if token == IDENTIFIER && expectation.is_soft_keyword() {
            if self.b.token_text() == Some(expectation.debug_name()) {
                self.b.remap_current_token(expectation);
                return true;
            }
        }
        if expectation == IDENTIFIER && token.is_soft_keyword() {
            self.b.remap_current_token(IDENTIFIER);
            return true;
        }
        false
    }

    /// Side-effect-free version of atSet()
    #[inline]
    pub(super) fn _at_set(&self, set: TokenSet) -> bool {
        let token = self.tt();
        if set.contains(token) {
            return true;
        }
        if set.contains(EOL_OR_SEMICOLON) {
            if self.eof() {
                return true;
            }
            if token == SEMICOLON {
                return true;
            }
            if self.b.newline_before_current_token() {
                return true;
            }
        }
        false
    }

    pub(super) fn at_set(&mut self, set: TokenSet) -> bool {
        if self._at_set(set) {
            return true;
        }
        let token = self.tt();
        if token == IDENTIFIER {
            if let Some(keyword_token) = self.b.token_text().and_then(SyntaxKind::soft_keyword_from_text) {
                if set.contains(keyword_token) {
                    self.b.remap_current_token(keyword_token);
                    return true;
                }
            }
        } else {
            // We know at this point that <code>set</code> does not contain <code>token</code>
            if set.contains(IDENTIFIER) && token.is_soft_keyword() {
                self.b.remap_current_token(IDENTIFIER);
                return true;
            }
        }
        false
    }

    #[inline]
    pub(super) fn lookahead(&self, k: usize) -> SyntaxKind {
        self.b.lookahead(k)
    }

    pub(super) fn consume_if(&mut self, token: SyntaxKind) -> bool {
        if self.at(token) {
            self.advance(); // token
            return true;
        }
        false
    }

    // TODO: Migrate to predicates
    pub(super) fn skip_until(&mut self, token_set: TokenSet) {
        let stop_at_eol_or_semi = token_set.contains(EOL_OR_SEMICOLON);
        while !self.eof() && !token_set.contains(self.tt()) && !(stop_at_eol_or_semi && self.at(EOL_OR_SEMICOLON)) {
            self.advance();
        }
    }

    pub(super) fn error_until(&mut self, message: &'static str, token_set: TokenSet) {
        debug_assert!(token_set.contains(LBRACE), "Cannot include LBRACE into error element!");
        debug_assert!(token_set.contains(RBRACE), "Cannot include RBRACE into error element!");
        let error = self.mark();
        self.skip_until(token_set);
        self.b.error_marker(error, message);
    }

    pub(super) fn error_if(&mut self, marker: Marker, condition: bool, message: &'static str) {
        if condition {
            self.b.error_marker(marker, message);
        } else {
            self.b.drop(marker);
        }
    }

    pub(super) fn optional_marker(&mut self, actually_mark: bool) -> OptionalMarker {
        let marker = if actually_mark { Some(self.mark()) } else { None };
        OptionalMarker { marker, offset: self.b.current_offset() }
    }

    pub(super) fn optional_marker_error(&mut self, m: OptionalMarker, message: &'static str) {
        let Some(marker) = m.marker else { return };
        if m.offset == self.b.current_offset() {
            self.b.drop(marker); // no empty errors
        } else {
            self.b.error_marker(marker, message);
        }
    }

    pub(super) fn match_token_stream_predicate(&mut self, pattern: &mut dyn TokenStreamPattern) -> i64 {
        let current_position = self.mark();
        let mut open_angle_brackets: i32 = 0;
        let mut open_braces: i32 = 0;
        let mut open_parentheses: i32 = 0;
        let mut open_brackets: i32 = 0;
        while !self.eof() {
            let top_level = pattern.is_top_level(open_angle_brackets, open_brackets, open_braces, open_parentheses);
            if pattern.process_token(self, self.b.current_offset() as i64, top_level) {
                break;
            }
            // The Java version keeps a stack of open brackets only to call
            // `pattern.handleUnmatchedClosing(RPAR)`, whose result merely breaks out of the `switch`,
            // so it has no observable effect and is omitted here.
            match self.tt() {
                LPAR => open_parentheses += 1,
                LT => open_angle_brackets += 1,
                LBRACE => open_braces += 1,
                LBRACKET => open_brackets += 1,
                RPAR => open_parentheses -= 1,
                GT => open_angle_brackets -= 1,
                RBRACE => open_braces -= 1,
                RBRACKET => open_brackets -= 1,
                _ => {}
            }

            self.advance(); // skip token
        }

        self.b.rollback_to(current_position);

        pattern.result()
    }

    pub(super) fn eol(&self) -> bool {
        self.b.newline_before_current_token() || self.eof()
    }

    pub(super) fn close_declaration_with_comment_binders(&mut self, marker: Marker, element_type: SyntaxKind, preceding_non_doc_comments: bool) {
        self.b.done(marker, element_type);
        self.b.set_custom_edge_token_binders(
            marker,
            Some(if preceding_non_doc_comments { Binder::PrecedingComments } else { Binder::PrecedingDocComments }),
            Some(Binder::TrailingComments),
        );
    }
}

pub(super) struct OptionalMarker {
    marker: Option<Marker>,
    offset: u32,
}

/// `TokenStreamPredicate.matching(topLevel)`.
pub(super) type TokenStreamPredicate = fn(&mut Parser<'_>, bool) -> bool;

/// `TokenStreamPattern` + `AbstractTokenStreamPattern`.
pub(super) trait TokenStreamPattern {
    /// Called on each token; returns `true` to stop.
    fn process_token(&mut self, p: &mut Parser<'_>, offset: i64, top_level: bool) -> bool;

    /// The position where the predicate has matched, -1 if no match was found.
    fn result(&self) -> i64;

    fn is_top_level(&self, open_angle_brackets: i32, open_brackets: i32, open_braces: i32, open_parentheses: i32) -> bool {
        open_braces == 0 && open_brackets == 0 && open_parentheses == 0 && open_angle_brackets == 0
    }
}

pub(super) struct FirstBefore {
    look_for: TokenStreamPredicate,
    stop_at: TokenStreamPredicate,
    last_occurrence: i64,
}

impl FirstBefore {
    pub(super) fn new(look_for: TokenStreamPredicate, stop_at: TokenStreamPredicate) -> Self {
        FirstBefore { look_for, stop_at, last_occurrence: -1 }
    }
}

impl TokenStreamPattern for FirstBefore {
    fn process_token(&mut self, p: &mut Parser<'_>, offset: i64, top_level: bool) -> bool {
        if (self.look_for)(p, top_level) {
            self.last_occurrence = offset;
            return true;
        }
        if (self.stop_at)(p, top_level) {
            return true;
        }
        false
    }

    fn result(&self) -> i64 {
        self.last_occurrence
    }
}

pub(super) struct LastBefore {
    dont_stop_right_after_occurrence: bool,
    look_for: TokenStreamPredicate,
    stop_at: TokenStreamPredicate,
    previous_look_for_result: bool,
    last_occurrence: i64,
}

impl LastBefore {
    pub(super) fn new(look_for: TokenStreamPredicate, stop_at: TokenStreamPredicate) -> Self {
        LastBefore { dont_stop_right_after_occurrence: false, look_for, stop_at, previous_look_for_result: false, last_occurrence: -1 }
    }
}

impl TokenStreamPattern for LastBefore {
    fn process_token(&mut self, p: &mut Parser<'_>, offset: i64, top_level: bool) -> bool {
        let look_for_result = (self.look_for)(p, top_level);
        if look_for_result {
            self.last_occurrence = offset;
        }
        if (self.stop_at)(p, top_level) {
            if top_level && (!self.dont_stop_right_after_occurrence || !self.previous_look_for_result) {
                return true;
            }
        }
        self.previous_look_for_result = look_for_result;
        false
    }

    fn result(&self) -> i64 {
        self.last_occurrence
    }
}
