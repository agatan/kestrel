package metadata

// @kotlin.Metadata headers, following ReadKotlinClassHeaderAnnotationVisitor (Kotlin project,
// core/deserialization.common.jvm, Apache License 2.0) via crates/kestrel_jvm/src/metadata/mod.rs:
// k and mv must be present, empty xs / pn mean absent, and for an incompatible metadata version
// d1 moves to IncompatibleData. Pre-1.0 kotlin.jvm.internal.Kotlin* headers are not supported.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/jvm/classfile"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/rsdebug"
)

const MetadataDesc = "Lkotlin/Metadata;"

// @Metadata.xi bits (JvmAnnotationNames).
const (
	MetadataMultifilePartsInheritFlag  = 1 << 0
	MetadataPreReleaseFlag             = 1 << 1
	MetadataScriptFlag                 = 1 << 2
	MetadataStrictVersionSemanticsFlag = 1 << 3
	MetadataJvmIrFlag                  = 1 << 4
	MetadataJvmIrStableAbiFlag         = 1 << 5
	MetadataFirFlag                    = 1 << 6
	MetadataPublicAbiFlag              = 1 << 7
)

// KotlinClassKind is KotlinClassHeader.Kind (the k argument).
type KotlinClassKind uint8

const (
	KindUnknown KotlinClassKind = iota
	KindClass
	KindFileFacade
	KindSyntheticClass
	KindMultifileClass
	KindMultifileClassPart
)

var kindNames = [...]string{"Unknown", "Class", "FileFacade", "SyntheticClass", "MultifileClass", "MultifileClassPart"}

func (k KotlinClassKind) RustDebug(p *rsdebug.Printer) { p.Str(kindNames[k]) }
func (k KotlinClassKind) String() string               { return kindNames[k] }

func kindFromID(id int32) KotlinClassKind {
	if id >= 1 && id <= 5 {
		return KotlinClassKind(id)
	}
	return KindUnknown
}

func (k KotlinClassKind) shouldHaveData() bool {
	return k == KindClass || k == KindFileFacade || k == KindMultifileClassPart
}

// KotlinClassHeader is @kotlin.Metadata as kotlinc interprets it.
type KotlinClassHeader struct {
	Kind             KotlinClassKind       `rs:"kind"`
	MetadataVersion  MetadataVersion       `rs:"metadata_version"`
	Data             rsdebug.Opt[[]string] `rs:"data"`              // d1 when compatible
	IncompatibleData rsdebug.Opt[[]string] `rs:"incompatible_data"` // d1 when incompatible
	Strings          rsdebug.Opt[[]string] `rs:"strings"`           // d2
	ExtraString      rsdebug.Opt[string]   `rs:"extra_string"`      // xs (non-empty)
	ExtraInt         int32                 `rs:"extra_int"`         // xi
	PackageName      rsdebug.Opt[string]   `rs:"package_name"`      // pn (non-empty)
}

func stringArray(v *classfile.ElementValue) ([]string, bool) {
	if v.Kind != classfile.EVArray {
		return nil, false
	}
	out := make([]string, 0, len(v.Array))
	for i := range v.Array {
		if v.Array[i].Kind == classfile.EVString {
			out = append(out, v.Array[i].S)
		}
	}
	return out, true
}

// intArray: mv is only recognised as a non-empty int[] (ASM delivers empty arrays differently).
func intArray(v *classfile.ElementValue) ([]int32, bool) {
	if v.Kind != classfile.EVArray || len(v.Array) == 0 {
		return nil, false
	}
	out := make([]int32, len(v.Array))
	for i := range v.Array {
		if v.Array[i].Kind != classfile.EVInt {
			return nil, false
		}
		out[i] = int32(v.Array[i].I)
	}
	return out, true
}

// ReadHeader reads the header of a class against the compiler's own metadata version: false
// when the class has no usable Kotlin header (a Java class for kotlinc).
func (c Compiler) ReadHeader(class *classfile.ClassFile) (*KotlinClassHeader, bool) {
	return c.ReadHeaderWith(class, c.instance())
}

// ReadHeaderWith is createHeader(metadataVersionFromLanguageVersion).
func (c Compiler) ReadHeaderWith(class *classfile.ClassFile, fromLV MetadataVersion) (*KotlinClassHeader, bool) {
	a, ok := class.Annotations.Find(MetadataDesc)
	if !ok {
		return nil, false
	}
	return c.HeaderFromAnnotation(a, fromLV)
}

