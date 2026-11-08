//! Kotlin metadata: `@kotlin.Metadata` headers, the metadata protobufs, `.kotlin_module` and
//! `.kotlin_builtins` files.
//!
//! Header reading follows `ReadKotlinClassHeaderAnnotationVisitor` (Kotlin project,
//! core/deserialization.common.jvm, Apache License 2.0): `k` and `mv` must be present, empty `xs`
//! / `pn` mean absent, and for an incompatible metadata version `d1` moves to `incompatible_data`.
//! Pre-1.0 `kotlin.jvm.internal.Kotlin*` header annotations are not supported.

pub mod bit_encoding;
pub mod builtins;
pub mod flags;
pub mod intern_order;
pub mod module_mapping;
pub mod name_resolver;
pub mod proto;
mod protobuf;
pub mod type_table;
pub mod version;
pub mod writer;

pub use builtins::BuiltInsPackageFragment;
pub use module_mapping::{ModuleMapping, PackageParts};
pub use name_resolver::{JvmNameResolver, NameResolver, NameResolverImpl};
pub use protobuf::Message;
pub use type_table::TypeTable;
pub use version::{BinaryVersion, BuiltInsBinaryVersion, MetadataVersion};

use crate::classfile::{Annotation, ClassFile, ElementValue};
use crate::error::{Error, Result};
use protobuf::ProtoReader;

pub const METADATA_DESC: &str = "Lkotlin/Metadata;";

// `@Metadata.xi` bits (JvmAnnotationNames).
pub const METADATA_MULTIFILE_PARTS_INHERIT_FLAG: i32 = 1 << 0;
pub const METADATA_PRE_RELEASE_FLAG: i32 = 1 << 1;
pub const METADATA_SCRIPT_FLAG: i32 = 1 << 2;
pub const METADATA_STRICT_VERSION_SEMANTICS_FLAG: i32 = 1 << 3;
pub const METADATA_JVM_IR_FLAG: i32 = 1 << 4;
pub const METADATA_JVM_IR_STABLE_ABI_FLAG: i32 = 1 << 5;
pub const METADATA_FIR_FLAG: i32 = 1 << 6;
pub const METADATA_PUBLIC_ABI_FLAG: i32 = 1 << 7;

/// `KotlinClassHeader.Kind` (the `k` argument).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KotlinClassKind {
    Unknown,
    Class,
    FileFacade,
    SyntheticClass,
    MultifileClass,
    MultifileClassPart,
}

impl KotlinClassKind {
    pub fn from_id(id: i32) -> KotlinClassKind {
        match id {
            1 => KotlinClassKind::Class,
            2 => KotlinClassKind::FileFacade,
            3 => KotlinClassKind::SyntheticClass,
            4 => KotlinClassKind::MultifileClass,
            5 => KotlinClassKind::MultifileClassPart,
            _ => KotlinClassKind::Unknown,
        }
    }

    fn should_have_data(self) -> bool {
        matches!(
            self,
            KotlinClassKind::Class
                | KotlinClassKind::FileFacade
                | KotlinClassKind::MultifileClassPart
        )
    }
}

/// The arguments of `@kotlin.Metadata`, as kotlinc interprets them.
#[derive(Clone, Debug, PartialEq)]
pub struct KotlinClassHeader {
    pub kind: KotlinClassKind,
    pub metadata_version: MetadataVersion,
    /// `d1` when the metadata version is compatible.
    pub data: Option<Vec<String>>,
    /// `d1` when the metadata version is incompatible.
    pub incompatible_data: Option<Vec<String>>,
    /// `d2`.
    pub strings: Option<Vec<String>>,
    /// `xs` (non-empty).
    pub extra_string: Option<String>,
    /// `xi`.
    pub extra_int: i32,
    /// `pn` (non-empty).
    pub package_name: Option<String>,
}

#[derive(Default)]
struct RawHeader {
    kind: Option<KotlinClassKind>,
    version: Option<Vec<i32>>,
    data: Option<Vec<String>>,
    strings: Option<Vec<String>>,
    extra_string: Option<String>,
    extra_int: i32,
    package_name: Option<String>,
}

fn string_array(v: &ElementValue<'_>) -> Option<Vec<String>> {
    match v {
        ElementValue::Array(items) => Some(
            items
                .iter()
                .filter_map(|e| match e {
                    ElementValue::String(s) => Some(s.to_string()),
                    _ => None,
                })
                .collect(),
        ),
        _ => None,
    }
}

