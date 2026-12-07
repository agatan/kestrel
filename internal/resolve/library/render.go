package library

// Debug rendering of symbols in the style of FirRenderer output for deserialized declarations
// (public abstract interface List<out E> : R|kotlin/collections/Collection<E>|), port of
// crates/kestrel_resolve/src/library/render.rs, plus DumpExtras: the side-table data, for the
// differential oracle.

import (
	"slices"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/rsdebug"
	"github.com/agatan/kestrel/internal/sema"
)

// RenderClass renders a class-like symbol with its members (nested classes by name).
func RenderClass(s sema.ClassSymbol) string {
	var b strings.Builder
	renderClassInto(s, 0, &b)
	return b.String()
}

// RenderCallable renders a callable symbol.
func RenderCallable(s sema.CallableSymbol) string {
	var b strings.Builder
	renderCallableInto(s, 0, &b)
	return b.String()
}

// RenderType is the ConeType rendering of resolved type refs (without the R|..|).
func RenderType(t sema.TypeId) string {
	var b strings.Builder
	typeInto(t, &b)
	return b.String()
}

func typeInto(t sema.TypeId, b *strings.Builder) {
	attrs := t.Attrs()
	for _, a := range attrs.Annotations {
		b.WriteString("@R|" + a.FqName().String() + "|() ")
	}
	if attrs.Flags&sema.AttrExtensionFunctionType != 0 {
		b.WriteString("@ExtensionFunctionType ")
	}
	d := t.Data()
	switch d.Kind {
	case sema.KClass:
		b.WriteString(d.Class.String())
		if args := d.Args(); len(args) > 0 {
			b.WriteByte('<')
			for i, a := range args {
				if i > 0 {
					b.WriteString(", ")
				}
				projectionInto(a, b)
			}
			b.WriteByte('>')
		}
		if d.Nullable {
			b.WriteByte('?')
		}
	case sema.KTypeParameter:
		b.WriteString(d.Param.Name().String())
		if d.Nullable {
			b.WriteByte('?')
		}
	case sema.KFlexible:
		if d.Lower.Attrs().Flags&sema.AttrRaw != 0 {
			b.WriteString("raw ")
		}
		b.WriteString("ft<")
		typeInto(d.Lower, b)
		b.WriteString(", ")
		typeInto(d.Upper, b)
		b.WriteByte('>')
	case sema.KDefinitelyNotNull:
		typeInto(d.Lower, b)
		b.WriteString(" & Any")
	default:
		b.WriteString(sema.RenderType(t))
	}
	if attrs.Abbreviation != 0 {
		b.WriteString(" /* = ")
		typeInto(attrs.Abbreviation, b)
		b.WriteString(" */")
	}
}

func projectionInto(p sema.Projection, b *strings.Builder) {
	switch p.Kind {
	case sema.ProjStar:
		b.WriteByte('*')
	case sema.ProjIn:
		b.WriteString("in ")
		typeInto(p.Type, b)
	case sema.ProjOut:
		b.WriteString("out ")
		typeInto(p.Type, b)
	default:
		typeInto(p.Type, b)
	}
}

func typeRef(t sema.TypeId) string { return "R|" + RenderType(t) + "|" }

var visibilityNames = map[sema.Visibility]string{sema.Public: "public", sema.Protected: "protected", sema.Internal: "internal",
	sema.Private: "private", sema.PrivateToThis: "private/*private to this*/", sema.LocalVisibility: "local",
	sema.PackagePrivate: "public/*package*/", sema.ProtectedAndPackage: "protected/*protected and package*/",
	sema.UnknownVisibility: "unknown"}

var modalityNames = map[sema.Modality]string{sema.Final: "final", sema.Sealed: "sealed", sema.Open: "open", sema.Abstract: "abstract"}

var modifierWords = [...]struct {
	flag uint32
	word string
}{{sema.StatusExpect, "expect"}, {sema.StatusOverride, "override"}, {sema.StatusOperator, "operator"}, {sema.StatusInfix, "infix"},
	{sema.StatusInline, "inline"}, {sema.StatusTailrec, "tailrec"}, {sema.StatusExternal, "external"}, {sema.StatusConst, "const"},
	{sema.StatusLateinit, "lateinit"}, {sema.StatusInner, "inner"}, {sema.StatusCompanion, "companion"}, {sema.StatusData, "data"},
	{sema.StatusSuspend, "suspend"}, {sema.StatusStatic, "static"}, {sema.StatusFunInterface, "fun"}, {sema.StatusValueClass, "value"}}

