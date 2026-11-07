//! detekt `empty-blocks` rule set (detekt-rules-empty-blocks).

use crate::rule::RuleProvider;

mod empty_catch_block;
mod empty_class_block;
mod empty_default_constructor;
mod empty_do_while_block;
mod empty_else_block;
mod empty_finally_block;
mod empty_for_block;
mod empty_function_block;
mod empty_if_block;
mod empty_init_block;
mod empty_kotlin_file;
mod empty_rule;
mod empty_secondary_constructor;
mod empty_try_block;
mod empty_when_block;
mod empty_while_block;

pub fn providers() -> Vec<RuleProvider> {
    vec![
        empty_catch_block::provider(),
        empty_class_block::provider(),
        empty_default_constructor::provider(),
        empty_do_while_block::provider(),
        empty_else_block::provider(),
        empty_finally_block::provider(),
        empty_for_block::provider(),
        empty_function_block::provider(),
        empty_if_block::provider(),
        empty_init_block::provider(),
        empty_kotlin_file::provider(),
        empty_secondary_constructor::provider(),
        empty_try_block::provider(),
        empty_when_block::provider(),
        empty_while_block::provider(),
    ]
}

// Port of detekt-rules-empty-blocks/src/test/kotlin/dev/detekt/rules/emptyblocks/EmptyCodeSpec.kt
#[cfg(test)]
mod tests {
    use super::*;
    use crate::rule::RuleProvider;
    use crate::rules::detekt::test_util::{lint, lint_with, trim_indent};

    // Each Empty* rule is tested on the same code to make sure they're all detecting distinct problems.
    const CODE: &str = r#"
        class Empty : Runnable {

            init {

            }

            constructor() {

            }

            override fun run() {

            }

            fun stuff() {
                try {

                } catch (e: Exception) {

                } catch (e: Exception) {
                    //no-op
                } catch (e: Exception) {
                    println()
                } catch (ignored: Exception) {

                } catch (expected: Exception) {

                } catch (_: Exception) {

                } finally {

                }
                if (true) {

                } else {

                }
                when (true) {

                }
                for (i in 1..10) {

                }
                while (true) {

                }
                do {

                } while (true)
            }
        }

        class EmptyClass() {}
    "#;

    fn test(provider: RuleProvider) {
        assert_eq!(lint(provider, &trim_indent(CODE)).len(), 1);
    }

    const REGEX_TESTING_CODE: &str = r#"
        fun f() {
            try {
            } catch (foo: Exception) {
            }
        }
    "#;

    #[test]
    fn finds_empty_catch() {
        test(empty_catch_block::provider());
    }

    #[test]
    fn finds_empty_nested_catch() {
        let code = trim_indent(
            r#"
            fun f() {
                try {
                } catch (ignore: Exception) {
                    try {
                    } catch (e: Exception) {
                    }
                }
            }
            "#,
        );
        assert_eq!(lint(empty_catch_block::provider(), &code).len(), 1);
    }

    #[test]
    fn does_not_report_ignored_or_expected_exception() {
        let code = trim_indent(
            r#"
            fun f() {
                try {
                } catch (ignore: IllegalArgumentException) {
                } catch (expected: Exception) {
                }
            }
            "#,
        );
        assert!(lint(empty_catch_block::provider(), &code).is_empty());
    }

    #[test]
    fn does_not_report_empty_catch_with_config() {
        let findings = lint_with(empty_catch_block::provider(), "allowedExceptionNameRegex: foo", &trim_indent(REGEX_TESTING_CODE));
        assert!(findings.is_empty());
    }

    #[test]
    fn finds_empty_finally() {
        test(empty_finally_block::provider());
    }

    #[test]
    fn finds_empty_if() {
        test(empty_if_block::provider());
    }

    #[test]
    fn finds_empty_else() {
        test(empty_else_block::provider());
    }

    #[test]
    fn finds_empty_for() {
        test(empty_for_block::provider());
    }

    #[test]
    fn finds_empty_while() {
        test(empty_while_block::provider());
    }

    #[test]
    fn finds_empty_do_while() {
        test(empty_do_while_block::provider());
    }

    #[test]
    fn finds_empty_fun() {
        test(empty_function_block::provider());
    }

    #[test]
    fn finds_empty_class() {
        test(empty_class_block::provider());
    }

    #[test]
    fn finds_empty_try() {
        test(empty_try_block::provider());
    }

    #[test]
    fn finds_empty_when() {
        test(empty_when_block::provider());
    }

    #[test]
    fn finds_empty_init() {
        test(empty_init_block::provider());
    }

    #[test]
    fn finds_one_empty_secondary_constructor() {
        test(empty_secondary_constructor::provider());
    }

    #[test]
    fn reports_an_empty_kotlin_file() {
        assert_eq!(lint(empty_kotlin_file::provider(), "").len(), 1);
    }

    #[test]
    #[should_panic(expected = "allowedExceptionNameRegex")]
    fn does_fail_with_invalid_regex() {
        lint_with(empty_catch_block::provider(), "allowedExceptionNameRegex: '*foo'", &trim_indent(REGEX_TESTING_CODE));
    }
}
