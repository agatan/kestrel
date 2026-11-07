//! Memory-mapped jar/zip reader.
//!
//! Opening a jar parses only the end-of-central-directory record and the central directory into a
//! compact [`NameIndex`]; entry data is located (local header) and inflated on demand.
//!
//! Behaviour follows `java.util.zip.ZipFile` / `java.util.jar.JarFile` where they differ from a
//! naive reader:
//! - entry names are decoded as UTF-8 regardless of the language-encoding flag; a malformed name
//!   rejects the archive (`ZipException: invalid CEN header (bad entry name)`),
//! - the central directory is walked by size, not by the (possibly overflowed) entry count,
//! - data prepended before the archive (self-extracting jars) is honoured,
//! - duplicate names: the last central directory record wins,
//! - CRCs are not verified (as with `ZipFile`'s inflater streams),
//! - multi-release jars (`Multi-Release: true` in the main manifest section) expose
//!   `META-INF/versions/N/x` as `x` for `9 <= N <= release`, highest `N` winning. The raw versioned
//!   paths remain addressable under their own names, like `JarFile.getEntry`.

use std::borrow::Cow;
use std::fs::File;
use std::path::{Path, PathBuf};

use memmap2::Mmap;

use crate::error::{Error, Result};
use crate::name_index::{NameIndex, NameIndexBuilder};

/// Default multi-release target, matching the JDK level ktrs analyses against.
pub const DEFAULT_RELEASE: u32 = 21;

const EOCD_SIG: u32 = 0x0605_4b50;
const EOCD_LEN: usize = 22;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4b50;
const ZIP64_LOCATOR_LEN: usize = 20;
const ZIP64_EOCD_SIG: u32 = 0x0606_4b50;
const CEN_SIG: u32 = 0x0201_4b50;
const CEN_LEN: usize = 46;
const LOC_SIG: u32 = 0x0403_4b50;
const LOC_LEN: usize = 30;
const MAX_COMMENT: usize = 0xFFFF;

const METHOD_STORED: u16 = 0;
const METHOD_DEFLATED: u16 = 8;
/// Deflate cannot exceed ~1032:1; anything claiming more is corrupt (or a bomb).
const MAX_DEFLATE_RATIO: u64 = 1100;

#[derive(Clone, Copy, Debug)]
struct RawEntry {
    /// Absolute offset of the local file header (prepended-data base already applied).
    local_header: u64,
    compressed_size: u64,
    uncompressed_size: u64,
    method: u16,
    flags: u16,
}

/// An opened jar (or any zip). Cheap to share between threads.
pub struct JarArchive {
    path: PathBuf,
    data: Mmap,
    entries: Vec<RawEntry>,
    index: NameIndex,
    multi_release: bool,
}

impl std::fmt::Debug for JarArchive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JarArchive")
            .field("path", &self.path)
            .field("files", &self.index.len())
            .field("multi_release", &self.multi_release)
            .finish()
    }
}

/// A file inside a jar, as yielded by [`JarArchive::files`].
#[derive(Clone, Copy, Debug)]
pub struct JarFileRef<'a> {
    pub name: &'a str,
    entry: u32,
}

impl JarArchive {
    /// Opens `path` honouring multi-release entries up to `release`.
    pub fn open(path: &Path, release: u32) -> Result<JarArchive> {
        let io = |source| Error::Io {
            path: path.to_path_buf(),
            source,
        };
        let file = File::open(path).map_err(io)?;
        let len = file.metadata().map_err(io)?.len();
        if (len as usize) < EOCD_LEN {
            return Err(malformed(path, "file too small to be a zip"));
        }
        // SAFETY: the mapping is read-only. As with every mmap-based zip reader, concurrent
        // truncation of the file by another process is outside our control.
        let data = unsafe { Mmap::map(&file) }.map_err(io)?;
        Self::from_mmap(path.to_path_buf(), data, release)
    }

