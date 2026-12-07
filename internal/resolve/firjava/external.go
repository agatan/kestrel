package firjava

// Kotlin classes seen from Java sources (java.ExternalClassProvider), port of
// crates/kestrel_resolve/src/java/external.rs.

import (
	"path/filepath"
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/agatan/kestrel/internal/java"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// KotlinClassSource is what the source session provides about its Kotlin classes.
type KotlinClassSource interface {
	// KotlinClass is a class-like declared in Kotlin sources visible to the module's Java
	// sources.
	KotlinClass(id sema.ClassId) (sema.ClassSymbol, bool)
	// Status is the resolved status, or the provisional one before STATUS.
	Status(c sema.ClassSymbol) sema.Status
	// Supertypes after SUPERTYPES (false: not resolved yet).
	Supertypes(c sema.ClassSymbol) ([]sema.TypeId, bool)
	// TopLevelCallables are the top-level callables of a package by name.
	TopLevelCallables(pkg sema.FqName, name sema.Name) []sema.CallableSymbol
}

// KotlinClassesForJava is java.ExternalClassProvider over Kotlin source classes and the file
// facades of the Kotlin files (MainKt of Main.kt: its top-level constants are static fields).
type KotlinClassesForJava struct {
	Source KotlinClassSource
	// Facades are the files of each file facade class (FileFacadeClassId).
	Facades map[sema.ClassId][]sema.FileId
}

func javaVisibility(v sema.Visibility) java.Visibility {
	switch v {
	// Kotlin internal and protected are public / protected in bytecode.
	case sema.Public, sema.Internal, sema.UnknownVisibility:
		return java.VisPublic
	case sema.Protected, sema.ProtectedAndPackage:
		return java.VisProtectedAndPackage
	case sema.Private, sema.PrivateToThis:
		return java.VisPrivate
	case sema.PackagePrivate:
		return java.VisPackage
	}
	return java.VisLocal
}

// toJavaType is a Kotlin type as a Java type argument / supertype (mapKotlinToJava).
func toJavaType(t sema.TypeId) (java.Type, bool) {
	t = t.LowerBoundIfFlexible()
	if t.Kind() != sema.KClass {
		return java.Type{}, false
	}
	class := t.ClassId()
	if j, ok := JavaToKotlin().MapKotlinToJava(class.FqName()); ok {
		class = j
	}
	ct := &java.ClassifierType{Classifier: java.Classifier{Kind: java.ClassifierClass, Class: class}}
	for _, a := range t.TypeArguments() {
		switch a.Kind {
		case sema.ProjStar:
			ct.TypeArguments = append(ct.TypeArguments, java.Type{Kind: java.TypeWildcard, IsExtends: true})
		case sema.ProjOut, sema.ProjIn:
			b, ok := toJavaType(a.Type)
			if !ok {
				return java.Type{}, false
			}
			ct.TypeArguments = append(ct.TypeArguments, java.Type{Kind: java.TypeWildcard, Bound: &b, IsExtends: a.Kind == sema.ProjOut})
		default:
			x, ok := toJavaType(a.Type)
			if !ok {
				return java.Type{}, false
			}
			ct.TypeArguments = append(ct.TypeArguments, x)
		}
	}
	return java.ClassifierTypeOf(ct), true
}

func javaConstant(v *sema.ConstValue) *java.Constant {
	var c java.Constant
	switch v.Kind {
	case sema.ConstBool:
		c = java.Constant{Kind: java.ConstBoolean, I: v.I}
	case sema.ConstChar:
		c = java.Constant{Kind: java.ConstChar, I: v.I}
	case sema.ConstByte, sema.ConstUByte:
		c = java.Constant{Kind: java.ConstByte, I: int64(int8(v.I))}
	case sema.ConstShort, sema.ConstUShort:
		c = java.Constant{Kind: java.ConstShort, I: int64(int16(v.I))}
	case sema.ConstInt, sema.ConstUInt:
		c = java.Constant{Kind: java.ConstInt, I: int64(int32(v.I))}
	case sema.ConstLong, sema.ConstULong:
		c = java.Constant{Kind: java.ConstLong, I: v.I}
	case sema.ConstFloat:
		c = java.Constant{Kind: java.ConstFloat, F: v.F}
	case sema.ConstDouble:
		c = java.Constant{Kind: java.ConstDouble, F: v.F}
	case sema.ConstString:
		c = java.Constant{Kind: java.ConstString, S: v.S}
	default:
		return nil
	}
	return &c
}

func hasTypeTarget(as []sema.AnnotationValue) bool {
	var isType func(v *sema.ConstValue) bool
	isType = func(v *sema.ConstValue) bool {
		switch v.Kind {
		case sema.ConstEnum:
			return v.Name.String() == "TYPE"
		case sema.ConstArray:
			for i := range v.Array {
				if isType(&v.Array[i]) {
					return true
				}
			}
		}
		return false
	}
	for i := range as {
		if as[i].ClassId != targetID {
			continue
		}
		for k := range as[i].Arguments {
			if isType(&as[i].Arguments[k].Value) {
				return true
			}
		}
	}
	return false
}

func (k *KotlinClassesForJava) ClassExists(id sema.ClassId) bool {
	if _, ok := k.Source.KotlinClass(id); ok {
		return true
	}
	_, ok := k.Facades[id]
	return ok
}

func (k *KotlinClassesForJava) ClassShape(id sema.ClassId) *java.ClassShape {
	c, ok := k.Source.KotlinClass(id)
	if !ok {
		if _, facade := k.Facades[id]; facade {
			// A public final class with static members.
			return &java.ClassShape{IsStatic: true, Visibility: java.VisPublic}
		}
		return nil
	}
	st := k.Source.Status(c)
	d := c.Data()
	var own []sema.Name
	for _, p := range d.TypeParameters {
		if o, ok := p.Data().Owner.Get(); ok && o.Kind == sema.OwnerClass && o.Class == c {
			own = append(own, p.Name())
		}
	}
	return &java.ClassShape{TypeParameters: own, IsStatic: !st.Has(sema.StatusInner),
		IsInterface: d.Like.Tag == sema.LikeClass && (d.Like.Class == sema.KindInterface || d.Like.Class == sema.KindAnnotationClass),
		Visibility:  javaVisibility(st.Visibility)}
}

func (k *KotlinClassesForJava) Supertypes(id sema.ClassId) ([]java.ClassifierType, bool) {
	c, ok := k.Source.KotlinClass(id)
	if !ok {
		if _, facade := k.Facades[id]; facade {
			return nil, true
		}
		return nil, false
	}
	sts, ok := k.Source.Supertypes(c)
	if !ok {
		return nil, false
	}
	out := make([]java.ClassifierType, 0, len(sts))
	for _, t := range sts {
		j, ok := toJavaType(t)
		if !ok || j.Kind != java.TypeClassifier {
			return nil, false
		}
		out = append(out, *j.Classifier)
	}
	return out, true
}

func (k *KotlinClassesForJava) IsTypeUseAnnotation(id sema.ClassId) bool {
	c, ok := k.Source.KotlinClass(id)
	if !ok {
		return false
	}
	as, ok := c.Data().Annotations.Get()
	return ok && hasTypeTarget(as)
}

func (k *KotlinClassesForJava) ConstantValue(id sema.ClassId, name sema.Name) *java.Constant {
	c, ok := k.Source.KotlinClass(id)
	if !ok {
		files, facade := k.Facades[id]
		if !facade {
			return nil
		}
		// A top-level const val of one of the facade's files.
		for _, s := range k.Source.TopLevelCallables(id.Package(), name) {
			if !slices.Contains(files, s.Data().Origin.File) {
				continue
			}
			if v, ok := s.Data().Constant.Get(); ok && v != nil {
				return javaConstant(v)
			}
		}
		return nil
	}
	find := func(c sema.ClassSymbol) *java.Constant {
		m, ok := c.Data().Members.Get()
		if !ok {
			return nil
		}
		for _, s := range m.Callables[name] {
			if v, ok := s.Data().Constant.Get(); ok && v != nil {
				if j := javaConstant(v); j != nil {
					return j
				}
				return nil
			}
		}
		return nil
	}
	if v := find(c); v != nil {
		return v
	}
	if comp := c.Data().Companion; comp != 0 {
		if cc, ok := k.Source.KotlinClass(id.Nested(comp)); ok {
			return find(cc)
		}
	}
	return nil
}

func (k *KotlinClassesForJava) ModulePackages(string) []sema.FqName { return nil }

// FileFacadeClassId is the JVM file facade class of a Kotlin file (JvmFileClassUtil): the
// @file:JvmName of the file, else NameUtils.getPackagePartClassNamePrefix of its file name with
// a Kt suffix (main.kt -> MainKt, 1foo.kt -> _1fooKt, my-file.kt -> My_fileKt), in the file's
// package.
func FileFacadeClassId(tree *syntax.Tree, pkg sema.FqName, fileName string) sema.ClassId {
	if n, ok := fileJvmName(tree); ok {
		return sema.TopLevelClassId(pkg, sema.NewName(n))
	}
	base := filepath.Base(fileName)
	if i := strings.LastIndexByte(base, '.'); i >= 0 {
		base = base[:i]
	}
	return sema.TopLevelClassId(pkg, sema.NewName(PackagePartClassNamePrefix(base)+"Kt"))
}

// PackagePartClassNamePrefix is NameUtils.getPackagePartClassNamePrefix: the file name sanitized
// as a Java identifier (every character but a letter or an ASCII digit becomes `_`), then
// capitalized, or prefixed with `_` when it cannot start a Java identifier ("" -> "_").
func PackagePartClassNamePrefix(shortFileName string) string {
	if shortFileName == "" {
		return "_"
	}
	sanitized := strings.Map(func(r rune) rune {
		if unicode.IsLetter(r) || (r >= '0' && r <= '9') {
			return r
		}
		return '_'
	}, shortFileName)
	r, size := utf8.DecodeRuneInString(sanitized)
	// Character.isJavaIdentifierStart: after sanitizing, a letter or `_` (not a digit).
	if r == '_' || unicode.IsLetter(r) {
		return strings.ToUpper(string(r)) + sanitized[size:]
	}
	return "_" + sanitized
}

// fileJvmName is the argument of a @file:JvmName("...") annotation of the file.
func fileJvmName(t *syntax.Tree) (string, bool) {
	for c, e := syntax.NodeID(1), t.SubtreeEnd(syntax.RootNode); c < e; c = t.SubtreeEnd(c) {
		if t.Kind(c) != syntax.FILE_ANNOTATION_LIST {
			continue
		}
		for a, ae := c+1, t.SubtreeEnd(c); a < ae; a++ {
			if t.Kind(a) != syntax.ANNOTATION_ENTRY {
				continue
			}
			text := string(t.Str(a))
			i := strings.Index(text, "JvmName(")
			if i < 0 {
				continue
			}
			if head := strings.TrimSpace(text[:i]); !strings.HasSuffix(head, "@") && !strings.HasSuffix(head, ":") && !strings.HasSuffix(head, ".") {
				continue
			}
			arg := strings.TrimSpace(text[i+len("JvmName("):])
			if !strings.HasPrefix(arg, `"`) {
				continue
			}
			if end := strings.IndexByte(arg[1:], '"'); end >= 0 {
				return arg[1 : 1+end], true
			}
		}
	}
	return "", false
}
