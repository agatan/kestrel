//! What a compilation can observe of the source files of the compilations it depends on, split
//! so that a declaration edit re-checks only the dependents that can see the edited declaration.
//!
//! A Kotlin file's declaration-level ("ABI") text drops bodies that cannot change declared
//! types (see [`drop_nodes`]). It is then split into:
//! - tracked members: top-level and class-member functions and properties, keyed by name and
//!   by the simple name of the containing class;
//! - units: top-level classes (with their headers, constructors, enum entries, nested classes
//!   and the members that are used without being named at the use site: operator conventions,
//!   members of `fun interface`s) and type aliases, keyed by the names they declare;
//! - the context (package, file annotations, star imports) and the imports by imported name,
//!   which give the file's declarations their meaning, and the package name;
//! - the rest of the file (top-level operator conventions, declarations without a name), which
//!   every dependent sees.
//!
//! A dependent session sees a tracked member when its files, or the text of something it sees
//! whose type follows the names it mentions (kept bodies, annotation arguments), mention the
//! member's name, or mention a class whose supertypes (by name, transitively) include the
//! member's class (overrides, implementations and inherited members). It sees a unit when one
//! of the unit's names is mentioned by its files or by anything it sees (a type declared in a
//! dependency reaches a dependent only through text the dependent sees: its own files, a seen
//! member's signature, a seen class's header, a Java source), and the subclasses of the sealed
//! classes it sees (exhaustiveness). It sees a file's context when it sees any declaration of
//! the file, with the imports of the names those declarations mention, and the set of packages of its dependencies. Everything is keyed by 32-bit name
//! hashes: a collision only makes a session see more than it needs.

use std::hash::Hasher;
use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};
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
    /// Names its declaration-level text mentions (the types of its signature).
    pub mentions: Vec<u32>,
    /// Names whose members can change what a dependent observes of this member: `mentions`
    /// when the text kept a body (its type follows them), else the names in its annotation
    /// arguments (constants rendered in diagnostics, such as deprecation messages).
    pub closure: Vec<u32>,
}

/// A class or type alias with everything inside it except its tracked members, or (`always`)
/// the part of a file every dependent sees.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Unit {
    /// The names it declares (the class, its nested classes and enum entries; the alias).
    pub names: Vec<u32>,
    /// Hash of its declaration-level text without the tracked members.
    pub text: Key,
    /// Names its text mentions.
    pub mentions: Vec<u32>,
    /// Like [`Member::closure`]: names in annotation arguments and in members that kept a body.
    pub closure: Vec<u32>,
    /// Names in the supertype lists of its classes.
    pub supers: Vec<u32>,
    /// Names of its sealed classes.
    pub sealed: Vec<u32>,
    /// Seen by every dependent.
    pub always: bool,
}

/// The ABI of a source file, split for name-based visibility.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AbiSummary {
    /// Hash of the package directive, file annotations, star imports and the imports of names
    /// used without being mentioned (operator conventions).
    pub context: Key,
    /// The other imports: (the name they import or their alias, hash), sorted.
    pub imports: Vec<(u32, Key)>,
    /// Hash of the package name.
    pub package: Key,
    pub members: Vec<Member>,
    pub units: Vec<Unit>,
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

/// The nodes of the bodies dropped from the declaration-level text, in preorder.
fn drop_nodes(t: &SyntaxTree) -> Vec<NodeId> {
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
    let mut drop: Vec<NodeId> = Vec::new();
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
                    drop.push(b);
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
                                drop.push(b);
                            }
                        }
                        k if after_eq && !k.is_token() => {
                            drop.push(c);
                            after_eq = false;
                        }
                        _ => {}
                    }
                }
            }
            CLASS_INITIALIZER | SECONDARY_CONSTRUCTOR => {
                if let Some(b) = t.children(n).find(|c| t.kind(*c) == BLOCK) {
                    drop.push(b);
                }
            }
            _ => {}
        }
    }
    drop.sort();
    drop
}

