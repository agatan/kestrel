package sema

// Names, fully qualified names and class ids (org.jetbrains.kotlin.name; port of
// crates/kestrel_sema/src/name.rs). All are interned uint32 handles: comparison and hashing are
// integer operations.

import (
	"strings"
	"sync/atomic"
)

// Name is an identifier or special name (`<init>`, `<anonymous>`, ...). The zero Name is
// "no name"; the empty name is KnownEmpty.
type Name uint32

var names = func() *Interner[string, string] {
	in := NewInterner[string, string]()
	for i, s := range knownNames {
		if id := in.Intern(s, func() string { return s }); id != uint32(i)+firstIndex {
			panic("sema: known names out of order")
		}
	}
	return in
}()

// NewName interns s. The interner keeps its own copy as the key: s may alias a buffer that is
// reused afterwards (zero-copy class file strings).
func NewName(s string) Name {
	if id, ok := names.Lookup(s); ok {
		return Name(id)
	}
	c := strings.Clone(s)
	return Name(names.Intern(c, func() string { return c }))
}

// Identifier is Name.identifier: strips the backticks of an escaped identifier.
func Identifier(s string) Name {
	if len(s) >= 2 && s[0] == '`' && s[len(s)-1] == '`' {
		s = s[1 : len(s)-1]
	}
	return NewName(s)
}

func (n Name) String() string  { return *names.Get(uint32(n)) }
func (n Name) IsSpecial() bool { return strings.HasPrefix(n.String(), "<") }

// Well-known names, interned first in this order (KnownEmpty is id 1).
var knownNames = [...]string{
	"", "<init>", "<anonymous>", "<no name provided>", "<this>", "<iterator>", "<unary>", "<unary-result>",
	"<destruct>", "<elvis>", "<local>", "<unused var>", "no_name_in_PSI_3d19d79d_1ba9_4cd0_b7f5_b46aa3cd5d40",
	"<root package>", "Companion", "kotlin", "collections", "it", "field", "value", "invoke", "iterator", "next",
	"hasNext", "get", "set", "contains", "equals", "hashCode", "toString", "compareTo", "rangeTo", "rangeUntil",
	"plus", "minus", "times", "div", "rem", "mod", "unaryPlus", "unaryMinus", "not", "inc", "dec", "plusAssign",
	"minusAssign", "timesAssign", "divAssign", "remAssign", "and", "or", "getValue", "setValue", "provideDelegate",
	"component1", "copy", "values", "valueOf", "entries", "ordinal", "name", "length", "size", "Any", "Nothing",
	"Unit", "String", "clone", "of", "<lambda>", "<receiver>", "<when-subject>", "<set-?>", "Array", "Enum",
}

const (
	KnownEmpty Name = iota + firstIndex
	KnownInit
	KnownAnonymous
	KnownNoNameProvided
	KnownThis
	KnownIteratorVar
	KnownUnary
	KnownUnaryResult
	KnownDestruct
	KnownElvisLHS
	KnownLocal
	KnownUnderscoreForUnusedVar
	KnownSafeIdentifierForNoName
	KnownRootPackage
	KnownDefaultNameForCompanionObject
	KnownKotlin
	KnownCollections
	KnownIt
	KnownField
	KnownValue
	KnownInvoke
	KnownIterator
	KnownNext
	KnownHasNext
	KnownGet
	KnownSet
	KnownContains
	KnownEquals
	KnownHashCode
	KnownToString
	KnownCompareTo
	KnownRangeTo
	KnownRangeUntil
	KnownPlus
	KnownMinus
	KnownTimes
	KnownDiv
	KnownRem
	KnownMod
	KnownUnaryPlus
	KnownUnaryMinus
	KnownNot
	KnownInc
	KnownDec
	KnownPlusAssign
	KnownMinusAssign
	KnownTimesAssign
	KnownDivAssign
	KnownRemAssign
	KnownAnd
	KnownOr
	KnownGetValue
	KnownSetValue
	KnownProvideDelegate
	KnownComponent1
	KnownCopy
	KnownValues
	KnownValueOf
	KnownEntries
	KnownOrdinal
	KnownName
	KnownLength
	KnownSize
	KnownAny
	KnownNothing
	KnownUnit
	KnownString
	KnownClone
	KnownOf
	KnownLambda
	KnownReceiver
	KnownSubject
	KnownSetValueParameter
	KnownArray
	KnownEnum
	knownEnd
)

