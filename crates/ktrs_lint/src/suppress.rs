//! `@Suppress` / `@SuppressWarnings` handling compatible with detekt's
//! `KtElement.isSuppressedBy` (detekt-core suppressors/Suppressions.kt, Apache-2.0).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use regex::Regex;
use rustc_hash::FxHashMap;
use std::sync::LazyLock;

use crate::rule::KindIndex;

static DETEKT_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)detekt[.:]").unwrap());

/// Suppression ids attached to annotated elements of one file.
pub struct Suppressions {
    by_owner: FxHashMap<NodeId, Vec<String>>,
}

impl Suppressions {
    pub fn build(tree: &SyntaxTree, kinds: &KindIndex) -> Suppressions {
        let mut by_owner: FxHashMap<NodeId, Vec<String>> = FxHashMap::default();
        if !tree.text().contains("Suppress") {
            return Suppressions { by_owner };
        }
        for &entry in kinds.get(ANNOTATION_ENTRY) {
            let Some(type_ref) = tree.first_child_of_kind(entry, CONSTRUCTOR_CALLEE).and_then(|c| tree.first_child_of_kind(c, TYPE_REFERENCE))
            else {
                continue;
            };
            let name = tree.node_text(type_ref);
            if name != "Suppress" && name != "SuppressWarnings" {
                continue;
            }
            let Some(owner) = annotation_owner(tree, entry) else { continue };
            let ids = by_owner.entry(owner).or_default();
            if let Some(args) = tree.first_child_of_kind(entry, VALUE_ARGUMENT_LIST) {
                for arg in tree.children(args).filter(|c| tree.kind(*c) == VALUE_ARGUMENT) {
                    // getArgumentExpression(): the last non-trivia child that is an expression
                    // (skipping VALUE_ARGUMENT_NAME, `=` and `*`).
                    let expr = tree
                        .child_nodes(arg)
                        .filter(|c| !matches!(tree.kind(*c), VALUE_ARGUMENT_NAME | EQ | MUL))
                        .last();
                    if let Some(e) = expr {
                        let t = DETEKT_PREFIX.replace_all(tree.node_text(e), "");
                        ids.push(t.replace('"', ""));
                    }
                }
            }
        }
        Suppressions { by_owner }
    }

    /// `isSuppressedBy(id, aliases, ruleSetId)` for `element` and its annotated parents.
    pub fn is_suppressed(&self, tree: &SyntaxTree, element: NodeId, id: &str, rule_set: &str, aliases: &[String]) -> bool {
        if self.by_owner.is_empty() || id == "ForbiddenSuppress" {
            return false;
        }
        let accepted = |s: &str| {
            s == id
                || s == "ALL"
                || s == "all"
                || s == "All"
                || s == rule_set
                || s.strip_prefix(rule_set).and_then(|r| r.strip_prefix(['.', ':'])) == Some(id)
                || aliases.iter().any(|a| a == s)
        };
        let mut cur = Some(element);
        while let Some(n) = cur {
            if let Some(ids) = self.by_owner.get(&n) {
                if ids.iter().any(|s| accepted(s)) {
                    return true;
                }
            }
            cur = tree.parent(n);
        }
        false
    }
}

/// The `KtAnnotated` element an annotation entry belongs to.
fn annotation_owner(tree: &SyntaxTree, entry: NodeId) -> Option<NodeId> {
    let mut p = tree.parent(entry)?;
    if tree.kind(p) == ANNOTATION {
        p = tree.parent(p)?;
    }
    match tree.kind(p) {
        MODIFIER_LIST => tree.parent(p),
        ANNOTATED_EXPRESSION => Some(p),
        FILE_ANNOTATION_LIST => Some(NodeId::ROOT),
        _ => None,
    }
}