/// `text[start..end]` with the `drops` inside it replaced by `{}`.
fn render(text: &str, start: u32, end: u32, drops: &[(u32, u32)]) -> String {
    let mut out = String::with_capacity((end - start) as usize);
    let mut pos = start;
    for &(s, e) in drops {
        if s < pos || e > end || s < start {
            continue;
        }
        out.push_str(&text[pos as usize..s as usize]);
        out.push_str("{}");
        pos = e;
    }
    out.push_str(&text[pos as usize..end as usize]);
    out
}

/// The declaration-level text of a parsed `.kt` file.
#[cfg(test)]
pub fn abi_text_of(t: &SyntaxTree, text: &str) -> String {
    let drops: Vec<(u32, u32)> = drop_nodes(t).into_iter().map(|b| (t.start(b), t.end(b))).collect();
    render(text, 0, text.len() as u32, &drops)
}

/// Marks of nodes (by id): the root of a dropped body or of a tracked member.
const DROP: u8 = 1;
const CUT: u8 = 2;

/// Walks the tokens inside `n` (whitespace and comments excluded), skipping dropped bodies
/// (reported once each as `None`) and, with `skip_cuts`, tracked members.
fn walk(t: &SyntaxTree, marks: &[u8], n: NodeId, skip_cuts: bool, mut f: impl FnMut(Option<NodeId>)) {
    let end = t.subtree_end(n);
    let mut i = n.0 + 1;
    while i < end {
        let id = NodeId(i);
        let k = t.kind(id);
        match marks[i as usize] {
            DROP => {
                f(None);
                i = t.subtree_end(id);
            }
            CUT if skip_cuts => i = t.subtree_end(id),
            _ if k == DOC_COMMENT => i = t.subtree_end(id),
            _ => {
                if k.is_token() && !k.is_trivia() {
                    f(Some(id));
                }
                i += 1;
            }
        }
    }
}

fn sorted(mut v: Vec<u32>) -> Vec<u32> {
    v.sort_unstable();
    v.dedup();
    v
}

/// Names (identifiers) inside `n` outside dropped bodies (and tracked members, with `skip_cuts`).
fn identifiers(t: &SyntaxTree, marks: &[u8], n: NodeId, skip_cuts: bool) -> Vec<u32> {
    let mut v = Vec::new();
    walk(t, marks, n, skip_cuts, |c| {
        if let Some(c) = c.filter(|c| t.kind(*c) == IDENTIFIER) {
            v.push(name_hash(t.node_text(c)));
        }
    });
    sorted(v)
}

/// Whether a dropped body lies inside `n`.
fn has_drop(t: &SyntaxTree, marks: &[u8], n: NodeId) -> bool {
    marks[n.0 as usize + 1..t.subtree_end(n) as usize].contains(&DROP)
}

