//! Port of the Kotlin compiler parser (`KotlinParsing.java` / `KotlinExpressionParsing.java` and
//! helpers in `compiler/psi/parser/src/org/jetbrains/kotlin/parsing/`).
//!
//! The Java classes `KotlinParsing` and `KotlinExpressionParsing` call each other through
//! `myExpressionParsing` / `myKotlinParsing`; here both are `impl` blocks of a single [`Parser`].
//! The Java builder wrappers (`SemanticWhitespaceAwarePsiBuilderForByClause`,
//! `TruncatedSemanticWhitespaceAwarePsiBuilder`) become parser/builder state that is saved and
//! restored around the calls that would create them.
//!
//! IntelliJ parses `BLOCK`s and `LAMBDA_EXPRESSION`s lazily: the file-level parse collapses them
//! (`advanceBalancedBlock`) and their contents are reparsed later from the element text with a
//! fresh builder. We parse eagerly but emulate that reparse (see [`Parser::reparse_lazily`]).

mod abstract_parsing;
mod expression_parsing;
mod kotlin_parsing;

use crate::builder::{Builder, Marker, Scratch};
use crate::lexer::tokenize_into;
use crate::tree::SyntaxTree;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entry {
    File,
    Script,
}

/// Parses `text` into a syntax tree.
///
/// The parser is recursive descent like the original, so stack usage grows with the nesting depth
/// of the input (roughly 2 KiB per lambda/block level in release builds, more in debug builds).
/// ~2000 nested levels fit in 4 MiB in release builds; callers parsing untrusted or generated code
/// should run this on a thread with a generous stack (`std::thread::Builder::stack_size`, e.g.
/// 64 MiB) rather than on a default 2 MiB thread.
pub fn parse(text: &str, entry: Entry) -> SyntaxTree {
    let mut s = Scratch::default();
    parse_into(&mut s, text, entry);
    SyntaxTree::from_columns(text.to_owned(), &mut s.columns)
}

/// Parses `text` into `s.columns`, with the buffers of `s`.
pub(crate) fn parse_into(s: &mut Scratch, text: &str, entry: Entry) {
    tokenize_into(text, &mut s.tokens, &mut s.lex_stack);
    let mut p = Parser { b: Builder::with_scratch(text, s), by_clause: None };
    match entry {
        Entry::File => p.parse_file(),
        Entry::Script => p.parse_script(),
    }
    p.b.finish_into(s);
}

pub(crate) struct Parser<'t> {
    b: Builder<'t>,
    /// `Some(base)` while parsing through a `KotlinParsing` created by `createForByClause`:
    /// `SemanticWhitespaceAwarePsiBuilderForByClause.getStackSize()` is
    /// `newlines_stack_len() - base`.
    by_clause: Option<usize>,
}

impl<'t> Parser<'t> {
    /// Emulates `marker.collapse(...)` of a lazily parsed element followed by IntelliJ's reparse of
    /// that element: `m` must have been opened at the element's `{` and the builder must be just
    /// past the element (after `advanceBalancedBlock`). The element is rolled back and reparsed
    /// by `reparse` as if it were a separate file.
    fn reparse_lazily(&mut self, m: Marker, reparse: fn(&mut Parser<'t>)) {
        let end = self.b.last_consumed_end();
        self.b.rollback_to(m);
        // The reparse uses `KotlinParsing.createForTopLevel`.
        let by_clause = self.by_clause.take();
        self.b.enter_lazy(end);
        reparse(self);
        self.b.exit_lazy();
        self.by_clause = by_clause;
    }

    /// `createForByClause(myBuilder, isLazy)`: runs `f` with a by-clause parser.
    fn with_by_clause(&mut self, f: fn(&mut Parser<'t>)) {
        let saved = self.by_clause.replace(self.b.newlines_stack_len());
        f(self);
        self.by_clause = saved;
    }

    /// `createTruncatedBuilder(eofPosition)`: runs `f` with a top-level parser over a truncated
    /// builder.
    fn with_truncated_builder(&mut self, eof_position: u32, f: fn(&mut Parser<'t>)) {
        let saved = self.by_clause.take();
        self.b.push_eof_limit(eof_position);
        f(self);
        self.b.pop_eof_limit();
        self.by_clause = saved;
    }
}
