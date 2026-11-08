//! The persistent cache of `ktrs check` (`<project>/build/ktrs/cache/`).
//!
//! Results are reused only when every input they depend on is unchanged:
//! - type check, per compilation (session): the session fingerprint ([`session_keys`]) covers
//!   the ktrs executable, the JDK image, the compilation's settings, the contents of its Kotlin
//!   and Java sources, the metadata of its binary classpath and, transitively, the fingerprints
//!   of the sessions it depends on (source dependencies and friends). The cached value is what
//!   the session contributes to the report after kotlinc's per-compilation filtering.
//! - lint, per (detekt task group, file): the key covers the group's settings (configuration and
//!   custom rule file contents), the file's path and content and, for groups linting with type
//!   resolution, the fingerprints of the sessions containing the file.
//!
//! Hashes are 128-bit SipHash-1-3. File metadata (modification time, size) stands for the
//! contents of jars, class directories and the executable, as in Gradle's up-to-date checks.

use std::hash::Hasher;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use siphasher::sip128::{Hasher128, SipHasher13};

use ktrs_project::Project;

pub type Key = u128;

/// Bumped when the meaning of cached values changes without a change of the executable.
const FORMAT: &str = "ktrs-check-cache-1";

pub struct KeyHasher(SipHasher13);

impl KeyHasher {
    pub fn new(domain: &str) -> KeyHasher {
        let mut h = KeyHasher(SipHasher13::new());
        h.str(domain);
        h
    }
    pub fn bytes(&mut self, b: &[u8]) -> &mut KeyHasher {
        self.0.write_usize(b.len());
        self.0.write(b);
        self
    }
    pub fn str(&mut self, s: &str) -> &mut KeyHasher {
        self.bytes(s.as_bytes())
    }
    pub fn path(&mut self, p: &Path) -> &mut KeyHasher {
        self.bytes(p.as_os_str().as_encoded_bytes())
    }
    pub fn u64(&mut self, v: u64) -> &mut KeyHasher {
        self.0.write_u64(v);
        self
    }
    pub fn key(&mut self, k: Key) -> &mut KeyHasher {
        self.0.write_u128(k);
        self
    }
    pub fn finish(&self) -> Key {
        self.0.finish128().into()
    }
}

/// The inputs outside the project's files: the ktrs executable and the JDK image.
pub fn environment_key(jdk: Option<&Path>) -> Result<Key, String> {
    let exe = std::env::current_exe().map_err(|e| format!("the ktrs executable: {e}"))?;
    let mut h = KeyHasher::new(FORMAT);
    h.path(&exe).key(stat_key(&exe)?);
    match jdk {
        Some(j) => h.str("jdk").path(j).key(stat_key(j)?),
        None => h.str("no jdk"),
    };
    Ok(h.finish())
}

/// A path's metadata: missing, or modification time and size (directories: of every entry
/// below them).
pub fn stat_key(path: &Path) -> Result<Key, String> {
    let mut h = KeyHasher::new("stat");
    stat_into(path, &mut h)?;
    Ok(h.finish())
}

fn stat_into(path: &Path, h: &mut KeyHasher) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let m = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            h.str("missing");
            return Ok(());
        }
        Err(e) => return Err(err(e)),
    };
    if m.is_dir() {
        h.str("dir");
        let mut entries: Vec<PathBuf> = std::fs::read_dir(path).map_err(err)?.map(|e| e.map(|e| e.path())).collect::<Result<_, _>>().map_err(err)?;
        entries.sort();
        for e in entries {
            h.path(&e);
            stat_into(&e, h)?;
        }
    } else {
        let mtime = m.modified().map_err(err)?.duration_since(std::time::UNIX_EPOCH).map_err(|e| format!("{}: {e}", path.display()))?;
        h.str("file").u64(m.len()).key(mtime.as_nanos());
    }
    Ok(())
}

