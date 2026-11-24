//! Reader for the JDK runtime image (`$JAVA_HOME/lib/modules`, "jimage"), which kotlinc reads
//! through the `jrt:` file system for JDK 9+.
//!
//! Implemented from the documented layout (not from JDK sources):
//!
//! ```text
//! header   u4 magic 0xCAFEDADA, u2 minor, u2 major (as one u4: major << 16 | minor), u4 flags,
//!          u4 resource_count, u4 table_length, u4 locations_size, u4 strings_size
//! index    s4 redirect[table_length], u4 offsets[table_length],
//!          u1 locations[locations_size], u1 strings[strings_size]
//! content  resources, addressed relative to the end of the index
//! ```
//!
//! All integers in the header and tables use the image's byte order, detected from the magic.
//! A location is a run of attributes `(kind << 3 | (len - 1))` followed by `len` big-endian
//! value bytes, terminated by kind 0. Lookup hashes the UTF-8 name with FNV-style
//! `h = (h * 0x01000193) ^ byte` (seed `0x01000193`, result masked to 31 bits); `redirect[h % n]`
//! is either `-1 - index` (direct), a positive seed to rehash with, or `0` (absent). Every hit
//! is verified against the location's name.
//!
//! Resource names are `/module/parent/base.extension`. The pseudo-modules `packages` and
//! `modules` hold jrt directory metadata and are skipped. Compressed resources (jlink
//! `--compress`) carry a chain of 29-byte headers (magic 0xCAFEFAFA); the `zip` decompressor is
//! supported, `compact-cp` (string sharing) is not and is reported as an error.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use memmap2::Mmap;

use crate::classfile::{ClassFile, ModuleAttribute};
use crate::error::{Error, Result};
use crate::name_index::{NameIndex, NameIndexBuilder};

const MAGIC: u32 = 0xCAFE_DADA;
const HEADER_SIZE: usize = 28;
const HASH_MULTIPLIER: u32 = 0x0100_0193;
const COMPRESSED_MAGIC: u32 = 0xCAFE_FAFA;
const COMPRESSED_HEADER_SIZE: usize = 29;

const ATTRIBUTE_END: u8 = 0;
const ATTRIBUTE_MODULE: usize = 1;
const ATTRIBUTE_PARENT: usize = 2;
const ATTRIBUTE_BASE: usize = 3;
const ATTRIBUTE_EXTENSION: usize = 4;
const ATTRIBUTE_OFFSET: usize = 5;
const ATTRIBUTE_COMPRESSED: usize = 6;
const ATTRIBUTE_UNCOMPRESSED: usize = 7;
const ATTRIBUTE_COUNT: usize = 8;

