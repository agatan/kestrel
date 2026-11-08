//! What a compilation can observe of the source files of the compilations it depends on, split
//! so that a declaration edit re-checks only the dependents that can see the edited declaration.
//!
//! A Kotlin file's declaration-level ("ABI") text drops bodies that cannot change declared
//! types (see [`abi_drops`]). It is then split into:
//! - tracked members: top-level and class-member functions and properties, keyed by name and
//!   by the simple name of the containing class;
//! - the structure: everything else (package, imports, classes with their headers, primary and
//!   secondary constructors, enum entries, type aliases), plus the members that are used
//!   without being named at the use site (operator conventions, members of `fun interface`s).
//!
//! A dependent session sees a tracked member when one of its files mentions the member's name,
//! or mentions a class whose supertypes (by name, transitively) include the member's class
//! (overrides, implementations and inherited members). A member whose text keeps its body
//! (implicit type, `inline`, `const`, contracts) makes the names its text mentions visible too,
//! since its type follows them. Everything is keyed by 32-bit name hashes: a collision only
//! makes a session see more members than it needs.

use std::hash::Hasher;

use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

use crate::cache::{Key, KeyHasher};
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

/// A tracked member of a file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Member {
    pub name: u32,
    /// Hash of the containing class's simple name; 0 for top-level declarations.
    pub container: u32,
    /// Hash of the member's declaration-level text.
    pub text: Key,
    /// Names mentioned by the member's text when it kept a body (its type may follow them).
    pub body_mentions: Option<Vec<u32>>,
}

/// The ABI of a source file, split for name-based visibility.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AbiSummary {
    /// Hash of the declaration-level text without the tracked members.
    pub structure: Key,
    pub members: Vec<Member>,
    /// Names the file mentions (sorted, deduplicated).
    pub mentions: Vec<u32>,
    /// Classes declared in the file: (name, names in its supertype list).
    pub classes: Vec<(u32, Vec<u32>)>,
}

/// Hash of an identifier (backticks removed); never 0.
pub fn name_hash(name: &str) -> u32 {
    let name = name.trim_matches('`');
    let mut h = siphasher::sip::SipHasher13::new();
    h.write(name.as_bytes());
    (h.finish() as u32) | 1
}

/// `OperatorNameConventions` and the members operators and string templates call implicitly.
const IMPLICITLY_CALLED: &[&str] = &[
    "get", "set", "invoke", "contains", "iterator", "next", "hasNext", "equals", "hashCode", "toString", "compareTo", "plus",
    "minus", "times", "div", "rem", "mod", "rangeTo", "rangeUntil", "inc", "dec", "unaryPlus", "unaryMinus", "not",
    "plusAssign", "minusAssign", "timesAssign", "divAssign", "remAssign", "modAssign", "getValue", "setValue",
    "provideDelegate", "and", "or", "xor", "shl", "shr", "ushr", "inv",
];

fn has_modifier(t: &SyntaxTree, n: NodeId, k: ktrs_syntax::SyntaxKind) -> bool {
    t.children(n).filter(|c| t.kind(*c) == MODIFIER_LIST).any(|m| t.children(m).any(|c| t.kind(c) == k))
}

/// The declared name of a declaration node (its own identifier, not one of a receiver type).
fn declared_name(t: &SyntaxTree, n: NodeId) -> Option<&str> {
    t.children(n).find(|c| t.kind(*c) == IDENTIFIER).map(|c| t.node_text(c))
}

