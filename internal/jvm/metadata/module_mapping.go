package metadata

// Port of ModuleMapping.kt and BinaryModuleData.kt (Kotlin project, core/metadata.jvm, Apache
// License 2.0): .kotlin_module files. Unlike the Rust port, loading follows
// loadModuleMapping's options, including its metadata version check (deviation R6 of
// docs/GO_REWRITE.md).

import (
	"encoding/binary"
	"strings"

	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
)

const (
	MappingFileExt                     = "kotlin_module"
	StrictMetadataVersionSemanticsFlag = 1
)

// PackageParts is the parts of one package, in insertion order (Kotlin's linkedMapOf).
type PackageParts struct {
	PackageFqName string
	parts         []partFacade
	index         map[string]int
	MetadataParts []string
}

type partFacade struct {
	part   string
	facade string
	has    bool
}

func newPackageParts(fq string) *PackageParts {
	return &PackageParts{PackageFqName: fq, index: map[string]int{}}
}

func (p *PackageParts) addPart(part, facade string, hasFacade bool) {
	if i, ok := p.index[part]; ok {
		p.parts[i].facade, p.parts[i].has = facade, hasFacade
		return
	}
	p.index[part] = len(p.parts)
	p.parts = append(p.parts, partFacade{part, facade, hasFacade})
}

func (p *PackageParts) addMetadataPart(short string) {
	for _, s := range p.MetadataParts {
		if s == short {
			return
		}
	}
	p.MetadataParts = append(p.MetadataParts, short)
}

// Parts is the JVM internal names of the package parts.
func (p *PackageParts) Parts() []string {
	out := make([]string, len(p.parts))
	for i, x := range p.parts {
		out[i] = x.part
	}
	return out
}

// MultifileFacadeName is the facade of a multifile part.
func (p *PackageParts) MultifileFacadeName(part string) (string, bool) {
	i, ok := p.index[part]
	if !ok || !p.parts[i].has {
		return "", false
	}
	return p.parts[i].facade, true
}

// ModuleMappingStatus is the outcome of loadModuleMapping.
type ModuleMappingStatus uint8

const (
	ModuleLoaded ModuleMappingStatus = iota
	// ModuleEmpty: the version is incompatible (and the check is not skipped).
	ModuleEmpty
	// ModuleCorrupted: the version header is unreadable.
	ModuleCorrupted
)

// ModuleMapping is a loaded .kotlin_module.
type ModuleMapping struct {
	Status   ModuleMappingStatus
	Version  MetadataVersion
	Packages []*PackageParts
	index    map[string]int
	Module   *proto.Module
	// Annotations are the qualified class names of the module annotations.
	Annotations  []string
	NameResolver *NameResolverImpl
}

func (m *ModuleMapping) FindPackageParts(fq string) (*PackageParts, bool) {
	i, ok := m.index[fq]
	if !ok {
		return nil, false
	}
	return m.Packages[i], true
}

// ModuleMappingOptions are the parameters of loadModuleMapping.
type ModuleMappingOptions struct {
	SkipMetadataVersionCheck  bool
	IsJvmPackageNameSupported bool
	// MetadataVersionFromLanguageVersion defaults to the compiler's MetadataVersion.INSTANCE.
	MetadataVersionFromLanguageVersion *MetadataVersion
	Compiler                           Compiler
}

func corruptedModule(what string) error { return &MetadataError{".kotlin_module: " + what} }

func internalNameOf(pkg, class string) string {
	if pkg == "" {
		return class
	}
	return strings.ReplaceAll(pkg, ".", "/") + "/" + class
}

func loadMultiFileFacadeInternalName(ids []int32, shortNames []string, index int, pkg string) (string, bool) {
	if index >= len(ids) {
		return "", false
	}
	id := ids[index] - 1
	if id < 0 || int(id) >= len(shortNames) {
		return "", false
	}
	return internalNameOf(pkg, shortNames[id]), true
}