func modifiers(s sema.Status) string {
	out := visibilityNames[s.Visibility] + " " + modalityNames[s.Modality]
	for _, m := range modifierWords {
		if s.Has(m.flag) {
			out += " " + m.word
		}
	}
	return out
}

// ConstString renders a constant value (Rust Debug for the scalar variants).
func ConstString(v *sema.ConstValue) string {
	var b strings.Builder
	constInto(v, &b)
	return b.String()
}

func constInto(v *sema.ConstValue, b *strings.Builder) {
	variant := func(name, value string) { b.WriteString(name + "(" + value + ")") }
	itoa := func(i int64) string { return strconv.FormatInt(i, 10) }
	switch v.Kind {
	case sema.ConstString:
		variant("String", v.S)
	case sema.ConstEnum:
		b.WriteString("Q|" + v.Class.String() + "|." + v.Name.String())
	case sema.ConstClass:
		b.WriteString("<getClass>(Q|" + RenderType(v.Type) + "|)")
	case sema.ConstAnnotation:
		annotationInto(v.Annotation, b)
	case sema.ConstArray:
		b.WriteString("<implicitArrayOf>(")
		for i := range v.Array {
			if i > 0 {
				b.WriteString(", ")
			}
			constInto(&v.Array[i], b)
		}
		b.WriteByte(')')
	case sema.ConstBool:
		variant("Bool", strconv.FormatBool(v.I != 0))
	case sema.ConstChar:
		variant("Char", itoa(v.I))
	case sema.ConstByte:
		variant("Byte", itoa(v.I))
	case sema.ConstShort:
		variant("Short", itoa(v.I))
	case sema.ConstInt:
		variant("Int", itoa(v.I))
	case sema.ConstLong:
		variant("Long", itoa(v.I))
	case sema.ConstUByte:
		variant("UByte", itoa(v.I))
	case sema.ConstUShort:
		variant("UShort", itoa(v.I))
	case sema.ConstUInt:
		variant("UInt", itoa(v.I))
	case sema.ConstULong:
		variant("ULong", strconv.FormatUint(uint64(v.I), 10))
	case sema.ConstFloat:
		variant("Float", string(rsdebug.AppendFloat(nil, v.F, 32)))
	case sema.ConstDouble:
		variant("Double", string(rsdebug.AppendFloat(nil, v.F, 64)))
	case sema.ConstNull:
		b.WriteString("Null")
	}
}

func annotationInto(a *sema.AnnotationValue, b *strings.Builder) {
	b.WriteString("@R|" + a.ClassId.FqName().String() + "|(")
	for i := range a.Arguments {
		if i > 0 {
			b.WriteString(", ")
		}
		b.WriteString(a.Arguments[i].Name.String() + " = ")
		constInto(&a.Arguments[i].Value, b)
	}
	b.WriteByte(')')
}

func annotationsInto(list []sema.AnnotationValue, indent int, b *strings.Builder) {
	for i := range list {
		pad(indent, b)
		annotationInto(&list[i], b)
		b.WriteByte('\n')
	}
}

func pad(indent int, b *strings.Builder) {
	for range indent {
		b.WriteString("    ")
	}
}

func typeParameters(params []sema.TypeParamId) string {
	if len(params) == 0 {
		return ""
	}
	rendered := make([]string, len(params))
	for i, p := range params {
		d := p.Data()
		var s strings.Builder
		if d.IsReified {
			s.WriteString("reified ")
		}
		switch d.Variance {
		case sema.In:
			s.WriteString("in ")
		case sema.Out:
			s.WriteString("out ")
		}
		s.WriteString(d.Name.String())
		if bounds, ok := d.Bounds.Get(); ok {
			shown := make([]string, len(bounds))
			for k, t := range bounds {
				shown[k] = typeRef(t)
			}
			if len(shown) != 1 || shown[0] != "R|kotlin/Any?|" {
				s.WriteString(" : " + strings.Join(shown, ", "))
			}
		}
		rendered[i] = s.String()
	}
	return "<" + strings.Join(rendered, ", ") + "> "
}

