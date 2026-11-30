package firjava

// Kotlin classes seen from Java sources (java.ExternalClassProvider), port of
// crates/ktrs_resolve/src/java/external.rs.

import (
	"github.com/agatan/ktrs/go/internal/java"
	"github.com/agatan/ktrs/go/internal/sema"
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
}

// KotlinClassesForJava is java.ExternalClassProvider over Kotlin source classes.
type KotlinClassesForJava struct{ Source KotlinClassSource }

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
	_, ok := k.Source.KotlinClass(id)
	return ok
}

func (k *KotlinClassesForJava) ClassShape(id sema.ClassId) *java.ClassShape {
	c, ok := k.Source.KotlinClass(id)
	if !ok {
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
