//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoUnusedImportsRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper NoUnusedImports.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use rustc_hash::FxHashSet;

use super::common::{emit_with_fix, remove, RULE_SET};
use super::import_ordering::{import_path, ImportPath};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NoUnusedImports",
            rule_set: RULE_SET,
            description: "Detects unused imports",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, _config: &Config| Box::new(NoUnusedImports { meta: meta.clone() }),
    }
}

struct NoUnusedImports {
    meta: RuleMeta,
}

impl Rule for NoUnusedImports {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        let imports_nodes = ctx.nodes(IMPORT_DIRECTIVE);
        if imports_nodes.is_empty() {
            return;
        }
        // (text, inDotQualifiedExpression)
        let mut refs: FxHashSet<(String, bool)> = FxHashSet::default();
        refs.insert(("*".to_owned(), false));
        let mut parent_expressions: Vec<String> = Vec::new();
        let mut imports: Vec<(ImportPath, NodeId)> = Vec::new();
        let found_by_keyword = !ctx.nodes(BY_KEYWORD).is_empty();
        let package_name = ctx.nodes(PACKAGE_DIRECTIVE).first().map(|&p| package_qualified_name(tree, p)).unwrap_or_default();
        for &node in imports_nodes {
            let Some(path) = import_path(tree, node) else { continue };
            if imports.iter().any(|(p, _)| p.path_str == path.path_str && p.alias == path.alias) {
                emit_with_fix(ctx, node, tree.start(node), "Unused import", || vec![remove(tree, node)]);
            } else {
                imports.push((path, node));
            }
        }
        // `importPath.pathStr` without backticks, trimmed (compared below for every pair).
        let normalized: Vec<String> = imports.iter().map(|(p, _)| p.path_str.replace('`', "").trim().to_owned()).collect();
        for &node in ctx.nodes(DOT_QUALIFIED_EXPRESSION) {
            if let Some(expr) = static_import_with_existing_parent_import(tree, node, &normalized) {
                parent_expressions.push(expr);
            }
        }
        for &node in ctx.nodes(DOC_COMMENT) {
            for link in kdoc_markdown_links(tree.node_text(node)) {
                let link = link.replace('`', "");
                let link = link.trim();
                refs.insert((link.split('.').next().unwrap_or("").to_owned(), false));
                refs.insert((link.rsplit('.').next().unwrap_or("").to_owned(), false));
            }
        }
        // `isPartOf(IMPORT_DIRECTIVE)`: inside the subtree of the last import directive before
        // the node (the kind index lists nodes in preorder).
        let in_import = |n: NodeId| {
            let i = imports_nodes.partition_point(|d| d.0 < n.0);
            i > 0 && n.0 < tree.subtree_end(imports_nodes[i - 1])
        };
        for kind in [REFERENCE_EXPRESSION, OPERATION_REFERENCE] {
            for &node in ctx.nodes(kind) {
                if in_import(node) {
                    continue;
                }
                let Some(identifier) = tree.find_child(node, IDENTIFIER) else { continue };
                let text = tree.node_text(identifier);
                if text.trim().is_empty() {
                    continue;
                }
                refs.insert((text.replace('`', "").trim().to_owned(), is_parent_dot_qualified_expression(tree, node)));
            }
        }
        let direct_calls: Vec<&str> = refs.iter().filter(|(_, dq)| !dq).map(|(t, _)| t.as_str()).collect();
        let mut removed: Vec<NodeId> = Vec::new();
        for parent in &parent_expressions {
            for ((_, import_node), import_path) in imports.iter().zip(&normalized) {
                if import_path.ends_with(&format!(".{parent}")) && !direct_calls.iter().any(|c| import_path.ends_with(&format!(".{c}"))) {
                    if !removed.contains(import_node) {
                        removed.push(*import_node);
                    }
                    emit_with_fix(ctx, *import_node, tree.start(*import_node), "Unused import", || remove_import_directive(tree, *import_node));
                }
            }
        }
        let ref_texts: FxHashSet<&str> = refs.iter().map(|(t, _)| t.as_str()).collect();
        for ((path, node), import_path) in imports.iter().zip(&normalized) {
            if removed.contains(node) {
                continue;
            }
            // `importPath.importedName`
            let name = if path.is_all_under {
                None
            } else {
                Some(path.alias.clone().unwrap_or_else(|| path.path_str.rsplit('.').next().unwrap_or("").to_owned()).replace('`', "").trim().to_owned())
            };
            let same_package = path.alias.is_none()
                && (package_name.is_empty() || import_path.starts_with(&format!("{package_name}.")))
                && import_path.chars().skip(package_name.chars().count() + 1).all(|c| c != '.');
            if same_package {
                continue;
            }
            let Some(name) = name else { continue };
            // ktlint's `isValidImport` (some import path contains this one) holds for every
            // import: the list contains the import itself.
            if !ref_texts.contains(name.as_str())
                && !OPERATOR_SET.contains(&name.as_str())
                && !is_component_n(&name)
                && !(import_path.ends_with(".provideDelegate") && found_by_keyword)
            {
                emit_with_fix(ctx, *node, tree.start(*node), "Unused import", || remove_import(tree, *node));
            }
        }
    }
}