// ------------------------------------------------------------------------------- FqName

type fqKey struct {
	parent FqName
	last   Name
}

type fqData struct {
	parent FqName
	last   Name
	// The dotted and slash-separated texts, rendered on first use (not the identity).
	text, slashText atomic.Pointer[string]
}

// FqName is a fully qualified name (`a.b.C`); FqRoot is the empty name.
type FqName uint32

var fqNames = func() *Interner[fqKey, fqData] {
	in := NewInterner[fqKey, fqData]()
	if id := in.Intern(fqKey{0, KnownEmpty}, func() fqData { return fqData{} }); id != uint32(FqRoot) {
		panic("sema: root FqName id")
	}
	return in
}()

const FqRoot FqName = firstIndex

func (f FqName) Child(n Name) FqName {
	return FqName(fqNames.Intern(fqKey{f, n}, func() fqData { return fqData{parent: f, last: n} }))
}

func FqNameOf(segments ...Name) FqName {
	f := FqRoot
	for _, s := range segments {
		f = f.Child(s)
	}
	return f
}

// ParseFqName parses a dot-separated name; the empty string is the root.
func ParseFqName(s string) FqName {
	if s == "" {
		return FqRoot
	}
	f := FqRoot
	for part := range strings.SplitSeq(s, ".") {
		f = f.Child(NewName(part))
	}
	return f
}

func (f FqName) IsRoot() bool { return f == FqRoot }

// Parent is the parent name; false for the root.
func (f FqName) Parent() (FqName, bool) {
	if f.IsRoot() {
		return 0, false
	}
	return fqNames.Get(uint32(f)).parent, true
}

// ShortName is the last segment; it panics on the root.
func (f FqName) ShortName() Name {
	if f.IsRoot() {
		panic("sema: root FqName has no short name")
	}
	return fqNames.Get(uint32(f)).last
}

// FirstSegment is the first segment; it panics on the root.
func (f FqName) FirstSegment() Name {
	if f.IsRoot() {
		panic("sema: root FqName has no segments")
	}
	for {
		d := fqNames.Get(uint32(f))
		if d.parent.IsRoot() {
			return d.last
		}
		f = d.parent
	}
}

func (f FqName) Segments() []Name {
	var v []Name
	for cur := f; !cur.IsRoot(); cur = fqNames.Get(uint32(cur)).parent {
		v = append(v, fqNames.Get(uint32(cur)).last)
	}
	for i, j := 0, len(v)-1; i < j; i, j = i+1, j-1 {
		v[i], v[j] = v[j], v[i]
	}
	return v
}

func (f FqName) Depth() int {
	d := 0
	for cur := f; !cur.IsRoot(); cur = fqNames.Get(uint32(cur)).parent {
		d++
	}
	return d
}

// StartsWith reports whether prefix is f or one of its ancestors (segment-wise).
func (f FqName) StartsWith(prefix FqName) bool {
	for cur := f; ; {
		if cur == prefix {
			return true
		}
		p, ok := cur.Parent()
		if !ok {
			return false
		}
		cur = p
	}
}

// Concat appends the segments of rel.
func (f FqName) Concat(rel FqName) FqName {
	// Along rel's parent chain (no segment slice).
	if rel.IsRoot() {
		return f
	}
	parent, _ := rel.Parent()
	return f.Concat(parent).Child(rel.ShortName())
}

func (f FqName) String() string { return f.text(&fqNames.Get(uint32(f)).text, ".") }

// SlashString is the name with `/` separators (the package part of a class id).
func (f FqName) SlashString() string { return f.text(&fqNames.Get(uint32(f)).slashText, "/") }

func (f FqName) text(cache *atomic.Pointer[string], sep string) string {
	if f == 0 {
		// The zero name (none) is its own parent: it is not rendered recursively.
		return "<no name>"
	}
	if s := cache.Load(); s != nil {
		return *s
	}
	var s string
	if p, ok := f.Parent(); ok {
		last := fqNames.Get(uint32(f)).last.String()
		if p.IsRoot() {
			s = last
		} else if sep == "." {
			s = p.String() + sep + last
		} else {
			s = p.SlashString() + sep + last
		}
	}
	cache.Store(&s)
	return s
}

