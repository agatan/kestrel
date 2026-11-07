//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/IndentationRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` / `indentWhenArrowOnNewLine` properties from
//! detekt-rules-ktlint-wrapper Indentation.kt (detekt contributors; Apache License 2.0).
//!
//! The rule keeps ktlint's stack of indent contexts and is driven by [`walk`] (before/after
//! visits). To keep the per-node work allocation free, the indent strings of the contexts live
//! in a stack-shaped byte arena: a context owns the bytes appended while it was pushed and
//! they are truncated when it is popped (the stack is strictly LIFO).
//!
//! KDoc is a single `DOC_COMMENT` token in this tree, while ktlint visits the `WHITE_SPACE`
//! leaves inside the KDoc. Those leaves are reconstructed from the comment text following the
//! KDoc lexer (a line break and the blanks after it always form one merged whitespace token),
//! see [`State::visit_kdoc_whitespace`].

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{code_style, emit, emit_with_fix, insert_at, remove, replace, walk, CodeStyle, IndentConfig, IndentStyle, Visit, RULE_SET};
use crate::config::Config;
use crate::rule::{Edit, FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "Indentation",
            rule_set: RULE_SET,
            description: "Reports mis-indented code",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(Indentation {
                meta: meta.clone(),
                code_style: code_style(config),
                indent_config: IndentConfig::from_config(config),
                indent_when_arrow_on_new_line: config.bool_or("indentWhenArrowOnNewLine", false),
            })
        },
    }
}

struct Indentation {
    meta: RuleMeta,
    code_style: CodeStyle,
    indent_config: IndentConfig,
    /// `INDENT_WHEN_ARROW_ON_NEW_LINE` (`ij_kotlin_indent_before_arrow_on_new_line`).
    indent_when_arrow_on_new_line: bool,
}

impl Rule for Indentation {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        let mut state = State {
            tree,
            official: self.code_style == CodeStyle::KtlintOfficial,
            code_style: self.code_style,
            indent: self.indent_config.indent().as_bytes(),
            style: self.indent_config.style,
            indent_when_arrow_on_new_line: self.indent_when_arrow_on_new_line,
            stack: Vec::with_capacity(64),
            arena: Vec::with_capacity(1024),
        };
        walk(tree, |node, visit| match visit {
            Visit::Enter => state.before_visit(ctx, node),
            Visit::Exit => state.after_visit(node),
        });
    }
}

/// `KDOC_CONTINUATION_INDENT`.
const KDOC_CONTINUATION_INDENT: u32 = 1;
/// `TYPE_CONSTRAINT_CONTINUATION_INDENT`: length of keyword "where" plus separating space.
const TYPE_CONSTRAINT_CONTINUATION_INDENT: u32 = 6;

/// A range of the indent arena.
#[derive(Clone, Copy, Debug)]
struct Span {
    start: u32,
    len: u32,
}

impl Span {
    const EMPTY: Span = Span { start: 0, len: 0 };
}

/// Source of an indent string of a new context.
#[derive(Clone, Copy)]
enum Ind {
    /// `""`.
    Empty,
    /// `indentConfig.indent`.
    One,
    /// `indentConfig.indent.repeat(2)`.
    Two,
    /// `" ".repeat(n)`.
    Spaces(u32),
    /// A copy of an indent of another context.
    Copy(Span),
}

/// Source of the `nodeIndent` of a new context.
#[derive(Clone, Copy)]
enum NodeInd {
    /// `currentIndent()` (the default).
    Current,
    /// `currentIndent() + indentConfig.indent`.
    CurrentPlusOne,
    /// A copy of the node indent of another context.
    Copy(Span),
}

/// Arguments of `startIndentContext` (with ktlint's defaults).
#[derive(Clone, Copy)]
struct Start {
    from: NodeId,
    to: Option<NodeId>,
    node: NodeInd,
    child: Ind,
    first: Option<Ind>,
    last: Option<Ind>,
    activated: bool,
}

impl Start {
    fn new(from: NodeId) -> Start {
        Start { from, to: None, node: NodeInd::Current, child: Ind::One, first: None, last: None, activated: false }
    }
    fn to(mut self, to: NodeId) -> Start {
        self.to = Some(to);
        self
    }
    fn node(mut self, node: NodeInd) -> Start {
        self.node = node;
        self
    }
    fn child(mut self, child: Ind) -> Start {
        self.child = child;
        self
    }
    fn first(mut self, first: Ind) -> Start {
        self.first = Some(first);
        self
    }
    fn last(mut self, last: Ind) -> Start {
        self.last = Some(last);
        self
    }
    fn activated(mut self) -> Start {
        self.activated = true;
        self
    }
}

/// ktlint `IndentContext`; the indents are ranges of the arena.
#[derive(Clone, Copy, Debug)]
struct IndentContext {
    from: NodeId,
    to: NodeId,
    node_indent: Span,
    first_child_indent: Span,
    child_indent: Span,
    last_child_indent: Span,
    activated: bool,
    /// Arena length before this context was pushed.
    arena_mark: u32,
}

struct State<'t> {
    tree: &'t SyntaxTree,
    official: bool,
    code_style: CodeStyle,
    indent: &'t [u8],
    style: IndentStyle,
    indent_when_arrow_on_new_line: bool,
    stack: Vec<IndentContext>,
    arena: Vec<u8>,
}

/// `lastChildLeafOrSelf20`: the last node of the subtree in preorder.
#[inline]
fn last_leaf(tree: &SyntaxTree, id: NodeId) -> NodeId {
    NodeId(tree.node(id).subtree_end - 1)
}

/// `treePrev` in O(depth): the node before `id` in preorder is either the parent or the last
/// leaf of the previous sibling.
fn prev_sibling(tree: &SyntaxTree, id: NodeId) -> Option<NodeId> {
    let parent = tree.parent(id)?;
    if id.0 == parent.0 + 1 {
        return None;
    }
    let mut cur = NodeId(id.0 - 1);
    while let Some(p) = tree.parent(cur) {
        if p == parent {
            return Some(cur);
        }
        cur = p;
    }
    None
}

/// `prevSibling(predicate)`.
fn prev_sibling_matching(tree: &SyntaxTree, id: NodeId, mut pred: impl FnMut(NodeId) -> bool) -> Option<NodeId> {
    let mut cur = prev_sibling(tree, id);
    while let Some(c) = cur {
        if pred(c) {
            return Some(c);
        }
        cur = prev_sibling(tree, c);
    }
    None
}

/// `prevCodeSibling20`.
fn prev_code_sibling(tree: &SyntaxTree, id: NodeId) -> Option<NodeId> {
    prev_sibling_matching(tree, id, |s| tree.is_code(s))
}

fn kind_of(tree: &SyntaxTree, id: Option<NodeId>) -> Option<SyntaxKind> {
    id.map(|n| tree.kind(n))
}

/// Text after the last `'\n'` (`substringAfterLast("\n")`).
#[inline]
fn after_last_newline(text: &str) -> &str {
    match text.rfind('\n') {
        Some(i) => &text[i + 1..],
        None => text,
    }
}

impl State<'_> {
    // ---------------------------------------------------------------------------------------
    // Indent context stack
    // ---------------------------------------------------------------------------------------

    #[inline]
    fn span(&self, s: Span) -> &[u8] {
        &self.arena[s.start as usize..(s.start + s.len) as usize]
    }

    fn write(&mut self, ind: Ind) -> Span {
        let start = self.arena.len();
        match ind {
            Ind::Empty => {}
            Ind::One => self.arena.extend_from_slice(self.indent),
            Ind::Two => {
                self.arena.extend_from_slice(self.indent);
                self.arena.extend_from_slice(self.indent);
            }
            Ind::Spaces(n) => self.arena.resize(start + n as usize, b' '),
            Ind::Copy(s) => self.arena.extend_from_within(s.start as usize..(s.start + s.len) as usize),
        }
        Span { start: start as u32, len: (self.arena.len() - start) as u32 }
    }

    /// `currentIndent()` as (node indent, child indent if activated).
    fn current_indent(&self) -> (Span, Span) {
        match self.stack.last() {
            Some(c) if c.activated => (c.node_indent, c.child_indent),
            Some(c) => (c.node_indent, Span::EMPTY),
            None => (Span::EMPTY, Span::EMPTY),
        }
    }

    /// `startIndentContext(...)`; returns `fromAstNode`.
    fn start(&mut self, s: Start) -> NodeId {
        let tree = self.tree;
        let mark = self.arena.len() as u32;
        let node_indent = match s.node {
            NodeInd::Copy(span) => self.write(Ind::Copy(span)),
            NodeInd::Current | NodeInd::CurrentPlusOne => {
                let (a, b) = self.current_indent();
                let start = self.arena.len() as u32;
                self.write(Ind::Copy(a));
                self.write(Ind::Copy(b));
                if matches!(s.node, NodeInd::CurrentPlusOne) {
                    self.write(Ind::One);
                }
                Span { start, len: self.arena.len() as u32 - start }
            }
        };
        let child_indent = self.write(s.child);
        let first_child_indent = match s.first {
            Some(i) => self.write(i),
            None => child_indent,
        };
        let last_child_indent = match s.last {
            Some(i) => self.write(i),
            None => child_indent,
        };
        self.stack.push(IndentContext {
            from: s.from,
            to: s.to.unwrap_or_else(|| last_leaf(tree, s.from)),
            node_indent,
            first_child_indent,
            child_indent,
            last_child_indent,
            activated: s.activated,
            arena_mark: mark,
        });
        s.from
    }

    /// `IndentContext.prevCodeLeaf()`: the code leaf before `from` (`!!` in ktlint; on malformed
    /// code without one the context ends at `from` itself instead).
    fn prev_code_leaf_of(&self, from: NodeId) -> NodeId {
        self.tree.kt_prev_code_leaf(from).unwrap_or(from)
    }

    /// Start a context and return the `prevCodeLeaf()` of its `fromAstNode`.
    fn start_prev(&mut self, s: Start) -> NodeId {
        let from = self.start(s);
        self.prev_code_leaf_of(from)
    }

    fn activate_top(&mut self) {
        if let Some(top) = self.stack.last_mut() {
            top.activated = true;
        }
    }

    // ---------------------------------------------------------------------------------------
    // Visitor
    // ---------------------------------------------------------------------------------------

    fn before_visit(&mut self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = self.tree;
        if node == NodeId::ROOT {
            // File should not start with a whitespace
            if let Some(ws) = tree.kt_next_leaf(node).filter(|n| tree.is_white_space_without_newline(*n)) {
                emit_with_fix(ctx, node, tree.start(node), "Unexpected indentation", || vec![remove(tree, ws)]);
            }
            // `startNoIndentZone(node)`
            self.start(Start::new(node).child(Ind::Empty).activated());
        }

        let kind = tree.kind(node);
        match kind {
            WHITE_SPACE if tree.text_contains(node, '\n') => {
                self.activate_top();
                self.visit_new_line_indentation(ctx, node);
            }
            // CONTEXT_RECEIVER_LIST is an alias of CONTEXT_PARAMETER_LIST.
            CONTEXT_PARAMETER_LIST | LONG_STRING_TEMPLATE_ENTRY | STRING_TEMPLATE | VALUE_ARGUMENT_LIST => {
                self.start(Start::new(node).last(Ind::Empty));
            }
            SUPER_TYPE_LIST if !self.is_preceded_by_comment(node) => self.visit_super_type_list(node, false),
            k if k.is_comment() && kind_of(tree, tree.next_code_sibling(node)) == Some(SUPER_TYPE_LIST) => {
                self.visit_super_type_list(node, true);
                if k == DOC_COMMENT {
                    // Whitespace inside the KDoc is checked against the current context.
                    self.visit_kdoc_whitespace(ctx, node);
                }
            }
            VALUE_ARGUMENT => {
                if self.official || self.code_style == CodeStyle::AndroidStudio {
                    // Deviate from standard IntelliJ IDEA formatting to allow formatting below:
                    //     val foo = foo(
                    //         parameterName =
                    //             "The quick brown fox "
                    //                .plus("jumps ")
                    //                .plus("over the lazy dog"),
                    //     )
                    self.start(Start::new(node).last(Ind::Empty));
                }
            }
            SECONDARY_CONSTRUCTOR => self.visit_secondary_constructor(node),
            PARENTHESIZED => {
                if self.official {
                    // Contrary to the IntelliJ IDEA default formatter, do not indent the closing RPAR
                    self.start(Start::new(node).last(Ind::Empty));
                } else if kind_of(tree, tree.parent(node).and_then(|p| tree.parent(p))) != Some(IF) {
                    self.start(Start::new(node));
                }
            }
            TYPE_ARGUMENT_LIST | TYPE_PARAMETER_LIST => {
                if self.official {
                    // Contrary to the IntelliJ IDEA default formatter, do not indent the closing angle bracket
                    self.start(Start::new(node).last(Ind::Empty));
                } else {
                    self.start(Start::new(node));
                }
            }
            BINARY_WITH_TYPE | USER_TYPE | IS_EXPRESSION | PREFIX_EXPRESSION | POSTFIX_EXPRESSION => {
                self.start(Start::new(node));
            }
            DELEGATED_SUPER_TYPE_ENTRY | ANNOTATED_EXPRESSION | TYPE_REFERENCE => {
                self.start(Start::new(node).child(Ind::Empty));
            }
            IF => self.visit_if(node),
            LBRACE => self.visit_lbrace(node),
            VALUE_PARAMETER_LIST if kind_of(tree, tree.parent(node)) != Some(FUNCTION_LITERAL) => {
                self.start(Start::new(node).last(Ind::Empty));
            }
            LPAR if kind_of(tree, tree.next_code_sibling(node)) == Some(CONDITION) => self.visit_lpar_before_condition(node),
            VALUE_PARAMETER => self.visit_value_parameter(node),
            FUN => self.visit_fun(node),
            CLASS => self.visit_class(node),
            OBJECT_DECLARATION => self.visit_object_declaration(node),
            BINARY_EXPRESSION => self.visit_binary_expression(node),
            DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => self.visit_chainable_expression(node, kind),
            IDENTIFIER if kind_of(tree, tree.parent(node)) == Some(PROPERTY) => {
                // `visitIdentifierInProperty`
                if let Some(parent) = tree.parent(node) {
                    self.start(Start::new(node).to(last_leaf(tree, parent)));
                }
            }
            LITERAL_STRING_TEMPLATE_ENTRY if kind_of(tree, tree.next_code_sibling(node)) == Some(CLOSING_QUOTE) => {
                if let Some(template) = tree.parent(node) {
                    self.visit_closing_quotes(ctx, node, template);
                }
            }
            WHEN => self.visit_when(node),
            WHEN_ENTRY => self.visit_when_entry(node),
            WHERE_KEYWORD if kind_of(tree, tree.next_code_sibling(node)) == Some(TYPE_CONSTRAINT_LIST) => {
                self.visit_where_keyword_before_type_constraint_list(node);
            }
            DOC_COMMENT => {
                // `visitKdoc`: the context starts after KDOC_START and ends at KDOC_END.
                self.start(Start::new(node).child(Ind::Spaces(KDOC_CONTINUATION_INDENT)));
                self.visit_kdoc_whitespace(ctx, node);
            }
            PROPERTY_ACCESSOR | TYPEALIAS => self.visit_property_accessor(node),
            FOR | WHILE => self.visit_conditional_loop(node),
            LBRACKET => self.visit_lbracket(node),
            NULLABLE_TYPE => self.visit_nullable_type(node),
            DESTRUCTURING_DECLARATION => self.visit_destructuring_declaration(node),
            TRY => self.visit_try_catch_finally(node),
            _ => {}
        }
    }

    fn after_visit(&mut self, node: NodeId) {
        let tree = self.tree;
        // Pop while the context ends at `node` or inside it (the latter cleans up contexts whose
        // end node was not visited as expected).
        while let Some(top) = self.stack.last() {
            if !tree.contains(node, top.to) {
                break;
            }
            self.arena.truncate(top.arena_mark as usize);
            self.stack.pop();
        }
    }

    fn is_preceded_by_comment(&self, node: NodeId) -> bool {
        let tree = self.tree;
        prev_sibling_matching(tree, node, |s| !tree.is_white_space(s)).is_some_and(|s| tree.is_part_of_comment(s))
    }

    fn visit_super_type_list(&mut self, node: NodeId, is_comment: bool) {
        if !self.official {
            return;
        }
        let tree = self.tree;
        let super_type_list = if is_comment { tree.kt_next_code_leaf(node) } else { Some(node) };
        // `isPartOfClassWithAMultilinePrimaryConstructor`
        let multiline_primary_constructor = super_type_list
            .and_then(|s| tree.parent(s))
            .filter(|p| tree.kind(*p) == CLASS)
            .and_then(|class| tree.find_child(class, PRIMARY_CONSTRUCTOR))
            .is_some_and(|pc| tree.text_contains(pc, '\n'));
        if multiline_primary_constructor {
            // Contrary to the default IntelliJ IDEA formatter, indent the super type call entry so that it looks better in case it
            // is followed by another super type:
            //      class Foo(
            //          val bar1: Bar,
            //          val bar2: Bar,
            //      ) : FooBar(
            //              bar1,
            //              bar2
            //          ),
            //          BarFoo,
            self.start(Start::new(node).activated());
        }
    }

    fn visit_secondary_constructor(&mut self, node: NodeId) {
        let tree = self.tree;
        if let Some(constructor_delegation_call) = tree.find_child(node, CONSTRUCTOR_DELEGATION_CALL) {
            let from = self.skip_leading_whitespace_comments_and_annotations(node);
            let next_to = self.start_prev(Start::new(constructor_delegation_call));
            // Leading annotations and comments should be indented at same level as constructor itself
            if Some(from) != tree.kt_next_leaf(node) {
                self.start(Start::new(node).to(next_to).child(Ind::Empty));
            }
        }
    }

    fn visit_if(&mut self, node: NodeId) {
        let tree = self.tree;
        let mut next_to = last_leaf(tree, node);
        if let Some(from) = tree.find_child(node, ELSE) {
            next_to = self.start_prev(Start::new(from).to(next_to));
        }
        if let Some(node_after_then_block) = tree.find_child(node, THEN).and_then(|t| tree.kt_next_leaf(last_leaf(tree, t))) {
            next_to = self.start_prev(Start::new(node_after_then_block).to(next_to).child(Ind::Empty));
        }
        if let Some(node_after_condition_block) = tree.find_child(node, RPAR).and_then(|r| tree.kt_next_code_leaf(r)) {
            next_to = self.start_prev(Start::new(node_after_condition_block).to(next_to));
        }
        // No indent for the RPAR
        self.start(Start::new(node).to(next_to).last(Ind::Empty));
    }

    fn visit_lbrace(&mut self, node: NodeId) {
        let tree = self.tree;
        // `requireNotNull(...) { "Can not find matching rbrace" }`: only absent in malformed code.
        let Some(rbrace) = tree.next_sibling_matching(node, |s| tree.kind(s) == RBRACE) else {
            return;
        };
        // Outer indent context
        self.start(Start::new(node).to(rbrace).first(Ind::Empty).last(Ind::Empty));

        // Inner indent context in reversed order
        let arrow =
            tree.parent(node).filter(|p| tree.kind(*p) == FUNCTION_LITERAL).and_then(|p| tree.find_child(p, ARROW));
        if let Some(arrow) = arrow {
            self.start(Start::new(arrow).to(rbrace).last(Ind::Empty));
            let child = self.calculate_indent_of_function_literal_parameters(arrow);
            let to = self.prev_code_leaf_of(arrow);
            self.start(Start::new(node).to(to).child(child));
        }
    }

    fn calculate_indent_of_function_literal_parameters(&self, arrow: NodeId) -> Ind {
        let tree = self.tree;
        if self.is_first_parameter_of_function_literal_preceded_by_new_line(arrow) {
            if self.official {
                // Indent with single indent as defined in Kotlin Coding conventions
                Ind::One
            } else {
                // Comply with default IDEA formatting although it is not compliant with Kotlin Coding conventions
                // val fieldExample =
                //      LongNameClass {
                //              paramA,
                //              paramB,
                //              paramC ->
                //          ClassB(paramA, paramB, paramC)
                //      }
                Ind::Two
            }
        } else {
            // Allow default IntelliJ IDEA formatting:
            // val fieldExample =
            //     LongNameClass { paramA,
            //                     paramB,
            //                     paramC ->
            //         ClassB(paramA, paramB, paramC)
            //     }
            // val fieldExample =
            //     someFunction(
            //         1,
            //         2,
            //     ) { paramA,
            //         paramB,
            //         paramC ->
            //         ClassB(paramA, paramB, paramC)
            //     }
            if tree.is_part_of(arrow, CALL_EXPRESSION) {
                if let Some(parent) = tree.parent(arrow) {
                    let length: usize = tree
                        .leaves_before(parent)
                        .take_while(|l| !tree.is_white_space_with_newline(*l))
                        .map(|l| ktrs_syntax::nav_ktlint::utf16_len(tree.node_text(l)))
                        .sum();
                    // need to add spaces to compensate for "{ "
                    return Ind::Spaces((length + 2) as u32);
                }
            }
            Ind::Two
        }
    }

    fn is_first_parameter_of_function_literal_preceded_by_new_line(&self, node: NodeId) -> bool {
        let tree = self.tree;
        tree.ancestor_of_kind(node, FUNCTION_LITERAL)
            .and_then(|fl| tree.find_child(fl, VALUE_PARAMETER_LIST))
            .and_then(|vpl| prev_sibling_matching(tree, vpl, |s| tree.text_contains(s, '\n')))
            .is_some()
    }

    fn visit_lpar_before_condition(&mut self, node: NodeId) {
        let tree = self.tree;
        // Allow to pickup whitespace before condition; ignore whitespace after condition but before rpar
        let (Some(from), Some(condition)) = (tree.kt_next_leaf(node), tree.next_code_sibling(node)) else {
            return;
        };
        self.start(Start::new(from).to(last_leaf(tree, condition)).node(NodeInd::CurrentPlusOne).child(Ind::Empty));
    }

    fn visit_value_parameter(&mut self, node: NodeId) {
        let tree = self.tree;
        // Inner indent contexts in reversed order
        let mut next_to = last_leaf(tree, node);
        if let Some(eq) = tree.find_child(node, EQ) {
            next_to = self.start_prev(Start::new(eq).to(next_to));
        }
        if self.official {
            // Deviate from standard IntelliJ IDEA formatting to allow formatting below:
            //     fun process(
            //         aVariableWithAVeryLongName:
            //             TypeWithAVeryLongNameThatDoesNotFitOnSameLineAsTheVariableName
            //     ): List<Output>
            if let Some(colon) = tree.find_child(node, COLON) {
                next_to = self.start_prev(Start::new(colon).to(next_to));
            }
        }

        // Leading annotations and comments should be indented at same level as constructor itself
        let from = self.skip_leading_whitespace_comments_and_annotations(node);
        let is_first_parameter = tree.parent(node).and_then(|p| tree.find_child(p, VALUE_PARAMETER)) == Some(node);
        if Some(from) != tree.first_child(node)
            && is_first_parameter
            && prev_sibling_matching(tree, node, |s| tree.is_white_space_with_newline(s)).is_none()
        {
            self.start(Start::new(from).to(next_to));
        } else {
            self.start(Start::new(node).to(next_to).child(Ind::Empty));
        }
    }

    fn visit_fun(&mut self, node: NodeId) {
        let tree = self.tree;
        // Inner indent contexts in reversed order
        let mut next_to = last_leaf(tree, node);
        if let Some(eq_or_block) = tree.find_child(node, EQ).or_else(|| tree.find_child(node, BLOCK)) {
            next_to = self.start_prev(Start::new(eq_or_block).to(next_to));
        }

        if let Some(where_keyword) = tree.find_child(node, WHERE_KEYWORD) {
            // ktlint requires a TYPE_CONSTRAINT_LIST after WHERE (only absent in malformed code).
            if let Some(type_constraint_list) =
                tree.next_code_sibling(where_keyword).filter(|t| tree.kind(*t) == TYPE_CONSTRAINT_LIST)
            {
                let column = tree.kt_column(where_keyword) as i64;
                let node_indent = tree.kt_indent_without_newline(node).len() as i64;
                let spaces = (column - 1 - node_indent).max(0) as u32;
                next_to = self.start_prev(
                    Start::new(self.get_preceding_leading_comments_and_whitespaces(where_keyword))
                        .to(last_leaf(tree, type_constraint_list))
                        .child(Ind::Spaces(spaces)),
                );
            }
        }

        if let Some(type_reference) = tree.find_child(node, TYPE_REFERENCE) {
            next_to =
                self.start_prev(Start::new(self.get_preceding_leading_comments_and_whitespaces(type_reference)).to(next_to));
        }

        // Leading annotations and comments should be indented at same level as function itself
        self.start(Start::new(node).to(next_to).child(Ind::Empty));
    }

    fn visit_class(&mut self, node: NodeId) {
        let tree = self.tree;
        // Inner indent contexts in reversed order
        let mut next_to = last_leaf(tree, node);
        if let Some(where_keyword) = tree.find_child(node, WHERE_KEYWORD) {
            if let Some(type_constraint_list) =
                tree.next_code_sibling(where_keyword).filter(|t| tree.kind(*t) == TYPE_CONSTRAINT_LIST)
            {
                next_to = self.start_prev(
                    Start::new(self.get_preceding_leading_comments_and_whitespaces(where_keyword))
                        .to(last_leaf(tree, type_constraint_list)),
                );
            }
        }

        let primary_constructor = tree.find_child(node, PRIMARY_CONSTRUCTOR);
        let contains_constructor_keyword =
            primary_constructor.is_some_and(|pc| tree.find_child(pc, CONSTRUCTOR_KEYWORD).is_some());
        match primary_constructor {
            Some(pc) if self.official && contains_constructor_keyword => {
                next_to = self.start_prev(Start::new(self.get_preceding_leading_comments_and_whitespaces(pc)).to(next_to));
            }
            _ => {
                if let Some(super_type_list) = tree.find_child(node, SUPER_TYPE_LIST) {
                    next_to = self.start_prev(
                        Start::new(self.get_preceding_leading_comments_and_whitespaces(super_type_list))
                            .to(last_leaf(tree, super_type_list)),
                    );
                }
            }
        }

        // Leading annotations and comments should be indented at same level as class itself
        self.start(Start::new(node).to(next_to).child(Ind::Empty));
    }

    fn visit_object_declaration(&mut self, node: NodeId) {
        let tree = self.tree;
        // Inner indent contexts in reversed order
        let mut next_to = last_leaf(tree, node);
        if let Some(super_type_list) = tree.find_child(node, SUPER_TYPE_LIST) {
            next_to = self.start_prev(
                Start::new(self.get_preceding_leading_comments_and_whitespaces(super_type_list))
                    .to(last_leaf(tree, super_type_list)),
            );
        }
        // Leading annotations and comments should be indented at same level as class itself
        self.start(Start::new(node).to(next_to).child(Ind::Empty));
    }

    fn visit_binary_expression(&mut self, node: NodeId) {
        let tree = self.tree;
        if self.is_part_of_binary_expression_wrapped_in_condition(node) {
            // Complex binary expression are nested in such a way that the indent context of the condition
            // wrapper is not the last node on the stack
            let condition_indent_context =
                self.stack.iter().rev().find(|c| tree.kind(c.from) != BINARY_EXPRESSION).copied();
            // Create new indent context for the remainder (operator and right-hand side) of the binary expression
            if let (Some(cond), Some(operation_reference)) =
                (condition_indent_context, tree.find_child(node, OPERATION_REFERENCE))
            {
                self.start(
                    Start::new(operation_reference)
                        .to(last_leaf(tree, node))
                        .node(NodeInd::Copy(cond.node_indent))
                        .child(Ind::Copy(cond.child_indent)),
                );
            }
            if let Some(first_child) = tree.first_child(node) {
                self.start(Start::new(first_child));
            }
        } else if kind_of(tree, tree.parent(node)) != Some(BINARY_EXPRESSION)
            || tree.find_child(node, OPERATION_REFERENCE).and_then(|o| tree.first_child(o)).map(|c| tree.kind(c)) == Some(ELVIS)
        {
            self.start(Start::new(node));
        }
    }

    fn is_part_of_binary_expression_wrapped_in_condition(&self, node: NodeId) -> bool {
        let tree = self.tree;
        let mut last = None;
        for p in tree.ancestors(node) {
            let k = tree.kind(p);
            if k != BINARY_EXPRESSION && k != CONDITION {
                break;
            }
            last = Some(k);
        }
        last == Some(CONDITION)
    }

    fn visit_chainable_expression(&mut self, node: NodeId, kind: SyntaxKind) {
        let tree = self.tree;
        let parent = tree.parent(node);
        let grand_parent = parent.and_then(|p| tree.parent(p));
        if self.official
            && kind == DOT_QUALIFIED_EXPRESSION
            && kind_of(tree, parent) == Some(ARRAY_ACCESS_EXPRESSION)
            && kind_of(tree, grand_parent) == Some(CALL_EXPRESSION)
        {
            // Issue 1540: Deviate and fix from incorrect formatting in IntelliJ IDEA formatting and produce following:
            // val fooBar2 = foo
            //    .bar[0] {
            //        "foobar"
            //    }
            if let (Some(parent), Some(grand_parent)) = (parent, grand_parent) {
                self.start(Start::new(parent).to(last_leaf(tree, grand_parent)));
            }
        } else if self.is_elvis_operator(prev_code_sibling(tree, node)) {
            self.start(Start::new(node));
        } else if matches!(kind_of(tree, parent), Some(DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION)) {
            // Multiple dot qualified expressions and/or safe expression on the same line should not increase the indent level
        } else {
            self.start(Start::new(node));
        }
    }

    fn is_elvis_operator(&self, node: Option<NodeId>) -> bool {
        let tree = self.tree;
        node.is_some_and(|n| tree.kind(n) == OPERATION_REFERENCE && kind_of(tree, tree.first_child(n)) == Some(ELVIS))
    }

    fn visit_when(&mut self, node: NodeId) {
        let tree = self.tree;
        let mut next_to = last_leaf(tree, node);
        if let Some(lpar) = tree.find_child(node, LPAR) {
            let rpar = tree.find_child(node, RPAR).unwrap_or(next_to);
            next_to = self.start_prev(Start::new(lpar).to(rpar).last(Ind::Empty));
        }
        self.start(Start::new(node).to(next_to));
    }

    fn visit_when_entry(&mut self, node: NodeId) {
        let tree = self.tree;
        let Some(arrow) = tree.find_child(node, ARROW) else {
            return;
        };
        let prev_sibling = prev_sibling_matching(tree, arrow, |s| !tree.is_part_of_comment(s));
        let last = last_leaf(tree, node);
        match prev_sibling {
            Some(prev) if self.indent_when_arrow_on_new_line && tree.is_white_space_with_newline(prev) => {
                if kind_of(tree, tree.next_code_sibling(arrow)) == Some(BLOCK) && !self.official {
                    // Uglify the indentation to below to keep compatible with default formatting Intellij IDEA
                    //     val foo =
                    //        when (bar()) {
                    //            is Bar1
                    //                -> {
                    //                "bar1"
                    //            }
                    //        }
                    self.start(Start::new(prev).to(last).first(Ind::One).child(Ind::Empty));
                } else {
                    // Reformat to below. This is not compatible with default IDEA formatting. But the closing brace is now at
                    // least aligned consistently.
                    //     val foo =
                    //        when (bar()) {
                    //            is Bar1
                    //                -> {
                    //                    "bar1"
                    //                }
                    //        }
                    if let Some(after_arrow) = tree.kt_next_leaf(arrow) {
                        self.start(Start::new(after_arrow).to(last));
                    }
                    if let Some(before_prev) = tree.kt_prev_leaf(prev) {
                        self.start(Start::new(node).to(before_prev).child(Ind::Empty));
                    }
                }
            }
            _ => {
                if let Some(after_arrow) = tree.kt_next_leaf(arrow) {
                    self.start(Start::new(after_arrow).to(last));
                }
                self.start(Start::new(node).to(arrow).child(Ind::Empty));
            }
        }
    }

    fn visit_where_keyword_before_type_constraint_list(&mut self, node: NodeId) {
        let tree = self.tree;
        if tree.kt_prev_leaf(node).is_some_and(|p| !tree.is_white_space_with_newline(p))
            && self.stack.last().is_some_and(|c| !c.activated)
        {
            self.activate_top();
        }
        if let Some(type_constraint_list) = tree.next_code_sibling(node) {
            self.start(
                Start::new(node)
                    .to(last_leaf(tree, type_constraint_list))
                    .child(Ind::Spaces(TYPE_CONSTRAINT_CONTINUATION_INDENT)),
            );
        }
    }

    fn visit_property_accessor(&mut self, node: NodeId) {
        let tree = self.tree;
        let mut next_to = last_leaf(tree, node);
        if let Some(eq) = tree.find_child(node, EQ) {
            next_to = self.start_prev(Start::new(eq).to(last_leaf(tree, node)));
        }
        // No indent on preceding annotations and comments
        self.start(Start::new(node).to(next_to).child(Ind::Empty));
    }

    fn visit_conditional_loop(&mut self, node: NodeId) {
        let tree = self.tree;
        // Inner indent contexts in reversed order
        if let Some(body) = tree.find_child(node, BODY) {
            if kind_of(tree, tree.kt_next_code_leaf(body)) != Some(LBRACE) {
                self.start(Start::new(body).to(last_leaf(tree, node)));
            }
        }
        if let Some(condition) = tree.find_child(node, CONDITION) {
            self.start(Start::new(condition));
        }
    }

    fn visit_lbracket(&mut self, node: NodeId) {
        let tree = self.tree;
        // Should be resolved in IntelliJ IDEA default formatter:
        // https://youtrack.jetbrains.com/issue/KTIJ-14859/Too-little-indentation-inside-the-brackets-in-multiple-annotations-with-the-same-target
        let rbracket =
            tree.parent(node).filter(|p| tree.kind(*p) != ANNOTATION).and_then(|p| tree.find_child(p, RBRACKET));
        if let Some(rbracket) = rbracket {
            self.start(Start::new(node).to(rbracket).first(Ind::Empty).last(Ind::Empty));
        }
    }

    fn visit_nullable_type(&mut self, node: NodeId) {
        let tree = self.tree;
        // Inner indent contexts in reversed order
        let mut next_to = last_leaf(tree, node);
        if let Some(rpar) = tree.find_child(node, RPAR) {
            next_to = self.start_prev(Start::new(rpar).to(next_to).child(Ind::Empty));
        }
        self.start(Start::new(node).to(next_to));
    }

    fn visit_destructuring_declaration(&mut self, node: NodeId) {
        let tree = self.tree;
        // Inner indent contexts in reversed order
        let mut next_to = last_leaf(tree, node);
        if let Some(eq) = tree.find_child(node, EQ) {
            next_to = self.start_prev(Start::new(eq).to(next_to));
        }
        if tree.find_child(node, RPAR).is_some() {
            self.start(Start::new(node).to(next_to).last(Ind::Empty));
        }
    }

    fn visit_try_catch_finally(&mut self, node: NodeId) {
        let tree = self.tree;
        // Inner indent contexts in reversed order
        let mut next_to = last_leaf(tree, node);
        if let Some(finally) = tree.find_child(node, FINALLY) {
            next_to = self.start_prev(Start::new(finally).to(next_to).child(Ind::Empty));
        }
        if let Some(catch) = tree.find_child(node, CATCH) {
            next_to = self.start_prev(Start::new(catch).to(next_to).child(Ind::Empty));
        }
        self.start(Start::new(node).to(next_to).last(Ind::Empty));
    }

    /// `skipLeadingWhitespaceCommentsAndAnnotations` (SECONDARY_CONSTRUCTOR / VALUE_PARAMETER).
    fn skip_leading_whitespace_comments_and_annotations(&self, node: NodeId) -> NodeId {
        let tree = self.tree;
        tree.find_child(node, MODIFIER_LIST)
            .and_then(|modifier_list| {
                tree.children(modifier_list)
                    .find(|c| tree.is_code(*c) && tree.kind(*c) != ANNOTATION_ENTRY)
                    .or_else(|| tree.next_code_sibling(modifier_list))
            })
            .or_else(|| tree.children(node).find(|c| tree.is_code(*c)))
            .unwrap_or(node)
    }

    /// `getPrecedingLeadingCommentsAndWhitespaces`.
    fn get_preceding_leading_comments_and_whitespaces(&self, node: NodeId) -> NodeId {
        let tree = self.tree;
        let mut from = node;
        while let Some(prev) = tree.kt_prev_leaf(from) {
            if !(tree.is_white_space(prev) || tree.is_part_of_comment(prev)) {
                break;
            }
            from = prev;
        }
        from
    }

    // ---------------------------------------------------------------------------------------
    // Indentation checks
    // ---------------------------------------------------------------------------------------

    fn visit_new_line_indentation(&mut self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = self.tree;
        let text = tree.node_text(node);
        let next_leaf = tree.kt_next_leaf(node);
        if self.ignore_indent(text, next_leaf) {
            return;
        }
        let Some(top) = self.stack.last() else {
            return;
        };
        // `expectedIndent()`
        let from_first_leaf = tree.first_child_leaf_or_self(top.from);
        let adjusted_child_indent = if node == from_first_leaf || next_leaf == Some(from_first_leaf) {
            top.first_child_indent
        } else if node == top.to || next_leaf == Some(top.to) {
            top.last_child_indent
        } else {
            top.child_indent
        };
        let expected = (top.node_indent, adjusted_child_indent);
        let indent = after_last_newline(text);
        let indent_offset = tree.end(node) - indent.len() as u32;
        // `acceptableTrailingSpaces()`: only a KDOC_LEADING_ASTERISK / KDOC_END (inside a KDoc, see
        // `visit_kdoc_whitespace`) or a TYPE_CONSTRAINT can follow; the latter is a composite and
        // never a next leaf.
        self.check_indent(ctx, node, indent_offset, indent, "", expected);
    }

    /// `ignoreIndent()` for a whitespace with `text` followed by `next_leaf`.
    fn ignore_indent(&self, text: &str, next_leaf: Option<NodeId>) -> bool {
        let tree = self.tree;
        let Some(next_leaf) = next_leaf else {
            return false;
        };
        let ends_with_newline = text.ends_with('\n');
        if ends_with_newline && tree.kind(next_leaf) == OPEN_QUOTE && tree.node_text(next_leaf) == "\"\"\"" {
            return true; // raw strings (""") are allowed at column 0
        }
        if tree.is_part_of_comment(next_leaf) {
            if ends_with_newline {
                return true; // comments are allowed at column 0
            }
            if tree.kind(next_leaf) == BLOCK_COMMENT && tree.text_contains(next_leaf, '\n') {
                // FIXME: while we cannot assume any kind of layout inside a block comment,
                // `/*` and `*/` can still be indented
                return true;
            }
        }
        false
    }

    /// The whitespace leaves inside a KDoc (`DOC_COMMENT` token). Per the KDoc lexer every line
    /// break starts a `WHITE_SPACE` token that also covers the blanks (and further line breaks)
    /// after it; the leaf after it is a KDOC_LEADING_ASTERISK or KDOC_END when it starts with
    /// `*`.
    fn visit_kdoc_whitespace(&mut self, ctx: &mut FileContext<'_>, node: NodeId) {
        let tree = self.tree;
        let text = tree.node_text(node);
        let bytes = text.as_bytes();
        let base = tree.start(node);
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b'\n' {
                i += 1;
                continue;
            }
            let mut j = i;
            let mut last_newline = i;
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t' | b'\x0c' | b'\n' | b'\r') {
                if bytes[j] == b'\n' {
                    last_newline = j;
                }
                j += 1;
            }
            let indent = &text[last_newline + 1..j];
            i = j;
            self.activate_top();
            // `ignoreIndent()`: the next leaf is part of the KDoc, so a whitespace ending with a
            // newline is ignored.
            if indent.is_empty() {
                continue;
            }
            let Some(top) = self.stack.last() else {
                continue;
            };
            // `expectedIndent()`: in the KDoc context first/child/last indents are all
            // KDOC_CONTINUATION_INDENT; the inner leaves are never the first or last leaf of another
            // context.
            let expected = (top.node_indent, top.child_indent);
            let asterisk_follows = bytes.get(j) == Some(&b'*');
            let acceptable_trailing_spaces = if asterisk_follows && indent.ends_with(' ') { " " } else { "" };
            self.check_indent(ctx, node, base + last_newline as u32 + 1, indent, acceptable_trailing_spaces, expected);
        }
    }

    /// `normalizedIndent()` and the comparison with the expected indent of
    /// `visitNewLineIndentation` (lint mode: the normalized indent is the actual indent).
    fn check_indent(
        &self,
        ctx: &mut FileContext<'_>,
        node: NodeId,
        indent_offset: u32,
        indent: &str,
        acceptable_trailing_spaces: &str,
        expected: (Span, Span),
    ) {
        let invalid_char = match self.style {
            IndentStyle::Space => indent.contains('\t').then_some("Unexpected tab character(s)"),
            IndentStyle::Tab => {
                let without = indent.strip_suffix(acceptable_trailing_spaces).unwrap_or(indent);
                without.contains(' ').then_some("Unexpected space character(s)")
            }
        };
        let (a, b) = (self.span(expected.0), self.span(expected.1));
        let ib = indent.as_bytes();
        let matches_expected = ib.len() == a.len() + b.len() && &ib[..a.len()] == a && &ib[a.len()..] == b;
        let fix = || {
            let mut s = String::with_capacity(a.len() + b.len());
            s.push_str(std::str::from_utf8(a).unwrap_or_default());
            s.push_str(std::str::from_utf8(b).unwrap_or_default());
            vec![Edit { start: indent_offset, end: indent_offset + ib.len() as u32, replacement: s }]
        };
        if let Some(message) = invalid_char {
            if matches_expected {
                emit_with_fix(ctx, node, indent_offset, message, fix);
            } else {
                emit(ctx, node, indent_offset, message);
            }
        }
        if !matches_expected {
            emit_with_fix(
                ctx,
                node,
                indent_offset,
                format!("Unexpected indentation ({}) (should be {})", ib.len(), a.len() + b.len()),
                fix,
            );
        }
    }

    // ---------------------------------------------------------------------------------------
    // StringTemplateIndenter
    // ---------------------------------------------------------------------------------------

    /// `StringTemplateIndenter.visitClosingQuotes(currentIndent(), template)`; `entry` is the
    /// visited node.
    fn visit_closing_quotes(&self, ctx: &mut FileContext<'_>, entry: NodeId, template: NodeId) {
        let tree = self.tree;
        if tree.kind(template) != STRING_TEMPLATE {
            return;
        }
        if !(self.is_followed_by(template, "trimIndent()") || self.is_followed_by(template, "trimMargin()")) {
            return;
        }
        if !self.is_multi_line(template) {
            return;
        }
        if contains_mixed_indentation_characters(tree.node_text(template)) {
            // It can not be determined with certainty how mixed indentation characters should be interpreted.
            // The trimIndent function handles tabs and spaces equally (one tabs equals one space) while the user
            // might expect that the tab size in the indentation is more than one space.
            emit(ctx, entry, tree.start(template), "Indentation of multiline string should not contain both tab(s) and space(s)");
            return;
        }

        let prev_leaf = tree.kt_prev_leaf(template);
        let corrected_expected_indent: String = if self.official
            && (self.is_raw_string_literal_return_in_function_body_block(template)
                || self.is_raw_string_literal_function_body_expression(template))
        {
            // Allow:
            //   fun foo(): String {
            //       return """
            //           some text
            //           """.trimIndent
            //   }
            // and:
            //   fun foo(
            //       bar: String
            //   ) = """
            //       $bar
            //       """.trimIndent
            let mut s = tree.kt_indent_without_newline(template).to_owned();
            s.push_str(std::str::from_utf8(self.indent).unwrap_or_default());
            s
        } else if prev_leaf.is_some_and(|p| tree.node_text(p) == "\n") {
            // In case the opening quotes are placed at the start of the line, then the closing quotes
            // should have no indent as well.
            String::new()
        } else {
            let (a, b) = self.current_indent();
            let mut s = String::from_utf8_lossy(self.span(a)).into_owned();
            s.push_str(&String::from_utf8_lossy(self.span(b)));
            s
        };
        for child in tree.children(template) {
            let is_indent_before_closing_quote = tree.kind(child) == CLOSING_QUOTE
                || (tree.node_text(child).trim().is_empty()
                    && kind_of(tree, tree.next_code_sibling(child)) == Some(CLOSING_QUOTE));
            if !is_indent_before_closing_quote {
                continue;
            }
            if !tree.kt_prev_leaf(child).is_some_and(|p| tree.node_text(p) == "\n") {
                continue;
            }
            let child_text = tree.node_text(child);
            let (actual_indent, actual_content) = split_indent_at(child_text, usize::MAX);
            if actual_indent != corrected_expected_indent {
                // It is a deliberate choice not to fix the indents inside the string literal except the line which only
                // contains the closing quotes. See 'string-template-indent` rule for fixing the content of the string
                // template itself
                emit_with_fix(ctx, entry, tree.start(child), "Unexpected indent of multiline string closing quotes", || {
                    if tree.is_leaf(child) {
                        vec![insert_at(tree.start(child), corrected_expected_indent.clone())]
                    } else {
                        vec![replace(tree, child, format!("{corrected_expected_indent}{actual_content}"))]
                    }
                });
            }
        }
    }

    /// `isRawStringLiteralFunctionBodyExpression`.
    fn is_raw_string_literal_function_body_expression(&self, node: NodeId) -> bool {
        let tree = self.tree;
        let prev_leaf = tree.kt_prev_leaf(node);
        (!prev_leaf.is_some_and(|p| tree.is_white_space(p)) || prev_leaf.is_some_and(|p| tree.node_text(p) == " "))
            && kind_of(tree, tree.kt_prev_code_leaf(node).filter(|p| tree.kind(*p) == EQ).and_then(|eq| tree.parent(eq)))
                == Some(FUN)
    }

    /// `isRawStringLiteralReturnInFunctionBodyBlock`.
    fn is_raw_string_literal_return_in_function_body_block(&self, node: NodeId) -> bool {
        kind_of(self.tree, self.tree.kt_prev_code_leaf(node)) == Some(RETURN_KEYWORD)
    }

    /// `isFollowedBy(callExpressionName)`.
    fn is_followed_by(&self, node: NodeId, call_expression_name: &str) -> bool {
        let tree = self.tree;
        tree.next_sibling_matching(node, |s| tree.kind(s) != DOT)
            .is_some_and(|s| tree.kind(s) == CALL_EXPRESSION && tree.node_text(s) == call_expression_name)
    }

    /// `isMultiLine`.
    fn is_multi_line(&self, node: NodeId) -> bool {
        let tree = self.tree;
        tree.children(node).any(|c| tree.kind(c) == LITERAL_STRING_TEMPLATE_ENTRY && tree.node_text(c) == "\n")
    }
}

