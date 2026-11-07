//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FilenameRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper Filename.kt (detekt contributors; Apache License 2.0).
//!
//! The file path is `KtFile.virtualFilePath`; under detekt every linted file has a path, here
//! `ctx.path`. Files whose path does not end with `.kt` (scripts) or ends with `package.kt` are
//! ignored.

use std::sync::LazyLock;

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};
use regex::Regex;

use super::class_name::{
    regex_ignoring_diacritics_and_strokes_on_letters, remove_surrounding_backticks,
};
use super::common::{emit, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "Filename",
            rule_set: RULE_SET,
            description: "Checks if top level class matches the filename",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(Filename { meta: meta.clone() }),
    }
}

/// `PASCAL_CASE_REGEX` (`\d` spelled `0-9`, see `regex_ignoring_diacritics_and_strokes_on_letters`).
static PASCAL_CASE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| regex_ignoring_diacritics_and_strokes_on_letters("[A-Z][A-Za-z0-9]*"));

const NON_CLASS_RELATED_TOP_LEVEL_DECLARATION_TYPES: [SyntaxKind; 3] =
    [OBJECT_DECLARATION, TYPEALIAS, PROPERTY];

/// `TopLevelDeclaration(elementType, identifier)`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct TopLevelDeclaration<'a> {
    element_type: SyntaxKind,
    identifier: &'a str,
}

struct Filename {
    meta: RuleMeta,
}

impl Rule for Filename {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let file_path = ctx.path;
        if !file_path.ends_with(".kt") || file_path.ends_with("package.kt") {
            // ignore all non ".kt" files (including ".kts")
            return;
        }
        // `replace('\\', '/').substringAfterLast("/").substringBefore(".")`
        let after_slash = file_path.rsplit(['/', '\\']).next().unwrap_or("");
        let file_name = after_slash.split('.').next().unwrap_or("");

        let tree = ctx.tree;
        let root = NodeId::ROOT;
        let top_level_class_declarations = top_level_declarations(tree, Some(CLASS));
        let message = if top_level_class_declarations.len() == 1 {
            let class_name = top_level_class_declarations[0].identifier;
            if has_top_level_declaration_not_extending(tree, class_name) {
                should_match_pascal_case(file_name)
            } else {
                // If the file only contains one (non-private) top level class and possibly some extension
                // functions of that class, then its filename should be identical to the class name.
                (file_name != class_name).then(|| {
                    format!(
                        "File '{file_name}.kt' contains a single class, and possibly related top level declarations for that \
                         class. The file should be named after the class, '{class_name}.kt'"
                    )
                })
            }
        } else {
            let top_level_declarations = top_level_declarations(tree, None);
            match top_level_declarations.as_slice() {
                [declaration]
                    if matches!(declaration.element_type, OBJECT_DECLARATION | TYPEALIAS) =>
                {
                    let pascal_case_identifier = to_pascal_case(declaration.identifier);
                    (file_name != pascal_case_identifier).then(|| {
                        format!(
                            "File '{file_name}.kt' contains a single top level declaration and should be named \
                             '{pascal_case_identifier}.kt'"
                        )
                    })
                }
                _ => should_match_pascal_case(file_name),
            }
        };
        if let Some(message) = message {
            emit(ctx, root, 0, message);
        }
    }
}

fn should_match_pascal_case(file_name: &str) -> Option<String> {
    (!PASCAL_CASE_REGEX.is_match(file_name))
        .then(|| format!("File name '{file_name}.kt' should conform PascalCase"))
}

/// `replaceFirstChar { it.uppercaseChar() }` (single-char uppercase mapping).
fn to_pascal_case(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => {
            let mut upper = first.to_uppercase();
            // `Char.uppercaseChar()` keeps the char when its uppercase form is not a single char.
            let c = match (upper.next(), upper.next()) {
                (Some(u), None) => u,
                _ => first,
            };
            let mut r = String::with_capacity(s.len());
            r.push(c);
            r.push_str(chars.as_str());
            r
        }
        None => String::new(),
    }
}

