//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundKeywordRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper SpacingAroundKeyword.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::{self, *};

use super::common::{emit_with_fix, remove, replace, upsert_whitespace_after, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAroundKeyword",
            rule_set: RULE_SET,
            description: "Reports spaces around keywords",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(SpacingAroundKeyword { meta: meta.clone() }),
    }
}

struct SpacingAroundKeyword {
    meta: RuleMeta,
}

/// `tokenSet`: keywords that must be followed by whitespace.
const TOKEN_SET: [SyntaxKind; 9] =
    [CATCH_KEYWORD, DO_KEYWORD, ELSE_KEYWORD, FINALLY_KEYWORD, FOR_KEYWORD, IF_KEYWORD, TRY_KEYWORD, WHEN_KEYWORD, WHILE_KEYWORD];

/// `noLFBeforeSet`.
const NO_LF_BEFORE_SET: [SyntaxKind; 3] = [ELSE_KEYWORD, CATCH_KEYWORD, FINALLY_KEYWORD];

/// `keywordsWithoutSpaces`.
const KEYWORDS_WITHOUT_SPACES: [SyntaxKind; 2] = [GET_KEYWORD, SET_KEYWORD];

impl Rule for SpacingAroundKeyword {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        // The `KDOC_NAME` parent exclusion never applies: KDoc is a single DOC_COMMENT token here.
        for kind in TOKEN_SET {
            for &node in ctx.nodes(kind) {
                if !tree.kt_next_leaf(node).is_some_and(|n| tree.is_white_space(n)) {
                    let text = tree.node_text(node);
                    emit_with_fix(ctx, node, tree.end(node), format!("Missing spacing after \"{text}\""), || {
                        vec![upsert_whitespace_after(tree, node, " ")]
                    });
                }
            }
        }
        for kind in KEYWORDS_WITHOUT_SPACES {
            for &node in ctx.nodes(kind) {
                // `isPropertyAccessorWithValueParameterList()`
                let is_accessor_with_params = tree
                    .parent(node)
                    .filter(|p| tree.kind(*p) == PROPERTY_ACCESSOR)
                    .is_some_and(|p| tree.find_child(p, VALUE_PARAMETER_LIST).is_some());
                if !is_accessor_with_params {
                    continue;
                }
                if let Some(next) = tree.kt_next_leaf(node).filter(|n| tree.is_white_space(*n)) {
                    let text = tree.node_text(node);
                    emit_with_fix(ctx, node, tree.start(node), format!("Unexpected spacing after \"{text}\""), || {
                        vec![remove(tree, next)]
                    });
                }
            }
        }
        for kind in NO_LF_BEFORE_SET {
            for &node in ctx.nodes(kind) {
                let Some(prev_leaf) = tree.kt_prev_leaf(node).filter(|p| tree.is_white_space_with_newline(*p)) else {
                    continue;
                };
                let is_else_keyword = kind == ELSE_KEYWORD;
                let parent = tree.parent(node);
                if is_else_keyword && parent.is_some_and(|p| tree.kind(p) == WHEN_ENTRY) {
                    continue;
                }
                let block = tree
                    .kt_prev_leaf(prev_leaf)
                    .filter(|l| tree.kind(*l) == RBRACE)
                    .and_then(|r| tree.parent(r))
                    .filter(|b| tree.kind(*b) == BLOCK)
                    .filter(|b| !is_else_keyword || tree.parent(*b).and_then(|p| tree.parent(p)) == parent);
                if block.is_some() {
                    let text = tree.node_text(node);
                    emit_with_fix(ctx, node, tree.start(node), format!("Unexpected newline before \"{text}\""), || {
                        vec![replace(tree, prev_leaf, " ")]
                    });
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/SpacingAroundKeywordRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.
    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "SpacingAroundKeyword";

    /// Given an if-statement without space after the if
    #[test]
    fn given_an_if_statement_without_space_after_the_if() {
        let code = r#"fun main() {
    if(true) {}
}"#;
        let formattedcode = r#"fun main() {
    if (true) {}
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 7, "Missing spacing after \"if\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an if-else-statement without space after the else
    #[test]
    fn given_an_if_else_statement_without_space_after_the_else() {
        let code = r#"fun main() {
    if (true) {} else{}
}"#;
        let formattedcode = r#"fun main() {
    if (true) {} else {}
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 22, "Missing spacing after \"else\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given an if-else-statement with an unexpected newline before the else
    #[test]
    fn given_an_if_else_statement_with_an_unexpected_newline_before_the_else() {
        let code = r#"fun main() {
    if (true) {}
    else {}
}"#;
        let formattedcode = r#"fun main() {
    if (true) {} else {}
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(3, 5, "Unexpected newline before \"else\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a while-statement without space after the while
    #[test]
    fn given_a_while_statement_without_space_after_the_while() {
        let code = r#"fun main() {
    while(true) {}
}"#;
        let formattedcode = r#"fun main() {
    while (true) {}
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 10, "Missing spacing after \"while\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a do-while-statement without space after the do
    #[test]
    fn given_a_do_while_statement_without_space_after_the_do() {
        let code = r#"fun main() {
    do{} while (true)
}"#;
        let formattedcode = r#"fun main() {
    do {} while (true)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 7, "Missing spacing after \"do\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a do-while-statement without space after the while
    #[test]
    fn given_a_do_while_statement_without_space_after_the_while() {
        let code = r#"fun main() {
    do {} while(true)
}"#;
        let formattedcode = r#"fun main() {
    do {} while (true)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 16, "Missing spacing after \"while\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a try-catch-statement without space after the try
    #[test]
    fn given_a_try_catch_statement_without_space_after_the_try() {
        let code = r#"val foo = try{ "".trim() } catch (e: Exception) {}"#;
        let formattedcode = r#"val foo = try { "".trim() } catch (e: Exception) {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 14, "Missing spacing after \"try\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a try-catch-statement without space after the catch
    #[test]
    fn given_a_try_catch_statement_without_space_after_the_catch() {
        let code = r#"val foo = try { "".trim() } catch(e: Exception) {}"#;
        let formattedcode = r#"val foo = try { "".trim() } catch (e: Exception) {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 34, "Missing spacing after \"catch\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a try-catch-finally-statement without space after the catch
    #[test]
    fn given_a_try_catch_finally_statement_without_space_after_the_catch() {
        let code = r#"val foo = try { "".trim() } catch (e: Exception) {} finally{}"#;
        let formattedcode = r#"val foo = try { "".trim() } catch (e: Exception) {} finally {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(1, 60, "Missing spacing after \"finally\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a try-catch-statement with an unexpected newline before the catch
    #[test]
    fn given_a_try_catch_statement_with_an_unexpected_newline_before_the_catch() {
        let code = r#"val foo = try { "".trim() }
    catch (e: Exception) {}"#;
        let formattedcode = r#"val foo = try { "".trim() } catch (e: Exception) {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 5, "Unexpected newline before \"catch\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a try-catch-finally statement with an unexpected newline before the finally
    #[test]
    fn given_a_try_catch_finally_statement_with_an_unexpected_newline_before_the_finally() {
        let code = r#"val foo = try { "".trim() } catch (e: Exception) {}
    finally {}"#;
        let formattedcode = r#"val foo = try { "".trim() } catch (e: Exception) {} finally {}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 5, "Unexpected newline before \"finally\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a getter with an unexpected space after the get
    #[test]
    fn given_a_getter_with_an_unexpected_space_after_the_get() {
        let code = r#"var x: String
    get () {
        return ""
    }"#;
        let formattedcode = r#"var x: String
    get() {
        return ""
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 5, "Unexpected spacing after \"get\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a setter with an unexpected space after the set
    #[test]
    fn given_a_setter_with_an_unexpected_space_after_the_set() {
        let code = r#"var x: String
    private set (value) {
        x = value
    }"#;
        let formattedcode = r#"var x: String
    private set(value) {
        x = value
    }"#;
        let t = lint(ID, code);
        t.assert_violations(&[(2, 13, "Unexpected spacing after \"set\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given a setter with an unexpected newline after the set
    #[test]
    fn given_a_setter_with_an_unexpected_newline_after_the_set() {
        let code = r#"var setterVisibility: String = "abc"
    private set
var setterWithAnnotation: Any? = null
    @Inject set
var setterOnNextLine: String
    private set
    (value) { setterOnNextLine = value}"#;
        let formattedcode = r#"var setterVisibility: String = "abc"
    private set
var setterWithAnnotation: Any? = null
    @Inject set
var setterOnNextLine: String
    private set(value) { setterOnNextLine = value}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(6, 13, "Unexpected spacing after \"set\"")]);
        t.assert_formatted(formattedcode);
    }

    /// Given some KDoc containing keywords
    #[test]
    fn given_some_kdoc_containing_keywords() {
        let code = r#"/**
 * Convenience wrapper around [Mockito.when] to avoid special `when` notation.
 */
fun <T> whenever(call: T): OngoingStubbing<T> = Mockito.`when`(call)"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an if-else-statement where the true branch contains a when statement which is not wrapped in a block then the else should not be forced after the closing brace of the when
    #[test]
    fn given_an_if_else_statement_where_the_true_branch_contains_a_when_statement_which_is_not_wr() {
        let code = r#"val foo =
    if (true)
        when {
            else -> 1
        }
    else 2"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given an if-else-statement where the true branch contains a try-catch-statement which is not wrapped in a block then the else should not be forced after the closing brace of the try-catch
    #[test]
    fn given_an_if_else_statement_where_the_true_branch_contains_a_try_catch_statement_which_is_n() {
        let code = r#"val foo =
    if (true)
        try { 1 } catch (e: Exception) { 2 }
    else 3"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
