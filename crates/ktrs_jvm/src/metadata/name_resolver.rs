//! Port of core/metadata.jvm/src/org/jetbrains/kotlin/metadata/jvm/deserialization/JvmNameResolverBase.kt,
//! JvmNameResolver.kt and core/metadata/src/org/jetbrains/kotlin/metadata/deserialization/NameResolverImpl.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; record ranges are resolved by
//! binary search instead of being expanded into a list; out-of-range indices are errors.

use std::borrow::Cow;

use super::proto::{
    QualifiedNameKind, QualifiedNameTable, StringTable, StringTableOperation, StringTableRecord,
    StringTableTypes,
};
use crate::error::{Error, Result};

/// Resolves the integer string / name / class-name ids used throughout the metadata protos.
pub trait NameResolver {
    fn string(&self, index: i32) -> Result<Cow<'_, str>>;

    /// A class id string: `/`-separated package, `.`-separated relative class name
    /// (`kotlin/collections/Map.Entry`).
    fn qualified_class_name(&self, index: i32) -> Result<Cow<'_, str>>;

    fn is_local_class_name(&self, index: i32) -> Result<bool>;
}

/// Short names of `kotlin.*` classes indexed by `Record.predefined_index`.
/// Spelled with a joined "kotlin" in the original to survive shading; irrelevant here.
pub const PREDEFINED_STRINGS: [&str; 44] = [
    "kotlin/Any",
    "kotlin/Nothing",
    "kotlin/Unit",
    "kotlin/Throwable",
    "kotlin/Number",
    "kotlin/Byte",
    "kotlin/Double",
    "kotlin/Float",
    "kotlin/Int",
    "kotlin/Long",
    "kotlin/Short",
    "kotlin/Boolean",
    "kotlin/Char",
    "kotlin/CharSequence",
    "kotlin/String",
    "kotlin/Comparable",
    "kotlin/Enum",
    "kotlin/Array",
    "kotlin/ByteArray",
    "kotlin/DoubleArray",
    "kotlin/FloatArray",
    "kotlin/IntArray",
    "kotlin/LongArray",
    "kotlin/ShortArray",
    "kotlin/BooleanArray",
    "kotlin/CharArray",
    "kotlin/Cloneable",
    "kotlin/Annotation",
    "kotlin/collections/Iterable",
    "kotlin/collections/MutableIterable",
    "kotlin/collections/Collection",
    "kotlin/collections/MutableCollection",
    "kotlin/collections/List",
    "kotlin/collections/MutableList",
    "kotlin/collections/Set",
    "kotlin/collections/MutableSet",
    "kotlin/collections/Map",
    "kotlin/collections/MutableMap",
    "kotlin/collections/Map.Entry",
    "kotlin/collections/MutableMap.MutableEntry",
    "kotlin/collections/Iterator",
    "kotlin/collections/MutableIterator",
    "kotlin/collections/ListIterator",
    "kotlin/collections/MutableListIterator",
];

fn index_error(what: &str, index: i32) -> Error {
    Error::MalformedMetadata(format!("{what} index {index} out of range"))
}

/// Name resolver of JVM class metadata: `d2` strings plus the `StringTableTypes` prefix of `d1`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JvmNameResolver {
    pub strings: Vec<String>,
    pub types: StringTableTypes,
    /// Exclusive end index of each record after range expansion.
    record_ends: Vec<u64>,
    /// Sorted, deduplicated `types.local_name`.
    local_names: Vec<i32>,
}

impl JvmNameResolver {
    pub fn new(types: StringTableTypes, strings: Vec<String>) -> JvmNameResolver {
        let mut end = 0u64;
        let record_ends = types
            .record
            .iter()
            .map(|r| {
                // `repeat(range)` does nothing for range <= 0.
                end += r.range().max(0) as u64;
                end
            })
            .collect();
        let mut local_names = types.local_name.clone();
        local_names.sort_unstable();
        local_names.dedup();
        JvmNameResolver {
            strings,
            types,
            record_ends,
            local_names,
        }
    }

    fn record(&self, index: i32) -> Result<&StringTableRecord> {
        let i = u64::try_from(index).map_err(|_| index_error("string", index))?;
        let r = self.record_ends.partition_point(|&end| end <= i);
        self.types
            .record
            .get(r)
            .ok_or_else(|| index_error("string record", index))
    }
}

