//! Constant pool (JVMS 4.4) with lazy, zero-copy modified UTF-8 decoding.

use std::borrow::Cow;

use super::reader::Reader;
use crate::error::Result;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CpEntry<'a> {
    /// Index 0 and the second slot of Long/Double.
    Unusable,
    /// Raw modified UTF-8 bytes; see [`ConstantPool::utf8`].
    Utf8(&'a [u8]),
    Integer(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    Class {
        name: u16,
    },
    String {
        utf8: u16,
    },
    FieldRef {
        class: u16,
        name_and_type: u16,
    },
    MethodRef {
        class: u16,
        name_and_type: u16,
    },
    InterfaceMethodRef {
        class: u16,
        name_and_type: u16,
    },
    NameAndType {
        name: u16,
        descriptor: u16,
    },
    MethodHandle {
        kind: u8,
        reference: u16,
    },
    MethodType {
        descriptor: u16,
    },
    Dynamic {
        bootstrap_method: u16,
        name_and_type: u16,
    },
    InvokeDynamic {
        bootstrap_method: u16,
        name_and_type: u16,
    },
    Module {
        name: u16,
    },
    Package {
        name: u16,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConstantPool<'a> {
    entries: Vec<CpEntry<'a>>,
}

/// A loadable constant as used by `ConstantValue` and annotation element values.
#[derive(Clone, Debug, PartialEq)]
pub enum Constant<'a> {
    Integer(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    String(Cow<'a, str>),
}

impl<'a> ConstantPool<'a> {
    pub(crate) fn parse(r: &mut Reader<'a>) -> Result<ConstantPool<'a>> {
        let count = r.u2()? as usize;
        let mut entries = Vec::with_capacity(count.max(1));
        entries.push(CpEntry::Unusable);
        while entries.len() < count {
            let tag = r.u1()?;
            let entry = match tag {
                1 => {
                    let len = r.u2()? as usize;
                    CpEntry::Utf8(r.bytes(len)?)
                }
                3 => CpEntry::Integer(r.u4()? as i32),
                4 => CpEntry::Float(f32::from_bits(r.u4()?)),
                5 => CpEntry::Long(r.u8()? as i64),
                6 => CpEntry::Double(f64::from_bits(r.u8()?)),
                7 => CpEntry::Class { name: r.u2()? },
                8 => CpEntry::String { utf8: r.u2()? },
                9 => CpEntry::FieldRef {
                    class: r.u2()?,
                    name_and_type: r.u2()?,
                },
                10 => CpEntry::MethodRef {
                    class: r.u2()?,
                    name_and_type: r.u2()?,
                },
                11 => CpEntry::InterfaceMethodRef {
                    class: r.u2()?,
                    name_and_type: r.u2()?,
                },
                12 => CpEntry::NameAndType {
                    name: r.u2()?,
                    descriptor: r.u2()?,
                },
                15 => CpEntry::MethodHandle {
                    kind: r.u1()?,
                    reference: r.u2()?,
                },
                16 => CpEntry::MethodType {
                    descriptor: r.u2()?,
                },
                17 => CpEntry::Dynamic {
                    bootstrap_method: r.u2()?,
                    name_and_type: r.u2()?,
                },
                18 => CpEntry::InvokeDynamic {
                    bootstrap_method: r.u2()?,
                    name_and_type: r.u2()?,
                },
                19 => CpEntry::Module { name: r.u2()? },
                20 => CpEntry::Package { name: r.u2()? },
                _ => return Err(r.error(format!("unknown constant pool tag {tag}"))),
            };
            let wide = matches!(entry, CpEntry::Long(_) | CpEntry::Double(_));
            entries.push(entry);
            if wide {
                entries.push(CpEntry::Unusable);
            }
        }
        if entries.len() > count.max(1) {
            return Err(r.error("Long/Double occupies the last constant pool slot"));
        }
        Ok(ConstantPool { entries })
    }

    pub(crate) fn empty() -> ConstantPool<'a> {
        ConstantPool {
            entries: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.len() <= 1
    }

    pub fn get(&self, index: u16) -> Result<CpEntry<'a>> {
        self.entries
            .get(index as usize)
            .copied()
            .filter(|e| !matches!(e, CpEntry::Unusable))
            .ok_or_else(|| cp_error(index, "invalid constant pool index"))
    }

    pub fn entries(&self) -> &[CpEntry<'a>] {
        &self.entries
    }

    /// Decodes a `CONSTANT_Utf8`. Borrowed whenever the bytes are also valid standard UTF-8
    /// (true for everything but NUL and supplementary characters).
    pub fn utf8(&self, index: u16) -> Result<Cow<'a, str>> {
        match self.get(index)? {
            CpEntry::Utf8(bytes) => decode_modified_utf8(bytes)
                .ok_or_else(|| cp_error(index, "malformed modified UTF-8")),
            other => Err(cp_error(index, &format!("expected Utf8, found {other:?}"))),
        }
    }

    /// `0` means absent; any other index must be a valid Utf8.
    pub fn opt_utf8(&self, index: u16) -> Result<Option<Cow<'a, str>>> {
        if index == 0 {
            Ok(None)
        } else {
            self.utf8(index).map(Some)
        }
    }

    /// Name of a `CONSTANT_Module`.
    pub fn module_name(&self, index: u16) -> Result<Cow<'a, str>> {
        match self.get(index)? {
            CpEntry::Module { name } => self.utf8(name),
            other => Err(cp_error(
                index,
                &format!("expected Module, found {other:?}"),
            )),
        }
    }

    /// Internal-form name of a `CONSTANT_Package` (`java/lang`).
    pub fn package_name(&self, index: u16) -> Result<Cow<'a, str>> {
        match self.get(index)? {
            CpEntry::Package { name } => self.utf8(name),
            other => Err(cp_error(
                index,
                &format!("expected Package, found {other:?}"),
            )),
        }
    }

    /// Name of a `CONSTANT_Class` (internal name or array descriptor).
    pub fn class_name(&self, index: u16) -> Result<Cow<'a, str>> {
        match self.get(index)? {
            CpEntry::Class { name } => self.utf8(name),
            other => Err(cp_error(index, &format!("expected Class, found {other:?}"))),
        }
    }

    pub fn opt_class_name(&self, index: u16) -> Result<Option<Cow<'a, str>>> {
        if index == 0 {
            Ok(None)
        } else {
            self.class_name(index).map(Some)
        }
    }

    pub fn name_and_type(&self, index: u16) -> Result<(Cow<'a, str>, Cow<'a, str>)> {
        match self.get(index)? {
            CpEntry::NameAndType { name, descriptor } => {
                Ok((self.utf8(name)?, self.utf8(descriptor)?))
            }
            other => Err(cp_error(
                index,
                &format!("expected NameAndType, found {other:?}"),
            )),
        }
    }

    pub fn integer(&self, index: u16) -> Result<i32> {
        match self.get(index)? {
            CpEntry::Integer(v) => Ok(v),
            other => Err(cp_error(
                index,
                &format!("expected Integer, found {other:?}"),
            )),
        }
    }

    /// A field `ConstantValue` target (Integer/Float/Long/Double/String).
    pub fn constant(&self, index: u16) -> Result<Constant<'a>> {
        Ok(match self.get(index)? {
            CpEntry::Integer(v) => Constant::Integer(v),
            CpEntry::Float(v) => Constant::Float(v),
            CpEntry::Long(v) => Constant::Long(v),
            CpEntry::Double(v) => Constant::Double(v),
            CpEntry::String { utf8 } => Constant::String(self.utf8(utf8)?),
            other => {
                return Err(cp_error(
                    index,
                    &format!("expected a loadable constant, found {other:?}"),
                ))
            }
        })
    }
}

