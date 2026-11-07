//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/ImportOrderingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata and configuration from detekt-rules-ktlint-wrapper ImportOrdering.kt (detekt contributors;
//! Apache License 2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::common::{emit, emit_with_fix, is_android, replace, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "ImportOrdering",
            rule_set: RULE_SET,
            description: "Detects imports in non default order",
            active_by_default: true,
            requires_types: false,
            autocorrect: true,
        },
        create: |meta, config: &Config| Box::new(ImportOrdering { meta: meta.clone(), layout: parse_layout_property(&config.str_or("layout", if is_android(config) { ASCII_LAYOUT } else { IDEA_LAYOUT })) }),
    }
}

struct ImportOrdering {
    meta: RuleMeta,
    layout: Vec<PatternEntry>,
}

impl Rule for ImportOrdering {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &list in ctx.nodes(IMPORT_LIST) {
            if tree.is_leaf(list) {
                continue;
            }
            self.visit_import_list(ctx, tree, list);
        }
    }
}

impl ImportOrdering {
    fn error_message(&self) -> &'static str {
        if self.layout == parse_imports_layout(IDEA_LAYOUT).expect("valid") {
            IDEA_ERROR_MESSAGE
        } else if self.layout == parse_imports_layout(ASCII_LAYOUT).expect("valid") {
            ASCII_ERROR_MESSAGE
        } else {
            CUSTOM_ERROR_MESSAGE
        }
    }

    fn visit_import_list(&self, ctx: &mut FileContext<'_>, tree: &SyntaxTree, list: NodeId) {
        // getUniqueImportsAndBlankLines
        let mut imports: Vec<NodeId> = Vec::new();
        let mut seen: Vec<&str> = Vec::new();
        let mut duplicates = false;
        for c in tree.children(list) {
            let k = tree.kind(c);
            if k == WHITE_SPACE && tree.node_text(c).bytes().filter(|b| *b == b'\n').count() > 1 {
                imports.push(c);
            } else if k == IMPORT_DIRECTIVE {
                let t = tree.node_text(c);
                if seen.contains(&t) {
                    duplicates = true;
                    emit(ctx, list, tree.start(c), format!("Duplicate '{t}' found"));
                } else {
                    seen.push(t);
                    imports.push(c);
                }
            }
        }
        let has_comments = tree.children(list).any(|c| matches!(tree.kind(c), BLOCK_COMMENT | EOL_COMMENT));
        let mut directives: Vec<(NodeId, ImportPath)> =
            imports.iter().filter(|i| tree.kind(**i) == IMPORT_DIRECTIVE).filter_map(|&i| import_path(tree, i).map(|p| (i, p))).collect();
        directives.sort_by(|(_, a), (_, b)| {
            self.find_import_index(a).cmp(&self.find_import_index(b)).then_with(|| a.sort_key().cmp(&b.sort_key()))
        });
        // `None` stands for an inserted blank line ("\n\n").
        let mut sorted: Vec<Option<NodeId>> = Vec::new();
        let mut prev: Option<&ImportPath> = None;
        for (node, path) in &directives {
            let index1 = prev.map_or(-1, |p| self.find_import_index(p));
            let index2 = self.find_import_index(path);
            let blank = ((index1 + 1)..index2).any(|i| self.layout[i as usize] == PatternEntry::blank_line());
            if blank && prev.is_some() {
                sorted.push(None);
            }
            sorted.push(Some(*node));
            prev = Some(path);
        }
        if has_comments {
            emit(ctx, list, tree.start(list), format!("{} -- no autocorrection due to comments in the import list", self.error_message()));
            return;
        }
        let custom = self.error_message() == CUSTOM_ERROR_MESSAGE;
        let too_much_whitespace = tree.children(list).any(|c| tree.is_white_space_without_newline(c)) && !custom;
        let equal = imports.len() == sorted.len()
            && imports.iter().zip(&sorted).all(|(a, b)| match b {
                None => tree.kind(*a) == WHITE_SPACE && tree.node_text(*a) == "\n\n",
                Some(b) => a == b,
            });
        let fix = || {
            let mut s = String::new();
            for (i, item) in sorted.iter().enumerate() {
                match item {
                    None => s.push_str("\n\n"),
                    Some(n) => {
                        s.push_str(tree.node_text(*n));
                        if sorted.get(i + 1).is_some_and(|x| x.is_some()) {
                            s.push('\n');
                        }
                    }
                }
            }
            vec![replace(tree, list, s)]
        };
        if !equal || too_much_whitespace {
            emit_with_fix(ctx, list, tree.start(list), self.error_message(), fix);
        } else if duplicates && ctx.autocorrect {
            if let Some(f) = ctx.findings.last_mut() {
                f.edits = fix();
            }
        }
    }

    /// `ImportSorter.findImportIndex`.
    fn find_import_index(&self, path: &ImportPath) -> i64 {
        let mut best_index = -1i64;
        let mut best: Option<&PatternEntry> = None;
        let mut all_other_alias_index = -1i64;
        let mut all_other_index = -1i64;
        for (index, entry) in self.layout.iter().enumerate() {
            if *entry == PatternEntry::all_other_alias() {
                all_other_alias_index = index as i64;
            }
            if *entry == PatternEntry::all_other() {
                all_other_index = index as i64;
            }
            if entry.is_better_match_for_package_than(best, path) {
                best = Some(entry);
                best_index = index as i64;
            }
        }
        if best_index == -1 && path.has_alias && all_other_alias_index == -1 && all_other_index != -1 {
            best_index = all_other_index;
        }
        best_index
    }
}

