//! Kotlin code patterns with metavariables (ast-grep style).
//!
//! A pattern is Kotlin source where `$NAME` stands for any single node and `$$$NAME` for any
//! sequence of nodes (e.g. arguments). `$_` matches without binding. The pattern is parsed once
//! with the ktrs parser into a PSI-shaped tree and matched structurally against file trees:
//! node kinds and token texts must be equal; whitespace and comments are ignored, and so are
//! commas in argument/parameter lists. A metavariable used twice must match equal text.

use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

const SINGLE: &str = "__ktrs_mv_";
const MULTI: &str = "__ktrs_mvs_";

/// A compiled pattern.
pub struct Pattern {
    tree: SyntaxTree,
    root: NodeId,
    /// Identifiers and keywords the matched text must contain: a cheap pre-filter that rejects
    /// most candidate nodes before the structural comparison.
    required: Vec<String>,
}

/// Metavariable bindings of one match attempt.
#[derive(Default, Clone, Debug)]
pub struct Env {
    pub single: Vec<(String, NodeId)>,
    pub multi: Vec<(String, Vec<NodeId>)>,
}

impl Env {
    pub fn clear(&mut self) {
        self.single.clear();
        self.multi.clear();
    }
    pub fn get(&self, name: &str) -> Option<NodeId> {
        self.single.iter().find(|(n, _)| n == name).map(|(_, x)| *x)
    }
    pub fn get_multi(&self, name: &str) -> Option<&[NodeId]> {
        self.multi.iter().find(|(n, _)| n == name).map(|(_, x)| &x[..])
    }
    fn mark(&self) -> (usize, usize) {
        (self.single.len(), self.multi.len())
    }
    fn reset(&mut self, m: (usize, usize)) {
        self.single.truncate(m.0);
        self.multi.truncate(m.1);
    }
}

/// Replaces `$$$NAME` / `$NAME` with parseable placeholder identifiers.
fn substitute_metavariables(src: &str) -> Result<String, String> {
    let mut out = String::with_capacity(src.len() + 16);
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' {
            let multi = src[i..].starts_with("$$$");
            let start = if multi { i + 3 } else { i + 1 };
            let end = start + src[start..].bytes().take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_').count();
            if end == start && !multi {
                return Err(format!("`$` must start a metavariable (`$NAME`, `$$$NAME`, `$_`, `$$$`) at offset {i}"));
            }
            out.push_str(if multi { MULTI } else { SINGLE });
            out.push_str(if end == start { "_" } else { &src[start..end] });
            i = end;
        } else {
            let ch = src[i..].chars().next().expect("char");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Ok(out)
}

fn is_trivia(k: SyntaxKind) -> bool {
    k.is_trivia()
}

impl Pattern {
    /// Parses `src` as an expression/statement, or else as a declaration.
    pub fn parse(src: &str) -> Result<Pattern, String> {
        let text = substitute_metavariables(src.trim())?;
        // As a statement inside a function body.
        let wrapped = format!("fun __ktrs_pattern() {{\n{text}\n}}\n");
        let tree = ktrs_syntax::parse_file(&wrapped);
        if tree.errors().next().is_none() {
            let block = tree.descendants(NodeId::ROOT).find(|n| tree.kind(*n) == BLOCK);
            if let Some(block) = block {
                let statements: Vec<NodeId> = tree.children(block).filter(|c| !tree.kind(*c).is_token()).collect();
                if let [root] = statements[..] {
                    return Ok(Pattern::new(tree, root));
                }
            }
        }
        // As a declaration.
        let tree = ktrs_syntax::parse_file(&text);
        if let Some((_, msg)) = tree.errors().next() {
            return Err(format!("pattern `{src}` does not parse: {msg}"));
        }
        let decls: Vec<NodeId> = tree
            .children(NodeId::ROOT)
            .filter(|c| {
                let k = tree.kind(*c);
                !k.is_token() && k != PACKAGE_DIRECTIVE && (k != IMPORT_LIST || is_nonempty_import_list(&tree, *c))
            })
            .collect();
        match decls[..] {
            [root] => {
                let root = unwrap_import_list(&tree, root);
                Ok(Pattern::new(tree, root))
            }
            _ => Err(format!("pattern `{src}` must be a single expression, statement or declaration")),
        }
    }