/// Whether the file at `path` starts with the jimage magic (either byte order).
pub fn is_jimage(path: &Path) -> Result<bool> {
    let mut magic = [0u8; 4];
    let mut f = File::open(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    match f.read_exact(&mut magic) {
        Ok(()) => Ok(u32::from_le_bytes(magic) == MAGIC || u32::from_be_bytes(magic) == MAGIC),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(source) => Err(Error::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Location {
    attrs: [u64; ATTRIBUTE_COUNT],
}

/// One module of the image.
#[derive(Clone, Debug)]
pub struct JImageModule {
    pub name: String,
    /// Location index of `/<module>/module-info.class`.
    module_info: Option<u32>,
}

/// An opened runtime image.
pub struct JImage {
    path: PathBuf,
    data: Mmap,
    big_endian: bool,
    table_length: u32,
    redirect_start: usize,
    offsets_start: usize,
    locations_start: usize,
    strings_start: usize,
    strings_size: usize,
    content_start: usize,
    /// Module-relative paths (`java/lang/String.class`) -> location index.
    index: NameIndex,
    modules: Vec<JImageModule>,
    module_by_name: HashMap<String, u32>,
    /// Internal-form package -> module (index into `modules`).
    package_module: HashMap<Box<str>, u32>,
}

impl std::fmt::Debug for JImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JImage")
            .field("path", &self.path)
            .field("modules", &self.modules.len())
            .field("files", &self.index.len())
            .finish()
    }
}

impl JImage {
    pub fn open(path: &Path) -> Result<JImage> {
        let io = |source| Error::Io {
            path: path.to_path_buf(),
            source,
        };
        let file = File::open(path).map_err(io)?;
        // SAFETY: read-only mapping; see JarArchive::open.
        let data = unsafe { Mmap::map(&file) }.map_err(io)?;
        Self::from_mmap(path.to_path_buf(), data)
    }

    fn from_mmap(path: PathBuf, data: Mmap) -> Result<JImage> {
        let bad = |reason: &str| Error::MalformedZip {
            path: path.clone(),
            reason: format!("jimage: {reason}"),
        };
        if data.len() < HEADER_SIZE {
            return Err(bad("file too small"));
        }
        let magic = [data[0], data[1], data[2], data[3]];
        let big_endian = if u32::from_le_bytes(magic) == MAGIC {
            false
        } else if u32::from_be_bytes(magic) == MAGIC {
            true
        } else {
            return Err(bad("bad magic"));
        };
        let u4 = |at: usize| read_u4(&data, at, big_endian);
        let version = u4(4);
        let (major, minor) = (version >> 16, version & 0xFFFF);
        if major != 1 || minor != 0 {
            return Err(bad(&format!("unsupported version {major}.{minor}")));
        }
        let table_length = u4(16);
        let locations_size = u4(20) as usize;
        let strings_size = u4(24) as usize;
        let redirect_start = HEADER_SIZE;
        let offsets_start = redirect_start + table_length as usize * 4;
        let locations_start = offsets_start + table_length as usize * 4;
        let strings_start = locations_start
            .checked_add(locations_size)
            .ok_or_else(|| bad("index size overflow"))?;
        let content_start = strings_start
            .checked_add(strings_size)
            .filter(|&e| e <= data.len())
            .ok_or_else(|| bad("index exceeds file"))?;

        let mut image = JImage {
            path: path.clone(),
            data,
            big_endian,
            table_length,
            redirect_start,
            offsets_start,
            locations_start,
            strings_start,
            strings_size,
            content_start,
            index: NameIndex::default(),
            modules: Vec::new(),
            module_by_name: HashMap::new(),
            package_module: HashMap::new(),
        };
        image.build_index()?;
        Ok(image)
    }

    fn build_index(&mut self) -> Result<()> {
        let mut builder = NameIndexBuilder::new();
        let mut modules: Vec<JImageModule> = Vec::new();
        let mut module_by_name: HashMap<String, u32> = HashMap::new();
        let mut package_module: HashMap<Box<str>, u32> = HashMap::new();
        for i in 0..self.table_length {
            let loc = self.location(i)?;
            let module = self.string(loc.attrs[ATTRIBUTE_MODULE])?;
            if module.is_empty() || module == "packages" || module == "modules" {
                continue;
            }
            let parent = self.string(loc.attrs[ATTRIBUTE_PARENT])?;
            let rel = relative_name(
                &parent,
                &self.string(loc.attrs[ATTRIBUTE_BASE])?,
                &self.string(loc.attrs[ATTRIBUTE_EXTENSION])?,
            );
            let module_index = match module_by_name.get(&*module) {
                Some(&m) => m,
                None => {
                    let m = modules.len() as u32;
                    module_by_name.insert(module.to_string(), m);
                    modules.push(JImageModule {
                        name: module.to_string(),
                        module_info: None,
                    });
                    m
                }
            };
            if rel == "module-info.class" {
                modules[module_index as usize].module_info = Some(i);
                continue;
            }
            if !parent.is_empty() {
                package_module.entry(parent.into()).or_insert(module_index);
            }
            builder.add_file(&rel, i, 0);
        }
        self.index = builder.build();
        self.modules = modules;
        self.module_by_name = module_by_name;
        self.package_module = package_module;
        Ok(())
    }

    fn u4(&self, at: usize) -> u32 {
        read_u4(&self.data, at, self.big_endian)
    }

    fn bad(&self, reason: String) -> Error {
        Error::MalformedZip {
            path: self.path.clone(),
            reason: format!("jimage: {reason}"),
        }
    }

    /// NUL-terminated string at `offset` in the strings table.
    fn string(&self, offset: u64) -> Result<Cow<'_, str>> {
        let offset = usize::try_from(offset)
            .ok()
            .filter(|&o| o < self.strings_size)
            .ok_or_else(|| self.bad(format!("string offset {offset} out of range")))?;
        let table = &self.data[self.strings_start..self.strings_start + self.strings_size];
        let rest = table.get(offset..).unwrap_or(&[]);
        let end = rest
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| self.bad("unterminated string".into()))?;
        crate::classfile::decode_modified_utf8(&rest[..end])
            .ok_or_else(|| self.bad("malformed string".into()))
    }

    fn location(&self, index: u32) -> Result<Location> {
        if index >= self.table_length {
            return Err(self.bad(format!("location index {index} out of range")));
        }
        let offset = self.u4(self.offsets_start + index as usize * 4) as usize;
        let locations = &self.data[self.locations_start..self.strings_start];
        let mut pos = offset;
        let mut loc = Location::default();
        loop {
            let byte = *locations
                .get(pos)
                .ok_or_else(|| self.bad("location runs past table".into()))?;
            let kind = byte >> 3;
            if kind == ATTRIBUTE_END {
                break;
            }
            if kind as usize >= ATTRIBUTE_COUNT {
                return Err(self.bad(format!("invalid location attribute kind {kind}")));
            }
            let len = (byte & 7) as usize + 1;
            let bytes = locations
                .get(pos + 1..pos + 1 + len)
                .ok_or_else(|| self.bad("location runs past table".into()))?;
            loc.attrs[kind as usize] = bytes.iter().fold(0u64, |v, &b| (v << 8) | b as u64);
            pos += 1 + len;
        }
        Ok(loc)
    }

    fn full_name(&self, loc: &Location) -> Result<String> {
        let module = self.string(loc.attrs[ATTRIBUTE_MODULE])?;
        let parent = self.string(loc.attrs[ATTRIBUTE_PARENT])?;
        let base = self.string(loc.attrs[ATTRIBUTE_BASE])?;
        let ext = self.string(loc.attrs[ATTRIBUTE_EXTENSION])?;
        let mut s = String::new();
        if !module.is_empty() {
            s.push('/');
            s.push_str(&module);
            s.push('/');
        }
        s.push_str(&relative_name(&parent, &base, &ext));
        Ok(s)
    }

    /// Looks up a full resource name (`/java.base/java/lang/String.class`) through the hash
    /// table, as the JDK does. Returns the location index.
    pub fn find_location(&self, name: &str) -> Result<Option<u32>> {
        let n = self.table_length;
        if n == 0 {
            return Ok(None);
        }
        let h = hash(name.as_bytes(), HASH_MULTIPLIER);
        let redirect = self.u4(self.redirect_start + (h % n) as usize * 4) as i32;
        let index = match redirect.cmp(&0) {
            std::cmp::Ordering::Less => (-1 - redirect) as u32,
            std::cmp::Ordering::Greater => hash(name.as_bytes(), redirect as u32) % n,
            std::cmp::Ordering::Equal => return Ok(None),
        };
        if index >= n {
            return Err(self.bad(format!("redirect to {index} out of range")));
        }
        let loc = self.location(index)?;
        Ok((self.full_name(&loc)? == name).then_some(index))
    }

    /// Reads the resource at a location index, decompressing if needed.
    pub fn read_location(&self, index: u32) -> Result<Cow<'_, [u8]>> {
        let loc = self.location(index)?;
        let offset = loc.attrs[ATTRIBUTE_OFFSET];
        let compressed = loc.attrs[ATTRIBUTE_COMPRESSED];
        let uncompressed = loc.attrs[ATTRIBUTE_UNCOMPRESSED];
        let stored = if compressed == 0 {
            uncompressed
        } else {
            compressed
        };
        let start = (self.content_start as u64).checked_add(offset);
        let bytes = start
            .and_then(|s| Some((s, s.checked_add(stored)?)))
            .and_then(|(s, e)| {
                self.data
                    .get(usize::try_from(s).ok()?..usize::try_from(e).ok()?)
            })
            .ok_or_else(|| self.bad(format!("resource at location {index} out of bounds")))?;
        if compressed == 0 {
            return Ok(Cow::Borrowed(bytes));
        }
        self.decompress(bytes).map(Cow::Owned)
    }

    /// Applies the decompressor chain until no compressed-resource header remains.
    fn decompress(&self, content: &[u8]) -> Result<Vec<u8>> {
        let mut current = content.to_vec();
        while current.len() >= COMPRESSED_HEADER_SIZE
            && read_u4(&current, 0, self.big_endian) == COMPRESSED_MAGIC
        {
            current = self.decompress_one(&current)?;
        }
        Ok(current)
    }

    /// Header: u4 magic, u8 compressed size, u8 uncompressed size, u4 decompressor name
    /// (strings offset), u4 decompressor config (strings offset), u1 is_terminal.
    fn decompress_one(&self, content: &[u8]) -> Result<Vec<u8>> {
        let u8_at = |at: usize| {
            let (a, b) = (
                read_u4(content, at, self.big_endian) as u64,
                read_u4(content, at + 4, self.big_endian) as u64,
            );
            if self.big_endian {
                (a << 32) | b
            } else {
                (b << 32) | a
            }
        };
        let uncompressed_size = u8_at(12);
        let decompressor = self.string(read_u4(content, 20, self.big_endian) as u64)?;
        let payload = &content[COMPRESSED_HEADER_SIZE..];
        match &*decompressor {
            "zip" => {
                if uncompressed_size > (payload.len() as u64).saturating_mul(1100) + 1024 {
                    return Err(
                        self.bad(format!("impossible uncompressed size {uncompressed_size}"))
                    );
                }
                let size = uncompressed_size as usize;
                let mut out = Vec::with_capacity(size);
                flate2::Decompress::new(true)
                    .decompress_vec(payload, &mut out, flate2::FlushDecompress::Finish)
                    .map_err(|e| self.bad(format!("zip resource: {e}")))?;
                if out.len() != size {
                    return Err(self.bad(format!(
                        "zip resource inflated to {} bytes, expected {size}",
                        out.len()
                    )));
                }
                Ok(out)
            }
            other => Err(Error::UnsupportedCompression {
                path: self.path.clone(),
                entry: format!("jimage resource compressed with {other:?}"),
                method: 0,
            }),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn index(&self) -> &NameIndex {
        &self.index
    }

    pub fn modules(&self) -> impl Iterator<Item = &str> {
        self.modules.iter().map(|m| m.name.as_str())
    }

    /// The module owning an internal-form package (`java/lang` -> `java.base`).
    pub fn package_module(&self, package: &str) -> Option<&str> {
        self.package_module
            .get(package)
            .map(|&m| self.modules[m as usize].name.as_str())
    }

    /// Bytes of `/<module>/module-info.class`.
    pub fn module_info_bytes(&self, module: &str) -> Result<Option<Cow<'_, [u8]>>> {
        let Some(&m) = self.module_by_name.get(module) else {
            return Ok(None);
        };
        match self.modules[m as usize].module_info {
            None => Ok(None),
            Some(loc) => self.read_location(loc).map(Some),
        }
    }

    /// `JavaModuleGraph.getAllDependencies` for a named source module (not in this image) that
    /// requires `requires`: `java.base`, every required module, and transitively the modules
    /// those require with `requires transitive`. Names that are not modules of this image are
    /// kept (other modules of the module path) and not followed.
    pub fn module_graph_of_source_module(&self, requires: &[String]) -> Result<std::collections::HashSet<String>> {
        let mut visited: std::collections::HashSet<String> = requires.iter().cloned().collect();
        visited.insert("java.base".to_string());
        let mut stack: Vec<String> = requires.to_vec();
        while let Some(module) = stack.pop() {
            let Some(descriptor) = self.module_descriptor(&module)? else { continue };
            for r in &descriptor.requires {
                if r.flags & crate::classfile::module_flags::TRANSITIVE != 0 && visited.insert(r.module.to_string()) {
                    stack.push(r.module.to_string());
                }
            }
        }
        Ok(visited)
    }

    /// Parses the `Module` attribute of `module`'s descriptor (exports/opens/requires...).
    pub fn module_descriptor(&self, module: &str) -> Result<Option<ModuleAttribute<'static>>> {
        let Some(bytes) = self.module_info_bytes(module)? else {
            return Ok(None);
        };
        let class = ClassFile::parse(&bytes)
            .map_err(|e| e.in_file(format!("/{module}/module-info.class")))?;
        Ok(class.module.map(into_owned_module))
    }

    /// Whether `package` (internal form) is exported by its module to `to_module`
    /// (`None`: unqualified exports only). `None` if no module of this image has the package.
    pub fn is_package_exported(
        &self,
        package: &str,
        to_module: Option<&str>,
    ) -> Result<Option<bool>> {
        let Some(module) = self.package_module(package) else {
            return Ok(None);
        };
        let descriptor = self.module_descriptor(module)?;
        Ok(Some(
            descriptor.is_some_and(|d| d.exports_package(package, to_module)),
        ))
    }
}