/// Source ranges of the bodies dropped from the declaration-level text, sorted.
pub fn abi_drops(t: &SyntaxTree) -> Vec<(u32, u32)> {
    let mentions_contract = |n: NodeId| t.node_text(n).contains("contract");
    // The body of a function/accessor-like node: its BLOCK or the expression after `=`.
    let body = |n: NodeId| -> Option<NodeId> {
        let mut after_eq = false;
        for c in t.children(n) {
            match t.kind(c) {
                BLOCK => return Some(c),
                EQ => after_eq = true,
                k if after_eq && !k.is_token() => return Some(c),
                _ => {}
            }
        }
        None
    };
    let mut drop: Vec<(u32, u32)> = Vec::new();
    for n in t.descendants(NodeId::ROOT) {
        match t.kind(n) {
            FUN => {
                if has_modifier(t, n, INLINE_KEYWORD) {
                    continue;
                }
                let Some(b) = body(n) else { continue };
                let params = t.children(n).position(|c| t.kind(c) == VALUE_PARAMETER_LIST);
                let typed = params.is_some_and(|i| t.children(n).skip(i + 1).take_while(|c| *c != b).any(|c| t.kind(c) == TYPE_REFERENCE));
                if (typed || t.kind(b) == BLOCK) && !mentions_contract(b) {
                    drop.push((t.node(b).start, t.node(b).end));
                }
            }
            PROPERTY => {
                // `val x: T` (not the receiver of `val R.x`): a type reference after the colon.
                let kinds: Vec<_> = t.children(n).filter(|c| !matches!(t.kind(*c), WHITE_SPACE | EOL_COMMENT | BLOCK_COMMENT)).map(|c| t.kind(c)).collect();
                let typed = kinds.windows(2).any(|w| w[0] == COLON && w[1] == TYPE_REFERENCE);
                if !typed || has_modifier(t, n, CONST_KEYWORD) || has_modifier(t, n, INLINE_KEYWORD) {
                    continue;
                }
                let mut after_eq = false;
                for c in t.children(n) {
                    match t.kind(c) {
                        EQ => after_eq = true,
                        PROPERTY_ACCESSOR if !has_modifier(t, c, INLINE_KEYWORD) => {
                            if let Some(b) = body(c).filter(|b| !mentions_contract(*b)) {
                                drop.push((t.node(b).start, t.node(b).end));
                            }
                        }
                        k if after_eq && !k.is_token() => {
                            drop.push((t.node(c).start, t.node(c).end));
                            after_eq = false;
                        }
                        _ => {}
                    }
                }
            }
            CLASS_INITIALIZER | SECONDARY_CONSTRUCTOR => {
                if let Some(b) = t.children(n).find(|c| t.kind(*c) == BLOCK) {
                    drop.push((t.node(b).start, t.node(b).end));
                }
            }
            _ => {}
        }
    }
    drop.sort();
    drop
}

/// `text[start..end]` with the `drops` inside it replaced by `{}` and the `cuts` removed.
fn render(text: &str, start: u32, end: u32, drops: &[(u32, u32)], cuts: &[(u32, u32)]) -> String {
    let mut edits: Vec<(u32, u32, &str)> = drops.iter().map(|&(s, e)| (s, e, "{}")).chain(cuts.iter().map(|&(s, e)| (s, e, "#"))).collect();
    edits.sort();
    let mut out = String::with_capacity((end - start) as usize);
    let mut pos = start;
    for (s, e, with) in edits {
        if s < pos || e > end || s < start {
            continue;
        }
        out.push_str(&text[pos as usize..s as usize]);
        out.push_str(with);
        pos = e;
    }
    out.push_str(&text[pos as usize..end as usize]);
    out
}

/// The declaration-level text of a parsed `.kt` file.
#[cfg(test)]
pub fn abi_text_of(t: &SyntaxTree, text: &str) -> String {
    render(text, 0, text.len() as u32, &abi_drops(t), &[])
}

