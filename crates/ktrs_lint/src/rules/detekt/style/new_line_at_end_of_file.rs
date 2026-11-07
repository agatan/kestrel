//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/NewLineAtEndOfFile.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::NodeId;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NewLineAtEndOfFile",
            rule_set: "style",
            description: "Checks whether files end with a line separator.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(NewLineAtEndOfFile { meta: meta.clone() }),
    }
}

struct NewLineAtEndOfFile {
    meta: RuleMeta,
}

impl Rule for NewLineAtEndOfFile {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let text = ctx.text();
        if !text.is_empty() && !text.ends_with('\n') {
            let end = text.len() as u32;
            let name = ctx.path.rsplit(['/', '\\']).next().unwrap_or(ctx.path);
            ctx.report_range(NodeId::ROOT, end, end, format!("The file {name} is not ending with a new line."));
        }
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/NewLineAtEndOfFileSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, messages, starts};

    #[test]
    fn should_not_flag_a_kt_file_containing_new_line_at_the_end() {
        assert!(lint(super::provider(), "class Test\n").is_empty());
    }

    #[test]
    fn should_flag_a_kt_file_not_containing_new_line_at_the_end() {
        let findings = lint(super::provider(), "class Test");
        assert_eq!(starts(&findings), vec![(1, 11)]);
        assert_eq!(messages(&findings), vec!["The file Test.kt is not ending with a new line."]);
    }

    #[test]
    fn should_not_flag_an_empty_kt_file() {
        assert!(lint(super::provider(), "").is_empty());
    }
}