/// `topLevelDeclarations(elementType)`: distinct (element type, unquoted identifier) of the
/// non-private root children (of the given type) that have an IDENTIFIER child.
fn top_level_declarations(
    tree: &SyntaxTree,
    element_type: Option<SyntaxKind>,
) -> Vec<TopLevelDeclaration<'_>> {
    let mut result: Vec<TopLevelDeclaration<'_>> = Vec::new();
    for child in tree.children(NodeId::ROOT) {
        if element_type.is_some_and(|t| tree.kind(child) != t)
            || !does_not_have_private_modifier(tree, child)
        {
            continue;
        }
        let Some(identifier) = tree.find_child(child, IDENTIFIER) else {
            continue;
        };
        let declaration = TopLevelDeclaration {
            element_type: tree.kind(child),
            identifier: remove_surrounding_backticks(tree.node_text(identifier)),
        };
        if !result.contains(&declaration) {
            result.push(declaration);
        }
    }
    result
}

fn does_not_have_private_modifier(tree: &SyntaxTree, node: NodeId) -> bool {
    tree.find_child(node, MODIFIER_LIST)
        .is_none_or(|ml| tree.children(ml).all(|c| tree.node_text(c) != "private"))
}

fn has_top_level_declaration_not_extending(tree: &SyntaxTree, class_name: &str) -> bool {
    tree.children(NodeId::ROOT)
        .filter(|&c| does_not_have_private_modifier(tree, c))
        .any(|c| {
            NON_CLASS_RELATED_TOP_LEVEL_DECLARATION_TYPES.contains(&tree.kind(c))
                || is_function_not_extending(tree, c, class_name)
        })
}

