//! Port of detekt-rules-exceptions/src/main/kotlin/dev/detekt/rules/exceptions/TooGenericExceptionCaught.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;

use super::util::{catch_parameter, is_allowed_exception_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::{regex, JavaRegex};

const DESCRIPTION: &str =
    "The caught exception is too generic. Prefer catching specific exceptions to the case that is currently handled.";

pub const CAUGHT_EXCEPTION_DEFAULTS: &[&str] = &[
    "ArrayIndexOutOfBoundsException",
    "Error",
    "Exception",
    "IllegalMonitorStateException",
    "IndexOutOfBoundsException",
    "NullPointerException",
    "RuntimeException",
    "Throwable",
];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "TooGenericExceptionCaught",
            rule_set: "exceptions",
            description: DESCRIPTION,
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(TooGenericExceptionCaught {
                meta: meta.clone(),
                exception_names: config.str_list_or("exceptionNames", CAUGHT_EXCEPTION_DEFAULTS),
                allowed_exception_name_regex: regex(meta, config, "allowedExceptionNameRegex", "_|(ignore|expected).*"),
            })
        },
    }
}

struct TooGenericExceptionCaught {
    meta: RuleMeta,
    exception_names: Vec<String>,
    allowed_exception_name_regex: JavaRegex,
}

impl Rule for TooGenericExceptionCaught {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        for &catch in ctx.nodes(CATCH) {
            let Some(param) = catch_parameter(t, catch) else { continue };
            let too_generic = t.type_reference(param).is_some_and(|tr| self.exception_names.iter().any(|n| n == t.node_text(tr)));
            if too_generic && !is_allowed_exception_name(t, catch, &self.allowed_exception_name_regex) {
                ctx.report(param, DESCRIPTION);
            }
        }
    }
}

// Port of detekt-rules-exceptions/src/test/kotlin/dev/detekt/rules/exceptions/TooGenericExceptionCaughtSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_with, trim_indent};

    const MANY_CAUGHT: &str = r#"
        fun main() {
            try {
                throw Throwable()
            } catch (e: ArrayIndexOutOfBoundsException) {
                throw Error()
            } catch (e: Error) {
                throw Exception()
            } catch (e: Exception) {
            } catch (e: IllegalMonitorStateException) {
            } catch (e: IndexOutOfBoundsException) {
                throw RuntimeException()
            } catch (e: Throwable) {
            } catch (e: RuntimeException) {
                throw NullPointerException()
            } catch (e: NullPointerException) {
            }
        }
    "#;

    #[test]
    fn a_file_with_many_caught_exceptions_should_find_one_of_each_kind_of_defaults() {
        assert_eq!(lint(super::provider(), &trim_indent(MANY_CAUGHT)).len(), super::CAUGHT_EXCEPTION_DEFAULTS.len());
    }

    const IGNORED: &str = r#"
        fun f() {
            try {
                throw Throwable()
            } catch (myIgnore: NullPointerException) {
                throw Error()
            }
        }
    "#;

    #[test]
    fn should_not_report_an_ignored_catch_blocks_because_of_its_exception_name() {
        assert!(lint_with(super::provider(), "allowedExceptionNameRegex: 'myIgnore'", &trim_indent(IGNORED)).is_empty());
    }

    #[test]
    fn should_not_report_an_ignored_catch_blocks_because_of_its_exception_type() {
        assert!(lint_with(super::provider(), "exceptionNames: ['MyException']", &trim_indent(IGNORED)).is_empty());
    }

    #[test]
    #[should_panic(expected = "invalid regex")]
    fn should_fail_with_invalid_regex_on_allowed_exception_names() {
        lint_with(super::provider(), "allowedExceptionNameRegex: '*Foo'", &trim_indent(MANY_CAUGHT));
    }

    #[test]
    fn should_not_report_any() {
        assert!(lint_with(super::provider(), "exceptionNames: []", &trim_indent(MANY_CAUGHT)).is_empty());
    }
}
