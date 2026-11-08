//! Names, fully qualified names and class ids (`org.jetbrains.kotlin.name`).
//!
//! All are interned `u32` handles: comparisons and hashing are integer operations.

use std::fmt;
use std::sync::{LazyLock, OnceLock};

use crate::intern::Interner;

static NAMES: LazyLock<Interner<Box<str>>> = LazyLock::new(|| {
    let i = Interner::new();
    // Pre-intern so that well-known names get fixed ids (see `known` module).
    for s in known::ALL {
        i.intern_with(*s, |s: &str| s.into());
    }
    i
});

/// An interned id stored as `id + 1`, so that `Option` of a handle needs no extra space.
/// Order and hash are those of the plain id.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct IdNz(std::num::NonZeroU32);

impl IdNz {
    #[inline]
    pub(crate) const fn new(id: u32) -> IdNz {
        match std::num::NonZeroU32::new(id.wrapping_add(1)) {
            Some(n) => IdNz(n),
            None => panic!("interned id overflow"),
        }
    }
    #[inline]
    pub(crate) const fn get(self) -> u32 {
        self.0.get() - 1
    }
}

impl std::hash::Hash for IdNz {
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.get().hash(state)
    }
}

/// An identifier or special name (`<init>`, `<anonymous>`, ...).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name(IdNz);

