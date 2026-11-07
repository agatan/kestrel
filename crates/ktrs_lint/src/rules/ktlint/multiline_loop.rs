//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/MultilineLoopRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and the `indentSize` property from detekt-rules-ktlint-wrapper MultilineLoop.kt
//! (detekt contributors; Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{emit_with_fix, IndentConfig, RULE_SET};
use super::multi_line_if_else::wrap_in_block;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MultilineLoop",
            rule_set: RULE_SET,
            description: "Detects multiline loop statements without braces",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| {
            Box::new(MultilineLoop { meta: meta.clone(), indent_config: IndentConfig::from_config(config) })
        },
    }
}

struct MultilineLoop {
    meta: RuleMeta,
    indent_config: IndentConfig,
}

impl Rule for MultilineLoop {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(BODY) {
            // Ignore loop with empty body
            let Some(first_child) = tree.first_child(node) else { continue };
            if tree.kind(first_child) == BLOCK {
                continue;
            }
            // Allow single line loop statements as long as they are really simple (e.g. do not
            // contain newlines).
            if !tree.parent(node).is_some_and(|p| tree.text_contains(p, '\n')) {
                continue;
            }
            let indent_config = &self.indent_config;
            emit_with_fix(ctx, node, tree.start(first_child), "Missing { ... }", || {
                wrap_in_block(tree, node, [RPAR, DO_KEYWORD], indent_config, true, None)
            });
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/MultilineLoopRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "MultilineLoop";

    /// `isFormattedAs` for nested loops: ktlint rewrites outer and inner loops in one traversal;
    /// the overlapping text edits are applied by re-running the rule until stable.
    fn assert_formatted_nested(code: &str, expected: &str) {
        let mut s = code.to_owned();
        loop {
            let next = lint(ID, &s).format();
            if next == s {
                break;
            }
            s = next;
        }
        assert_eq!(s, expected);
    }

    /// Given loop statements with curly braces on single line
    #[test]
    fn given_loop_statements_with_curly_braces_on_single_line() {
        let code = r#"fun foo() {
    for (i in 1..10) { bar() }
    while (true) { bar() }
    do { bar() } while (true)
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given loop statements without curly braces on single line
    #[test]
    fn given_loop_statements_without_curly_braces_on_single_line() {
        let code = r#"fun foo() {
    for (i in 1..10) bar()
    while (true) bar()
    do bar() while (true)
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given multiline loop statements with curly braces
    #[test]
    fn given_multiline_loop_statements_with_curly_braces() {
        let code = r#"fun foo() {
    for (i in 1..10) {
        bar()
    }
    while (true) {
        bar()
    }
    do {
        bar()
    } while (true)
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given multiline loop statements without curly braces
    #[test]
    fn given_multiline_loop_statements_without_curly_braces() {
        let code = r#"fun foo() {
    for (i in 1..10)
        bar()
    while (true)
        bar()
    do
        bar()
    while (true)
}"#;
        let formattedcode = r#"fun foo() {
    for (i in 1..10) {
        bar()
    }
    while (true) {
        bar()
    }
    do {
        bar()
    } while (true)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 9, "Missing { ... }"),
            (5, 9, "Missing { ... }"),
            (7, 9, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given deep nested loop statements without curly braces
    #[test]
    fn given_deep_nested_loop_statements_without_curly_braces() {
        let code = r#"fun main() {
    for (i in 1..10)
        while (true)
            do
                bar()
            while (true)
}"#;
        let formattedcode = r#"fun main() {
    for (i in 1..10) {
        while (true) {
            do {
                bar()
            } while (true)
        }
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (3, 9, "Missing { ... }"),
            (4, 13, "Missing { ... }"),
            (5, 17, "Missing { ... }"),
        ]);
        assert_formatted_nested(code, formattedcode);
    }

    /// Given loop statements inside a lambda
    #[test]
    fn given_loop_statements_inside_a_lambda() {
        let code = r#"fun test(s: String?): Int {
    val i = s.let {
        for (i in 1..10)
            1
        while (true)
            2
        do
            3
        while (true)
    } ?: 0
    return i
}"#;
        let formattedcode = r#"fun test(s: String?): Int {
    val i = s.let {
        for (i in 1..10) {
            1
        }
        while (true) {
            2
        }
        do {
            3
        } while (true)
    } ?: 0
    return i
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (4, 13, "Missing { ... }"),
            (6, 13, "Missing { ... }"),
            (8, 13, "Missing { ... }"),
        ]);
        t.assert_formatted(formattedcode);
    }

    /// Given a do-while-statement with do keyword on same line as body statement and while keyword on separate line
    #[test]
    fn given_a_do_while_statement_with_do_keyword_on_same_line_as_body_statement_and_while_keywor() {
        let code = r#"fun foo() {
    do bar()
    while (true)
}"#;
        let formattedcode = r#"fun foo() {
    do {
        bar()
    } while (true)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 8, "Missing { ... }")]);
        t.assert_formatted(formattedcode);
    }

    /// Given loop statements with multiline statement starting on same line as loop
    #[test]
    fn given_loop_statements_with_multiline_statement_starting_on_same_line_as_loop() {
        let code = r#"fun foo() {
    for (i in 1..10) 25
      .toString()
    while (true) 50
      .toString()
    do 75
      .toString()
    while (true)
}"#;
        let formattedcode = r#"fun foo() {
    for (i in 1..10) {
        25
            .toString()
    }
    while (true) {
        50
            .toString()
    }
    do {
        75
            .toString()
    } while (true)
}"#;
        // ignored (additional rule): .addAdditionalRuleProvider(...)
        let t = lint(ID, code);
        t.assert_violations(&[
            (2, 22, "Missing { ... }"),
            (4, 18, "Missing { ... }"),
            (6, 8, "Missing { ... }"),
        ]);
        // The expected format relies on the additional IndentationRule.
        let _ = formattedcode;
    }

    /// Given a loop without body
    #[test]
    fn given_a_loop_without_body() {
        let code = r#"fun foo() {
    while (depth.get() > 0);
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