    fn from_mmap(path: PathBuf, data: Mmap, release: u32) -> Result<JarArchive> {
        let cd = locate_central_directory(&path, &data)?;
        let mut entries = Vec::new();
        let mut names: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
        let mut pos = cd.start;
        let end = cd.start + cd.size;
        while pos < end {
            let (entry, name, is_dir, next) = parse_cen(&path, &data, pos, end, cd.base)?;
            entries.push(entry);
            names.push((name, is_dir));
            pos = next;
        }
        if entries.len() > u32::MAX as usize {
            return Err(malformed(&path, "too many entries"));
        }

        let name_of = |r: &std::ops::Range<usize>| -> Result<&str> {
            std::str::from_utf8(&data[r.clone()])
                .map_err(|_| malformed(&path, "invalid CEN header (bad entry name)"))
        };

        let mut has_versioned = false;
        for (r, _) in &names {
            if name_of(r)?.starts_with(VERSIONS_PREFIX) {
                has_versioned = true;
            }
        }
        let mut archive = JarArchive {
            path,
            data,
            entries,
            index: NameIndex::default(),
            multi_release: false,
        };
        if has_versioned {
            archive.multi_release = archive.read_manifest_multi_release(&names)?;
        }

        let mut builder = NameIndexBuilder::new();
        for (i, (r, is_dir)) in names.iter().enumerate() {
            let name = std::str::from_utf8(&archive.data[r.clone()])
                .map_err(|_| malformed(&archive.path, "invalid CEN header (bad entry name)"))?;
            if *is_dir {
                builder.add_dir(name);
                continue;
            }
            builder.add_file(name, i as u32, 0);
            if archive.multi_release {
                if let Some((version, rest)) = split_versioned(name) {
                    if (9..=release).contains(&version) && !rest.is_empty() {
                        builder.add_file(rest, i as u32, version);
                    }
                }
            }
        }
        archive.index = builder.build();
        Ok(archive)
    }

    fn read_manifest_multi_release(
        &self,
        names: &[(std::ops::Range<usize>, bool)],
    ) -> Result<bool> {
        // Last record wins, consistent with the index.
        let manifest = names
            .iter()
            .enumerate()
            .rev()
            .find(|(_, (r, d))| !*d && &self.data[r.clone()] == b"META-INF/MANIFEST.MF");
        match manifest {
            None => Ok(false),
            Some((i, _)) => {
                let bytes = self.read_raw(i as u32, "META-INF/MANIFEST.MF")?;
                Ok(manifest_is_multi_release(&bytes))
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_multi_release(&self) -> bool {
        self.multi_release
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.len() == 0
    }

    /// Reads the (logical) entry `name`, or `None` if absent.
    pub fn read(&self, name: &str) -> Result<Option<Cow<'_, [u8]>>> {
        match self.index.find(name) {
            None => Ok(None),
            Some(entry) => self.read_raw(entry, name).map(Some),
        }
    }

    pub fn read_file(&self, file: JarFileRef<'_>) -> Result<Cow<'_, [u8]>> {
        self.read_raw(file.entry, file.name)
    }

    /// All logical files (directories excluded), sorted by `(package, name)`.
    pub fn files(&self) -> impl Iterator<Item = JarFileRef<'_>> + '_ {
        self.index
            .files()
            .map(|(name, entry)| JarFileRef { name, entry })
    }

    pub(crate) fn index(&self) -> &NameIndex {
        &self.index
    }

    pub(crate) fn read_payload<'a>(&'a self, entry: u32, name: &str) -> Result<Cow<'a, [u8]>> {
        self.read_raw(entry, name)
    }

    fn read_raw(&self, entry: u32, name: &str) -> Result<Cow<'_, [u8]>> {
        let e = self.entries[entry as usize];
        let err = |reason: &str| Error::MalformedZip {
            path: self.path.clone(),
            reason: format!("entry {name}: {reason}"),
        };
        if e.flags & 1 != 0 {
            return Err(Error::EncryptedEntry {
                path: self.path.clone(),
                entry: name.to_string(),
            });
        }
        let loc =
            usize::try_from(e.local_header).map_err(|_| err("local header offset overflow"))?;
        let header = self
            .data
            .get(loc..loc.saturating_add(LOC_LEN))
            .filter(|h| h.len() == LOC_LEN)
            .ok_or_else(|| err("local header out of bounds"))?;
        if le_u32(header, 0) != LOC_SIG {
            return Err(err("bad local header signature"));
        }
        let start = loc + LOC_LEN + le_u16(header, 26) as usize + le_u16(header, 28) as usize;
        let csize = usize::try_from(e.compressed_size).map_err(|_| err("size overflow"))?;
        let raw = start
            .checked_add(csize)
            .and_then(|end| self.data.get(start..end))
            .ok_or_else(|| err("entry data out of bounds"))?;
        match e.method {
            METHOD_STORED => {
                if e.compressed_size != e.uncompressed_size {
                    return Err(err("stored entry with differing sizes"));
                }
                Ok(Cow::Borrowed(raw))
            }
            METHOD_DEFLATED => self.inflate(raw, e.uncompressed_size, name).map(Cow::Owned),
            method => Err(Error::UnsupportedCompression {
                path: self.path.clone(),
                entry: name.to_string(),
                method,
            }),
        }
    }