// LoadModuleMapping is ModuleMapping.loadModuleMapping. A truncated version header is
// CORRUPTED upstream; here it is an error, like a malformed protobuf.
func LoadModuleMapping(data []byte, o ModuleMappingOptions) (*ModuleMapping, error) {
	if o.Compiler == (Compiler{}) {
		o.Compiler = Kotlinc2421
	}
	fromLV := o.Compiler.instance()
	if o.MetadataVersionFromLanguageVersion != nil {
		fromLV = *o.MetadataVersionFromLanguageVersion
	}
	pos := 0
	readInt := func() (int32, error) {
		if len(data)-pos < 4 {
			return 0, corruptedModule("truncated header")
		}
		v := int32(binary.BigEndian.Uint32(data[pos:]))
		pos += 4
		return v, nil
	}
	size, err := readInt()
	if err != nil {
		return nil, err
	}
	if size < 0 || size > MaxVersionLength {
		return nil, corruptedModule("invalid version length")
	}
	numbers := make([]int32, size)
	for i := range numbers {
		if numbers[i], err = readInt(); err != nil {
			return nil, err
		}
	}
	pre := NewMetadataVersion(numbers, false)
	if !o.SkipMetadataVersionCheck && !o.Compiler.IsCompatible(pre, fromLV) {
		return &ModuleMapping{Status: ModuleEmpty, Version: pre}, nil
	}
	// Since Kotlin 1.4, integer flags are written between the version and the proto.
	var flags int32
	if IsKotlin1Dot4OrLater(pre.Version) {
		if flags, err = readInt(); err != nil {
			return nil, err
		}
	}
	version := NewMetadataVersion(numbers, flags&StrictMetadataVersionSemanticsFlag != 0)
	if !o.SkipMetadataVersionCheck && !o.Compiler.IsCompatible(version, fromLV) {
		return &ModuleMapping{Status: ModuleEmpty, Version: version}, nil
	}
	module, err := proto.Parse[proto.Module](data[pos:], false)
	if err != nil {
		return nil, err
	}
	m := &ModuleMapping{Version: version, Module: module, index: map[string]int{}}
	getOrPut := func(name string) *PackageParts {
		if i, ok := m.index[name]; ok {
			return m.Packages[i]
		}
		m.index[name] = len(m.Packages)
		p := newPackageParts(name)
		m.Packages = append(m.Packages, p)
		return p
	}
	for i := range module.PackageParts {
		pp := &module.PackageParts[i]
		fq := pp.PackageFqName
		parts := getOrPut(fq)
		for index, short := range pp.ShortClassName {
			f, ok := loadMultiFileFacadeInternalName(pp.MultifileFacadeShortNameId, pp.MultifileFacadeShortName, index, fq)
			parts.addPart(internalNameOf(fq, short), f, ok)
		}
		if !o.IsJvmPackageNameSupported {
			continue
		}
		ids := pp.ClassWithJvmPackageNamePackageId
		for index, short := range pp.ClassWithJvmPackageNameShortName {
			var packageID int32
			switch {
			case index < len(ids):
				packageID = ids[index]
			case len(ids) > 0:
				packageID = ids[len(ids)-1]
			default:
				continue
			}
			if packageID < 0 || int(packageID) >= len(module.JvmPackageName) {
				continue
			}
			jvmPackage := module.JvmPackageName[packageID]
			f, ok := loadMultiFileFacadeInternalName(pp.ClassWithJvmPackageNameMultifileFacadeShortNameId, pp.MultifileFacadeShortName, index, jvmPackage)
			parts.addPart(internalNameOf(jvmPackage, short), f, ok)
		}
	}
	for i := range module.MetadataParts {
		mp := &module.MetadataParts[i]
		parts := getOrPut(mp.PackageFqName)
		for _, short := range mp.ShortClassName {
			parts.addMetadataPart(short)
		}
	}
	m.NameResolver = &NameResolverImpl{Strings: orEmpty(module.StringTable), QualifiedNames: orEmptyQ(module.QualifiedNameTable)}
	for i := range module.Annotation {
		name, err := m.NameResolver.QualifiedClassName(module.Annotation[i].Id)
		if err != nil {
			return nil, err
		}
		m.Annotations = append(m.Annotations, name)
	}
	return m, nil
}

func orEmpty(t *proto.StringTable) *proto.StringTable {
	if t == nil {
		return &proto.StringTable{}
	}
	return t
}

func orEmptyQ(t *proto.QualifiedNameTable) *proto.QualifiedNameTable {
	if t == nil {
		return &proto.QualifiedNameTable{}
	}
	return t
}
