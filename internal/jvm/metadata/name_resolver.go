package metadata

// Port of JvmNameResolverBase.kt, JvmNameResolver.kt and NameResolverImpl.kt (Kotlin project,
// Apache License 2.0) via crates/kestrel_jvm/src/metadata/name_resolver.rs. Record ranges are
// resolved by binary search instead of being expanded into a list; out-of-range indices are
// errors (kotlinc would throw).

import (
	"fmt"
	"slices"
	"sort"
	"strings"
	"unicode/utf16"
	"unicode/utf8"

	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
)

// NameResolver resolves the string and class-name indices of a metadata message.
type NameResolver interface {
	String(index int32) (string, error)
	QualifiedClassName(index int32) (string, error)
	IsLocalClassName(index int32) (bool, error)
}

// PredefinedStrings is JvmNameResolverBase.PREDEFINED_STRINGS.
var PredefinedStrings = [...]string{
	"kotlin/Any", "kotlin/Nothing", "kotlin/Unit", "kotlin/Throwable", "kotlin/Number", "kotlin/Byte",
	"kotlin/Double", "kotlin/Float", "kotlin/Int", "kotlin/Long", "kotlin/Short", "kotlin/Boolean",
	"kotlin/Char", "kotlin/CharSequence", "kotlin/String", "kotlin/Comparable", "kotlin/Enum",
	"kotlin/Array", "kotlin/ByteArray", "kotlin/DoubleArray", "kotlin/FloatArray", "kotlin/IntArray",
	"kotlin/LongArray", "kotlin/ShortArray", "kotlin/BooleanArray", "kotlin/CharArray",
	"kotlin/Cloneable", "kotlin/Annotation", "kotlin/collections/Iterable",
	"kotlin/collections/MutableIterable", "kotlin/collections/Collection",
	"kotlin/collections/MutableCollection", "kotlin/collections/List",
	"kotlin/collections/MutableList", "kotlin/collections/Set", "kotlin/collections/MutableSet",
	"kotlin/collections/Map", "kotlin/collections/MutableMap", "kotlin/collections/Map.Entry",
	"kotlin/collections/MutableMap.MutableEntry", "kotlin/collections/Iterator",
	"kotlin/collections/MutableIterator", "kotlin/collections/ListIterator",
	"kotlin/collections/MutableListIterator",
}

// MetadataError is malformed Kotlin metadata.
type MetadataError struct{ Reason string }

func (e *MetadataError) Error() string { return "malformed Kotlin metadata: " + e.Reason }

func indexError(what string, index int32) error {
	return &MetadataError{fmt.Sprintf("%s index %d out of range", what, index)}
}

// JvmNameResolver resolves against d2 and the proto.StringTableTypes of d1.
type JvmNameResolver struct {
	Strings    []string
	Types      *proto.StringTableTypes
	recordEnds []uint64
	localNames []int32
}

func NewJvmNameResolver(types *proto.StringTableTypes, strs []string) *JvmNameResolver {
	ends := make([]uint64, len(types.Record))
	var end uint64
	for i := range types.Record {
		end += uint64(max(types.Record[i].RangeOrDefault(), 0))
		ends[i] = end
	}
	local := slices.Clone(types.LocalName)
	slices.Sort(local)
	local = slices.Compact(local)
	return &JvmNameResolver{Strings: strs, Types: types, recordEnds: ends, localNames: local}
}

func (n *JvmNameResolver) record(index int32) (*proto.StringTableRecord, error) {
	if index < 0 {
		return nil, indexError("string", index)
	}
	i := uint64(index)
	r := sort.Search(len(n.recordEnds), func(k int) bool { return n.recordEnds[k] > i })
	if r >= len(n.Types.Record) {
		return nil, indexError("string record", index)
	}
	return &n.Types.Record[r], nil
}

func (n *JvmNameResolver) String(index int32) (string, error) {
	record, err := n.record(index)
	if err != nil {
		return "", err
	}
	var s string
	switch {
	case record.String.Set:
		s = record.String.V
	case record.PredefinedIndex.Set && record.PredefinedIndex.V >= 0 && int(record.PredefinedIndex.V) < len(PredefinedStrings):
		s = PredefinedStrings[record.PredefinedIndex.V]
	default:
		if int(index) >= len(n.Strings) {
			return "", indexError("d2 string", index)
		}
		s = n.Strings[index]
	}
	if len(record.SubstringIndex) >= 2 {
		begin, end := record.SubstringIndex[0], record.SubstringIndex[1]
		if 0 <= begin && begin <= end && int(end) <= utf16Len(s) {
			if s, err = utf16Substring(s, int(begin), int(end)); err != nil {
				return "", err
			}
		}
	}
	if len(record.ReplaceChar) >= 2 {
		from, err := javaChar(record.ReplaceChar[0])
		if err != nil {
			return "", err
		}
		to, err := javaChar(record.ReplaceChar[1])
		if err != nil {
			return "", err
		}
		if strings.ContainsRune(s, from) {
			s = strings.ReplaceAll(s, string(from), string(to))
		}
	}
	switch record.OperationOrDefault() {
	case proto.StringTableOperationInternalToClassId:
		if strings.IndexByte(s, '$') >= 0 {
			s = strings.ReplaceAll(s, "$", ".")
		}
	case proto.StringTableOperationDescToClassId:
		if l := utf16Len(s); l >= 2 {
			if s, err = utf16Substring(s, 1, l-1); err != nil {
				return "", err
			}
		}
		if strings.IndexByte(s, '$') >= 0 {
			s = strings.ReplaceAll(s, "$", ".")
		}
	}
	return s, nil
}

