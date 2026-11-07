//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/SpacingAfterPackageAndImports.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part2::is_kt_element;
use crate::config::Config;
use crate::psi::{is_named_declaration, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SpacingAfterPackageAndImports",
            rule_set: "style",
            description: "Violation of the package and import statements declaration style detected.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(SpacingAfterPackageAndImports { meta: meta.clone() }),
    }
}

struct SpacingAfterPackageAndImports {
    meta: RuleMeta,
}

impl Rule for SpacingAfterPackageAndImports {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        if t.package_name().is_empty() {
            return;
        }
        let Some(import_list) = t.first_child_of_kind(NodeId::ROOT, IMPORT_LIST) else { return };
        if t.first_child_of_kind(import_list, IMPORT_DIRECTIVE).is_none() {
            return;
        }
        // checkPackageDeclaration
        if let Some(prev) = t.prev_sibling(import_list) {
            let is_package_declaration = t.kind(prev) == PACKAGE_DIRECTIVE && !t.node_text(prev).is_empty();
            if is_package_declaration || t.kind(prev) == WHITE_SPACE {
                check_linebreak_after_element(
                    ctx,
                    prev,
                    "There should be exactly one empty line in between the package declaration and the list of imports.".to_owned(),
                );
            }
        }
        // checkKtElementsDeclaration
        let mut siblings = std::iter::successors(t.next_sibling(import_list), |s| t.next_sibling(*s));
        let Some(kt_element) = siblings.find(|s| is_kt_element(t.kind(*s))) else { return };
        let Some(next) = t.next_sibling(import_list) else { return };
        if t.kind(next) == WHITE_SPACE || is_kt_element(t.kind(next)) {
            let name = if is_named_declaration(t.kind(kt_element)) { t.name(kt_element) } else { None };
            let name = name.unwrap_or("the declaration");
            check_linebreak_after_element(
                ctx,
                next,
                format!("There should be exactly one empty line in between the list of imports and the declaration of {name}."),
            );
        }
    }
}

fn check_linebreak_after_element(ctx: &mut FileContext<'_>, element: NodeId, message: String) {
    let t: &SyntaxTree = ctx.tree;
    if t.node_text(element).matches('\n').count() != 2 {
        // Whitespace is reported on its parent KtElement (the file).
        let owner = if t.kind(element) == WHITE_SPACE { t.parent(element).unwrap_or(NodeId::ROOT) } else { element };
        let n = t.node(element);
        ctx.report_range(owner, n.start, n.end, message);
    }
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/SpacingAfterPackageAndImportsSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint, lint_file, trim_indent};

    fn count(code: &str) -> usize {
        lint(super::provider(), code).len()
    }

    #[test]
    fn has_no_blank_lines_violation() {
        assert_eq!(count("package test\n\nimport a.b\n\nclass A {}"), 0);
    }

    #[test]
    fn has_a_package_and_import_declaration() {
        assert_eq!(count("package test\n\nimport a.b"), 0);
    }

    #[test]
    fn has_no_import_declaration() {
        assert_eq!(count("package test\n\nclass A {}"), 0);
    }

    #[test]
    fn has_no_package_declaration() {
        assert_eq!(count("import a.b\n\nclass A {}"), 0);
    }

    #[test]
    fn has_no_package_and_import_declaration() {
        assert_eq!(count("class A {}"), 0);
    }

    #[test]
    fn has_a_comment_declaration() {
        assert_eq!(count("import a.b\n\n// a comment"), 0);
    }

    #[test]
    fn is_an_empty_kt_file() {
        assert_eq!(count(""), 0);
    }

    #[test]
    fn has_no_package_declaration_in_script() {
        assert!(lint_file(super::provider(), "", "Test.kts", "import a.b\n\nprint(1)").is_empty());
    }

    #[test]
    fn has_no_package_and_import_declaration_in_script() {
        assert!(lint_file(super::provider(), "", "Test.kts", "print(1)").is_empty());
    }

    #[test]
    fn has_import_declarations_separated_by_new_line_in_script() {
        assert!(lint_file(super::provider(), "", "Test.kts", "import a.b\n\nimport a.c\n\nprint(1)").is_empty());
    }

    #[test]
    fn has_code_on_new_line() {
        assert_eq!(count("package test\nimport a.b\nclass A {}"), 2);
    }

    #[test]
    fn has_code_with_spaces() {
        assert_eq!(count("package test; import a.b; class A {}"), 2);
    }

    #[test]
    fn has_too_many_blank_lines() {
        assert_eq!(count("package test\n\n\nimport a.b\n\n\nclass A {}"), 2);
    }

    #[test]
    fn has_package_declarations_in_same_line() {
        assert_eq!(count("package test;import a.b;class A {}"), 2);
    }

    #[test]
    fn has_multiple_imports_in_file() {
        let code = trim_indent(
            "
            package com.my

            import kotlin.collections.List
            import kotlin.collections.Set

            class A { }
            ",
        );
        assert_eq!(count(&code), 0);
    }

    #[test]
    fn has_no_class() {
        let code = trim_indent(
            "
            package com.my.has.no.clazz

            import kotlin.collections.List
            import kotlin.collections.Set
            ",
        );
        assert_eq!(count(&code), 0);
    }

    #[test]
    fn reports_missing_blank_line_between_package_and_import_without_class() {
        assert_eq!(count("package test\nimport a.b"), 1);
    }

    #[test]
    fn reports_missing_blank_line_between_import_and_function() {
        let issues = lint(super::provider(), "package test\n\nimport a.b\nfun foo() {}");
        assert_eq!(issues.len(), 1);
        assert_eq!(
            issues[0].finding.message,
            "There should be exactly one empty line in between the list of imports and the declaration of foo."
        );
    }

    #[test]
    fn reports_missing_blank_line_between_import_and_property() {
        assert_eq!(count("package test\n\nimport a.b\nval hello = \"hola\""), 1);
    }
}
