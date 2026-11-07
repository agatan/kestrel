//! Port of core/metadata/src/org/jetbrains/kotlin/metadata/builtins/readPackageFragment.kt and
//! BuiltInsBinaryVersion.readFrom from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust; the
//! fragment is decoded regardless of version compatibility, which is reported alongside.

use super::name_resolver::NameResolverImpl;
use super::proto::PackageFragment;
use super::protobuf::Message;
use super::version::{BinaryVersion, BuiltInsBinaryVersion, MAX_LENGTH};
use crate::error::{Error, Result};

pub const BUILTINS_FILE_EXT: &str = "kotlin_builtins";

/// A decoded `.kotlin_builtins` file.
#[derive(Clone, Debug, PartialEq)]
pub struct BuiltInsPackageFragment {
    pub version: BuiltInsBinaryVersion,
    pub fragment: PackageFragment,
}

impl BuiltInsPackageFragment {
    pub fn parse(bytes: &[u8]) -> Result<BuiltInsPackageFragment> {
        let err = |what: &str| Error::MalformedMetadata(format!(".kotlin_builtins: {what}"));
        let read_int = |pos: usize| -> Result<i32> {
            let b = bytes
                .get(pos..pos + 4)
                .ok_or_else(|| err("truncated version"))?;
            Ok(i32::from_be_bytes(b.try_into().expect("4 bytes")))
        };
        let size = read_int(0)?;
        if size < 0 || size as usize > MAX_LENGTH {
            return Err(err("invalid version length"));
        }
        let numbers = (0..size as usize)
            .map(|i| read_int(4 + 4 * i))
            .collect::<Result<Vec<_>>>()?;
        let start = 4 + 4 * size as usize;
        let fragment = PackageFragment::parse_from(&bytes[start..])?;
        Ok(BuiltInsPackageFragment {
            version: BuiltInsBinaryVersion(BinaryVersion::new(numbers)),
            fragment,
        })
    }

    pub fn name_resolver(&self) -> NameResolverImpl {
        NameResolverImpl::new(
            self.fragment.strings.clone().unwrap_or_default(),
            self.fragment.qualified_names.clone().unwrap_or_default(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_corrupt() {
        assert!(BuiltInsPackageFragment::parse(&[]).is_err());
        assert!(BuiltInsPackageFragment::parse(&[0, 0, 0, 2, 0, 0, 0, 1]).is_err());
        let ok = BuiltInsPackageFragment::parse(&[0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 7])
            .unwrap();
        assert!(ok.version.is_compatible_with_current_compiler_version());
        assert_eq!(ok.fragment, PackageFragment::default());
    }
}