/// `containsMixedIndentationCharacters()`.
fn contains_mixed_indentation_characters(text: &str) -> bool {
    let non_blank_lines = || {
        text.split('\n')
            .filter(|l| !l.starts_with("\"\"\""))
            .filter(|l| !l.ends_with("\"\"\""))
            .filter(|l| !l.trim().is_empty())
    };
    let prefix_length = non_blank_lines().map(indent_length).min().unwrap_or(0);
    let mut first: Option<char> = None;
    for line in non_blank_lines() {
        for c in split_indent_at(line, prefix_length).0.chars() {
            match first {
                None => first = Some(c),
                Some(f) if f != c => return true,
                Some(_) => {}
            }
        }
    }
    false
}

/// `indentLength()` (in chars).
fn indent_length(s: &str) -> usize {
    s.chars().position(|c| !c.is_whitespace()).unwrap_or_else(|| s.chars().count())
}

/// `splitIndentAt(index)` with `index` in chars: splits at `index` or at the first
/// non-whitespace character before it.
fn split_indent_at(s: &str, index: usize) -> (&str, &str) {
    if s == "\n" {
        return ("", "");
    }
    let mut split = s.len();
    for (n, (i, c)) in s.char_indices().enumerate() {
        if n == index || !c.is_whitespace() {
            split = i;
            break;
        }
    }
    s.split_at(split)
}

#[cfg(test)]
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/IndentationRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

use crate::rules::ktlint::test_support::lint;

const ID: &str = "Indentation";