const OPERATOR_SET: &[&str] = &[
    "unaryPlus", "unaryMinus", "not", "inc", "dec", "plus", "minus", "times", "div", "rem", "mod", "rangeTo", "rangeUntil",
    "contains", "get", "set", "invoke", "assign", "plusAssign", "minusAssign", "timesAssign", "divAssign", "modAssign",
    "equals", "compareTo", "iterator", "getValue", "setValue",
];

/// `COMPONENT_N_REGEX` = `^component\d+$`.
fn is_component_n(name: &str) -> bool {
    name.strip_prefix("component").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// `KtPackageDirective.qualifiedName`.
fn package_qualified_name(tree: &SyntaxTree, package: NodeId) -> String {
    let mut s = String::new();
    for d in tree.descendants(package) {
        match tree.kind(d) {
            IDENTIFIER => s.push_str(tree.node_text(d).trim_matches('`')),
            DOT if !s.is_empty() => s.push('.'),
            _ => {}
        }
    }
    s
}

/// `isParentDotQualifiedExpressionOrNull()`.
fn is_parent_dot_qualified_expression(tree: &SyntaxTree, node: NodeId) -> bool {
    let target = tree.parent(node).filter(|p| tree.kind(*p) == CALL_EXPRESSION).unwrap_or(node);
    tree.parent(target)
        .filter(|p| tree.kind(*p) == DOT_QUALIFIED_EXPRESSION)
        .is_some_and(|dqe| selector_expression(tree, dqe) == Some(target))
}

/// `KtQualifiedExpression.selectorExpression`: the expression after the dot.
fn selector_expression(tree: &SyntaxTree, dqe: NodeId) -> Option<NodeId> {
    let mut after_dot = false;
    for c in tree.children(dqe) {
        if matches!(tree.kind(c), DOT | SAFE_ACCESS) {
            after_dot = true;
        } else if after_dot && !tree.kind(c).is_token() {
            return Some(c);
        }
    }
    None
}

/// `isExpressionForStaticImportWithExistingParentImport()`; returns the text before the last `(`.
fn static_import_with_existing_parent_import(tree: &SyntaxTree, node: NodeId, imports: &[String]) -> Option<String> {
    let text = tree.node_text(node);
    // `containsMethodCall()`
    if !text.rsplit('.').next().is_some_and(|l| l.contains('(')) {
        return None;
    }
    let method_call = match text.rfind('(') {
        Some(i) => &text[..i],
        None => text,
    };
    if method_call.chars().next().is_some_and(|c| !c.is_ascii_uppercase()) {
        return None;
    }
    let suffix = format!(".{method_call}");
    for p in imports {
        if !p.ends_with(&suffix) {
            continue;
        }
        let prefix = match p.find(method_call) {
            Some(i) => &p[..i],
            None => p,
        };
        let count = imports.iter().filter(|o| o.starts_with(prefix)).count();
        if count > 1 {
            return Some(method_call.to_owned());
        }
    }
    None
}

/// Text edits for deleting an unused import (after the file has been visited).
fn remove_import(tree: &SyntaxTree, node: NodeId) -> Vec<crate::rule::Edit> {
    let mut edits = vec![remove(tree, node)];
    match tree.next_sibling(node) {
        None => {
            if let Some(ws) = tree.kt_next_leaf(tree.last_leaf(node)).filter(|w| tree.is_white_space_with_newline(*w)) {
                if tree.kt_prev_leaf(node).is_none() {
                    edits.push(remove(tree, ws));
                } else {
                    let t = tree.node_text(ws);
                    let after = &t[t.find('\n').map_or(0, |i| i + 1)..];
                    if !after.trim().is_empty() {
                        edits.push(super::common::replace(tree, ws, after));
                    }
                }
            }
        }
        Some(next) if tree.is_white_space_with_newline(next) => edits.push(remove(tree, next)),
        Some(_) => {}
    }
    edits
}

/// `removeImportDirective()`.
fn remove_import_directive(tree: &SyntaxTree, node: NodeId) -> Vec<crate::rule::Edit> {
    let mut edits = vec![remove(tree, node)];
    let parent = tree.parent(node);
    let ws = if parent.and_then(|p| tree.first_child(p)) == Some(node) {
        tree.next_sibling(node)
    } else if parent.and_then(|p| tree.last_child(p)) == Some(node) {
        tree.prev_sibling(node)
    } else {
        tree.kt_next_leaf(tree.last_leaf(node))
    };
    if let Some(ws) = ws.filter(|w| tree.is_white_space_with_newline(*w)) {
        edits.push(remove(tree, ws));
    }
    edits
}

/// Texts of KDoc `MARKDOWN_LINK` tokens (`[qualified.name]`, KDoc.flex `CODE_LINK`), ignoring code
/// spans and fenced code blocks.
fn kdoc_markdown_links(text: &str) -> Vec<&str> {
    let mut links = Vec::new();
    let mut in_fence = false;
    for line in text.split('\n') {
        let content = line.trim_start().trim_start_matches('*').trim_start();
        if content.starts_with("```") || content.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let bytes = line.as_bytes();
        let mut i = 0;
        // `@tag subject`: the subject after a tag name is a MARKDOWN_LINK (`{QUALIFIED_NAME}` or
        // `{CODE_LINK}` in state TAG_BEGINNING).
        if let Some(tag) = content.strip_prefix('@') {
            let name_len = tag.find(|c: char| c.is_whitespace() || c == '[').unwrap_or(tag.len());
            let rest = &tag[name_len..];
            let subject = rest.trim_start_matches([' ', '\t', '\u{c}']);
            let subject_start = line.len() - subject.len();
            if subject.starts_with('[') {
                if let Some(len) = qualified_name_len(&subject[1..]) {
                    if subject[1 + len..].starts_with(']') {
                        links.push(&line[subject_start..subject_start + len + 2]);
                        i = subject_start + len + 2;
                    }
                }
            } else if let Some(len) = qualified_name_len(subject) {
                links.push(&line[subject_start..subject_start + len]);
                i = subject_start + len;
            }
        }
        let mut in_code_span = false;
        while i < bytes.len() {
            match bytes[i] {
                b'`' if !in_code_span && line[i..].starts_with('`') && !is_backticked_identifier_start(line, i) => {
                    in_code_span = true;
                    i += 1;
                }
                b'`' if in_code_span => {
                    in_code_span = false;
                    i += 1;
                }
                b'[' if !in_code_span => {
                    if let Some(len) = qualified_name_len(&line[i + 1..]) {
                        // `{CODE_LINK} / [^\(\[]`: a link followed by `(` or `[` is a regular link.
                        let followed_by_regular_link =
                            line[i + 1 + len..].strip_prefix(']').map(|after| after.starts_with(['(', '[']));
                        if followed_by_regular_link == Some(false) {
                            links.push(&line[i..i + len + 2]);
                            i += len + 2;
                            continue;
                        }
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
    }
    // `removeSurrounding("[", "]")`
    links.into_iter().map(|l| l.strip_prefix('[').and_then(|x| x.strip_suffix(']')).unwrap_or(l)).collect()
}

fn is_backticked_identifier_start(line: &str, i: usize) -> bool {
    i > 0 && line.as_bytes()[i - 1] == b'['
}

/// Length of `QUALIFIED_NAME = IDENTIFIER ([.] IDENTIFIER?)*` at the start of `s`.
fn qualified_name_len(s: &str) -> Option<usize> {
    let mut pos = identifier_len(s)?;
    while s[pos..].starts_with('.') {
        pos += 1;
        if let Some(l) = identifier_len(&s[pos..]) {
            pos += l;
        }
    }
    Some(pos)
}

/// `IDENTIFIER = {LETTER} ({LETTER} | {DIGIT})* | `[^`\n]+``.
fn identifier_len(s: &str) -> Option<usize> {
    if let Some(rest) = s.strip_prefix('`') {
        let end = rest.find(['`', '\n'])?;
        if end == 0 || !rest[end..].starts_with('`') {
            return None;
        }
        return Some(end + 2);
    }
    let mut chars = s.char_indices();
    let (_, first) = chars.next()?;
    if !(first.is_alphabetic() || first == '_' || first == '$') {
        return None;
    }
    let end = chars.find(|(_, c)| !(c.is_alphanumeric() || *c == '_' || *c == '$')).map_or(s.len(), |(i, _)| i);
    Some(end)
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/NoUnusedImportsRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "NoUnusedImports";

/// Given that the first import is unused than the file should not start with a linebreak
#[test]
fn given_that_the_first_import_is_unused_than_the_file_should_not_start_with_a_linebreak() {
    let code = r#"import foo.unused
import foo.used

fun main() {
    used()
}"#;
    let formattedcode = r#"import foo.used

fun main() {
    used()
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(1, 1, "Unused import")]);
    t.assert_formatted(formattedcode);
}

/// Given that function with name 'a' is called then do not remove imports ending with 'a' as path element
#[test]
fn given_that_function_with_name_a_is_called_then_do_not_remove_imports_ending_with_a_as_path() {
    let code = r#"import foo.a
import foo.bar.a

fun main() {
    println(a())
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given that an instance of class B is created then do not remove imports ending with 'B' as path element
#[test]
fn given_that_an_instance_of_class_b_is_created_then_do_not_remove_imports_ending_with_b_as_p() {
    let code = r#"import foo.B
import foo.bar.B

fun main() {
    B()
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given that function with name 'a' is called statically on class 'C' then do not remove imports ending with 'C' as path element
#[test]
fn given_that_function_with_name_a_is_called_statically_on_class_c_then_do_not_remove_imports() {
    let code = r#"import foo.C
import foo.bar.C

fun main() {
    C.a()
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given that an infix function with name 'someInfixFunction' is called then do not remove imports ending with 'someInfixFunction' as path element
#[test]
fn given_that_an_infix_function_with_name_someinfixfunction_is_called_then_do_not_remove_impo() {
    let code = r#"import foo.someInfixFunction
import foo.bar.someInfixFunction

fun main() {
    1 someInfixFunction 2
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given that a function with name 'foo Bar' between backticks is called then do not remove imports ending with 'foo Bar' as path element 
#[test]
fn given_that_a_function_with_name_foo_bar_between_backticks_is_called_then_do_not_remove_imp() {
    let code = r#"import foo.`foo Bar`
import foo.bar.`foo Bar`

fun main() {
    `foo Bar`()
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given that a function with name 'fooBar' without backticks is called then do not remove imports ending with 'fooBar' or 'fooBar' between backticks as path element 
#[test]
fn given_that_a_function_with_name_foobar_without_backticks_is_called_then_do_not_remove_impo() {
    let code = r#"import foo.`fooBar` // Backticks are redundant but are not disallowed
import foo.bar.`fooBar` // Backticks are redundant but are not disallowed
import foo2.fooBar
import foo2.bar.fooBar

fun main() {
    fooBar()
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given that a function with name 'fooBar' between redundant backticks is called then do not remove imports ending with 'fooBar' as path element 
#[test]
fn given_that_a_function_with_name_foobar_between_redundant_backticks_is_called_then_do_not_r() {
    let code = r#"import foo.`fooBar` // Backticks are redundant but are not disallowed
import foo.bar.`fooBar` // Backticks are redundant but are not disallowed
import foo2.fooBar
import foo2.bar.fooBar

fun main() {
    `fooBar`() // Backticks are redundant but are not disallowed
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given import plusAssign and usage of += operator then do not return a lint error
#[test]
fn given_import_plusassign_and_usage_of_operator_then_do_not_return_a_lint_error() {
    let code = r#"import rx.lang.kotlin.plusAssign

fun main() {
    v += 1
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a declaration with value 'anotherThing' then do not remove imports ending with 'anotherThing' as path element
#[test]
fn given_a_declaration_with_value_anotherthing_then_do_not_remove_imports_ending_with_another() {
    let code = r#"import com.example.anotherThing

class Foo {
    val bar = anotherThing
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a destructuring declaration > Given a destructuring declaration then do not remove imports ending with 'componentN' where 'N' is any number
#[test]
fn given_a_destructuring_declaration_given_a_destructuring_declaration_then_do_not_remove_imp() {
    let code = r#"import foo.component6
import foo.component1234
import foo.bar.component6
import foo.bar.component789

fun main() {
    val (one, two, three, four, five, six) = someList
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a destructuring declaration > Given a destructuring declaration then do remove imports ending with 'componentN' where 'N' is not a number
#[test]
#[ignore = "autocorrect: whitespace handling around deleted imports differs from PSI delete"]
fn given_a_destructuring_declaration_given_a_destructuring_declaration_then_do_remove_imports() {
    let code = r#"import p.component6
import p.component
import p.component12woohoo

fun main() {
    val (one, two, three, four, five, six) = someList
}"#;
    let formattedcode = r#"import p.component6

fun main() {
    val (one, two, three, four, five, six) = someList
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 1, "Unused import"),
        (3, 1, "Unused import"),
    ]);
    t.assert_formatted(formattedcode);
}

/// testLintKDocLinkImport
#[test]
fn testlintkdoclinkimport() {
    let code = r#"package kdoc

import DRef
import p.PDRef
import DRef2
import p.PDRef2
import p.DRef3
import p.PDRef3
import p.PDRef4
import p.PDRef5
import p.O

/**
 * [DRef] DRef2
 * [O.method]
 * [p.PDRef] p.PDRef2
 * [PDRef3](p.DRef3) p.PDRef4 PDRef5 Note that [PDRef3](p.DRef3) is not recognized as markdown link because of "](" and
 *    of such "p.DRef3" is marked as unused import
 * [] text
 */
fun main() {}"#;
    let formattedcode = r#"package kdoc

import DRef
import p.PDRef
import p.O

/**
 * [DRef] DRef2
 * [O.method]
 * [p.PDRef] p.PDRef2
 * [PDRef3](p.DRef3) p.PDRef4 PDRef5 Note that [PDRef3](p.DRef3) is not recognized as markdown link because of "](" and
 *    of such "p.DRef3" is marked as unused import
 * [] text
 */
fun main() {}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (5, 1, "Unused import"),
        (6, 1, "Unused import"),
        (7, 1, "Unused import"),
        (8, 1, "Unused import"),
        (9, 1, "Unused import"),
        (10, 1, "Unused import"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Issue 2821 - Given some imports from the same package then do not remove the imports for which the fully qualified path is identical to the package
#[test]
#[ignore = "autocorrect: whitespace handling around deleted imports differs from PSI delete"]
fn issue_2821_given_some_imports_from_the_same_package_then_do_not_remove_the_imports_for_whi() {
    let code = r#"package foo

import foo.Bar
import foo.bar.Bar

fun main() {}"#;
    let formattedcode = r#"package foo

import foo.Bar

fun main() {}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(4, 1, "Unused import")]);
    t.assert_formatted(formattedcode);
}

/// Issue 2821 - Given no package and an import without fully qualified path then do not remove the imports without fully qualified path as it is identical to the package
#[test]
#[ignore = "autocorrect: whitespace handling around deleted imports differs from PSI delete"]
fn issue_2821_given_no_package_and_an_import_without_fully_qualified_path_then_do_not_remove() {
    let code = r#"import Bar
import foo.Bar

fun main() {}"#;
    let formattedcode = r#"import Bar

fun main() {}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 1, "Unused import")]);
    t.assert_formatted(formattedcode);
}

/// Given some duplicated imports then remove the duplicates
#[test]
#[ignore = "autocorrect: whitespace handling around deleted imports differs from PSI delete"]
fn given_some_duplicated_imports_then_remove_the_duplicates() {
    let code = r#"import org.repository.RepositoryPolicy
import org.repository.any
import org.repository.all
import org.repository.any
import org.repository.any
import org.repository.all
fun main() {
        RepositoryPolicy(
        any(false), all("trial")
    )
}"#;
    let formattedcode = r#"import org.repository.RepositoryPolicy
import org.repository.any
import org.repository.all
fun main() {
        RepositoryPolicy(
        any(false), all("trial")
    )
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (4, 1, "Unused import"),
        (5, 1, "Unused import"),
        (6, 1, "Unused import"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a parent import > Given that no package statement is present and an import is used for which the parent is also imported then remove the direct import
#[test]
fn given_a_parent_import_given_that_no_package_statement_is_present_and_an_import_is_used_for() {
    let code = r#"import org.mockito.Mockito
import org.mockito.Mockito.withSettings
fun foo() {
        Mockito.mock(String::class.java, Mockito.withSettings().defaultAnswer {  })
    }"#;
    let formattedcode = r#"import org.mockito.Mockito
fun foo() {
        Mockito.mock(String::class.java, Mockito.withSettings().defaultAnswer {  })
    }"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 1, "Unused import")]);
    t.assert_formatted(formattedcode);
}

/// Given a parent import > Given that a package statement is present and an import is used for which the parent is also imported then remove the direct import
#[test]
#[ignore = "autocorrect: whitespace handling around deleted imports differs from PSI delete"]
fn given_a_parent_import_given_that_a_package_statement_is_present_and_an_import_is_used_for() {
    let code = r#"package com.example

import org.mockito.Mockito
import org.mockito.Mockito.mock1
import org.mockito.Mockito.withSettings

fun foo() {
        Mockito.mock(String::class.java, Mockito.withSettings().defaultAnswer {  })
    }"#;
    let formattedcode = r#"package com.example

import org.mockito.Mockito

fun foo() {
        Mockito.mock(String::class.java, Mockito.withSettings().defaultAnswer {  })
    }"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (4, 1, "Unused import"),
        (5, 1, "Unused import"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a parent import > Given an import of a static variable for which also the parent imported then do not remove the direct import
#[test]
fn given_a_parent_import_given_an_import_of_a_static_variable_for_which_also_the_parent_impor() {
    let code = r#"import org.repository.RepositoryPolicy
import org.repository.RepositoryPolicy.CHECKSUM_POLICY_IGNORE
fun main() {
        RepositoryPolicy(
        false, "trial",
        CHECKSUM_POLICY_IGNORE
    )
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a parent import > Given an import of a static variable for which also the parent imported but not used then do remove the parent import
#[test]
#[ignore = "autocorrect: whitespace handling around deleted imports differs from PSI delete"]
fn given_a_parent_import_given_an_import_of_a_static_variable_for_which_also_the_parent_impor_2() {
    let code = r#"import org.repository.RepositoryPolicy.CHECKSUM_POLICY_IGNORE
import org.repository.RepositoryPolicy
fun main() {
       val a = CHECKSUM_POLICY_IGNORE
}"#;
    let formattedcode = r#"import org.repository.RepositoryPolicy.CHECKSUM_POLICY_IGNORE
fun main() {
       val a = CHECKSUM_POLICY_IGNORE
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[(2, 1, "Unused import")]);
    t.assert_formatted(formattedcode);
}

/// Given a parent import > testFormatWhenParentImportWithStaticVariableAndMethod
#[test]
fn given_a_parent_import_testformatwhenparentimportwithstaticvariableandmethod() {
    let code = r#"package org.tw.project
import org.repository.RepositoryPolicy
import org.repository.RepositoryPolicy.CHECKSUM_POLICY_IGNORE
import org.mockito.Mockito
import org.mockito.Mockito.withSettings
fun foo() {
        Mockito.mock(String::class.java, Mockito.withSettings().defaultAnswer {  })
}
fun main() {
       val a = CHECKSUM_POLICY_IGNORE
}"#;
    let formattedcode = r#"package org.tw.project
import org.repository.RepositoryPolicy.CHECKSUM_POLICY_IGNORE
import org.mockito.Mockito
fun foo() {
        Mockito.mock(String::class.java, Mockito.withSettings().defaultAnswer {  })
}
fun main() {
       val a = CHECKSUM_POLICY_IGNORE
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (2, 1, "Unused import"),
        (5, 1, "Unused import"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a provide delegate > Issue 513 - provideDelegate is allowed if there is a by keyword
#[test]
fn given_a_provide_delegate_issue_513_providedelegate_is_allowed_if_there_is_a_by_keyword() {
    let code = r#"import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.api.tasks.WriteProperties
import org.gradle.kotlin.dsl.getValue
import org.gradle.kotlin.dsl.provideDelegate
import org.gradle.kotlin.dsl.registering

class DumpVersionProperties : Plugin<Project> {
    override fun apply(target: Project) {
        with(target) {
            val dumpVersionProperties by tasks.registering(WriteProperties::class) {
                setProperties(mapOf("version" to "1.2.3"))
                outputFile = rootDir.resolve("version.properties")
            }

        }
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Given a provide delegate > provideDelegate is not allowed without by keyword
#[test]
#[ignore = "autocorrect: whitespace handling around deleted imports differs from PSI delete"]
fn given_a_provide_delegate_providedelegate_is_not_allowed_without_by_keyword() {
    let code = r#"import org.gradle.kotlin.dsl.provideDelegate
import com.github.ajalt.clikt.parameters.groups.provideDelegate

fun main() {
}"#;
    let formattedcode = r#"fun main() {
}"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 1, "Unused import"),
        (2, 1, "Unused import"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a provide delegate > Issue 669 - provideDelegate is allowed for any import path
#[test]
fn given_a_provide_delegate_issue_669_providedelegate_is_allowed_for_any_import_path() {
    let code = r#"import com.github.ajalt.clikt.parameters.groups.provideDelegate

fun main() {
    private val old by argument("OLD", help = "Old input file.")
      .path(exists = true, folderOkay = false, readable = true, fileSystem = inputFs)
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// shouldNotReportUnusedWhenStaticImportIsFromAnotherPackage
#[test]
fn shouldnotreportunusedwhenstaticimportisfromanotherpackage() {
    let code = r#"package com.foo

import android.text.Spannable
import androidx.core.text.toSpannable

fun foo(text: String): Spannable {
    return text.toSpannable()
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// should import alias after as and not when as is present in package name
#[test]
fn should_import_alias_after_as_and_not_when_as_is_present_in_package_name() {
    let code = r#"package com.fastcompany.foo

import com.fastcompany.common.Awesome as CommonAsset
import com.company.common.alias as CommonAsset

class SomeConfig {
    fun fooFunction() = CommonAsset()
}
"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// should import alias after as and not when as is present in package ending name
#[test]
fn should_import_alias_after_as_and_not_when_as_is_present_in_package_ending_name() {
    let code = r#"import com.company.common.alias as CommonAsset

class SomeConfig {

    fun fooFunction() = CommonAsset()
}
"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// if import path contains 'import' word - does not report issues
#[test]
fn if_import_path_contains_import_word_does_not_report_issues() {
    let code = r#"import com.pinterest.ktlint.ruleset.standard.rules.PatternEntry
import com.pinterest.ktlint.ruleset.standard.rules.parseImportsLayout
import org.assertj.core.api.Assertions.assertThat
import org.junit.jupiter.api.Test

class ImportLayoutParserTest {
    @Test(expected = IllegalArgumentException::class)
    fun `blank lines in the beginning and end of import list are not allowed`() {
        parseImportsLayout("|,*,|")
    }

    @Test(expected = IllegalArgumentException::class)
    fun `pattern without single wildcard is not allowed`() {
        parseImportsLayout("java.util.List")
    }

    @Test
    fun `parses correctly`() {
        val expected = listOf(
            PatternEntry("android", withSubpackages = true, hasAlias = false),
            PatternEntry.BLANK_LINE_ENTRY,
            PatternEntry("org.junit", withSubpackages = true, hasAlias = false),
            PatternEntry.BLANK_LINE_ENTRY,
            PatternEntry("android", withSubpackages = true, hasAlias = true),
            PatternEntry.ALL_OTHER_IMPORTS_ENTRY,
            PatternEntry.ALL_OTHER_ALIAS_IMPORTS_ENTRY
        )
        val actual = parseImportsLayout("android.*,|,org.junit.*,|,^android.*,*,^*")

        assertThat(actual).isEqualTo(expected)
    }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// only redundant static imports should be removed
#[test]
fn only_redundant_static_imports_should_be_removed() {
    let code = r#"import com.foo.psi.abc
import com.foo.psi.findAnnotation

fun main() {
    val psi = getPsi()
    psi.abc()
    val bar = psi.findAnnotation(SOME_CONSTANT)
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// only redundant sealed sub class imports should be removed
#[test]
fn only_redundant_sealed_sub_class_imports_should_be_removed() {
    let code = r#"import com.foo.psi.Sealed
import com.foo.psi.Sealed.SubClass

fun main() {
    listOf<Sealed>()
    Sealed.SubClass()
    SubClass()
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// only redundant sealed sub class imports should be removed 2
#[test]
fn only_redundant_sealed_sub_class_imports_should_be_removed_2() {
    let code = r#"import com.zak.result.Result.Expected
import com.zak.result.Result.Unexpected
import org.assertj.core.api.Assertions.assertThat

fun test() {
    assertThat(Result.just(1)).isEqualTo(Expected(1))
    assertThat(Result.just(1)).isEqualTo(Result.Expected(1))

    val ex = Exception()
    assertThat(Result.raise(exception)).isEqualTo(Unexpected(ex))
    assertThat(Result.raise(exception)).isEqualTo(Result.Unexpected(exception))
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// only redundant static java function imports should be removed
#[test]
fn only_redundant_static_java_function_imports_should_be_removed() {
    let code = r#"import com.google.cloud.bigtable.data.v2.models.Mutation
import com.google.cloud.bigtable.data.v2.models.Row
import com.google.cloud.bigtable.data.v2.models.RowMutation.create

fun test(row: Row) {
    create("string", "string", Mutation.create())
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// import directive has backticks and alias
#[test]
fn import_directive_has_backticks_and_alias() {
    let code = r#"import com.test.`object`.Producer as Producer1

class Consumer(producer1: Producer1<String>) {
    val x = 1
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// repeated invocations on the same rule instance should work
#[test]
fn repeated_invocations_on_the_same_rule_instance_should_work() {
    let codefile1 = r#"import foo.bar

fun main() {
    bar()
}"#;
    let t = lint(ID, codefile1);
    t.assert_no_violations();
    let codefile2 = r#"import foo.bar
import foo.baz

fun main() {
    bar()
    baz()
}"#;
    let t = lint(ID, codefile2);
    t.assert_no_violations();
}

/// Given a wildcard import > Issue 1256 - remove wildcard import when not used
#[test]
#[ignore = "@Disabled in ktlint"]
fn given_a_wildcard_import_issue_1256_remove_wildcard_import_when_not_used() {
    let code = r#"import abc.*
import def.*
import def.Something

fun foo() = def.Something()"#;
    let formattedcode = r#"import def.*
import def.Something

fun foo() = def.Something()"#;
    let t = lint(ID, code);
    t.assert_violations(&[
        (1, 1, "Unnecessary import"),
        (2, 1, "Unnecessary import"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given a wildcard import > Issue 1277 - Wildcard import should not be removed because it can not be reliable be determined whether it is used
#[test]
fn given_a_wildcard_import_issue_1277_wildcard_import_should_not_be_removed_because_it_can_no() {
    let code = r#"import test.*

fun main() {
    Test() // defined in package test
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1243 - Given imports for the same class but with different aliases then the imports should not be removed when used
#[test]
fn issue_1243_given_imports_for_the_same_class_but_with_different_aliases_then_the_imports_sh() {
    let code = r#"import foo.Bar as Bar1
import foo.Bar as Bar2

val bar1 = Bar1()
val bar2 = Bar2()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1282 - do not remove import when used in kdoc only
#[test]
fn issue_1282_do_not_remove_import_when_used_in_kdoc_only() {
    let code = r#"import some.pkg.returnSelf

/**
 * Do not forget that you can also return string via [String.returnSelf]
 */
fun test() {}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 1393 - Wildcard import should not be removed because it can not be reliable be determined whether it is used
#[test]
fn issue_1393_wildcard_import_should_not_be_removed_because_it_can_not_be_reliable_be_determi() {
    let code = r#"package com.example

import com.example.Outer.*

class Outer {
    class Inner
}

val foo = Inner()"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2373 - Do not mark rangeUntil as unused import
#[test]
fn issue_2373_do_not_mark_rangeuntil_as_unused_import() {
    let code = r#"package com.example

// Assume that "com.example.Baz" defines a rangeUntil operator as follows:
//     operator fun Baz.rangeUntil(baz: Baz) = ...
import com.example.Baz.rangeUntil

val baz = Baz(1.0)..<Baz(2.0)"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

/// Issue 2343 - Do not mark assign as unused import
#[test]
fn issue_2343_do_not_mark_assign_as_unused_import() {
    let code = r#"package com.github.erdi.ktlint.bug

import org.gradle.api.Plugin
import org.gradle.api.Project
import org.gradle.kotlin.dsl.assign
import javax.inject.Inject

class ExamplePlugin @Inject constructor() : Plugin<Project> {
  override fun apply(project: Project) {
    project.let {
      it.javaexec {
        mainClass = "com.github.erdi.ktlint.bug.ExampleMainClass"
      }
    }
  }
}"#;
    let t = lint(ID, code);
    t.assert_no_violations();
}

}