fn into_owned_module(m: ModuleAttribute<'_>) -> ModuleAttribute<'static> {
    use crate::classfile::{ModuleExports, ModuleRequires};
    let own = |c: Cow<'_, str>| Cow::Owned(c.into_owned());
    let exports = |v: Vec<ModuleExports<'_>>| {
        v.into_iter()
            .map(|e| ModuleExports {
                package: own(e.package),
                flags: e.flags,
                to: e.to.into_iter().map(own).collect(),
            })
            .collect()
    };
    ModuleAttribute {
        name: own(m.name),
        flags: m.flags,
        version: m.version.map(own),
        requires: m
            .requires
            .into_iter()
            .map(|r| ModuleRequires {
                module: own(r.module),
                flags: r.flags,
                version: r.version.map(own),
            })
            .collect(),
        exports: exports(m.exports),
        opens: exports(m.opens),
        uses: m.uses.into_iter().map(own).collect(),
        provides: m
            .provides
            .into_iter()
            .map(|(s, impls)| (own(s), impls.into_iter().map(own).collect()))
            .collect(),
    }
}

fn relative_name(parent: &str, base: &str, ext: &str) -> String {
    let mut s = String::with_capacity(parent.len() + base.len() + ext.len() + 2);
    if !parent.is_empty() {
        s.push_str(parent);
        s.push('/');
    }
    s.push_str(base);
    if !ext.is_empty() {
        s.push('.');
        s.push_str(ext);
    }
    s
}