    fn inflate(&self, raw: &[u8], uncompressed_size: u64, name: &str) -> Result<Vec<u8>> {
        let err = |reason: String| Error::Inflate {
            path: self.path.clone(),
            entry: name.to_string(),
            reason,
        };
        if uncompressed_size > (raw.len() as u64).saturating_mul(MAX_DEFLATE_RATIO) + 1024 {
            return Err(err(format!(
                "declared size {uncompressed_size} impossible for {} compressed bytes",
                raw.len()
            )));
        }
        let size = usize::try_from(uncompressed_size).map_err(|_| err("size overflow".into()))?;
        let mut out = Vec::with_capacity(size);
        let mut inflater = flate2::Decompress::new(false);
        let status = inflater
            .decompress_vec(raw, &mut out, flate2::FlushDecompress::Finish)
            .map_err(|e| err(e.to_string()))?;
        if out.len() != size {
            return Err(err(format!(
                "inflated {} bytes, expected {size}",
                out.len()
            )));
        }
        if status != flate2::Status::StreamEnd {
            // The output is complete; a stream that claims more data is corrupt.
            let mut probe = [0u8; 1];
            let consumed = inflater.total_in() as usize;
            let more = inflater
                .decompress(
                    &raw[consumed.min(raw.len())..],
                    &mut probe,
                    flate2::FlushDecompress::Finish,
                )
                .map_err(|e| err(e.to_string()))?;
            if inflater.total_out() as usize != size || more != flate2::Status::StreamEnd {
                return Err(err("deflate stream longer than declared size".into()));
            }
        }
        Ok(out)
    }
}

const VERSIONS_PREFIX: &str = "META-INF/versions/";

fn split_versioned(name: &str) -> Option<(u32, &str)> {
    let rest = name.strip_prefix(VERSIONS_PREFIX)?;
    let slash = rest.find('/')?;
    let digits = &rest[..slash];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let version = digits.parse().ok()?;
    Some((version, &rest[slash + 1..]))
}

/// `Multi-Release: true` in the main section, matching `JarFile`'s case-insensitive check.
fn manifest_is_multi_release(manifest: &[u8]) -> bool {
    let text = String::from_utf8_lossy(manifest);
    // Unfold continuation lines (a line starting with a single space continues the previous one).
    let mut headers: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            break; // end of main section
        }
        match (line.strip_prefix(' '), headers.last_mut()) {
            (Some(cont), Some(last)) => last.push_str(cont),
            _ => headers.push(line.to_string()),
        }
    }
    headers.iter().any(|h| match h.split_once(':') {
        Some((k, v)) => {
            k.eq_ignore_ascii_case("Multi-Release") && v.trim().eq_ignore_ascii_case("true")
        }
        None => false,
    })
}

struct CentralDirectory {
    start: usize,
    size: usize,
    /// Offset added to every local header offset (length of data prepended to the archive).
    base: u64,
}

