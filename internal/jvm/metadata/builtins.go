package metadata

// Port of readPackageFragment.kt and BuiltInsBinaryVersion.readFrom (Kotlin project, Apache
// License 2.0): .kotlin_builtins files. The fragment is decoded regardless of version
// compatibility, which is reported alongside (BuiltInsVersionCompatible).

import (
	"encoding/binary"

	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
)

const BuiltinsFileExt = "kotlin_builtins"

type BuiltInsPackageFragment struct {
	Version  BinaryVersion
	Fragment *proto.PackageFragment
}

// BuiltInsVersionCompatible is BuiltInsBinaryVersion.isCompatibleWithCurrentCompilerVersion.
func (b *BuiltInsPackageFragment) BuiltInsVersionCompatible() bool {
	return b.Version.IsCompatibleTo(BuiltInsBinaryVersionInstance)
}

func ParseBuiltIns(data []byte) (*BuiltInsPackageFragment, error) {
	bad := func(what string) error { return &MetadataError{".kotlin_builtins: " + what} }
	readInt := func(pos int) (int32, error) {
		if pos < 0 || len(data)-pos < 4 {
			return 0, bad("truncated version")
		}
		return int32(binary.BigEndian.Uint32(data[pos:])), nil
	}
	size, err := readInt(0)
	if err != nil {
		return nil, err
	}
	if size < 0 || size > MaxVersionLength {
		return nil, bad("invalid version length")
	}
	numbers := make([]int32, size)
	for i := range numbers {
		if numbers[i], err = readInt(4 + 4*i); err != nil {
			return nil, err
		}
	}
	start := 4 + 4*int(size)
	if start > len(data) {
		start = len(data)
	}
	f, err := proto.Parse[proto.PackageFragment](data[start:], false)
	if err != nil {
		return nil, err
	}
	return &BuiltInsPackageFragment{Version: BinaryVersion{numbers}, Fragment: f}, nil
}

func (b *BuiltInsPackageFragment) NameResolver() *NameResolverImpl {
	return &NameResolverImpl{Strings: orEmpty(b.Fragment.Strings), QualifiedNames: orEmptyQ(b.Fragment.QualifiedNames)}
}
