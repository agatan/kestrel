//! Port of core/metadata.jvm/src/jvm_module.proto,
//! core/metadata.jvm/src/org/jetbrains/kotlin/metadata/jvm/deserialization/ModuleMapping.kt and
//! BinaryModuleData.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust; version
//! compatibility is reported, not enforced (callers decide, see
//! [`ModuleMapping::version`]).

use std::collections::HashMap;

use super::name_resolver::{NameResolver, NameResolverImpl};
use super::proto::{Annotation, Class, QualifiedNameTable, StringTable};
use super::protobuf::{Message, ProtoReader, LEN, VARINT};
use super::version::{is_kotlin_1_4_or_later, BinaryVersion, MetadataVersion, MAX_LENGTH};
use crate::error::{Error, Result};

pub const MAPPING_FILE_EXT: &str = "kotlin_module";
pub const STRICT_METADATA_VERSION_SEMANTICS_FLAG: i32 = 1;

/// `JvmModuleProtoBuf.Module`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Module {
    pub package_parts: Vec<PackagePartsProto>,
    pub metadata_parts: Vec<PackagePartsProto>,
    /// Dot-separated `@JvmPackageName` values referenced by `class_with_jvm_package_name_package_id`.
    pub jvm_package_name: Vec<String>,
    pub string_table: Option<StringTable>,
    pub qualified_name_table: Option<QualifiedNameTable>,
    pub annotation: Vec<Annotation>,
    pub optional_annotation_class: Vec<Class>,
}

impl Message for Module {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, LEN) => m.package_parts.push(r.message()?),
                (2, LEN) => m.metadata_parts.push(r.message()?),
                (3, LEN) => m.jvm_package_name.push(r.string()?),
                (4, LEN) => m.string_table = Some(r.message()?),
                (5, LEN) => m.qualified_name_table = Some(r.message()?),
                (6, LEN) => m.annotation.push(r.message()?),
                (16, LEN) => m.optional_annotation_class.push(r.message()?),
                _ => r.skip(wt, f)?,
            }
        }
        Ok(m)
    }
}

/// `JvmModuleProtoBuf.PackageParts`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackagePartsProto {
    pub package_fq_name: String,
    pub short_class_name: Vec<String>,
    pub multifile_facade_short_name_id: Vec<i32>,
    pub multifile_facade_short_name: Vec<String>,
    pub class_with_jvm_package_name_short_name: Vec<String>,
    pub class_with_jvm_package_name_multifile_facade_short_name_id: Vec<i32>,
    pub class_with_jvm_package_name_package_id: Vec<i32>,
}

impl Message for PackagePartsProto {
    fn decode(r: &mut ProtoReader<'_>) -> Result<Self> {
        let mut m = Self::default();
        let mut has_fq_name = false;
        while let Some((f, wt)) = r.next_field()? {
            match (f, wt) {
                (1, LEN) => {
                    m.package_fq_name = r.string()?;
                    has_fq_name = true;
                }
                (2, LEN) => m.short_class_name.push(r.string()?),
                (3, VARINT | LEN) => r.repeated_int32(wt, &mut m.multifile_facade_short_name_id)?,
                (4, LEN) => m.multifile_facade_short_name.push(r.string()?),
                (5, LEN) => m.class_with_jvm_package_name_short_name.push(r.string()?),
                (6, VARINT | LEN) => {
                    r.repeated_int32(wt, &mut m.class_with_jvm_package_name_package_id)?
                }
                (7, VARINT | LEN) => r.repeated_int32(
                    wt,
                    &mut m.class_with_jvm_package_name_multifile_facade_short_name_id,
                )?,
                _ => r.skip(wt, f)?,
            }
        }
        r.require(has_fq_name, "PackageParts.package_fq_name")?;
        Ok(m)
    }
}

/// Parts of one Kotlin package within a module.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackageParts {
    pub package_fq_name: String,
    /// JVM internal name of each part -> internal name of its multifile facade, insertion-ordered
    /// with replace-in-place semantics (a `LinkedHashMap` in Kotlin).
    parts: Vec<(String, Option<String>)>,
    part_index: HashMap<String, usize>,
    /// Short names of `.kotlin_metadata` parts (common/metadata compilations).
    pub metadata_parts: Vec<String>,
}