fn identifiers(t: &SyntaxTree, n: NodeId) -> Vec<u32> {
    let mut v: Vec<u32> = t.descendants(n).filter(|c| t.kind(*c) == IDENTIFIER).map(|c| name_hash(t.node_text(c))).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Hash of the tokens outside the `cuts` (whitespace and comments excluded, so that adding or
/// removing a cut member leaves no trace); a dropped body counts as one `{}` token.
fn structure_key(t: &SyntaxTree, drops: &[(u32, u32)], cuts: &[(u32, u32)]) -> Key {
    let inside = |ranges: &[(u32, u32)], start: u32| -> Option<(u32, u32)> {
        let i = ranges.partition_point(|r| r.0 <= start);
        ranges[..i].iter().rev().find(|r| start < r.1).copied()
    };
    let mut h = KeyHasher::new("structure");
    let mut last_drop = None;
    let docs: Vec<(u32, u32)> = t.descendants(NodeId::ROOT).filter(|n| t.kind(*n) == DOC_COMMENT).map(|n| (t.node(n).start, t.node(n).end)).collect();
    for n in t.descendants(NodeId::ROOT) {
        let k = t.kind(n);
        if !k.is_token() || matches!(k, WHITE_SPACE | EOL_COMMENT | BLOCK_COMMENT | SHEBANG_COMMENT | DOC_COMMENT) {
            continue;
        }
        let start = t.node(n).start;
        if inside(cuts, start).is_some() || inside(&docs, start).is_some() {
            continue;
        }
        if let Some(d) = inside(drops, start) {
            if last_drop != Some(d) {
                h.str("{}");
                last_drop = Some(d);
            }
            continue;
        }
        h.str(t.node_text(n));
    }
    h.finish()
}

/// The summary of a parsed `.kt` file.
pub fn summarize_kotlin(t: &SyntaxTree, text: &str) -> AbiSummary {
    let drops = abi_drops(t);
    let mut members = Vec::new();
    let mut cuts = Vec::new();
    let mut classes = Vec::new();
    let implicit: FxHashSet<u32> = IMPLICITLY_CALLED.iter().map(|n| name_hash(n)).collect();
    let track = |n: NodeId, container: u32, members: &mut Vec<Member>, cuts: &mut Vec<(u32, u32)>| {
        let Some(name) = declared_name(t, n) else { return };
        let name = name_hash(name);
        if implicit.contains(&name) || has_modifier(t, n, OPERATOR_KEYWORD) {
            return;
        }
        let (start, end) = (t.node(n).start, t.node(n).end);
        let member_text = render(text, start, end, &drops, &[]);
        let kept_body = !drops.iter().any(|&(s, e)| s >= start && e <= end);
        let body_mentions = kept_body.then(|| identifiers(t, n));
        members.push(Member { name, container, text: KeyHasher::new("member").str(&member_text).finish(), body_mentions });
        cuts.push((start, end));
    };
    for n in t.children(NodeId::ROOT) {
        if matches!(t.kind(n), FUN | PROPERTY) {
            track(n, 0, &mut members, &mut cuts);
        }
    }
    for n in t.descendants(NodeId::ROOT) {
        if !matches!(t.kind(n), CLASS | OBJECT_DECLARATION) {
            continue;
        }
        let name = declared_name(t, n).map(name_hash).unwrap_or(0);
        let supers = t.children(n).find(|c| t.kind(*c) == SUPER_TYPE_LIST).map(|l| identifiers(t, l)).unwrap_or_default();
        if name != 0 {
            classes.push((name, supers));
        }
        // Members of a `fun interface` define its SAM conversions, used without their name.
        if name == 0 || has_modifier(t, n, FUN_KEYWORD) {
            continue;
        }
        let Some(body) = t.children(n).find(|c| t.kind(*c) == CLASS_BODY) else { continue };
        for m in t.children(body) {
            if matches!(t.kind(m), FUN | PROPERTY) {
                track(m, name, &mut members, &mut cuts);
            }
        }
    }
    cuts.sort();
    let structure = structure_key(t, &drops, &cuts);
    AbiSummary { structure, members, mentions: identifiers(t, NodeId::ROOT), classes }
}

/// The summary of a file that is not split (Java sources, scripts): all of it is structure,
/// and every identifier-like word counts as mentioned.
pub fn summarize_whole(text: &str) -> AbiSummary {
    let mut mentions: Vec<u32> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| w.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_'))
        .map(name_hash)
        .collect();
    mentions.sort_unstable();
    mentions.dedup();
    AbiSummary { structure: KeyHasher::new("whole").str(text).finish(), members: Vec::new(), mentions, classes: Vec::new() }
}

/// The key of what a session sees of the files of the sessions it depends on (`deps`), given
/// the names its own files mention.
pub fn visible_dependency_key(own: &[&AbiSummary], deps: &[(&std::path::Path, &AbiSummary)]) -> Key {
    let mut mentioned: FxHashSet<u32> = own.iter().flat_map(|s| s.mentions.iter().copied()).collect();
    // Supertype names by class name, over the session and its dependencies.
    let mut supers: rustc_hash::FxHashMap<u32, Vec<u32>> = rustc_hash::FxHashMap::default();
    for s in own.iter().copied().chain(deps.iter().map(|(_, s)| *s)) {
        for (c, sup) in &s.classes {
            supers.entry(*c).or_default().extend(sup.iter().copied());
        }
    }
    let mut classes: FxHashSet<u32> = FxHashSet::default();
    let grow_classes = |names: &mut dyn Iterator<Item = u32>, classes: &mut FxHashSet<u32>| {
        let mut stack: Vec<u32> = names.filter(|n| supers.contains_key(n)).collect();
        while let Some(c) = stack.pop() {
            if classes.insert(c) {
                stack.extend(supers.get(&c).into_iter().flatten().copied());
            }
        }
    };
    grow_classes(&mut mentioned.iter().copied(), &mut classes);
    let members: Vec<(usize, usize, &Member)> =
        deps.iter().enumerate().flat_map(|(f, (_, s))| s.members.iter().enumerate().map(move |(i, m)| (f, i, m))).collect();
    let mut visible = vec![false; members.len()];
    loop {
        let mut grew = false;
        for (k, (_, _, m)) in members.iter().enumerate() {
            if visible[k] || !(mentioned.contains(&m.name) || (m.container != 0 && classes.contains(&m.container))) {
                continue;
            }
            visible[k] = true;
            if let Some(body) = &m.body_mentions {
                let new: Vec<u32> = body.iter().copied().filter(|n| mentioned.insert(*n)).collect();
                if !new.is_empty() {
                    grow_classes(&mut new.into_iter(), &mut classes);
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    let mut h = KeyHasher::new("visible dependencies");
    for (path, s) in deps {
        h.path(path).key(s.structure);
    }
    // By file and content, not position: adding an invisible member changes nothing.
    let mut seen: Vec<(usize, u32, u32, Key)> = members.iter().enumerate().filter(|(k, _)| visible[*k]).map(|(_, (f, _, m))| (*f, m.container, m.name, m.text)).collect();
    seen.sort_unstable();
    for (f, container, name, text) in seen {
        h.path(deps[f].0).u64(u64::from(container)).u64(u64::from(name)).key(text);
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn summary(text: &str) -> AbiSummary {
        summarize_kotlin(&ktrs_syntax::parse_file(text), text)
    }

    /// The key a session whose only file is `user` sees of a dependency whose only file is `dep`.
    fn seen(user: &str, dep: &str) -> Key {
        let (u, d) = (summary(user), summary(dep));
        visible_dependency_key(&[&u], &[(Path::new("dep.kt"), &d)])
    }

    #[test]
    fn members_are_seen_by_name() {
        let user = "fun main() { a() }";
        // Another function changes: the user does not mention it.
        assert_eq!(seen(user, "fun a() {}\nfun b(): Int = 1"), seen(user, "fun a() {}\nfun b(): Long = 1"));
        assert_eq!(seen(user, "fun a() {}"), seen(user, "fun a() {}\nfun b() {}"));
        // The mentioned function changes, is overloaded or removed.
        assert_ne!(seen(user, "fun a() {}"), seen(user, "fun a(x: Int = 1) {}"));
        assert_ne!(seen(user, "fun a() {}"), seen(user, "fun a() {}\nfun a(x: Int) {}"));
        assert_ne!(seen(user, "fun a() {}\nfun b() {}"), seen(user, "fun b() {}"));
        // Bodies that cannot change types stay invisible.
        assert_eq!(seen(user, "fun a(): Int { return 1 }"), seen(user, "fun a(): Int { return 2 }"));
    }

    #[test]
    fn implicit_types_make_their_dependencies_visible() {
        let user = "fun main() { a() }";
        assert_ne!(seen(user, "fun a() = b()\nfun b(): Int = 1"), seen(user, "fun a() = b()\nfun b(): Long = 1"));
        assert_eq!(seen(user, "fun a(): Int = b()\nfun b(): Int = 1"), seen(user, "fun a(): Int = b()\nfun b(): Long = 1"));
    }

    #[test]
    fn members_of_supertypes_of_mentioned_classes_are_visible() {
        // An implementation of `I` (through `B`) sees abstract members added to `I`.
        let user = "class C : B()";
        let dep = |extra: &str| format!("interface I {{ fun x() {extra} }}\nopen class B : I {{ override fun x() {{}} }}");
        assert_ne!(seen(user, &dep("")), seen(user, &dep("\n fun y()")));
        // A class nobody mentions.
        assert_eq!(seen(user, "class D { fun x() {} }"), seen(user, "class D { fun x() {}\n fun y() {} }"));
    }

    #[test]
    fn structure_and_implicitly_called_members_are_always_visible() {
        let user = "fun main() {}";
        assert_ne!(seen(user, "class D"), seen(user, "class D : Runnable"));
        assert_ne!(seen(user, "class D"), seen(user, "class D\nclass E"));
        assert_ne!(seen(user, "enum class E { A }"), seen(user, "enum class E { A, B }"));
        assert_ne!(seen(user, "typealias T = Int"), seen(user, "typealias T = Long"));
        assert_ne!(seen(user, "class D"), seen(user, "class D\noperator fun D.plus(d: D) = d"));
        assert_ne!(seen(user, "class D { override fun equals(other: Any?) = true }"), seen(user, "class D"));
        assert_ne!(seen(user, "fun interface F { fun f(x: Int) }"), seen(user, "fun interface F { fun f(x: Long) }"));
    }
}