impl Name {
    #[inline]
    pub fn new(s: &str) -> Name {
        Name(IdNz::new(NAMES.intern_with(s, |s: &str| s.into())))
    }
    /// `Name.identifier`: strips surrounding backticks of an escaped identifier.
    #[inline]
    pub fn identifier(s: &str) -> Name {
        let s = s.strip_prefix('`').and_then(|s| s.strip_suffix('`')).unwrap_or(s);
        Name::new(s)
    }
    #[inline]
    pub fn as_str(self) -> &'static str {
        NAMES.get(self.0.get())
    }
    #[inline]
    pub fn is_special(self) -> bool {
        self.as_str().starts_with('<')
    }
    #[inline]
    pub const fn raw(self) -> u32 {
        self.0.get()
    }
    #[inline]
    pub const fn from_raw(raw: u32) -> Name {
        Name(IdNz::new(raw))
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Well-known names with compile-time ids.
/// `ClassId::from_string(literal)`, parsed and interned once per call site.
#[macro_export]
macro_rules! class_id {
    ($s:literal) => {{
        static ID: ::std::sync::OnceLock<$crate::name::ClassId> = ::std::sync::OnceLock::new();
        *ID.get_or_init(|| $crate::name::ClassId::from_string($s))
    }};
}

pub mod known {
    use super::Name;

    macro_rules! known_names {
        ($($ident:ident = $text:literal,)*) => {
            pub const ALL: &[&str] = &[$($text,)*];
            known_names!(@consts 0u32; $($ident,)*);
        };
        (@consts $n:expr; $ident:ident, $($rest:ident,)*) => {
            pub const $ident: Name = Name::from_raw($n);
            known_names!(@consts $n + 1u32; $($rest,)*);
        };
        (@consts $n:expr;) => {};
    }

    known_names! {
        EMPTY = "",
        INIT = "<init>",
        ANONYMOUS = "<anonymous>",
        NO_NAME_PROVIDED = "<no name provided>",
        THIS = "<this>",
        ITERATOR_VAR = "<iterator>",
        UNARY = "<unary>",
        UNARY_RESULT = "<unary-result>",
        DESTRUCT = "<destruct>",
        ELVIS_LHS = "<elvis>",
        LOCAL = "<local>",
        UNDERSCORE_FOR_UNUSED_VAR = "<unused var>",
        SAFE_IDENTIFIER_FOR_NO_NAME = "no_name_in_PSI_3d19d79d_1ba9_4cd0_b7f5_b46aa3cd5d40",
        ROOT_PACKAGE = "<root package>",
        DEFAULT_NAME_FOR_COMPANION_OBJECT = "Companion",
        KOTLIN = "kotlin",
        COLLECTIONS = "collections",
        IT = "it",
        FIELD = "field",
        VALUE = "value",
        INVOKE = "invoke",
        ITERATOR = "iterator",
        NEXT = "next",
        HAS_NEXT = "hasNext",
        GET = "get",
        SET = "set",
        CONTAINS = "contains",
        EQUALS = "equals",
        HASH_CODE = "hashCode",
        TO_STRING = "toString",
        COMPARE_TO = "compareTo",
        RANGE_TO = "rangeTo",
        RANGE_UNTIL = "rangeUntil",
        PLUS = "plus",
        MINUS = "minus",
        TIMES = "times",
        DIV = "div",
        REM = "rem",
        MOD = "mod",
        UNARY_PLUS = "unaryPlus",
        UNARY_MINUS = "unaryMinus",
        NOT = "not",
        INC = "inc",
        DEC = "dec",
        PLUS_ASSIGN = "plusAssign",
        MINUS_ASSIGN = "minusAssign",
        TIMES_ASSIGN = "timesAssign",
        DIV_ASSIGN = "divAssign",
        REM_ASSIGN = "remAssign",
        AND = "and",
        OR = "or",
        GET_VALUE = "getValue",
        SET_VALUE = "setValue",
        PROVIDE_DELEGATE = "provideDelegate",
        COMPONENT1 = "component1",
        COPY = "copy",
        VALUES = "values",
        VALUE_OF = "valueOf",
        ENTRIES = "entries",
        ORDINAL = "ordinal",
        NAME = "name",
        LENGTH = "length",
        SIZE = "size",
        ANY = "Any",
        NOTHING = "Nothing",
        UNIT = "Unit",
        STRING = "String",
        CLONE = "clone",
        OF = "of",
        LAMBDA = "<lambda>",
        RECEIVER = "<receiver>",
        SUBJECT = "<when-subject>",
        SET_VALUE_PARAMETER = "<set-?>",
        ARRAY = "Array",
        ENUM = "Enum",
    }
}

// ------------------------------------------------------------------------------------ FqName

struct FqNameData {
    parent: u32,
    last: Name,
    /// The dotted text, rendered on first use (not part of the identity).
    text: OnceLock<Box<str>>,
    /// The text with `/` separators (package part of a class id), rendered on first use.
    slash_text: OnceLock<Box<str>>,
}

impl FqNameData {
    fn new(parent: u32, last: Name) -> FqNameData {
        FqNameData { parent, last, text: OnceLock::new(), slash_text: OnceLock::new() }
    }
}

impl PartialEq for FqNameData {
    fn eq(&self, other: &Self) -> bool {
        (self.parent, self.last) == (other.parent, other.last)
    }
}

impl Eq for FqNameData {}

impl std::hash::Hash for FqNameData {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (self.parent, self.last).hash(state)
    }
}

static FQ_NAMES: LazyLock<Interner<FqNameData>> = LazyLock::new(|| {
    let i = Interner::new();
    let root = i.intern(FqNameData::new(u32::MAX, known::EMPTY));
    assert_eq!(root, 0);
    i
});

/// Fully qualified name (`a.b.C`). The root (empty) name is `FqName::ROOT`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FqName(u32);

impl FqName {
    pub const ROOT: FqName = FqName(0);