/// `isFunctionNotExtending`: uses the first TYPE_REFERENCE child of the function (the receiver
/// type if present, else the return type).
fn is_function_not_extending(tree: &SyntaxTree, node: NodeId, class_name: &str) -> bool {
    tree.kind(node) == FUN
        && tree
            .find_child(node, TYPE_REFERENCE)
            .is_none_or(|t| !tree.node_text(t).contains(class_name))
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/FilenameRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "Filename";
    const NON_PASCAL_CASE_NAME: &str = "nonPascalCaseName.kt";
    const UNEXPECTED_FILE_NAME: &str = "UnexpectedFileName.kt";
    const SINGLE_CLASS_MSG: &str = "File 'UnexpectedFileName.kt' contains a single class, and possibly related top level \
                                    declarations for that class. The file should be named after the class, 'Foo.kt'";
    const NON_PASCAL_MSG: &str = "File name 'nonPascalCaseName.kt' should conform PascalCase";

    #[test]
    fn given_a_kotlin_script_file_then_ignore_it() {
        lint(ID, "class Foo")
            .path("/some/path/Bar.kts")
            .assert_no_violations();
    }

    #[test]
    fn given_a_file_with_name_package_dot_kt_then_ignore_the_rule_for_this_file() {
        lint(ID, "class Foo")
            .path("/some/path/package.kt")
            .assert_no_violations();
    }

    #[test]
    fn test_file_without_top_level_declarations() {
        lint(ID, "/*\n * copyright\n */")
            .path("/some/path/A.kt")
            .assert_no_violations();
    }

    #[test]
    fn given_a_file_without_a_top_level_class_declaration_then_the_filename_should_conform_to_pascal_case(
    ) {
        lint(ID, "/*\n * copyright\n */")
            .path(&format!("/some/path/{NON_PASCAL_CASE_NAME}"))
            .assert_violations(&[(1, 1, NON_PASCAL_MSG)]);
    }

    #[test]
    fn given_a_file_containing_a_single_declaration_of_a_class_type_then_the_filename_should_match_the_class_name(
    ) {
        for code in [
            "class Foo",
            "class `Foo`",
            "data class Foo",
            "data class `Foo`",
            "enum class Foo",
            "enum class `Foo`",
            "sealed class Foo",
            "sealed class `Foo`",
            "interface Foo",
            "interface `Foo`",
        ] {
            lint(ID, code)
                .path(&format!("/some/path/{UNEXPECTED_FILE_NAME}"))
                .assert_violations(&[(1, 1, SINGLE_CLASS_MSG)]);
        }
    }

    #[test]
    fn given_a_file_containing_one_top_level_declaration_then_the_file_should_be_named_after_the_identifier(
    ) {
        for code in ["object Foo", "typealias Foo = String"] {
            lint(ID, code).path(UNEXPECTED_FILE_NAME).assert_violations(&[(
                1,
                1,
                "File 'UnexpectedFileName.kt' contains a single top level declaration and should be named 'Foo.kt'",
            )]);
        }
    }

    #[test]
    fn given_a_file_containing_one_top_level_then_the_file_should_conform_to_pascal_case() {
        for code in [
            "val foo",
            "const val FOO",
            "fun String.foo() = {}",
            "fun foo() = {}",
            "operator fun Foo.plus(other: Foo): Foo { /* ... */ }",
        ] {
            lint(ID, code)
                .path(NON_PASCAL_CASE_NAME)
                .assert_violations(&[(1, 1, NON_PASCAL_MSG)]);
        }
    }

    #[test]
    fn given_a_single_top_level_property_and_one_private_top_level_class_then_the_file_should_conform_to_pascal_case(
    ) {
        for top_level_declaration in ["val foo", "const val FOO"] {
            let code = format!("{top_level_declaration}\n\nprivate class Bar");
            lint(ID, &code)
                .path(NON_PASCAL_CASE_NAME)
                .assert_violations(&[(1, 1, NON_PASCAL_MSG)]);
        }
    }

    #[test]
    fn given_a_single_top_level_class_and_another_non_private_declaration_not_extending_that_class_then_pascal_case(
    ) {
        for other in [
            "fun String.bar() = {}",
            "fun bar() = {}",
            "object Bar",
            "typealias Bar = String",
            "val bar",
        ] {
            let code = format!("class Foo\n{other}");
            lint(ID, &code)
                .path(NON_PASCAL_CASE_NAME)
                .assert_violations(&[(1, 1, NON_PASCAL_MSG)]);
        }
    }

    #[test]
    fn given_a_single_top_level_class_and_another_private_or_extending_declaration_then_named_after_that_class(
    ) {
        for other in ["fun Foo.foo() = {}", "private object Bar"] {
            let code = format!("class Foo\n{other}");
            lint(ID, &code)
                .path(UNEXPECTED_FILE_NAME)
                .assert_violations(&[(1, 1, SINGLE_CLASS_MSG)]);
        }
    }

    #[test]
    fn issue_1530_given_a_file_which_name_should_match_pascal_case_then_this_name_may_also_contain_letters_with_diacritics(
    ) {
        lint(ID, "// some code")
            .path("ŸëšThïsĮsÂllòwed123.kt")
            .assert_no_violations();
    }

    // detekt RulesWhichCantBeCorrectedSpec (detekt lints snippets as `Test.kt`)
    #[test]
    fn detekt_filename_findings_cannot_be_corrected() {
        let t = lint(ID, "class NotTheFilename").path("Test.kt");
        t.assert_violations(&[(
            1,
            1,
            "File 'Test.kt' contains a single class, and possibly related top level declarations for that class. The file \
             should be named after the class, 'NotTheFilename.kt'",
        )]);
        t.assert_formatted("class NotTheFilename");
    }

    #[test]
    fn windows_path_separators() {
        lint(ID, "class Foo")
            .path("C:\\some\\path\\Foo.kt")
            .assert_no_violations();
    }
}