pub(super) const IDEA_LAYOUT: &str = "*,java.**,javax.**,kotlin.**,^";
pub(super) const ASCII_LAYOUT: &str = "*";
const IDEA_ERROR_MESSAGE: &str =
    "Imports must be ordered in lexicographic order without any empty lines in-between with \"java\", \"javax\", \"kotlin\" and aliases in the end";
const ASCII_ERROR_MESSAGE: &str = "Imports must be ordered in lexicographic order without any empty lines in-between";
const CUSTOM_ERROR_MESSAGE: &str = "Imports must be ordered according to the pattern specified in .editorconfig";

/// `EDITOR_CONFIG_PROPERTY_PARSER` of `ij_kotlin_imports_layout`; an invalid value falls back to
/// the property default (the IDEA layout).
fn parse_layout_property(value: &str) -> Vec<PatternEntry> {
    let idea = || parse_imports_layout(IDEA_LAYOUT).expect("valid");
    match value {
        v if v.trim().is_empty() => idea(),
        "idea" => idea(),
        "ascii" => parse_imports_layout(ASCII_LAYOUT).expect("valid"),
        v => parse_imports_layout(v).unwrap_or_else(|_| idea()),
    }
}

/// Port of `ImportPath` as far as needed: `pathStr` (unquoted fq name, `.*` suffix for
/// all-under imports) and whether an alias is present.
pub(super) struct ImportPath {
    pub(super) path_str: String,
    pub(super) is_all_under: bool,
    pub(super) alias: Option<String>,
    pub(super) has_alias: bool,
}

impl ImportPath {
    /// `import.toString().replace("`", "")`.
    fn sort_key(&self) -> String {
        let mut s = self.path_str.clone();
        if let Some(a) = &self.alias {
            s.push_str(" as ");
            s.push_str(a);
        }
        s.replace('`', "")
    }
}

/// `KtImportDirective.importPath` (None when the import has no reference, like PSI).
pub(super) fn import_path(tree: &SyntaxTree, directive: NodeId) -> Option<ImportPath> {
    let reference = tree.children(directive).find(|c| matches!(tree.kind(*c), DOT_QUALIFIED_EXPRESSION | REFERENCE_EXPRESSION))?;
    let mut path = String::new();
    for d in tree.descendants(reference) {
        match tree.kind(d) {
            IDENTIFIER => path.push_str(tree.node_text(d).trim_matches('`')),
            DOT => path.push('.'),
            _ if tree.is_leaf(d) && !tree.kind(d).is_trivia() => path.push_str(tree.node_text(d)),
            _ => {}
        }
    }
    let is_all_under = tree.children(directive).any(|c| tree.kind(c) == MUL);
    if is_all_under {
        path.push_str(".*");
    }
    let alias = tree.find_child(directive, IMPORT_ALIAS).and_then(|a| tree.find_child(a, IDENTIFIER)).map(|i| tree.node_text(i).trim_matches('`').to_owned());
    let has_alias = alias.is_some();
    Some(ImportPath { path_str: path, is_all_under, alias, has_alias })
}

