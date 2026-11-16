//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/syntax/
//! FirPrefixAndSuffixSyntaxChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; the light-tree variant (kotlinc's default).

use ktrs_sema::hir::{Source, Src};
use ktrs_syntax::kind::SyntaxKind as K;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};

/// `FirPrefixAndSuffixSyntaxChecker`: `0.19d`, `"a"in s`, `1fun`: a literal directly followed or
/// preceded by an identifier, a number or a keyword.
pub fn prefix_and_suffix_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let source = e.expr.source;
    if !source.is_real() || source.node.is_none() {
        return;
    }
    let tree = ctx.tree;
    let node = NodeId(source.node.0);
    if !matches!(tree.kind(node), K::STRING_TEMPLATE | K::CHARACTER_CONSTANT | K::FLOAT_CONSTANT | K::INTEGER_CONSTANT) {
        return;
    }
    for next in [false, true] {
        let Some(leaf) = adjacent_leaf(tree, node, next) else { continue };
        let kind = tree.kind(leaf);
        // `!in` and `!is` are `KtKeywordToken`s too.
        if matches!(kind, K::IDENTIFIER | K::INTEGER_LITERAL | K::FLOAT_LITERAL | K::NOT_IN | K::NOT_IS) || kind.is_keyword() {
            reporter.report(Source::real(Src(leaf.0)), "UNSUPPORTED", vec!["Literals must be surrounded by whitespace.".into()]);
        }
    }
}

/// `getLeaf`: the innermost leaf of the sibling before (after) `node`, continuing through the
/// parents while they are binary expressions.
fn adjacent_leaf(tree: &SyntaxTree, node: NodeId, next: bool) -> Option<NodeId> {
    let parent = tree.parent(node)?;
    let siblings: Vec<NodeId> = tree.children(parent).collect();
    let index = siblings.iter().position(|&c| c == node)?;
    let sibling = if next { siblings.get(index + 1) } else { index.checked_sub(1).and_then(|i| siblings.get(i)) };
    let Some(&sibling) = sibling else {
        return if tree.kind(parent) == K::BINARY_EXPRESSION { adjacent_leaf(tree, parent, next) } else { None };
    };
    let mut leaf = sibling;
    loop {
        let child = if next { tree.children(leaf).next() } else { tree.children(leaf).last() };
        match child {
            Some(c) => leaf = c,
            None => return Some(leaf),
        }
    }
}