    #[inline]
    pub fn child(self, name: Name) -> FqName {
        FqName(FQ_NAMES.intern(FqNameData::new(self.0, name)))
    }
    pub fn from_segments<I: IntoIterator<Item = Name>>(segments: I) -> FqName {
        segments.into_iter().fold(FqName::ROOT, |acc, n| acc.child(n))
    }
    /// Parses a dot-separated name. Empty string yields the root.
    pub fn parse(s: &str) -> FqName {
        if s.is_empty() {
            return FqName::ROOT;
        }
        s.split('.').fold(FqName::ROOT, |acc, part| acc.child(Name::new(part)))
    }
    #[inline]
    pub fn is_root(self) -> bool {
        self.0 == 0
    }
    #[inline]
    pub fn parent(self) -> Option<FqName> {
        if self.is_root() {
            None
        } else {
            Some(FqName(FQ_NAMES.get(self.0).parent))
        }
    }
    /// Last segment; panics on the root.
    #[inline]
    pub fn short_name(self) -> Name {
        assert!(!self.is_root(), "root FqName has no short name");
        FQ_NAMES.get(self.0).last
    }
    pub fn segments(self) -> Vec<Name> {
        let mut v = Vec::new();
        let mut cur = self;
        while let Some(p) = cur.parent() {
            v.push(cur.short_name());
            cur = p;
        }
        v.reverse();
        v
    }
    pub fn depth(self) -> usize {
        let mut d = 0;
        let mut cur = self;
        while let Some(p) = cur.parent() {
            d += 1;
            cur = p;
        }
        d
    }
    /// `self` starts with `prefix` (segment-wise).
    pub fn starts_with(self, prefix: FqName) -> bool {
        let mut cur = self;
        loop {
            if cur == prefix {
                return true;
            }
            match cur.parent() {
                Some(p) => cur = p,
                None => return false,
            }
        }
    }
    /// Appends all segments of `rel` to `self`.
    pub fn concat(self, rel: FqName) -> FqName {
        rel.segments().into_iter().fold(self, |acc, n| acc.child(n))
    }
    pub fn as_string(self) -> String {
        self.as_str().to_owned()
    }
    /// The dotted text (`a.b.C`; empty for the root), rendered once per name.
    pub fn as_str(self) -> &'static str {
        let d = FQ_NAMES.get(self.0);
        d.text.get_or_init(|| match self.parent() {
            None => Box::from(""),
            Some(p) if p.is_root() => Box::from(d.last.as_str()),
            Some(p) => format!("{}.{}", p.as_str(), d.last.as_str()).into_boxed_str(),
        })
    }
    /// The text with `/` separators (`a/b/C`; empty for the root), rendered once per name.
    pub fn as_slash_str(self) -> &'static str {
        let d = FQ_NAMES.get(self.0);
        d.slash_text.get_or_init(|| match self.parent() {
            None => Box::from(""),
            Some(p) if p.is_root() => Box::from(d.last.as_str()),
            Some(p) => format!("{}/{}", p.as_slash_str(), d.last.as_str()).into_boxed_str(),
        })
    }
    #[inline]
    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Debug for FqName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
impl fmt::Display for FqName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ------------------------------------------------------------------------------------ ClassId

#[derive(PartialEq, Eq, Hash, Clone, Copy, Debug)]
pub struct ClassIdData {
    pub package: FqName,
    pub relative: FqName,
    pub is_local: bool,
    /// Distinguishes local classes with the same name (`ConeClassLookupTagWithFixedSymbol`
    /// upstream: the lookup tag of a local class holds its symbol); 0 for other classes.
    pub local_disambiguator: u32,
}

static LOCAL_CLASS_COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

static CLASS_IDS: LazyLock<Interner<ClassIdData>> = LazyLock::new(Interner::new);

/// `org.jetbrains.kotlin.name.ClassId`: package + (possibly nested) relative class name.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClassId(IdNz);

