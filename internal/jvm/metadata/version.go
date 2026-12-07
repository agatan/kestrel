package metadata

// Port of BinaryVersion.kt, MetadataVersion.kt and BuiltInsBinaryVersion.kt (Kotlin project,
// core/metadata, Apache License 2.0) via crates/kestrel_jvm/src/metadata/version.rs.

import (
	"strconv"
	"strings"
)

// MaxVersionLength: version arrays longer than this are rejected as corrupt.
const MaxVersionLength = 1024

const unknownVersion = -1

// BinaryVersion is a major.minor.patch[.rest] version as stored in binaries.
type BinaryVersion struct {
	Numbers []int32 `rs:"numbers"`
}

func (v BinaryVersion) at(i int) int32 {
	if i < len(v.Numbers) {
		return v.Numbers[i]
	}
	return unknownVersion
}

func (v BinaryVersion) Major() int32 { return v.at(0) }
func (v BinaryVersion) Minor() int32 { return v.at(1) }
func (v BinaryVersion) Patch() int32 { return v.at(2) }

func cmp3(a, b [3]int32) int {
	for i := range a {
		if a[i] != b[i] {
			if a[i] < b[i] {
				return -1
			}
			return 1
		}
	}
	return 0
}

func (v BinaryVersion) triple() [3]int32 { return [3]int32{v.Major(), v.Minor(), v.Patch()} }

func (v BinaryVersion) IsAtLeast(major, minor, patch int32) bool {
	return cmp3(v.triple(), [3]int32{major, minor, patch}) >= 0
}

func (v BinaryVersion) IsAtMost(major, minor, patch int32) bool {
	return cmp3(v.triple(), [3]int32{major, minor, patch}) <= 0
}

// IsCompatibleTo is BinaryVersion.isCompatibleTo: same major (0 requires the same minor), not a
// newer minor.
func (v BinaryVersion) IsCompatibleTo(ours BinaryVersion) bool {
	if v.Major() == 0 {
		return ours.Major() == 0 && v.Minor() == ours.Minor()
	}
	return v.Major() == ours.Major() && v.Minor() <= ours.Minor()
}

func (v BinaryVersion) String() string {
	var parts []string
	for _, n := range v.Numbers {
		if n == unknownVersion {
			break
		}
		parts = append(parts, strconv.Itoa(int(n)))
	}
	if len(parts) == 0 {
		return "unknown"
	}
	return strings.Join(parts, ".")
}

// IsKotlin1Dot4OrLater: since 1.4, .kotlin_module stores flags after the version.
func IsKotlin1Dot4OrLater(v BinaryVersion) bool {
	return (v.Major() == 1 && v.Minor() >= 4) || v.Major() > 1
}

// MetadataVersion is @Metadata.mv or the .kotlin_module header. Since 1.4 its major/minor track
// the compiler version.
type MetadataVersion struct {
	Version           BinaryVersion `rs:"version"`
	IsStrictSemantics bool          `rs:"is_strict_semantics"`
}

func NewMetadataVersion(numbers []int32, strict bool) MetadataVersion {
	return MetadataVersion{BinaryVersion{numbers}, strict}
}

// Compiler is the compiler whose metadata reading rules apply: MetadataVersion.INSTANCE.
type Compiler struct {
	Instance [3]int32
}

// Kotlinc2421 is kotlinc 2.4.21 (MetadataVersion.INSTANCE = 2.4.0), the default.
var Kotlinc2421 = Compiler{Instance: [3]int32{2, 4, 0}}

// RustOracle reproduces the Rust kestrel (MetadataVersion::INSTANCE = 2.5.0, deviation R5 of
// docs/GO_REWRITE.md); only the differential tests use it.
var RustOracle = Compiler{Instance: [3]int32{2, 5, 0}}

func (c Compiler) instance() MetadataVersion {
	return NewMetadataVersion(c.Instance[:], false)
}

// Next is MetadataVersion.next().
func (v MetadataVersion) Next() MetadataVersion {
	if v.Version.Major() == 1 && v.Version.Minor() == 9 {
		return NewMetadataVersion([]int32{2, 0, 0}, false)
	}
	return NewMetadataVersion([]int32{v.Version.Major(), v.Version.Minor() + 1, 0}, false)
}

func (v MetadataVersion) newerThan(o MetadataVersion) bool {
	a, b := v.Version, o.Version
	return a.Major() > b.Major() || (a.Major() == b.Major() && a.Minor() > b.Minor())
}

func (c Compiler) lastSupportedVersionWithThisLanguageVersion(v MetadataVersion, strict bool) MetadataVersion {
	forward := c.instance()
	if !strict {
		forward = forward.Next()
	}
	if forward.newerThan(v) {
		return forward
	}
	return v
}

func (v MetadataVersion) isCompatibleInternal(limit MetadataVersion) bool {
	// 1.0 is pre-Kotlin-1.0 metadata; 0.* likewise.
	if (v.Version.Major() == 1 && v.Version.Minor() == 0) || v.Version.Major() == 0 {
		return false
	}
	return !v.newerThan(limit)
}

// IsCompatibleWithCurrentCompilerVersion is isCompatibleWithCurrentCompilerVersion for compiler c.
func (c Compiler) IsCompatibleWithCurrentCompilerVersion(v MetadataVersion) bool {
	limit := c.instance()
	if !v.IsStrictSemantics {
		limit = limit.Next()
	}
	return v.isCompatibleInternal(limit)
}

// IsCompatible is isCompatible(metadataVersionFromLanguageVersion) for compiler c.
func (c Compiler) IsCompatible(v, fromLanguageVersion MetadataVersion) bool {
	return v.isCompatibleInternal(c.lastSupportedVersionWithThisLanguageVersion(fromLanguageVersion, v.IsStrictSemantics))
}

func (v MetadataVersion) String() string { return v.Version.String() }

// BuiltInsBinaryVersionInstance is BuiltInsBinaryVersion.INSTANCE.
var BuiltInsBinaryVersionInstance = BinaryVersion{[]int32{1, 0, 7}}