impl NameResolver for JvmNameResolver {
    fn string(&self, index: i32) -> Result<Cow<'_, str>> {
        let record = self.record(index)?;
        let mut string: Cow<'_, str> = if let Some(s) = &record.string {
            Cow::Borrowed(s)
        } else if let Some(p) = record
            .predefined_index
            .and_then(|p| usize::try_from(p).ok())
            .and_then(|p| PREDEFINED_STRINGS.get(p))
        {
            Cow::Borrowed(p)
        } else {
            Cow::Borrowed(
                self.strings
                    .get(index as usize)
                    .ok_or_else(|| index_error("d2 string", index))?,
            )
        };

        if record.substring_index.len() >= 2 {
            let (begin, end) = (record.substring_index[0], record.substring_index[1]);
            if 0 <= begin && begin <= end && (end as usize) <= utf16_len(&string) {
                string = Cow::Owned(utf16_substring(&string, begin as usize, end as usize)?);
            }
        }

        if record.replace_char.len() >= 2 {
            let from = java_char(record.replace_char[0])?;
            let to = java_char(record.replace_char[1])?;
            if string.contains(from) {
                string = Cow::Owned(string.replace(from, to.encode_utf8(&mut [0; 4])));
            }
        }

        match record.operation() {
            StringTableOperation::None => {}
            StringTableOperation::InternalToClassId => {
                if string.contains('$') {
                    string = Cow::Owned(string.replace('$', "."));
                }
            }
            StringTableOperation::DescToClassId => {
                if utf16_len(&string) >= 2 {
                    let len = utf16_len(&string);
                    string = Cow::Owned(utf16_substring(&string, 1, len - 1)?);
                }
                if string.contains('$') {
                    string = Cow::Owned(string.replace('$', "."));
                }
            }
        }
        Ok(string)
    }

    fn qualified_class_name(&self, index: i32) -> Result<Cow<'_, str>> {
        self.string(index)
    }

    fn is_local_class_name(&self, index: i32) -> Result<bool> {
        Ok(self.local_names.binary_search(&index).is_ok())
    }
}

/// `toChar()` of a code point: truncation to a UTF-16 unit. Surrogates cannot be represented.
fn java_char(code: i32) -> Result<char> {
    char::from_u32(code as u32 & 0xFFFF)
        .ok_or_else(|| Error::MalformedMetadata(format!("replace_char {code} is a surrogate")))
}

fn utf16_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.encode_utf16().count()
    }
}

/// `String.substring(begin, end)` in UTF-16 units.
fn utf16_substring(s: &str, begin: usize, end: usize) -> Result<String> {
    if s.is_ascii() {
        return Ok(s[begin..end].to_string());
    }
    let units: Vec<u16> = s.encode_utf16().collect();
    String::from_utf16(&units[begin..end]).map_err(|_| {
        Error::MalformedMetadata(format!(
            "substring [{begin}, {end}) splits a surrogate pair in {s:?}"
        ))
    })
}

/// Name resolver over `StringTable` + `QualifiedNameTable` (built-ins, `.kotlin_module`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NameResolverImpl {
    pub strings: StringTable,
    pub qualified_names: QualifiedNameTable,
}

struct Traversed<'a> {
    package: Vec<&'a str>,
    relative: Vec<&'a str>,
    local: bool,
}

impl NameResolverImpl {
    pub fn new(strings: StringTable, qualified_names: QualifiedNameTable) -> NameResolverImpl {
        NameResolverImpl {
            strings,
            qualified_names,
        }
    }

    fn get_string(&self, index: i32) -> Result<&str> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.strings.string.get(i))
            .map(String::as_str)
            .ok_or_else(|| index_error("string table", index))
    }

    fn traverse(&self, start: i32) -> Result<Traversed<'_>> {
        let mut t = Traversed {
            package: Vec::new(),
            relative: Vec::new(),
            local: false,
        };
        let mut index = start;
        let mut steps = 0usize;
        while index != -1 {
            steps += 1;
            if steps > self.qualified_names.qualified_name.len() {
                return Err(Error::MalformedMetadata(format!(
                    "cycle in qualified name table at {start}"
                )));
            }
            let proto = usize::try_from(index)
                .ok()
                .and_then(|i| self.qualified_names.qualified_name.get(i))
                .ok_or_else(|| index_error("qualified name", index))?;
            let short_name = self.get_string(proto.short_name)?;
            match proto.kind() {
                QualifiedNameKind::Class => t.relative.push(short_name),
                QualifiedNameKind::Package => t.package.push(short_name),
                QualifiedNameKind::Local => {
                    t.relative.push(short_name);
                    t.local = true;
                }
            }
            index = proto.parent_qualified_name();
        }
        t.package.reverse();
        t.relative.reverse();
        Ok(t)
    }

    /// Dot-separated package of a qualified name.
    pub fn package_fq_name(&self, index: i32) -> Result<String> {
        Ok(self.traverse(index)?.package.join("."))
    }
}

