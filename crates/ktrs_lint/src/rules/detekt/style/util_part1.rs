//! Helpers for the style rule ports (part 1): ports of detekt-rules-style Junk.kt,
//! detekt-psi-utils GlobToRegex.kt and the Kotlin psiUtil `elementsInRange`
//! (detekt / Kotlin, Copyright detekt contributors / JetBrains, Apache License 2.0;
//! modified: translated to Rust).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::Psi;
use crate::config::Config;
use crate::rule::RuleMeta;
use crate::rules::detekt::common::{invalid_config, JavaRegex};

/// Kotlin `String.lineSequence()` (splits on `\r\n`, `\n` and `\r`) with each line's start
/// byte offset.
pub fn kotlin_lines(text: &str) -> impl Iterator<Item = (u32, &str)> {
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let start = pos;
        while pos < bytes.len() && bytes[pos] != b'\n' && bytes[pos] != b'\r' {
            pos += 1;
        }
        let line = &text[start..pos];
        if pos >= bytes.len() {
            done = true;
        } else if bytes[pos] == b'\r' && bytes.get(pos + 1) == Some(&b'\n') {
            pos += 2;
        } else {
            pos += 1;
        }
        Some((start as u32, line))
    })
}

/// Length of `s` in UTF-16 code units (Kotlin `String.length`).
pub fn utf16_len(s: &str) -> usize {
    if s.is_ascii() { s.len() } else { s.encode_utf16().count() }
}

/// `PsiElement is KtElement`: composite nodes except error elements.
pub fn is_kt_element(kind: SyntaxKind) -> bool {
    !kind.is_token() && kind != ERROR_ELEMENT
}

/// `getNonStrictParentOfType<KtElement>()`.
pub fn kt_element_or_parent(t: &SyntaxTree, id: NodeId) -> NodeId {
    if is_kt_element(t.kind(id)) {
        return id;
    }
    t.ancestors(id).find(|a| is_kt_element(t.kind(*a))).unwrap_or(NodeId::ROOT)
}

/// `PsiFile.findElementAt(offset)`: the non-empty leaf containing `offset`.
///
/// Binary search over the preorder array (node starts are non-decreasing in preorder): every
/// node after the containing leaf starts at or after the leaf's end, so the containing leaf is
/// the last non-empty leaf whose start is `<= offset`. O(log n) instead of a root-down walk,
/// which is O(width × depth) and dominated MaxLineLength on files with many top-level nodes.
pub fn find_element_at(t: &SyntaxTree, offset: u32) -> Option<NodeId> {
    let nodes = t.nodes();
    let mut i = nodes.partition_point(|n| n.start <= offset);
    while i > 0 {
        i -= 1;
        let n = t.node(NodeId(i as u32));
        if n.subtree_end == i as u32 + 1 && n.start < n.end {
            return (offset < n.end && i != 0).then_some(NodeId(i as u32));
        }
    }
    None
}

#[test]
fn find_element_at_matches_leaf_at_offset() {
    let t = ktrs_syntax::parse_file("package a\n\nfun f() { val x = \"s ${y}\" /* c */ }\nclass C { }\n");
    for offset in 0..=t.text().len() as u32 {
        assert_eq!(find_element_at(&t, offset), t.leaf_at_offset(offset), "offset {offset}");
    }
}

/// Next non-empty leaf after `id` (`nextLeaf(skipEmptyElements = true)`).
fn next_non_empty_leaf(t: &SyntaxTree, id: NodeId) -> Option<NodeId> {
    let mut cur = t.next_leaf(id);
    while let Some(c) = cur {
        let n = t.node(c);
        if n.end > n.start {
            return Some(c);
        }
        cur = t.next_leaf(c);
    }
    None
}