fn locate_central_directory(path: &Path, data: &[u8]) -> Result<CentralDirectory> {
    let len = data.len();
    let lowest = len.saturating_sub(EOCD_LEN + MAX_COMMENT);
    let mut fallback = None;
    let mut pos = len - EOCD_LEN;
    loop {
        if le_u32(data, pos) == EOCD_SIG {
            let comment_len = le_u16(data, pos + 20) as usize;
            let candidate = resolve_eocd(path, data, pos)?;
            if pos + EOCD_LEN + comment_len == len {
                return Ok(candidate);
            }
            // Trailing garbage after the comment: accept if the directory really is where it says.
            if fallback.is_none()
                && (candidate.size == 0
                    || (candidate.start + 4 <= len && le_u32(data, candidate.start) == CEN_SIG))
            {
                fallback = Some(candidate);
            }
        }
        if pos == lowest {
            break;
        }
        pos -= 1;
    }
    fallback.ok_or_else(|| malformed(path, "end of central directory record not found"))
}

fn resolve_eocd(path: &Path, data: &[u8], eocd: usize) -> Result<CentralDirectory> {
    let mut cd_size = le_u32(data, eocd + 12) as u64;
    let mut cd_offset = le_u32(data, eocd + 16) as u64;
    let total = le_u16(data, eocd + 10);
    let mut end_pos = eocd as u64;
    let needs_zip64 = cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF || total == 0xFFFF;
    if eocd >= ZIP64_LOCATOR_LEN && le_u32(data, eocd - ZIP64_LOCATOR_LEN) == ZIP64_LOCATOR_SIG {
        let z64 = le_u64(data, eocd - ZIP64_LOCATOR_LEN + 8);
        let z64_ok = usize::try_from(z64).ok().filter(|&p| {
            p.checked_add(56).is_some_and(|e| e <= data.len()) && le_u32(data, p) == ZIP64_EOCD_SIG
        });
        match z64_ok {
            Some(p) => {
                cd_size = le_u64(data, p + 40);
                cd_offset = le_u64(data, p + 48);
                end_pos = p as u64;
            }
            None if needs_zip64 => {
                return Err(malformed(path, "invalid zip64 end of central directory"))
            }
            None => {}
        }
    } else if needs_zip64 && (cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF) {
        return Err(malformed(path, "zip64 archive without zip64 locator"));
    }
    let base = end_pos
        .checked_sub(cd_size)
        .and_then(|v| v.checked_sub(cd_offset))
        .ok_or_else(|| malformed(path, "central directory offset out of bounds"))?;
    let start = base + cd_offset;
    let start =
        usize::try_from(start).map_err(|_| malformed(path, "central directory out of bounds"))?;
    let size =
        usize::try_from(cd_size).map_err(|_| malformed(path, "central directory out of bounds"))?;
    if start.checked_add(size).is_none_or(|e| e > data.len()) {
        return Err(malformed(path, "central directory out of bounds"));
    }
    Ok(CentralDirectory { start, size, base })
}

type CenRecord = (RawEntry, std::ops::Range<usize>, bool, usize);

