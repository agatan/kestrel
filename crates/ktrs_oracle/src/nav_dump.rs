//! Dump of the navigation helpers (`nav.rs`, `nav_ktlint.rs`) for every node, compared with
//! go/internal/oracle/navdump.go (`ktrs-oracle nav`). Calls that take a second node use the
//! next code sibling; iterators over the whole file are cut to their first three elements.

use ktrs_syntax::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::dv::Out;

pub fn dump(t: &SyntaxTree, o: &mut Out) {
    for i in 0..t.len() as u32 {
        let n = NodeId(i);
        o.line(i, "next_sibling", t.next_sibling(n));
        o.line(i, "prev_sibling", t.prev_sibling(n));
        o.line(i, "first_child", t.first_child(n));
        o.line(i, "last_child", t.last_child(n));
        o.line(i, "prev_leaf", t.prev_leaf(n));
        o.line(i, "next_leaf", t.next_leaf(n));
        o.line(i, "prev_code_leaf", t.prev_code_leaf(n));
        o.line(i, "next_code_leaf", t.next_code_leaf(n));
        o.line(i, "prev_code_sibling", t.prev_code_sibling(n));
        o.line(i, "next_code_sibling", t.next_code_sibling(n));
        o.line(i, "first_leaf", t.first_leaf(n));
        o.line(i, "last_leaf", t.last_leaf(n));
        o.line(i, "ancestor_of_kind", t.ancestor_of_kind(n, CLASS_BODY));
        o.line(i, "leaf_at_offset", t.leaf_at_offset(t.start(n)));
        o.line(i, "text_len", t.text_len(n).to_string().as_str());
        o.line(i, "is_white_space_with_newline", t.is_white_space_with_newline(n));
        o.line(i, "is_code", t.is_code(n));
        o.line(i, "is_declaration", t.is_declaration(n));
        o.line(i, "is_part_of", t.is_part_of(n, CLASS));
        o.line(i, "is_part_of_string", t.is_part_of_string(n));
        o.line(i, "find_descendant", t.find_descendant(n, IDENTIFIER));
        o.line(i, "has_modifier", t.has_modifier(n, PRIVATE_KEYWORD));
        o.line(i, "between_code_siblings", t.between_code_siblings(n, COMMA, COMMA));
        o.line(i, "kt_prev_leaf", t.kt_prev_leaf(n));
        o.line(i, "kt_next_leaf", t.kt_next_leaf(n));
        o.line(i, "kt_prev_code_leaf", t.kt_prev_code_leaf(n));
        o.line(i, "kt_next_code_leaf", t.kt_next_code_leaf(n));
        o.line(i, "leaves_after", t.leaves_after(n).take(3).collect::<Vec<_>>());
        o.line(i, "leaves_before", t.leaves_before(n).take(3).collect::<Vec<_>>());
        o.line(i, "kt_column", t.kt_column(n).to_string().as_str());
        o.line(i, "kt_indent_without_newline", t.kt_indent_without_newline(n));
        o.line(i, "first_leaf_on_line_or_self", t.first_leaf_on_line_or_self(n));
        o.line(i, "last_leaf_on_line_or_null", t.last_leaf_on_line_or_null(n));
        let line = t.leaves_on_line(n);
        o.line(i, "line_length", t.line_length(&line).to_string().as_str());
        o.line(i, "drop_trailing_eol_comment", t.drop_trailing_eol_comment(&line).len().to_string().as_str());
        if let Some(s) = t.next_code_sibling(n) {
            o.line(i, "leaves_in_closed_range", t.leaves_in_closed_range(n, s).take(3).collect::<Vec<_>>());
            o.line(i, "has_newline_in_closed_range", t.has_newline_in_closed_range(n, s));
            o.line(i, "no_newline_in_open_range", t.no_newline_in_open_range(n, s));
        }
    }
}