/// Kotlin psiUtil `PsiFile.elementsInRange(range)`: the maximal elements wholly inside
/// `[start, end)`, left to right.
pub fn elements_in_range(t: &SyntaxTree, start: u32, end: u32) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut offset = start;
    while offset < end {
        // findFirstLeafWhollyInRange
        let Some(mut leaf) = find_element_at(t, offset) else { break };
        if t.node(leaf).start < offset {
            match next_non_empty_leaf(t, leaf) {
                Some(l) => leaf = l,
                None => break,
            }
        }
        if t.node(leaf).end > end {
            break;
        }
        let mut element = leaf;
        while let Some(p) = t.parent(element) {
            let pn = t.node(p);
            if pn.start < offset || pn.end > end {
                break;
            }
            element = p;
        }
        out.push(element);
        offset = t.node(element).end;
    }
    out
}

/// detekt `findKtElementInParents(file, offset, line)`: `elementsInRange(offset,
/// offset + lineLength)` followed by `findElementAt(offset)`, each mapped to its closest
/// `KtElement` (`lineLength` in bytes here, as offsets are byte offsets).
pub fn kt_elements_in_parents(t: &SyntaxTree, offset: u32, line_len: u32) -> Vec<NodeId> {
    let mut v: Vec<NodeId> = elements_in_range(t, offset, offset + line_len).into_iter().map(|e| kt_element_or_parent(t, e)).collect();
    if let Some(e) = find_element_at(t, offset) {
        v.push(kt_element_or_parent(t, e));
    }
    v
}

/// Range reported by `Entity.atName(decl)`: the name identifier, else the declaration.
pub fn name_range(t: &SyntaxTree, decl: NodeId) -> (u32, u32) {
    let n = t.node(t.name_or_self(decl));
    (n.start, n.end)
}

/// `PsiElement.getTextOffset()`: the name identifier for named declarations, the
/// `constructor` keyword / parameter list for constructors, else the start offset.
pub fn text_offset(t: &SyntaxTree, id: NodeId) -> u32 {
    let anchor = match t.kind(id) {
        PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR => t.child_of_kinds(id, &[CONSTRUCTOR_KEYWORD, VALUE_PARAMETER_LIST]),
        k if crate::psi::is_named_declaration(k) => t.name_identifier(id),
        _ => None,
    };
    t.node(anchor.unwrap_or(id)).start
}

/// detekt `String.pathGlobToRegex()` for the config value `glob` of `key`.
pub fn path_glob_to_regex(meta: &RuleMeta, key: &str, glob: &str) -> JavaRegex {
    let pattern = glob.replace('.', "\\.").replace('*', ".*").replace('?', ".");
    JavaRegex::new(&pattern).unwrap_or_else(|e| invalid_config(meta, key, format!("invalid pattern {glob:?}: {e}")))
}

/// detekt `String.fullyQualifiedNameGlobToRegex()`: `*` and `?` stay within one segment, `**`
/// spans segments.
pub fn fully_qualified_name_glob_to_regex(meta: &RuleMeta, key: &str, glob: &str) -> JavaRegex {
    let pattern = glob.replace('.', "\\.").replace("**", "//").replace('*', "[^.]*").replace('?', "[^.]").replace("//", r".*(?=\.)");
    JavaRegex::new(&pattern).unwrap_or_else(|e| invalid_config(meta, key, format!("invalid pattern {glob:?}: {e}")))
}

/// `config(default) { it.map(String::pathGlobToRegex) }`.
pub fn path_glob_regexes(meta: &RuleMeta, config: &Config, key: &str, default: &[&str]) -> Vec<JavaRegex> {
    config.str_list_or(key, default).iter().map(|g| path_glob_to_regex(meta, key, g)).collect()
}

