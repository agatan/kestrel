//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoWildcardImportsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper NoWildcardImports.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;

use super::common::{code_style, emit, CodeStyle, RULE_SET};
use super::import_ordering::{import_path, PatternEntry};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoWildcardImports",
            rule_set: RULE_SET,
            description: "Detects wildcard imports",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(NoWildcardImports { meta: meta.clone(), allowed: allowed_wildcard_imports(config) }),
    }
}

struct NoWildcardImports {
    meta: RuleMeta,
    /// `IJ_KOTLIN_PACKAGES_TO_USE_IMPORT_ON_DEMAND`.
    allowed: Vec<PatternEntry>,
}

impl Rule for NoWildcardImports {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &node in ctx.nodes(IMPORT_DIRECTIVE) {
            let Some(path) = import_path(tree, node) else { continue };
            if !path.is_all_under {
                continue;
            }
            if !self.allowed.iter().any(|p| p.matches(&path)) {
                emit(ctx, node, tree.start(node), "Wildcard import");
            }
        }
    }
}

/// The wrapper's `packagesToUseImportOnDemandProperty`; the editorconfig value `unset` means the
/// code style default (empty for `ktlint_official`).
fn allowed_wildcard_imports(config: &Config) -> Vec<PatternEntry> {
    let value = config.str_or("packagesToUseImportOnDemandProperty", "java.util.*,kotlinx.android.synthetic.**");
    if value == "unset" {
        if code_style(config) == CodeStyle::KtlintOfficial {
            return Vec::new();
        }
        return parse_allowed_wildcard_imports("java.util.*,kotlinx.android.synthetic.**");
    }
    parse_allowed_wildcard_imports(&value)
}

/// `parseAllowedWildcardImports` (entries are not trimmed, like upstream: `onEach { it.trim() }`
/// discards the result).
fn parse_allowed_wildcard_imports(value: &str) -> Vec<PatternEntry> {
    value
        .split(',')
        .map(|import| match import.strip_suffix("**") {
            Some(prefix) => PatternEntry::new(&format!("{prefix}*"), true, false),
            None => PatternEntry::new(import, false, false),
        })
        .collect()
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoWildcardImportsRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "NoWildcardImports";

/// Given that editorconfig property ij_kotlin_packages_to_use_import_on_demand is not set > Given the ktlint_official codestyle then the default wildcard imports allowed in other code styles are no longer allowed
#[test]
fn given_that_editorconfig_property_ij_kotlin_packages_to_use_import_on_demand_is_not_set_giv() {
    let code = r#"import a
import a.b.*
import a.b.c
import a.d.*
import foo.bar.`**`
import java.util.*
import kotlinx.android.synthetic.*"#;
    // Not set in ktlint = code style default; the wrapper always passes a value, `unset` selects the default.
    let t = lint(ID, code).code_style("ktlint_official").prop("packagesToUseImportOnDemandProperty", "unset");
    t.assert_violations(&[
        (2, 1, "Wildcard import"),
        (4, 1, "Wildcard import"),
        (6, 1, "Wildcard import"),
        (7, 1, "Wildcard import"),
    ]);
}

/// Given that editorconfig property ij_kotlin_packages_to_use_import_on_demand is not set > Given a non-ktlint_official codestyle then the default wildcard imports allowed in other code styles are no longer allowed
#[test]
fn given_that_editorconfig_property_ij_kotlin_packages_to_use_import_on_demand_is_not_set_giv_2() {
    let code = r#"import a
import a.b.*
import a.b.c
import a.d.*
import foo.bar.`**`
import java.util.*
import kotlinx.android.synthetic.*"#;
    let t = lint(ID, code).code_style("intellij_idea");
    t.assert_violations(&[
        (2, 1, "Wildcard import"),
        (4, 1, "Wildcard import"),
    ]);
}

/// Given that editorconfig property ij_kotlin_packages_to_use_import_on_demand is set > Given ktlint_official code style and the property is set with value 'unset' then packages which are accepted by IntelliJ Default are detected
#[test]
fn given_that_editorconfig_property_ij_kotlin_packages_to_use_import_on_demand_is_set_given_k() {
    let code = r#"import a.b
import kotlinx.android.synthetic.main.layout_name.*
import react.*
import react.dom.*"#;
    let t = lint(ID, code).code_style("ktlint_official").prop("packagesToUseImportOnDemandProperty", "unset");
    t.assert_violations(&[
        (2, 1, "Wildcard import"),
        (3, 1, "Wildcard import"),
        (4, 1, "Wildcard import"),
    ]);
}

/// Given that editorconfig property ij_kotlin_packages_to_use_import_on_demand is set > Given non-ktlint_official code style and the property is set with value 'unset' then packages which are accepted by IntelliJ Default are not detected
#[test]
fn given_that_editorconfig_property_ij_kotlin_packages_to_use_import_on_demand_is_set_given_n() {
    let code = r#"import a.b
import kotlinx.android.synthetic.main.layout_name.*
import react.*
import react.dom.*"#;
    let t = lint(ID, code).code_style("intellij_idea").prop("packagesToUseImportOnDemandProperty", "unset");
    t.assert_violations(&[
        (3, 1, "Wildcard import"),
        (4, 1, "Wildcard import"),
    ]);
}

/// Given that editorconfig property ij_kotlin_packages_to_use_import_on_demand is set > Given that the property is set to some packages exclusive subpackages then wildcard imports for those directories are not detected
#[test]
fn given_that_editorconfig_property_ij_kotlin_packages_to_use_import_on_demand_is_set_given_t() {
    let code = r#"import a.b
import kotlinx.android.synthetic.main.layout_name.*
import react.*
import react.dom.*"#;
    let t = lint(ID, code).prop("packagesToUseImportOnDemandProperty", "react.*,react.dom.*");
    t.assert_violations(&[(2, 1, "Wildcard import")]);
}

/// Given that editorconfig property ij_kotlin_packages_to_use_import_on_demand is set > Given that the property is set to some packages inclusive subpackages then wildcard imports for those directories are not detected
#[test]
fn given_that_editorconfig_property_ij_kotlin_packages_to_use_import_on_demand_is_set_given_t_2() {
    let code = r#"import a.b
import kotlinx.android.synthetic.main.layout_name.*
import react.*
import react.dom.*"#;
    let t = lint(ID, code).prop("packagesToUseImportOnDemandProperty", "react.**");
    t.assert_violations(&[(2, 1, "Wildcard import")]);
}

/// Given that editorconfig property ij_kotlin_packages_to_use_import_on_demand is set > Given that property is set without a value then the packages which otherwise would be accepted by IntelliJ Default are detected
#[test]
fn given_that_editorconfig_property_ij_kotlin_packages_to_use_import_on_demand_is_set_given_t_3() {
    let code = r#"import a.b
import kotlinx.android.synthetic.main.layout_name.*"#;
    let t = lint(ID, code).prop("packagesToUseImportOnDemandProperty", "");
    t.assert_violations(&[(2, 1, "Wildcard import")]);
}

}
