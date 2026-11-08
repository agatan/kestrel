//! detekt's entity signatures (`Entity.signature`), the second half of a baseline id
//! (`<rule>:<file name>:<signature>`).
//!
//! Port of detekt-api/src/main/kotlin/dev/detekt/api/internal/Signatures.kt (Copyright detekt
//! contributors, Apache License 2.0; modified: translated to Rust over the flat CST).

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::{unquote, Psi};

/// `KtClassOrObject` (`KtEnumEntry` is a `KtClass`).
fn is_class_or_object(kind: SyntaxKind) -> bool {
    matches!(kind, CLASS | OBJECT_DECLARATION | ENUM_ENTRY)
}

/// `PsiElement.buildFullSignature()` of `element` in the file named `file_name`.
pub fn full_signature(tree: &SyntaxTree, element: NodeId, file_name: &str) -> String {
    let own = search_signature(tree, element, file_name);
    let mut classes = Vec::new();
    let mut cur = tree.parent(element);
    while let Some(p) = cur {
        if is_class_or_object(tree.kind(p)) {
            classes.push(safe_name(tree, p));
        }
        cur = tree.parent(p);
    }
    if classes.is_empty() {
        return own;
    }
    classes.reverse();
    let parents = classes.join(".");
    if own.is_empty() { parents } else { format!("{parents}${own}") }
}

/// `nameAsSafeName.asString()`.
fn safe_name(tree: &SyntaxTree, class: NodeId) -> String {
    tree.name(class).map_or_else(|| "<no name provided>".to_owned(), str::to_owned)
}

fn search_signature(tree: &SyntaxTree, element: NodeId, file_name: &str) -> String {
    let raw = match tree.kind(element) {
        FUN => function_signature(tree, element),
        k if is_class_or_object(k) => class_signature(tree, element),
        _ if element == NodeId::ROOT => file_signature(tree, file_name),
        SECONDARY_CONSTRUCTOR => "constructor".to_owned(),
        PRIMARY_CONSTRUCTOR => String::new(),
        // `KtFunction`: function literals have no name.
        FUNCTION_LITERAL => String::new(),
        _ => tree.node_text(element).to_owned(),
    };
    normalize_whitespace(&raw.replace('\n', " "))
}

/// `replace(Regex("\\s{2,}"), " ")`.
fn normalize_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = String::new();
    for c in s.chars() {
        if c.is_whitespace() {
            run.push(c);
            continue;
        }
        flush_whitespace(&mut out, &mut run);
        out.push(c);
    }
    flush_whitespace(&mut out, &mut run);
    out
}

fn flush_whitespace(out: &mut String, run: &mut String) {
    if run.chars().count() >= 2 {
        out.push(' ');
    } else {
        out.push_str(run);
    }
    run.clear();
}

/// `KtFile.fileSignature()`: `<package fq name>.<file name>`.
fn file_signature(tree: &SyntaxTree, file_name: &str) -> String {
    let package = tree
        .first_child_of_kind(NodeId::ROOT, PACKAGE_DIRECTIVE)
        .and_then(|d| tree.child_of_kinds(d, &[DOT_QUALIFIED_EXPRESSION, REFERENCE_EXPRESSION]))
        .map(|q| tree.node_text(q).split('.').map(|part| unquote(part.trim())).collect::<Vec<_>>().join("."))
        .unwrap_or_default();
    format!("{package}.{file_name}")
}

fn class_signature(tree: &SyntaxTree, class: NodeId) -> String {
    let mut s = safe_name(tree, class);
    if let Some(list) = tree.first_child_of_kind(class, TYPE_PARAMETER_LIST) {
        let params: Vec<&str> = tree.children_of_kind(list, TYPE_PARAMETER).map(|p| tree.node_text(p)).collect();
        if !params.is_empty() {
            s.push('<');
            s.push_str(&params.join(", "));
            s.push('>');
        }
    }
    let entries = tree.super_type_list_entries(class);
    if !entries.is_empty() {
        s.push_str(" : ");
    }
    for e in entries {
        // `typeAsUserType?.referencedName`
        let name = tree
            .super_type_entry_type_reference(e)
            .and_then(|r| tree.type_element(r))
            .filter(|t| tree.kind(*t) == USER_TYPE)
            .and_then(|u| tree.user_type_referenced_name(u));
        s.push_str(name.unwrap_or(""));
    }
    s
}

/// `buildFunctionSignature`: from the first non-comment child to the end of the return type (or
/// of the parameter list), without the parameter list itself.
fn function_signature(tree: &SyntaxTree, fun: NodeId) -> String {
    let node = tree.node(fun);
    let text = tree.node_text(fun);
    let start = tree
        .children(fun)
        .find(|c| !tree.kind(*c).is_trivia())
        .map_or(node.start, |c| tree.node(c).start)
        - node.start;
    let params = tree.first_child_of_kind(fun, VALUE_PARAMETER_LIST).map(|p| tree.node(p));
    let end = match tree.type_reference(fun) {
        Some(t) => tree.node(t).end,
        None => params.map_or(node.start, |p| p.end),
    } - node.start;
    // detekt requires a non-empty range (`require(startOffset < endOffset)`); a function without
    // a parameter list is a syntax error, which detekt does not analyze either.
    if start >= end {
        return text.to_owned();
    }
    let (start, end) = (start as usize, end as usize);
    match params {
        None => text[start..end].to_owned(),
        Some(p) => {
            let (ps, pe) = ((p.start - node.start) as usize, (p.end - node.start) as usize);
            format!("{}{}", &text[start..ps], &text[pe..end])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signature_of(src: &str, kind: SyntaxKind, nth: usize) -> String {
        let tree = ktrs_syntax::parse_file(src);
        let id = tree.descendants(NodeId::ROOT).filter(|n| tree.kind(*n) == kind).nth(nth).expect("node");
        full_signature(&tree, id, "A.kt")
    }

    #[test]
    fn functions_drop_their_parameter_list() {
        assert_eq!(signature_of("class A<T> : B(), C {\n  /** doc */\n  fun foo(a: Int,\n    b: Int): String = \"\"\n}\n", FUN, 0), "A$fun foo: String");
        assert_eq!(signature_of("object O { fun bar(x: Int) {} }\n", FUN, 0), "O$fun bar");
    }

    #[test]
    fn classes_list_type_parameters_and_supertypes() {
        assert_eq!(signature_of("class A<T, R : Any> : B(), C, D<T>\n", CLASS, 0), "A<T, R : Any> : BCD");
        assert_eq!(signature_of("class Outer { class Inner }\n", CLASS, 1), "Outer$Inner");
    }

    #[test]
    fn other_elements_use_their_text_with_collapsed_whitespace() {
        assert_eq!(signature_of("object T {\n  val x =   foo(\n    1)\n}\n", PROPERTY, 0), "T$val x = foo( 1)");
    }

    #[test]
    fn files_use_the_package_and_file_name() {
        let tree = ktrs_syntax::parse_file("package a.b\n\nval x = 1\n");
        assert_eq!(full_signature(&tree, NodeId::ROOT, "A.kt"), "a.b.A.kt");
    }
}
