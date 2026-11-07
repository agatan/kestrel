//! Port of detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/DeprecatedBlockTag.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::kdoc::{owner, KDoc};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const MESSAGE: &str = "@deprecated tag block does not properly report deprecation in Kotlin, use @Deprecated annotation instead";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "DeprecatedBlockTag",
            rule_set: "comments",
            description: "Do not use the `@deprecated` block tag, which is not supported by KDoc. \
                Use the `@Deprecated` annotation instead.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(DeprecatedBlockTag { meta: meta.clone() }),
    }
}

struct DeprecatedBlockTag {
    meta: RuleMeta,
}

impl Rule for DeprecatedBlockTag {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &doc in ctx.nodes(DOC_COMMENT) {
            // A `@deprecated` tag needs this text; skip parsing the KDoc otherwise.
            if !t.node_text(doc).contains("@deprecated") {
                continue;
            }
            let Some(decl) = owner(t, doc) else { continue };
            let kdoc = KDoc::of(t, doc);
            for section in kdoc.sections() {
                for _ in section.find_tags_by_name("deprecated") {
                    ctx.report(decl, MESSAGE);
                }
            }
        }
    }
}

// Port of detekt-rules-comments/src/test/kotlin/dev/detekt/rules/comments/DeprecatedBlockTagSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), &trim_indent(code)).len()
    }

    #[test]
    fn does_not_report_regular_kdoc_block() {
        let code = r#"
            /**
             * This is just a regular kdoc block.
             *
             * Nothing to see here...
             */
            val v = 2
            "#;
        assert_eq!(count(code), 0);
    }

    #[test]
    fn correct_message() {
        let code = trim_indent(
            r#"
            /**
             * I am a KDoc block
             *
             * @deprecated oh no, this should not be here
             */
            fun ohNo() { }
            "#,
        );
        let findings = lint(super::provider(), &code);
        assert_eq!(
            messages(&findings),
            ["@deprecated tag block does not properly report deprecation in Kotlin, use @Deprecated annotation instead"]
        );
    }

    #[test]
    fn report_deprecation_tag_on_class() {
        let code = r#"
                /**
                 * Hello there
                 *
                 * @deprecated This thing is deprecated
                 */
                class Thing { }
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn report_deprecation_tag_on_property() {
        let code = r#"
                class Thing {
                    /**
                     * A thing you should not use
                     *
                     * @deprecated Do not use that
                     */
                    val doNotUseMe = 0
                }
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn report_deprecation_tag_on_annotation_class() {
        let code = r#"
                /**
                 * An annotation you should not use
                 *
                 * @deprecated Do not use that
                 */
                annotation class Thing()
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn report_deprecation_tag_on_constructor() {
        let code = r#"
                class Thing {
                    /**
                     * A constructor you should not use
                     *
                     * @deprecated Do not use that
                     */
                    constructor(something: String)
                }
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn report_deprecation_tag_on_property_setter() {
        let code = r#"
                class Thing {
                    var someProperty: Int
                        get() = 10
                        /**
                         * Do not use this setter
                         *
                         * @deprecated Do not use it
                         */
                        set(value) { println(value) }
                }
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn report_deprecation_tag_on_property_getter() {
        let code = r#"
                class Thing {
                    var someProperty: Int
                        /**
                         * Do not use this getter
                         *
                         * @deprecated Do not use it
                         */
                        get() = 10
                        set(value) { println(value) }
                }
            "#;
        assert_eq!(count(code), 1);
    }

    #[test]
    fn report_deprecation_tag_on_typealias() {
        let code = r#"
                /**
                 * This alias is pointless, do not use it
                 *
                 * @deprecated Do not use this typealias
                 */
                typealias VeryString = String
            "#;
        assert_eq!(count(code), 1);
    }
}
