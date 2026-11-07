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

/// Parse a `.kt` file.
pub fn parse_file(text: &str) -> SyntaxTree {
    parsing::parse(text, parsing::Entry::File)
}

/// Parse a `.kts` script.
pub fn parse_script(text: &str) -> SyntaxTree {
    parsing::parse(text, parsing::Entry::Script)
}