/// Port of `PatternEntry` (rules/internal/importordering/PatternEntry.kt).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PatternEntry {
    package_name: String,
    with_subpackages: bool,
    has_alias: bool,
}

impl PatternEntry {
    pub(super) fn new(package_name: &str, with_subpackages: bool, has_alias: bool) -> PatternEntry {
        PatternEntry { package_name: package_name.strip_suffix(".*").unwrap_or(package_name).to_owned(), with_subpackages, has_alias }
    }
    fn blank_line() -> PatternEntry {
        PatternEntry::new("|", true, false)
    }
    fn all_other() -> PatternEntry {
        PatternEntry::new("*", true, false)
    }
    fn all_other_alias() -> PatternEntry {
        PatternEntry::new("^", true, true)
    }

    fn matches_package_name(&self, other: &str) -> bool {
        if *self == Self::all_other() || *self == Self::all_other_alias() {
            return true;
        }
        if *self == Self::blank_line() {
            return false;
        }
        if let Some(rest) = other.strip_prefix(self.package_name.as_str()) {
            if rest.is_empty() {
                return true;
            }
            if self.with_subpackages && rest.starts_with('.') {
                return true;
            }
        }
        false
    }

    /// `matches(import)`.
    pub(super) fn matches(&self, import: &ImportPath) -> bool {
        self.matches_package_name(import.path_str.strip_suffix(".*").unwrap_or(&import.path_str))
    }

    fn is_better_match_for_package_than(&self, entry: Option<&PatternEntry>, import: &ImportPath) -> bool {
        if self.has_alias != import.has_alias || !self.matches_package_name(&import.path_str) {
            return false;
        }
        let Some(entry) = entry else { return true };
        if entry.has_alias != self.has_alias {
            return false;
        }
        if *self == Self::all_other() {
            return false;
        }
        if *entry == Self::all_other() {
            return true;
        }
        if entry.with_subpackages != self.with_subpackages {
            return !self.with_subpackages;
        }
        entry.package_name.matches('.').count() < self.package_name.matches('.').count()
    }
}

/// `parseImportsLayout` (ImportLayoutParser.kt).
pub(super) fn parse_imports_layout(layout: &str) -> Result<Vec<PatternEntry>, String> {
    let list: Vec<&str> = layout.split(',').map(str::trim).collect();
    if list.first() == Some(&"|") || list.last() == Some(&"|") {
        return Err("Blank lines are not supported in the beginning or end of import list".to_owned());
    }
    if !list.contains(&"*") {
        return Err("<all other imports> symbol (\"*\") must be present in the custom imports layout".to_owned());
    }
    Ok(list
        .into_iter()
        .map(|it| {
            if it == "|" {
                return PatternEntry::blank_line();
            }
            let mut import = it;
            let mut has_alias = false;
            let mut with_subpackages = false;
            if let Some(rest) = import.strip_prefix('^') {
                import = rest.trim();
                has_alias = true;
            }
            if import.ends_with("**") {
                import = &import[..import.len() - 1];
                with_subpackages = true;
            }
            if import == "*" {
                PatternEntry::all_other()
            } else if import.is_empty() && has_alias {
                PatternEntry::all_other_alias()
            } else {
                PatternEntry::new(import, with_subpackages, has_alias)
            }
        })
        .collect())
}


#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests_idea {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules//private/tmp/claude-501/-Users-agatan-repos-src-github-com-agatan-ktrs/6b86509f-b1ac-4c8b-b14a-b2dcd44ff2b0/scratchpad/ktsrc/ImportOrderingRuleIdeaTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ImportOrdering";