/// Kotlin `String.trimIndent()`.
pub fn trim_indent(s: &str) -> String {
    let lines: Vec<&str> = kotlin_lines(s).map(|(_, l)| l).collect();
    let is_blank = |l: &str| l.chars().all(char::is_whitespace);
    let min = lines
        .iter()
        .filter(|l| !is_blank(l))
        .map(|l| l.chars().take_while(|c| c.is_whitespace()).count())
        .min()
        .unwrap_or(0);
    let last = lines.len() - 1;
    lines
        .iter()
        .enumerate()
        .filter(|(i, l)| !((*i == 0 || *i == last) && is_blank(l)))
        .map(|(_, l)| l.char_indices().nth(min).map_or("", |(b, _)| &l[b..]))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `KtImportDirective.importedFqName` (unquoted segments joined by `.`), `None` without an
/// imported reference.
pub fn imported_fq_name(t: &SyntaxTree, directive: NodeId) -> Option<String> {
    let reference = t.child_of_kinds(directive, &[DOT_QUALIFIED_EXPRESSION, REFERENCE_EXPRESSION])?;
    let names: Vec<&str> = std::iter::once(reference)
        .chain(t.descendants(reference))
        .filter(|n| t.kind(*n) == IDENTIFIER)
        .map(|n| crate::psi::unquote(t.node_text(n)))
        .collect();
    Some(names.join("."))
}

/// `KtImportDirective.importPath?.pathStr`: the imported name with `.*` for star imports.
pub fn import_path_str(t: &SyntaxTree, directive: NodeId) -> Option<String> {
    let mut fq = imported_fq_name(t, directive)?;
    if t.first_child_of_kind(directive, MUL).is_some() {
        fq.push_str(".*");
    }
    Some(fq)
}

/// Which jump expression a guard clause ends with (`T` in detekt's `isGuardClause<T>()`).
#[derive(Clone, Copy)]
pub enum GuardKind {
    Return,
    Throw,
}

/// detekt `KtNamedFunction.yieldStatementsSkippingGuardClauses<T>()`: the body block's
/// statements, dropping leading guard clauses, super calls and local variable declarations.
pub fn statements_skipping_guard_clauses(t: &SyntaxTree, function: NodeId, guard: GuardKind) -> Vec<NodeId> {
    let Some(body) = t.body_block_expression(function) else { return Vec::new() };
    let statements = t.block_statements(body);
    let first_non_guard = statements.iter().position(|s| !is_guard_clause(t, *s, guard) && !is_super_call(t, *s) && t.kind(*s) != PROPERTY);
    match first_non_guard {
        Some(i) => statements[i..].to_vec(),
        None => Vec::new(),
    }
}

fn is_super_call(t: &SyntaxTree, e: NodeId) -> bool {
    t.kind(e) == DOT_QUALIFIED_EXPRESSION && t.receiver_expression(e).is_some_and(|r| t.kind(r) == SUPER_EXPRESSION)
}

/// detekt `KtExpression.isGuardClause<T>()`.
fn is_guard_clause(t: &SyntaxTree, e: NodeId, guard: GuardKind) -> bool {
    let kind = match guard {
        GuardKind::Return => RETURN,
        GuardKind::Throw => THROW,
    };
    // findDescendantOfType<T>() (including the element itself, depth first)
    let Some(descendant) = std::iter::once(e).chain(t.descendants(e)).find(|d| t.kind(*d) == kind) else { return false };
    is_if_condition_guard_clause(t, e, descendant) || is_elvis_guard_clause(t, e, descendant)
}

fn is_if_condition_guard_clause(t: &SyntaxTree, e: NodeId, descendant: NodeId) -> bool {
    if t.kind(e) != IF || t.if_else(e).is_some() {
        return false;
    }
    // `then?.lastBlockStatementOrThis()`
    t.if_then(e).is_some_and(|then| {
        let last = if t.kind(then) == BLOCK { t.block_statements(then).last().copied().unwrap_or(then) } else { then };
        last == descendant
    })
}

fn is_elvis_guard_clause(t: &SyntaxTree, e: NodeId, descendant: NodeId) -> bool {
    std::iter::once(e)
        .chain(t.descendants(e))
        .any(|b| t.kind(b) == BINARY_EXPRESSION && t.operation_token(b) == Some(ELVIS) && t.binary_right(b) == Some(descendant))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines() {
        let v: Vec<_> = kotlin_lines("a\r\nb\rc\n").collect();
        assert_eq!(v, vec![(0, "a"), (3, "b"), (5, "c"), (7, "")]);
        assert_eq!(kotlin_lines("").collect::<Vec<_>>(), vec![(0, "")]);
    }

    #[test]
    fn kotlin_trim_indent() {
        assert_eq!(trim_indent("x\n    a"), "x\n    a");
        assert_eq!(trim_indent("  a\n    b\n "), "a\n  b");
    }
}