fn hash(bytes: &[u8], seed: u32) -> u32 {
    let mut h = seed;
    for &b in bytes {
        h = h.wrapping_mul(HASH_MULTIPLIER) ^ b as u32;
    }
    h & 0x7FFF_FFFF
}

fn read_u4(data: &[u8], at: usize, big_endian: bool) -> u32 {
    let b = [data[at], data[at + 1], data[at + 2], data[at + 3]];
    if big_endian {
        u32::from_be_bytes(b)
    } else {
        u32::from_le_bytes(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The JDK image of the running `java` (temurin 21 locally); tests skip if absent.
    pub(crate) fn local_jdk_modules() -> Option<PathBuf> {
        let home = std::env::var_os("JAVA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                let out = std::process::Command::new("/usr/libexec/java_home")
                    .output()
                    .ok()?;
                Some(PathBuf::from(String::from_utf8(out.stdout).ok()?.trim()))
            })?;
        let p = home.join("lib/modules");
        p.exists().then_some(p)
    }

    #[test]
    fn hash_is_fnv_like() {
        assert_eq!(hash(b"", HASH_MULTIPLIER), HASH_MULTIPLIER & 0x7FFF_FFFF);
        assert_eq!(
            hash(b"a", HASH_MULTIPLIER),
            (HASH_MULTIPLIER.wrapping_mul(HASH_MULTIPLIER) ^ 0x61) & 0x7FFF_FFFF
        );
    }

    #[test]
    fn reads_local_jdk() {
        let Some(path) = local_jdk_modules() else {
            eprintln!("no JDK image found; skipping");
            return;
        };
        let image = JImage::open(&path).unwrap();
        assert!(image.modules().any(|m| m == "java.base"));
        assert_eq!(image.package_module("java/lang"), Some("java.base"));
        assert_eq!(image.package_module("java/sql"), Some("java.sql"));
        let loc = image
            .find_location("/java.base/java/lang/String.class")
            .unwrap()
            .unwrap();
        let bytes = image.read_location(loc).unwrap();
        let class = ClassFile::parse(&bytes).unwrap();
        assert_eq!(class.this_class, "java/lang/String");
        assert!(image
            .find_location("/java.base/java/lang/Nope.class")
            .unwrap()
            .is_none());
        assert!(image.index().find("java/lang/Object.class").is_some());

        let base = image.module_descriptor("java.base").unwrap().unwrap();
        assert_eq!(base.name, "java.base");
        assert!(base.exports_package("java/lang", None));
        assert!(!base.exports_package("jdk/internal/misc", None));
        assert!(
            base.exports_package("jdk/internal/misc", Some("java.logging"))
                || base.exports_package("jdk/internal/misc", Some("jdk.unsupported"))
        );
        assert_eq!(
            image.is_package_exported("java/util", None).unwrap(),
            Some(true)
        );
        assert_eq!(
            image.is_package_exported("sun/nio/ch", None).unwrap(),
            Some(false)
        );
        assert_eq!(image.is_package_exported("no/such", None).unwrap(), None);
        let sql = image.module_descriptor("java.sql").unwrap().unwrap();
        assert!(sql.requires.iter().any(|r| r.module == "java.base"));
    }

    #[test]
    fn classpath_finds_jdk_classes() {
        let Some(path) = local_jdk_modules() else {
            return;
        };
        let cp = crate::Classpath::new([path], Default::default());
        let string = cp.find_class("java/lang/String").unwrap().unwrap();
        assert_eq!(
            ClassFile::parse(&string.bytes).unwrap().this_class,
            "java/lang/String"
        );
        assert!(cp.classes_in_package("java/util").contains(&"ArrayList"));
        assert!(cp.has_package("java"));
        let (_, image, module) = cp.package_module("java/util/concurrent").unwrap();
        assert_eq!(module, "java.base");
        assert_eq!(
            image
                .is_package_exported("java/util/concurrent", None)
                .unwrap(),
            Some(true)
        );
        assert!(cp.root_errors().is_empty());
    }
}
