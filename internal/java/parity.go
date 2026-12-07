package java

// Port of crates/kestrel_java/src/parity.rs: normalized comparison of a class-file model with a
// source model of the same class. The normalizations are exactly the differences the two
// upstream producers (BinaryJavaClass vs java-direct) have by design and that FIR compensates
// for; anything else is reported as a difference.

import (
	"fmt"
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/sema"
)

// ---------------------------------------------------------------------------- deep copies

func cloneAnnotations(as []Annotation) []Annotation {
	if as == nil {
		return nil
	}
	out := make([]Annotation, len(as))
	for i := range as {
		out[i] = cloneAnnotation(&as[i])
	}
	return out
}

func cloneAnnotation(a *Annotation) Annotation {
	c := *a
	c.Arguments = cloneArguments(a.Arguments)
	return c
}

func cloneArguments(args []AnnotationArgument) []AnnotationArgument {
	if args == nil {
		return nil
	}
	out := make([]AnnotationArgument, len(args))
	for i := range args {
		out[i] = AnnotationArgument{Name: args[i].Name, Value: cloneValue(&args[i].Value)}
	}
	return out
}

func cloneValue(v *AnnotationArgumentValue) AnnotationArgumentValue {
	c := *v
	if v.Literal != nil {
		l := *v.Literal
		c.Literal = &l
	}
	c.Elements = cloneArguments(v.Elements)
	if v.ClassObject != nil {
		t := cloneType(v.ClassObject)
		c.ClassObject = &t
	}
	if v.Annotation != nil {
		a := cloneAnnotation(v.Annotation)
		c.Annotation = &a
	}
	return c
}

func cloneType(t *Type) Type {
	c := *t
	c.annotations = cloneAnnotations(t.annotations)
	if t.Classifier != nil {
		ct := cloneClassifierType(t.Classifier)
		c.Classifier = &ct
	}
	if t.Component != nil {
		x := cloneType(t.Component)
		c.Component = &x
	}
	if t.Bound != nil {
		x := cloneType(t.Bound)
		c.Bound = &x
	}
	return c
}

func cloneClassifierType(t *ClassifierType) ClassifierType {
	c := *t
	c.Annotations = cloneAnnotations(t.Annotations)
	if t.TypeArguments != nil {
		c.TypeArguments = make([]Type, len(t.TypeArguments))
		for i := range t.TypeArguments {
			c.TypeArguments[i] = cloneType(&t.TypeArguments[i])
		}
	}
	return c
}

func cloneClassifierTypes(ts []ClassifierType) []ClassifierType {
	if ts == nil {
		return nil
	}
	out := make([]ClassifierType, len(ts))
	for i := range ts {
		out[i] = cloneClassifierType(&ts[i])
	}
	return out
}

func cloneTypeParameters(tps []TypeParameter) []TypeParameter {
	if tps == nil {
		return nil
	}
	out := make([]TypeParameter, len(tps))
	for i := range tps {
		out[i] = TypeParameter{Name: tps[i].Name, UpperBounds: cloneClassifierTypes(tps[i].UpperBounds), Annotations: cloneAnnotations(tps[i].Annotations)}
	}
	return out
}

func cloneParameters(ps []ValueParameter) []ValueParameter {
	if ps == nil {
		return nil
	}
	out := make([]ValueParameter, len(ps))
	for i := range ps {
		out[i] = ps[i]
		out[i].Annotations = cloneAnnotations(ps[i].Annotations)
		out[i].Type = cloneType(&ps[i].Type)
	}
	return out
}