// ------------------------------------------------------------------------------- ClassId

// ClassIdData is the identity of a class id.
type ClassIdData struct {
	Package, Relative FqName
	IsLocal           bool
	// LocalDisambiguator distinguishes local classes with the same name (upstream the lookup
	// tag of a local class holds its symbol); 0 for other classes.
	LocalDisambiguator uint32
}

var (
	classIDs          = NewInterner[ClassIdData, ClassIdData]()
	localClassCounter atomic.Uint32
)

// ClassId is org.jetbrains.kotlin.name.ClassId: package + (possibly nested) relative name.
// The zero ClassId is "none".
type ClassId uint32

func ClassIdOf(d ClassIdData) ClassId {
	return ClassId(classIDs.Intern(d, func() ClassIdData { return d }))
}

func NewClassId(pkg, relative FqName, isLocal bool) ClassId {
	return ClassIdOf(ClassIdData{Package: pkg, Relative: relative, IsLocal: isLocal})
}

// NewLocalUniqueClassId is a fresh id for a local class declaration.
func NewLocalUniqueClassId(pkg, relative FqName) ClassId {
	return ClassIdOf(ClassIdData{Package: pkg, Relative: relative, IsLocal: true, LocalDisambiguator: localClassCounter.Add(1)})
}

func TopLevelClassId(pkg FqName, name Name) ClassId {
	return NewClassId(pkg, FqRoot.Child(name), false)
}

// ParseClassId parses the compiler's string form `a/b/C.D`.
func ParseClassId(s string) ClassId { return ParseClassIdLocal(s, false) }

func ParseClassIdLocal(s string, isLocal bool) ClassId {
	pkgText, rel := "", s
	if i := strings.LastIndexByte(s, '/'); i >= 0 {
		pkgText, rel = s[:i], s[i+1:]
	}
	pkg := FqRoot
	if pkgText != "" {
		for p := range strings.SplitSeq(pkgText, "/") {
			pkg = pkg.Child(NewName(p))
		}
	}
	return NewClassId(pkg, ParseFqName(rel), isLocal)
}

func (c ClassId) Data() *ClassIdData { return classIDs.Get(uint32(c)) }
func (c ClassId) Package() FqName    { return c.Data().Package }
func (c ClassId) Relative() FqName   { return c.Data().Relative }
func (c ClassId) IsLocal() bool      { return c.Data().IsLocal }
func (c ClassId) ShortName() Name    { return c.Relative().ShortName() }

func (c ClassId) IsNested() bool {
	p, ok := c.Relative().Parent()
	return ok && !p.IsRoot()
}

// Outer is the outer class; false for a top-level class.
func (c ClassId) Outer() (ClassId, bool) {
	d := *c.Data()
	p, ok := d.Relative.Parent()
	if !ok || p.IsRoot() {
		return 0, false
	}
	d.Relative = p
	return ClassIdOf(d), true
}

func (c ClassId) Nested(n Name) ClassId {
	d := *c.Data()
	d.Relative = d.Relative.Child(n)
	return ClassIdOf(d)
}

func (c ClassId) Outermost() ClassId {
	for {
		o, ok := c.Outer()
		if !ok {
			return c
		}
		c = o
	}
}

func (c ClassId) FqName() FqName {
	d := c.Data()
	return d.Package.Concat(d.Relative)
}

// String is the form `a/b/C.D`.
func (c ClassId) String() string {
	if c == 0 {
		// The zero id (none) has no data: it must not be rendered through its (zero) package.
		return "<no class>"
	}
	d := c.Data()
	if d.Package.IsRoot() {
		return d.Relative.String()
	}
	return d.Package.SlashString() + "/" + d.Relative.String()
}

// CallableId is a callable's package, optional owning class and name.
type CallableId struct {
	Package FqName
	Class   ClassId // 0: top level
	Name    Name
}

func TopLevelCallableId(pkg FqName, name Name) CallableId {
	return CallableId{Package: pkg, Name: name}
}

func MemberCallableId(class ClassId, name Name) CallableId {
	return CallableId{Package: class.Package(), Class: class, Name: name}
}
