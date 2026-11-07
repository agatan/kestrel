//! Java source syntax: lexer, declaration-level parser and tree.

pub mod ast;
pub mod lexer;
pub mod parser;

pub use parser::parse_compilation_unit;