// CloneClass is a deep copy of a class model.
func CloneClass(c *Class) *Class {
	out := *c
	out.Annotations = cloneAnnotations(c.Annotations)
	out.TypeParameters = cloneTypeParameters(c.TypeParameters)
	out.Supertypes = cloneClassifierTypes(c.Supertypes)
	out.InnerClassNames = slices.Clone(c.InnerClassNames)
	out.PermittedTypes = cloneClassifierTypes(c.PermittedTypes)
	out.Fields = slices.Clone(c.Fields)
	for i := range out.Fields {
		f := &out.Fields[i]
		f.Annotations = cloneAnnotations(f.Annotations)
		f.Type = cloneType(&f.Type)
		if f.InitializerValue != nil {
			v := *f.InitializerValue
			f.InitializerValue = &v
		}
	}
	out.Methods = slices.Clone(c.Methods)
	for i := range out.Methods {
		m := &out.Methods[i]
		m.Annotations = cloneAnnotations(m.Annotations)
		m.TypeParameters = cloneTypeParameters(m.TypeParameters)
		m.ValueParameters = cloneParameters(m.ValueParameters)
		m.ReturnType = cloneType(&m.ReturnType)
		if m.AnnotationParameterDefaultValue != nil {
			d := AnnotationArgument{Name: m.AnnotationParameterDefaultValue.Name, Value: cloneValue(&m.AnnotationParameterDefaultValue.Value)}
			m.AnnotationParameterDefaultValue = &d
		}
	}
	out.Constructors = slices.Clone(c.Constructors)
	for i := range out.Constructors {
		k := &out.Constructors[i]
		k.Annotations = cloneAnnotations(k.Annotations)
		k.TypeParameters = cloneTypeParameters(k.TypeParameters)
		k.ValueParameters = cloneParameters(k.ValueParameters)
	}
	out.RecordComponents = slices.Clone(c.RecordComponents)
	for i := range out.RecordComponents {
		r := &out.RecordComponents[i]
		r.Annotations = cloneAnnotations(r.Annotations)
		r.Type = cloneType(&r.Type)
	}
	return &out
}

// ---------------------------------------------------------------------------- normalization

// parityKinds are the annotation classes the comparison treats specially.
type parityKinds struct {
	// sourceRetention: @Retention(SOURCE), absent from class files.
	sourceRetention map[sema.ClassId]bool
	// typeUseOnly: @Target with only TYPE_USE/TYPE_PARAMETER: in class files only as type
	// annotations, while sources (PSI / java-direct) also list them as declaration annotations.
	typeUseOnly map[sema.ClassId]bool
	// notForRecordComponents: @Target without RECORD_COMPONENT: javac propagates such
	// annotations of a component only to the field/accessor/parameter.
	notForRecordComponents map[sema.ClassId]bool
}

func enumEntries(v *AnnotationArgumentValue) []string {
	switch v.Kind {
	case ArgEnumValue:
		if v.EntryName != 0 {
			return []string{v.EntryName.String()}
		}
	case ArgArray:
		var out []string
		for i := range v.Elements {
			out = append(out, enumEntries(&v.Elements[i].Value)...)
		}
		return out
	}
	return nil
}

// collectAnnotationIds are the annotation class ids mentioned in a rendered class (`@a/b/C`).
func collectAnnotationIds(rendered string, out map[sema.ClassId]bool) {
	parts := strings.Split(rendered, "@")
	for _, part := range parts[1:] {
		end := strings.IndexAny(part, " (),\n]>")
		if end < 0 {
			end = len(part)
		}
		if end > 0 {
			out[sema.ParseClassId(part[:end])] = true
		}
	}
}

func computeParityKinds(s *Session, classes ...*Class) parityKinds {
	ids := map[sema.ClassId]bool{}
	for _, c := range classes {
		collectAnnotationIds(RenderClass(c), ids)
	}
	k := parityKinds{map[sema.ClassId]bool{}, map[sema.ClassId]bool{}, map[sema.ClassId]bool{}}
	for id := range ids {
		class, err := s.FindClass(id)
		if err != nil || class == nil {
			// The Rust comparison skips classes it cannot build too.
			continue
		}
		for i := range class.Annotations {
			a := &class.Annotations[i]
			var entries []string
			for j := range a.Arguments {
				entries = append(entries, enumEntries(&a.Arguments[j].Value)...)
			}
			name := ""
			if a.ClassId != 0 {
				name = a.ClassId.String()
			}
			switch name {
			case "java/lang/annotation/Retention":
				if len(entries) == 1 && entries[0] == "SOURCE" {
					k.sourceRetention[id] = true
				}
			case "java/lang/annotation/Target":
				if len(entries) > 0 && !slices.ContainsFunc(entries, func(e string) bool { return e != "TYPE_USE" && e != "TYPE_PARAMETER" }) {
					k.typeUseOnly[id] = true
				}
				if !slices.Contains(entries, "RECORD_COMPONENT") {
					k.notForRecordComponents[id] = true
				}
			}
		}
	}
	return k
}