    fn new(tree: SyntaxTree, root: NodeId) -> Pattern {
        let mut required: Vec<String> = std::iter::once(root)
            .chain(tree.descendants(root))
            .filter(|n| {
                let k = tree.kind(*n);
                (k == IDENTIFIER || k.is_keyword()) && !tree.node_text(*n).starts_with("__ktrs_mv")
            })
            .map(|n| tree.node_text(n).to_owned())
            .collect();
        required.sort();
        required.dedup();
        Pattern { tree, root, required }
    }

    /// Kind of the nodes the pattern can match (`None`: a bare metavariable matches anything).
    pub fn root_kind(&self) -> Option<SyntaxKind> {
        if self.wildcard(self.root).is_some() {
            return None;
        }
        Some(self.tree.kind(self.root))
    }

    /// Metavariable names used by the pattern.
    pub fn metavariables(&self) -> Vec<String> {
        let mut v: Vec<String> = std::iter::once(self.root)
            .chain(self.tree.descendants(self.root))
            .filter_map(|n| self.wildcard(n).map(|(name, _)| name.to_owned()))
            .filter(|n| n != "_")
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// `(name, is_multi)` if `n` is a metavariable placeholder: a name reference or identifier
    /// whose text is the placeholder, or a value argument consisting of one.
    fn wildcard(&self, n: NodeId) -> Option<(&str, bool)> {
        let t = &self.tree;
        let k = t.kind(n);
        if matches!(k, REFERENCE_EXPRESSION | IDENTIFIER | VALUE_ARGUMENT | USER_TYPE | TYPE_REFERENCE | VALUE_PARAMETER | TYPE_PROJECTION) {
            let text = t.node_text(n).trim();
            if let Some(name) = text.strip_prefix(MULTI) {
                if name.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_') {
                    return Some((name, true));
                }
            }
            if let Some(name) = text.strip_prefix(SINGLE) {
                if name.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_') && !matches!(k, VALUE_ARGUMENT | VALUE_PARAMETER | TYPE_PROJECTION) {
                    return Some((name, false));
                }
            }
        }
        None
    }

    /// Matches the pattern against `node` of `target`, extending `env` on success.
    pub fn matches(&self, target: &SyntaxTree, node: NodeId, env: &mut Env) -> bool {
        let text = target.node_text(node);
        if !self.required.iter().all(|w| text.contains(w.as_str())) {
            return false;
        }
        let m = env.mark();
        let ok = self.match_node(self.root, target, node, env);
        if !ok {
            env.reset(m);
        }
        ok
    }

    fn match_node(&self, p: NodeId, target: &SyntaxTree, n: NodeId, env: &mut Env) -> bool {
        if let Some((name, false)) = self.wildcard(p) {
            // An identifier placeholder only stands for an identifier.
            if self.tree.kind(p) == IDENTIFIER && target.kind(n) != IDENTIFIER {
                return false;
            }
            return bind(name, target, n, env);
        }
        let pt = &self.tree;
        if pt.kind(p) != target.kind(n) {
            return false;
        }
        if pt.kind(p).is_token() {
            return pt.node_text(p) == target.node_text(n);
        }
        let skip_commas = matches!(pt.kind(p), VALUE_ARGUMENT_LIST | VALUE_PARAMETER_LIST | TYPE_ARGUMENT_LIST | TYPE_PARAMETER_LIST);
        let significant = |t: &SyntaxTree, x: NodeId| -> Vec<NodeId> { t.children(x).filter(|c| !is_trivia(t.kind(*c)) && !(skip_commas && t.kind(*c) == COMMA)).collect() };
        let pc = significant(pt, p);
        let tc = significant(target, n);
        self.match_seq(&pc, target, &tc, env)
    }

    fn match_seq(&self, pc: &[NodeId], target: &SyntaxTree, tc: &[NodeId], env: &mut Env) -> bool {
        let Some((&first, rest)) = pc.split_first() else { return tc.is_empty() };
        if let Some((name, true)) = self.wildcard(first) {
            // Shortest first, backtracking.
            for take in 0..=tc.len() {
                let m = env.mark();
                if bind_multi(name, target, &tc[..take], env) && self.match_seq(rest, target, &tc[take..], env) {
                    return true;
                }
                env.reset(m);
            }
            return false;
        }
        let Some((&t0, trest)) = tc.split_first() else { return false };
        let m = env.mark();
        if self.match_node(first, target, t0, env) && self.match_seq(rest, target, trest, env) {
            return true;
        }
        env.reset(m);
        false
    }
}

