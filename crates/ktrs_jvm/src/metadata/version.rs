//! Port of core/metadata/src/org/jetbrains/kotlin/metadata/deserialization/BinaryVersion.kt,
//! MetadataVersion.kt, versionSpecificBehavior.kt and
//! core/metadata/src/org/jetbrains/kotlin/metadata/builtins/BuiltInsBinaryVersion.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use std::fmt;

/// Version arrays longer than this are rejected as corrupt.
pub const MAX_LENGTH: usize = 1024;

const UNKNOWN: i32 = -1;

/// A `major.minor.patch[.rest]` version as stored in binaries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct BinaryVersion {
    pub numbers: Vec<i32>,
}

impl BinaryVersion {
    pub fn new(numbers: Vec<i32>) -> BinaryVersion {
        BinaryVersion { numbers }
    }

    pub fn major(&self) -> i32 {
        self.numbers.first().copied().unwrap_or(UNKNOWN)
    }

    pub fn minor(&self) -> i32 {
        self.numbers.get(1).copied().unwrap_or(UNKNOWN)
    }

    pub fn patch(&self) -> i32 {
        self.numbers.get(2).copied().unwrap_or(UNKNOWN)
    }

    pub fn is_at_least(&self, major: i32, minor: i32, patch: i32) -> bool {
        (self.major(), self.minor(), self.patch()) >= (major, minor, patch)
    }

    pub fn is_at_most(&self, major: i32, minor: i32, patch: i32) -> bool {
        (self.major(), self.minor(), self.patch()) <= (major, minor, patch)
    }

    /// `BinaryVersion.isCompatibleTo`: same major (0 requires same minor), not newer minor.
    pub fn is_compatible_to(&self, ours: &BinaryVersion) -> bool {
        if self.major() == 0 {
            ours.major() == 0 && self.minor() == ours.minor()
        } else {
            self.major() == ours.major() && self.minor() <= ours.minor()
        }
    }
}

impl fmt::Display for BinaryVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts: Vec<String> = self
            .numbers
            .iter()
            .take_while(|&&n| n != UNKNOWN)
            .map(|n| n.to_string())
            .collect();
        if parts.is_empty() {
            f.write_str("unknown")
        } else {
            f.write_str(&parts.join("."))
        }
    }
}

/// `isKotlin1Dot4OrLater`: since 1.4, `.kotlin_module` stores flags after the version.
pub fn is_kotlin_1_4_or_later(version: &BinaryVersion) -> bool {
    (version.major() == 1 && version.minor() >= 4) || version.major() > 1
}

/// Metadata version (`@Metadata.mv`, `.kotlin_module` header). Since 1.4 its major/minor track the
/// compiler version.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct MetadataVersion {
    pub version: BinaryVersion,
    pub is_strict_semantics: bool,
}

impl MetadataVersion {
    /// The metadata version of the compiler this port follows (`MetadataVersion.INSTANCE`).
    pub const INSTANCE: [i32; 3] = [2, 5, 0];

    pub fn new(numbers: Vec<i32>, is_strict_semantics: bool) -> MetadataVersion {
        MetadataVersion {
            version: BinaryVersion::new(numbers),
            is_strict_semantics,
        }
    }

    pub fn instance() -> MetadataVersion {
        MetadataVersion::new(Self::INSTANCE.to_vec(), false)
    }

    pub fn next(&self) -> MetadataVersion {
        let v = &self.version;
        if v.major() == 1 && v.minor() == 9 {
            MetadataVersion::new(vec![2, 0, 0], false)
        } else {
            MetadataVersion::new(vec![v.major(), v.minor() + 1, 0], false)
        }
    }

    fn newer_than(&self, other: &MetadataVersion) -> bool {
        let (a, b) = (&self.version, &other.version);
        a.major() > b.major() || (a.major() == b.major() && a.minor() > b.minor())
    }

    fn last_supported_version_with_this_language_version(
        &self,
        is_strict_semantics: bool,
    ) -> MetadataVersion {
        let instance = Self::instance();
        let forward = if is_strict_semantics {
            instance.clone()
        } else {
            instance.next()
        };
        if forward.newer_than(self) {
            forward
        } else {
            self.clone()
        }
    }

    fn is_compatible_internal(&self, limit: &MetadataVersion) -> bool {
        let v = &self.version;
        // 1.0 is pre-Kotlin-1.0 metadata; 0.* likewise.
        if (v.major() == 1 && v.minor() == 0) || v.major() == 0 {
            return false;
        }
        !self.newer_than(limit)
    }

    /// `isCompatibleWithCurrentCompilerVersion`.
    pub fn is_compatible_with_current_compiler_version(&self) -> bool {
        let instance = Self::instance();
        let limit = if self.is_strict_semantics {
            instance
        } else {
            instance.next()
        };
        self.is_compatible_internal(&limit)
    }

    /// `isCompatible(metadataVersionFromLanguageVersion)`.
    pub fn is_compatible(&self, metadata_version_from_language_version: &MetadataVersion) -> bool {
        let limit = metadata_version_from_language_version
            .last_supported_version_with_this_language_version(self.is_strict_semantics);
        self.is_compatible_internal(&limit)
    }
}

impl fmt::Display for MetadataVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.version.fmt(f)
    }
}

/// Version of the `.kotlin_builtins` format.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct BuiltInsBinaryVersion(pub BinaryVersion);

impl BuiltInsBinaryVersion {
    pub const INSTANCE: [i32; 3] = [1, 0, 7];

    pub fn is_compatible_with_current_compiler_version(&self) -> bool {
        self.0
            .is_compatible_to(&BinaryVersion::new(Self::INSTANCE.to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_compatibility() {
        let v = |n: &[i32]| MetadataVersion::new(n.to_vec(), false);
        assert!(v(&[1, 9, 0]).is_compatible_with_current_compiler_version());
        assert!(v(&[2, 6, 0]).is_compatible_with_current_compiler_version());
        assert!(!v(&[2, 7, 0]).is_compatible_with_current_compiler_version());
        assert!(!v(&[1, 0, 0]).is_compatible_with_current_compiler_version());
        assert!(!MetadataVersion::new(vec![2, 6, 0], true)
            .is_compatible_with_current_compiler_version());
        assert_eq!(v(&[1, 9, 3]).next().version.numbers, [2, 0, 0]);
        assert!(v(&[2, 8, 1]).is_compatible(&v(&[2, 8, 0])));
        assert!(!v(&[2, 9, 0]).is_compatible(&v(&[2, 8, 0])));
        assert!(v(&[2, 6, 0]).is_compatible(&v(&[2, 1, 0])));
        assert!(is_kotlin_1_4_or_later(&BinaryVersion::new(vec![1, 4, 0])));
        assert!(!is_kotlin_1_4_or_later(&BinaryVersion::new(vec![1, 1, 16])));
        assert_eq!(BinaryVersion::new(vec![1, 2]).to_string(), "1.2");
    }
}
