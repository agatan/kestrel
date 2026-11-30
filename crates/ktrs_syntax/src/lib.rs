//! Kotlin lexer and parser producing a lossless CST compatible with the Kotlin PSI.

pub mod ast;
pub mod builder;
pub mod kind;
pub mod lexer;
pub mod nav;
pub mod nav_ktlint;
pub mod parsing;
pub mod tree;

pub use kind::{SyntaxKind, TokenSet};
pub use tree::{NodeId, SyntaxTree};

use std::borrow::Cow;
use std::cell::RefCell;

use builder::Scratch;
use parsing::Entry;

/// Parse a `.kt` file.
pub fn parse_file(text: &str) -> SyntaxTree {
    with_thread_parser(|p| p.parse_file(text))
}

/// Parse a `.kts` script.
pub fn parse_script(text: &str) -> SyntaxTree {
    with_thread_parser(|p| p.parse_script(text))
}

/// [`parse_file`] of a text the tree takes over (no copy).
pub fn parse_file_owned(text: String) -> SyntaxTree {
    with_thread_parser(|p| p.parse_file(text))
}

/// [`parse_script`] of a text the tree takes over (no copy).
pub fn parse_script_owned(text: String) -> SyntaxTree {
    with_thread_parser(|p| p.parse_script(text))
}

/// Gives a tree that is no longer used to this thread's parser: the next tree parsed on this
/// thread reuses its buffers (see [`SyntaxParser::recycle`]).
pub fn recycle(tree: SyntaxTree) {
    with_thread_parser(|p| p.recycle(tree))
}

thread_local! {
    static THREAD_PARSER: RefCell<SyntaxParser> = RefCell::new(SyntaxParser::new());
}

/// Runs `f` with this thread's parser, or with a fresh one while the thread's is in use or
/// already destroyed (a parse from another thread-local's destructor).
fn with_thread_parser<R>(f: impl FnOnce(&mut SyntaxParser) -> R) -> R {
    let mut f = Some(f);
    let done = THREAD_PARSER.try_with(|p| p.try_borrow_mut().ok().map(|mut p| f.take().expect("not run yet")(&mut p)));
    match done {
        Ok(Some(r)) => r,
        Ok(None) | Err(_) => f.take().expect("not run yet")(&mut SyntaxParser::new()),
    }
}

/// A parser that keeps its buffers (tokens, markers, productions, node columns) from one parse
/// to the next, so that parsing many files allocates little more than the trees it returns.
/// [`parse_file`] and [`parse_script`] use one per thread. A tree handed back with
/// [`SyntaxParser::recycle`] lends its buffers to the next tree, which then allocates nothing
/// beyond growth (for parse, use, drop loops such as linting):
///
/// ```
/// let mut parser = ktrs_syntax::SyntaxParser::new();
/// for text in ["fun f() = 1", "class A"] {
///     let tree = parser.parse_file(text);
///     assert_eq!(tree.text(), text);
///     parser.recycle(tree);
/// }
/// ```
#[derive(Default)]
pub struct SyntaxParser {
    scratch: Scratch,
    recycled: Option<SyntaxTree>,
}

impl SyntaxParser {
    pub fn new() -> Self {
        SyntaxParser::default()
    }

    /// Parse a `.kt` file (`&str`: the tree copies it; `String`: the tree takes it over).
    pub fn parse_file<'a>(&mut self, text: impl Into<Cow<'a, str>>) -> SyntaxTree {
        self.parse(text.into(), Entry::File)
    }

    /// Parse a `.kts` script (`&str`: the tree copies it; `String`: the tree takes it over).
    pub fn parse_script<'a>(&mut self, text: impl Into<Cow<'a, str>>) -> SyntaxTree {
        self.parse(text.into(), Entry::Script)
    }

    /// Gives a tree that is no longer used back; the next tree reuses its buffers.
    pub fn recycle(&mut self, tree: SyntaxTree) {
        if self.recycled.is_none() && !tree.is_huge() {
            self.recycled = Some(tree);
        }
    }

    fn parse(&mut self, text: Cow<'_, str>, entry: Entry) -> SyntaxTree {
        let s = &mut self.scratch;
        parsing::parse_into(s, &text, entry);
        let tree = match self.recycled.take() {
            Some(mut tree) => {
                tree.replace(text, &mut s.columns);
                tree
            }
            None => SyntaxTree::from_columns(text.into_owned(), &mut s.columns),
        };
        s.trim();
        tree
    }
}

#[cfg(test)]
mod tests {
    use super::SyntaxParser;

    /// A tree whose text has a huge capacity is not kept for reuse.
    #[test]
    fn huge_texts_are_not_recycled() {
        let mut parser = SyntaxParser::new();
        let mut text = String::with_capacity(64 << 20);
        text.push_str("fun f() = 1\n");
        let tree = parser.parse_file(text);
        parser.recycle(tree);
        assert!(parser.recycled.is_none());
        let tree = parser.parse_file(String::from("fun f() = 1\n"));
        parser.recycle(tree);
        assert!(parser.recycled.is_some());
    }
}