/// Given some imports which are sorted incorrectly then do return lint errors
#[test]
fn given_some_imports_which_are_sorted_incorrectly_then_do_return_lint_errors() {
    let code = r#"import android.app.Activity
import android.content.Context as Ctx
import androidx.fragment.app.Fragment as F
import android.view.View
import android.view.ViewGroup
import java.util.List
import javax.net.ssl.SSLHandshakeException
import kotlin.io.Closeable
import kotlin.concurrent.Thread
import kotlinx.coroutines.CoroutineDispatcher
import ru.example.a"#;
    let formattedcode = r#"import android.app.Activity
import android.view.View
import android.view.ViewGroup
import kotlinx.coroutines.CoroutineDispatcher
import ru.example.a
import java.util.List
import javax.net.ssl.SSLHandshakeException
import kotlin.concurrent.Thread
import kotlin.io.Closeable
import android.content.Context as Ctx
import androidx.fragment.app.Fragment as F"#;
    let t = lint(ID, code).prop("layout", "*,java.**,javax.**,kotlin.**,^");
    t.assert_violations(&[(1, 1, "Imports must be ordered in lexicographic order without any empty lines in-between with \"java\", \"javax\", \"kotlin\" and aliases in the end")]);
    t.assert_formatted(formattedcode);
}

/// Given imports which are sorted correctly then do not return lint errors
#[test]
fn given_imports_which_are_sorted_correctly_then_do_not_return_lint_errors() {
    let code = r#"import android.app.Activity
import android.view.View
import android.view.ViewGroup
import kotlinx.coroutines.CoroutineDispatcher
import ru.example.a
import java.util.List
import javax.net.ssl.SSLHandshakeException
import kotlin.concurrent.Thread
import kotlin.io.Closeable
import android.content.Context as Ctx
import androidx.fragment.app.Fragment as F"#;
    let t = lint(ID, code).prop("layout", "*,java.**,javax.**,kotlin.**,^");
    t.assert_no_violations();
}

/// Given some duplicate class imports unless they have distinct aliases
#[test]
fn given_some_duplicate_class_imports_unless_they_have_distinct_aliases() {
    let code = r#"import android.view.View
import android.view.ViewGroup
import android.view.View
import android.content.Context as Ctx1
import android.content.Context as Ctx2
import android.content.Context as Ctx1"#;
    let formattedcode = r#"import android.view.View
import android.view.ViewGroup
import android.content.Context as Ctx1
import android.content.Context as Ctx2"#;
    let t = lint(ID, code).prop("layout", "*,java.**,javax.**,kotlin.**,^");
    t.assert_violations(&[
        (3, 1, "Duplicate 'import android.view.View' found"),
        (6, 1, "Duplicate 'import android.content.Context as Ctx1' found"),
    ]);
    t.assert_formatted(formattedcode);
}

/// Given some imports in correct order and containing blank lines then do return a lint error
#[test]
fn given_some_imports_in_correct_order_and_containing_blank_lines_then_do_return_a_lint_error() {
    let code = r#"import android.app.Activity
import android.view.View

import android.view.ViewGroup
import java.util.List"#;
    let formattedcode = r#"import android.app.Activity
import android.view.View
import android.view.ViewGroup
import java.util.List"#;
    let t = lint(ID, code).prop("layout", "*,java.**,javax.**,kotlin.**,^");
    t.assert_violations(&[(1, 1, "Imports must be ordered in lexicographic order without any empty lines in-between with \"java\", \"javax\", \"kotlin\" and aliases in the end")]);
    t.assert_formatted(formattedcode);
}

/// Given some imports having an EOL comment but in incorrect order then retain the comment and do return a lint error
#[test]
fn given_some_imports_having_an_eol_comment_but_in_incorrect_order_then_retain_the_comment_an() {
    let code = r#"import android.app.Activity
import android.content.Context as Ctx
import androidx.fragment.app.Fragment as F // comment 3
import android.view.ViewGroup
import android.view.View // comment 1
import java.util.List // comment 2
import javax.net.ssl.SSLHandshakeException
import kotlin.io.Closeable
import kotlin.concurrent.Thread
import kotlinx.coroutines.CoroutineDispatcher
import ru.example.a"#;
    let formattedcode = r#"import android.app.Activity
import android.view.View // comment 1
import android.view.ViewGroup
import kotlinx.coroutines.CoroutineDispatcher
import ru.example.a
import java.util.List // comment 2
import javax.net.ssl.SSLHandshakeException
import kotlin.concurrent.Thread
import kotlin.io.Closeable
import android.content.Context as Ctx
import androidx.fragment.app.Fragment as F // comment 3"#;
    let t = lint(ID, code).prop("layout", "*,java.**,javax.**,kotlin.**,^");
    t.assert_violations(&[(1, 1, "Imports must be ordered in lexicographic order without any empty lines in-between with \"java\", \"javax\", \"kotlin\" and aliases in the end")]);
    t.assert_formatted(formattedcode);
}