/// Given a basic construct > Given a variable declaration > Given a variable declaration with primitive value on same line
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_primitive_value_on_same_lin() {
    let code = r#"val foo = 42"#;
    let t = lint(ID, r#"val foo = 42"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a variable declaration > Given a variable declaration with primitive value on next line
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_primitive_value_on_next_lin() {
    let code = r#"val foo =
    42"#;
    let t = lint(ID, r#"val foo =
    42"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a variable declaration > Given a variable declaration with string value on same line
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_string_value_on_same_line() {
    let code = r#"val foo = "foo""#;
    let t = lint(ID, r#"val foo = "foo""#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a variable declaration > Given a variable declaration with string value on next line
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_string_value_on_next_line() {
    let code = r#"val foo =
    "foo""#;
    let t = lint(ID, r#"val foo =
    "foo""#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a variable declaration > Given a variable declaration with raw string literal value on same line
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_raw_string_literal_value_on() {
    let code = r#"val foo = """foo""".trimIndent()"#;
    let t = lint(ID, r#"val foo = """foo""".trimIndent()"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a variable declaration > Given a variable declaration with raw string literal value on next line
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_raw_string_literal_value_on_2() {
    let code = r#"val foo =
    """foo""".trimIndent()"#;
    let t = lint(ID, r#"val foo =
    """foo""".trimIndent()"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a variable declaration > Given a variable declaration with raw string literal value starting on same line but ending on separate line
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_raw_string_literal_value_st() {
    let code = r#"val foo = """
    foo
""".trimIndent()"#;
    let t = lint(ID, r#"val foo = """
    foo
""".trimIndent()"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a variable declaration > Given a variable declaration with value from function call with parameter on separate lines
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_value_from_function_call_wi() {
    let code = r#"val foo =
    bar(
        3,
        3
    )"#;
    let t = lint(ID, r#"val foo =
    bar(
        3,
        3
    )"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a variable declaration > Given a variable declaration with value from chained method call
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_value_from_chained_method_c() {
    let code = r#"val foo =
    "fooBar"
        .substring(
            3,
            3
        )"#;
    let t = lint(ID, r#"val foo =
    "fooBar"
        .substring(
            3,
            3
        )"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a variable declaration > Given a variable declaration with lambda where value is on same line as arrow
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_lambda_where_value_is_on_sa() {
    let code = r#"val foo = { bar: String -> "bar" }"#;
    let t = lint(ID, r#"val foo = { bar: String -> "bar" }"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a variable declaration > Given a variable declaration with lambda where value is not on same line as arrow
#[test]
fn given_a_variable_declaration_given_a_variable_declaration_with_lambda_where_value_is_not_o() {
    let code = r#"val foo = { bar: String ->
    "bar"
}"#;
    let t = lint(ID, r#"val foo = { bar: String ->
    "bar"
}"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function declarations > Given a function not returning a value
#[test]
fn given_a_function_declarations_given_a_function_not_returning_a_value() {
    let code = r#"fun foo() {
    // do something
}"#;
    let t = lint(ID, r#"fun foo() {
    // do something
}"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function declarations > Given a function with body returning a value
#[test]
fn given_a_function_declarations_given_a_function_with_body_returning_a_value() {
    let code = r#"fun foo(): Int {
    return 42
}"#;
    let t = lint(ID, r#"fun foo(): Int {
    return 42
}"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function declarations > Given a function with body expression on same line
#[test]
fn given_a_function_declarations_given_a_function_with_body_expression_on_same_line() {
    let code = r#"fun foo() = 42"#;
    let t = lint(ID, r#"fun foo() = 42"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function declarations > Given a function with body expression on next line
#[test]
fn given_a_function_declarations_given_a_function_with_body_expression_on_next_line() {
    let code = r#"fun foo() =
    42"#;
    let t = lint(ID, r#"fun foo() =
    42"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a class
#[test]
fn given_a_basic_construct_given_a_class() {
    let code = r#"class Foo {
    val foo = 42
}"#;
    let t = lint(ID, r#"class Foo {
    val foo = 42
}"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function call > Given a function call without parameters
#[test]
fn given_a_function_call_given_a_function_call_without_parameters() {
    let code = r#"val foo = foo()"#;
    let t = lint(ID, r#"val foo = foo()"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function call > Given a function call with parameters on same line
#[test]
fn given_a_function_call_given_a_function_call_with_parameters_on_same_line() {
    let code = r#"val foo1 = foo(1)
val foo2 = foo(1, 2)"#;
    let t = lint(ID, r#"val foo1 = foo(1)
val foo2 = foo(1, 2)"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function call > Given a function call with parameters on separate lines
#[test]
fn given_a_function_call_given_a_function_call_with_parameters_on_separate_lines() {
    let code = r#"val foo = foo(
    1,
    2
)"#;
    let t = lint(ID, r#"val foo = foo(
    1,
    2
)"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function call > Given a function call with lambda parameter on separate line
#[test]
fn given_a_function_call_given_a_function_call_with_lambda_parameter_on_separate_line() {
    let code = r#"val foo = fooBar(
    { bar: String ->
        42
    }
)"#;
    let t = lint(ID, r#"val foo = fooBar(
    { bar: String ->
        42
    }
)"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function call > 333Given a function call with lambda parameter on separate line
#[test]
fn given_a_function_call_333given_a_function_call_with_lambda_parameter_on_separate_line() {
    let code = r#"val foo = fooBar(
    {
        42
    }
)"#;
    let t = lint(ID, r#"val foo = fooBar(
    {
        42
    }
)"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function call > 111Given a function call with lambda parameter on separate line
#[test]
fn given_a_function_call_111given_a_function_call_with_lambda_parameter_on_separate_line() {
    let code = r#"val foo = fooBar({ bar: String ->
    bar(
        3,
        4
    )
}, {
    "42"
}, { bar: String ->
    bar(
        3,
        4
    )
})"#;
    let t = lint(ID, r#"val foo = fooBar({ bar: String ->
    bar(
        3,
        4
    )
}, {
    "42"
}, { bar: String ->
    bar(
        3,
        4
    )
})"#);
    t.assert_no_violations();
}

/// Given a basic construct > Given a function call > 22222Given a function call with lambda parameter on separate line
#[test]
fn given_a_function_call_22222given_a_function_call_with_lambda_parameter_on_separate_line() {
    let code = r#"val foo = fooBar(
    { bar: String ->
        bar(
            3,
            4
        )
    }
)"#;
    let t = lint(ID, r#"val foo = fooBar(
    { bar: String ->
        bar(
            3,
            4
        )
    }
)"#);
    t.assert_no_violations();
}

/// Given a multiline value declaration > Given a multiline value declaration
#[test]
fn given_a_multiline_value_declaration_given_a_multiline_value_declaration() {
    let formattedcode = r#"class Foo {
    val foo1 =
        "foo"
    val foo2 =
        { bar: Int -> 2 * bar }
}"#;
    let t = lint(ID, r#"class Foo {
val foo1 =
"foo"
val foo2 =
{ bar: Int -> 2 * bar }
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
    ]);
    t.assert_formatted(r#"class Foo {
    val foo1 =
        "foo"
    val foo2 =
        { bar: Int -> 2 * bar }
}"#);
}

/// Given a multiline value declaration > Given a multiline value declaration (tab indentation)
#[test]
fn given_a_multiline_value_declaration_given_a_multiline_value_declaration_tab_indentation() {
    let formattedcode = r#"class Foo {
	val foo1 =
		"foo"
	val foo2 =
		{ bar: Int -> 2 * bar }
}"#;
    let t = lint(ID, r#"class Foo {
val foo1 =
"foo"
val foo2 =
{ bar: Int -> 2 * bar }
}"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 2)"),
        (4, 1, "Unexpected indentation (0) (should be 1)"),
        (5, 1, "Unexpected indentation (0) (should be 2)"),
    ]);
    t.assert_formatted(r#"class Foo {
	val foo1 =
		"foo"
	val foo2 =
		{ bar: Int -> 2 * bar }
}"#);
}

/// Given an annotated function declaration > Given an annotated function declaration
#[test]
fn given_an_annotated_function_declaration_given_an_annotated_function_declaration() {
    let formattedcode = r#"class Foo {
    @Deprecated("Foo")
    fun foo() = "foo"
}

@Deprecated("Foo")
fun foo() = "foo""#;
    let t = lint(ID, r#"class Foo {
@Deprecated("Foo")
fun foo() = "foo"
}

@Deprecated("Foo")
fun foo() = "foo""#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"class Foo {
    @Deprecated("Foo")
    fun foo() = "foo"
}

@Deprecated("Foo")
fun foo() = "foo""#);
}

/// Given an annotated function declaration > Given an annotated function declaration (tab indentation)
#[test]
fn given_an_annotated_function_declaration_given_an_annotated_function_declaration_tab_indent() {
    let formattedcode = r#"class Foo {
	@Deprecated("Foo")
	fun foo() = "foo"
}

@Deprecated("Foo")
fun foo() = "foo""#;
    let t = lint(ID, r#"class Foo {
@Deprecated("Foo")
fun foo() = "foo"
}

@Deprecated("Foo")
fun foo() = "foo""#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"class Foo {
	@Deprecated("Foo")
	fun foo() = "foo"
}

@Deprecated("Foo")
fun foo() = "foo""#);
}

/// Given a function declaration with parameters wrapped on separate lines > Given a function declaration with parameters wrapped to separate lines
#[test]
fn given_a_function_declaration_with_parameters_wrapped_on_separate_lines_given_a_function_de() {
    let formattedcode = r#"class Foo {
    fun foo(
        foo1: Int,
        foo2: Int
    ) = foo1 + foo2
}"#;
    let t = lint(ID, r#"class Foo {
fun foo(
foo1: Int,
foo2: Int
) = foo1 + foo2
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 8)"),
        (5, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"class Foo {
    fun foo(
        foo1: Int,
        foo2: Int
    ) = foo1 + foo2
}"#);
}

/// Given a function declaration with parameters wrapped on separate lines > Given a function declaration with parameters wrapped to separate lines (tab indentation)
#[test]
fn given_a_function_declaration_with_parameters_wrapped_on_separate_lines_given_a_function_de_2() {
    let formattedcode = r#"class Foo {
	fun foo(
		foo1: Int,
		foo2: Int
	) = foo1 + foo2
}"#;
    let t = lint(ID, r#"class Foo {
fun foo(
foo1: Int,
foo2: Int
) = foo1 + foo2
}"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 2)"),
        (4, 1, "Unexpected indentation (0) (should be 2)"),
        (5, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"class Foo {
	fun foo(
		foo1: Int,
		foo2: Int
	) = foo1 + foo2
}"#);
}

/// Given a when statement > Given a when-statement
#[test]
fn given_a_when_statement_given_a_when_statement() {
    let formattedcode = r#"fun foo(bar: Any) =
    when (bar) {
        is Number -> 0
        else -> 1
    }"#;
    let t = lint(ID, r#"fun foo(bar: Any) =
when (bar) {
is Number -> 0
else -> 1
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 8)"),
        (5, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"fun foo(bar: Any) =
    when (bar) {
        is Number -> 0
        else -> 1
    }"#);
}

/// Given a when statement > Given a when-statement (tab indentation)
#[test]
fn given_a_when_statement_given_a_when_statement_tab_indentation() {
    let formattedcode = r#"fun foo(bar: Any) =
	when (bar) {
		is Number -> 0
		else -> 1
	}"#;
    let t = lint(ID, r#"fun foo(bar: Any) =
when (bar) {
is Number -> 0
else -> 1
}"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 2)"),
        (4, 1, "Unexpected indentation (0) (should be 2)"),
        (5, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"fun foo(bar: Any) =
	when (bar) {
		is Number -> 0
		else -> 1
	}"#);
}

/// Given a if statement > Given an if-statement
#[test]
fn given_a_if_statement_given_an_if_statement() {
    let formattedcode = r#"fun foo(i1: Int, i2: Int) =
    if (i1 > 0 &&
        i2 < 0
    ) {
        1
    } else {
        2
    }"#;
    let t = lint(ID, r#"fun foo(i1: Int, i2: Int) =
if (i1 > 0 &&
i2 < 0
) {
1
} else {
2
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 4)"),
        (7, 1, "Unexpected indentation (0) (should be 8)"),
        (8, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"fun foo(i1: Int, i2: Int) =
    if (i1 > 0 &&
        i2 < 0
    ) {
        1
    } else {
        2
    }"#);
}

/// Given a if statement > Given an if-statement (tab indentation)
#[test]
fn given_a_if_statement_given_an_if_statement_tab_indentation() {
    let formattedcode = r#"fun foo(i1: Int, i2: Int) =
	if (i1 > 0 &&
		i2 < 0
	) {
		1
	} else {
		2
	}"#;
    let t = lint(ID, r#"fun foo(i1: Int, i2: Int) =
if (i1 > 0 &&
i2 < 0
) {
1
} else {
2
}"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 2)"),
        (4, 1, "Unexpected indentation (0) (should be 1)"),
        (5, 1, "Unexpected indentation (0) (should be 2)"),
        (6, 1, "Unexpected indentation (0) (should be 1)"),
        (7, 1, "Unexpected indentation (0) (should be 2)"),
        (8, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"fun foo(i1: Int, i2: Int) =
	if (i1 > 0 &&
		i2 < 0
	) {
		1
	} else {
		2
	}"#);
}

/// Given an EOL comment start at position 0 of the line > Given an EOL comment starting at position 0 is not fixed
#[test]
fn given_an_eol_comment_start_at_position_0_of_the_line_given_an_eol_comment_starting_at_posi() {
    let formattedcode = r#"fun foo() =
// To be implemented
    "foo""#;
    let t = lint(ID, r#"fun foo() =
// To be implemented
"foo""#);
    t.assert_violations(&[(3, 1, "Unexpected indentation (0) (should be 4)")]);
    t.assert_formatted(r#"fun foo() =
// To be implemented
    "foo""#);
}

/// Given an EOL comment start at position 0 of the line > Given an EOL comment starting at position 0 is not fixed (tab indentation)
#[test]
fn given_an_eol_comment_start_at_position_0_of_the_line_given_an_eol_comment_starting_at_posi_2() {
    let formattedcode = r#"fun foo() =
// To be implemented
	"foo""#;
    let t = lint(ID, r#"fun foo() =
// To be implemented
"foo""#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[(3, 1, "Unexpected indentation (0) (should be 1)")]);
    t.assert_formatted(r#"fun foo() =
// To be implemented
	"foo""#);
}

/// Given a function call with parameters wrapped on separate lines > Given a function call with parameters wrapped to separate lines
#[test]
fn given_a_function_call_with_parameters_wrapped_on_separate_lines_given_a_function_call_with() {
    let formattedcode = r#"fun bar() =
    foo(
        1,
        2
    )"#;
    let t = lint(ID, r#"fun bar() =
foo(
1,
2
)"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 8)"),
        (5, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"fun bar() =
    foo(
        1,
        2
    )"#);
}

/// Given a function call with parameters wrapped on separate lines > Given a function call with parameters wrapped to separate lines (tab indentation)
#[test]
fn given_a_function_call_with_parameters_wrapped_on_separate_lines_given_a_function_call_with_2() {
    let formattedcode = r#"fun bar() =
	foo(
		1,
		2
	)"#;
    let t = lint(ID, r#"fun bar() =
foo(
1,
2
)"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 2)"),
        (4, 1, "Unexpected indentation (0) (should be 2)"),
        (5, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"fun bar() =
	foo(
		1,
		2
	)"#);
}

/// Given a try-catch-finally statement > Given an try-catch-finally-statement
#[test]
fn given_a_try_catch_finally_statement_given_an_try_catch_finally_statement() {
    let formattedcode = r#"fun foo() =
    try {
        "foo1"
    } catch (e: Exception) {
        "foo2"
    } finally {
        Unit // do something
    }"#;
    let t = lint(ID, r#"fun foo() =
try {
"foo1"
} catch (e: Exception) {
"foo2"
} finally {
Unit // do something
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 4)"),
        (7, 1, "Unexpected indentation (0) (should be 8)"),
        (8, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"fun foo() =
    try {
        "foo1"
    } catch (e: Exception) {
        "foo2"
    } finally {
        Unit // do something
    }"#);
}

/// Given a try-catch-finally statement > Given an try-catch-finally-statement (tab indentation)
#[test]
fn given_a_try_catch_finally_statement_given_an_try_catch_finally_statement_tab_indentation() {
    let formattedcode = r#"fun foo() =
	try {
		"foo1"
	} catch (e: Exception) {
		"foo2"
	} finally {
		Unit // do something
	}"#;
    let t = lint(ID, r#"fun foo() =
try {
"foo1"
} catch (e: Exception) {
"foo2"
} finally {
Unit // do something
}"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 2)"),
        (4, 1, "Unexpected indentation (0) (should be 1)"),
        (5, 1, "Unexpected indentation (0) (should be 2)"),
        (6, 1, "Unexpected indentation (0) (should be 1)"),
        (7, 1, "Unexpected indentation (0) (should be 2)"),
        (8, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"fun foo() =
	try {
		"foo1"
	} catch (e: Exception) {
		"foo2"
	} finally {
		Unit // do something
	}"#);
}

/// Given a chained method > Given some chained method calls
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn given_a_chained_method_given_some_chained_method_calls() {
    let formattedcode = r#"fun foo1(bar: String) =
    bar.uppercase(Locale.getDefault())
        .trim()
        .length.also {
            println("done")
        }"#;
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .hasLintViolations(
    // |                     LintViolation(2, 1, "Unexpected indentation (0) (should be 4)"),
    // |                     LintViolation(3, 1, "Unexpected indentation (0) (should be 8)"),
    // |                     LintViolation(4, 1, "Unexpected indentation (0) (should be 8)"),
    // |                     LintViolation(5, 1, "Unexpected indentation (0) (should be 12)"),
    // |                     LintViolation(6, 1, "Unexpected indentation (0) (should be 8)"),
    // |                 ).isFormattedAs(formattedCode)
}

/// Given a chained method > Given some chained method calls (tab indentation)
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn given_a_chained_method_given_some_chained_method_calls_tab_indentation() {
    let formattedcode = r#"fun foo1(bar: String) =
	bar.uppercase(Locale.getDefault())
		.trim()
		.length.also {
			println("done")
		}"#;
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(INDENT_STYLE_TAB)
    // |                 .hasLintViolations(
    // |                     LintViolation(2, 1, "Unexpected indentation (0) (should be 1)"),
    // |                     LintViolation(3, 1, "Unexpected indentation (0) (should be 2)"),
    // |                     LintViolation(4, 1, "Unexpected indentation (0) (should be 2)"),
    // |                     LintViolation(5, 1, "Unexpected indentation (0) (should be 3)"),
    // |                     LintViolation(6, 1, "Unexpected indentation (0) (should be 2)"),
    // |                 ).isFormattedAs(formattedCode)
}

/// Given a function with an annotated parameter > Given an annotated function parameter
#[test]
fn given_a_function_with_an_annotated_parameter_given_an_annotated_function_parameter() {
    let formattedcode = r#"fun foo(
    @Named("foo1") bar1: Int,
    bar2: String
) = "foobar""#;
    let t = lint(ID, r#"fun foo(
@Named("foo1") bar1: Int,
bar2: String
) = "foobar""#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"fun foo(
    @Named("foo1") bar1: Int,
    bar2: String
) = "foobar""#);
}

/// Given a function with an annotated parameter > Given an annotated function parameter (tab indentation)
#[test]
fn given_a_function_with_an_annotated_parameter_given_an_annotated_function_parameter_tab_ind() {
    let formattedcode = r#"fun foo(
	@Named("foo1") bar1: Int,
	bar2: String
) = "foobar""#;
    let t = lint(ID, r#"fun foo(
@Named("foo1") bar1: Int,
bar2: String
) = "foobar""#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"fun foo(
	@Named("foo1") bar1: Int,
	bar2: String
) = "foobar""#);
}

/// Given a claas with an annotated property > Given an annotated value declaration
#[test]
fn given_a_claas_with_an_annotated_property_given_an_annotated_value_declaration() {
    let formattedcode = r#"class Foo {
    @Deprecated("Foo") val foo1 = "foo"

    @Deprecated("Foo")
    val foo2 = "foo"
}

@Deprecated("Foo")
val foo3 = "foo""#;
    let t = lint(ID, r#"class Foo {
@Deprecated("Foo") val foo1 = "foo"

@Deprecated("Foo")
val foo2 = "foo"
}

@Deprecated("Foo")
val foo3 = "foo""#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"class Foo {
    @Deprecated("Foo") val foo1 = "foo"

    @Deprecated("Foo")
    val foo2 = "foo"
}

@Deprecated("Foo")
val foo3 = "foo""#);
}

/// Given a claas with an annotated property > Given an annotated value declaration (tab indentation)
#[test]
fn given_a_claas_with_an_annotated_property_given_an_annotated_value_declaration_tab_indentat() {
    let formattedcode = r#"class Foo {
	@Deprecated("Foo") val foo1 = "foo"

	@Deprecated("Foo")
	val foo2 = "foo"
}

@Deprecated("Foo")
val foo3 = "foo""#;
    let t = lint(ID, r#"class Foo {
@Deprecated("Foo") val foo1 = "foo"

@Deprecated("Foo")
val foo2 = "foo"
}

@Deprecated("Foo")
val foo3 = "foo""#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (4, 1, "Unexpected indentation (0) (should be 1)"),
        (5, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"class Foo {
	@Deprecated("Foo") val foo1 = "foo"

	@Deprecated("Foo")
	val foo2 = "foo"
}

@Deprecated("Foo")
val foo3 = "foo""#);
}

/// Given a function declaration with a nexted elvis operator > Given some function declaration having nested elvis operators
#[test]
fn given_a_function_declaration_with_a_nexted_elvis_operator_given_some_function_declaration() {
    let formattedcode = r#"fun foo1(bar: String?) =
    bar?.map { it } ?: 0
        ?: -1
fun foo2(bar: String?) =
    bar?.map { it }
        ?: 0
        ?: -1"#;
    let t = lint(ID, r#"fun foo1(bar: String?) =
bar?.map { it } ?: 0
?: -1
fun foo2(bar: String?) =
bar?.map { it }
?: 0
?: -1"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (5, 1, "Unexpected indentation (0) (should be 4)"),
        (6, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 8)"),
    ]);
    t.assert_formatted(r#"fun foo1(bar: String?) =
    bar?.map { it } ?: 0
        ?: -1
fun foo2(bar: String?) =
    bar?.map { it }
        ?: 0
        ?: -1"#);
}

/// Given a function declaration with a nexted elvis operator > Given some function declaration having nested elvis operators (tab indentation)
#[test]
fn given_a_function_declaration_with_a_nexted_elvis_operator_given_some_function_declaration_2() {
    let formattedcode = r#"fun foo1(bar: String?) =
	bar?.map { it } ?: 0
		?: -1
fun foo2(bar: String?) =
	bar?.map { it }
		?: 0
		?: -1"#;
    let t = lint(ID, r#"fun foo1(bar: String?) =
bar?.map { it } ?: 0
?: -1
fun foo2(bar: String?) =
bar?.map { it }
?: 0
?: -1"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 2)"),
        (5, 1, "Unexpected indentation (0) (should be 1)"),
        (6, 1, "Unexpected indentation (0) (should be 2)"),
        (7, 1, "Unexpected indentation (0) (should be 2)"),
    ]);
    t.assert_formatted(r#"fun foo1(bar: String?) =
	bar?.map { it } ?: 0
		?: -1
fun foo2(bar: String?) =
	bar?.map { it }
		?: 0
		?: -1"#);
}

/// Given a class declaration having a supertype which uses generics > Given ktlint-official code style and a class declaration implementing a super type with generics
#[test]
fn given_a_class_declaration_having_a_supertype_which_uses_generics_given_ktlint_official_cod() {
    let formattedcode = r#"open class Foo<K, V>
class Bar
class FooBar :
    Foo<
        String,
        Int
    >,
    Bar() {
}"#;
    let t = lint(ID, r#"open class Foo<K, V>
class Bar
class FooBar :
Foo<
String,
Int
>,
Bar() {
}"#).code_style("ktlint_official");
    t.assert_violations(&[
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 4)"),
        (8, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"open class Foo<K, V>
class Bar
class FooBar :
    Foo<
        String,
        Int
    >,
    Bar() {
}"#);
}

/// Given a class declaration having a supertype which uses generics > Given ktlint-official code style and a class declaration implementing a super type with generics (tab indentation)
#[test]
fn given_a_class_declaration_having_a_supertype_which_uses_generics_given_ktlint_official_cod_2() {
    let formattedcode = r#"open class Foo<K, V>
class Bar
class FooBar :
	Foo<
		String,
		Int
	>,
	Bar() {
}"#;
    let t = lint(ID, r#"open class Foo<K, V>
class Bar
class FooBar :
Foo<
String,
Int
>,
Bar() {
}"#).rule_set_prop("indentStyle", "tab").code_style("ktlint_official");
    t.assert_violations(&[
        (4, 1, "Unexpected indentation (0) (should be 1)"),
        (5, 1, "Unexpected indentation (0) (should be 2)"),
        (6, 1, "Unexpected indentation (0) (should be 2)"),
        (7, 1, "Unexpected indentation (0) (should be 1)"),
        (8, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"open class Foo<K, V>
class Bar
class FooBar :
	Foo<
		String,
		Int
	>,
	Bar() {
}"#);
}

/// Given a class declaration having a supertype which uses generics > Given non-ktlint-official code style and a class declaration implementing a super type with generics
#[test]
fn given_a_class_declaration_having_a_supertype_which_uses_generics_given_non_ktlint_official() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
        let formattedcode = r#"open class Foo<K, V>
class Bar
class FooBar :
    Foo<
        String,
        Int
        >,
    Bar() {
}"#;
        let t = lint(ID, r#"open class Foo<K, V>
class Bar
class FooBar :
Foo<
String,
Int
>,
Bar() {
}"#).code_style("android_studio");
        t.assert_violations(&[
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 8)"),
        (8, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
        t.assert_formatted(r#"open class Foo<K, V>
class Bar
class FooBar :
    Foo<
        String,
        Int
        >,
    Bar() {
}"#);
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
        let formattedcode = r#"open class Foo<K, V>
class Bar
class FooBar :
    Foo<
        String,
        Int
        >,
    Bar() {
}"#;
        let t = lint(ID, r#"open class Foo<K, V>
class Bar
class FooBar :
Foo<
String,
Int
>,
Bar() {
}"#).code_style("intellij_idea");
        t.assert_violations(&[
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 8)"),
        (8, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
        t.assert_formatted(r#"open class Foo<K, V>
class Bar
class FooBar :
    Foo<
        String,
        Int
        >,
    Bar() {
}"#);
    }
}

/// Given a class declaration having a supertype which uses generics > Given non-ktlint-official code style and a class declaration implementing a super type with generics (tab indentation)
#[test]
fn given_a_class_declaration_having_a_supertype_which_uses_generics_given_non_ktlint_official_2() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
        let formattedcode = r#"open class Foo<K, V>
class Bar
class FooBar :
	Foo<
		String,
		Int
		>,
	Bar() {
}"#;
        let t = lint(ID, r#"open class Foo<K, V>
class Bar
class FooBar :
Foo<
String,
Int
>,
Bar() {
}"#).rule_set_prop("indentStyle", "tab").code_style("android_studio");
        t.assert_violations(&[
        (4, 1, "Unexpected indentation (0) (should be 1)"),
        (5, 1, "Unexpected indentation (0) (should be 2)"),
        (6, 1, "Unexpected indentation (0) (should be 2)"),
        (7, 1, "Unexpected indentation (0) (should be 2)"),
        (8, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
        t.assert_formatted(r#"open class Foo<K, V>
class Bar
class FooBar :
	Foo<
		String,
		Int
		>,
	Bar() {
}"#);
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
        let formattedcode = r#"open class Foo<K, V>
class Bar
class FooBar :
	Foo<
		String,
		Int
		>,
	Bar() {
}"#;
        let t = lint(ID, r#"open class Foo<K, V>
class Bar
class FooBar :
Foo<
String,
Int
>,
Bar() {
}"#).rule_set_prop("indentStyle", "tab").code_style("intellij_idea");
        t.assert_violations(&[
        (4, 1, "Unexpected indentation (0) (should be 1)"),
        (5, 1, "Unexpected indentation (0) (should be 2)"),
        (6, 1, "Unexpected indentation (0) (should be 2)"),
        (7, 1, "Unexpected indentation (0) (should be 2)"),
        (8, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
        t.assert_formatted(r#"open class Foo<K, V>
class Bar
class FooBar :
	Foo<
		String,
		Int
		>,
	Bar() {
}"#);
    }
}

/// Given a class declaration having multiple supertypes > Given a class declaration implementing multiple super types
#[test]
fn given_a_class_declaration_having_multiple_supertypes_given_a_class_declaration_implementin() {
    let formattedcode = r#"abstract class Foo :
    Comparable<Any>,
    Appendable {
    fun foo() = "foo"
}"#;
    let t = lint(ID, r#"abstract class Foo :
Comparable<Any>,
Appendable {
fun foo() = "foo"
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 4)"),
        (4, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"abstract class Foo :
    Comparable<Any>,
    Appendable {
    fun foo() = "foo"
}"#);
}

/// Given a class declaration having multiple supertypes > Given a class declaration implementing multiple super types (tab indentation)
#[test]
fn given_a_class_declaration_having_multiple_supertypes_given_a_class_declaration_implementin_2() {
    let formattedcode = r#"abstract class Foo :
	Comparable<Any>,
	Appendable {
	fun foo() = "foo"
}"#;
    let t = lint(ID, r#"abstract class Foo :
Comparable<Any>,
Appendable {
fun foo() = "foo"
}"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 1)"),
        (4, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"abstract class Foo :
	Comparable<Any>,
	Appendable {
	fun foo() = "foo"
}"#);
}

/// Given a class which is annotated > Given an annotated class declaration
#[test]
fn given_a_class_which_is_annotated_given_an_annotated_class_declaration() {
    let t = lint(ID, r#"@Deprecated("Foo")
class Foo"#);
    t.assert_no_violations();
}

/// Given a class which is annotated > Given an annotated class declaration (tab indentation)
#[test]
fn given_a_class_which_is_annotated_given_an_annotated_class_declaration_tab_indentation() {
    let t = lint(ID, r#"@Deprecated("Foo")
class Foo"#).rule_set_prop("indentStyle", "tab");
    t.assert_no_violations();
}

/// Given an enumeration class > Given an enumeration class
#[test]
fn given_an_enumeration_class_given_an_enumeration_class() {
    let formattedcode = r#"enum class FooBar {
    FOO,
    BAR
}"#;
    let t = lint(ID, r#"enum class FooBar {
FOO,
BAR
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"enum class FooBar {
    FOO,
    BAR
}"#);
}

/// Given an enumeration class > Given an enumeration class (tab indentation)
#[test]
fn given_an_enumeration_class_given_an_enumeration_class_tab_indentation() {
    let formattedcode = r#"enum class FooBar {
	FOO,
	BAR
}"#;
    let t = lint(ID, r#"enum class FooBar {
FOO,
BAR
}"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (0) (should be 1)"),
    ]);
    t.assert_formatted(r#"enum class FooBar {
	FOO,
	BAR
}"#);
}

/// Given that the indent size is set to 2 spaces and the code is properly indented the do not return lint errors
#[test]
fn given_that_the_indent_size_is_set_to_2_spaces_and_the_code_is_properly_indented_the_do_not() {
    let code = r#"fun main() {
   val v = ""
    println(v)
}
fun main() {
  val v = ""
  println(v)
}
class A {
  var x: String
    get() = ""
    set(v: String) { x = v }
}"#;
    let formattedcode = r#"fun main() {
  val v = ""
  println(v)
}
fun main() {
  val v = ""
  println(v)
}
class A {
  var x: String
    get() = ""
    set(v: String) { x = v }
}"#;
    let t = lint(ID, r#"fun main() {
   val v = ""
    println(v)
}
fun main() {
  val v = ""
  println(v)
}
class A {
  var x: String
    get() = ""
    set(v: String) { x = v }
}"#).prop("indentSize", "2");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (3) (should be 2)"),
        (3, 1, "Unexpected indentation (4) (should be 2)"),
    ]);
    t.assert_formatted(r#"fun main() {
  val v = ""
  println(v)
}
fun main() {
  val v = ""
  println(v)
}
class A {
  var x: String
    get() = ""
    set(v: String) { x = v }
}"#);
}

/// Given that the indent style is set to tabs and the code is properly indented then do not return lint errors
#[test]
fn given_that_the_indent_style_is_set_to_tabs_and_the_code_is_properly_indented_then_do_not_r() {
    let code = r#"fun main() {
val v = ""
		println(v)
}
fun main() {
	val v = ""
	println(v)
}
class A {
	var x: String
		get() = ""
		set(v: String) { x = v }
}"#;
    let formattedcode = r#"fun main() {
	val v = ""
	println(v)
}
fun main() {
	val v = ""
	println(v)
}
class A {
	var x: String
		get() = ""
		set(v: String) { x = v }
}"#;
    let t = lint(ID, r#"fun main() {
val v = ""
		println(v)
}
fun main() {
	val v = ""
	println(v)
}
class A {
	var x: String
		get() = ""
		set(v: String) { x = v }
}"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 1)"),
        (3, 1, "Unexpected indentation (2) (should be 1)"),
    ]);
    t.assert_formatted(r#"fun main() {
	val v = ""
	println(v)
}
fun main() {
	val v = ""
	println(v)
}
class A {
	var x: String
		get() = ""
		set(v: String) { x = v }
}"#);
}

/// Given that the indent size property is not set
#[test]
#[ignore = "known failure: port incomplete"]
fn given_that_the_indent_size_property_is_not_set() {
    let code = r#"fun main() {
   val v = ""
    println(v)
}"#;
    let t = lint(ID, r#"fun main() {
   val v = ""
    println(v)
}"#).prop("indentSize", "unset");
    t.assert_no_violations();
}

/// Given some function call
#[test]
fn given_some_function_call() {
    let code = r#"fun main() {
    foobar(
          a,
          b,
          c
          )
}"#;
    let formattedcode = r#"fun main() {
    foobar(
        a,
        b,
        c
    )
}"#;
    let t = lint(ID, r#"fun main() {
    foobar(
          a,
          b,
          c
          )
}"#);
    t.assert_violations(&[
        (3, 1, "Unexpected indentation (10) (should be 8)"),
        (4, 1, "Unexpected indentation (10) (should be 8)"),
        (5, 1, "Unexpected indentation (10) (should be 8)"),
        (6, 1, "Unexpected indentation (10) (should be 4)"),
    ]);
    t.assert_formatted(r#"fun main() {
    foobar(
        a,
        b,
        c
    )
}"#);
}

/// Given some KDoc incorrectly indented
#[test]
fn given_some_kdoc_incorrectly_indented() {
    let code = r#"data class Foo(
  /**
   * Some bar
   */
  var bar: String
)"#;
    let formattedcode = r#"data class Foo(
    /**
     * Some bar
     */
    var bar: String
)"#;
    let t = lint(ID, r#"data class Foo(
  /**
   * Some bar
   */
  var bar: String
)"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (2) (should be 4)"),
        (3, 1, "Unexpected indentation (3) (should be 5)"),
        (4, 1, "Unexpected indentation (3) (should be 5)"),
        (5, 1, "Unexpected indentation (2) (should be 4)"),
    ]);
    t.assert_formatted(r#"data class Foo(
    /**
     * Some bar
     */
    var bar: String
)"#);
}

/// Given an EOL comment > Given some correctly indented EOL comment
#[test]
fn given_an_eol_comment_given_some_correctly_indented_eol_comment() {
    let code = r#"fun foo() =
    // Some comment
    "foo""#;
    let t = lint(ID, r#"fun foo() =
    // Some comment
    "foo""#);
    t.assert_no_violations();
}

/// Given an EOL comment > Given some incorrectly indented EOL comment
#[test]
fn given_an_eol_comment_given_some_incorrectly_indented_eol_comment() {
    let code = r#"fun foo() =
        // Some comment
    "foo""#;
    let formattedcode = r#"fun foo() =
    // Some comment
    "foo""#;
    let t = lint(ID, r#"fun foo() =
        // Some comment
    "foo""#);
    t.assert_violations(&[(2, 1, "Unexpected indentation (8) (should be 4)")]);
    t.assert_formatted(r#"fun foo() =
    // Some comment
    "foo""#);
}

/// Given an EOL comment > Given EOL comment starting at position 0
#[test]
fn given_an_eol_comment_given_eol_comment_starting_at_position_0() {
    let code = r#"fun foo() =
// Some comment
    "foo""#;
    let t = lint(ID, r#"fun foo() =
// Some comment
    "foo""#);
    t.assert_no_violations();
}

/// Given a block comment > Given some correctly indented block comment
#[test]
fn given_a_block_comment_given_some_correctly_indented_block_comment() {
    let code = r#"fun foo() =
    /*
     * Some comment
     */
    "foo""#;
    let t = lint(ID, r#"fun foo() =
    /*
     * Some comment
     */
    "foo""#);
    t.assert_no_violations();
}

/// Given a block comment > Given some incorrectly indented block comment (single line)
#[test]
fn given_a_block_comment_given_some_incorrectly_indented_block_comment_single_line() {
    let code = r#"fun foo() =
        /* Some comment */
    "foo""#;
    let formattedcode = r#"fun foo() =
    /* Some comment */
    "foo""#;
    let t = lint(ID, r#"fun foo() =
        /* Some comment */
    "foo""#);
    t.assert_violations(&[(2, 1, "Unexpected indentation (8) (should be 4)")]);
    t.assert_formatted(r#"fun foo() =
    /* Some comment */
    "foo""#);
}

/// Given a block comment > Given some incorrectly indented block comment
#[test]
#[ignore = "known failure: port incomplete"]
fn given_a_block_comment_given_some_incorrectly_indented_block_comment() {
    let code = r#"fun foo() =
        /*
         * Some comment
         */
    "foo""#;
    let formattedcode = r#"fun foo() =
    /*
     * Some comment
     */
    "foo""#;
    let t = lint(ID, r#"fun foo() =
        /*
         * Some comment
         */
    "foo""#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (8) (should be 4)"),
        (3, 1, "Unexpected indentation (9) (should be 5)"),
        (4, 1, "Unexpected indentation (9) (should be 5)"),
    ]);
    t.assert_formatted(r#"fun foo() =
    /*
     * Some comment
     */
    "foo""#);
}

/// Given a block comment > Given block comment starting at position 0
#[test]
fn given_a_block_comment_given_block_comment_starting_at_position_0() {
    let code = r#"fun foo() =
/*
 * Some comment
 */
    "foo""#;
    let t = lint(ID, r#"fun foo() =
/*
 * Some comment
 */
    "foo""#);
    t.assert_no_violations();
}

/// Given a KDoc > Given some correctly indented KDoc
#[test]
fn given_a_kdoc_given_some_correctly_indented_kdoc() {
    let code = r#"fun foo() =
    /**
     * Some comment
     */
    "foo""#;
    let t = lint(ID, r#"fun foo() =
    /**
     * Some comment
     */
    "foo""#);
    t.assert_no_violations();
}

/// Given a KDoc > Given some incorrectly indented KDoc (single line)
#[test]
fn given_a_kdoc_given_some_incorrectly_indented_kdoc_single_line() {
    let code = r#"fun foo() =
        /** Some comment */
    "foo""#;
    let formattedcode = r#"fun foo() =
    /** Some comment */
    "foo""#;
    let t = lint(ID, r#"fun foo() =
        /** Some comment */
    "foo""#);
    t.assert_violations(&[(2, 1, "Unexpected indentation (8) (should be 4)")]);
    t.assert_formatted(r#"fun foo() =
    /** Some comment */
    "foo""#);
}

/// Given a KDoc > Given some incorrectly indented KDoc
#[test]
fn given_a_kdoc_given_some_incorrectly_indented_kdoc() {
    let code = r#"fun foo() =
        /**
         * Some comment
         */
    "foo""#;
    let formattedcode = r#"fun foo() =
    /**
     * Some comment
     */
    "foo""#;
    let t = lint(ID, r#"fun foo() =
        /**
         * Some comment
         */
    "foo""#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (8) (should be 4)"),
        (3, 1, "Unexpected indentation (9) (should be 5)"),
        (4, 1, "Unexpected indentation (9) (should be 5)"),
    ]);
    t.assert_formatted(r#"fun foo() =
    /**
     * Some comment
     */
    "foo""#);
}

/// Given a KDoc > Given KDoc starting at position 0
#[test]
#[ignore = "known failure: port incomplete"]
fn given_a_kdoc_given_kdoc_starting_at_position_0() {
    let code = r#"fun foo() =
/**
 * Some comment
 */
    "foo""#;
    let t = lint(ID, r#"fun foo() =
/**
 * Some comment
 */
    "foo""#);
    t.assert_no_violations();
}

/// Given a nested conditional > Given a non-ktlint_official code style and a simple nested conditional
#[test]
fn given_a_nested_conditional_given_a_non_ktlint_official_code_style_and_a_simple_nested_cond() {
    let code = r#"val foo =
false ||
(
true ||
false
)"#;
    let formattedcode = r#"val foo =
    false ||
        (
            true ||
                false
            )"#;
    let t = lint(ID, r#"val foo =
false ||
(
true ||
false
)"#).code_style("intellij_idea");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 12)"),
        (5, 1, "Unexpected indentation (0) (should be 16)"),
        (6, 1, "Unexpected indentation (0) (should be 12)"),
    ]);
    t.assert_formatted(r#"val foo =
    false ||
        (
            true ||
                false
            )"#);
}

/// Given a nested conditional > Given a non-ktlint_official code style and a method chain combined with nested conditionals
#[test]
fn given_a_nested_conditional_given_a_non_ktlint_official_code_style_and_a_method_chain_combi() {
    let code = r#"val foo =
listOf<Any>()
.toString()
.isEmpty() &&
false ||
(
true ||
false ||
listOf<Any>()
.toString()
.isEmpty()
) ||
false"#;
    let formattedcode = r#"val foo =
    listOf<Any>()
        .toString()
        .isEmpty() &&
        false ||
        (
            true ||
                false ||
                listOf<Any>()
                    .toString()
                    .isEmpty()
            ) ||
        false"#;
    let t = lint(ID, r#"val foo =
listOf<Any>()
.toString()
.isEmpty() &&
false ||
(
true ||
false ||
listOf<Any>()
.toString()
.isEmpty()
) ||
false"#).code_style("intellij_idea");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 8)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 12)"),
        (8, 1, "Unexpected indentation (0) (should be 16)"),
        (9, 1, "Unexpected indentation (0) (should be 16)"),
        (10, 1, "Unexpected indentation (0) (should be 20)"),
        (11, 1, "Unexpected indentation (0) (should be 20)"),
        (12, 1, "Unexpected indentation (0) (should be 12)"),
        (13, 1, "Unexpected indentation (0) (should be 8)"),
    ]);
    t.assert_formatted(r#"val foo =
    listOf<Any>()
        .toString()
        .isEmpty() &&
        false ||
        (
            true ||
                false ||
                listOf<Any>()
                    .toString()
                    .isEmpty()
            ) ||
        false"#);
}

/// Given a nested conditional > Given a non-ktlint_official code style and a while statement with method chain combined with nested conditionals
#[test]
fn given_a_nested_conditional_given_a_non_ktlint_official_code_style_and_a_while_statement_wi() {
    let code = r#"fun foo() {
while (
listOf<Any>()
.toString()
.isEmpty() &&
false ||
(
true ||
false ||
listOf<Any>()
.toString()
.isEmpty()
) ||
false
) {
println("hello")
}
}"#;
    let formattedcode = r#"fun foo() {
    while (
        listOf<Any>()
            .toString()
            .isEmpty() &&
        false ||
        (
            true ||
                false ||
                listOf<Any>()
                    .toString()
                    .isEmpty()
            ) ||
        false
    ) {
        println("hello")
    }
}"#;
    let t = lint(ID, r#"fun foo() {
while (
listOf<Any>()
.toString()
.isEmpty() &&
false ||
(
true ||
false ||
listOf<Any>()
.toString()
.isEmpty()
) ||
false
) {
println("hello")
}
}"#).code_style("intellij_idea");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 12)"),
        (5, 1, "Unexpected indentation (0) (should be 12)"),
        (6, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 8)"),
        (8, 1, "Unexpected indentation (0) (should be 12)"),
        (9, 1, "Unexpected indentation (0) (should be 16)"),
        (10, 1, "Unexpected indentation (0) (should be 16)"),
        (11, 1, "Unexpected indentation (0) (should be 20)"),
        (12, 1, "Unexpected indentation (0) (should be 20)"),
        (13, 1, "Unexpected indentation (0) (should be 12)"),
        (14, 1, "Unexpected indentation (0) (should be 8)"),
        (15, 1, "Unexpected indentation (0) (should be 4)"),
        (16, 1, "Unexpected indentation (0) (should be 8)"),
        (17, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"fun foo() {
    while (
        listOf<Any>()
            .toString()
            .isEmpty() &&
        false ||
        (
            true ||
                false ||
                listOf<Any>()
                    .toString()
                    .isEmpty()
            ) ||
        false
    ) {
        println("hello")
    }
}"#);
}

/// Given a nested conditional > Given a non-ktlint_official code style and an if-statement with method chain combined with nested conditionals
#[test]
fn given_a_nested_conditional_given_a_non_ktlint_official_code_style_and_an_if_statement_with() {
    let code = r#"fun foo() {
if (
listOf<Any>()
.toString()
.isEmpty() &&
false ||
(
true ||
false ||
listOf<Any>()
.toString()
.isEmpty()
) ||
false
) {
println("hello")
}
}"#;
    let formattedcode = r#"fun foo() {
    if (
        listOf<Any>()
            .toString()
            .isEmpty() &&
        false ||
        (
            true ||
                false ||
                listOf<Any>()
                    .toString()
                    .isEmpty()
            ) ||
        false
    ) {
        println("hello")
    }
}"#;
    let t = lint(ID, r#"fun foo() {
if (
listOf<Any>()
.toString()
.isEmpty() &&
false ||
(
true ||
false ||
listOf<Any>()
.toString()
.isEmpty()
) ||
false
) {
println("hello")
}
}"#).code_style("intellij_idea");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 12)"),
        (5, 1, "Unexpected indentation (0) (should be 12)"),
        (6, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 8)"),
        (8, 1, "Unexpected indentation (0) (should be 12)"),
        (9, 1, "Unexpected indentation (0) (should be 16)"),
        (10, 1, "Unexpected indentation (0) (should be 16)"),
        (11, 1, "Unexpected indentation (0) (should be 20)"),
        (12, 1, "Unexpected indentation (0) (should be 20)"),
        (13, 1, "Unexpected indentation (0) (should be 12)"),
        (14, 1, "Unexpected indentation (0) (should be 8)"),
        (15, 1, "Unexpected indentation (0) (should be 4)"),
        (16, 1, "Unexpected indentation (0) (should be 8)"),
        (17, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"fun foo() {
    if (
        listOf<Any>()
            .toString()
            .isEmpty() &&
        false ||
        (
            true ||
                false ||
                listOf<Any>()
                    .toString()
                    .isEmpty()
            ) ||
        false
    ) {
        println("hello")
    }
}"#);
}

/// Given some property accessors
#[test]
fn given_some_property_accessors() {
    let code = r#"class Foo {
val b: Boolean
get() = true

var value: String = ""
get() = ""
set(v: String) { field = v }

var valueMultiLine: String = ""
get() {
return ""
}
    // comment
set(v: String) {
field = v
}

val isEmpty: Boolean
get() = this.size == 0

var counter = 0 // comment
set(value) { // comment
if (value >= 0) field = value
}

var setterVisibility: String = "abc"
private set

var setterWithAnnotation: Any? = null
@Inject set

var multilineInitialValue: String =
"tooooooooooooo loooooooooooooooong"
private set
}"#;
    let formattedcode = r#"class Foo {
    val b: Boolean
        get() = true

    var value: String = ""
        get() = ""
        set(v: String) { field = v }

    var valueMultiLine: String = ""
        get() {
            return ""
        }
        // comment
        set(v: String) {
            field = v
        }

    val isEmpty: Boolean
        get() = this.size == 0

    var counter = 0 // comment
        set(value) { // comment
            if (value >= 0) field = value
        }

    var setterVisibility: String = "abc"
        private set

    var setterWithAnnotation: Any? = null
        @Inject set

    var multilineInitialValue: String =
        "tooooooooooooo loooooooooooooooong"
        private set
}"#;
    let t = lint(ID, r#"class Foo {
val b: Boolean
get() = true

var value: String = ""
get() = ""
set(v: String) { field = v }

var valueMultiLine: String = ""
get() {
return ""
}
    // comment
set(v: String) {
field = v
}

val isEmpty: Boolean
get() = this.size == 0

var counter = 0 // comment
set(value) { // comment
if (value >= 0) field = value
}

var setterVisibility: String = "abc"
private set

var setterWithAnnotation: Any? = null
@Inject set

var multilineInitialValue: String =
"tooooooooooooo loooooooooooooooong"
private set
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (5, 1, "Unexpected indentation (0) (should be 4)"),
        (6, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 8)"),
        (9, 1, "Unexpected indentation (0) (should be 4)"),
        (10, 1, "Unexpected indentation (0) (should be 8)"),
        (11, 1, "Unexpected indentation (0) (should be 12)"),
        (12, 1, "Unexpected indentation (0) (should be 8)"),
        (13, 1, "Unexpected indentation (4) (should be 8)"),
        (14, 1, "Unexpected indentation (0) (should be 8)"),
        (15, 1, "Unexpected indentation (0) (should be 12)"),
        (16, 1, "Unexpected indentation (0) (should be 8)"),
        (18, 1, "Unexpected indentation (0) (should be 4)"),
        (19, 1, "Unexpected indentation (0) (should be 8)"),
        (21, 1, "Unexpected indentation (0) (should be 4)"),
        (22, 1, "Unexpected indentation (0) (should be 8)"),
        (23, 1, "Unexpected indentation (0) (should be 12)"),
        (24, 1, "Unexpected indentation (0) (should be 8)"),
        (26, 1, "Unexpected indentation (0) (should be 4)"),
        (27, 1, "Unexpected indentation (0) (should be 8)"),
        (29, 1, "Unexpected indentation (0) (should be 4)"),
        (30, 1, "Unexpected indentation (0) (should be 8)"),
        (32, 1, "Unexpected indentation (0) (should be 4)"),
        (33, 1, "Unexpected indentation (0) (should be 8)"),
        (34, 1, "Unexpected indentation (0) (should be 8)"),
    ]);
    t.assert_formatted(r#"class Foo {
    val b: Boolean
        get() = true

    var value: String = ""
        get() = ""
        set(v: String) { field = v }

    var valueMultiLine: String = ""
        get() {
            return ""
        }
        // comment
        set(v: String) {
            field = v
        }

    val isEmpty: Boolean
        get() = this.size == 0

    var counter = 0 // comment
        set(value) { // comment
            if (value >= 0) field = value
        }

    var setterVisibility: String = "abc"
        private set

    var setterWithAnnotation: Any? = null
        @Inject set

    var multilineInitialValue: String =
        "tooooooooooooo loooooooooooooooong"
        private set
}"#);
}

/// Given a multiline string template containing an incorrectly indented expression 
#[test]
fn given_a_multiline_string_template_containing_an_incorrectly_indented_expression() {
    let code = r#"fun foo1() =
    "Sum of uneven numbers = ${
        listOf(1,2,3)
            .filter { it % 2 == 0 }
            .sum()
    }"
fun foo2() = "Sum of uneven numbers = ${
listOf(1,2,3)
    .filter { it % 2 == 0 }
    .sum()
}""#;
    let formattedcode = r#"fun foo1() =
    "Sum of uneven numbers = ${
        listOf(1,2,3)
            .filter { it % 2 == 0 }
            .sum()
    }"
fun foo2() = "Sum of uneven numbers = ${
    listOf(1,2,3)
        .filter { it % 2 == 0 }
        .sum()
}""#;
    let t = lint(ID, r#"fun foo1() =
    "Sum of uneven numbers = ${
        listOf(1,2,3)
            .filter { it % 2 == 0 }
            .sum()
    }"
fun foo2() = "Sum of uneven numbers = ${
listOf(1,2,3)
    .filter { it % 2 == 0 }
    .sum()
}""#);
    t.assert_violations(&[
        (8, 1, "Unexpected indentation (0) (should be 4)"),
        (9, 1, "Unexpected indentation (4) (should be 8)"),
        (10, 1, "Unexpected indentation (4) (should be 8)"),
    ]);
    t.assert_formatted(r#"fun foo1() =
    "Sum of uneven numbers = ${
        listOf(1,2,3)
            .filter { it % 2 == 0 }
            .sum()
    }"
fun foo2() = "Sum of uneven numbers = ${
    listOf(1,2,3)
        .filter { it % 2 == 0 }
        .sum()
}""#);
}

/// Given that the first line in a file contains a non-code element > Given a file with indented code on the first line then report unexpected indentation on first line
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn given_that_the_first_line_in_a_file_contains_a_non_code_element_given_a_file_with_indented() {
    let formattedcode = r#"// comment"#;
    // TODO(port): string suffix .trimMargin()
    // | val code =
    // |                 """
    // |                 |${SPACE}${SPACE}// comment
    // |                 """.trimMargin()
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .hasLintViolation(1, 1, "Unexpected indentation")
    // |                 .isFormattedAs(formattedCode)
}

/// Given that the first line in a file contains a non-code element > Given a file with blanks only on the first line then do not report unexpected indentation for that first line
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn given_that_the_first_line_in_a_file_contains_a_non_code_element_given_a_file_with_blanks_o() {
    // TODO(port): unsupported parameter source
    // | @ParameterizedTest(name = "As Kotlin script: {0}")
    // |         @ValueSource(booleans = [true, false])
}

/// Given a binary expression > Given a multiline binary expression of simple additions
#[test]
fn given_a_binary_expression_given_a_multiline_binary_expression_of_simple_additions() {
    let code = r#"val foo1 =
    1 + 2 +
        3 +
4
val foo2 =
    "a" + "b" +
        "c" +
"d""#;
    let formattedcode = r#"val foo1 =
    1 + 2 +
        3 +
        4
val foo2 =
    "a" + "b" +
        "c" +
        "d""#;
    let t = lint(ID, r#"val foo1 =
    1 + 2 +
        3 +
4
val foo2 =
    "a" + "b" +
        "c" +
"d""#);
    t.assert_violations(&[
        (4, 1, "Unexpected indentation (0) (should be 8)"),
        (8, 1, "Unexpected indentation (0) (should be 8)"),
    ]);
    t.assert_formatted(r#"val foo1 =
    1 + 2 +
        3 +
        4
val foo2 =
    "a" + "b" +
        "c" +
        "d""#);
}

/// Given a binary expression > Given a binary expression of strings created from chained methods and function calls
#[test]
fn given_a_binary_expression_given_a_binary_expression_of_strings_created_from_chained_method() {
    let code = r#"val foo =
listOf("foo", "bar").joinToString {
it.toUpperCaseAsciiOnly()
} + bar(
"foo"
) + bar(
"foo"
)"#;
    let formattedcode = r#"val foo =
    listOf("foo", "bar").joinToString {
        it.toUpperCaseAsciiOnly()
    } + bar(
        "foo"
    ) + bar(
        "foo"
    )"#;
    let t = lint(ID, r#"val foo =
listOf("foo", "bar").joinToString {
it.toUpperCaseAsciiOnly()
} + bar(
"foo"
) + bar(
"foo"
)"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 4)"),
        (7, 1, "Unexpected indentation (0) (should be 8)"),
        (8, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"val foo =
    listOf("foo", "bar").joinToString {
        it.toUpperCaseAsciiOnly()
    } + bar(
        "foo"
    ) + bar(
        "foo"
    )"#);
}

/// Given a binary expression > Given a binary expression in a map entry
#[test]
fn given_a_binary_expression_given_a_binary_expression_in_a_map_entry() {
    let code = r#"val foo1 =
"bar" to
"a" +
"b" +
"c"
val foo2 =
"bar" to
"a"
.plus("b")
.plus("c")"#;
    let formattedcode = r#"val foo1 =
    "bar" to
        "a" +
        "b" +
        "c"
val foo2 =
    "bar" to
        "a"
            .plus("b")
            .plus("c")"#;
    let t = lint(ID, r#"val foo1 =
"bar" to
"a" +
"b" +
"c"
val foo2 =
"bar" to
"a"
.plus("b")
.plus("c")"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 8)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 4)"),
        (8, 1, "Unexpected indentation (0) (should be 8)"),
        (9, 1, "Unexpected indentation (0) (should be 12)"),
        (10, 1, "Unexpected indentation (0) (should be 12)"),
    ]);
    t.assert_formatted(r#"val foo1 =
    "bar" to
        "a" +
        "b" +
        "c"
val foo2 =
    "bar" to
        "a"
            .plus("b")
            .plus("c")"#);
}

/// Given a binary expression > Given a binary expression in annotation parameter
#[test]
fn given_a_binary_expression_given_a_binary_expression_in_annotation_parameter() {
    let code = r#"annotation class Bar(val description: String, val names: Array<String>)

@Bar(
description = "foo",
names = arrayOf(
"foo" +
"bar"
)
)
private val foo: String = "foo""#;
    let formattedcode = r#"annotation class Bar(val description: String, val names: Array<String>)

@Bar(
    description = "foo",
    names = arrayOf(
        "foo" +
            "bar"
    )
)
private val foo: String = "foo""#;
    let t = lint(ID, r#"annotation class Bar(val description: String, val names: Array<String>)

@Bar(
description = "foo",
names = arrayOf(
"foo" +
"bar"
)
)
private val foo: String = "foo""#);
    t.assert_violations(&[
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (0) (should be 4)"),
        (6, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 12)"),
        (8, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"annotation class Bar(val description: String, val names: Array<String>)

@Bar(
    description = "foo",
    names = arrayOf(
        "foo" +
            "bar"
    )
)
private val foo: String = "foo""#);
}

/// Given a when-statement then the value might be placed at a separate line
#[test]
fn given_a_when_statement_then_the_value_might_be_placed_at_a_separate_line() {
    let code = r#"val foo = when (1) {
    1 ->
"1"
    else ->
"2"
}"#;
    let formattedcode = r#"val foo = when (1) {
    1 ->
        "1"
    else ->
        "2"
}"#;
    let t = lint(ID, r#"val foo = when (1) {
    1 ->
"1"
    else ->
"2"
}"#);
    t.assert_violations(&[
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
    ]);
    t.assert_formatted(r#"val foo = when (1) {
    1 ->
        "1"
    else ->
        "2"
}"#);
}

/// Given a when-statement then the value might be placed in a block which opened on same line as arrow
#[test]
fn given_a_when_statement_then_the_value_might_be_placed_in_a_block_which_opened_on_same_line() {
    let code = r#"val foo = when (1) {
    1 -> {
"1"
}
    else -> {
"2"
}
}"#;
    let formattedcode = r#"val foo = when (1) {
    1 -> {
        "1"
    }
    else -> {
        "2"
    }
}"#;
    let t = lint(ID, r#"val foo = when (1) {
    1 -> {
"1"
}
    else -> {
"2"
}
}"#);
    t.assert_violations(&[
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (6, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"val foo = when (1) {
    1 -> {
        "1"
    }
    else -> {
        "2"
    }
}"#);
}

/// Given a when-statement in a list of additions
#[test]
fn given_a_when_statement_in_a_list_of_additions() {
    let code = r#"val foo1 = 0 + 1 + when {
    else -> 2 + 3
} + 4
val foo2 = when {
    true -> 0 + 1 + when {
        else -> 2 + 3
    } + 4
    else -> -1
}"#;
    let t = lint(ID, r#"val foo1 = 0 + 1 + when {
    else -> 2 + 3
} + 4
val foo2 = when {
    true -> 0 + 1 + when {
        else -> 2 + 3
    } + 4
    else -> -1
}"#);
    t.assert_no_violations();
}

/// Issue 916 - Given a multiline statement, not wrapped inside a block, as value in when-statement starting on the same line as the arrow
#[test]
fn issue_916_given_a_multiline_statement_not_wrapped_inside_a_block_as_value_in_when_statemen() {
    let code = r#"val foo = when (1) {
    1 -> if (true) {
        2
    } else {
        3
    }
    2 -> 1.let {
        it + 1
    }.let {
        it + 1
    }
    else -> 0
}"#;
    let t = lint(ID, r#"val foo = when (1) {
    1 -> if (true) {
        2
    } else {
        3
    }
    2 -> 1.let {
        it + 1
    }.let {
        it + 1
    }
    else -> 0
}"#);
    t.assert_no_violations();
}

/// Given if-else-statement for which branches are not wrapped in block
#[test]
fn given_if_else_statement_for_which_branches_are_not_wrapped_in_block() {
    let code = r#"fun foo() {
    if (true)
        1
    else
        2
}"#;
    let t = lint(ID, r#"fun foo() {
    if (true)
        1
    else
        2
}"#);
    t.assert_no_violations();
}

/// Given a property assignment with if-else-expression for which branches are not wrapped in block
#[test]
fn given_a_property_assignment_with_if_else_expression_for_which_branches_are_not_wrapped_in() {
    let code = r#"val foo = if (true)
    1
else
    2"#;
    let t = lint(ID, r#"val foo = if (true)
    1
else
    2"#);
    t.assert_no_violations();
}

/// Given non-ktlint_official code style and if-else-statement for which branches are wrapped between parenthesis
#[test]
fn given_non_ktlint_official_code_style_and_if_else_statement_for_which_branches_are_wrapped() {
    let code = r#"val foo = if (true) (
    1 + 2
    ) else ( // IDEA quirk
    3 + 4
    ) // IDEA quirk"#;
    let t = lint(ID, r#"val foo = if (true) (
    1 + 2
    ) else ( // IDEA quirk
    3 + 4
    ) // IDEA quirk"#).code_style("intellij_idea");
    t.assert_no_violations();
}

/// Given a while statement for which the body is not wrapped in a block
#[test]
fn given_a_while_statement_for_which_the_body_is_not_wrapped_in_a_block() {
    let code = r#"fun foo() {
    while (true)
        println()
}"#;
    let t = lint(ID, r#"fun foo() {
    while (true)
        println()
}"#);
    t.assert_no_violations();
}

/// Given some dot qualified expressions
#[test]
fn given_some_dot_qualified_expressions() {
    let code = r#"val foo1 =
nullableList
.find { !it.empty() }
?.map { x + 2 }
?.filter { true }
val foo2 =
listOf(listOf(1, 2, 3))
.map {
it
.map { it + 1 }
.filter { it > 3 }
}
.reduce { acc, curr -> acc + curr }
.toString()
val foo3 = 1"#;
    let formattedcode = r#"val foo1 =
    nullableList
        .find { !it.empty() }
        ?.map { x + 2 }
        ?.filter { true }
val foo2 =
    listOf(listOf(1, 2, 3))
        .map {
            it
                .map { it + 1 }
                .filter { it > 3 }
        }
        .reduce { acc, curr -> acc + curr }
        .toString()
val foo3 = 1"#;
    let t = lint(ID, r#"val foo1 =
nullableList
.find { !it.empty() }
?.map { x + 2 }
?.filter { true }
val foo2 =
listOf(listOf(1, 2, 3))
.map {
it
.map { it + 1 }
.filter { it > 3 }
}
.reduce { acc, curr -> acc + curr }
.toString()
val foo3 = 1"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 8)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 4)"),
        (8, 1, "Unexpected indentation (0) (should be 8)"),
        (9, 1, "Unexpected indentation (0) (should be 12)"),
        (10, 1, "Unexpected indentation (0) (should be 16)"),
        (11, 1, "Unexpected indentation (0) (should be 16)"),
        (12, 1, "Unexpected indentation (0) (should be 8)"),
        (13, 1, "Unexpected indentation (0) (should be 8)"),
        (14, 1, "Unexpected indentation (0) (should be 8)"),
    ]);
    t.assert_formatted(r#"val foo1 =
    nullableList
        .find { !it.empty() }
        ?.map { x + 2 }
        ?.filter { true }
val foo2 =
    listOf(listOf(1, 2, 3))
        .map {
            it
                .map { it + 1 }
                .filter { it > 3 }
        }
        .reduce { acc, curr -> acc + curr }
        .toString()
val foo3 = 1"#);
}

/// Given an elvis operator with an incorrect indented dot qualified expression
#[test]
fn given_an_elvis_operator_with_an_incorrect_indented_dot_qualified_expression() {
    let code = r#"fun bar1(): Int? = null
fun bar2(): List<Int> = emptyList()
fun foo(): Int? = bar1()
    ?: bar2().firstOrNull()
    .also {
        println("bar2")
    }"#;
    let formattedcode = r#"fun bar1(): Int? = null
fun bar2(): List<Int> = emptyList()
fun foo(): Int? = bar1()
    ?: bar2().firstOrNull()
        .also {
            println("bar2")
        }"#;
    let t = lint(ID, r#"fun bar1(): Int? = null
fun bar2(): List<Int> = emptyList()
fun foo(): Int? = bar1()
    ?: bar2().firstOrNull()
    .also {
        println("bar2")
    }"#);
    t.assert_violations(&[
        (5, 1, "Unexpected indentation (4) (should be 8)"),
        (6, 1, "Unexpected indentation (8) (should be 12)"),
        (7, 1, "Unexpected indentation (4) (should be 8)"),
    ]);
    t.assert_formatted(r#"fun bar1(): Int? = null
fun bar2(): List<Int> = emptyList()
fun foo(): Int? = bar1()
    ?: bar2().firstOrNull()
        .also {
            println("bar2")
        }"#);
}

/// Given an elvis operator after a dot qualified expression
#[test]
fn given_an_elvis_operator_after_a_dot_qualified_expression() {
    let code = r#"fun bar1(): Int? = null
fun bar2(): List<Int> = emptyList()
fun foo(): Int? =
    bar1().also {
        println("bar1")
    }
    ?: bar2().also {
        println("bar2")
    }"#;
    let formattedcode = r#"fun bar1(): Int? = null
fun bar2(): List<Int> = emptyList()
fun foo(): Int? =
    bar1().also {
        println("bar1")
    }
        ?: bar2().also {
            println("bar2")
        }"#;
    let t = lint(ID, r#"fun bar1(): Int? = null
fun bar2(): List<Int> = emptyList()
fun foo(): Int? =
    bar1().also {
        println("bar1")
    }
    ?: bar2().also {
        println("bar2")
    }"#);
    t.assert_violations(&[
        (7, 1, "Unexpected indentation (4) (should be 8)"),
        (8, 1, "Unexpected indentation (8) (should be 12)"),
        (9, 1, "Unexpected indentation (4) (should be 8)"),
    ]);
    t.assert_formatted(r#"fun bar1(): Int? = null
fun bar2(): List<Int> = emptyList()
fun foo(): Int? =
    bar1().also {
        println("bar1")
    }
        ?: bar2().also {
            println("bar2")
        }"#);
}

/// Given a multiline string containing a string-template as parameter value but then wrap the value to a start and end on separate lines
#[test]
#[ignore = "known failure: port incomplete"]
fn given_a_multiline_string_containing_a_string_template_as_parameter_value_but_then_wrap_the() {
    let code = r#"fun foo() {
    println("${
    true
    }")
}"#;
    let formattedcode = r#"fun foo() {
    println(
        "${
            true
        }"
    )
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, r#"fun foo() {
    println("${
    true
    }")
}"#);
    t.assert_violations(&[(3, 1, "Unexpected indentation (4) (should be 8)")]);
    t.assert_formatted(r#"fun foo() {
    println(
        "${
            true
        }"
    )
}"#);
}

/// Given a multiline raw string literal then wrap and indent conditionally
#[test]
fn given_a_multiline_raw_string_literal_then_wrap_and_indent_conditionally() {
    let code = r#"fun foo() {
    println(
    """
    """ // Indent of this line will not be fixed
    )
    println(
    """
    """.trimIndent()
    )
    println(
    """
    """.trimMargin()
    )
}"#;
    let formattedcode = r#"fun foo() {
    println(
        """
    """ // Indent of this line will not be fixed
    )
    println(
        """
        """.trimIndent()
    )
    println(
        """
        """.trimMargin()
    )
}"#;
    let t = lint(ID, r#"fun foo() {
    println(
    """
    """ // Indent of this line will not be fixed
    )
    println(
    """
    """.trimIndent()
    )
    println(
    """
    """.trimMargin()
    )
}"#);
    t.assert_violations(&[
        (3, 1, "Unexpected indentation (4) (should be 8)"),
        (7, 1, "Unexpected indentation (4) (should be 8)"),
        (8, 1, "Unexpected indent of multiline string closing quotes"),
        (11, 1, "Unexpected indentation (4) (should be 8)"),
        (12, 1, "Unexpected indent of multiline string closing quotes"),
    ]);
    t.assert_formatted(r#"fun foo() {
    println(
        """
    """ // Indent of this line will not be fixed
    )
    println(
        """
        """.trimIndent()
    )
    println(
        """
        """.trimMargin()
    )
}"#);
}

/// Given some multiline raw string literal contain multiline string templates
#[test]
fn given_some_multiline_raw_string_literal_contain_multiline_string_templates() {
    let code = r#"fun foo1() {
    foo2(
    """${
true
    }
    text
_${
true
    }""".trimIndent(),
    """text"""
    )
}"#;
    let formattedcode = r#"fun foo1() {
    foo2(
        """${
            true
        }
    text
_${
            true
        }""".trimIndent(),
        """text"""
    )
}"#;
    let t = lint(ID, r#"fun foo1() {
    foo2(
    """${
true
    }
    text
_${
true
    }""".trimIndent(),
    """text"""
    )
}"#);
    t.assert_violations(&[
        (3, 1, "Unexpected indentation (4) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 12)"),
        (5, 1, "Unexpected indentation (4) (should be 8)"),
        (8, 1, "Unexpected indentation (0) (should be 12)"),
        (9, 1, "Unexpected indentation (4) (should be 8)"),
        (10, 1, "Unexpected indentation (4) (should be 8)"),
    ]);
    t.assert_formatted(r#"fun foo1() {
    foo2(
        """${
            true
        }
    text
_${
            true
        }""".trimIndent(),
        """text"""
    )
}"#);
}

/// Given a type alias of a lambda
#[test]
fn given_a_type_alias_of_a_lambda() {
    let code = r#"typealias F = (
v: String
) -> Unit"#;
    let formattedcode = r#"typealias F = (
    v: String
) -> Unit"#;
    let t = lint(ID, r#"typealias F = (
v: String
) -> Unit"#);
    t.assert_violations(&[(2, 1, "Unexpected indentation (0) (should be 4)")]);
    t.assert_formatted(r#"typealias F = (
    v: String
) -> Unit"#);
}

/// Given some call to a function with a lambda as parameter
#[test]
fn given_some_call_to_a_function_with_a_lambda_as_parameter() {
    let code = r#"fun main() {
f({ v ->
d(
1
)
})
f({ v ->
x
.f()
})
}"#;
    let formattedcode = r#"fun main() {
    f({ v ->
        d(
            1
        )
    })
    f({ v ->
        x
            .f()
    })
}"#;
    let t = lint(ID, r#"fun main() {
f({ v ->
d(
1
)
})
f({ v ->
x
.f()
})
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 12)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 4)"),
        (7, 1, "Unexpected indentation (0) (should be 4)"),
        (8, 1, "Unexpected indentation (0) (should be 8)"),
        (9, 1, "Unexpected indentation (0) (should be 12)"),
        (10, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"fun main() {
    f({ v ->
        d(
            1
        )
    })
    f({ v ->
        x
            .f()
    })
}"#);
}

/// Given a when statement with multiple values in the clause then those can be separated to distinct lines 
#[test]
fn given_a_when_statement_with_multiple_values_in_the_clause_then_those_can_be_separated_to_d() {
    let code = r#"val foo =
    when {
        1, 2 -> "a"
        3,
        4 -> "b"
        5,
        6 ->
            "c"
    }"#;
    let t = lint(ID, r#"val foo =
    when {
        1, 2 -> "a"
        3,
        4 -> "b"
        5,
        6 ->
            "c"
    }"#);
    t.assert_no_violations();
}

/// Given a when-statement with an EOL comment before or in the value list
#[test]
fn given_a_when_statement_with_an_eol_comment_before_or_in_the_value_list() {
    let code = r#"fun foo() {
    when {
        // comment
        true -> {
        }
    }
    when {
        1, // first element
        2 // second element
        -> true
    }
}"#;
    let t = lint(ID, r#"fun foo() {
    when {
        // comment
        true -> {
        }
    }
    when {
        1, // first element
        2 // second element
        -> true
    }
}"#);
    t.assert_no_violations();
}

/// Given an incorrectly indented lambda block > Issue 2816 - Given ktlint_official code style
#[test]
fn given_an_incorrectly_indented_lambda_block_issue_2816_given_ktlint_official_code_style() {
    let code = r#"fun main() {
    foo.func {
        param1, param2 ->
            doSomething()
            doSomething2()
        }
}"#;
    let formattedcode = r#"fun main() {
    foo.func {
        param1, param2 ->
        doSomething()
        doSomething2()
    }
}"#;
    let t = lint(ID, r#"fun main() {
    foo.func {
        param1, param2 ->
            doSomething()
            doSomething2()
        }
}"#).code_style("ktlint_official");
    t.assert_violations(&[
        (4, 1, "Unexpected indentation (12) (should be 8)"),
        (5, 1, "Unexpected indentation (12) (should be 8)"),
        (6, 1, "Unexpected indentation (8) (should be 4)"),
    ]);
    t.assert_formatted(r#"fun main() {
    foo.func {
        param1, param2 ->
        doSomething()
        doSomething2()
    }
}"#);
}