fn is_nonempty_import_list(t: &SyntaxTree, n: NodeId) -> bool {
    t.kind(n) == IMPORT_LIST && t.children(n).any(|c| t.kind(c) == IMPORT_DIRECTIVE)
}

fn unwrap_import_list(t: &SyntaxTree, n: NodeId) -> NodeId {
    if t.kind(n) == IMPORT_LIST {
        if let Some(d) = t.children(n).find(|c| t.kind(*c) == IMPORT_DIRECTIVE) {
            return d;
        }
    }
    n
}

fn same_text(t: &SyntaxTree, a: NodeId, b: NodeId) -> bool {
    t.node_text(a) == t.node_text(b)
}

fn bind(name: &str, target: &SyntaxTree, n: NodeId, env: &mut Env) -> bool {
    if name == "_" {
        return true;
    }
    match env.get(name) {
        Some(prev) => same_text(target, prev, n),
        None => {
            env.single.push((name.to_owned(), n));
            true
        }
    }
}

fn bind_multi(name: &str, target: &SyntaxTree, nodes: &[NodeId], env: &mut Env) -> bool {
    if name == "_" {
        return true;
    }
    match env.get_multi(name) {
        Some(prev) => prev.len() == nodes.len() && prev.iter().zip(nodes).all(|(a, b)| same_text(target, *a, *b)),
        None => {
            env.multi.push((name.to_owned(), nodes.to_vec()));
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(code: &str, pattern: &str) -> Vec<(String, Vec<(String, String)>)> {
        let p = Pattern::parse(pattern).expect("pattern");
        let t = ktrs_syntax::parse_file(code);
        let kind = p.root_kind().expect("kind");
        let mut out = Vec::new();
        for n in t.descendants(NodeId::ROOT).filter(|n| t.kind(*n) == kind) {
            let mut env = Env::default();
            if p.matches(&t, n, &mut env) {
                let mut b: Vec<(String, String)> = env.single.iter().map(|(k, v)| (k.clone(), t.node_text(*v).to_owned())).collect();
                b.extend(env.multi.iter().map(|(k, v)| (k.clone(), v.iter().map(|x| t.node_text(*x)).collect::<Vec<_>>().join(", "))));
                out.push((t.node_text(n).to_owned(), b));
            }
        }
        out
    }

    #[test]
    fn metavariables_bind_single_nodes() {
        let r = find("fun f() { Thread.sleep(100); Thread.sleep(x + 1); Other.sleep(1) }", "Thread.sleep($MS)");
        assert_eq!(
            r,
            vec![("Thread.sleep(100)".into(), vec![("MS".into(), "100".into())]), ("Thread.sleep(x + 1)".into(), vec![("MS".into(), "x + 1".into())])]
        );
    }

    #[test]
    fn multi_metavariables_match_argument_sequences() {
        let r = find("fun f() { log(a); log(); log(a, b, c) }", "log($FIRST, $$$REST)");
        assert_eq!(
            r,
            vec![("log(a)".into(), vec![("FIRST".into(), "a".into()), ("REST".into(), "".into())]), ("log(a, b, c)".into(), vec![("FIRST".into(), "a".into()), ("REST".into(), "b, c".into())])]
        );
        assert_eq!(find("fun f() { log(); log(1, 2) }", "log($$$)").len(), 2);
    }

    #[test]
    fn repeated_metavariables_must_be_equal() {
        let r = find("fun f() { a == a; a == b }", "$X == $X");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, "a == a");
    }

    #[test]
    fn whitespace_and_comments_are_ignored() {
        assert_eq!(find("fun f() { foo( /* c */ 1 ,\n 2 ) }", "foo(1, 2)").len(), 1);
    }

    #[test]
    fn named_arguments_and_receivers() {
        assert_eq!(find("fun f() { r.call(timeout = 1) ; r.call(1) }", "$R.call(timeout = $T)").len(), 1);
    }

    #[test]
    fn declaration_patterns() {
        let r = find("class A { fun main() {} ; fun other() {} }", "fun main() {}");
        assert_eq!(r.len(), 1);
        let r = find("class A { fun main() {} ; fun other() {} }", "fun $NAME() {}");
        assert_eq!(r.iter().map(|(_, b)| b[0].1.clone()).collect::<Vec<_>>(), vec!["main", "other"]);
    }

    #[test]
    fn invalid_patterns_are_reported() {
        assert!(Pattern::parse("foo(").is_err());
        assert!(Pattern::parse("a $ b").is_err());
    }
}
