//! Port of `KotlinParsing.java` / `KotlinExpressionParsing.java`.

use crate::builder::Builder;
use crate::kind::SyntaxKind::*;
use crate::lexer::tokenize;
use crate::tree::SyntaxTree;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entry {
    File,
    Script,
}

pub fn parse(text: &str, entry: Entry) -> SyntaxTree {
    let tokens = tokenize(text);
    let mut b = Builder::new(text, tokens);
    let root = b.mark();
    // TODO: port of KotlinParsing.parseFile / parseScript
    let _ = entry;
    while !b.eof() {
        b.advance_lexer();
    }
    b.done(root, KT_FILE);
    b.finish()
}