fn cp_error(index: u16, reason: &str) -> crate::Error {
    crate::Error::MalformedClass {
        offset: 0,
        reason: format!("constant pool #{index}: {reason}"),
    }
}

/// Decodes JVM modified UTF-8 (JVMS 4.4.7).
///
/// Supplementary characters arrive as surrogate pairs and are combined. A lone surrogate (legal in
/// a Java `String`, unrepresentable in Rust `str`) becomes U+FFFD; this is the only lossy case.
/// Returns `None` for byte sequences that are not modified UTF-8 at all.
pub fn decode_modified_utf8(bytes: &[u8]) -> Option<Cow<'_, str>> {
    if let Ok(s) = std::str::from_utf8(bytes) {
        // Standard UTF-8 that is also modified UTF-8: no raw NUL, no 4-byte forms.
        if !bytes.iter().any(|&b| b == 0 || b >= 0xF0) {
            return Some(Cow::Borrowed(s));
        }
    }
    let units = decode_modified_utf8_units(bytes)?;
    Some(Cow::Owned(
        char::decode_utf16(units)
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect(),
    ))
}

/// Decodes modified UTF-8 into UTF-16 code units, exactly as `DataInputStream.readUTF` does.
pub fn decode_modified_utf8_units(bytes: &[u8]) -> Option<Vec<u16>> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b >> 4 {
            0..=7 => {
                if b == 0 {
                    return None;
                }
                out.push(b as u16);
                i += 1;
            }
            12 | 13 => {
                let b2 = *bytes.get(i + 1)?;
                if b2 & 0xC0 != 0x80 {
                    return None;
                }
                out.push((((b & 0x1F) as u16) << 6) | (b2 & 0x3F) as u16);
                i += 2;
            }
            14 => {
                let b2 = *bytes.get(i + 1)?;
                let b3 = *bytes.get(i + 2)?;
                if b2 & 0xC0 != 0x80 || b3 & 0xC0 != 0x80 {
                    return None;
                }
                out.push(
                    (((b & 0x0F) as u16) << 12) | (((b2 & 0x3F) as u16) << 6) | (b3 & 0x3F) as u16,
                );
                i += 3;
            }
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modified_utf8() {
        assert!(matches!(
            decode_modified_utf8(b"java/lang/Object"),
            Some(Cow::Borrowed("java/lang/Object"))
        ));
        // NUL as C0 80
        assert_eq!(
            decode_modified_utf8(&[0x61, 0xC0, 0x80, 0x62]).unwrap(),
            "a\0b"
        );
        // U+1F600 as surrogate pair ED A0 BD ED B8 80
        assert_eq!(
            decode_modified_utf8(&[0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]).unwrap(),
            "\u{1F600}"
        );
        // lone surrogate
        assert_eq!(
            decode_modified_utf8(&[0xED, 0xA0, 0xBD]).unwrap(),
            "\u{FFFD}"
        );
        assert_eq!(decode_modified_utf8(&[0xC3, 0xA9]).unwrap(), "é");
        // ￿ (8-to-7 metadata marker) is EF BF BF
        assert_eq!(
            decode_modified_utf8_units(&[0xEF, 0xBF, 0xBF]).unwrap(),
            [0xFFFF]
        );
        assert!(decode_modified_utf8(&[0]).is_none());
        assert!(decode_modified_utf8(&[0xF0, 0x9F, 0x98, 0x80]).is_none());
        assert!(decode_modified_utf8(&[0xC3]).is_none());
    }
}