var classKindWords = map[sema.ClassKind]string{sema.KindClass: "class", sema.KindInterface: "interface", sema.KindEnumClass: "enum class",
	sema.KindEnumEntry: "enum entry", sema.KindAnnotationClass: "annotation class", sema.KindObject: "object"}

func sortedNames[V any](m map[sema.Name]V) []sema.Name {
	names := make([]sema.Name, 0, len(m))
	for n := range m {
		names = append(names, n)
	}
	slices.SortFunc(names, func(a, b sema.Name) int { return strings.Compare(a.String(), b.String()) })
	return names
}

func renderClassInto(s sema.ClassSymbol, indent int, b *strings.Builder) {
	d := s.Data()
	as, _ := d.Annotations.Get()
	annotationsInto(as, indent, b)
	pad(indent, b)
	if st, ok := d.Status.Get(); ok {
		b.WriteString(modifiers(st) + " ")
	}
	var keyword string
	switch d.Like.Tag {
	case sema.LikeTypeAlias:
		keyword = "typealias"
	case sema.LikeAnonymousObject:
		keyword = "object"
	default:
		keyword = classKindWords[d.Like.Class]
	}
	b.WriteString(keyword + " " + s.ClassId().String() + strings.TrimRight(typeParameters(d.TypeParameters), " "))
	if e, ok := d.AliasExpansion.Get(); ok {
		b.WriteString(" = " + typeRef(e) + "\n")
		return
	}
	if sts, ok := d.Supertypes.Get(); ok && len(sts) > 0 {
		shown := make([]string, len(sts))
		for i, t := range sts {
			shown[i] = typeRef(t)
		}
		b.WriteString(" : " + strings.Join(shown, ", "))
	}
	b.WriteString(" {\n")
	if m, ok := d.Members.Get(); ok {
		for _, c := range m.Constructors {
			renderCallableInto(c, indent+1, b)
		}
		for _, n := range sortedNames(m.Callables) {
			for _, c := range m.Callables[n] {
				renderCallableInto(c, indent+1, b)
			}
		}
		for _, n := range sortedNames(m.Classifiers) {
			pad(indent+1, b)
			b.WriteString("nested " + m.Classifiers[n].String() + "\n")
		}
	}
	if d.Companion != 0 {
		pad(indent+1, b)
		b.WriteString("companion object " + d.Companion.String() + "\n")
	}
	if si, ok := d.SealedInheritors.Get(); ok {
		pad(indent+1, b)
		shown := make([]string, len(si))
		for i, c := range si {
			shown[i] = c.String()
		}
		b.WriteString("sealed inheritors: [" + strings.Join(shown, ", ") + "]\n")
	}
	pad(indent, b)
	b.WriteString("}\n")
}