impl NameResolver for NameResolverImpl {
    fn string(&self, index: i32) -> Result<Cow<'_, str>> {
        self.get_string(index).map(Cow::Borrowed)
    }

    fn qualified_class_name(&self, index: i32) -> Result<Cow<'_, str>> {
        let t = self.traverse(index)?;
        let class_name = t.relative.join(".");
        Ok(Cow::Owned(if t.package.is_empty() {
            class_name
        } else {
            format!("{}/{}", t.package.join("/"), class_name)
        }))
    }

    fn is_local_class_name(&self, index: i32) -> Result<bool> {
        Ok(self.traverse(index)?.local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::proto::QualifiedName;

    fn record(f: impl FnOnce(&mut StringTableRecord)) -> StringTableRecord {
        let mut r = StringTableRecord::default();
        f(&mut r);
        r
    }

    #[test]
    fn jvm_records() {
        let types = StringTableTypes {
            record: vec![
                record(|r| r.range = Some(2)),
                record(|r| r.predefined_index = Some(38)),
                record(|r| r.operation = Some(StringTableOperation::InternalToClassId)),
                record(|r| r.operation = Some(StringTableOperation::DescToClassId)),
                record(|r| {
                    r.substring_index = vec![1, 4];
                    r.replace_char = vec!['b' as i32, 'X' as i32];
                }),
                record(|r| r.string = Some("explicit".into())),
                record(|r| r.predefined_index = Some(1000)),
            ],
            local_name: vec![1],
        };
        let strings = [
            "a",
            "b",
            "",
            "java/util/Map$Entry",
            "Ljava/util/Map$Entry;",
            "abcbd",
            "ignored",
            "fallback",
        ];
        let nr = JvmNameResolver::new(types, strings.iter().map(|s| s.to_string()).collect());
        assert_eq!(nr.string(0).unwrap(), "a");
        assert_eq!(nr.string(1).unwrap(), "b");
        assert_eq!(nr.string(2).unwrap(), "kotlin/collections/Map.Entry");
        assert_eq!(nr.string(3).unwrap(), "java/util/Map.Entry");
        assert_eq!(nr.string(4).unwrap(), "java/util/Map.Entry");
        assert_eq!(nr.string(5).unwrap(), "XcX");
        assert_eq!(nr.string(6).unwrap(), "explicit");
        assert_eq!(nr.string(7).unwrap(), "fallback");
        assert!(nr.string(8).is_err());
        assert!(nr.string(-1).is_err());
        assert!(nr.is_local_class_name(1).unwrap());
        assert!(!nr.is_local_class_name(0).unwrap());
    }

    #[test]
    fn qualified_names() {
        let strings = StringTable {
            string: vec![
                "kotlin".into(),
                "collections".into(),
                "Map".into(),
                "Entry".into(),
            ],
        };
        let q = |parent: i32, short: i32, kind: QualifiedNameKind| QualifiedName {
            parent_qualified_name: Some(parent),
            short_name: short,
            kind: Some(kind),
        };
        let table = QualifiedNameTable {
            qualified_name: vec![
                q(-1, 0, QualifiedNameKind::Package),
                q(0, 1, QualifiedNameKind::Package),
                q(1, 2, QualifiedNameKind::Class),
                q(2, 3, QualifiedNameKind::Class),
                q(5, 3, QualifiedNameKind::Class),
                q(4, 3, QualifiedNameKind::Class),
            ],
        };
        let nr = NameResolverImpl::new(strings, table);
        assert_eq!(
            nr.qualified_class_name(3).unwrap(),
            "kotlin/collections/Map.Entry"
        );
        assert_eq!(nr.package_fq_name(3).unwrap(), "kotlin.collections");
        assert!(!nr.is_local_class_name(3).unwrap());
        assert!(nr.qualified_class_name(4).is_err()); // cycle
    }
}