impl PackageParts {
    fn new(package_fq_name: String) -> PackageParts {
        PackageParts {
            package_fq_name,
            ..Default::default()
        }
    }

    fn add_part(&mut self, part_internal_name: String, facade_internal_name: Option<String>) {
        match self.part_index.get(&part_internal_name) {
            Some(&i) => self.parts[i].1 = facade_internal_name,
            None => {
                self.part_index
                    .insert(part_internal_name.clone(), self.parts.len());
                self.parts.push((part_internal_name, facade_internal_name));
            }
        }
    }

    fn add_metadata_part(&mut self, short_name: String) {
        if !self.metadata_parts.contains(&short_name) {
            self.metadata_parts.push(short_name);
        }
    }

    /// JVM internal names of single-file facades and multifile parts, in file order.
    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|(p, _)| p.as_str())
    }

    /// Internal name of the multifile facade `part` belongs to, if it is a multifile part.
    pub fn multifile_facade_name(&self, part_internal_name: &str) -> Option<&str> {
        self.part_index
            .get(part_internal_name)
            .and_then(|&i| self.parts[i].1.as_deref())
    }
}

/// A decoded `META-INF/*.kotlin_module`.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleMapping {
    pub version: MetadataVersion,
    pub packages: Vec<PackageParts>,
    package_index: HashMap<String, usize>,
    /// The raw module message (optional annotation classes, string tables, ...).
    pub module: Module,
    /// Module annotations as class ids (`org/foo/Bar.Inner`).
    pub annotations: Vec<String>,
    pub name_resolver: NameResolverImpl,
}

fn internal_name_of(package_fq_name: &str, class_name: &str) -> String {
    if package_fq_name.is_empty() {
        class_name.to_string()
    } else {
        format!("{}/{}", package_fq_name.replace('.', "/"), class_name)
    }
}

fn load_multi_file_facade_internal_name(
    ids: &[i32],
    short_names: &[String],
    index: usize,
    package_fq_name: &str,
) -> Option<String> {
    let id = ids.get(index)?.checked_sub(1)?;
    let short_name = short_names.get(usize::try_from(id).ok()?)?;
    Some(internal_name_of(package_fq_name, short_name))
}