func renderCallableInto(s sema.CallableSymbol, indent int, b *strings.Builder) {
	d := s.Data()
	as, _ := d.Annotations.Get()
	annotationsInto(as, indent, b)
	pad(indent, b)
	st, hasStatus := d.Status.Get()
	if hasStatus {
		b.WriteString(modifiers(st) + " ")
	}
	sig, _ := d.Signature.Get()
	keyword := "callable"
	switch d.Kind {
	case sema.CallableFunction:
		keyword = "fun"
	case sema.CallableConstructor:
		keyword = "constructor"
	case sema.CallableProperty:
		keyword = "val"
		if st.Has(sema.StatusIsVar) {
			keyword = "var"
		}
	case sema.CallableEnumEntry:
		keyword = "enum entry"
	case sema.CallableField:
		keyword = "field"
	}
	b.WriteString(keyword + " " + typeParameters(d.TypeParameters))
	if sig != nil {
		if len(sig.ContextParameters) > 0 {
			shown := make([]string, len(sig.ContextParameters))
			for i, p := range sig.ContextParameters {
				shown[i] = p.Name.String() + ": " + typeRef(p.Type)
			}
			b.WriteString("context(" + strings.Join(shown, ", ") + ") ")
		}
		if sig.Receiver != 0 {
			b.WriteString(typeRef(sig.Receiver) + ".")
		}
	}
	if d.Kind == sema.CallableConstructor {
		b.WriteString("<init>")
	} else {
		b.WriteString(d.Id.Name.String())
	}
	if d.Kind != sema.CallableProperty && d.Kind != sema.CallableEnumEntry {
		b.WriteByte('(')
		if sig != nil {
			for i, p := range sig.ValueParameters {
				if i > 0 {
					b.WriteString(", ")
				}
				if p.IsCrossinline {
					b.WriteString("crossinline ")
				}
				if p.IsNoinline {
					b.WriteString("noinline ")
				}
				if p.VarargElement != 0 {
					b.WriteString("vararg ")
				}
				b.WriteString(p.Name.String() + ": " + typeRef(p.Type))
				if p.HasDefault {
					b.WriteString(" = ")
					var v *sema.ConstValue
					if p.Symbol != 0 {
						v, _ = p.Symbol.Data().Constant.Get()
					}
					if v != nil {
						constInto(v, b)
					} else {
						b.WriteString("...")
					}
				}
			}
		}
		b.WriteByte(')')
	}
	if t, ok := d.ReturnType.Get(); ok {
		b.WriteString(": " + typeRef(t))
	}
	if c, ok := d.Constant.Get(); ok && c != nil && d.Kind == sema.CallableProperty {
		b.WriteString(" = ")
		constInto(c, b)
	}
	b.WriteByte('\n')
	if acc, ok := d.Accessors.Get(); ok {
		for _, a := range [2]sema.CallableSymbol{acc.Getter, acc.Setter} {
			if a == 0 {
				continue
			}
			ad := a.Data()
			aas, _ := ad.Annotations.Get()
			ast, aok := ad.Status.Get()
			statusDiffers := aok != hasStatus || (aok && (ast.Visibility != st.Visibility || ast.Flags&sema.StatusInline != 0))
			if len(aas) > 0 || statusDiffers {
				annotationsInto(aas, indent+1, b)
				pad(indent+1, b)
				m := ""
				if aok {
					m = modifiers(ast)
				}
				b.WriteString(m + " " + ad.Id.Name.String() + "\n")
			}
		}
	}
}

// DumpExtras prints what RenderClass leaves out (side tables, contracts, the annotations and
// defaults of parameters, accessors, backing fields and type parameters) for a class and its
// members, in RenderClass's member order; the differential oracle prints the same form.
func DumpExtras(s sema.ClassSymbol) string {
	var b strings.Builder
	d := s.Data()
	b.WriteString("extras " + s.ClassId().String() + ":")
	if e := ClassExtrasOf(s); e != nil {
		b.WriteString(" container=" + containerString(e.Container))
		if e.HasModuleName {
			b.WriteString(" module=" + e.ModuleName)
		}
		if v := e.ValueClass; v != nil {
			b.WriteString(" value=")
			if v.Kind == ValueClassInline {
				b.WriteString("inline(" + v.UnderlyingPropertyName.String() + ": " + typeRef(v.UnderlyingType) + ")")
			} else if !v.HasFields {
				b.WriteString("full(none)")
			} else {
				fs := make([]string, len(v.Fields))
				for i, f := range v.Fields {
					fs[i] = f.Name.String() + ": " + typeRef(f.Type)
				}
				b.WriteString("full([" + strings.Join(fs, ", ") + "])")
			}
		}
		if len(e.ContextReceivers) > 0 {
			b.WriteString(" contextReceivers=" + typeRefs(e.ContextReceivers))
		}
		if e.IsNewPlaceForBodyGeneration {
			b.WriteString(" newPlaceForBodyGeneration")
		}
	}
	b.WriteByte('\n')
	typeParamExtras(d.TypeParameters, 1, &b)
	if m, ok := d.Members.Get(); ok {
		for _, c := range m.Constructors {
			callableExtrasInto(c, 1, &b)
		}
		for _, n := range sortedNames(m.Callables) {
			for _, c := range m.Callables[n] {
				callableExtrasInto(c, 1, &b)
			}
		}
	}
	return b.String()
}

// DumpCallableExtras is DumpExtras for a top-level callable.
func DumpCallableExtras(s sema.CallableSymbol) string {
	var b strings.Builder
	callableExtrasInto(s, 0, &b)
	return b.String()
}