/// Names in the annotation arguments inside `n` (see [`Member::closure`]) outside dropped bodies
/// and tracked members, and with `kept_members` those of the untracked functions and properties
/// that kept their body.
fn closure_names(t: &SyntaxTree, marks: &[u8], n: NodeId, kept_members: bool) -> Vec<u32> {
    let mut v = Vec::new();
    let end = t.subtree_end(n);
    let mut i = n.0 + 1;
    while i < end {
        let id = NodeId(i);
        if marks[i as usize] != 0 {
            i = t.subtree_end(id);
            continue;
        }
        match t.kind(id) {
            ANNOTATION_ENTRY => {
                for a in t.children(id).filter(|c| t.kind(*c) == VALUE_ARGUMENT_LIST) {
                    v.extend(identifiers(t, marks, a, true));
                }
            }
            FUN | PROPERTY if kept_members && !has_drop(t, marks, id) => {
                v.extend(identifiers(t, marks, id, true));
                i = t.subtree_end(id);
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    sorted(v)
}

/// The name an import directive makes visible (its alias or last segment); `None` for star
/// imports (and malformed ones).
fn import_name(t: &SyntaxTree, d: NodeId) -> Option<u32> {
    if t.descendants(d).any(|c| t.kind(c) == MUL) {
        return None;
    }
    if let Some(alias) = t.children(d).find(|c| t.kind(*c) == IMPORT_ALIAS) {
        return t.descendants(alias).find(|c| t.kind(*c) == IDENTIFIER).map(|c| name_hash(t.node_text(c)));
    }
    t.descendants(d).filter(|c| t.kind(*c) == IDENTIFIER).last().map(|c| name_hash(t.node_text(c)))
}

/// The summary of a parsed `.kt` file.
pub fn summarize_kotlin(t: &SyntaxTree, text: &str) -> AbiSummary {
    let drops = drop_nodes(t);
    let drop_ranges: Vec<(u32, u32)> = drops.iter().map(|b| (t.start(*b), t.end(*b))).collect();
    let mut marks = vec![0u8; t.len()];
    for d in &drops {
        marks[d.0 as usize] = DROP;
    }
    let implicit: FxHashSet<u32> = IMPLICITLY_CALLED.iter().map(|n| name_hash(n)).collect();
    let trackable = |n: NodeId| {
        matches!(t.kind(n), FUN | PROPERTY) && declared_name(t, n).is_some_and(|d| !implicit.contains(&name_hash(d))) && !has_modifier(t, n, OPERATOR_KEYWORD)
    };
    // Tracked members: (node, container).
    let mut tracked: Vec<(NodeId, u32)> = t.children(NodeId::ROOT).filter(|n| trackable(*n)).map(|n| (n, 0)).collect();
    let mut classes = Vec::new();
    for n in t.descendants(NodeId::ROOT) {
        if !matches!(t.kind(n), CLASS | OBJECT_DECLARATION) {
            continue;
        }
        let name = declared_name(t, n).map(name_hash).unwrap_or(0);
        let supers = t.children(n).find(|c| t.kind(*c) == SUPER_TYPE_LIST).map(|l| identifiers(t, &marks, l, false)).unwrap_or_default();
        if name != 0 {
            classes.push((name, supers));
        }
        // Members of a `fun interface` define its SAM conversions, used without their name.
        if name == 0 || has_modifier(t, n, FUN_KEYWORD) {
            continue;
        }
        let Some(body) = t.children(n).find(|c| t.kind(*c) == CLASS_BODY) else { continue };
        tracked.extend(t.children(body).filter(|m| trackable(*m)).map(|m| (m, name)));
    }
    for (n, _) in &tracked {
        marks[n.0 as usize] = CUT;
    }
    let members = tracked
        .iter()
        .map(|&(n, container)| {
            let member_text = render(text, t.start(n), t.end(n), &drop_ranges);
            let mentions = identifiers(t, &marks, n, false);
            let closure = if has_drop(t, &marks, n) { closure_names(t, &marks, n, false) } else { mentions.clone() };
            Member {
                name: declared_name(t, n).map(name_hash).unwrap_or(0),
                container,
                text: KeyHasher::new("member").str(&member_text).finish(),
                mentions,
                closure,
            }
        })
        .collect();
    // Hashes the tokens of `n` outside tracked members; a dropped body counts as one `{}` token.
    let tokens = |h: &mut KeyHasher, n: NodeId| {
        walk(t, &marks, n, true, |c| {
            h.str(c.map_or("{}", |c| t.node_text(c)));
        });
    };
    let mut context = KeyHasher::new("context");
    let mut package = KeyHasher::new("package");
    let mut rest = KeyHasher::new("rest");
    let mut rest_mentions = Vec::new();
    let mut has_rest = false;
    let mut units = Vec::new();
    let mut imports = Vec::new();
    for n in t.children(NodeId::ROOT) {
        let k = t.kind(n);
        if k.is_trivia() || marks[n.0 as usize] == CUT {
            continue;
        }
        match k {
            IMPORT_LIST => {
                for d in t.children(n).filter(|d| t.kind(*d) == IMPORT_DIRECTIVE) {
                    let mut h = KeyHasher::new("import");
                    tokens(&mut h, d);
                    match import_name(t, d).filter(|n| !implicit.contains(n) && !t.node_text(d).contains("component")) {
                        Some(name) => imports.push((name, h.finish())),
                        None => {
                            context.key(h.finish());
                        }
                    }
                }
            }
            PACKAGE_DIRECTIVE | FILE_ANNOTATION_LIST => {
                tokens(&mut context, n);
                if k == PACKAGE_DIRECTIVE {
                    tokens(&mut package, n);
                }
            }
            CLASS | OBJECT_DECLARATION | TYPEALIAS if declared_name(t, n).is_some() => {
                let (mut names, mut supers, mut sealed) = (Vec::new(), Vec::new(), Vec::new());
                for c in std::iter::once(n).chain(t.descendants(n)) {
                    match t.kind(c) {
                        CLASS | OBJECT_DECLARATION | ENUM_ENTRY | TYPEALIAS => {
                            if let Some(name) = declared_name(t, c).map(name_hash) {
                                names.push(name);
                                if has_modifier(t, c, SEALED_KEYWORD) {
                                    sealed.push(name);
                                }
                            }
                        }
                        SUPER_TYPE_LIST => supers.extend(identifiers(t, &marks, c, true)),
                        _ => {}
                    }
                }
                let mut h = KeyHasher::new("unit");
                tokens(&mut h, n);
                units.push(Unit {
                    names: sorted(names),
                    text: h.finish(),
                    mentions: identifiers(t, &marks, n, true),
                    closure: closure_names(t, &marks, n, true),
                    supers: sorted(supers),
                    sealed: sorted(sealed),
                    always: false,
                });
            }
            _ => {
                walk(t, &marks, n, true, |c| {
                    rest.str(c.map_or("{}", |c| t.node_text(c)));
                    has_rest = true;
                });
                rest_mentions.extend(identifiers(t, &marks, n, true));
            }
        }
    }
    if has_rest {
        let mentions = sorted(rest_mentions);
        units.push(Unit { names: Vec::new(), text: rest.finish(), closure: mentions.clone(), mentions, supers: Vec::new(), sealed: Vec::new(), always: true });
    }
    let all = sorted(t.descendants(NodeId::ROOT).filter(|c| t.kind(*c) == IDENTIFIER).map(|c| name_hash(t.node_text(c))).collect());
    imports.sort_unstable();
    AbiSummary { context: context.finish(), imports, package: package.finish(), members, units, mentions: all, classes }
}

/// The summary of a file that is not split (Java sources, scripts): all of it is seen by every
/// dependent, and every identifier-like word counts as mentioned.
pub fn summarize_whole(text: &str) -> AbiSummary {
    let mentions = sorted(
        text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .filter(|w| w.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_'))
            .map(name_hash)
            .collect(),
    );
    let whole = Unit {
        names: Vec::new(),
        text: KeyHasher::new("whole").str(text).finish(),
        mentions: mentions.clone(),
        closure: Vec::new(),
        supers: Vec::new(),
        sealed: Vec::new(),
        always: true,
    };
    AbiSummary { context: 0, imports: Vec::new(), package: 0, members: Vec::new(), units: vec![whole], mentions, classes: Vec::new() }
}

/// A source file of a session.
pub struct SourceFile<'a> {
    pub path: &'a Path,
    pub summary: &'a AbiSummary,
    pub session: usize,
}

/// Name indexes over the source files of all sessions, to compute what each session sees of
/// its dependencies ([`DependencyIndex::visible_key`]).
pub struct DependencyIndex<'a> {
    files: Vec<SourceFile<'a>>,
    /// Hashes of the files' paths.
    paths: Vec<Key>,
    /// Files by session.
    by_session: Vec<Vec<u32>>,
    /// (file, index in the file) of every member and unit.
    members: Vec<(u32, u32)>,
    units: Vec<(u32, u32)>,
    /// Units seen by every dependent.
    always: Vec<u32>,
    members_by_name: FxHashMap<u32, Vec<u32>>,
    members_by_container: FxHashMap<u32, Vec<u32>>,
    units_by_name: FxHashMap<u32, Vec<u32>>,
    /// Units by the sealed class names in their supertype lists.
    units_by_sealed_super: FxHashMap<u32, Vec<u32>>,
    /// Supertype names by class name.
    supers: FxHashMap<u32, Vec<u32>>,
}

/// A step of [`DependencyIndex::visible_key`].
enum Work {
    /// A name whose members the session sees (it also sees the name's units).
    Mention(u32),
    /// A name whose units the session sees.
    Seen(u32),
    /// A class whose members the session sees (and those of its supertypes).
    Class(u32),
}

impl<'a> DependencyIndex<'a> {
    pub fn new(files: Vec<SourceFile<'a>>, sessions: usize) -> DependencyIndex<'a> {
        let sealed: FxHashSet<u32> = files.iter().flat_map(|f| f.summary.units.iter().flat_map(|u| u.sealed.iter().copied())).collect();
        let mut x = DependencyIndex {
            files: Vec::new(),
            paths: files.iter().map(|f| KeyHasher::new("path").path(f.path).finish()).collect(),
            by_session: vec![Vec::new(); sessions],
            members: Vec::new(),
            units: Vec::new(),
            always: Vec::new(),
            members_by_name: FxHashMap::default(),
            members_by_container: FxHashMap::default(),
            units_by_name: FxHashMap::default(),
            units_by_sealed_super: FxHashMap::default(),
            supers: FxHashMap::default(),
        };
        for (fi, f) in files.iter().enumerate() {
            let fi = fi as u32;
            x.by_session[f.session].push(fi);
            for (i, m) in f.summary.members.iter().enumerate() {
                let id = x.members.len() as u32;
                x.members.push((fi, i as u32));
                x.members_by_name.entry(m.name).or_default().push(id);
                if m.container != 0 {
                    x.members_by_container.entry(m.container).or_default().push(id);
                }
            }
            for (i, u) in f.summary.units.iter().enumerate() {
                let id = x.units.len() as u32;
                x.units.push((fi, i as u32));
                if u.always {
                    x.always.push(id);
                }
                for n in &u.names {
                    x.units_by_name.entry(*n).or_default().push(id);
                }
                for s in u.supers.iter().filter(|s| sealed.contains(s)) {
                    x.units_by_sealed_super.entry(*s).or_default().push(id);
                }
            }
            for (c, sup) in &f.summary.classes {
                x.supers.entry(*c).or_default().extend(sup.iter().copied());
            }
        }
        x.files = files;
        x
    }

    fn member(&self, id: u32) -> (u32, &Member) {
        let (f, i) = self.members[id as usize];
        (f, &self.files[f as usize].summary.members[i as usize])
    }

    fn unit(&self, id: u32) -> (u32, &Unit) {
        let (f, i) = self.units[id as usize];
        (f, &self.files[f as usize].summary.units[i as usize])
    }

    /// The key of what `session` sees of the files of the sessions it depends on (`deps`, by
    /// session index; false for the session itself).
    pub fn visible_key(&self, session: usize, deps: &[bool]) -> Key {
        let is_dep = |f: u32| deps[self.files[f as usize].session];
        let mut mentioned: FxHashSet<u32> = FxHashSet::default();
        let mut seen: FxHashSet<u32> = FxHashSet::default();
        let mut classes: FxHashSet<u32> = FxHashSet::default();
        // Seen members and units: a flag by id, and the ids in the order they were seen.
        let mut member_seen = (vec![false; self.members.len()], Vec::new());
        let mut unit_seen = (vec![false; self.units.len()], Vec::new());
        let mut work: Vec<Work> = Vec::new();
        let see = |id: u32, f: u32, mentions: &[u32], closure: &[u32], seen: &mut (Vec<bool>, Vec<u32>), work: &mut Vec<Work>| {
            if is_dep(f) && !std::mem::replace(&mut seen.0[id as usize], true) {
                seen.1.push(id);
                work.extend(mentions.iter().map(|n| Work::Seen(*n)));
                work.extend(closure.iter().map(|n| Work::Mention(*n)));
            }
        };
        let see_member = |id: u32, member_seen: &mut (Vec<bool>, Vec<u32>), work: &mut Vec<Work>| {
            let (f, m) = self.member(id);
            see(id, f, &m.mentions, &m.closure, member_seen, work);
        };
        let see_unit = |id: u32, unit_seen: &mut (Vec<bool>, Vec<u32>), work: &mut Vec<Work>| {
            let (f, u) = self.unit(id);
            see(id, f, &u.mentions, &u.closure, unit_seen, work);
        };
        for &f in &self.by_session[session] {
            work.extend(self.files[f as usize].summary.mentions.iter().map(|n| Work::Mention(*n)));
        }
        for &id in &self.always {
            see_unit(id, &mut unit_seen, &mut work);
        }
        while let Some(w) = work.pop() {
            match w {
                Work::Mention(n) => {
                    if mentioned.insert(n) {
                        work.push(Work::Seen(n));
                        for id in self.members_by_name.get(&n).into_iter().flatten() {
                            see_member(*id, &mut member_seen, &mut work);
                        }
                        if self.supers.contains_key(&n) {
                            work.push(Work::Class(n));
                        }
                    }
                }
                Work::Class(c) => {
                    if classes.insert(c) {
                        for id in self.members_by_container.get(&c).into_iter().flatten() {
                            see_member(*id, &mut member_seen, &mut work);
                        }
                        work.extend(self.supers.get(&c).into_iter().flatten().map(|s| Work::Class(*s)));
                    }
                }
                Work::Seen(n) => {
                    if seen.insert(n) {
                        for id in self.units_by_name.get(&n).into_iter().flatten().chain(self.units_by_sealed_super.get(&n).into_iter().flatten()) {
                            see_unit(*id, &mut unit_seen, &mut work);
                        }
                    }
                }
            }
        }
        let mut h = KeyHasher::new("visible dependencies");
        let mut packages: Vec<Key> =
            (0..deps.len()).filter(|s| deps[*s]).flat_map(|s| self.by_session[s].iter().map(|f| self.files[*f as usize].summary.package)).collect();
        packages.sort_unstable();
        packages.dedup();
        for p in packages {
            h.key(p);
        }
        // By file and content, not position: adding an unseen declaration changes nothing.
        let mut units: Vec<(u32, Key, &Unit)> = unit_seen
            .1
            .iter()
            .map(|id| {
                let (f, u) = self.unit(*id);
                (f, u.text, u)
            })
            .collect();
        let mut members: Vec<(u32, u32, u32, Key, &Member)> = member_seen
            .1
            .iter()
            .map(|id| {
                let (f, m) = self.member(*id);
                (f, m.container, m.name, m.text, m)
            })
            .collect();
        units.sort_unstable_by_key(|u| (u.0, u.1));
        members.sort_unstable_by_key(|m| (m.0, m.1, m.2, m.3));
        let (mut ui, mut mi) = (0, 0);
        // Per seen file (in file order): its context, the imports of the names its seen
        // declarations mention, its seen units and members.
        while ui < units.len() || mi < members.len() {
            let f = units.get(ui).map_or(u32::MAX, |u| u.0).min(members.get(mi).map_or(u32::MAX, |m| m.0));
            let uj = ui + units[ui..].iter().take_while(|u| u.0 == f).count();
            let mj = mi + members[mi..].iter().take_while(|m| m.0 == f).count();
            let file = &self.files[f as usize];
            h.str("file").key(self.paths[f as usize]).key(file.summary.context);
            let mentioned_here = |n: u32| {
                units[ui..uj].iter().any(|u| u.2.mentions.binary_search(&n).is_ok()) || members[mi..mj].iter().any(|m| m.4.mentions.binary_search(&n).is_ok())
            };
            for (name, import) in file.summary.imports.iter().filter(|(n, _)| mentioned_here(*n)) {
                h.u64(u64::from(*name)).key(*import);
            }
            for u in &units[ui..uj] {
                h.str("unit").key(u.1);
            }
            for m in &members[mi..mj] {
                h.str("member").u64(u64::from(m.1)).u64(u64::from(m.2)).key(m.3);
            }
            (ui, mi) = (uj, mj);
        }
        h.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(text: &str) -> AbiSummary {
        summarize_kotlin(&ktrs_syntax::parse_file(text), text)
    }

    /// The key a session whose only file is `user` sees of a dependency with the files `deps`
    /// (Kotlin, or Java when the name is given: `("J.java", text)`).
    fn seen_files(user: &str, deps: &[(&str, &str)]) -> Key {
        let u = summary(user);
        let d: Vec<AbiSummary> = deps.iter().map(|(p, t)| if p.ends_with(".java") { summarize_whole(t) } else { summary(t) }).collect();
        let mut files = vec![SourceFile { path: Path::new("user.kt"), summary: &u, session: 0 }];
        files.extend(d.iter().zip(deps).map(|(s, (p, _))| SourceFile { path: Path::new(*p), summary: s, session: 1 }));
        DependencyIndex::new(files, 2).visible_key(0, &[false, true])
    }

    fn seen_all(user: &str, deps: &[&str]) -> Key {
        let paths: Vec<String> = (0..deps.len()).map(|i| format!("dep{i}.kt")).collect();
        let files: Vec<(&str, &str)> = paths.iter().map(|p| p.as_str()).zip(deps.iter().copied()).collect();
        seen_files(user, &files)
    }

    fn seen(user: &str, dep: &str) -> Key {
        seen_all(user, &[dep])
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
    fn annotation_arguments_make_their_dependencies_visible() {
        let dep = |v: &str| format!("@Deprecated(MESSAGE) fun a() {{}}\nconst val MESSAGE = \"{v}\"");
        assert_ne!(seen("fun main() { a() }", &dep("x")), seen("fun main() { a() }", &dep("y")));
        let dep = |v: &str| format!("@Deprecated(MESSAGE) class A\nconst val MESSAGE = \"{v}\"");
        assert_ne!(seen("val a: A? = null", &dep("x")), seen("val a: A? = null", &dep("y")));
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
    fn classes_and_aliases_are_seen_by_name() {
        let user = "fun main() { D() }";
        assert_ne!(seen(user, "class D"), seen(user, "class D : Runnable"));
        assert_ne!(seen(user, "enum class D { A }"), seen(user, "enum class D { A, B }"));
        assert_ne!(seen(user, "class D { override fun equals(other: Any?) = true }"), seen(user, "class D"));
        assert_ne!(seen(user, "class D { operator fun plus(d: D) = d }"), seen(user, "class D"));
        // Classes and aliases nobody mentions.
        assert_eq!(seen(user, "class D"), seen(user, "class D\nclass E"));
        assert_eq!(seen(user, "class D\nclass E"), seen(user, "class D\nclass E : Runnable"));
        assert_eq!(seen(user, "class D\ntypealias T = Int"), seen(user, "class D\ntypealias T = Long"));
        assert_ne!(seen("val t: T = 1", "typealias T = Int"), seen("val t: T = 1", "typealias T = Long"));
        // Nested classes are part of their top-level class.
        assert_ne!(seen("val n: D.N? = null", "class D { class N }"), seen("val n: D.N? = null", "class D { class N : Runnable }"));
    }

    #[test]
    fn types_reach_dependents_through_what_they_see() {
        // `a()` returns a `D`: its supertypes, and theirs, matter to the user.
        let user = "fun main() { a().x() }";
        let dep = |sup: &str| format!("fun a(): D = D()\nclass D : E()\nopen class E{sup}");
        assert_ne!(seen(user, &dep("")), seen(user, &dep(" : Runnable")));
        // Across files of the dependency, and through an implicit type.
        assert_ne!(seen_all(user, &["fun a(): D = D()", "class D"]), seen_all(user, &["fun a(): D = D()", "class D : Runnable"]));
        let f = "fun a() = b()\nfun b(): D = D()";
        assert_ne!(seen_all(user, &[f, "class D"]), seen_all(user, &[f, "class D : Runnable"]));
        // Through a Java source.
        let java = ("J.java", "class J { static D get() { return null; } }");
        assert_ne!(seen_files("fun main() { J.get() }", &[java, ("d.kt", "class D")]), seen_files("fun main() { J.get() }", &[java, ("d.kt", "class D : Runnable")]));
    }

    #[test]
    fn subclasses_of_seen_sealed_classes_are_visible() {
        let user = "fun f(s: S) = when (s) { is A -> 1 }";
        assert_ne!(seen_all(user, &["sealed class S", "class A : S()"]), seen_all(user, &["sealed class S", "class A : S()", "class B : S()"]));
        // Subclasses of classes that are not sealed.
        let user = "fun f(s: O) = 1";
        assert_eq!(seen_all(user, &["open class O", "class A : O()"]), seen_all(user, &["open class O", "class A : O()", "class B : O()"]));
    }

    #[test]
    fn contexts_are_seen_with_their_declarations() {
        let user = "fun main() { a() }";
        assert_ne!(seen(user, "import x.Y\nfun a(): Y = Y()"), seen(user, "import z.Y\nfun a(): Y = Y()"));
        assert_eq!(seen_all(user, &["fun a() {}", "import x.Y\nclass B"]), seen_all(user, &["fun a() {}", "import z.Y\nclass B"]));
        // Imports of names the seen declarations do not mention (used in dropped bodies).
        assert_eq!(seen(user, "import x.Y\nfun a() {}"), seen(user, "import x.Y\nimport x.Z\nfun a() {}"));
        assert_eq!(seen(user, "import x.Y\nfun a() {}"), seen(user, "import z.Y\nfun a() {}"));
        assert_ne!(seen(user, "import x.Y\nfun a(): Y = Y()"), seen(user, "import x.Y as Z\nfun a(): Y = Y()"));
        // Star imports and imported operators.
        assert_ne!(seen(user, "fun a() {}"), seen(user, "import x.*\nfun a() {}"));
        assert_ne!(seen(user, "fun a() = 1 + 2"), seen(user, "import x.plus\nfun a() = 1 + 2"));
        // A new package is seen by every dependent; a new file in a known package is not.
        assert_ne!(seen_all(user, &["package p\nfun a() {}"]), seen_all(user, &["package p\nfun a() {}", "package q\nclass B"]));
        assert_eq!(seen_all(user, &["package p\nfun a() {}"]), seen_all(user, &["package p\nfun a() {}", "package p\nclass B"]));
    }

    #[test]
    fn top_level_operators_and_java_sources_are_always_visible() {
        let user = "fun main() {}";
        assert_ne!(seen(user, "class D"), seen(user, "class D\noperator fun D.plus(d: D) = d"));
        assert_ne!(seen_files(user, &[("J.java", "class J {}")]), seen_files(user, &[("J.java", "class J { int x; }")]));
        let user = "val f: F? = null";
        assert_ne!(seen(user, "fun interface F { fun f(x: Int) }"), seen(user, "fun interface F { fun f(x: Long) }"));
    }
}