/// `mv` is only recognised as a non-empty `int[]` (ASM delivers empty arrays differently).
fn int_array(v: &ElementValue<'_>) -> Option<Vec<i32>> {
    match v {
        ElementValue::Array(items) if !items.is_empty() => items
            .iter()
            .map(|e| match e {
                ElementValue::Int(i) => Some(*i),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

impl KotlinClassHeader {
    /// Reads the header of a class file against the current metadata version. `None` when the
    /// class has no (usable) Kotlin header, i.e. it is a Java class for kotlinc.
    pub fn read(class: &ClassFile<'_>) -> Option<KotlinClassHeader> {
        Self::read_with(class, &MetadataVersion::instance())
    }

    /// `createHeader(metadataVersionFromLanguageVersion)`.
    pub fn read_with(
        class: &ClassFile<'_>,
        metadata_version_from_language_version: &MetadataVersion,
    ) -> Option<KotlinClassHeader> {
        let annotation = class
            .annotations
            .all()
            .find(|a| a.type_descriptor == METADATA_DESC)?;
        Self::from_annotation(annotation, metadata_version_from_language_version)
    }

    pub fn from_annotation(
        annotation: &Annotation<'_>,
        metadata_version_from_language_version: &MetadataVersion,
    ) -> Option<KotlinClassHeader> {
        let mut raw = RawHeader::default();
        for (name, value) in &annotation.elements {
            match (&**name, value) {
                ("k", ElementValue::Int(k)) => raw.kind = Some(KotlinClassKind::from_id(*k)),
                ("mv", v) => {
                    if let Some(v) = int_array(v) {
                        raw.version = Some(v);
                    }
                }
                ("d1", v) => {
                    if let Some(v) = string_array(v) {
                        raw.data = Some(v);
                    }
                }
                ("d2", v) => {
                    if let Some(v) = string_array(v) {
                        raw.strings = Some(v);
                    }
                }
                ("xs", ElementValue::String(s)) if !s.is_empty() => {
                    raw.extra_string = Some(s.to_string())
                }
                ("xi", ElementValue::Int(i)) => raw.extra_int = *i,
                ("pn", ElementValue::String(s)) if !s.is_empty() => {
                    raw.package_name = Some(s.to_string())
                }
                _ => {}
            }
        }
        let kind = raw.kind?;
        let version = raw.version?;
        let metadata_version = MetadataVersion::new(
            version,
            raw.extra_int & METADATA_STRICT_VERSION_SEMANTICS_FLAG != 0,
        );
        let (data, incompatible_data) =
            if !metadata_version.is_compatible(metadata_version_from_language_version) {
                (None, raw.data)
            } else if kind.should_have_data() && raw.data.is_none() {
                return None;
            } else {
                (raw.data, None)
            };
        Some(KotlinClassHeader {
            kind,
            metadata_version,
            data,
            incompatible_data,
            strings: raw.strings,
            extra_string: raw.extra_string,
            extra_int: raw.extra_int,
            package_name: raw.package_name,
        })
    }

    pub fn is_compatible(&self) -> bool {
        self.incompatible_data.is_none()
    }

    /// Facade internal name of a multifile class part (`xs`).
    pub fn multifile_class_name(&self) -> Option<&str> {
        match self.kind {
            KotlinClassKind::MultifileClassPart => self.extra_string.as_deref(),
            _ => None,
        }
    }

    /// Part internal names of a multifile facade (`d1`).
    pub fn multifile_part_names(&self) -> &[String] {
        match (self.kind, &self.data) {
            (KotlinClassKind::MultifileClass, Some(d)) => d,
            _ => &[],
        }
    }

    pub fn is_multifile_inheriting(&self) -> bool {
        self.extra_int & METADATA_MULTIFILE_PARTS_INHERIT_FLAG != 0
    }

    pub fn is_pre_release(&self) -> bool {
        self.extra_int & METADATA_PRE_RELEASE_FLAG != 0
    }

    pub fn is_script(&self) -> bool {
        self.extra_int & METADATA_SCRIPT_FLAG != 0
    }

    pub fn is_unstable_jvm_ir_binary(&self) -> bool {
        self.extra_int & METADATA_JVM_IR_FLAG != 0
            && self.extra_int & METADATA_JVM_IR_STABLE_ABI_FLAG == 0
    }

    pub fn is_compiled_by_fir(&self) -> bool {
        self.extra_int & METADATA_FIR_FLAG != 0
    }

    pub fn is_public_abi(&self) -> bool {
        self.extra_int & METADATA_PUBLIC_ABI_FLAG != 0
    }

    /// Decodes `d1`/`d2` (or the incompatible `d1`; protobuf decoding does not depend on the
    /// version, compatibility is a separate decision, see [`Self::is_compatible`]).
    pub fn decode(&self) -> Result<KotlinMetadata> {
        let data = self.data.as_ref().or(self.incompatible_data.as_ref());
        let strings = self.strings.clone().unwrap_or_default();
        // d1 = delimited StringTableTypes, then the message itself.
        let read = |data: &Vec<String>| -> Result<(JvmNameResolver, Vec<u8>, usize)> {
            let bytes = bit_encoding::decode_bytes(data)?;
            let mut r = ProtoReader::new(&bytes);
            let types = <proto::StringTableTypes as Message>::decode(&mut r.delimited()?)?;
            let offset = r.position();
            Ok((JvmNameResolver::new(types, strings.clone()), bytes, offset))
        };
        let missing = || Error::MalformedMetadata(format!("{:?} metadata without d1", self.kind));
        Ok(match self.kind {
            KotlinClassKind::Class => {
                let (name_resolver, bytes, at) = read(data.ok_or_else(missing)?)?;
                KotlinMetadata::Class {
                    name_resolver,
                    class: Box::new(proto::Class::parse_from(&bytes[at..])?),
                }
            }
            KotlinClassKind::FileFacade => {
                let (name_resolver, bytes, at) = read(data.ok_or_else(missing)?)?;
                KotlinMetadata::FileFacade {
                    name_resolver,
                    package: Box::new(proto::Package::parse_from(&bytes[at..])?),
                }
            }
            KotlinClassKind::MultifileClassPart => {
                let (name_resolver, bytes, at) = read(data.ok_or_else(missing)?)?;
                KotlinMetadata::MultifileClassPart {
                    name_resolver,
                    package: Box::new(proto::Package::parse_from(&bytes[at..])?),
                    facade_class_name: self.extra_string.clone(),
                }
            }
            KotlinClassKind::SyntheticClass => match data {
                Some(d) if !d.is_empty() => {
                    let (name_resolver, bytes, at) = read(d)?;
                    KotlinMetadata::SyntheticClass {
                        lambda: Some((
                            name_resolver,
                            Box::new(proto::Function::parse_from(&bytes[at..])?),
                        )),
                    }
                }
                _ => KotlinMetadata::SyntheticClass { lambda: None },
            },
            KotlinClassKind::MultifileClass => KotlinMetadata::MultifileClass {
                part_class_names: data.cloned().unwrap_or_default(),
            },
            KotlinClassKind::Unknown => KotlinMetadata::Unknown,
        })
    }
}

/// Decoded content of a Kotlin class file, by header kind.
#[derive(Clone, Debug, PartialEq)]
pub enum KotlinMetadata {
    Class {
        name_resolver: JvmNameResolver,
        class: Box<proto::Class>,
    },
    FileFacade {
        name_resolver: JvmNameResolver,
        package: Box<proto::Package>,
    },
    /// `d1` of a synthetic class is a `Function` for lambdas, empty otherwise.
    SyntheticClass {
        lambda: Option<(JvmNameResolver, Box<proto::Function>)>,
    },
    MultifileClass {
        part_class_names: Vec<String>,
    },
    MultifileClassPart {
        name_resolver: JvmNameResolver,
        package: Box<proto::Package>,
        facade_class_name: Option<String>,
    },
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::flags::*;
    use super::proto::{ClassKind, Modality, Visibility};
    use super::*;

    fn header(bytes: &[u8]) -> KotlinClassHeader {
        let class = ClassFile::parse(bytes).unwrap();
        KotlinClassHeader::read(&class).unwrap()
    }

    #[test]
    fn data_class() {
        let h = header(include_bytes!(
            "../../tests/fixtures/kotlin/fx/kt/Point.class"
        ));
        assert_eq!(h.kind, KotlinClassKind::Class);
        assert!(h.is_compatible());
        let KotlinMetadata::Class {
            name_resolver: nr,
            class,
        } = h.decode().unwrap()
        else {
            panic!()
        };
        assert_eq!(
            nr.qualified_class_name(class.fq_name).unwrap(),
            "fx/kt/Point"
        );
        let flags = ClassFlags(class.flags());
        assert!(flags.is_data());
        assert_eq!(flags.kind(), Some(ClassKind::Class));
        assert_eq!(flags.modality(), Some(Modality::Final));
        assert_eq!(flags.visibility(), Some(Visibility::Public));
        assert_eq!(class.type_parameter.len(), 1);
        assert_eq!(nr.string(class.type_parameter[0].name).unwrap(), "T");
        let names: Vec<_> = class
            .property
            .iter()
            .map(|p| nr.string(p.name).unwrap().into_owned())
            .collect();
        assert_eq!(names, ["x", "y"]);
        let y = &class.property[1];
        assert!(PropertyFlags(y.effective_flags()).is_var());
        let table = TypeTable::new(class.type_table.as_ref());
        let y_type = table.property_return_type(y).unwrap();
        assert!(y_type.nullable());
        assert_eq!(
            nr.qualified_class_name(y_type.class_name.unwrap()).unwrap(),
            "kotlin/Int"
        );
        let getter = y
            .jvm_property_signature
            .as_ref()
            .unwrap()
            .getter
            .as_ref()
            .unwrap();
        assert_eq!(nr.string(getter.name.unwrap()).unwrap(), "getY");
        let s = class
            .function
            .iter()
            .find(|f| nr.string(f.name).unwrap() == "s")
            .unwrap();
        assert!(FunctionFlags(s.effective_flags()).is_suspend());
        let r = class
            .function
            .iter()
            .find(|f| nr.string(f.name).unwrap() == "r")
            .unwrap();
        assert!(FunctionFlags(r.effective_flags()).is_inline());
        assert!(r.type_parameter[0].reified());
        assert!(class.companion_object_name.is_some());
    }

    #[test]
    fn file_facade_multifile_and_others() {
        let h = header(include_bytes!(
            "../../tests/fixtures/kotlin/fx/kt/ClassesKt.class"
        ));
        let KotlinMetadata::FileFacade {
            name_resolver: nr,
            package,
        } = h.decode().unwrap()
        else {
            panic!()
        };
        assert_eq!(nr.string(package.function[0].name).unwrap(), "lambdaHolder");
        let alias = &package.type_alias[0];
        assert_eq!(nr.string(alias.name).unwrap(), "Alias");

        let facade = header(include_bytes!(
            "../../tests/fixtures/kotlin/fx/kt/MultiFacade.class"
        ));
        assert_eq!(facade.kind, KotlinClassKind::MultifileClass);
        assert_eq!(
            facade.multifile_part_names(),
            ["fx/kt/MultiFacade__FixtureKt"]
        );

        let part = header(include_bytes!(
            "../../tests/fixtures/kotlin/fx/kt/MultiFacade__FixtureKt.class"
        ));
        assert_eq!(part.multifile_class_name(), Some("fx/kt/MultiFacade"));
        let KotlinMetadata::MultifileClassPart {
            name_resolver: nr,
            package,
            ..
        } = part.decode().unwrap()
        else {
            panic!()
        };
        let f = &package.function[0];
        assert_eq!(nr.string(f.name).unwrap(), "topLevel");
        assert!(ValueParameterFlags(f.value_parameter[0].flags()).declares_default_value());

        let e = header(include_bytes!("../../tests/fixtures/kotlin/fx/kt/E.class"));
        let KotlinMetadata::Class {
            name_resolver: nr,
            class,
        } = e.decode().unwrap()
        else {
            panic!()
        };
        assert_eq!(ClassFlags(class.flags()).kind(), Some(ClassKind::EnumClass));
        let entries: Vec<_> = class
            .enum_entry
            .iter()
            .map(|e| nr.string(e.name.unwrap()).unwrap().into_owned())
            .collect();
        assert_eq!(entries, ["A", "B"]);

        let expr = header(include_bytes!(
            "../../tests/fixtures/kotlin/fx/kt/Expr.class"
        ));
        let KotlinMetadata::Class { class, .. } = expr.decode().unwrap() else {
            panic!()
        };
        assert_eq!(ClassFlags(class.flags()).modality(), Some(Modality::Sealed));
        assert_eq!(class.sealed_subclass_fq_name.len(), 1);
    }

    #[test]
    fn java_class_has_no_header() {
        let class =
            ClassFile::parse(include_bytes!("../../tests/fixtures/java/fx/Fixture.class")).unwrap();
        assert!(KotlinClassHeader::read(&class).is_none());
    }

    #[test]
    fn corrupted_d1_never_panics() {
        let class = ClassFile::parse(include_bytes!(
            "../../tests/fixtures/kotlin/fx/kt/Point.class"
        ))
        .unwrap();
        let h = KotlinClassHeader::read(&class).unwrap();
        let d1 = &h.data.as_ref().unwrap()[0];
        let chars: Vec<char> = d1.chars().collect();
        for i in 1..chars.len() {
            let mut c = chars.clone();
            c[i] = char::from_u32((c[i] as u32 + 0x31) & 0xFF).unwrap();
            let mut h2 = h.clone();
            h2.data = Some(vec![c.iter().collect()]);
            let _ = h2.decode();
            let mut h3 = h.clone();
            h3.data = Some(vec![chars[..i].iter().collect()]);
            let _ = h3.decode();
        }
    }
}