func (k *parityKinds) is(a *Annotation, set map[sema.ClassId]bool) bool {
	return a.ClassId != 0 && set[a.ClassId]
}

func normalizeConstant(c *Constant) {
	// Binary: byte/short constants come as Int; source annotation literals are untyped ints.
	if c.Kind == ConstByte || c.Kind == ConstShort {
		c.Kind = ConstInt
	}
}

func (k *parityKinds) normalizeAnnotations(list []Annotation, declaration bool) []Annotation {
	list = slices.DeleteFunc(list, func(a Annotation) bool {
		return k.is(&a, k.sourceRetention) || (declaration && k.is(&a, k.typeUseOnly))
	})
	for i := range list {
		k.normalizeAnnotation(&list[i])
	}
	return list
}

var nameValue = sema.NewName("value")

func (k *parityKinds) normalizeAnnotation(a *Annotation) {
	a.IsFreshlySupportedTypeUse = false
	for i := range a.Arguments {
		// Source keeps the single-element shorthand unnamed (PSI); class files name it value.
		if a.Arguments[i].Name == 0 {
			a.Arguments[i].Name = nameValue
		}
		k.normalizeValue(&a.Arguments[i].Value)
	}
}

func (k *parityKinds) normalizeValue(v *AnnotationArgumentValue) {
	// Source annotation literals keep the expression's type (`4` is an int even for a long
	// element) and the single-element array shorthand; FIR converts both by the expected type.
	if v.Kind == ArgArray && len(v.Elements) == 1 {
		*v = v.Elements[0].Value
	}
	if v.Kind == ArgLiteral && v.Literal != nil {
		switch v.Literal.Kind {
		case ConstByte, ConstShort, ConstInt, ConstLong:
			v.Literal.Kind = ConstLong
		}
	}
	switch v.Kind {
	case ArgLiteral:
		if v.Literal != nil {
			normalizeConstant(v.Literal)
		}
	case ArgArray:
		for i := range v.Elements {
			k.normalizeValue(&v.Elements[i].Value)
		}
	case ArgAnnotation:
		k.normalizeAnnotation(v.Annotation)
	case ArgClassObject:
		k.normalizeType(v.ClassObject)
	}
}

func sortAnnotations(list []Annotation) {
	// Class files list visible before invisible type annotations; sources keep written order.
	key := func(a *Annotation) string {
		if a.ClassId == 0 {
			return ""
		}
		return "\x01" + a.ClassId.String()
	}
	slices.SortStableFunc(list, func(a, b Annotation) int { return strings.Compare(key(&a), key(&b)) })
}

func (k *parityKinds) normalizeType(t *Type) {
	as := k.normalizeAnnotations(t.Annotations(), false)
	sortAnnotations(as)
	t.SetAnnotations(as)
	switch t.Kind {
	case TypeClassifier:
		for i := range t.Classifier.TypeArguments {
			k.normalizeType(&t.Classifier.TypeArguments[i])
		}
	case TypeArray:
		k.normalizeType(t.Component)
	case TypeWildcard:
		if t.Bound != nil {
			k.normalizeType(t.Bound)
		}
	}
}

func (k *parityKinds) normalizeClassifier(c *ClassifierType) {
	c.Annotations = k.normalizeAnnotations(c.Annotations, false)
	sortAnnotations(c.Annotations)
	for i := range c.TypeArguments {
		k.normalizeType(&c.TypeArguments[i])
	}
}

func deprecatedByAnnotation(list []Annotation) bool {
	for i := range list {
		if list[i].ClassId != 0 && list[i].ClassId.String() == "java/lang/Deprecated" {
			return true
		}
	}
	return false
}

func (k *parityKinds) normalizeParameters(ps []ValueParameter) {
	for i := range ps {
		p := &ps[i]
		p.Annotations = k.normalizeAnnotations(p.Annotations, true)
		k.normalizeType(&p.Type)
		p.IsFromSource = false
		p.Source = nil
	}
}

