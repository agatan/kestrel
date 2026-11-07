//! Port of detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/AbsentOrWrongFileLicense.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use crate::config::Config;
use crate::rules::detekt::common::{invalid_config, JavaRegex};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "AbsentOrWrongFileLicense",
            rule_set: "comments",
            description: "License text is absent or incorrect.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let template = config.str_or("licenseTemplate", "");
            let matcher = if config.bool_or("licenseTemplateIsRegex", false) {
                // `licenseTemplate.toRegex(RegexOption.MULTILINE)`
                let regex = JavaRegex::new(&format!("(?m){template}"))
                    .unwrap_or_else(|e| invalid_config(meta, "licenseTemplate", format!("invalid regex: {e}")));
                Matcher::Regex(regex)
            } else {
                Matcher::Prefix(template)
            };
            Box::new(AbsentOrWrongFileLicense { meta: meta.clone(), matcher })
        },
    }
}

enum Matcher {
    Prefix(String),
    /// The first match must start at offset 0.
    Regex(JavaRegex),
}

struct AbsentOrWrongFileLicense {
    meta: RuleMeta,
    matcher: Matcher,
}

impl Rule for AbsentOrWrongFileLicense {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let text = ctx.text();
        let matches = match &self.matcher {
            Matcher::Prefix(p) => text.starts_with(p.as_str()),
            Matcher::Regex(r) => r.find(text).is_some_and(|(start, _)| start == 0),
        };
        if matches {
            return;
        }
        let t = ctx.tree;
        // `Entity.atPackageOrFirstDecl(file)`: the package directive (always present), else the first child.
        let element = t.first_child_of_kind(NodeId::ROOT, PACKAGE_DIRECTIVE).or_else(|| t.first_child(NodeId::ROOT)).unwrap_or(NodeId::ROOT);
        let file_name = ctx.path.rsplit(['/', '\\']).next().unwrap_or(ctx.path);
        ctx.report(element, format!("Expected license not found or incorrect in the file: {file_name}."));
    }
}

// Port of detekt-rules-comments/src/test/kotlin/dev/detekt/rules/comments/AbsentOrWrongFileLicenseSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, messages, trim_indent};

    const REGEX_CONFIG: &str = r#"licenseTemplateIsRegex: true
licenseTemplate: |-
  ^\/\/
  \/\/ Copyright 20[0-9]{2} Artur Bosch & Contributors
  \/\/     http:\/\/www\.apache\.org\/licenses\/LICENSE-2\.0
  \/\/ See the License for the specific language governing permissions and
  \/\/ limitations under the License\.
  \/\/$
"#;

    fn check(code: &str, regex: bool) -> usize {
        let cfg = if regex { REGEX_CONFIG } else { "licenseTemplateIsRegex: false\nlicenseTemplate: '/* LICENSE */'" };
        lint_with(super::provider(), cfg, &trim_indent(code)).len()
    }

    #[test]
    fn file_with_correct_license_header_reports_nothing() {
        assert_eq!(check("/* LICENSE */\npackage cases", false), 0);
    }

    #[test]
    fn file_with_incorrect_license_header_reports_missed_license_header() {
        assert_eq!(check("/* WRONG LICENSE */\npackage cases", false), 1);
        let issues = lint_with(super::provider(), "licenseTemplate: '/* LICENSE */'", "package cases");
        assert_eq!(messages(&issues), vec!["Expected license not found or incorrect in the file: Test.kt."]);
    }

    #[test]
    fn file_with_absent_license_header_reports_missed_license_header() {
        assert_eq!(check("package cases", false), 1);
    }

    const HEADER_2016: &str = "//\n// Copyright 2016 Artur Bosch & Contributors\n//     http://www.apache.org/licenses/LICENSE-2.0\n// See the License for the specific language governing permissions and\n// limitations under the License.\n//\npackage cases";

    #[test]
    fn regex_reports_nothing_for_2016() {
        assert_eq!(check(HEADER_2016, true), 0);
    }

    #[test]
    fn regex_reports_nothing_for_2021() {
        assert_eq!(check(&HEADER_2016.replace("2016", "2021"), true), 0);
    }

    #[test]
    fn regex_file_with_missing_license_header() {
        assert_eq!(check("package cases", true), 1);
    }

    #[test]
    fn regex_file_with_license_header_not_on_the_first_line() {
        let code = format!("package cases\n{}", HEADER_2016.replace("2016", "2021").trim_end_matches("\npackage cases"));
        assert_eq!(check(&code, true), 1);
    }

    #[test]
    fn regex_file_with_incomplete_license_header() {
        assert_eq!(check("//\n// Copyright 2021 Artur Bosch & Contributors\n//\npackage cases", true), 1);
    }

    #[test]
    fn regex_file_with_too_many_empty_likes_in_license_header() {
        assert_eq!(check(&format!("//\n{HEADER_2016}"), true), 1);
    }

    #[test]
    fn regex_file_with_incorrect_year_in_license_header() {
        assert_eq!(check(&HEADER_2016.replace("2016", "202"), true), 1);
    }
}