fn parse_cen(path: &Path, data: &[u8], pos: usize, end: usize, base: u64) -> Result<CenRecord> {
    if pos + CEN_LEN > end || le_u32(data, pos) != CEN_SIG {
        return Err(malformed(
            path,
            &format!("invalid central directory header at {pos}"),
        ));
    }
    let flags = le_u16(data, pos + 8);
    let method = le_u16(data, pos + 10);
    let mut csize = le_u32(data, pos + 20) as u64;
    let mut usize_ = le_u32(data, pos + 24) as u64;
    let name_len = le_u16(data, pos + 28) as usize;
    let extra_len = le_u16(data, pos + 30) as usize;
    let comment_len = le_u16(data, pos + 32) as usize;
    let mut loc = le_u32(data, pos + 42) as u64;
    let name_start = pos + CEN_LEN;
    let extra_start = name_start + name_len;
    let next = extra_start + extra_len + comment_len;
    if next > end {
        return Err(malformed(
            path,
            &format!("central directory header at {pos} overflows"),
        ));
    }
    if usize_ == 0xFFFF_FFFF || csize == 0xFFFF_FFFF || loc == 0xFFFF_FFFF {
        let mut extra = &data[extra_start..extra_start + extra_len];
        while extra.len() >= 4 {
            let id = le_u16(extra, 0);
            let size = le_u16(extra, 2) as usize;
            let body = extra
                .get(4..4 + size)
                .ok_or_else(|| malformed(path, "truncated extra field"))?;
            if id == 0x0001 {
                let mut off = 0;
                let mut take = |field: &mut u64| -> Result<()> {
                    if *field == 0xFFFF_FFFF {
                        if off + 8 > body.len() {
                            return Err(malformed(path, "truncated zip64 extra field"));
                        }
                        *field = le_u64(body, off);
                        off += 8;
                    }
                    Ok(())
                };
                take(&mut usize_)?;
                take(&mut csize)?;
                take(&mut loc)?;
                break;
            }
            extra = &extra[4 + size..];
        }
    }
    let local_header = loc
        .checked_add(base)
        .ok_or_else(|| malformed(path, "local header offset overflow"))?;
    let name = name_start..name_start + name_len;
    let is_dir = name_len > 0 && data[name.end - 1] == b'/';
    Ok((
        RawEntry {
            local_header,
            compressed_size: csize,
            uncompressed_size: usize_,
            method,
            flags,
        },
        name,
        is_dir,
        next,
    ))
}

fn malformed(path: &Path, reason: &str) -> Error {
    Error::MalformedZip {
        path: path.to_path_buf(),
        reason: reason.to_string(),
    }
}