func (k *parityKinds) normalizeTypeParameters(tps []TypeParameter) {
	for i := range tps {
		tp := &tps[i]
		tp.Annotations = k.normalizeAnnotations(tp.Annotations, false)
		// Class files spell an unbounded <T> as T:Ljava/lang/Object;; sources have no bound.
		if len(tp.UpperBounds) == 1 {
			b := &tp.UpperBounds[0]
			if b.Classifier.Kind == ClassifierClass && b.Classifier.Class == javaLangObject && len(b.Annotations) == 0 {
				tp.UpperBounds = nil
			}
		}
		for j := range tp.UpperBounds {
			k.normalizeClassifier(&tp.UpperBounds[j])
		}
	}
}

func (k *parityKinds) normalize(c *Class) {
	// javac emits Deprecated for @Deprecated too, the source model only for the doc tag.
	fixDeprecated := func(flag *bool, as []Annotation) {
		if deprecatedByAnnotation(as) {
			*flag = false
		}
	}
	fixDeprecated(&c.IsDeprecatedInJavadoc, c.Annotations)
	c.Annotations = k.normalizeAnnotations(c.Annotations, true)
	sortAnnotations(c.Annotations)
	k.normalizeTypeParameters(c.TypeParameters)
	if c.IsInterface {
		// Class files of interfaces name Object as superclass; java-direct adds no supertype.
		c.Supertypes = slices.DeleteFunc(c.Supertypes, func(s ClassifierType) bool {
			return s.Classifier.Kind == ClassifierClass && s.Classifier.Class == javaLangObject
		})
	}
	for i := range c.Supertypes {
		k.normalizeClassifier(&c.Supertypes[i])
	}
	for i := range c.PermittedTypes {
		k.normalizeClassifier(&c.PermittedTypes[i])
		// Implicit permitted types are ResolvedJavaClassifierTypes (never raw).
		c.PermittedTypes[i].IsRaw = false
	}
	for i := range c.Fields {
		f := &c.Fields[i]
		fixDeprecated(&f.IsDeprecatedInJavadoc, f.Annotations)
		f.Annotations = k.normalizeAnnotations(f.Annotations, true)
		sortAnnotations(f.Annotations)
		k.normalizeType(&f.Type)
		if f.InitializerValue != nil {
			normalizeConstant(f.InitializerValue)
		}
		// Class files only carry constant initializers.
		f.HasInitializer = f.InitializerValue != nil
		f.Source = nil
	}
	for i := range c.Methods {
		m := &c.Methods[i]
		fixDeprecated(&m.IsDeprecatedInJavadoc, m.Annotations)
		m.Annotations = k.normalizeAnnotations(m.Annotations, true)
		sortAnnotations(m.Annotations)
		k.normalizeTypeParameters(m.TypeParameters)
		k.normalizeParameters(m.ValueParameters)
		k.normalizeType(&m.ReturnType)
		if m.AnnotationParameterDefaultValue != nil {
			k.normalizeValue(&m.AnnotationParameterDefaultValue.Value)
		}
		m.Source = nil
	}
	for i := range c.Constructors {
		ctor := &c.Constructors[i]
		fixDeprecated(&ctor.IsDeprecatedInJavadoc, ctor.Annotations)
		ctor.Annotations = k.normalizeAnnotations(ctor.Annotations, true)
		k.normalizeTypeParameters(ctor.TypeParameters)
		k.normalizeParameters(ctor.ValueParameters)
		// java-direct reports constructors as final; class files do not.
		ctor.Modifiers.IsFinal = false
		ctor.Source = nil
	}
	for i := range c.RecordComponents {
		rc := &c.RecordComponents[i]
		rc.Annotations = slices.DeleteFunc(rc.Annotations, func(a Annotation) bool { return k.is(&a, k.notForRecordComponents) })
		rc.Annotations = k.normalizeAnnotations(rc.Annotations, true)
		// AnnotationsCollectorRecordComponentVisitor never loads type annotations.
		rc.Type.SetAnnotations(nil)
		// Upstream TODO: binary record components never report varargs.
		rc.IsVararg = false
		k.normalizeType(&rc.Type)
		rc.Source = nil
	}
}

func renderList[T any](xs []T, f func(*strings.Builder, *T)) []string {
	out := make([]string, len(xs))
	for i := range xs {
		var b strings.Builder
		f(&b, &xs[i])
		out[i] = b.String()
	}
	return out
}