impl ModuleMapping {
    /// Parses a `.kotlin_module` file (`ModuleMapping.loadModuleMapping` with
    /// `isJvmPackageNameSupported = true`, without the version gate).
    pub fn parse(bytes: &[u8]) -> Result<ModuleMapping> {
        let corrupted = |what: &str| Error::MalformedMetadata(format!(".kotlin_module: {what}"));
        let mut pos = 0usize;
        let mut read_int = || -> Result<i32> {
            let b = bytes
                .get(pos..pos + 4)
                .ok_or_else(|| corrupted("truncated header"))?;
            pos += 4;
            Ok(i32::from_be_bytes(b.try_into().expect("4 bytes")))
        };
        let size = read_int()?;
        if size < 0 || size as usize > MAX_LENGTH {
            return Err(corrupted("invalid version length"));
        }
        let numbers = (0..size).map(|_| read_int()).collect::<Result<Vec<_>>>()?;
        // Since Kotlin 1.4, integer flags are written between the version and the proto.
        let flags = if is_kotlin_1_4_or_later(&BinaryVersion::new(numbers.clone())) {
            read_int()?
        } else {
            0
        };
        let version =
            MetadataVersion::new(numbers, flags & STRICT_METADATA_VERSION_SEMANTICS_FLAG != 0);
        let module = Module::parse_from(&bytes[pos..])?;

        let mut packages: Vec<PackageParts> = Vec::new();
        let mut package_index: HashMap<String, usize> = HashMap::new();
        let mut get_or_put = |packages: &mut Vec<PackageParts>, name: &str| -> usize {
            *package_index.entry(name.to_string()).or_insert_with(|| {
                packages.push(PackageParts::new(name.to_string()));
                packages.len() - 1
            })
        };

        for proto in &module.package_parts {
            let fq = &proto.package_fq_name;
            let idx = get_or_put(&mut packages, fq);
            for (index, short) in proto.short_class_name.iter().enumerate() {
                let facade = load_multi_file_facade_internal_name(
                    &proto.multifile_facade_short_name_id,
                    &proto.multifile_facade_short_name,
                    index,
                    fq,
                );
                packages[idx].add_part(internal_name_of(fq, short), facade);
            }
            for (index, short) in proto
                .class_with_jvm_package_name_short_name
                .iter()
                .enumerate()
            {
                let ids = &proto.class_with_jvm_package_name_package_id;
                let Some(&package_id) = ids.get(index).or(ids.last()) else {
                    continue;
                };
                let Some(jvm_package_name) = usize::try_from(package_id)
                    .ok()
                    .and_then(|i| module.jvm_package_name.get(i))
                else {
                    continue;
                };
                let facade = load_multi_file_facade_internal_name(
                    &proto.class_with_jvm_package_name_multifile_facade_short_name_id,
                    &proto.multifile_facade_short_name,
                    index,
                    jvm_package_name,
                );
                packages[idx].add_part(internal_name_of(jvm_package_name, short), facade);
            }
        }
        for proto in &module.metadata_parts {
            let idx = get_or_put(&mut packages, &proto.package_fq_name);
            for short in &proto.short_class_name {
                packages[idx].add_metadata_part(short.clone());
            }
        }

        let name_resolver = NameResolverImpl::new(
            module.string_table.clone().unwrap_or_default(),
            module.qualified_name_table.clone().unwrap_or_default(),
        );
        let annotations = module
            .annotation
            .iter()
            .map(|a| {
                name_resolver
                    .qualified_class_name(a.id)
                    .map(|s| s.into_owned())
            })
            .collect::<Result<Vec<_>>>()?;

        Ok(ModuleMapping {
            version,
            packages,
            package_index,
            module,
            annotations,
            name_resolver,
        })
    }