fn le_u16(d: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([d[at], d[at + 1]])
}
fn le_u32(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}
fn le_u64(d: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(d[at..at + 8].try_into().expect("8-byte slice"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// Minimal zip writer for tests: (name, data, deflate?) entries; `None` data marks a directory.
    pub(crate) fn build_zip(entries: &[(&str, Option<&[u8]>, bool)], prefix: &[u8]) -> Vec<u8> {
        let mut out = prefix.to_vec();
        let mut cen = Vec::new();
        for (name, data, deflate) in entries {
            let data = data.unwrap_or(b"");
            let (method, payload) = if *deflate {
                let mut enc =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                enc.write_all(data).unwrap();
                (8u16, enc.finish().unwrap())
            } else {
                (0u16, data.to_vec())
            };
            let loc = (out.len() - prefix.len()) as u32;
            out.extend_from_slice(&LOC_SIG.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0]);
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0; 8]); // time, date, crc
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&payload);

            cen.extend_from_slice(&CEN_SIG.to_le_bytes());
            cen.extend_from_slice(&[20, 0, 20, 0, 0, 0]);
            cen.extend_from_slice(&method.to_le_bytes());
            cen.extend_from_slice(&[0; 8]);
            cen.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            cen.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cen.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cen.extend_from_slice(&[0; 12]); // extra, comment, disk, iattr, eattr
            cen.extend_from_slice(&loc.to_le_bytes());
            cen.extend_from_slice(name.as_bytes());
        }
        let cd_offset = (out.len() - prefix.len()) as u32;
        out.extend_from_slice(&cen);
        out.extend_from_slice(&EOCD_SIG.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cen.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    pub(crate) fn write_temp(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ktrs_jvm_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn reads_stored_and_deflated_entries() {
        let zip = build_zip(
            &[
                ("a/", None, false),
                ("a/B.class", Some(b"stored-bytes"), false),
                ("a/C.class", Some(&[7u8; 5000]), true),
            ],
            b"",
        );
        let p = write_temp("basic.jar", &zip);
        let jar = JarArchive::open(&p, DEFAULT_RELEASE).unwrap();
        assert_eq!(jar.len(), 2);
        assert_eq!(&*jar.read("a/B.class").unwrap().unwrap(), b"stored-bytes");
        assert_eq!(&*jar.read("a/C.class").unwrap().unwrap(), &[7u8; 5000][..]);
        assert!(jar.read("a/D.class").unwrap().is_none());
        assert!(jar.index().has_package("a"));
    }

    #[test]
    fn honours_prepended_data() {
        let zip = build_zip(
            &[("x.txt", Some(b"hi"), true)],
            b"#!/bin/sh\nexec java -jar $0\n",
        );
        let p = write_temp("prefixed.jar", &zip);
        let jar = JarArchive::open(&p, DEFAULT_RELEASE).unwrap();
        assert_eq!(&*jar.read("x.txt").unwrap().unwrap(), b"hi");
    }

    #[test]
    fn multi_release_overlay() {
        let manifest = b"Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n";
        let zip = build_zip(
            &[
                ("META-INF/MANIFEST.MF", Some(manifest), true),
                ("p/A.class", Some(b"base"), false),
                ("META-INF/versions/9/p/A.class", Some(b"v9"), false),
                ("META-INF/versions/11/p/A.class", Some(b"v11"), false),
                ("META-INF/versions/25/p/A.class", Some(b"v25"), false),
                ("META-INF/versions/9/module-info.class", Some(b"mod"), false),
            ],
            b"",
        );
        let p = write_temp("mr.jar", &zip);
        let jar = JarArchive::open(&p, 21).unwrap();
        assert!(jar.is_multi_release());
        assert_eq!(&*jar.read("p/A.class").unwrap().unwrap(), b"v11");
        assert_eq!(&*jar.read("module-info.class").unwrap().unwrap(), b"mod");
        assert_eq!(
            &*jar.read("META-INF/versions/25/p/A.class").unwrap().unwrap(),
            b"v25"
        );
        let jar8 = JarArchive::open(&p, 8).unwrap();
        assert_eq!(&*jar8.read("p/A.class").unwrap().unwrap(), b"base");
        assert!(jar8.read("module-info.class").unwrap().is_none());
    }

    #[test]
    fn versions_ignored_without_manifest_flag() {
        let zip = build_zip(
            &[
                ("p/A.class", Some(b"base"), false),
                ("META-INF/versions/11/p/A.class", Some(b"v11"), false),
            ],
            b"",
        );
        let p = write_temp("not-mr.jar", &zip);
        let jar = JarArchive::open(&p, 21).unwrap();
        assert!(!jar.is_multi_release());
        assert_eq!(&*jar.read("p/A.class").unwrap().unwrap(), b"base");
    }

    #[test]
    fn duplicate_names_last_wins() {
        let zip = build_zip(
            &[
                ("d.txt", Some(b"first"), false),
                ("d.txt", Some(b"second"), false),
            ],
            b"",
        );
        let p = write_temp("dup.jar", &zip);
        let jar = JarArchive::open(&p, 21).unwrap();
        assert_eq!(&*jar.read("d.txt").unwrap().unwrap(), b"second");
    }

    #[test]
    fn rejects_garbage_without_panicking() {
        for bytes in [&b""[..], &[0u8; 100][..], &b"PK\x05\x06"[..]] {
            let p = write_temp("garbage.jar", bytes);
            assert!(JarArchive::open(&p, 21).is_err());
        }
        let mut zip = build_zip(&[("a.txt", Some(b"abc"), true)], b"");
        // Corrupt every byte position in turn; opening and reading must never panic.
        for i in 0..zip.len() {
            let orig = zip[i];
            zip[i] = orig.wrapping_add(0x55);
            let p = write_temp("fuzz.jar", &zip);
            if let Ok(jar) = JarArchive::open(&p, 21) {
                for f in jar.files().collect::<Vec<_>>() {
                    let _ = jar.read_file(f);
                }
            }
            zip[i] = orig;
        }
    }

    #[test]
    fn manifest_parsing() {
        assert!(manifest_is_multi_release(
            b"Manifest-Version: 1.0\nmulti-release:  TRUE \n"
        ));
        assert!(!manifest_is_multi_release(
            b"Manifest-Version: 1.0\n\nMulti-Release: true\n"
        ));
        assert!(manifest_is_multi_release(b"Multi-Rel\r\n ease: true\r\n"));
    }
}