// CompareParity compares the normalized binary and source models of one class: "" when equal,
// else a description of the differences.
func CompareParity(s *Session, binary, source *Class) string {
	b, src := CloneClass(binary), CloneClass(source)
	k := computeParityKinds(s, binary, source)
	k.normalize(b)
	k.normalize(src)
	// Without -parameters class files carry no parameter names.
	unnamed := false
	for _, ps := range append(collectParams(b.Methods, nil), collectCtorParams(b.Constructors)...) {
		for i := range ps {
			if ps[i].Name == 0 {
				unnamed = true
			}
		}
	}
	if unnamed {
		for _, c := range []*Class{b, src} {
			for _, ps := range append(collectParams(c.Methods, nil), collectCtorParams(c.Constructors)...) {
				for i := range ps {
					ps[i].Name = 0
				}
			}
		}
	}
	// Implicit members only class files have.
	if src.HasDefaultConstructor || (src.IsEnum && len(src.Constructors) == 0) {
		b.Constructors = slices.DeleteFunc(b.Constructors, func(c Constructor) bool { return len(c.ValueParameters) == 0 })
	}
	if src.IsRecord {
		var components []sema.Name
		for i := range src.RecordComponents {
			components = append(components, src.RecordComponents[i].Name)
		}
		// Component fields exist only in class files.
		b.Fields = slices.DeleteFunc(b.Fields, func(f Field) bool {
			return !(f.IsEnumEntry || f.Modifiers.IsStatic || !slices.Contains(components, f.Name))
		})
		declared := renderList(src.Methods, renderMethod)
		b.Methods = slices.DeleteFunc(b.Methods, func(m Method) bool {
			n := m.Name.String()
			implicit := (len(m.ValueParameters) == 0 && (slices.Contains(components, m.Name) || n == "hashCode" || n == "toString")) ||
				(n == "equals" && len(m.ValueParameters) == 1)
			var r strings.Builder
			renderMethod(&r, &m)
			return implicit && !slices.Contains(declared, r.String())
		})
		// A compact canonical constructor has no parameter list in java-direct.
		if len(components) > 0 {
			src.Constructors = slices.DeleteFunc(src.Constructors, func(c Constructor) bool { return len(c.ValueParameters) == 0 })
		}
		declaredCtors := renderList(src.Constructors, renderConstructor)
		b.Constructors = slices.DeleteFunc(b.Constructors, func(c Constructor) bool {
			var r strings.Builder
			renderConstructor(&r, &c)
			return len(c.ValueParameters) == len(components) && !slices.Contains(declaredCtors, r.String())
		})
	}
	src.HasDefaultConstructor = false
	// Enum constants with bodies: class files are sealed (permitting the anonymous classes) and
	// not final; java-direct derives finality from abstract methods only.
	if b.IsEnum && b.IsSealed {
		b.IsSealed = false
		b.PermittedTypes = nil
		b.Modifiers.IsFinal = src.Modifiers.IsFinal
	}
	var diffs []string
	if hb, hs := parityHeader(b), parityHeader(src); hb != hs {
		diffs = append(diffs, fmt.Sprintf("header:\n  binary: %s\n  source: %s", hb, hs))
	}
	for _, l := range []struct {
		what   string
		bs, ss []string
	}{
		{"fields", renderList(b.Fields, renderField), renderList(src.Fields, renderField)},
		{"constructors", renderList(b.Constructors, renderConstructor), renderList(src.Constructors, renderConstructor)},
		{"methods", renderList(b.Methods, renderMethod), renderList(src.Methods, renderMethod)},
	} {
		if !slices.Equal(l.bs, l.ss) {
			diffs = append(diffs, fmt.Sprintf("%s:\n  binary: %q\n  source: %q", l.what, l.bs, l.ss))
		}
	}
	return strings.Join(diffs, "\n")
}

func collectParams(ms []Method, out [][]ValueParameter) [][]ValueParameter {
	for i := range ms {
		out = append(out, ms[i].ValueParameters)
	}
	return out
}

func collectCtorParams(cs []Constructor) [][]ValueParameter {
	var out [][]ValueParameter
	for i := range cs {
		out = append(out, cs[i].ValueParameters)
	}
	return out
}

func parityHeader(c *Class) string {
	h := *c
	h.Fields, h.Methods, h.Constructors = nil, nil, nil
	return RenderClass(&h)
}