    pub fn find_package_parts(&self, package_fq_name: &str) -> Option<&PackageParts> {
        self.package_index
            .get(package_fq_name)
            .map(|&i| &self.packages[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &[u8] =
        include_bytes!("../../tests/fixtures/kotlin/META-INF/fixture-module.kotlin_module");

    #[test]
    fn parses_kotlinc_module() {
        let m = ModuleMapping::parse(FIXTURE).unwrap();
        assert!(
            m.version.is_compatible_with_current_compiler_version(),
            "{}",
            m.version
        );
        let parts = m.find_package_parts("fx.kt").unwrap();
        let names: Vec<_> = parts.parts().collect();
        assert!(names.contains(&"fx/kt/ClassesKt"), "{names:?}");
        assert!(names.contains(&"fx/kt/MultiFacade__FixtureKt"), "{names:?}");
        assert_eq!(
            parts.multifile_facade_name("fx/kt/MultiFacade__FixtureKt"),
            Some("fx/kt/MultiFacade")
        );
        assert_eq!(parts.multifile_facade_name("fx/kt/ClassesKt"), None);
    }

    #[test]
    fn rejects_corrupt_headers() {
        assert!(ModuleMapping::parse(&[]).is_err());
        assert!(ModuleMapping::parse(&[0xFF, 0xFF, 0xFF, 0xFF]).is_err());
        assert!(ModuleMapping::parse(&[0, 0, 0, 3, 0, 0, 0, 1]).is_err());
        for len in 0..FIXTURE.len() {
            let _ = ModuleMapping::parse(&FIXTURE[..len]);
        }
    }
}

impl super::writer::EncodeMessage for Module {
    fn encode(&self, w: &mut super::writer::ProtoWriter) {
        for part in &self.package_parts {
            w.message(1, part);
        }
        for part in &self.metadata_parts {
            w.message(2, part);
        }
        for name in &self.jvm_package_name {
            w.data(3, name.as_bytes());
        }
        if let Some(table) = &self.string_table {
            w.message(4, table);
        }
        if let Some(table) = &self.qualified_name_table {
            w.message(5, table);
        }
        for annotation in &self.annotation {
            w.message(6, annotation);
        }
        for class in &self.optional_annotation_class {
            w.message(16, class);
        }
    }
}
impl super::writer::EncodeMessage for PackagePartsProto {
    fn encode(&self, w: &mut super::writer::ProtoWriter) {
        w.data(1, self.package_fq_name.as_bytes());
        for name in &self.short_class_name {
            w.data(2, name.as_bytes());
        }
        w.packed(3, &self.multifile_facade_short_name_id);
        for name in &self.multifile_facade_short_name {
            w.data(4, name.as_bytes());
        }
        for name in &self.class_with_jvm_package_name_short_name {
            w.data(5, name.as_bytes());
        }
        w.packed(6, &self.class_with_jvm_package_name_package_id);
        w.packed(
            7,
            &self.class_with_jvm_package_name_multifile_facade_short_name_id,
        );
    }
}

/// Serializes a `META-INF/<module-name>.kotlin_module` file. Version numbers and flags use
/// big-endian integers before the module protobuf, as in `ModuleMappingKt.serializeToByteArray`.
/// Package parts are JVM short names (e.g. `FooKt`); package names are dot-separated.
pub fn write_module_mapping(version: &[i32], strict: bool, module: &Module) -> Result<Vec<u8>> {
    use super::writer::EncodeMessage;
    if version.is_empty() || version.len() > MAX_LENGTH {
        return Err(Error::MalformedMetadata(
            ".kotlin_module: invalid version length".into(),
        ));
    }
    let mut bytes = Vec::new();
    bytes.extend((version.len() as i32).to_be_bytes());
    for number in version {
        bytes.extend(number.to_be_bytes());
    }
    if is_kotlin_1_4_or_later(&BinaryVersion::new(version.to_vec())) {
        let flags = if strict {
            STRICT_METADATA_VERSION_SEMANTICS_FLAG
        } else {
            0
        };
        bytes.extend(flags.to_be_bytes());
    } else if strict {
        return Err(Error::MalformedMetadata(
            ".kotlin_module: strict semantics require version >= 1.4".into(),
        ));
    }
    bytes.extend(module.to_bytes());
    Ok(bytes)
}

#[cfg(test)]
mod writer_tests {
    use super::*;
    #[test]
    fn kotlin_module_roundtrip_preserves_packages_and_facades() {
        let fixture =
            include_bytes!("../../tests/fixtures/kotlin/META-INF/fixture-module.kotlin_module");
        let original = ModuleMapping::parse(fixture).unwrap();
        let version = &original.version.version.numbers;
        let bytes = write_module_mapping(version, false, &original.module).unwrap();
        let decoded = ModuleMapping::parse(&bytes).unwrap();
        assert_eq!(original.module, decoded.module);
        assert_eq!(original.packages, decoded.packages);
        assert_eq!(bytes, fixture);
    }
    #[test]
    fn writes_empty_and_multifile_packages() {
        let module = Module {
            package_parts: vec![PackagePartsProto {
                package_fq_name: "test.pkg".into(),
                short_class_name: vec!["OneKt".into(), "Both__TwoKt".into()],
                multifile_facade_short_name_id: vec![0, 1],
                multifile_facade_short_name: vec!["Both".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        let bytes = write_module_mapping(&[2, 4, 0], true, &module).unwrap();
        let decoded = ModuleMapping::parse(&bytes).unwrap();
        let package = decoded.find_package_parts("test.pkg").unwrap();
        assert_eq!(
            package.parts().collect::<Vec<_>>(),
            ["test/pkg/OneKt", "test/pkg/Both__TwoKt"]
        );
        assert_eq!(
            package.multifile_facade_name("test/pkg/Both__TwoKt"),
            Some("test/pkg/Both")
        );
        assert!(write_module_mapping(&[], false, &module).is_err());
        assert!(write_module_mapping(&[1, 3, 0], true, &module).is_err());
    }
}