func typeRefs(ts []sema.TypeId) string {
	shown := make([]string, len(ts))
	for i, t := range ts {
		shown[i] = typeRef(t)
	}
	return "[" + strings.Join(shown, ", ") + "]"
}

func containerString(c *ContainerSource) string {
	if c == nil {
		return "-"
	}
	return c.InternalName + "|" + c.FacadeInternalName + "|" + c.MetadataVersion.String() + "|" +
		strconv.FormatBool(c.IsIncompatible) + "|" + strconv.FormatBool(c.IsPreRelease) + "|" + strconv.FormatBool(c.IsUnstableJvmIrBinary)
}

func annotationList(as []sema.AnnotationValue) string {
	shown := make([]string, len(as))
	for i := range as {
		var b strings.Builder
		annotationInto(&as[i], &b)
		shown[i] = b.String()
	}
	return "[" + strings.Join(shown, ", ") + "]"
}

func typeParamExtras(params []sema.TypeParamId, indent int, b *strings.Builder) {
	for _, p := range params {
		as, _ := p.Data().Annotations.Get()
		if len(as) == 0 {
			continue
		}
		pad(indent, b)
		b.WriteString("type parameter " + p.Name().String() + ": " + annotationList(as) + "\n")
	}
}

func callableExtrasInto(s sema.CallableSymbol, indent int, b *strings.Builder) {
	d := s.Data()
	pad(indent, b)
	b.WriteString(d.Id.Name.String() + ":")
	if e := CallableExtrasOf(s); e != nil {
		b.WriteString(" rv=" + e.ReturnValueStatus.String())
		if e.Container != nil {
			b.WriteString(" container=" + containerString(e.Container))
		}
		if len(e.ReceiverAnnotations) > 0 {
			b.WriteString(" receiver=" + annotationList(e.ReceiverAnnotations))
		}
		if e.HasBackingFieldKnown {
			b.WriteString(" hasBackingField=" + strconv.FormatBool(e.HasBackingField))
		}
		if e.IsFromAnnotationClass {
			b.WriteString(" fromAnnotationClass")
		}
		if e.IsPrimaryConstructor {
			b.WriteString(" primary")
		}
	}
	if c := ContractOf(s); c != nil {
		b.WriteString(" contract=" + c.Render())
	}
	b.WriteByte('\n')
	typeParamExtras(d.TypeParameters, indent+1, b)
	if sig, ok := d.Signature.Get(); ok && sig != nil {
		for _, list := range [2][]sema.ValueParam{sig.ContextParameters, sig.ValueParameters} {
			for _, p := range list {
				if p.Symbol == 0 {
					continue
				}
				pd := p.Symbol.Data()
				as, _ := pd.Annotations.Get()
				v, _ := pd.Constant.Get()
				if len(as) == 0 && v == nil {
					continue
				}
				pad(indent+1, b)
				b.WriteString("parameter " + p.Name.String() + ": " + annotationList(as))
				if v != nil {
					b.WriteString(" default=" + ConstString(v))
				}
				b.WriteByte('\n')
			}
		}
	}
	if acc, ok := d.Accessors.Get(); ok {
		for _, a := range [3]struct {
			what string
			s    sema.CallableSymbol
		}{{"getter", acc.Getter}, {"setter", acc.Setter}, {"field", acc.BackingField}} {
			if a.s == 0 {
				continue
			}
			ad := a.s.Data()
			as, _ := ad.Annotations.Get()
			st, _ := ad.Status.Get()
			pad(indent+1, b)
			b.WriteString(a.what + ": " + modifiers(st) + " " + annotationList(as))
			if c := ContractOf(a.s); c != nil {
				b.WriteString(" contract=" + c.Render())
			}
			b.WriteByte('\n')
			if a.what == "setter" {
				if sig, ok := ad.Signature.Get(); ok && sig != nil {
					for _, p := range sig.ValueParameters {
						if p.Symbol == 0 {
							continue
						}
						pas, _ := p.Symbol.Data().Annotations.Get()
						if len(pas) > 0 {
							pad(indent+2, b)
							b.WriteString("parameter " + p.Name.String() + ": " + annotationList(pas) + "\n")
						}
					}
				}
			}
		}
	}
}