/// Given an incorrectly indented lambda block > Given code style other than 'ktlint_official'
#[test]
fn given_an_incorrectly_indented_lambda_block_given_code_style_other_than_ktlint_official() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
        let code = r#"fun main() {
    foo.func {
        param1, param2 ->
            doSomething()
            doSomething2()
        }
}"#;
        let formattedcode = r#"fun main() {
    foo.func {
            param1, param2 ->
        doSomething()
        doSomething2()
    }
}"#;
        let t = lint(ID, r#"fun main() {
    foo.func {
        param1, param2 ->
            doSomething()
            doSomething2()
        }
}"#).code_style("android_studio");
        t.assert_violations(&[
        (3, 1, "Unexpected indentation (8) (should be 12)"),
        (4, 1, "Unexpected indentation (12) (should be 8)"),
        (5, 1, "Unexpected indentation (12) (should be 8)"),
        (6, 1, "Unexpected indentation (8) (should be 4)"),
    ]);
        t.assert_formatted(r#"fun main() {
    foo.func {
            param1, param2 ->
        doSomething()
        doSomething2()
    }
}"#);
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
        let code = r#"fun main() {
    foo.func {
        param1, param2 ->
            doSomething()
            doSomething2()
        }
}"#;
        let formattedcode = r#"fun main() {
    foo.func {
            param1, param2 ->
        doSomething()
        doSomething2()
    }
}"#;
        let t = lint(ID, r#"fun main() {
    foo.func {
        param1, param2 ->
            doSomething()
            doSomething2()
        }
}"#).code_style("intellij_idea");
        t.assert_violations(&[
        (3, 1, "Unexpected indentation (8) (should be 12)"),
        (4, 1, "Unexpected indentation (12) (should be 8)"),
        (5, 1, "Unexpected indentation (12) (should be 8)"),
        (6, 1, "Unexpected indentation (8) (should be 4)"),
    ]);
        t.assert_formatted(r#"fun main() {
    foo.func {
            param1, param2 ->
        doSomething()
        doSomething2()
    }
}"#);
    }
}