func (n *JvmNameResolver) QualifiedClassName(index int32) (string, error) { return n.String(index) }

func (n *JvmNameResolver) IsLocalClassName(index int32) (bool, error) {
	_, found := slices.BinarySearch(n.localNames, index)
	return found, nil
}

func javaChar(code int32) (rune, error) {
	c := rune(uint32(code) & 0xFFFF)
	if c >= 0xD800 && c <= 0xDFFF {
		return 0, &MetadataError{fmt.Sprintf("replace_char %d is a surrogate", code)}
	}
	return c, nil
}

func isASCII(s string) bool {
	for i := 0; i < len(s); i++ {
		if s[i] >= utf8.RuneSelf {
			return false
		}
	}
	return true
}

func utf16Len(s string) int {
	if isASCII(s) {
		return len(s)
	}
	n := 0
	for _, r := range s {
		if r >= 0x10000 {
			n += 2
		} else {
			n++
		}
	}
	return n
}

func utf16Substring(s string, begin, end int) (string, error) {
	if isASCII(s) {
		return s[begin:end], nil
	}
	units := utf16.Encode([]rune(s))[begin:end]
	if len(units) > 0 && (utf16.IsSurrogate(rune(units[0])) && units[0] >= 0xDC00 ||
		utf16.IsSurrogate(rune(units[len(units)-1])) && units[len(units)-1] < 0xDC00) {
		return "", &MetadataError{fmt.Sprintf("substring [%d, %d) splits a surrogate pair in %q", begin, end, s)}
	}
	return string(utf16.Decode(units)), nil
}

// NameResolverImpl resolves against a proto.StringTable and a proto.QualifiedNameTable (.kotlin_module,
// .kotlin_builtins).
type NameResolverImpl struct {
	Strings        *proto.StringTable
	QualifiedNames *proto.QualifiedNameTable
}

func (n *NameResolverImpl) getString(index int32) (string, error) {
	if index < 0 || int(index) >= len(n.Strings.String) {
		return "", indexError("string table", index)
	}
	return n.Strings.String[index], nil
}

type traversed struct {
	pkg, relative []string
	local         bool
}

func (n *NameResolverImpl) traverse(start int32) (traversed, error) {
	var t traversed
	index, steps := start, 0
	for index != -1 {
		steps++
		if steps > len(n.QualifiedNames.QualifiedName) {
			return t, &MetadataError{fmt.Sprintf("cycle in qualified name table at %d", start)}
		}
		if index < 0 || int(index) >= len(n.QualifiedNames.QualifiedName) {
			return t, indexError("qualified name", index)
		}
		p := &n.QualifiedNames.QualifiedName[index]
		short, err := n.getString(p.ShortName)
		if err != nil {
			return t, err
		}
		switch p.KindOrDefault() {
		case proto.QualifiedNameKindClass:
			t.relative = append(t.relative, short)
		case proto.QualifiedNameKindPackage:
			t.pkg = append(t.pkg, short)
		case proto.QualifiedNameKindLocal:
			t.relative = append(t.relative, short)
			t.local = true
		}
		index = p.ParentQualifiedNameOrDefault()
	}
	slices.Reverse(t.pkg)
	slices.Reverse(t.relative)
	return t, nil
}

func (n *NameResolverImpl) PackageFqName(index int32) (string, error) {
	t, err := n.traverse(index)
	if err != nil {
		return "", err
	}
	return strings.Join(t.pkg, "."), nil
}

func (n *NameResolverImpl) String(index int32) (string, error) { return n.getString(index) }

func (n *NameResolverImpl) QualifiedClassName(index int32) (string, error) {
	t, err := n.traverse(index)
	if err != nil {
		return "", err
	}
	name := strings.Join(t.relative, ".")
	if len(t.pkg) == 0 {
		return name, nil
	}
	return strings.Join(t.pkg, "/") + "/" + name, nil
}

func (n *NameResolverImpl) IsLocalClassName(index int32) (bool, error) {
	t, err := n.traverse(index)
	return t.local, err
}