impl ClassId {
    pub fn new(package: FqName, relative: FqName, is_local: bool) -> ClassId {
        debug_assert!(!relative.is_root());
        ClassId(IdNz::new(CLASS_IDS.intern(ClassIdData { package, relative, is_local, local_disambiguator: 0 })))
    }
    /// A fresh id for a local class declaration (equal ids denote the same declaration).
    pub fn new_local_unique(package: FqName, relative: FqName) -> ClassId {
        let local_disambiguator = LOCAL_CLASS_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ClassId(IdNz::new(CLASS_IDS.intern(ClassIdData { package, relative, is_local: true, local_disambiguator })))
    }
    pub fn top_level(package: FqName, name: Name) -> ClassId {
        ClassId::new(package, FqName::ROOT.child(name), false)
    }
    /// Parses the compiler's string form `a/b/C.D` (package separated by `/`). For literals in
    /// code that runs per call or per declaration, use [`class_id!`](crate::class_id) instead.
    pub fn from_string(s: &str) -> ClassId {
        Self::from_string_with_local(s, false)
    }
    pub fn from_string_with_local(s: &str, is_local: bool) -> ClassId {
        let (pkg, rel) = match s.rfind('/') {
            Some(i) => (&s[..i], &s[i + 1..]),
            None => ("", s),
        };
        let package = if pkg.is_empty() { FqName::ROOT } else { pkg.split('/').fold(FqName::ROOT, |a, p| a.child(Name::new(p))) };
        ClassId::new(package, FqName::parse(rel), is_local)
    }
    #[inline]
    pub fn data(self) -> &'static ClassIdData {
        CLASS_IDS.get(self.0.get())
    }
    #[inline]
    pub fn package(self) -> FqName {
        self.data().package
    }
    #[inline]
    pub fn relative(self) -> FqName {
        self.data().relative
    }
    #[inline]
    pub fn is_local(self) -> bool {
        self.data().is_local
    }
    #[inline]
    pub fn short_name(self) -> Name {
        self.relative().short_name()
    }
    pub fn is_nested(self) -> bool {
        self.relative().parent().is_some_and(|p| !p.is_root())
    }
    pub fn outer(self) -> Option<ClassId> {
        let d = self.data();
        let p = d.relative.parent()?;
        if p.is_root() {
            None
        } else {
            Some(ClassId(IdNz::new(CLASS_IDS.intern(ClassIdData { relative: p, ..*d }))))
        }
    }
    pub fn nested(self, name: Name) -> ClassId {
        let d = self.data();
        ClassId(IdNz::new(CLASS_IDS.intern(ClassIdData { relative: d.relative.child(name), ..*d })))
    }
    pub fn outermost(self) -> ClassId {
        let mut c = self;
        while let Some(o) = c.outer() {
            c = o;
        }
        c
    }
    pub fn as_fq_name(self) -> FqName {
        let d = self.data();
        d.package.concat(d.relative)
    }
    /// String form `a/b/C.D`.
    pub fn as_string(self) -> String {
        let d = self.data();
        if d.package.is_root() {
            d.relative.as_string()
        } else {
            format!("{}/{}", d.package.as_slash_str(), d.relative.as_str())
        }
    }
    #[inline]
    pub const fn raw(self) -> u32 {
        self.0.get()
    }
}

impl fmt::Debug for ClassId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_string())
    }
}
impl fmt::Display for ClassId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_string())
    }
}

/// `CallableId`: package, optional owning class, callable name.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CallableId {
    pub package: FqName,
    pub class: Option<ClassId>,
    pub name: Name,
}

impl CallableId {
    pub fn top_level(package: FqName, name: Name) -> Self {
        CallableId { package, class: None, name }
    }
    pub fn member(class: ClassId, name: Name) -> Self {
        CallableId { package: class.package(), class: Some(class), name }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(Name::new("<init>"), known::INIT);
        assert_eq!(Name::new("invoke"), known::INVOKE);
        assert_eq!(known::ENUM.as_str(), "Enum");
        assert_eq!(Name::identifier("`a b`").as_str(), "a b");
        let f = FqName::parse("kotlin.collections.List");
        assert_eq!(f.as_string(), "kotlin.collections.List");
        assert_eq!(f.short_name().as_str(), "List");
        assert_eq!(f.parent().unwrap(), FqName::parse("kotlin.collections"));
        let c = ClassId::from_string("kotlin/collections/Map.Entry");
        assert_eq!(c.package(), FqName::parse("kotlin.collections"));
        assert_eq!(c.short_name().as_str(), "Entry");
        assert_eq!(c.outer().unwrap(), ClassId::from_string("kotlin/collections/Map"));
        assert_eq!(c.as_string(), "kotlin/collections/Map.Entry");
        assert_eq!(c.as_fq_name(), FqName::parse("kotlin.collections.Map.Entry"));
    }
}