/// Given some EOL comment after assignment
#[test]
fn given_some_eol_comment_after_assignment() {
    let code = r#"val foo = // comment
    "foo""#;
    let t = lint(ID, r#"val foo = // comment
    "foo""#);
    t.assert_no_violations();
}

/// Given some parameter lists
#[test]
fn given_some_parameter_lists() {
    let code = r#"class C (val a: Int, val b: Int, val e: (
r: Int
) -> Unit, val c: Int, val d: Int) {
fun f(a: Int, b: Int, e: (
r: Int
) -> Unit, c: Int, d: Int) {}
}"#;
    let formattedcode = r#"class C (val a: Int, val b: Int, val e: (
    r: Int
) -> Unit, val c: Int, val d: Int) {
    fun f(a: Int, b: Int, e: (
        r: Int
    ) -> Unit, c: Int, d: Int) {}
}"#;
    let t = lint(ID, r#"class C (val a: Int, val b: Int, val e: (
r: Int
) -> Unit, val c: Int, val d: Int) {
fun f(a: Int, b: Int, e: (
r: Int
) -> Unit, c: Int, d: Int) {}
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (0) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"class C (val a: Int, val b: Int, val e: (
    r: Int
) -> Unit, val c: Int, val d: Int) {
    fun f(a: Int, b: Int, e: (
        r: Int
    ) -> Unit, c: Int, d: Int) {}
}"#);
}

/// Given a class declaration using the WHERE keyword
#[test]
fn given_a_class_declaration_using_the_where_keyword() {
    let code = r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
        A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider {
}"#;
    let formattedcode = r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
          A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider {
}"#;
    let t = lint(ID, r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
        A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider {
}"#);
    t.assert_violations(&[(6, 1, "Unexpected indentation (8) (should be 10)")]);
    t.assert_formatted(r#"class BiAdapter<C : RecyclerView.ViewHolder, V1 : C, V2 : C, out A1, out A2>(
    val adapter1: A1,
    val adapter2: A2
) : RecyclerView.Adapter<C>()
    where A1 : RecyclerView.Adapter<V1>, A1 : ComposableAdapter.ViewTypeProvider,
          A2 : RecyclerView.Adapter<V2>, A2 : ComposableAdapter.ViewTypeProvider {
}"#);
}

/// Issue 2175 - Given a function using the WHERE keyword > Issue 2175 - Given a function without return type but with WHERE
#[test]
fn issue_2175_given_a_function_using_the_where_keyword_issue_2175_given_a_function_without_re() {
    let code = r#"fun <TFeature, TValidated> applyToAllCloseFeaturesWithUiFlow(
    thisFeature: TFeature,
    allFeaturesOfThisKind: List<TFeature>,
    optionsToApply: TValidated,
// .. more parameters
) where TFeature : Clusterable,
    TFeature : SupportsExternalObjectCoordinates<out Options<out Options.Validated>, out Options.Validated, *>,
    TValidated : Options.Validated {
    // do something
}"#;
    let formattedcode = r#"fun <TFeature, TValidated> applyToAllCloseFeaturesWithUiFlow(
    thisFeature: TFeature,
    allFeaturesOfThisKind: List<TFeature>,
    optionsToApply: TValidated,
// .. more parameters
) where TFeature : Clusterable,
        TFeature : SupportsExternalObjectCoordinates<out Options<out Options.Validated>, out Options.Validated, *>,
        TValidated : Options.Validated {
    // do something
}"#;
    let t = lint(ID, r#"fun <TFeature, TValidated> applyToAllCloseFeaturesWithUiFlow(
    thisFeature: TFeature,
    allFeaturesOfThisKind: List<TFeature>,
    optionsToApply: TValidated,
// .. more parameters
) where TFeature : Clusterable,
    TFeature : SupportsExternalObjectCoordinates<out Options<out Options.Validated>, out Options.Validated, *>,
    TValidated : Options.Validated {
    // do something
}"#);
    t.assert_violations(&[
        (7, 1, "Unexpected indentation (4) (should be 8)"),
        (8, 1, "Unexpected indentation (4) (should be 8)"),
    ]);
    t.assert_formatted(r#"fun <TFeature, TValidated> applyToAllCloseFeaturesWithUiFlow(
    thisFeature: TFeature,
    allFeaturesOfThisKind: List<TFeature>,
    optionsToApply: TValidated,
// .. more parameters
) where TFeature : Clusterable,
        TFeature : SupportsExternalObjectCoordinates<out Options<out Options.Validated>, out Options.Validated, *>,
        TValidated : Options.Validated {
    // do something
}"#);
}

/// Issue 2175 - Given a function using the WHERE keyword > Issue 2175 - Given a function with return type and WHERE on separate lines
#[test]
fn issue_2175_given_a_function_using_the_where_keyword_issue_2175_given_a_function_with_retur() {
    let code = r#"fun <T> copyWhenGreater(list: List<T>, threshold: T): List<String>
    where T : CharSequence,
          T : Comparable<T> {
    return list.filter { it > threshold }.map { it.toString() }
}"#;
    let t = lint(ID, r#"fun <T> copyWhenGreater(list: List<T>, threshold: T): List<String>
    where T : CharSequence,
          T : Comparable<T> {
    return list.filter { it > threshold }.map { it.toString() }
}"#);
    t.assert_no_violations();
}

/// Issue 2175 - Given a function using the WHERE keyword > Issue 2175 - Given a function with return type and WHERE on same line
#[test]
fn issue_2175_given_a_function_using_the_where_keyword_issue_2175_given_a_function_with_retur_2() {
    let code = r#"fun <T> copyWhenGreater(
    list: List<T>, threshold: T
): List<String> where T : CharSequence,
                      T : Comparable<T> {
    return list.filter { it > threshold }.map { it.toString() }
}"#;
    let t = lint(ID, r#"fun <T> copyWhenGreater(
    list: List<T>, threshold: T
): List<String> where T : CharSequence,
                      T : Comparable<T> {
    return list.filter { it > threshold }.map { it.toString() }
}"#);
    t.assert_no_violations();
}

/// Given a parameter list in which parameters are prefixed with a comment block
#[test]
fn given_a_parameter_list_in_which_parameters_are_prefixed_with_a_comment_block() {
    let code = r#"fun main() {
    foo(
        /*param1=*/param1,
        /*param2=*/param2
    )

    foo(
        /*param1=*/ param1,
        /*param2=*/ param2
    )
}"#;
    let t = lint(ID, r#"fun main() {
    foo(
        /*param1=*/param1,
        /*param2=*/param2
    )

    foo(
        /*param1=*/ param1,
        /*param2=*/ param2
    )
}"#);
    t.assert_no_violations();
}

/// Given code with unexpected SPACE characters in the indentation
#[test]
fn given_code_with_unexpected_space_characters_in_the_indentation() {
    let code = r#"fun main() {
    return 0
  }"#;
    let formattedcode = r#"fun main() {
	return 0
}"#;
    let t = lint(ID, r#"fun main() {
    return 0
  }"#).rule_set_prop("indentStyle", "tab");
    t.assert_violations(&[
        (2, 1, "Unexpected space character(s)"),
        (2, 1, "Unexpected indentation (4) (should be 1)"),
        (3, 1, "Unexpected space character(s)"),
        (3, 1, "Unexpected indentation (2) (should be 0)"),
    ]);
    t.assert_formatted(r#"fun main() {
	return 0
}"#);
}

/// Given code with unexpected TAB characters in the indentation
#[test]
fn given_code_with_unexpected_tab_characters_in_the_indentation() {
    let code = r#"fun main() {
		return 0
	}"#;
    let formattedcode = r#"fun main() {
    return 0
}"#;
    let t = lint(ID, r#"fun main() {
		return 0
	}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected tab character(s)"),
        (2, 1, "Unexpected indentation (2) (should be 4)"),
        (3, 1, "Unexpected tab character(s)"),
        (3, 1, "Unexpected indentation (1) (should be 0)"),
    ]);
    t.assert_formatted(r#"fun main() {
    return 0
}"#);
}

/// Given code indented with TABS at the correct level while it should be indented with SPACES
#[test]
fn given_code_indented_with_tabs_at_the_correct_level_while_it_should_be_indented_with_spaces() {
    let code = r#"class Foo {
	fun doBar() {
		println("test")
	}
}"#;
    let formattedcode = r#"class Foo {
    fun doBar() {
        println("test")
    }
}"#;
    let t = lint(ID, r#"class Foo {
	fun doBar() {
		println("test")
	}
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected tab character(s)"),
        (2, 1, "Unexpected indentation (1) (should be 4)"),
        (3, 1, "Unexpected tab character(s)"),
        (3, 1, "Unexpected indentation (2) (should be 8)"),
        (4, 1, "Unexpected tab character(s)"),
        (4, 1, "Unexpected indentation (1) (should be 4)"),
    ]);
    t.assert_formatted(r#"class Foo {
    fun doBar() {
        println("test")
    }
}"#);
}

/// Given code which is correctly indented with TABS while a custom indent size of 2 SPACES should be used
#[test]
fn given_code_which_is_correctly_indented_with_tabs_while_a_custom_indent_size_of_2_spaces_sh() {
    let code = r#"class Foo {
	fun main() {
		return 0
	}
}"#;
    let formattedcode = r#"class Foo {
  fun main() {
    return 0
  }
}"#;
    let t = lint(ID, r#"class Foo {
	fun main() {
		return 0
	}
}"#).prop("indentSize", "2");
    t.assert_violations(&[
        (2, 1, "Unexpected tab character(s)"),
        (2, 1, "Unexpected indentation (1) (should be 2)"),
        (3, 1, "Unexpected tab character(s)"),
        (3, 1, "Unexpected indentation (2) (should be 4)"),
        (4, 1, "Unexpected tab character(s)"),
        (4, 1, "Unexpected indentation (1) (should be 2)"),
    ]);
    t.assert_formatted(r#"class Foo {
  fun main() {
    return 0
  }
}"#);
}

/// Given a function declaration with a new line after the equality sign then do no return any lint errors
#[test]
fn given_a_function_declaration_with_a_new_line_after_the_equality_sign_then_do_no_return_any() {
    let code = r#"private fun getImplementationVersion() =
    javaClass.`package`.implementationVersion
        ?: javaClass.getResourceAsStream("/META-INF/MANIFEST.MF")
            ?.let { stream ->
                Manifest(stream).mainAttributes.getValue("Implementation-Version")
            }"#;
    let t = lint(ID, r#"private fun getImplementationVersion() =
    javaClass.`package`.implementationVersion
        ?: javaClass.getResourceAsStream("/META-INF/MANIFEST.MF")
            ?.let { stream ->
                Manifest(stream).mainAttributes.getValue("Implementation-Version")
            }"#);
    t.assert_no_violations();
}

/// Given a lambda with incorrect indentation after lambda arrow
#[test]
fn given_a_lambda_with_incorrect_indentation_after_lambda_arrow() {
    let code = r#"fun bar() {
    Pair("val1", "val2")
        .let { (first, second) ->
                first + second
        }
}"#;
    let formattedcode = r#"fun bar() {
    Pair("val1", "val2")
        .let { (first, second) ->
            first + second
        }
}"#;
    let t = lint(ID, r#"fun bar() {
    Pair("val1", "val2")
        .let { (first, second) ->
                first + second
        }
}"#);
    t.assert_violations(&[(4, 1, "Unexpected indentation (16) (should be 12)")]);
    t.assert_formatted(r#"fun bar() {
    Pair("val1", "val2")
        .let { (first, second) ->
            first + second
        }
}"#);
}

/// Given a function declaration with the return type incorrectly indented at new line
#[test]
fn given_a_function_declaration_with_the_return_type_incorrectly_indented_at_new_line() {
    let code = r#"abstract fun doPerformSomeOperation(param: ALongParameter):
SomeLongInterface<ALongParameter.InnerClass, SomeOtherClass>"#;
    let formattedcode = r#"abstract fun doPerformSomeOperation(param: ALongParameter):
    SomeLongInterface<ALongParameter.InnerClass, SomeOtherClass>"#;
    let t = lint(ID, r#"abstract fun doPerformSomeOperation(param: ALongParameter):
SomeLongInterface<ALongParameter.InnerClass, SomeOtherClass>"#);
    t.assert_violations(&[(2, 1, "Unexpected indentation (0) (should be 4)")]);
    t.assert_formatted(r#"abstract fun doPerformSomeOperation(param: ALongParameter):
    SomeLongInterface<ALongParameter.InnerClass, SomeOtherClass>"#);
}

/// Given a variable declaration with type incorrectly indented on a new line > Given a code style other than ktlint_official
#[test]
fn given_a_variable_declaration_with_type_incorrectly_indented_on_a_new_line_given_a_code_sty() {
    let code = r#"val s:
        String = ""

fun process(
    fileName:
        String
): List<Output>"#;
    let formattedcode = r#"val s:
    String = ""

fun process(
    fileName:
    String
): List<Output>"#;
    let t = lint(ID, r#"val s:
        String = ""

fun process(
    fileName:
        String
): List<Output>"#).code_style("intellij_idea");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (8) (should be 4)"),
        (6, 1, "Unexpected indentation (8) (should be 4)"),
    ]);
    t.assert_formatted(r#"val s:
    String = ""

fun process(
    fileName:
    String
): List<Output>"#);
}

/// Given a variable declaration with type incorrectly indented on a new line > Given the code style ktlint_official
#[test]
fn given_a_variable_declaration_with_type_incorrectly_indented_on_a_new_line_given_the_code_s() {
    let code = r#"val s:
        String = ""

fun process(
    fileName:
        String
): List<Output>"#;
    let formattedcode = r#"val s:
    String = ""

fun process(
    fileName:
        String
): List<Output>"#;
    let t = lint(ID, r#"val s:
        String = ""

fun process(
    fileName:
        String
): List<Output>"#).code_style("ktlint_official");
    t.assert_violations(&[(2, 1, "Unexpected indentation (8) (should be 4)")]);
    t.assert_formatted(r#"val s:
    String = ""

fun process(
    fileName:
        String
): List<Output>"#);
}

/// Given some code with an EOL comment in a multiline parameter then do not return lint errors
#[test]
fn given_some_code_with_an_eol_comment_in_a_multiline_parameter_then_do_not_return_lint_error() {
    let code = r#"fun foo(param: Foo, other: String) {
    foo(
        param = param
            .copy(foo = ""), // A comment
        other = ""
    )
}"#;
    let t = lint(ID, r#"fun foo(param: Foo, other: String) {
    foo(
        param = param
            .copy(foo = ""), // A comment
        other = ""
    )
}"#);
    t.assert_no_violations();
}

/// Given a safe-called lambda then do not return lint errors
#[test]
fn given_a_safe_called_lambda_then_do_not_return_lint_errors() {
    let code = r#"val foo = bar
    ?.filter { number ->
        number == 0
    }?.map { evenNumber ->
        evenNumber * evenNumber
    }"#;
    let t = lint(ID, r#"val foo = bar
    ?.filter { number ->
        number == 0
    }?.map { evenNumber ->
        evenNumber * evenNumber
    }"#);
    t.assert_no_violations();
}

/// Given a statement (not wrapped in a block) after an if then do no return lint errors
#[test]
fn given_a_statement_not_wrapped_in_a_block_after_an_if_then_do_no_return_lint_errors() {
    let code = r#"fun test() {
    if (true)
        (1).toString()
    else
        2.toString()
}"#;
    let t = lint(ID, r#"fun test() {
    if (true)
        (1).toString()
    else
        2.toString()
}"#);
    t.assert_no_violations();
}

/// Issue 796 - Given an if-condition with multiline call expression which is indented properly then do no return lint errors
#[test]
fn issue_796_given_an_if_condition_with_multiline_call_expression_which_is_indented_properly() {
    let code = r#"private val gpsRegion =
    if (permissionHandler.isPermissionGranted(
            context, Manifest.permission.ACCESS_FINE_LOCATION
        )
    ) {
        // stuff
    }"#;
    let t = lint(ID, r#"private val gpsRegion =
    if (permissionHandler.isPermissionGranted(
            context, Manifest.permission.ACCESS_FINE_LOCATION
        )
    ) {
        // stuff
    }"#);
    t.assert_no_violations();
}

/// Given a raw string literals > Given a raw string literal with an indented string template
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn given_a_raw_string_literals_given_a_raw_string_literal_with_an_indented_string_template() {
    // TODO(port): template ${true}
    // | val code =
    // |                 """
    // |                 val foo =
    // |                     $MULTILINE_STRING_QUOTE
    // |                         ${true}
    // |                     $MULTILINE_STRING_QUOTE.trimIndent()
    // |                 """.trimIndent()
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code).hasNoLintViolations()
}

/// Given a raw string literals > Given a raw string literal as single line
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn given_a_raw_string_literals_given_a_raw_string_literal_as_single_line() {
    // TODO(port): template ${true}
    // | val code =
    // |                 """
    // |                 val foo = $MULTILINE_STRING_QUOTE${true}$MULTILINE_STRING_QUOTE.trimIndent()
    // |                 """.trimIndent()
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code).hasNoLintViolations()
}

/// Given a raw string literals > Given a empty raw string literal with closing and ending quotes on different lines
#[test]
fn given_a_raw_string_literals_given_a_empty_raw_string_literal_with_closing_and_ending_quote() {
    let code = r#"val foo1 =
    """
    """.trimIndent()
val foo2 =
    """

    """.trimIndent()
val foo3 =
"""

""".trimIndent()"#;
    let t = lint(ID, r#"val foo1 =
    """
    """.trimIndent()
val foo2 =
    """

    """.trimIndent()
val foo3 =
"""

""".trimIndent()"#);
    t.assert_no_violations();
}

/// Given a raw string literals > Given a raw string literal assignment to variable with opening quotes on same line as declaration
#[test]
fn given_a_raw_string_literals_given_a_raw_string_literal_assignment_to_variable_with_opening() {
    let code = r#"fun foo() {
    val bar = """
              line1
                  line2
              """.trimIndent()
}"#;
    let formattedcode = r#"fun foo() {
    val bar = """
              line1
                  line2
    """.trimIndent()
}"#;
    let t = lint(ID, r#"fun foo() {
    val bar = """
              line1
                  line2
              """.trimIndent()
}"#);
    t.assert_violations(&[(5, 1, "Unexpected indent of multiline string closing quotes")]);
    t.assert_formatted(r#"fun foo() {
    val bar = """
              line1
                  line2
    """.trimIndent()
}"#);
}

/// Given a raw string literals > Given a raw string literal containing quotation marks for which the closing quotes are not correctly indented
#[test]
fn given_a_raw_string_literals_given_a_raw_string_literal_containing_quotation_marks_for_whic() {
    let code = r#"fun foo() {
    println(
        """
        text ""

             text
             ""
    """.trimIndent()
    )
}"#;
    let formattedcode = r#"fun foo() {
    println(
        """
        text ""

             text
             ""
        """.trimIndent()
    )
}"#;
    let t = lint(ID, r#"fun foo() {
    println(
        """
        text ""

             text
             ""
    """.trimIndent()
    )
}"#);
    t.assert_violations(&[(8, 1, "Unexpected indent of multiline string closing quotes")]);
    t.assert_formatted(r#"fun foo() {
    println(
        """
        text ""

             text
             ""
        """.trimIndent()
    )
}"#);
}

/// Given a raw string literals > Given a multiline raw string literal as function call parameter but not starting and ending on a separate line
#[test]
#[ignore = "known failure: port incomplete"]
fn given_a_raw_string_literals_given_a_multiline_raw_string_literal_as_function_call_paramete() {
    let code = r#"fun foo() {
println("""
    text

        text
""".trimIndent().toByteArray())
}"#;
    let formattedcode = r#"fun foo() {
    println(
        """
    text

        text
        """.trimIndent().toByteArray()
    )
}"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, r#"fun foo() {
println("""
    text

        text
""".trimIndent().toByteArray())
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (6, 1, "Unexpected indent of multiline string closing quotes"),
    ]);
    t.assert_formatted(r#"fun foo() {
    println(
        """
    text

        text
        """.trimIndent().toByteArray()
    )
}"#);
}