/// The declaration-level ("ABI") text of a Kotlin file: what other compilations can observe
/// of it. Bodies that cannot change the declarations' types are dropped: bodies of functions with
/// an explicit return type or a block body (`Unit`), initializers and accessor bodies of
/// properties with an explicit type, `init` blocks and secondary constructor bodies — unless the
/// declaration is `inline`/`const` or the body declares a `contract` (callers' smart casts).
/// Everything else (signatures, annotations, implicitly typed bodies, delegates) is kept.
#[cfg(test)]
fn abi_text(path: &Path, text: &str) -> String {
    if !is_kotlin_file(path) {
        return text.to_owned();
    }
    abi_text_of(&ktrs_syntax::parse_file(text), text)
}

fn is_kotlin_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some("kt")
}

/// [`abi_text`] of a parsed `.kt` file.
fn abi_text_of(t: &ktrs_syntax::SyntaxTree, text: &str) -> String {
    use ktrs_syntax::kind::SyntaxKind::*;
    use ktrs_syntax::NodeId;
    let has_modifier = |n: NodeId, k: ktrs_syntax::SyntaxKind| {
        t.children(n).filter(|c| t.kind(*c) == MODIFIER_LIST).any(|m| t.children(m).any(|c| t.kind(c) == k))
    };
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
                if has_modifier(n, INLINE_KEYWORD) {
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
                if !typed || has_modifier(n, CONST_KEYWORD) || has_modifier(n, INLINE_KEYWORD) {
                    continue;
                }
                let mut after_eq = false;
                for c in t.children(n) {
                    match t.kind(c) {
                        EQ => after_eq = true,
                        PROPERTY_ACCESSOR if !has_modifier(c, INLINE_KEYWORD) => {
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
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    for (start, end) in drop {
        let (start, end) = (start as usize, end as usize);
        if start < pos {
            continue;
        }
        out.push_str(&text[pos..start]);
        out.push_str("{}");
        pos = end;
    }
    out.push_str(&text[pos..]);
    out
}

/// Content hashes of files.
pub struct Contents {
    pub keys: FxHashMap<PathBuf, Key>,
    /// Hash of each file's [`abi_text`]: what other compilations see of it.
    pub abi: FxHashMap<PathBuf, Key>,
    /// (path, metadata key, content key, ABI key) of the files whose metadata had settled when
    /// they were read: their keys are reused while the metadata stays the same.
    pub known: Vec<(PathBuf, Key, Key, Key)>,
    /// Files read in this run.
    pub read: usize,
    /// Syntax trees of the `.kt` files read in this run (the analysis takes them instead of
    /// parsing the files again).
    pub trees: FxHashMap<PathBuf, ktrs_syntax::SyntaxTree>,
}

/// A file is read again unless its metadata is older than this when it was read: within a
/// file system's timestamp granularity, a later write could keep the size and times.
const SETTLE_NANOS: i128 = 2_000_000_000;

/// Content hashes of files (read as UTF-8 like the analysis and the linter do), reusing the
/// `known` hash of a file (by path: metadata key, content key) while its metadata (device,
/// inode, size, modification and change times) is unchanged.
pub fn content_keys(paths: &[&Path], known: &FxHashMap<PathBuf, (Key, Key, Key)>) -> Result<Contents, String> {
    use std::os::unix::fs::MetadataExt;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| format!("system time: {e}"))?.as_nanos() as i128;
    let results: Vec<(PathBuf, (Key, Key), Option<Key>, Option<Option<ktrs_syntax::SyntaxTree>>)> = paths
        .par_iter()
        .map(|p| {
            let err = |e: std::io::Error| format!("{}: {e}", p.display());
            // Metadata before contents: a write in between changes the metadata seen next time.
            let m = std::fs::metadata(p).map_err(err)?;
            let mtime = m.mtime() as i128 * 1_000_000_000 + m.mtime_nsec() as i128;
            let ctime = m.ctime() as i128 * 1_000_000_000 + m.ctime_nsec() as i128;
            let stat = KeyHasher::new("file metadata").u64(m.dev()).u64(m.ino()).u64(m.size()).key(mtime as u128).key(ctime as u128).finish();
            if let Some((s, c, a)) = known.get(*p) {
                if *s == stat {
                    return Ok((p.to_path_buf(), (*c, *a), Some(stat), None));
                }
            }
            let text = std::fs::read_to_string(p).map_err(err)?;
            let settled = mtime.max(ctime) < now - SETTLE_NANOS;
            let tree = is_kotlin_file(p).then(|| ktrs_syntax::parse_file(&text));
            let abi = match &tree {
                Some(t) => abi_text_of(t, &text),
                None => text.clone(),
            };
            let keys = (KeyHasher::new("content").str(&text).finish(), KeyHasher::new("abi").str(&abi).finish());
            Ok((p.to_path_buf(), keys, settled.then_some(stat), Some(tree)))
        })
        .collect::<Result<_, String>>()?;
    let read = results.iter().filter(|r| r.3.is_some()).count();
    let known = results.iter().filter_map(|(p, (c, a), s, _)| Some((p.clone(), (*s)?, *c, *a))).collect();
    let abi = results.iter().map(|(p, (_, a), _, _)| (p.clone(), *a)).collect();
    let mut keys = FxHashMap::default();
    let mut trees = FxHashMap::default();
    for (p, (c, _), _, tree) in results {
        if let Some(Some(t)) = tree {
            trees.insert(p.clone(), t);
        }
        keys.insert(p, c);
    }
    Ok(Contents { keys, abi, known, read, trees })
}

/// The fingerprint of every session (by index).
/// `contents` must have the key of every Kotlin and Java source.
pub fn session_keys(project: &Project, environment: Key, contents: &FxHashMap<PathBuf, Key>, abi: &FxHashMap<PathBuf, Key>) -> Result<Vec<Key>, String> {
    let mut classpath: Vec<&Path> = project.sessions.iter().flat_map(|s| s.binary_classpath.iter().map(|p| p.as_path())).collect();
    classpath.sort();
    classpath.dedup();
    let stats: FxHashMap<&Path, Key> = classpath.par_iter().map(|p| Ok((*p, stat_key(p)?))).collect::<Result<_, String>>()?;
    // A session's results depend on its own sources and on what it can see of the compilations
    // it depends on: their declarations (`abi_text`), not their bodies.
    let own_key = |s: &ktrs_project::Session, sources: &FxHashMap<PathBuf, Key>| -> Key {
            let mut h = KeyHasher::new("session");
            h.key(environment).str(&s.name);
            h.str(&format!("{:?}", s.compilation)).str(&format!("{:?}", s.settings)).str(&format!("{:?}", s.plugins));
            h.str("dependencies");
            for d in &s.source_dependencies {
                h.str(&project.sessions[d.0 as usize].name);
            }
            h.str("friends");
            for d in &s.friends {
                h.str(&project.sessions[d.0 as usize].name);
            }
            h.str("sources");
            for p in s.kotlin_sources.iter().chain(&s.java_sources) {
                h.path(p).key(sources[p.as_path()]);
            }
            h.str("classpath");
            for p in &s.binary_classpath {
                h.path(p).key(stats[p.as_path()]);
            }
            h.finish()
    };
    let own: Vec<Key> = project.sessions.iter().map(|s| own_key(s, contents)).collect();
    let own_abi: Vec<Key> = project.sessions.iter().map(|s| own_key(s, abi)).collect();
    let n = project.sessions.len();
    Ok((0..n)
        .map(|i| {
            let mut seen = vec![false; n];
            let mut stack = vec![i];
            while let Some(j) = stack.pop() {
                if std::mem::replace(&mut seen[j], true) {
                    continue;
                }
                let s = &project.sessions[j];
                stack.extend(s.source_dependencies.iter().chain(&s.friends).map(|d| d.0 as usize));
            }
            let mut h = KeyHasher::new("closure");
            h.key(own[i]);
            for (j, _) in seen.iter().enumerate().filter(|(j, s)| **s && *j != i) {
                h.key(own_abi[j]);
            }
            h.finish()
        })
        .collect())
}

/// What one session contributes to the type-check report, after kotlinc's per-compilation
/// filtering (`-nowarn`/`-Werror`, no warnings next to errors, incomplete sessions).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SessionReport {
    /// In report order within the session (before the report's sort by path and range).
    pub diagnostics: Vec<ReportedDiagnostic>,
    /// Diagnostics not reported because the session is incomplete.
    pub skipped: usize,
    /// Rendered internal-error lines, in file order.
    pub failures: Vec<String>,
    pub incomplete: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ReportedDiagnostic {
    pub path: PathBuf,
    pub range: (u32, u32),
    /// The printed line.
    pub line: String,
    /// Counts as a compilation error (exit code).
    pub fails: bool,
    pub factory: String,
}

/// The lint result of one file in one task group.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileLint {
    /// In the engine's order (before the group's sort).
    pub issues: Vec<CachedIssue>,
    /// Why the file was linted without type resolution in a type-resolution group.
    pub skipped: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CachedIssue {
    rule: String,
    rule_set: String,
    element: u32,
    start: u32,
    end: u32,
    message: String,
    edits: Vec<(u32, u32, String)>,
    correctable: bool,
    path: String,
    line: u32,
    column: u32,
    end_line: u32,
    end_column: u32,
    severity: u8,
    auto_corrected: bool,
}

impl CachedIssue {
    pub fn new(i: &ktrs_lint::Issue) -> CachedIssue {
        let f = &i.finding;
        CachedIssue {
            rule: f.rule.to_owned(),
            rule_set: f.rule_set.to_owned(),
            element: f.element.0,
            start: f.start,
            end: f.end,
            message: f.message.clone(),
            edits: f.edits.iter().map(|e| (e.start, e.end, e.replacement.clone())).collect(),
            correctable: f.correctable,
            path: i.path.clone(),
            line: i.line,
            column: i.column,
            end_line: i.end_line,
            end_column: i.end_column,
            severity: match i.severity {
                ktrs_lint::Severity::Error => 0,
                ktrs_lint::Severity::Warning => 1,
                ktrs_lint::Severity::Info => 2,
            },
            auto_corrected: i.auto_corrected,
        }
    }

    pub fn issue(&self, names: &mut Interner) -> Result<ktrs_lint::Issue, String> {
        let severity = match self.severity {
            0 => ktrs_lint::Severity::Error,
            1 => ktrs_lint::Severity::Warning,
            2 => ktrs_lint::Severity::Info,
            s => return Err(format!("invalid cached severity {s}")),
        };
        Ok(ktrs_lint::Issue {
            finding: ktrs_lint::rule::Finding {
                rule: names.intern(&self.rule),
                rule_set: names.intern(&self.rule_set),
                element: ktrs_syntax::NodeId(self.element),
                start: self.start,
                end: self.end,
                message: self.message.clone(),
                edits: self.edits.iter().map(|(start, end, r)| ktrs_lint::rule::Edit { start: *start, end: *end, replacement: r.clone() }).collect(),
                correctable: self.correctable,
            },
            path: self.path.clone(),
            line: self.line,
            column: self.column,
            end_line: self.end_line,
            end_column: self.end_column,
            severity,
            auto_corrected: self.auto_corrected,
        })
    }
}

/// `&'static str` names of cached issues (rule ids are static strings in `Finding`).
#[derive(Default)]
pub struct Interner(FxHashMap<String, &'static str>);

impl Interner {
    pub fn intern(&mut self, s: &str) -> &'static str {
        if let Some(x) = self.0.get(s) {
            return x;
        }
        let x: &'static str = Box::leak(s.to_owned().into_boxed_str());
        self.0.insert(s.to_owned(), x);
        x
    }
}

#[derive(Serialize, Deserialize, Default)]
struct TypesFile {
    sessions: Vec<(String, String, SessionReport)>,
}

#[derive(Serialize, Deserialize, Default)]
struct FilesFile {
    files: Vec<(PathBuf, String, String, String)>,
}

#[derive(Serialize, Deserialize, Default)]
struct LintFile {
    files: Vec<(String, FileLint)>,
}

/// The cache directory's contents.
pub struct Store {
    dir: PathBuf,
    /// By session name: (fingerprint, report).
    pub sessions: FxHashMap<String, (Key, SessionReport)>,
    /// By lint key.
    pub lint: FxHashMap<Key, FileLint>,
    /// By path: (metadata key, content key), see [`content_keys`].
    pub files: FxHashMap<PathBuf, (Key, Key, Key)>,
}

fn hex(k: Key) -> String {
    format!("{k:032x}")
}

fn unhex(s: &str) -> Result<Key, String> {
    Key::from_str_radix(s, 16).map_err(|e| format!("invalid key `{s}`: {e}"))
}

/// Reads a cache file; `None` when it does not exist.
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes atomically (temporary file + rename), so that an interrupted run leaves the previous
/// cache file or the new one.
fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| format!("{}: {e}", path.display()))?;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

impl Store {
    /// Loads the cache of a project directory. An unreadable cache file is reported and
    /// treated as empty (the results are recomputed).
    pub fn load(project_dir: &Path) -> Store {
        let dir = project_dir.join("build/ktrs/cache");
        let mut store = Store { sessions: FxHashMap::default(), lint: FxHashMap::default(), files: FxHashMap::default(), dir };
        let types = read_json::<TypesFile>(&store.dir.join("types.json"))
            .and_then(|f| f.unwrap_or_default().sessions.into_iter().map(|(name, key, report)| Ok((name, (unhex(&key)?, report)))).collect::<Result<_, String>>());
        match types {
            Ok(s) => store.sessions = s,
            Err(e) => eprintln!("warning: ignoring the type-check cache: {e}"),
        }
        let lint = read_json::<LintFile>(&store.dir.join("lint.json"))
            .and_then(|f| f.unwrap_or_default().files.into_iter().map(|(key, lint)| Ok((unhex(&key)?, lint))).collect::<Result<_, String>>());
        match lint {
            Ok(l) => store.lint = l,
            Err(e) => eprintln!("warning: ignoring the lint cache: {e}"),
        }
        let files = read_json::<FilesFile>(&store.dir.join("files.json"))
            .and_then(|f| f.unwrap_or_default().files.into_iter().map(|(p, s, c, a)| Ok((p, (unhex(&s)?, unhex(&c)?, unhex(&a)?)))).collect::<Result<_, String>>());
        match files {
            Ok(f) => store.files = f,
            Err(e) => eprintln!("warning: ignoring the file hash cache: {e}"),
        }
        store
    }

    pub fn save_files(&self, files: &[(PathBuf, Key, Key, Key)]) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let file = FilesFile { files: files.iter().map(|(p, s, c, a)| (p.clone(), hex(*s), hex(*c), hex(*a))).collect() };
        write_json(&self.dir.join("files.json"), &file)
    }

    pub fn save_types(&self, sessions: Vec<(String, Key, SessionReport)>) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let file = TypesFile { sessions: sessions.into_iter().map(|(n, k, r)| (n, hex(k), r)).collect() };
        write_json(&self.dir.join("types.json"), &file)
    }

    pub fn save_lint(&self, files: Vec<(Key, FileLint)>) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let file = LintFile { files: files.into_iter().map(|(k, l)| (hex(k), l)).collect() };
        write_json(&self.dir.join("lint.json"), &file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ktrs-cache-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("temp dir");
        d
    }

    #[test]
    fn content_keys_follow_contents_and_reuse_only_settled_files() {
        let d = temp_dir("contents");
        let f = d.join("a.kt");
        std::fs::write(&f, "fun a() = 1").expect("write");
        let first = content_keys(&[f.as_path()], &FxHashMap::default()).expect("hash");
        assert_eq!(first.read, 1);
        // Just written: not settled, so not reusable.
        assert!(first.known.is_empty());
        std::fs::write(&f, "fun a() = 2").expect("write");
        let second = content_keys(&[f.as_path()], &FxHashMap::default()).expect("hash");
        assert_ne!(first.keys[&f], second.keys[&f]);
        // A known entry is reused while the metadata matches, and ignored once it differs.
        let stat = KeyHasher::new("unused").finish();
        let known: FxHashMap<PathBuf, (Key, Key, Key)> = [(f.clone(), (stat, 42, 43))].into_iter().collect();
        let third = content_keys(&[f.as_path()], &known).expect("hash");
        assert_eq!(third.keys[&f], second.keys[&f]);
        assert_eq!(third.read, 1);
        let missing = d.join("missing.kt");
        assert!(content_keys(&[missing.as_path()], &FxHashMap::default()).is_err());
        std::fs::remove_dir_all(&d).expect("cleanup");
    }

    #[test]
    fn abi_text_keeps_declarations_and_drops_bodies_that_cannot_change_them() {
        let abi = |t: &str| abi_text(Path::new("a.kt"), t);
        // Bodies of explicitly typed or Unit functions, typed property initializers, init blocks.
        assert_eq!(abi("fun f(): Int { return 1 }"), abi("fun f(): Int { return 2 }"));
        assert_eq!(abi("fun f() { println(1) }"), abi("fun f() { println(2) }"));
        assert_eq!(abi("val x: Int = 1"), abi("val x: Int = 2"));
        assert_eq!(abi("class C { init { a() } }"), abi("class C { init { b() } }"));
        assert_eq!(abi("val x: Int get() = 1"), abi("val x: Int get() = 2"));
        // Everything that other compilations can observe stays.
        assert_ne!(abi("fun f() = 1"), abi("fun f() = \"\""));
        assert_ne!(abi("val x = 1"), abi("val x = 2L"));
        assert_ne!(abi("val String.x get() = 1"), abi("val String.x get() = 2L"));
        assert_ne!(abi("const val x: Int = 1"), abi("const val x: Int = 2"));
        assert_ne!(abi("inline fun f(): Int { return 1 }"), abi("inline fun f(): Int { return 2 }"));
        assert_ne!(abi("fun f(x: Any?): Boolean { contract { returns(true) implies (x != null) }; return x != null }"),
            abi("fun f(x: Any?): Boolean { contract { returns(false) implies (x != null) }; return x != null }"));
        assert_ne!(abi("fun f(): Int { return 1 }"), abi("fun f(): Long { return 1 }"));
        // Java sources are kept whole.
        assert_ne!(abi_text(Path::new("A.java"), "class A { int f() { return 1; } }"), abi_text(Path::new("A.java"), "class A { int f() { return 2; } }"));
    }

    #[test]
    fn stat_keys_change_with_directory_contents() {
        let d = temp_dir("stat");
        let missing = stat_key(&d.join("missing.jar")).expect("stat");
        let empty = stat_key(&d).expect("stat");
        std::fs::write(d.join("A.class"), [0u8; 4]).expect("write");
        let one = stat_key(&d).expect("stat");
        assert_ne!(empty, one);
        assert_ne!(missing, empty);
        std::fs::remove_dir_all(&d).expect("cleanup");
    }

    #[test]
    fn store_round_trip() {
        let d = temp_dir("store");
        let store = Store::load(&d);
        assert!(store.sessions.is_empty() && store.lint.is_empty() && store.files.is_empty());
        let report = SessionReport {
            diagnostics: vec![ReportedDiagnostic { path: d.join("a.kt"), range: (1, 2), line: "w: x".into(), fails: false, factory: "X".into() }],
            skipped: 3,
            failures: vec!["e: y".into()],
            incomplete: false,
        };
        store.save_types(vec![(":a:compileKotlin".into(), u128::MAX, report)]).expect("save");
        let issue = ktrs_lint::Issue {
            finding: ktrs_lint::rule::Finding {
                rule: "R",
                rule_set: "style",
                element: ktrs_syntax::NodeId(7),
                start: 1,
                end: 2,
                message: "m".into(),
                edits: vec![ktrs_lint::rule::Edit { start: 1, end: 2, replacement: "z".into() }],
                correctable: true,
            },
            path: "a.kt".into(),
            line: 1,
            column: 2,
            end_line: 1,
            end_column: 3,
            severity: ktrs_lint::Severity::Warning,
            auto_corrected: true,
        };
        store.save_lint(vec![(5, FileLint { issues: vec![CachedIssue::new(&issue)], skipped: Some("why".into()) })]).expect("save");
        store.save_files(&[(d.join("a.kt"), 1, 2, 3)]).expect("save");
        let loaded = Store::load(&d);
        let (key, report) = &loaded.sessions[":a:compileKotlin"];
        assert_eq!(*key, u128::MAX);
        assert_eq!((report.skipped, report.diagnostics[0].range, report.failures.len()), (3, (1, 2), 1));
        let lint = &loaded.lint[&5];
        let back = lint.issues[0].issue(&mut Interner::default()).expect("issue");
        assert_eq!(format!("{back:?}"), format!("{issue:?}"));
        assert_eq!(loaded.files[&d.join("a.kt")], (1, 2, 3));
        std::fs::remove_dir_all(&d).expect("cleanup");
    }
}