/// Given some imports containing 'as' in the path then do not remove them
#[test]
fn given_some_imports_containing_as_in_the_path_then_do_not_remove_them() {
    let code = r#"import assertk.all
import assertk.assertThat
import assertk.assertions.contains
import assertk.assertions.doesNotContain
import assertk.assertions.isEqualTo
import assertk.assertions.isFailure
import assertk.assertions.isInstanceOf
import assertk.assertions.isNotNull
import assertk.assertions.isNull
import assertk.assertions.message
import com.fasterxml.jackson.annotation.JsonIgnore
import com.fasterxml.jackson.databind.JsonMappingException
import com.fasterxml.jackson.databind.ObjectMapper
import com.fasterxml.jackson.module.kotlin.readValue
import com.google.inject.multibindings.MapBinder
import com.google.inject.name.Names
import com.trib3.json.modules.ObjectMapperModule
import dev.misfitlabs.kotlinguice4.KotlinModule
import dev.misfitlabs.kotlinguice4.typeLiteral
import org.testng.annotations.Guice
import org.testng.annotations.Test
import org.threeten.extra.YearQuarter
import java.time.LocalDate
import javax.inject.Inject
import kotlin.reflect.KClass"#;
    let t = lint(ID, code).prop("layout", "*,java.**,javax.**,kotlin.**,^");
    t.assert_no_violations();
}

/// Given some imports with aliases
#[test]
fn given_some_imports_with_aliases() {
    let code = r#"import android.view.ViewGroup.LayoutParams.MATCH_PARENT as MATCH
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT as WRAP"#;
    let t = lint(ID, code).prop("layout", "*,java.**,javax.**,kotlin.**,^");
    t.assert_no_violations();
}