func (c Compiler) HeaderFromAnnotation(a *classfile.Annotation, fromLV MetadataVersion) (*KotlinClassHeader, bool) {
	var (
		kind    rsdebug.Opt[KotlinClassKind]
		version []int32
		hasVer  bool
		data    rsdebug.Opt[[]string]
		strs    rsdebug.Opt[[]string]
		xs, pn  rsdebug.Opt[string]
		xi      int32
	)
	for i := range a.Elements {
		name, v := a.Elements[i].Name, &a.Elements[i].Value
		switch name {
		case "k":
			if v.Kind == classfile.EVInt {
				kind = rsdebug.Some(kindFromID(int32(v.I)))
			}
		case "mv":
			if n, ok := intArray(v); ok {
				version, hasVer = n, true
			}
		case "d1":
			if s, ok := stringArray(v); ok {
				data = rsdebug.Some(s)
			}
		case "d2":
			if s, ok := stringArray(v); ok {
				strs = rsdebug.Some(s)
			}
		case "xs":
			if v.Kind == classfile.EVString && v.S != "" {
				xs = rsdebug.Some(v.S)
			}
		case "xi":
			if v.Kind == classfile.EVInt {
				xi = int32(v.I)
			}
		case "pn":
			if v.Kind == classfile.EVString && v.S != "" {
				pn = rsdebug.Some(v.S)
			}
		}
	}
	if !kind.Set || !hasVer {
		return nil, false
	}
	mv := NewMetadataVersion(version, xi&MetadataStrictVersionSemanticsFlag != 0)
	h := &KotlinClassHeader{Kind: kind.V, MetadataVersion: mv, Strings: strs, ExtraString: xs, ExtraInt: xi, PackageName: pn}
	switch {
	case !c.IsCompatible(mv, fromLV):
		h.IncompatibleData = data
	case kind.V.shouldHaveData() && !data.Set:
		return nil, false
	default:
		h.Data = data
	}
	return h, true
}

func (h *KotlinClassHeader) IsCompatible() bool { return !h.IncompatibleData.Set }

// MultifileClassName is the facade of a multifile class part (xs).
func (h *KotlinClassHeader) MultifileClassName() (string, bool) {
	if h.Kind != KindMultifileClassPart {
		return "", false
	}
	return h.ExtraString.V, h.ExtraString.Set
}

// MultifilePartNames is the parts of a multifile facade (d1).
func (h *KotlinClassHeader) MultifilePartNames() []string {
	if h.Kind == KindMultifileClass && h.Data.Set {
		return h.Data.V
	}
	return nil
}

func (h *KotlinClassHeader) IsMultifileInheriting() bool {
	return h.ExtraInt&MetadataMultifilePartsInheritFlag != 0
}
func (h *KotlinClassHeader) IsPreRelease() bool { return h.ExtraInt&MetadataPreReleaseFlag != 0 }
func (h *KotlinClassHeader) IsScript() bool     { return h.ExtraInt&MetadataScriptFlag != 0 }
func (h *KotlinClassHeader) IsUnstableJvmIrBinary() bool {
	return h.ExtraInt&MetadataJvmIrFlag != 0 && h.ExtraInt&MetadataJvmIrStableAbiFlag == 0
}
func (h *KotlinClassHeader) IsCompiledByFir() bool { return h.ExtraInt&MetadataFirFlag != 0 }
func (h *KotlinClassHeader) IsPublicAbi() bool     { return h.ExtraInt&MetadataPublicAbiFlag != 0 }

// KotlinMetadata is the decoded content of a Kotlin class file, by header kind: Class for
// KindClass, Package for FileFacade and MultifileClassPart, Lambda (may be nil) for synthetic
// classes, PartClassNames for multifile facades.
type KotlinMetadata struct {
	Kind            KotlinClassKind
	NameResolver    *JvmNameResolver
	Class           *proto.Class
	Package         *proto.Package
	Lambda          *proto.Function
	PartClassNames  []string
	FacadeClassName rsdebug.Opt[string]
}

// Decode decodes d1/d2 (or the incompatible d1: protobuf decoding does not depend on the
// version; compatibility is a separate decision, see IsCompatible).
func (h *KotlinClassHeader) Decode() (*KotlinMetadata, error) {
	data := h.Data
	if !data.Set {
		data = h.IncompatibleData
	}
	var strs []string
	if h.Strings.Set {
		strs = h.Strings.V
	}
	// d1 = delimited StringTableTypes, then the message itself.
	read := func(d1 []string) (*JvmNameResolver, []byte, error) {
		b, err := DecodeBytes(d1)
		if err != nil {
			return nil, nil, err
		}
		types, rest, err := proto.ParseDelimited[proto.StringTableTypes](b)
		if err != nil {
			return nil, nil, err
		}
		return NewJvmNameResolver(types, strs), rest, nil
	}
	m := &KotlinMetadata{Kind: h.Kind}
	missing := func() error { return &MetadataError{fmt.Sprintf("%s metadata without d1", h.Kind)} }
	var err error
	switch h.Kind {
	case KindClass:
		if !data.Set {
			return nil, missing()
		}
		var rest []byte
		if m.NameResolver, rest, err = read(data.V); err != nil {
			return nil, err
		}
		m.Class, err = proto.Parse[proto.Class](rest, true)
	case KindFileFacade, KindMultifileClassPart:
		if !data.Set {
			return nil, missing()
		}
		var rest []byte
		if m.NameResolver, rest, err = read(data.V); err != nil {
			return nil, err
		}
		m.Package, err = proto.Parse[proto.Package](rest, true)
		if h.Kind == KindMultifileClassPart {
			m.FacadeClassName = h.ExtraString
		}
	case KindSyntheticClass:
		if data.Set && len(data.V) > 0 {
			var rest []byte
			if m.NameResolver, rest, err = read(data.V); err != nil {
				return nil, err
			}
			m.Lambda, err = proto.Parse[proto.Function](rest, true)
		}
	case KindMultifileClass:
		if data.Set {
			m.PartClassNames = data.V
		}
	}
	if err != nil {
		return nil, err
	}
	return m, nil
}