/// Given a raw string literals > Given a multiline raw string literal in which the opening quotes are followed with some text on the same line
#[test]
#[ignore = "known failure: port incomplete"]
fn given_a_raw_string_literals_given_a_multiline_raw_string_literal_in_which_the_opening_quot() {
    let code = r#"val foo1 = """Text
    More text
   """
val foo2 = """Text
""""#;
    let formattedcode = r#"val foo1 = """
Text
    More text
    """
val foo2 = """
    Text
    """"#;
    let t = lint(ID, r#"val foo1 = """Text
    More text
   """
val foo2 = """Text
""""#);
    t.assert_violations(&[
        (3, 3, "Unexpected indent of multiline string closing quotes"),
        (5, 1, "Unexpected indent of multiline string closing quotes"),
    ]);
    t.assert_formatted(r#"val foo1 = """
Text
    More text
    """
val foo2 = """
    Text
    """"#);
}

/// Given a raw string literals > Given some class variables having a raw string literal been assigned as value
#[test]
fn given_a_raw_string_literals_given_some_class_variables_having_a_raw_string_literal_been_as() {
    let code = r#"class Foo {
    val foo1 = """
        {
        }
    """.trimIndent()
    val foo2 =
    """
        {
        }
    """.trimIndent()
    val foo3 = // comment
    """
    {
    }
    """.trimIndent()
}"#;
    let formattedcode = r#"class Foo {
    val foo1 = """
        {
        }
    """.trimIndent()
    val foo2 =
        """
        {
        }
        """.trimIndent()
    val foo3 = // comment
        """
    {
    }
        """.trimIndent()
}"#;
    let t = lint(ID, r#"class Foo {
    val foo1 = """
        {
        }
    """.trimIndent()
    val foo2 =
    """
        {
        }
    """.trimIndent()
    val foo3 = // comment
    """
    {
    }
    """.trimIndent()
}"#);
    t.assert_violations(&[
        (7, 1, "Unexpected indentation (4) (should be 8)"),
        (10, 1, "Unexpected indent of multiline string closing quotes"),
        (12, 1, "Unexpected indentation (4) (should be 8)"),
        (15, 1, "Unexpected indent of multiline string closing quotes"),
    ]);
    t.assert_formatted(r#"class Foo {
    val foo1 = """
        {
        }
    """.trimIndent()
    val foo2 =
        """
        {
        }
        """.trimIndent()
    val foo3 = // comment
        """
    {
    }
        """.trimIndent()
}"#);
}

/// Given a raw string literals > format raw string literal containing a template string as the first non blank element on the line
#[test]
fn given_a_raw_string_literals_format_raw_string_literal_containing_a_template_string_as_the() {
    let code = r#"fun foo() {
    println(
        """
        ${true}

            ${true}
    """.trimIndent()
    )
    println(
"""
${true}

    ${true}
""".trimIndent()
    )
}"#;
    let formattedcode = r#"fun foo() {
    println(
        """
        ${true}

            ${true}
        """.trimIndent()
    )
    println(
"""
${true}

    ${true}
""".trimIndent()
    )
}"#;
    let t = lint(ID, r#"fun foo() {
    println(
        """
        ${true}

            ${true}
    """.trimIndent()
    )
    println(
"""
${true}

    ${true}
""".trimIndent()
    )
}"#);
    t.assert_violations(&[(7, 1, "Unexpected indent of multiline string closing quotes")]);
    t.assert_formatted(r#"fun foo() {
    println(
        """
        ${true}

            ${true}
        """.trimIndent()
    )
    println(
"""
${true}

    ${true}
""".trimIndent()
    )
}"#);
}

/// Given a raw string literals > Issue 575 - Given a raw string literal which is properly indented but does contain tabs after the margin then do not return lint errors
#[test]
fn given_a_raw_string_literals_issue_575_given_a_raw_string_literal_which_is_properly_indente() {
    let code = r#"val str =
    """
    	Tab at the beginning of this line but after the indentation margin
    Tab	in the middle of this string
    Tab at the end of this line.	
    """.trimIndent()"#;
    let t = lint(ID, r#"val str =
    """
    	Tab at the beginning of this line but after the indentation margin
    Tab	in the middle of this string
    Tab at the end of this line.	
    """.trimIndent()"#);
    t.assert_no_violations();
}

/// Given a raw string literals > Given a raw string literal with mixed indentation characters, can not be autocorrected
#[test]
fn given_a_raw_string_literals_given_a_raw_string_literal_with_mixed_indentation_characters_c() {
    let code = r#"val foo = """
      line1
	line2
    """.trimIndent()"#;
    let t = lint(ID, r#"val foo = """
      line1
	line2
    """.trimIndent()"#);
    t.assert_violations(&[(1, 11, "Indentation of multiline string should not contain both tab(s) and space(s)")]);
}

/// Given a raw string literals > Give a raw string literal at start of line
#[test]
fn given_a_raw_string_literals_give_a_raw_string_literal_at_start_of_line() {
    let code = r#"fun foo() =
"""
some text
""""#;
    let t = lint(ID, r#"fun foo() =
"""
some text
""""#);
    t.assert_no_violations();
}

/// Given an if-condition with line break and multiline call expression which is indented properly then do not return lint errors
#[test]
fn given_an_if_condition_with_line_break_and_multiline_call_expression_which_is_indented_prop() {
    let code = r#"// https://github.com/pinterest/ktlint/issues/871
fun function(param1: Int, param2: Int, param3: Int?): Boolean {
    return if (
        listOf(
            param1,
            param2,
            param3
        ).none { it != null }
    ) {
        true
    } else {
        false
    }
}

// https://github.com/pinterest/ktlint/issues/900
enum class Letter(val value: String) {
    A("a"),
    B("b");
}
fun broken(key: String): Letter {
    for (letter in Letter.values()) {
        if (
            letter.value
                .equals(
                    key,
                    ignoreCase = true
                )
        ) {
            return letter
        }
    }
    return Letter.B
}"#;
    let t = lint(ID, r#"// https://github.com/pinterest/ktlint/issues/871
fun function(param1: Int, param2: Int, param3: Int?): Boolean {
    return if (
        listOf(
            param1,
            param2,
            param3
        ).none { it != null }
    ) {
        true
    } else {
        false
    }
}

// https://github.com/pinterest/ktlint/issues/900
enum class Letter(val value: String) {
    A("a"),
    B("b");
}
fun broken(key: String): Letter {
    for (letter in Letter.values()) {
        if (
            letter.value
                .equals(
                    key,
                    ignoreCase = true
                )
        ) {
            return letter
        }
    }
    return Letter.B
}"#);
    t.assert_no_violations();
}

/// Given a property delegate > Property delegate is indented properly 1
#[test]
fn given_a_property_delegate_property_delegate_is_indented_properly_1() {
    let code = r#"val i: Int
    by lazy { 1 }

val j = 0"#;
    let t = lint(ID, r#"val i: Int
    by lazy { 1 }

val j = 0"#);
    t.assert_no_violations();
}

/// Given a property delegate > Property delegate is indented properly 2
#[test]
fn given_a_property_delegate_property_delegate_is_indented_properly_2() {
    let code = r#"val i: Int
    by lazy {
        "".let {
            println(it)
        }
        1
    }

val j = 0"#;
    let t = lint(ID, r#"val i: Int
    by lazy {
        "".let {
            println(it)
        }
        1
    }

val j = 0"#);
    t.assert_no_violations();
}

/// Given a property delegate > Property delegate is indented properly 3
#[test]
fn given_a_property_delegate_property_delegate_is_indented_properly_3() {
    let code = r#"val i: Int by lazy {
    "".let {
        println(it)
    }
    1
}

val j = 0"#;
    let t = lint(ID, r#"val i: Int by lazy {
    "".let {
        println(it)
    }
    1
}

val j = 0"#);
    t.assert_no_violations();
}

/// Given a property delegate > Property delegate is indented properly 4
#[test]
fn given_a_property_delegate_property_delegate_is_indented_properly_4() {
    let code = r#"fun lazyList() = lazy { mutableListOf<String>() }

class Test {
    val list: List<String>
        by lazyList()

    val aVar = 0
}"#;
    let t = lint(ID, r#"fun lazyList() = lazy { mutableListOf<String>() }

class Test {
    val list: List<String>
        by lazyList()

    val aVar = 0
}"#);
    t.assert_no_violations();
}

/// Given a property delegate > Property delegate is indented properly 5
#[test]
fn given_a_property_delegate_property_delegate_is_indented_properly_5() {
    let code = r#"fun lazyList(a: Int, b: Int) = lazy { mutableListOf<String>() }

class Test {
    val list: List<String>
        by lazyList(
            1,
            2
        )

    val aVar = 0
}"#;
    let t = lint(ID, r#"fun lazyList(a: Int, b: Int) = lazy { mutableListOf<String>() }

class Test {
    val list: List<String>
        by lazyList(
            1,
            2
        )

    val aVar = 0
}"#);
    t.assert_no_violations();
}

/// Given a property delegate > Issue 1340 - Given a dot-qualified-expression as delegated property value
#[test]
fn given_a_property_delegate_issue_1340_given_a_dot_qualified_expression_as_delegated_propert() {
    let code = r#"class Foo {
    private val foo
        by option("--myOption")
                .int()
                    .default(1)
}"#;
    let formattedcode = r#"class Foo {
    private val foo
        by option("--myOption")
            .int()
            .default(1)
}"#;
    let t = lint(ID, r#"class Foo {
    private val foo
        by option("--myOption")
                .int()
                    .default(1)
}"#);
    t.assert_violations(&[
        (4, 1, "Unexpected indentation (16) (should be 12)"),
        (5, 1, "Unexpected indentation (20) (should be 12)"),
    ]);
    t.assert_formatted(r#"class Foo {
    private val foo
        by option("--myOption")
            .int()
            .default(1)
}"#);
}

/// Given a property delegate > Issue 1510 - Given a dot-qualified-expression as delegated property value starting on same line as previous code sibling
#[test]
fn given_a_property_delegate_issue_1510_given_a_dot_qualified_expression_as_delegated_propert() {
    let code = r#"val locale: Locale by option
    .default()"#;
    let t = lint(ID, r#"val locale: Locale by option
    .default()"#);
    t.assert_no_violations();
}

/// Given a property delegate > Issue 1340 - Given a dot-qualified-expression wrapped in a block as delegated property value
#[test]
fn given_a_property_delegate_issue_1340_given_a_dot_qualified_expression_wrapped_in_a_block_a() {
    let code = r#"class MyCliktCommand : CliktCommand() {
    private val myOption
        by {
            option("--myOption")
                .int()
                .default(1)
        }
}"#;
    let t = lint(ID, r#"class MyCliktCommand : CliktCommand() {
    private val myOption
        by {
            option("--myOption")
                .int()
                .default(1)
        }
}"#);
    t.assert_no_violations();
}

/// Issue 1210 - lint delegated properties with a lambda argument
#[test]
fn issue_1210_lint_delegated_properties_with_a_lambda_argument() {
    let code = r#"import kotlin.properties.Delegates

class Test {
    private var test
        by Delegates.vetoable("") { _, old, new ->
            true
        }
}"#;
    let t = lint(ID, r#"import kotlin.properties.Delegates

class Test {
    private var test
        by Delegates.vetoable("") { _, old, new ->
            true
        }
}"#);
    t.assert_no_violations();
}

/// Given some delegation construction > Delegation 1
#[test]
fn given_some_delegation_construction_delegation_1() {
    let code = r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test1 : Foo by Bar(
    a = 1,
    b = 2,
    c = 3
)"#;
    let t = lint(ID, r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test1 : Foo by Bar(
    a = 1,
    b = 2,
    c = 3
)"#);
    t.assert_no_violations();
}

/// Given some delegation construction > Delegation 2
#[test]
fn given_some_delegation_construction_delegation_2() {
    let code = r#"class Test2 : Foo
by Bar(
    a = 1,
    b = 2,
    c = 3
)"#;
    let t = lint(ID, r#"class Test2 : Foo
by Bar(
    a = 1,
    b = 2,
    c = 3
)"#);
    t.assert_no_violations();
}

/// Given some delegation construction > Delegation 3
#[test]
fn given_some_delegation_construction_delegation_3() {
    let code = r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test3 :
    Foo by Bar(
        a = 1,
        b = 2,
        c = 3
    )"#;
    let t = lint(ID, r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test3 :
    Foo by Bar(
        a = 1,
        b = 2,
        c = 3
    )"#);
    t.assert_no_violations();
}

/// Given some delegation construction > Delegation 4
#[test]
fn given_some_delegation_construction_delegation_4() {
    let code = r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test4 :
    Foo
    by Bar(
        a = 1,
        b = 2,
        c = 3
    )"#;
    let t = lint(ID, r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test4 :
    Foo
    by Bar(
        a = 1,
        b = 2,
        c = 3
    )"#);
    t.assert_no_violations();
}

/// Given some delegation construction > Delegation 5
#[test]
fn given_some_delegation_construction_delegation_5() {
    let code = r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test5 {
    companion object : Foo by Bar(
        a = 1,
        b = 2,
        c = 3
    )
}"#;
    let t = lint(ID, r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test5 {
    companion object : Foo by Bar(
        a = 1,
        b = 2,
        c = 3
    )
}"#);
    t.assert_no_violations();
}

/// Given some delegation construction > Delegation 6
#[test]
fn given_some_delegation_construction_delegation_6() {
    let code = r#"data class Shortcut(val id: String, val url: String)

object Someclass : List<Shortcut> by listOf(
    Shortcut(
        id = "1",
        url = "url"
    ),
    Shortcut(
        id = "2",
        url = "asd"
    ),
    Shortcut(
        id = "3",
        url = "TV"
    )
)"#;
    let t = lint(ID, r#"data class Shortcut(val id: String, val url: String)

object Someclass : List<Shortcut> by listOf(
    Shortcut(
        id = "1",
        url = "url"
    ),
    Shortcut(
        id = "2",
        url = "asd"
    ),
    Shortcut(
        id = "3",
        url = "TV"
    )
)"#);
    t.assert_no_violations();
}

/// Given a named argument
#[test]
fn given_a_named_argument() {
    let code = r#"data class D(val a: Int, val b: Int, val c: Int)

fun test() {
    val d = D(
        a = 1,
        b =
        2,
        c = 3
    )
}"#;
    let t = lint(ID, r#"data class D(val a: Int, val b: Int, val c: Int)

fun test() {
    val d = D(
        a = 1,
        b =
        2,
        c = 3
    )
}"#);
    t.assert_no_violations();
}

/// Given a default parameter
#[test]
fn given_a_default_parameter() {
    let code = r#"data class D(
    val a: Int = 1,
    val b: Int =
        2,
    val c: Int = 3
)"#;
    let t = lint(ID, r#"data class D(
    val a: Int = 1,
    val b: Int =
        2,
    val c: Int = 3
)"#);
    t.assert_no_violations();
}

/// Issue 959 - Given conditions with multi-line call expressions indented properly
#[test]
fn issue_959_given_conditions_with_multi_line_call_expressions_indented_properly() {
    let code = r#"fun test() {
    val result = true &&
        minOf(
            1, 2
        ) == 2
}"#;
    let t = lint(ID, r#"fun test() {
    val result = true &&
        minOf(
            1, 2
        ) == 2
}"#);
    t.assert_no_violations();
}

/// Issue 1003 - Given non-ktlint_official code style and multiple interfaces
#[test]
fn issue_1003_given_non_ktlint_official_code_style_and_multiple_interfaces() {
    let code = r#"abstract class Parent(a: Int, b: Int)

interface Parent2

class Child(
    a: Int,
    b: Int
) : Parent(
    a,
    b
),
    Parent2"#;
    let t = lint(ID, r#"abstract class Parent(a: Int, b: Int)

interface Parent2

class Child(
    a: Int,
    b: Int
) : Parent(
    a,
    b
),
    Parent2"#).code_style("intellij_idea");
    t.assert_no_violations();
}

/// Issue 918 - Given newline after type reference in functions
#[test]
fn issue_918_given_newline_after_type_reference_in_functions() {
    let code = r#"override fun actionProcessor():
    ObservableTransformer<in SomeVeryVeryLongNameOverHereAction, out SomeVeryVeryLongNameOverHereResult> =
    ObservableTransformer { actions ->
        // ...
    }

fun generateGooooooooooooooooogle():
    Gooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooogle {
    return Gooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooogle()
}"#;
    let t = lint(ID, r#"override fun actionProcessor():
    ObservableTransformer<in SomeVeryVeryLongNameOverHereAction, out SomeVeryVeryLongNameOverHereResult> =
    ObservableTransformer { actions ->
        // ...
    }

fun generateGooooooooooooooooogle():
    Gooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooogle {
    return Gooooooooooooooooooooooooooooooooooooooooooooooooooooooooooooogle()
}"#);
    t.assert_no_violations();
}

/// Issue 764 - Given value argument list with lambda
#[test]
fn issue_764_given_value_argument_list_with_lambda() {
    let code = r#"fun test(i: Int, f: (Int) -> Unit) {
    f(i)
}

fun main() {
    test(1, f = {
        println(it)
    })
}"#;
    let t = lint(ID, r#"fun test(i: Int, f: (Int) -> Unit) {
    f(i)
}

fun main() {
    test(1, f = {
        println(it)
    })
}"#);
    t.assert_no_violations();
}

/// Given value argument list with two lambdas
#[test]
fn given_value_argument_list_with_two_lambdas() {
    let code = r#"fun test(f: () -> Unit, g: () -> Unit) {
    f()
    g()
}

fun main() {
    test({
        println(1)
    }, {
        println(2)
    })
}"#;
    let t = lint(ID, r#"fun test(f: () -> Unit, g: () -> Unit) {
    f()
    g()
}

fun main() {
    test({
        println(1)
    }, {
        println(2)
    })
}"#);
    t.assert_no_violations();
}

/// Given a value argument list with anonymous function
#[test]
fn given_a_value_argument_list_with_anonymous_function() {
    let code = r#"fun test(i: Int, f: (Int) -> Unit) {
    f(i)
}

fun main() {
    test(1, fun(it: Int) {
        println(it)
    })
}"#;
    let t = lint(ID, r#"fun test(i: Int, f: (Int) -> Unit) {
    f(i)
}

fun main() {
    test(1, fun(it: Int) {
        println(it)
    })
}"#);
    t.assert_no_violations();
}

/// Given a value argument list with lambda in super type entry
#[test]
fn given_a_value_argument_list_with_lambda_in_super_type_entry() {
    let code = r#"class A : B({
    1
}) {
    val a = 1
}

open class B(f: () -> Int)"#;
    let t = lint(ID, r#"class A : B({
    1
}) {
    val a = 1
}

open class B(f: () -> Int)"#);
    t.assert_no_violations();
}

/// Issue 1202 - lint lambda argument and call chain
#[test]
fn issue_1202_lint_lambda_argument_and_call_chain() {
    let code = r#"class Foo {
    fun bar() {
        val foo = bar.associateBy({ item -> item.toString() }, ::someFunction).toMap()
    }
}"#;
    let t = lint(ID, r#"class Foo {
    fun bar() {
        val foo = bar.associateBy({ item -> item.toString() }, ::someFunction).toMap()
    }
}"#);
    t.assert_no_violations();
}

/// Issue 1165 - lint multiline expression with elvis operator in assignment
#[test]
fn issue_1165_lint_multiline_expression_with_elvis_operator_in_assignment() {
    let code = r#"fun test() {
    val a: String = ""

    val someTest: Int?

    someTest =
        a
            .toIntOrNull()
            ?: 1
}"#;
    let t = lint(ID, r#"fun test() {
    val a: String = ""

    val someTest: Int?

    someTest =
        a
            .toIntOrNull()
            ?: 1
}"#);
    t.assert_no_violations();
}

/// Given some kdoc and SPACE indent style
#[test]
fn given_some_kdoc_and_space_indent_style() {
    let code = r#"/**
 * some function1
 */
fun someFunction1() {
    return Unit
}

class SomeClass {
    /**
     * some function2
     */
    fun someFunction2() {
        return Unit
    }
}"#;
    let t = lint(ID, r#"/**
 * some function1
 */
fun someFunction1() {
    return Unit
}

class SomeClass {
    /**
     * some function2
     */
    fun someFunction2() {
        return Unit
    }
}"#);
    t.assert_no_violations();
}

/// Given some kdoc and TAB indent style
#[test]
fn given_some_kdoc_and_tab_indent_style() {
    let code = r#"/**
 * some function1
 */
fun someFunction1() {
	return Unit
}

class SomeClass {
	/**
	 * some function2
	 */
	fun someFunction2() {
		return Unit
	}
}"#;
    let t = lint(ID, r#"/**
 * some function1
 */
fun someFunction1() {
	return Unit
}

class SomeClass {
	/**
	 * some function2
	 */
	fun someFunction2() {
		return Unit
	}
}"#).rule_set_prop("indentStyle", "tab");
    t.assert_no_violations();
}

/// Issue 1222 - Given a class with a secondary constructor
#[test]
fn issue_1222_given_a_class_with_a_secondary_constructor() {
    let code = r#"class Issue1222 {
    constructor(context: Context, attrs: AttributeSet?, defStyleAttr: Int, defStyleRes: Int) :
            super(context, attrs, defStyleAttr, defStyleRes) {
        init(attrs, defStyleAttr, defStyleRes)
    }
}"#;
    let formattedcode = r#"class Issue1222 {
    constructor(context: Context, attrs: AttributeSet?, defStyleAttr: Int, defStyleRes: Int) :
        super(context, attrs, defStyleAttr, defStyleRes) {
        init(attrs, defStyleAttr, defStyleRes)
    }
}"#;
    let t = lint(ID, r#"class Issue1222 {
    constructor(context: Context, attrs: AttributeSet?, defStyleAttr: Int, defStyleRes: Int) :
            super(context, attrs, defStyleAttr, defStyleRes) {
        init(attrs, defStyleAttr, defStyleRes)
    }
}"#);
    t.assert_violations(&[(3, 1, "Unexpected indentation (12) (should be 8)")]);
    t.assert_formatted(r#"class Issue1222 {
    constructor(context: Context, attrs: AttributeSet?, defStyleAttr: Int, defStyleRes: Int) :
        super(context, attrs, defStyleAttr, defStyleRes) {
        init(attrs, defStyleAttr, defStyleRes)
    }
}"#);
}

/// Issue 1222 - Given a class constructor, parameter of super invocations are indented
#[test]
fn issue_1222_given_a_class_constructor_parameter_of_super_invocations_are_indented() {
    let code = r#"class Issue1222 {
    constructor(string1: String, string2: String2) :
        super(
        string1, string2
        ) {
        // do something
    }
}"#;
    let formattedcode = r#"class Issue1222 {
    constructor(string1: String, string2: String2) :
        super(
            string1, string2
        ) {
        // do something
    }
}"#;
    let t = lint(ID, r#"class Issue1222 {
    constructor(string1: String, string2: String2) :
        super(
        string1, string2
        ) {
        // do something
    }
}"#);
    t.assert_violations(&[(4, 1, "Unexpected indentation (8) (should be 12)")]);
    t.assert_formatted(r#"class Issue1222 {
    constructor(string1: String, string2: String2) :
        super(
            string1, string2
        ) {
        // do something
    }
}"#);
}

/// Given a function literal with comment before the parameter list
#[test]
fn given_a_function_literal_with_comment_before_the_parameter_list() {
    let code = r#"val foo1: (String) -> String = { // Some comment which should not be moved to the next line when formatting
        s: String
    ->
    // does something with string
}

val foo2: (String) -> String = {
        // Some comment which has to be indented with the parameter list
        s: String
    ->
    // does something with string
}

val foo3 = { // Some comment which should not be moved to the next line when formatting
        s: String,
    ->
    // does something with string
}

val foo4 = {
        // Some comment which has to be indented with the parameter list
        s: String,
    ->
    // does something with string
}"#;
    let formattedcode = r#"val foo1: (String) -> String = { // Some comment which should not be moved to the next line when formatting
    s: String
    ->
    // does something with string
}

val foo2: (String) -> String = {
    // Some comment which has to be indented with the parameter list
    s: String
    ->
    // does something with string
}

val foo3 = { // Some comment which should not be moved to the next line when formatting
    s: String,
    ->
    // does something with string
}

val foo4 = {
    // Some comment which has to be indented with the parameter list
    s: String,
    ->
    // does something with string
}"#;
    let t = lint(ID, r#"val foo1: (String) -> String = { // Some comment which should not be moved to the next line when formatting
        s: String
    ->
    // does something with string
}

val foo2: (String) -> String = {
        // Some comment which has to be indented with the parameter list
        s: String
    ->
    // does something with string
}

val foo3 = { // Some comment which should not be moved to the next line when formatting
        s: String,
    ->
    // does something with string
}

val foo4 = {
        // Some comment which has to be indented with the parameter list
        s: String,
    ->
    // does something with string
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (8) (should be 4)"),
        (8, 1, "Unexpected indentation (8) (should be 4)"),
        (9, 1, "Unexpected indentation (8) (should be 4)"),
        (15, 1, "Unexpected indentation (8) (should be 4)"),
        (21, 1, "Unexpected indentation (8) (should be 4)"),
        (22, 1, "Unexpected indentation (8) (should be 4)"),
    ]);
    t.assert_formatted(r#"val foo1: (String) -> String = { // Some comment which should not be moved to the next line when formatting
    s: String
    ->
    // does something with string
}

val foo2: (String) -> String = {
    // Some comment which has to be indented with the parameter list
    s: String
    ->
    // does something with string
}

val foo3 = { // Some comment which should not be moved to the next line when formatting
    s: String,
    ->
    // does something with string
}

val foo4 = {
    // Some comment which has to be indented with the parameter list
    s: String,
    ->
    // does something with string
}"#);
}

/// Issue 1247 - Given a function literal with single value parameter
#[test]
fn issue_1247_given_a_function_literal_with_single_value_parameter() {
    let code = r#"val foo1: (String) -> String = {
        s: String
    ->
    // does something with string
}

val foo2 = {
        // Trailing comma on last element is allowed and does not have effect
        s: String,
    ->
    // does something with string
}"#;
    let formattedcode = r#"val foo1: (String) -> String = {
    s: String
    ->
    // does something with string
}

val foo2 = {
    // Trailing comma on last element is allowed and does not have effect
    s: String,
    ->
    // does something with string
}"#;
    let t = lint(ID, r#"val foo1: (String) -> String = {
        s: String
    ->
    // does something with string
}

val foo2 = {
        // Trailing comma on last element is allowed and does not have effect
        s: String,
    ->
    // does something with string
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (8) (should be 4)"),
        (8, 1, "Unexpected indentation (8) (should be 4)"),
        (9, 1, "Unexpected indentation (8) (should be 4)"),
    ]);
    t.assert_formatted(r#"val foo1: (String) -> String = {
    s: String
    ->
    // does something with string
}

val foo2 = {
    // Trailing comma on last element is allowed and does not have effect
    s: String,
    ->
    // does something with string
}"#);
}

/// Issue 1247 - Formats function literal with multiple value parameters
#[test]
fn issue_1247_formats_function_literal_with_multiple_value_parameters() {
    let code = r#"val foo1: (String, String) -> String = {
        s1: String,
        s2: String
    ->
    // does something with strings
}

val foo2 = {
        s1: String,
        // Trailing comma on last element is allowed and does not have effect
        s2: String,
    ->
    // does something with strings
}"#;
    let formattedcode = r#"val foo1: (String, String) -> String = {
    s1: String,
    s2: String
    ->
    // does something with strings
}

val foo2 = {
    s1: String,
    // Trailing comma on last element is allowed and does not have effect
    s2: String,
    ->
    // does something with strings
}"#;
    let t = lint(ID, r#"val foo1: (String, String) -> String = {
        s1: String,
        s2: String
    ->
    // does something with strings
}

val foo2 = {
        s1: String,
        // Trailing comma on last element is allowed and does not have effect
        s2: String,
    ->
    // does something with strings
}"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (8) (should be 4)"),
        (3, 1, "Unexpected indentation (8) (should be 4)"),
        (9, 1, "Unexpected indentation (8) (should be 4)"),
        (10, 1, "Unexpected indentation (8) (should be 4)"),
        (11, 1, "Unexpected indentation (8) (should be 4)"),
    ]);
    t.assert_formatted(r#"val foo1: (String, String) -> String = {
    s1: String,
    s2: String
    ->
    // does something with strings
}

val foo2 = {
    s1: String,
    // Trailing comma on last element is allowed and does not have effect
    s2: String,
    ->
    // does something with strings
}"#);
}

/// Issue 1210 - Given a supertype delegate
#[test]
fn issue_1210_given_a_supertype_delegate() {
    let code = r#"object ApplicationComponentFactory : ApplicationComponent.Factory
by DaggerApplicationComponent.factory()"#;
    let t = lint(ID, r#"object ApplicationComponentFactory : ApplicationComponent.Factory
by DaggerApplicationComponent.factory()"#);
    t.assert_no_violations();
}

/// Issue 1210 - Given some statements after supertype delegated entry 2
#[test]
fn issue_1210_given_some_statements_after_supertype_delegated_entry_2() {
    let code = r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test4 :
    Foo
    by Bar(
        a = 1,
        b = 2,
        c = 3
    )

// The next line ensures that the fix regarding the expectedIndex due to alignment of "by" keyword in
// class above, is still in place. Without this fix, the expectedIndex would hold a negative value,
// resulting in the formatting to crash on the next line.
val bar = 1"#;
    let t = lint(ID, r#"interface Foo

class Bar(a: Int, b: Int, c: Int) : Foo

class Test4 :
    Foo
    by Bar(
        a = 1,
        b = 2,
        c = 3
    )

// The next line ensures that the fix regarding the expectedIndex due to alignment of "by" keyword in
// class above, is still in place. Without this fix, the expectedIndex would hold a negative value,
// resulting in the formatting to crash on the next line.
val bar = 1"#);
    t.assert_no_violations();
}

/// Issue 1330 - Given a function with a lambda parameter having a default value is allowed on a single line
#[test]
fn issue_1330_given_a_function_with_a_lambda_parameter_having_a_default_value_is_allowed_on_a() {
    let code = r#"fun func(lambdaArg: Unit.() -> Unit = {}, secondArg: Int) {
    println()
}
fun func(lambdaArg: Unit.(a: String) -> Unit = { it -> it.toUpperCaseAsciiOnly() }, secondArg: Int) {
    println()
}"#;
    let t = lint(ID, r#"fun func(lambdaArg: Unit.() -> Unit = {}, secondArg: Int) {
    println()
}
fun func(lambdaArg: Unit.(a: String) -> Unit = { it -> it.toUpperCaseAsciiOnly() }, secondArg: Int) {
    println()
}"#);
    t.assert_no_violations();
}

/// Given a function with multiple lambda parameters can be formatted differently
#[test]
fn given_a_function_with_multiple_lambda_parameters_can_be_formatted_differently() {
    let code = r#"// https://github.com/pinterest/ktlint/issues/764#issuecomment-646822853
val foo1 = println({
    bar()
}, {
    bar()
})
// Other formats which should be allowed as well
val foo2 = println(
    {
        bar()
    },
    { bar() }
)
val foo3 = println(
    // Some comment
    {
        bar()
    },
    // Some comment
    { bar() }
)
val foo4 = println(
    /* Some comment */
    {
        bar()
    },
    /* Some comment */
    { bar() }
)
val foo5 = println(
    { bar() },
    { bar() }
)
val foo6 = println(
    // Some comment
    { bar() },
    // Some comment
    { bar() }
)
val foo7 = println(
    /* Some comment */
    { bar() },
    /* Some comment */
    { bar() }
)
val foo8 = println(
    { bar() }, { bar() }
)
val foo9 = println({ bar() }, { bar()})"#;
    let t = lint(ID, r#"// https://github.com/pinterest/ktlint/issues/764#issuecomment-646822853
val foo1 = println({
    bar()
}, {
    bar()
})
// Other formats which should be allowed as well
val foo2 = println(
    {
        bar()
    },
    { bar() }
)
val foo3 = println(
    // Some comment
    {
        bar()
    },
    // Some comment
    { bar() }
)
val foo4 = println(
    /* Some comment */
    {
        bar()
    },
    /* Some comment */
    { bar() }
)
val foo5 = println(
    { bar() },
    { bar() }
)
val foo6 = println(
    // Some comment
    { bar() },
    // Some comment
    { bar() }
)
val foo7 = println(
    /* Some comment */
    { bar() },
    /* Some comment */
    { bar() }
)
val foo8 = println(
    { bar() }, { bar() }
)
val foo9 = println({ bar() }, { bar()})"#);
    t.assert_no_violations();
}

/// Binary expression
#[test]
fn binary_expression() {
    let code = r#"val x = "" +
    "" +
    f2(
        "" // IDEA quirk (ignored)
    )"#;
    let t = lint(ID, r#"val x = "" +
    "" +
    f2(
        "" // IDEA quirk (ignored)
    )"#);
    t.assert_no_violations();
}

/// Given a function with lambda parameters on multiple lines then align the parameters
#[test]
fn given_a_function_with_lambda_parameters_on_multiple_lines_then_align_the_parameters() {
    let code = r#"val fieldExample =
    LongNameClass { paramA,
            paramB,
            paramC ->
        ClassB(paramA, paramB, paramC)
    }"#;
    let formattedcode = r#"val fieldExample =
    LongNameClass { paramA,
                    paramB,
                    paramC ->
        ClassB(paramA, paramB, paramC)
    }"#;
    let t = lint(ID, r#"val fieldExample =
    LongNameClass { paramA,
            paramB,
            paramC ->
        ClassB(paramA, paramB, paramC)
    }"#);
    t.assert_violations(&[
        (3, 1, "Unexpected indentation (12) (should be 20)"),
        (4, 1, "Unexpected indentation (12) (should be 20)"),
    ]);
    t.assert_formatted(r#"val fieldExample =
    LongNameClass { paramA,
                    paramB,
                    paramC ->
        ClassB(paramA, paramB, paramC)
    }"#);
}

/// Issue1350 - Given a for-loop > Issue 1350 - Given a for-loop containing a newline before the declaration then do not indent it to keep it in sync with IntelliJ default formatting
#[test]
fn issue1350_given_a_for_loop_issue_1350_given_a_for_loop_containing_a_newline_before_the_dec() {
    let code = r#"fun foo() {
    for (
    item in listOf(
        "a",
        "b"
    )) {
        println(item)
    }
}"#;
    let t = lint(ID, r#"fun foo() {
    for (
    item in listOf(
        "a",
        "b"
    )) {
        println(item)
    }
}"#);
    t.assert_no_violations();
}

/// Issue1350 - Given a for-loop > Issue 1350 - Given a for-loop containing a newline before the 'in' operator then do not indent it to keep it in sync with IntelliJ default formatting
#[test]
fn issue1350_given_a_for_loop_issue_1350_given_a_for_loop_containing_a_newline_before_the_in() {
    let code = r#"fun foo() {
    for (item
    in listOf(
        "a",
        "b"
    )) {
        println(item)
    }
}"#;
    let t = lint(ID, r#"fun foo() {
    for (item
    in listOf(
        "a",
        "b"
    )) {
        println(item)
    }
}"#);
    t.assert_no_violations();
}

/// Issue1350 - Given a for-loop > Issue 1350 - Given a for-loop containing a newline before the expression then do not indent it to keep it in sync with IntelliJ default formatting
#[test]
fn issue1350_given_a_for_loop_issue_1350_given_a_for_loop_containing_a_newline_before_the_exp() {
    let code = r#"fun foo() {
    for (item in
    listOf(
        "a",
        "b"
    )) {
        println(item)
    }
}"#;
    let t = lint(ID, r#"fun foo() {
    for (item in
    listOf(
        "a",
        "b"
    )) {
        println(item)
    }
}"#);
    t.assert_no_violations();
}

/// Issue1350 - Given a for-loop > Issue 1350 - Given a for-loop with a multiline expression then indent that expression normally
#[test]
fn issue1350_given_a_for_loop_issue_1350_given_a_for_loop_with_a_multiline_expression_then_in() {
    let code = r#"fun foo() {
    for (item in listOf(
        "a",
        "b"
    )) {
        println(item)
    }
}"#;
    let t = lint(ID, r#"fun foo() {
    for (item in listOf(
        "a",
        "b"
    )) {
        println(item)
    }
}"#);
    t.assert_no_violations();
}

/// Issue 1335 - Given a property with an initializer on a separate line > Issue 1335 - Given the initializer is followed by a getter with a multiline body expression
#[test]
fn issue_1335_given_a_property_with_an_initializer_on_a_separate_line_issue_1335_given_the_in() {
    let code = r#"private val foo: String =
    "foo"
    get() =
        listOf("a", value, "c")
            .filterNotNull()
            .joinToString()"#;
    let t = lint(ID, r#"private val foo: String =
    "foo"
    get() =
        listOf("a", value, "c")
            .filterNotNull()
            .joinToString()"#);
    t.assert_no_violations();
}

/// Issue 1335 - Given a property with an initializer on a separate line > Issue 1335 - Given the initializer is followed by a getter with a block body containing a multiline dot qualified expression
#[test]
fn issue_1335_given_a_property_with_an_initializer_on_a_separate_line_issue_1335_given_the_in_2() {
    let code = r#"private val foo1: String =
    "foo"
    get() {
        return listOf("a", value, "c")
            .filterNotNull()
            .joinToString()
    }"#;
    let t = lint(ID, r#"private val foo1: String =
    "foo"
    get() {
        return listOf("a", value, "c")
            .filterNotNull()
            .joinToString()
    }"#);
    t.assert_no_violations();
}

/// Issue 1335 - Given a property with an initializer on a separate line > Issue 1335 - Given a the initializer is followed by a setter with a block body a multiline dot qualified expression
#[test]
fn issue_1335_given_a_property_with_an_initializer_on_a_separate_line_issue_1335_given_a_the() {
    let code = r#"private var foo: String =
    "foo"
    set(value) {
        listOf("a", value, "c")
            .filterNotNull()
            .joinToString()
    }"#;
    let t = lint(ID, r#"private var foo: String =
    "foo"
    set(value) {
        listOf("a", value, "c")
            .filterNotNull()
            .joinToString()
    }"#);
    t.assert_no_violations();
}

/// Issue 631 - Given some suppression directive in the middle of a file > Issue 631 - Given some code for which indentation is disabled with ktlint-suppression then do not fix indentation of that block only
#[test]
#[ignore = "known failure: port incomplete"]
fn issue_631_given_some_suppression_directive_in_the_middle_of_a_file_issue_631_given_some_co() {
    let code = r#"val fooWithIndentationFixing1: String =
    "foo" +
        "bar"
@Suppress("ktlint:standard:indent")
val fooWithIndentationFixingSuppressed: String =
    "foo" +
    "bar"
val fooWithIndentationFixing2: String =
    "foo" +
        "bar""#;
    let t = lint(ID, r#"val fooWithIndentationFixing1: String =
    "foo" +
        "bar"
@Suppress("ktlint:standard:indent")
val fooWithIndentationFixingSuppressed: String =
    "foo" +
    "bar"
val fooWithIndentationFixing2: String =
    "foo" +
        "bar""#);
    t.assert_no_violations();
}

/// Issue 631 - Given some suppression directive in the middle of a file > Issue 631 - Given some code for which indentation is disabled with @Suppress on an element then do not fix indentation of that element only
#[test]
#[ignore = "known failure: port incomplete"]
fn issue_631_given_some_suppression_directive_in_the_middle_of_a_file_issue_631_given_some_co_2() {
    let code = r#"val fooWithIndentationFixing1: String =
    "foo" +
        "bar"
@Suppress("ktlint:standard:indent")
val fooWithIndentationFixingSuppressed: String =
    "foo" +
    "bar"
val fooWithIndentationFixing2: String =
    "foo" +
        "bar""#;
    let t = lint(ID, r#"val fooWithIndentationFixing1: String =
    "foo" +
        "bar"
@Suppress("ktlint:standard:indent")
val fooWithIndentationFixingSuppressed: String =
    "foo" +
    "bar"
val fooWithIndentationFixing2: String =
    "foo" +
        "bar""#);
    t.assert_no_violations();
}

/// Given a class prefixed with an annotation and another access modifier
#[test]
fn given_a_class_prefixed_with_an_annotation_and_another_access_modifier() {
    let code = r#"@Foo("foo")
public class Bar {
    fun bar() = "bar"
}"#;
    let t = lint(ID, r#"@Foo("foo")
public class Bar {
    fun bar() = "bar"
}"#);
    t.assert_no_violations();
}

/// Given a safe access expression > Given a safe access expression as function parameter
#[test]
fn given_a_safe_access_expression_given_a_safe_access_expression_as_function_parameter() {
    let code = r#"val editorConfigDefaults = EditorConfigDefaults.load(
    editorConfigPath
        ?.expandTildeToFullPath()
        ?.let { path -> Paths.get(path) },
)"#;
    let t = lint(ID, r#"val editorConfigDefaults = EditorConfigDefaults.load(
    editorConfigPath
        ?.expandTildeToFullPath()
        ?.let { path -> Paths.get(path) },
)"#);
    t.assert_no_violations();
}

/// Given a safe access expression > Given a nested safe access expression
#[test]
fn given_a_safe_access_expression_given_a_nested_safe_access_expression() {
    let code = r#"val foo = bar
    ?.filter { number ->
        number == 0
    }?.map { evenNumber ->
        evenNumber * evenNumber
    }?.map { evenNumber ->
        evenNumber * evenNumber
    }?.map { evenNumber ->
        evenNumber * evenNumber
    }"#;
    let t = lint(ID, r#"val foo = bar
    ?.filter { number ->
        number == 0
    }?.map { evenNumber ->
        evenNumber * evenNumber
    }?.map { evenNumber ->
        evenNumber * evenNumber
    }?.map { evenNumber ->
        evenNumber * evenNumber
    }"#);
    t.assert_no_violations();
}

/// Given an array
#[test]
fn given_an_array() {
    let code = r#"val foo = [
    "bar1",
    "bar2"
]"#;
    let t = lint(ID, r#"val foo = [
    "bar1",
    "bar2"
]"#);
    t.assert_no_violations();
}

/// Given a nested dot qualified expression
#[test]
fn given_a_nested_dot_qualified_expression() {
    let code = r#"fun foo() =
    FooBar
        .fooBar(
            "foobar"
        ).filter {
            it == "bar"
        }.associate { ruleSetProviderV1 ->
            "bar"
        }.also {
            bar()
        }"#;
    let t = lint(ID, r#"fun foo() =
    FooBar
        .fooBar(
            "foobar"
        ).filter {
            it == "bar"
        }.associate { ruleSetProviderV1 ->
            "bar"
        }.also {
            bar()
        }"#);
    t.assert_no_violations();
}

/// Given some Kdoc or comment before annotation on secondary constructor
#[test]
fn given_some_kdoc_or_comment_before_annotation_on_secondary_constructor() {
    let code = r#"class Foo {
    /**
     * Some comment
     */
    @Bar
    public constructor(string: String) : this(string)

    /*
     * Some comment
     */
    @Bar
    public constructor(string: String) : this(string)

    // Some comment
    @Bar
    public constructor(string: String) : this(string)
}"#;
    let t = lint(ID, r#"class Foo {
    /**
     * Some comment
     */
    @Bar
    public constructor(string: String) : this(string)

    /*
     * Some comment
     */
    @Bar
    public constructor(string: String) : this(string)

    // Some comment
    @Bar
    public constructor(string: String) : this(string)
}"#);
    t.assert_no_violations();
}

/// Given a multiline binary with type
#[test]
fn given_a_multiline_binary_with_type() {
    let code = r#"fun foo() {
    node.prevLeaf { it is PsiWhiteSpace && it.textContains('\n') } as
        PsiWhiteSpace?
}"#;
    let t = lint(ID, r#"fun foo() {
    node.prevLeaf { it is PsiWhiteSpace && it.textContains('\n') } as
        PsiWhiteSpace?
}"#);
    t.assert_no_violations();
}

/// Given a multiline destructuring declaration
#[test]
fn given_a_multiline_destructuring_declaration() {
    let code = r#"fun foobar() {
    val (foo, bar) =
        Pair(
            foo(),
            bar()
        )
}"#;
    let t = lint(ID, r#"fun foobar() {
    val (foo, bar) =
        Pair(
            foo(),
            bar()
        )
}"#);
    t.assert_no_violations();
}

/// Given a function with annotation of first parameter on same line as left parenthesis of function
#[test]
fn given_a_function_with_annotation_of_first_parameter_on_same_line_as_left_parenthesis_of_fu() {
    let code = r#"class A {
    fun f(@Annotation
        a: Any,
        @Annotation(
            [
                "v1",
                "v2"
            ]
        )
        b: Any,
        c: Any =
            false,
        @Annotation d: Any,
        @SingleLineAnnotation([1, 2])
        e: Any) {
    }
}"#;
    let t = lint(ID, r#"class A {
    fun f(@Annotation
        a: Any,
        @Annotation(
            [
                "v1",
                "v2"
            ]
        )
        b: Any,
        c: Any =
            false,
        @Annotation d: Any,
        @SingleLineAnnotation([1, 2])
        e: Any) {
    }
}"#);
    t.assert_no_violations();
}

/// Given a type parameter list > Given type parameter list
#[test]
fn given_a_type_parameter_list_given_type_parameter_list() {
    let code = r#"public class Foo
<Bar : String> {}"#;
    let t = lint(ID, r#"public class Foo
<Bar : String> {}"#);
    t.assert_no_violations();
}

/// Given a type parameter list > Given ktlint-official code style and a nested type parameter list
#[test]
fn given_a_type_parameter_list_given_ktlint_official_code_style_and_a_nested_type_parameter_l() {
    let code = r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
        >
    > {}"#;
    let formattedcode = r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
    >
> {}"#;
    let t = lint(ID, r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
        >
    > {}"#).code_style("ktlint_official");
    t.assert_formatted(r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
    >
> {}"#);
}

/// Given a type parameter list > Given non-ktlint-official code style and a nested type parameter list
#[test]
fn given_a_type_parameter_list_given_non_ktlint_official_code_style_and_a_nested_type_paramet() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
        let code = r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
    >
> {}"#;
        let formattedcode = r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
        >
    > {}"#;
        let t = lint(ID, r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
    >
> {}"#).code_style("android_studio");
        t.assert_formatted(r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
        >
    > {}"#);
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
        let code = r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
    >
> {}"#;
        let formattedcode = r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
        >
    > {}"#;
        let t = lint(ID, r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
    >
> {}"#).code_style("intellij_idea");
        t.assert_formatted(r#"public class Foo<
    Bar1 : String,
    Bar2 : Map<
        Int,
        List<String>
        >
    > {}"#);
    }
}

/// Given a multiline nullable function type between parenthesis
#[test]
fn given_a_multiline_nullable_function_type_between_parenthesis() {
    let code = r#"var foo: (
    () -> Unit
)? = null"#;
    let t = lint(ID, r#"var foo: (
    () -> Unit
)? = null"#);
    t.assert_no_violations();
}

/// Given a destructuring declaration
#[test]
fn given_a_destructuring_declaration() {
    let code = r#"fun foo() {
    fun bar(): Pair<Int, Int> = Pair(1, 2)

    val (x, y) = bar()
    val (
        x,
        y
    ) = bar()
    val (
        x,
        y
    ) = bar()
    val (
        x,
        y
    ) =
        bar()
}"#;
    let t = lint(ID, r#"fun foo() {
    fun bar(): Pair<Int, Int> = Pair(1, 2)

    val (x, y) = bar()
    val (
        x,
        y
    ) = bar()
    val (
        x,
        y
    ) = bar()
    val (
        x,
        y
    ) =
        bar()
}"#);
    t.assert_no_violations();
}

/// Issue 1127 - Given a raw string literal followed by trimIndent in parameter list
#[test]
fn issue_1127_given_a_raw_string_literal_followed_by_trimindent_in_parameter_list() {
    let code = r#"interface UserRepository : JpaRepository<User, UUID> {
    @Query(
        """
        select u from User u
        inner join Organization o on u.organization = o
        where o = :organization
    """.trimIndent()
    )
    fun findByOrganization(organization: Organization, pageable: Pageable): Page<User>
}"#;
    let formattedcode = r#"interface UserRepository : JpaRepository<User, UUID> {
    @Query(
        """
        select u from User u
        inner join Organization o on u.organization = o
        where o = :organization
        """.trimIndent()
    )
    fun findByOrganization(organization: Organization, pageable: Pageable): Page<User>
}"#;
    let t = lint(ID, r#"interface UserRepository : JpaRepository<User, UUID> {
    @Query(
        """
        select u from User u
        inner join Organization o on u.organization = o
        where o = :organization
    """.trimIndent()
    )
    fun findByOrganization(organization: Organization, pageable: Pageable): Page<User>
}"#);
    t.assert_formatted(r#"interface UserRepository : JpaRepository<User, UUID> {
    @Query(
        """
        select u from User u
        inner join Organization o on u.organization = o
        where o = :organization
        """.trimIndent()
    )
    fun findByOrganization(organization: Organization, pageable: Pageable): Page<User>
}"#);
}

/// Given a for loop without braces around body
#[test]
fn given_a_for_loop_without_braces_around_body() {
    let code = r#"fun bar() {
    for (foo in fooList)
        foo()
}"#;
    let t = lint(ID, r#"fun bar() {
    for (foo in fooList)
        foo()
}"#);
    t.assert_no_violations();
}

/// Given some comment preceded by a blank line
#[test]
fn given_some_comment_preceded_by_a_blank_line() {
    let code = r#"class Foo {

//  Some comment
}"#;
    let t = lint(ID, r#"class Foo {

//  Some comment
}"#);
    t.assert_no_violations();
}

/// Given a property accessor preceded with an annotation or comment
#[test]
fn given_a_property_accessor_preceded_with_an_annotation_or_comment() {
    let code = r#"var foo1: String
    @Internal
    get() = "foo"
    @Internal
    set(value) = "foo"
var foo1: String
    // Some comment
    get() = "foo"
    /*
     * Some comment
     */
    set(value) = "foo""#;
    let t = lint(ID, r#"var foo1: String
    @Internal
    get() = "foo"
    @Internal
    set(value) = "foo"
var foo1: String
    // Some comment
    get() = "foo"
    /*
     * Some comment
     */
    set(value) = "foo""#);
    t.assert_no_violations();
}

/// Given an object declaration with a super type list
#[test]
fn given_an_object_declaration_with_a_super_type_list() {
    let code = r#"class FooBar :
    Foo,
    Bar {
    // Do something
}
class Foo {
    companion object FooBar :
        Foo,
        Bar {
        // Do something
    }
}"#;
    let t = lint(ID, r#"class FooBar :
    Foo,
    Bar {
    // Do something
}
class Foo {
    companion object FooBar :
        Foo,
        Bar {
        // Do something
    }
}"#);
    t.assert_no_violations();
}

/// Issue 2257 - Given a class containing an object declaration having a super type with parameters
#[test]
fn issue_2257_given_a_class_containing_an_object_declaration_having_a_super_type_with_paramet() {
    let code = r#"class Foo(
    foo: String,
) {
    object Bar : Baz(
        baz = "baz",
        bar = "bar",
    )
}"#;
    let t = lint(ID, r#"class Foo(
    foo: String,
) {
    object Bar : Baz(
        baz = "baz",
        bar = "bar",
    )
}"#);
    t.assert_no_violations();
}

/// Given an if statement with multiple EOL comments between end of then and else
#[test]
fn given_an_if_statement_with_multiple_eol_comments_between_end_of_then_and_else() {
    let code = r#"fun foo() {
    if (true) {
        // Do something
    } // Some comment 1
    // Some comment 2
    else {
        // Do something
    }
}"#;
    let t = lint(ID, r#"fun foo() {
    if (true) {
        // Do something
    } // Some comment 1
    // Some comment 2
    else {
        // Do something
    }
}"#);
    t.assert_no_violations();
}

/// Given a type reference preceded by an annotation or comment
#[test]
fn given_a_type_reference_preceded_by_an_annotation_or_comment() {
    let code = r#"class FooBar :
    @Suppress("DEPRECATION")
    Foo,
    // Some comment
    Bar {
}"#;
    let t = lint(ID, r#"class FooBar :
    @Suppress("DEPRECATION")
    Foo,
    // Some comment
    Bar {
}"#);
    t.assert_no_violations();
}

/// Given a nested type reference preceded by an annotation or comment
#[test]
fn given_a_nested_type_reference_preceded_by_an_annotation_or_comment() {
    let code = r#"class KtLintMultiRule :
    @Suppress("DEPRECATION")
    Foo.bar {
}"#;
    let t = lint(ID, r#"class KtLintMultiRule :
    @Suppress("DEPRECATION")
    Foo.bar {
}"#);
    t.assert_no_violations();
}

/// Given a when statement with a multiline condition
#[test]
fn given_a_when_statement_with_a_multiline_condition() {
    let code = r#"fun foo() {
    return when (
        bar()
            .filter { it > 0 }
            .min()
    ) {
        1 -> "A"
        2 -> "B"
        else -> "C"
    }
}"#;
    let t = lint(ID, r#"fun foo() {
    return when (
        bar()
            .filter { it > 0 }
            .min()
    ) {
        1 -> "A"
        2 -> "B"
        else -> "C"
    }
}"#);
    t.assert_no_violations();
}

/// Given an annotated expression
#[test]
fn given_an_annotated_expression() {
    let code = r#"public fun Window.asCoroutineDispatcher(): CoroutineDispatcher =
    @Suppress("UnsafeCastFromDynamic")
    asDynamic().coroutineDispatcher ?: WindowDispatcher(this).also {
        asDynamic().coroutineDispatcher = it
    }"#;
    let t = lint(ID, r#"public fun Window.asCoroutineDispatcher(): CoroutineDispatcher =
    @Suppress("UnsafeCastFromDynamic")
    asDynamic().coroutineDispatcher ?: WindowDispatcher(this).also {
        asDynamic().coroutineDispatcher = it
    }"#);
    t.assert_no_violations();
}

/// Issue 1644 - Given multiple nested brackets and some of them have EOL comments
#[test]
fn issue_1644_given_multiple_nested_brackets_and_some_of_them_have_eol_comments() {
    let code = r#"fun fooBar() {
    fun foo() {
        // some code
    } // some comment

    fun bar() {
        // some code
    }
}"#;
    let t = lint(ID, r#"fun fooBar() {
    fun foo() {
        // some code
    } // some comment

    fun bar() {
        // some code
    }
}"#);
    t.assert_no_violations();
}

/// Issue 1563 - Given some code starting with a comment should not introduce a blank line before the comment
#[test]
fn issue_1563_given_some_code_starting_with_a_comment_should_not_introduce_a_blank_line_befor() {
    let code = r#"// Some comment or code element"#;
    let t = lint(ID, r#"// Some comment or code element"#);
    t.assert_no_violations();
}

/// Issue 1639 - Given an annotation entry within an annotation
#[test]
fn issue_1639_given_an_annotation_entry_within_an_annotation() {
    let code = r#"package mypackage

private annotation class A
private annotation class B

private class C {
    @field: [
    A
    B
    ]
    val a: Int = 42
}"#;
    let t = lint(ID, r#"package mypackage

private annotation class A
private annotation class B

private class C {
    @field: [
    A
    B
    ]
    val a: Int = 42
}"#);
    t.assert_no_violations();
}

/// Issue 1639 - Context receivers > Given a context receiver with multiple parameters
#[test]
fn issue_1639_context_receivers_given_a_context_receiver_with_multiple_parameters() {
    let code = r#"context(
Foo,
Bar
)
fun fooBar()"#;
    let formattedcode = r#"context(
    Foo,
    Bar
)
fun fooBar()"#;
    let t = lint(ID, r#"context(
Foo,
Bar
)
fun fooBar()"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"context(
    Foo,
    Bar
)
fun fooBar()"#);
}

/// Issue 1639 - Context receivers > Given a context receiver with a parameter containing generic types with multiple parameters
#[test]
fn issue_1639_context_receivers_given_a_context_receiver_with_a_parameter_containing_generic() {
    let code = r#"context(
FooBar<
Foo,
Bar
>
)
fun fooBar()"#;
    let formattedcode = r#"context(
    FooBar<
        Foo,
        Bar
    >
)
fun fooBar()"#;
    let t = lint(ID, r#"context(
FooBar<
Foo,
Bar
>
)
fun fooBar()"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 8)"),
        (5, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"context(
    FooBar<
        Foo,
        Bar
    >
)
fun fooBar()"#);
}

/// Issue 1639 - Context receivers > Issue 1639 - Given a context receiver on a function having at least one modifier
#[test]
fn issue_1639_context_receivers_issue_1639_given_a_context_receiver_on_a_function_having_at_l() {
    let code = r#"context(Comparator<T>)
public fun <T> T.compareTo(other: T) = compare(this, other)"#;
    let t = lint(ID, r#"context(Comparator<T>)
public fun <T> T.compareTo(other: T) = compare(this, other)"#);
    t.assert_no_violations();
}

/// Given the ktlint_official code style is enabled > Issue 1681 - Given a lambda having multiple arguments on different lines
#[test]
#[ignore = "known failure: port incomplete"]
fn given_the_ktlint_official_code_style_is_enabled_issue_1681_given_a_lambda_having_multiple() {
    let code = r#"val bar =
    BarBarBarBar { paramA,
                   paramB,
                   paramC ->
        Bar(paramA, paramB, paramC)
    }"#;
    let formattedcode = r#"val bar =
    BarBarBarBar {
        paramA,
        paramB,
        paramC ->
        Bar(paramA, paramB, paramC)
    }"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .hasLintViolationForAdditionalRule(...)
    let t = lint(ID, r#"val bar =
    BarBarBarBar { paramA,
                   paramB,
                   paramC ->
        Bar(paramA, paramB, paramC)
    }"#).code_style("ktlint_official");
    t.assert_formatted(r#"val bar =
    BarBarBarBar {
        paramA,
        paramB,
        paramC ->
        Bar(paramA, paramB, paramC)
    }"#);
}

/// Given the ktlint_official code style is enabled > Issue 1540 - Given a DOT_QUALIFIED_EXPRESSION wrapped inside an ARRAY_ACCESS_EXPRESSION
#[test]
fn given_the_ktlint_official_code_style_is_enabled_issue_1540_given_a_dot_qualified_expressio() {
    let code = r#"val fooBar1 = foo
    .bar {
        "foobar"
    }
val fooBar2 = foo
    .bar[0] {
        "foobar"
    }"#;
    let t = lint(ID, r#"val fooBar1 = foo
    .bar {
        "foobar"
    }
val fooBar2 = foo
    .bar[0] {
        "foobar"
    }"#).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given the ktlint_official code style is enabled > Given a type which does not fit on the same line as the variable name
#[test]
#[ignore = "known failure: port incomplete"]
fn given_the_ktlint_official_code_style_is_enabled_given_a_type_which_does_not_fit_on_the_sam() {
    let code = r#"// Max line length marker:           #
class Bar(
    val foooooooooooooooooTooLong: Foo,
    val foooooooooooooNotTooLong: Foo,
)"#;
    let formattedcode = r#"// Max line length marker:           #
class Bar(
    val foooooooooooooooooTooLong:
        Foo,
    val foooooooooooooNotTooLong: Foo,
)"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    let t = lint(ID, r#"// Max line length marker:           #
class Bar(
    val foooooooooooooooooTooLong: Foo,
    val foooooooooooooNotTooLong: Foo,
)"#).code_style("ktlint_official").set_max_line_length();
    t.assert_formatted(r#"// Max line length marker:           #
class Bar(
    val foooooooooooooooooTooLong:
        Foo,
    val foooooooooooooNotTooLong: Foo,
)"#);
}

/// Issue 1217 & 3062 - Given a function parameter with a multiline expression starting on a new line
#[test]
fn issue_1217_3062_given_a_function_parameter_with_a_multiline_expression_starting_on_a_new_l() {
    {
    // codeStyleValue = 'ktlint_official'
        let code = r#"val foo = foo(
    parameterName =
    "The quick brown fox "
        .plus("jumps ")
        .plus("over the lazy dog"),
)"#;
        let formattedcode = r#"val foo = foo(
    parameterName =
        "The quick brown fox "
            .plus("jumps ")
            .plus("over the lazy dog"),
)"#;
        let t = lint(ID, r#"val foo = foo(
    parameterName =
    "The quick brown fox "
        .plus("jumps ")
        .plus("over the lazy dog"),
)"#).code_style("codeStyleValue");
        t.assert_violations(&[
        (3, 1, "Unexpected indentation (4) (should be 8)"),
        (4, 1, "Unexpected indentation (8) (should be 12)"),
        (5, 1, "Unexpected indentation (8) (should be 12)"),
    ]);
        t.assert_formatted(r#"val foo = foo(
    parameterName =
        "The quick brown fox "
            .plus("jumps ")
            .plus("over the lazy dog"),
)"#);
    }
    {
    // codeStyleValue = 'android_studio'
        let code = r#"val foo = foo(
    parameterName =
    "The quick brown fox "
        .plus("jumps ")
        .plus("over the lazy dog"),
)"#;
        let formattedcode = r#"val foo = foo(
    parameterName =
        "The quick brown fox "
            .plus("jumps ")
            .plus("over the lazy dog"),
)"#;
        let t = lint(ID, r#"val foo = foo(
    parameterName =
    "The quick brown fox "
        .plus("jumps ")
        .plus("over the lazy dog"),
)"#).code_style("codeStyleValue");
        t.assert_violations(&[
        (3, 1, "Unexpected indentation (4) (should be 8)"),
        (4, 1, "Unexpected indentation (8) (should be 12)"),
        (5, 1, "Unexpected indentation (8) (should be 12)"),
    ]);
        t.assert_formatted(r#"val foo = foo(
    parameterName =
        "The quick brown fox "
            .plus("jumps ")
            .plus("over the lazy dog"),
)"#);
    }
}

/// Given a try-catch-finally > Given a try catch finally which if properly formatted
#[test]
fn given_a_try_catch_finally_given_a_try_catch_finally_which_if_properly_formatted() {
    let code = r#"fun foo() = try {
    1
} catch(_: Throwable) {
    2
} finally {
    3
}"#;
    let t = lint(ID, r#"fun foo() = try {
    1
} catch(_: Throwable) {
    2
} finally {
    3
}"#);
    t.assert_no_violations();
}

/// Given a try-catch-finally > Issue 1788 - Given a try catch finally where catch and finally starts on a new line
#[test]
fn given_a_try_catch_finally_issue_1788_given_a_try_catch_finally_where_catch_and_finally_sta() {
    let code = r#"fun foo() = try {
    1
}
catch(_: Throwable) {
    2
}
finally {
    3
}"#;
    let t = lint(ID, r#"fun foo() = try {
    1
}
catch(_: Throwable) {
    2
}
finally {
    3
}"#);
    t.assert_no_violations();
}

/// Given a type alias with the value on a separate line
#[test]
fn given_a_type_alias_with_the_value_on_a_separate_line() {
    let code = r#"typealias FooBar =
    HashMap<Foo, Bar>"#;
    let t = lint(ID, r#"typealias FooBar =
    HashMap<Foo, Bar>"#);
    t.assert_no_violations();
}

/// Issue 1830 - Given a dot qualified expression followed by an safe access expression on the same line
#[test]
fn issue_1830_given_a_dot_qualified_expression_followed_by_an_safe_access_expression_on_the_s() {
    let code = r#"private fun test(): Boolean? =
    runCatching { true }
        .getOrNull()?.let { result ->
            !result
        }"#;
    let t = lint(ID, r#"private fun test(): Boolean? =
    runCatching { true }
        .getOrNull()?.let { result ->
            !result
        }"#);
    t.assert_no_violations();
}

/// Issue 1916, issue 2115 - Given the ktlint_official code style and a class declaration with an annotated constructor > Issue 1916, issue 2115 - Given a class declaration with an annotation before the constructor keyword
#[test]
fn issue_1916_issue_2115_given_the_ktlint_official_code_style_and_a_class_declaration_with_an() {
    let code = r#"class Foo
@Bar1 @Bar2
constructor(
    foo1: Foo1,
    foo2: Foo2,
) {
    fun foo() = "foo"
}"#;
    let formattedcode = r#"class Foo
    @Bar1 @Bar2
    constructor(
        foo1: Foo1,
        foo2: Foo2,
    ) {
        fun foo() = "foo"
    }"#;
    let t = lint(ID, r#"class Foo
@Bar1 @Bar2
constructor(
    foo1: Foo1,
    foo2: Foo2,
) {
    fun foo() = "foo"
}"#).code_style("ktlint_official");
    t.assert_formatted(r#"class Foo
    @Bar1 @Bar2
    constructor(
        foo1: Foo1,
        foo2: Foo2,
    ) {
        fun foo() = "foo"
    }"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 4)"),
        (4, 1, "Unexpected indentation (4) (should be 8)"),
        (5, 1, "Unexpected indentation (4) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 4)"),
        (7, 1, "Unexpected indentation (4) (should be 8)"),
        (8, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"class Foo
    @Bar1 @Bar2
    constructor(
        foo1: Foo1,
        foo2: Foo2,
    ) {
        fun foo() = "foo"
    }"#);
}

/// Issue 1916, issue 2115 - Given the ktlint_official code style and a class declaration with an annotated constructor > Issue 1916, issue 2115 - Given a class declaration with an annotation before the constructor and having a single super type
#[test]
fn issue_1916_issue_2115_given_the_ktlint_official_code_style_and_a_class_declaration_with_an_2() {
    let code = r#"class Foo
@Bar1 @Bar2
constructor(
    foo1: Foo1,
    foo2: Foo2,
) : Foobar(
    "foobar1",
    "foobar2",
) {
    fun foo() = "foo"
}"#;
    let formattedcode = r#"class Foo
    @Bar1 @Bar2
    constructor(
        foo1: Foo1,
        foo2: Foo2,
    ) : Foobar(
            "foobar1",
            "foobar2",
        ) {
        fun foo() = "foo"
    }"#;
    let t = lint(ID, r#"class Foo
@Bar1 @Bar2
constructor(
    foo1: Foo1,
    foo2: Foo2,
) : Foobar(
    "foobar1",
    "foobar2",
) {
    fun foo() = "foo"
}"#).code_style("ktlint_official");
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 4)"),
        (4, 1, "Unexpected indentation (4) (should be 8)"),
        (5, 1, "Unexpected indentation (4) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 4)"),
        (7, 1, "Unexpected indentation (4) (should be 12)"),
        (8, 1, "Unexpected indentation (4) (should be 12)"),
        (9, 1, "Unexpected indentation (0) (should be 8)"),
        (10, 1, "Unexpected indentation (4) (should be 8)"),
        (11, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"class Foo
    @Bar1 @Bar2
    constructor(
        foo1: Foo1,
        foo2: Foo2,
    ) : Foobar(
            "foobar1",
            "foobar2",
        ) {
        fun foo() = "foo"
    }"#);
}

/// Issue 1916, issue 2115 - Given the ktlint_official code style and a class declaration with an annotated constructor > Issue 1916, issue 2115 - Given a class declaration with an annotation before the constructor and having multiple super types
#[test]
fn issue_1916_issue_2115_given_the_ktlint_official_code_style_and_a_class_declaration_with_an_3() {
    let code = r#"class Foo
@Bar1 @Bar2
constructor(
    foo1: Foo1,
    foo2: Foo2,
) : Foobar1(
    "foobar1",
    "foobar2",
),
    FooBar2,
    FooBar3 {
    fun foo() = "foo"
}"#;
    let formattedcode = r#"class Foo
    @Bar1 @Bar2
    constructor(
        foo1: Foo1,
        foo2: Foo2,
    ) : Foobar1(
            "foobar1",
            "foobar2",
        ),
        FooBar2,
        FooBar3 {
        fun foo() = "foo"
    }"#;
    let t = lint(ID, r#"class Foo
@Bar1 @Bar2
constructor(
    foo1: Foo1,
    foo2: Foo2,
) : Foobar1(
    "foobar1",
    "foobar2",
),
    FooBar2,
    FooBar3 {
    fun foo() = "foo"
}"#).code_style("ktlint_official");
    t.assert_formatted(r#"class Foo
    @Bar1 @Bar2
    constructor(
        foo1: Foo1,
        foo2: Foo2,
    ) : Foobar1(
            "foobar1",
            "foobar2",
        ),
        FooBar2,
        FooBar3 {
        fun foo() = "foo"
    }"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (0) (should be 4)"),
        (4, 1, "Unexpected indentation (4) (should be 8)"),
        (5, 1, "Unexpected indentation (4) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 4)"),
        (7, 1, "Unexpected indentation (4) (should be 12)"),
        (8, 1, "Unexpected indentation (4) (should be 12)"),
        (9, 1, "Unexpected indentation (0) (should be 8)"),
        (10, 1, "Unexpected indentation (4) (should be 8)"),
        (11, 1, "Unexpected indentation (4) (should be 8)"),
        (12, 1, "Unexpected indentation (4) (should be 8)"),
        (13, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"class Foo
    @Bar1 @Bar2
    constructor(
        foo1: Foo1,
        foo2: Foo2,
    ) : Foobar1(
            "foobar1",
            "foobar2",
        ),
        FooBar2,
        FooBar3 {
        fun foo() = "foo"
    }"#);
}

/// Issue 1916, issue 2115 - Given the ktlint_official code style and a class declaration with an annotated constructor > Issue 2115 - Given a class without an explicit constructor and with a multiline super type call entry then do not indent the class body
#[test]
fn issue_1916_issue_2115_given_the_ktlint_official_code_style_and_a_class_declaration_with_an_4() {
    let code = r#"class Foo :
    FooBar(
        "bar1",
        "bar2",
    ) {
    // body
}"#;
    let t = lint(ID, r#"class Foo :
    FooBar(
        "bar1",
        "bar2",
    ) {
    // body
}"#).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Issue 1916, issue 2115 - Given the ktlint_official code style and a class declaration with an annotated constructor > Issue 2115 - Given a class without an explicit constructor and with a long super type list then do not indent the class body
#[test]
fn issue_1916_issue_2115_given_the_ktlint_official_code_style_and_a_class_declaration_with_an_5() {
    let code = r#"class Foo1(
    val bar1: Bar,
    val bar2: Bar,
) : BarFoo1,
    BarFoo2 {
    // body
}"#;
    let t = lint(ID, r#"class Foo1(
    val bar1: Bar,
    val bar2: Bar,
) : BarFoo1,
    BarFoo2 {
    // body
}"#).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Issue 1916, issue 2115 - Given the ktlint_official code style and a class declaration with an annotated constructor > Given a class preceded by a multiline comment and with an explicit constructor on same line as class keyword
#[test]
fn issue_1916_issue_2115_given_the_ktlint_official_code_style_and_a_class_declaration_with_an_6() {
    let code = r#"/**
 *  Some kdoc
 */
class Foo internal constructor(
    private val bar: Bar
): FooBar {
    fun bar()
}"#;
    let t = lint(ID, r#"/**
 *  Some kdoc
 */
class Foo internal constructor(
    private val bar: Bar
): FooBar {
    fun bar()
}"#);
    t.assert_no_violations();
}

/// Given an elvis operator followed by a multiline expression
#[test]
fn given_an_elvis_operator_followed_by_a_multiline_expression() {
    let code = r#"fun fooBar(foo: String?, bar: String) =
    foo
        ?.lowercase()
        ?: bar
            .uppercase()
            .trimIndent()"#;
    let t = lint(ID, r#"fun fooBar(foo: String?, bar: String) =
    foo
        ?.lowercase()
        ?: bar
            .uppercase()
            .trimIndent()"#);
    t.assert_no_violations();
}

/// Given a function with raw string literal as result > As body expression on next line
#[test]
fn given_a_function_with_raw_string_literal_as_result_as_body_expression_on_next_line() {
    let code = r#"private fun foo( bar: String) =
    """
    bar
    """.trimIndent()"#;
    let t = lint(ID, r#"private fun foo( bar: String) =
    """
    bar
    """.trimIndent()"#);
    t.assert_no_violations();
}

/// Given a function with raw string literal as result > Given non-ktlint_official code style > As body expression on same line as equals and preceded by space
#[test]
#[ignore = "known failure: port incomplete"]
fn given_non_ktlint_official_code_style_as_body_expression_on_same_line_as_equals_and_precede() {
    let code = r#"private fun foo(
    bar: String,
) = """
    bar
""".trimIndent()"#;
    let t = lint(ID, r#"private fun foo(
    bar: String,
) = """
    bar
""".trimIndent()"#).code_style("nonKtlintOfficialCodeStyle");
    t.assert_no_violations();
}

/// Given a function with raw string literal as result > Given non-ktlint_official code style > As body expression on same line as equals but not preceded by space
#[test]
#[ignore = "known failure: port incomplete"]
fn given_non_ktlint_official_code_style_as_body_expression_on_same_line_as_equals_but_not_pre() {
    let code = r#"private fun foo(
    bar: String,
) ="""
    bar
""".trimIndent()"#;
    let t = lint(ID, r#"private fun foo(
    bar: String,
) ="""
    bar
""".trimIndent()"#).code_style("nonKtlintOfficialCodeStyle");
    t.assert_no_violations();
}

/// Given a function with raw string literal as result > Given non-ktlint_official code style > As block body
#[test]
#[ignore = "known failure: port incomplete"]
fn given_non_ktlint_official_code_style_as_block_body() {
    let code = r#"private fun foo( bar: String): String {
    return """
        bar
    """.trimIndent()
}"#;
    let t = lint(ID, r#"private fun foo( bar: String): String {
    return """
        bar
    """.trimIndent()
}"#).code_style("nonKtlintOfficialCodeStyle");
    t.assert_no_violations();
}

/// Given a function with raw string literal as result > Given non-ktlint_official code style > As body expression of function wrapped in class
#[test]
#[ignore = "known failure: port incomplete"]
fn given_non_ktlint_official_code_style_as_body_expression_of_function_wrapped_in_class() {
    let code = r#"class Bar {
    private fun foo(
        bar: String,
    ) = """
        bar
    """.trimIndent()
}"#;
    let t = lint(ID, r#"class Bar {
    private fun foo(
        bar: String,
    ) = """
        bar
    """.trimIndent()
}"#).code_style("nonKtlintOfficialCodeStyle");
    t.assert_no_violations();
}

/// Given a function with raw string literal as result > Given ktlint_official code style > As body expression on same line as equals and preceded by space
#[test]
fn given_ktlint_official_code_style_as_body_expression_on_same_line_as_equals_and_preceded_by() {
    let code = r#"private fun foo(
    bar: String,
) = """
    bar
    """.trimIndent()"#;
    let t = lint(ID, r#"private fun foo(
    bar: String,
) = """
    bar
    """.trimIndent()"#).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given a function with raw string literal as result > Given ktlint_official code style > As body expression on same line as equals but not preceded by space
#[test]
fn given_ktlint_official_code_style_as_body_expression_on_same_line_as_equals_but_not_precede() {
    let code = r#"private fun foo(
    bar: String,
) ="""
    bar
    """.trimIndent()"#;
    let t = lint(ID, r#"private fun foo(
    bar: String,
) ="""
    bar
    """.trimIndent()"#).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given a function with raw string literal as result > Given ktlint_official code style > As block body
#[test]
fn given_ktlint_official_code_style_as_block_body() {
    let code = r#"private fun foo( bar: String): String {
    return """
        bar
        """.trimIndent()
}"#;
    let t = lint(ID, r#"private fun foo( bar: String): String {
    return """
        bar
        """.trimIndent()
}"#).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Given a function with raw string literal as result > Given ktlint_official code style > As body expression of function wrapped in class
#[test]
fn given_ktlint_official_code_style_as_body_expression_of_function_wrapped_in_class() {
    let code = r#"class Bar {
    private fun foo(
        bar: String,
    ) = """
        bar
        """.trimIndent()
}"#;
    let t = lint(ID, r#"class Bar {
    private fun foo(
        bar: String,
    ) = """
        bar
        """.trimIndent()
}"#).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Issue 1993 - An or operator at start of line followed by a dot qualified expressions should not throw an exception
#[test]
#[ignore = "known failure: port incomplete"]
fn issue_1993_an_or_operator_at_start_of_line_followed_by_a_dot_qualified_expressions_should() {
    let code = r#"val foo =
    if (false
        || foobar.bar()
    ) {
        // Do something
    }"#;
    let formattedcode = r#"val foo =
    if (false ||
        foobar.bar()
    ) {
        // Do something
    }"#;
    // ignored (additional rule): .addAdditionalRuleProvider(...)
    // ignored (additional rule): .hasLintViolationForAdditionalRule(...)
    let t = lint(ID, r#"val foo =
    if (false
        || foobar.bar()
    ) {
        // Do something
    }"#);
    t.assert_formatted(r#"val foo =
    if (false ||
        foobar.bar()
    ) {
        // Do something
    }"#);
}

/// Issue 920 - Given ktlint_official codestyle and a PARENTHESIZED expression
#[test]
fn issue_920_given_ktlint_official_codestyle_and_a_parenthesized_expression() {
    let code = r#"val foobar =
    if (true) {
        (
            foo()
        )
    } else {
        bar()
    }"#;
    let t = lint(ID, r#"val foobar =
    if (true) {
        (
            foo()
        )
    } else {
        bar()
    }"#).code_style("ktlint_official");
    t.assert_no_violations();
}

/// Issue 2094 - Given a malformed IS_EXPRESSION
#[test]
fn issue_2094_given_a_malformed_is_expression() {
    let code = r#"fun foo(any: Any) =
    any is
    Foo"#;
    let formattedcode = r#"fun foo(any: Any) =
    any is
        Foo"#;
    let t = lint(ID, r#"fun foo(any: Any) =
    any is
    Foo"#);
    t.assert_violations(&[(3, 1, "Unexpected indentation (4) (should be 8)")]);
    t.assert_formatted(r#"fun foo(any: Any) =
    any is
        Foo"#);
}

/// Issue 2094 - Given a malformed PREFIX_EXPRESSION
#[test]
fn issue_2094_given_a_malformed_prefix_expression() {
    let code = r#"fun foo(value: Int) =
    ++
    value"#;
    let formattedcode = r#"fun foo(value: Int) =
    ++
        value"#;
    let t = lint(ID, r#"fun foo(value: Int) =
    ++
    value"#);
    t.assert_violations(&[(3, 1, "Unexpected indentation (4) (should be 8)")]);
    t.assert_formatted(r#"fun foo(value: Int) =
    ++
        value"#);
}

/// Issue 2094 - Given a malformed POSTFIX_EXPRESSION
#[test]
fn issue_2094_given_a_malformed_postfix_expression() {
    let code = r#"fun foo(value: Int) =
    --
    value"#;
    let formattedcode = r#"fun foo(value: Int) =
    --
        value"#;
    let t = lint(ID, r#"fun foo(value: Int) =
    --
    value"#);
    t.assert_violations(&[(3, 1, "Unexpected indentation (4) (should be 8)")]);
    t.assert_formatted(r#"fun foo(value: Int) =
    --
        value"#);
}

/// Given ktlint_official code style, a class with an explicit constructor and a super type entry
#[test]
fn given_ktlint_official_code_style_a_class_with_an_explicit_constructor_and_a_super_type_ent() {
    let code = r#"class Foo
constructor(
    private val bar: Bar,
) : FooBar {
    fun baz()
}"#;
    let formattedcode = r#"class Foo
    constructor(
        private val bar: Bar,
    ) : FooBar {
        fun baz()
    }"#;
    let t = lint(ID, r#"class Foo
constructor(
    private val bar: Bar,
) : FooBar {
    fun baz()
}"#).code_style("ktlint_official");
    t.assert_formatted(r#"class Foo
    constructor(
        private val bar: Bar,
    ) : FooBar {
        fun baz()
    }"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (4) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (4) (should be 8)"),
        (6, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"class Foo
    constructor(
        private val bar: Bar,
    ) : FooBar {
        fun baz()
    }"#);
}

/// Given ktlint_official code style, a class with an explicit constructor and multiple super types entry
#[test]
fn given_ktlint_official_code_style_a_class_with_an_explicit_constructor_and_multiple_super_t() {
    let code = r#"class Foo
constructor(
    private val bar: Bar
) : FooBar1,
    FooBar2 {
    fun baz()
}"#;
    let formattedcode = r#"class Foo
    constructor(
        private val bar: Bar
    ) : FooBar1,
        FooBar2 {
        fun baz()
    }"#;
    let t = lint(ID, r#"class Foo
constructor(
    private val bar: Bar
) : FooBar1,
    FooBar2 {
    fun baz()
}"#).code_style("ktlint_official");
    t.assert_formatted(r#"class Foo
    constructor(
        private val bar: Bar
    ) : FooBar1,
        FooBar2 {
        fun baz()
    }"#);
    t.assert_violations(&[
        (2, 1, "Unexpected indentation (0) (should be 4)"),
        (3, 1, "Unexpected indentation (4) (should be 8)"),
        (4, 1, "Unexpected indentation (0) (should be 4)"),
        (5, 1, "Unexpected indentation (4) (should be 8)"),
        (6, 1, "Unexpected indentation (4) (should be 8)"),
        (7, 1, "Unexpected indentation (0) (should be 4)"),
    ]);
    t.assert_formatted(r#"class Foo
    constructor(
        private val bar: Bar
    ) : FooBar1,
        FooBar2 {
        fun baz()
    }"#);
}

/// Given a class with a comment before the super type list
#[test]
fn given_a_class_with_a_comment_before_the_super_type_list() {
    let code = r#"class Foo(
    bar: Bar,
) : // Some comment
    @Unused
    FooBar()"#;
    let t = lint(ID, r#"class Foo(
    bar: Bar,
) : // Some comment
    @Unused
    FooBar()"#);
    t.assert_no_violations();
}

/// Issue 2808 - Indent arrow in when-entry when starting on newline, and the arrow is followed by a statement > Issue 2808 - Given property 'ij_kotlin_indent_before_arrow_on_new_line' is disabled
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn issue_2808_indent_arrow_in_when_entry_when_starting_on_newline_and_the_arrow_is_followed_b() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
    }
    {
    // codeStyleValue = 'CODESTYLE:ktlint_official'
    }
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "android_studio")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to false)
    // |                 .hasNoLintViolations()
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "intellij_idea")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to false)
    // |                 .hasNoLintViolations()
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "ktlint_official")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to false)
    // |                 .hasNoLintViolations()
}

/// Issue 2808 - Indent arrow in when-entry when starting on newline, and the arrow is followed by a statement > Issue 2808 - Given property 'ij_kotlin_indent_before_arrow_on_new_line' is enabled
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn issue_2808_indent_arrow_in_when_entry_when_starting_on_newline_and_the_arrow_is_followed_b_2() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
        let formattedcode = r#"val foo =
    when (bar()) {
        is Bar1
            -> "bar1"

        is Bar2
            -> "bar2"
                .also { println(it) }

        else
            ->
            "bar3"
                .also { println(it) }
    }"#;
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
        let formattedcode = r#"val foo =
    when (bar()) {
        is Bar1
            -> "bar1"

        is Bar2
            -> "bar2"
                .also { println(it) }

        else
            ->
            "bar3"
                .also { println(it) }
    }"#;
    }
    {
    // codeStyleValue = 'CODESTYLE:ktlint_official'
        let formattedcode = r#"val foo =
    when (bar()) {
        is Bar1
            -> "bar1"

        is Bar2
            -> "bar2"
                .also { println(it) }

        else
            ->
            "bar3"
                .also { println(it) }
    }"#;
    }
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "android_studio")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to true)
    // |                 .hasLintViolations(
    // |                     LintViolation(4, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(7, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(8, 1, "Unexpected indentation (12) (should be 16)"),
    // |                     LintViolation(11, 1, "Unexpected indentation (8) (should be 12)"),
    // |                 ).isFormattedAs(formattedCode)
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "intellij_idea")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to true)
    // |                 .hasLintViolations(
    // |                     LintViolation(4, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(7, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(8, 1, "Unexpected indentation (12) (should be 16)"),
    // |                     LintViolation(11, 1, "Unexpected indentation (8) (should be 12)"),
    // |                 ).isFormattedAs(formattedCode)
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "ktlint_official")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to true)
    // |                 .hasLintViolations(
    // |                     LintViolation(4, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(7, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(8, 1, "Unexpected indentation (12) (should be 16)"),
    // |                     LintViolation(11, 1, "Unexpected indentation (8) (should be 12)"),
    // |                 ).isFormattedAs(formattedCode)
}

/// Issue 2808 - Indent arrow in when-entry when starting on newline, and the arrow is followed by a statement > Issue 2808 - Given non-ktlint_official code style and property 'ij_kotlin_indent_before_arrow_on_new_line' not set
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn issue_2808_indent_arrow_in_when_entry_when_starting_on_newline_and_the_arrow_is_followed_b_3() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
    }
    {
    // codeStyleValue = 'CODESTYLE:ktlint_official'
    }
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "android_studio")
    // |                 .hasNoLintViolations()
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "intellij_idea")
    // |                 .hasNoLintViolations()
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "ktlint_official")
    // |                 .hasNoLintViolations()
}

/// Issue 2808 - Indent arrow in when-entry when starting on newline, and the arrow is followed by a block body > Issue 2808 - Given property 'ij_kotlin_indent_before_arrow_on_new_line' is disabled
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn issue_2808_indent_arrow_in_when_entry_when_starting_on_newline_and_the_arrow_is_followed_b_4() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
    }
    {
    // codeStyleValue = 'CODESTYLE:ktlint_official'
    }
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "android_studio")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to false)
    // |                 .hasNoLintViolations()
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "intellij_idea")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to false)
    // |                 .hasNoLintViolations()
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "ktlint_official")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to false)
    // |                 .hasNoLintViolations()
}

/// Issue 2808 - Indent arrow in when-entry when starting on newline, and the arrow is followed by a block body > Issue 2808 - Given non-ktlint_official code style, and property 'ij_kotlin_indent_before_arrow_on_new_line' is enabled
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn issue_2808_indent_arrow_in_when_entry_when_starting_on_newline_and_the_arrow_is_followed_b_5() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
        let formattedcode = r#"val foo =
    when (bar()) {
        is Bar1
            -> {
            "bar1"
        }

        is Bar2
            -> {
            "bar2"
                .also { println(it) }
        }

        else
            -> {
            "bar3"
                .also { println(it) }
        }
    }"#;
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
        let formattedcode = r#"val foo =
    when (bar()) {
        is Bar1
            -> {
            "bar1"
        }

        is Bar2
            -> {
            "bar2"
                .also { println(it) }
        }

        else
            -> {
            "bar3"
                .also { println(it) }
        }
    }"#;
    }
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "android_studio")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to true)
    // |                 .hasLintViolations(
    // |                     LintViolation(4, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(9, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(15, 1, "Unexpected indentation (8) (should be 12)"),
    // |                 ).isFormattedAs(formattedCode)
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "intellij_idea")
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to true)
    // |                 .hasLintViolations(
    // |                     LintViolation(4, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(9, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(15, 1, "Unexpected indentation (8) (should be 12)"),
    // |                 ).isFormattedAs(formattedCode)
}

/// Issue 2808 - Indent arrow in when-entry when starting on newline, and the arrow is followed by a block body > Issue 2808 - Given ktlint_official code style, and property 'ij_kotlin_indent_before_arrow_on_new_line' is enabled
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn issue_2808_indent_arrow_in_when_entry_when_starting_on_newline_and_the_arrow_is_followed_b_6() {
    let formattedcode = r#"val foo =
    when (bar()) {
        is Bar1
            -> {
                "bar1"
            }

        is Bar2
            -> {
                "bar2"
                    .also { println(it) }
            }

        else
            -> {
                "bar3"
                    .also { println(it) }
            }
    }"#;
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to ktlint_official)
    // |                 .withEditorConfigOverride(IndentationRule.INDENT_WHEN_ARROW_ON_NEW_LINE to true)
    // |                 .hasLintViolations(
    // |                     LintViolation(4, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(5, 1, "Unexpected indentation (12) (should be 16)"),
    // |                     LintViolation(6, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(9, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(10, 1, "Unexpected indentation (12) (should be 16)"),
    // |                     LintViolation(11, 1, "Unexpected indentation (16) (should be 20)"),
    // |                     LintViolation(12, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(15, 1, "Unexpected indentation (8) (should be 12)"),
    // |                     LintViolation(16, 1, "Unexpected indentation (12) (should be 16)"),
    // |                     LintViolation(17, 1, "Unexpected indentation (16) (should be 20)"),
    // |                     LintViolation(18, 1, "Unexpected indentation (8) (should be 12)"),
    // |                 ).isFormattedAs(formattedCode)
}

/// Issue 2808 - Indent arrow in when-entry when starting on newline, and the arrow is followed by a block body > Issue 2808 - Given property 'ij_kotlin_indent_before_arrow_on_new_line' not set
#[test]
#[ignore = "TODO(port): untranslated parts"]
fn issue_2808_indent_arrow_in_when_entry_when_starting_on_newline_and_the_arrow_is_followed_b_7() {
    {
    // codeStyleValue = 'CODESTYLE:android_studio'
    }
    {
    // codeStyleValue = 'CODESTYLE:intellij_idea'
    }
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "android_studio")
    // |                 .hasNoLintViolations()
    // TODO(port): string expr code
    // | indentationRuleAssertThat(code)
    // |                 .withEditorConfigOverride(CODE_STYLE_PROPERTY to "intellij_idea")
    // |                 .hasNoLintViolations()
}

/// Issue 3109 - Suppressing all ktlint violations may not result in failing to empty the stack
#[test]
fn issue_3109_suppressing_all_ktlint_violations_may_not_result_in_failing_to_empty_the_stack() {
    {
    // suppression = 'ktlint'
        let code = r#"fun foo() =
    @Suppress("ktlint")
    listOf("foo")"#;
        let t = lint(ID, r#"fun foo() =
    @Suppress("ktlint")
    listOf("foo")"#);
        t.assert_no_violations();
    }
    {
    // suppression = 'ktlint:standard:indent'
        let code = r#"fun foo() =
    @Suppress("ktlint:standard:indent")
    listOf("foo")"#;
        let t = lint(ID, r#"fun foo() =
    @Suppress("ktlint:standard:indent")
    listOf("foo")"#);
        t.assert_no_violations();
    }
}
}