/// Issue 1243 - Format should not remove imports when having a distinct alias
#[test]
fn issue_1243_format_should_not_remove_imports_when_having_a_distinct_alias() {
    let code = r#"import foo.Bar as Bar1
import foo.Bar as Bar2
import foo.Bar as Bar2

val bar1 = Bar1()
val bar2 = Bar2()"#;
    let formattedcode = r#"import foo.Bar as Bar1
import foo.Bar as Bar2

val bar1 = Bar1()
val bar2 = Bar2()"#;
    let t = lint(ID, code).prop("layout", "*,java.**,javax.**,kotlin.**,^");
    t.assert_violations(&[(3, 1, "Duplicate 'import foo.Bar as Bar2' found")]);
    t.assert_formatted(formattedcode);
}

}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests_ascii {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules//private/tmp/claude-501/-Users-agatan-repos-src-github-com-agatan-ktrs/6b86509f-b1ac-4c8b-b14a-b2dcd44ff2b0/scratchpad/ktsrc/ImportOrderingRuleAsciiTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ImportOrdering";

/// Given some imports which are sorted incorrectly then do return lint errors
#[test]
fn given_some_imports_which_are_sorted_incorrectly_then_do_return_lint_errors() {
    let code = r#"import android.view.ViewGroup
import android.view.View
import android.app.Activity
import kotlin.concurrent.Thread
import java.util.List"#;
    let formattedcode = r#"import android.app.Activity
import android.view.View
import android.view.ViewGroup
import java.util.List
import kotlin.concurrent.Thread"#;
    let t = lint(ID, code).prop("layout", "*");
    t.assert_violations(&[(1, 1, "Imports must be ordered in lexicographic order without any empty lines in-between")]);
    t.assert_formatted(formattedcode);
}

/// Given imports which are sorted correctly then do not return lint errors
#[test]
fn given_imports_which_are_sorted_correctly_then_do_not_return_lint_errors() {
    let code = r#"import android.app.Activity
import android.view.View
import android.view.ViewGroup
import java.util.List
import kotlin.concurrent.Thread"#;
    let t = lint(ID, code).prop("layout", "*");
    t.assert_no_violations();
}

/// Given some imports including duplicates then do return a lint error
#[test]
fn given_some_imports_including_duplicates_then_do_return_a_lint_error() {
    let code = r#"import android.view.View
import android.view.ViewGroup
import android.view.View"#;
    let formattedcode = r#"import android.view.View
import android.view.ViewGroup"#;
    let t = lint(ID, code).prop("layout", "*");
    t.assert_violations(&[(3, 1, "Duplicate 'import android.view.View' found")]);
    t.assert_formatted(formattedcode);
}

/// Given some imports in correct order and containing blank lines then do return a lint error
#[test]
fn given_some_imports_in_correct_order_and_containing_blank_lines_then_do_return_a_lint_error() {
    let code = r#"import android.app.Activity
import android.view.View

import android.view.ViewGroup
import java.util.List


import kotlin.concurrent.Thread"#;
    let formattedcode = r#"import android.app.Activity
import android.view.View
import android.view.ViewGroup
import java.util.List
import kotlin.concurrent.Thread"#;
    let t = lint(ID, code).prop("layout", "*");
    t.assert_violations(&[(1, 1, "Imports must be ordered in lexicographic order without any empty lines in-between")]);
    t.assert_formatted(formattedcode);
}

/// Given some imports having an EOL comment but in incorrect order then retain the comment and do return a lint error
#[test]
fn given_some_imports_having_an_eol_comment_but_in_incorrect_order_then_retain_the_comment_an() {
    let code = r#"import android.view.View
import android.app.Activity // comment
import android.view.ViewGroup"#;
    let formattedcode = r#"import android.app.Activity // comment
import android.view.View
import android.view.ViewGroup"#;
    let t = lint(ID, code).prop("layout", "*");
    t.assert_violations(&[(1, 1, "Imports must be ordered in lexicographic order without any empty lines in-between")]);
    t.assert_formatted(formattedcode);
}

/// Given some imports separated by a block comment then do return a lint error
#[test]
fn given_some_imports_separated_by_a_block_comment_then_do_return_a_lint_error() {
    let code = r#"import android.view.View
/* comment */
import android.app.Activity
import android.view.ViewGroup"#;
    let t = lint(ID, code).prop("layout", "*");
    t.assert_violations(&[(1, 1, "Imports must be ordered in lexicographic order without any empty lines in-between -- no autocorrection due to comments in the import list")]);
}

/// Given some imports separated by a EOL comment on a separate line then do return a lint error
#[test]
fn given_some_imports_separated_by_a_eol_comment_on_a_separate_line_then_do_return_a_lint_err() {
    let code = r#"import android.view.View
// comment
import android.app.Activity
import android.view.ViewGroup"#;
    let t = lint(ID, code).prop("layout", "*");
    t.assert_violations(&[(1, 1, "Imports must be ordered in lexicographic order without any empty lines in-between -- no autocorrection due to comments in the import list")]);
}

/// Given some imports with aliases then retain them and do return a lint error
#[test]
fn given_some_imports_with_aliases_then_retain_them_and_do_return_a_lint_error() {
    let code = r#"import android.view.ViewGroup as VG
import android.view.View as V
import android.app.Activity
import kotlin.concurrent.Thread
import java.util.List as L"#;
    let formattedcode = r#"import android.app.Activity
import android.view.View as V
import android.view.ViewGroup as VG
import java.util.List as L
import kotlin.concurrent.Thread"#;
    let t = lint(ID, code).prop("layout", "*");
    t.assert_violations(&[(1, 1, "Imports must be ordered in lexicographic order without any empty lines in-between")]);
    t.assert_formatted(formattedcode);
}

/// Given some imports between backticks then ignore the backticks for the sort order
#[test]
fn given_some_imports_between_backticks_then_ignore_the_backticks_for_the_sort_order() {
    let code = r#"import org.mockito.Mockito.`when`
import org.mockito.Mockito.verify"#;
    let formattedcode = r#"import org.mockito.Mockito.verify
import org.mockito.Mockito.`when`"#;
    let t = lint(ID, code).prop("layout", "*");
    t.assert_violations(&[(1, 1, "Imports must be ordered in lexicographic order without any empty lines in-between")]);
    t.assert_formatted(formattedcode);
}

}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests_custom {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules//private/tmp/claude-501/-Users-agatan-repos-src-github-com-agatan-ktrs/6b86509f-b1ac-4c8b-b14a-b2dcd44ff2b0/scratchpad/ktsrc/ImportOrderingRuleCustomTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ImportOrdering";

/// Given some imports with an empty line between imports and aliases as is required then do not return lint errors
#[test]
fn given_some_imports_with_an_empty_line_between_imports_and_aliases_as_is_required_then_do_n() {
    let code = r#"import android.content.Context as Ctx
import androidx.fragment.app.Fragment as F

import android.app.Activity
import android.view.View
import android.view.ViewGroup
import java.util.List
import kotlin.concurrent.Thread"#;
    let t = lint(ID, code).prop("layout", "^,|,*");
    t.assert_no_violations();
}

/// Given some import without empty line between imports and aliases while this is required then do return a lint error
#[test]
fn given_some_import_without_empty_line_between_imports_and_aliases_while_this_is_required_th() {
    let code = r#"import android.app.Activity
import android.view.View
import android.view.ViewGroup
import java.util.List
import kotlin.concurrent.Thread
import android.content.Context as Ctx
import androidx.fragment.app.Fragment as F"#;
    let formattedcode = r#"import android.app.Activity
import android.view.View
import android.view.ViewGroup
import java.util.List
import kotlin.concurrent.Thread

import android.content.Context as Ctx
import androidx.fragment.app.Fragment as F"#;
    let t = lint(ID, code).prop("layout", "*,|,^");
    t.assert_violations(&[(1, 1, "Imports must be ordered according to the pattern specified in .editorconfig")]);
    t.assert_formatted(formattedcode);
}

/// Given some imports incorrectly ordered and with unexpected empty lines then do return lint errors
#[test]
fn given_some_imports_incorrectly_ordered_and_with_unexpected_empty_lines_then_do_return_lint() {
    let code = r#"import android.app.Activity
import android.content.Context as Ctx
import androidx.fragment.app.Fragment as F


import android.view.View
import android.view.ViewGroup

import java.util.List
import kotlin.concurrent.Thread"#;
    let formattedcode = r#"import android.content.Context as Ctx
import androidx.fragment.app.Fragment as F

import android.app.Activity
import android.view.View
import android.view.ViewGroup
import java.util.List
import kotlin.concurrent.Thread"#;
    let t = lint(ID, code).prop("layout", "^,|,*");
    t.assert_violations(&[(1, 1, "Imports must be ordered according to the pattern specified in .editorconfig")]);
    t.assert_formatted(formattedcode);
}

/// Given some imports ordered as required then do no return lint errors
#[test]
fn given_some_imports_ordered_as_required_then_do_no_return_lint_errors() {
    let code = r#"import android.app.Activity
import android.view.View

import org.junit.Assert

import net.stuff.A

import org.foo.Bar

import java.util.List

import kotlin.concurrent.Thread
import kotlin.io.Closeable"#;
    let t = lint(ID, code).prop("layout", "android.**,|,org.junit.**,|,net.**,|,org.**,|,java.**,|,com.**,|,javax.**,|,*");
    t.assert_no_violations();
}

/// Given some imports not ordered as required then do return lint errors
#[test]
fn given_some_imports_not_ordered_as_required_then_do_return_lint_errors() {
    let code = r#"import android.app.Activity
import android.view.View

import net.stuff.A
import org.junit.Assert
import kotlin.io.Closeable
import kotlin.concurrent.Thread




import java.util.List
import org.foo.Bar"#;
    let formattedcode = r#"import android.app.Activity
import android.view.View

import org.junit.Assert

import net.stuff.A

import org.foo.Bar

import java.util.List

import kotlin.concurrent.Thread
import kotlin.io.Closeable"#;
    let t = lint(ID, code).prop("layout", "android.**,|,org.junit.**,|,net.**,|,org.**,|,java.**,|,com.**,|,javax.**,|,*");
    t.assert_violations(&[(1, 1, "Imports must be ordered according to the pattern specified in .editorconfig")]);
    t.assert_formatted(formattedcode);
}

/// Given an imports layout with multiple consecutive empty lines then fold to one single empty line
#[test]
fn given_an_imports_layout_with_multiple_consecutive_empty_lines_then_fold_to_one_single_empt() {
    let code = r#"import java.util.List

import kotlin.concurrent.Thread
import kotlin.io.Closeable
import android.app.Activity
import android.view.View"#;
    let t = lint(ID, code).prop("layout", "java.**,|,|,|,kotlin.**,*");
    t.assert_no_violations();
}

/// Given some imports with aliases correctly ordered
#[test]
fn given_some_imports_with_aliases_correctly_ordered() {
    let code = r#"import kotlin.io.Closeable as C
import android.view.View as V
import android.app.Activity

import kotlin.concurrent.Thread
import java.util.List as L"#;
    let t = lint(ID, code).prop("layout", "^kotlin.**,^android.**,android.**,|,*,^");
    t.assert_no_violations();
}

/// Given some imports with aliases incorrectly ordered
#[test]
fn given_some_imports_with_aliases_incorrectly_ordered() {
    let code = r#"import android.app.Activity
import android.view.View as V
import java.util.List as L
import kotlin.concurrent.Thread
import kotlin.io.Closeable as C"#;
    let formattedcode = r#"import kotlin.io.Closeable as C
import android.view.View as V
import android.app.Activity

import java.util.List as L
import kotlin.concurrent.Thread"#;
    let t = lint(ID, code).prop("layout", "^kotlin.**,^android.**,android.**,|,^,*");
    t.assert_violations(&[(1, 1, "Imports must be ordered according to the pattern specified in .editorconfig")]);
    t.assert_formatted(formattedcode);
}

/// Given some import layout which matches a complete import and imports in correct order
#[test]
fn given_some_import_layout_which_matches_a_complete_import_and_imports_in_correct_order() {
    let code = r#"import kotlin.io.Closeable
import kotlin.concurrent.Thread
import android.app.Activity
import android.view.View
import java.util.List"#;
    let t = lint(ID, code).prop("layout", "kotlin.io.Closeable.*,kotlin.**,*");
    t.assert_no_violations();
}

/// Given some import layout which matches a complete import and imports in incorrect order
#[test]
fn given_some_import_layout_which_matches_a_complete_import_and_imports_in_incorrect_order() {
    let code = r#"import android.app.Activity
import android.view.View
import java.util.List

import kotlin.concurrent.Thread
import kotlin.io.Closeable"#;
    let formattedcode = r#"import kotlin.io.Closeable
import kotlin.concurrent.Thread
import android.app.Activity
import android.view.View
import java.util.List"#;
    let t = lint(ID, code).prop("layout", "kotlin.io.Closeable.*,kotlin.**,*");
    t.assert_formatted(formattedcode);
}

/// Issue 1845 - Given a list of pattern entries including a '|' pattern but no import exists that match any pattern before the first '|'
#[test]
fn issue_1845_given_a_list_of_pattern_entries_including_a_pattern_but_no_import_exists_that_m() {
    let code = r#"import java.nio.file.Files
import java.nio.file.Paths
import java.util.Objects

object TestData {
    fun loadString(dataset: String): String {
        val path = Paths.get(Objects.requireNonNull(TestData::class.java.getResource(dataset)).toURI())
        return String(Files.readAllBytes(path))
    }
}"#;
    let t = lint(ID, code).prop("layout", "*, |, javax.**, java.**, |, kotlinx.**, kotlin.**");
    t.assert_no_violations();
}

}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests_misc {
// Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules//private/tmp/claude-501/-Users-agatan-repos-src-github-com-agatan-ktrs/6b86509f-b1ac-4c8b-b14a-b2dcd44ff2b0/scratchpad/ktsrc/ImportOrderingRuleTest.kt
// from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
// Modified: translated to Rust.
use crate::rules::ktlint::test_support::lint;

const ID: &str = "ImportOrdering";

// (Dropped: test of the editorconfig property writer, which has no equivalent under the detekt wrapper.)

}
