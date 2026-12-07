package resolver

// Port of checkers/renderers.rs: the diagnostic argument renderers (KtDiagnosticRenderers /
// FirDiagnosticRenderers) and RENDER_TYPE (FirAdaptiveTypeRenderingKey over
// ConeTypeRendererForReadability).

import (
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/sema"
)

// RenderClassId is KtDiagnosticRenderers.CLASS_ID: the fully qualified name.
func RenderClassId(id sema.ClassId) string { return id.FqName().String() }

// RenderTypes are RENDER_TYPE of several arguments of one diagnostic: the adaptive context
// spans all of them (RenderingContext.of(a, b, ...)).
func RenderTypes(types ...sema.TypeId) []string {
	r := NewTypeRenderer(types)
	out := make([]string, len(types))
	for i, t := range types {
		out[i] = r.Render(t)
	}
	return out
}

// RenderTypeArg is RENDER_TYPE of a diagnostic with a single type argument.
func RenderTypeArg(t sema.TypeId) string { return NewTypeRenderer([]sema.TypeId{t}).Render(t) }

// OptionalSentence is FirDiagnosticRenderers.OPTIONAL_SENTENCE: " text." (trimmed, with a final
// period), or nothing for blank text.
func OptionalSentence(s string) string {
	s = strings.TrimSpace(s)
	if s == "" {
		return ""
	}
	out := " " + s
	if !strings.HasSuffix(out, ".") {
		out += "."
	}
	return out
}

// RenderVisibility is KtDiagnosticRenderers.VISIBILITY: Visibility.externalDisplayName.
func RenderVisibility(v sema.Visibility) string {
	switch v {
	case sema.Public:
		return "public"
	case sema.Protected, sema.ProtectedAndPackage:
		return "protected"
	case sema.Internal:
		return "internal"
	case sema.Private:
		return "private"
	case sema.PrivateToThis:
		return "private/*private to this*/"
	case sema.LocalVisibility:
		return "local"
	case sema.PackagePrivate:
		return "package-private"
	}
	return "unknown"
}

// TypeRenderer is RENDER_TYPE (adaptive, over the types of one diagnostic) or the plain
// ConeTypeRendererForReadability { ConeIdShortRenderer() } of the symbol renderers.
type TypeRenderer struct {
	// adaptive is FirAdaptiveTypeRenderingKey: ambiguous names qualified, type parameters with
	// their owner.
	adaptive bool
	// ambiguous are the class ids whose short name is shared by another class among the
	// rendered types.
	ambiguous []sema.ClassId
	// ambiguousParams are the type parameters sharing a name with another (#1, #2).
	ambiguousParams map[sema.TypeParamId]int
}

// NewTypeRenderer is the adaptive renderer for the types of one diagnostic.
func NewTypeRenderer(types []sema.TypeId) *TypeRenderer {
	var classes []sema.ClassId
	var params []sema.TypeParamId
	for _, t := range types {
		collectRendered(t, &classes, &params)
	}
	type group[K comparable, V comparable] struct {
		key  K
		vals []V
	}
	var byName []group[sema.FqName, sema.ClassId]
	for _, c := range classes {
		found := false
		for i := range byName {
			if byName[i].key == c.Relative() {
				found = true
				if !containsClassId(byName[i].vals, c) {
					byName[i].vals = append(byName[i].vals, c)
				}
			}
		}
		if !found {
			byName = append(byName, group[sema.FqName, sema.ClassId]{c.Relative(), []sema.ClassId{c}})
		}
	}
	r := &TypeRenderer{adaptive: true, ambiguousParams: map[sema.TypeParamId]int{}}
	for _, g := range byName {
		if len(g.vals) > 1 {
			r.ambiguous = append(r.ambiguous, g.vals...)
		}
	}
	var paramsByName []group[sema.Name, sema.TypeParamId]
	for _, p := range params {
		found := false
		for i := range paramsByName {
			if paramsByName[i].key == p.Name() {
				found = true
				dup := false
				for _, x := range paramsByName[i].vals {
					if x == p {
						dup = true
					}
				}
				if !dup {
					paramsByName[i].vals = append(paramsByName[i].vals, p)
				}
			}
		}
		if !found {
			paramsByName = append(paramsByName, group[sema.Name, sema.TypeParamId]{p.Name(), []sema.TypeParamId{p}})
		}
	}
	for _, g := range paramsByName {
		if len(g.vals) > 1 {
			for i, p := range g.vals {
				r.ambiguousParams[p] = i + 1
			}
		}
	}
	return r
}

func containsClassId(ids []sema.ClassId, id sema.ClassId) bool {
	for _, x := range ids {
		if x == id {
			return true
		}
	}
	return false
}

// ShortTypeRenderer is ConeTypeRendererForReadability { ConeIdShortRenderer() }: relative class
// names.
func ShortTypeRenderer() *TypeRenderer { return &TypeRenderer{} }

func (r *TypeRenderer) Render(t sema.TypeId) string {
	var b strings.Builder
	r.renderInto(t, &b)
	return b.String()
}

// RenderTypeRef is FirRenderer.visitResolvedTypeRef: renderAsPossibleFunctionType of a resolved
// type reference (declared types of the symbol renderers).
func (r *TypeRenderer) RenderTypeRef(t sema.TypeId) string {
	var b strings.Builder
	d := t.Value()
	if d.Kind == sema.KClass && len(d.Args()) > 0 {
		if kind, ok := sema.FunctionTypeKindOf(d.Class); ok && !kind.IsReflectType() {
			r.renderPossibleFunctionType(t, kind, d.Args(), d.Nullable, &b)
			return b.String()
		}
	}
	r.renderInto(t, &b)
	return b.String()
}

func (r *TypeRenderer) renderInto(t sema.TypeId, out *strings.Builder) {
	dv := t.Value()
	d := &dv
	switch d.Kind {
	case sema.KClass:
		if isFunctionClass(d.Class) {
			r.renderFunctionType(t, d.Class, d.Args(), d.Nullable, out)
			return
		}
		r.renderClass(d.Class, d.Args(), out)
		if d.Nullable {
			out.WriteByte('?')
		}
	case sema.KTypeParameter:
		out.WriteString(d.Param.Name().String())
		if !r.adaptive {
			if d.Nullable {
				out.WriteByte('?')
			}
			return
		}
		if i, ok := r.ambiguousParams[d.Param]; ok {
			out.WriteString("#" + strconv.Itoa(i))
		}
		if d.Nullable {
			out.WriteByte('?')
		}
		out.WriteString(" (of " + typeParameterOwnerRendered(d.Param) + ")")
	case sema.KFlexible:
		out.WriteString(r.renderFlexible(d.Lower, d.Upper))
	case sema.KDefinitelyNotNull:
		r.renderInto(d.Original(), out)
		out.WriteString(" & Any")
	case sema.KIntersection:
		for i, x := range d.Types() {
			if i > 0 {
				out.WriteString(" & ")
			}
			r.renderInto(x, out)
		}
	case sema.KCaptured:
		out.WriteString("CapturedType(")
		r.renderProjection(d.Constructor.Data().Projection, out)
		out.WriteByte(')')
		if d.Nullable {
			out.WriteByte('?')
		}
	case sema.KTypeVariable, sema.KStub:
		out.WriteString(d.Var.Data().DebugName.String())
		if d.Nullable {
			out.WriteByte('?')
		}
	case sema.KIntegerLiteral:
		if d.Lit.IsUnsigned {
			out.WriteString("UInt")
		} else {
			out.WriteString("Int")
		}
		if d.Nullable {
			out.WriteByte('?')
		}
	case sema.KError:
		if d.Delegated() != 0 {
			out.WriteString("uninferred ")
			r.renderInto(d.Delegated(), out)
			return
		}
		e := d.Error()
		var description string
		switch e.Tag {
		case sema.ErrUnresolvedType, sema.ErrUnresolvedQualifier:
			description = "Unresolved qualified name: " + e.Text
		case sema.ErrUninferred:
			description = "Cannot infer type"
		case sema.ErrCannotInferTypeParameterType:
			out.WriteString("uninferred ")
			description = "Unknown type for type parameter " + e.Param.Name().String()
		case sema.ErrRecursionInImplicitTypes:
			description = "Recursive implicit type"
		case sema.ErrCannotInferValueParameterType:
			name := "it"
			if e.Name != 0 {
				name = e.Name.String()
			}
			description = "Unknown type for value parameter " + name
		default:
			description = e.Text
		}
		out.WriteString("??? (" + description + ")")
	case sema.KDynamic:
		out.WriteString("dynamic")
	}
}

// renderFlexible is ConeTypeRendererForReadability.render(ConeFlexibleType).
func (r *TypeRenderer) renderFlexible(lower, upper sema.TypeId) string {
	l, u := r.Render(lower), r.Render(upper)
	if c, ok := flexibleCompact(l, u); ok {
		return c
	}
	if lower.Kind() == sema.KDefinitelyNotNull {
		if c, ok := flexibleCompact(r.Render(lower.Data().Original()), u); ok {
			return c
		}
	}
	return "(" + l + ".." + u + ")"
}

func packageOrRoot(pkg sema.FqName) string {
	if pkg.IsRoot() {
		return "<root>"
	}
	return pkg.String()
}

func (r *TypeRenderer) className(class sema.ClassId) string {
	rel := class.Relative().String()
	if containsClassId(r.ambiguous, class) {
		return packageOrRoot(class.Package()) + "." + rel
	}
	return rel
}

// renderInnerClass is FirAdaptiveTypeRenderingKey.appendClassLikeTemplate: the type arguments
// of an inner class of generic classes go to the classes that declare the parameters; false
// when the class has no outer type parameters to place.
func (r *TypeRenderer) renderInnerClass(class sema.ClassId, args []sema.Projection, out *strings.Builder) bool {
	if !r.adaptive || len(args) == 0 || !(class.IsNested() || class.IsLocal()) {
		return false
	}
	symbol, ok := sema.GenericNestedClass(class)
	if !ok {
		return false
	}
	parameters := symbol.Data().TypeParameters
	if len(parameters) != len(args) {
		return false
	}
	chain := []sema.ClassId{class}
	for {
		o, ok := chain[len(chain)-1].Outer()
		if !ok {
			break
		}
		chain = append(chain, o)
	}
	if len(chain) < 2 {
		return false
	}
	ownedBy := func(id sema.ClassId) int {
		n := 0
		for _, p := range parameters {
			if o, ok := p.Data().Owner.Get(); ok && o.Kind == sema.OwnerClass && o.Class.ClassId() == id {
				n++
			}
		}
		return n
	}
	type rng struct{ start, count int }
	ranges := make([]rng, len(chain))
	next := 0
	for i, id := range chain {
		count := ownedBy(id)
		if i+1 == len(chain) && id.IsLocal() {
			count = len(args) - next
		}
		ranges[i] = rng{next, count}
		next += count
	}
	if next != len(args) || ranges[0].count == len(args) {
		return false
	}
	if containsClassId(r.ambiguous, class) {
		out.WriteString(packageOrRoot(class.Package()) + ".")
	}
	for i := len(chain) - 1; i >= 0; i-- {
		out.WriteString(chain[i].ShortName().String())
		if c := ranges[i]; c.count != 0 {
			out.WriteByte('<')
			for n, a := range args[c.start : c.start+c.count] {
				if n > 0 {
					out.WriteString(", ")
				}
				r.renderProjection(a, out)
			}
			out.WriteByte('>')
		}
		if i != 0 {
			out.WriteByte('.')
		}
	}
	return true
}

func (r *TypeRenderer) renderClass(class sema.ClassId, args []sema.Projection, out *strings.Builder) {
	if r.renderInnerClass(class, args, out) {
		return
	}
	out.WriteString(r.className(class))
	if len(args) > 0 {
		out.WriteByte('<')
		for i, a := range args {
			if i > 0 {
				out.WriteString(", ")
			}
			r.renderProjection(a, out)
		}
		out.WriteByte('>')
	}
}

func (r *TypeRenderer) renderProjection(p sema.Projection, out *strings.Builder) {
	switch p.Kind {
	case sema.ProjStar:
		out.WriteByte('*')
	case sema.ProjInvariant:
		r.renderInto(p.Type, out)
	case sema.ProjConflicting:
		out.WriteString("CONFLICTING-PROJECTION ")
		r.renderInto(p.Type, out)
	case sema.ProjIn:
		out.WriteString("in ")
		r.renderInto(p.Type, out)
	case sema.ProjOut:
		out.WriteString("out ")
		r.renderInto(p.Type, out)
	}
}

func (r *TypeRenderer) renderProjections(ps []sema.Projection, out *strings.Builder) {
	for i, p := range ps {
		if i > 0 {
			out.WriteString(", ")
		}
		r.renderProjection(p, out)
	}
}

// renderFunctionType is ConeTypeRenderer.renderFunctionType: suspend R.(A, B) -> C for the
// classes kotlin.FunctionN / kotlin.coroutines.SuspendFunctionN.
func (r *TypeRenderer) renderFunctionType(t sema.TypeId, class sema.ClassId, args []sema.Projection, nullable bool, out *strings.Builder) {
	if nullable {
		out.WriteByte('(')
	}
	if k, ok := sema.FunctionTypeKindOf(class); ok && k == sema.SuspendFunctionKind {
		out.WriteString("suspend ")
	}
	rest := args
	a := t.Attrs()
	if contexts := min(int(a.ContextFunctionTypeParams), len(rest)); contexts > 0 {
		out.WriteString("context(")
		r.renderProjections(rest[:contexts], out)
		out.WriteString(") ")
		rest = rest[contexts:]
	}
	if a.Flags&sema.AttrExtensionFunctionType != 0 {
		if len(rest) > 0 {
			receiver := rest[0]
			parens := couldBenefitFromParenthesizing(receiver)
			if parens {
				out.WriteByte('(')
			}
			r.renderProjection(receiver, out)
			if parens {
				out.WriteByte(')')
			}
			rest = rest[1:]
		}
		out.WriteByte('.')
	}
	out.WriteByte('(')
	if len(rest) > 0 {
		r.renderProjections(rest[:len(rest)-1], out)
		out.WriteString(") -> ")
		r.renderProjection(rest[len(rest)-1], out)
	} else {
		out.WriteString(") -> ")
	}
	if nullable {
		out.WriteString(")?")
	}
}

// renderPossibleFunctionType is ConeTypeRenderer.renderAsPossibleFunctionType of a non-reflect
// function kind.
func (r *TypeRenderer) renderPossibleFunctionType(t sema.TypeId, kind sema.FunctionTypeKind, args []sema.Projection, nullable bool, out *strings.Builder) {
	if nullable {
		out.WriteByte('(')
	}
	if kind == sema.SuspendFunctionKind {
		out.WriteString("suspend ")
	}
	regular := args
	a := t.Attrs()
	var contextParams []sema.Projection
	if contexts := int(a.ContextFunctionTypeParams); contexts > 0 && len(regular) > contexts {
		contextParams, regular = regular[:contexts], regular[contexts:]
	}
	var receiver *sema.Projection
	if a.Flags&sema.AttrExtensionFunctionType != 0 && len(regular) >= 2 && !regular[0].IsStar() {
		rc := regular[0]
		receiver, regular = &rc, regular[1:]
	}
	if len(contextParams) > 0 {
		out.WriteString("context(")
		r.renderProjections(contextParams, out)
		out.WriteString(") ")
	}
	if len(regular) == 0 {
		panic("resolver: function type without a return type argument")
	}
	if receiver != nil {
		r.renderProjection(*receiver, out)
		out.WriteByte('.')
	}
	out.WriteByte('(')
	r.renderProjections(regular[:len(regular)-1], out)
	out.WriteString(") -> ")
	r.renderProjection(regular[len(regular)-1], out)
	if nullable {
		out.WriteString(")?")
	}
}

// isFunctionClass is ClassId.isFunctionType of ConeTypeRenderer: kotlin.FunctionN and
// kotlin.coroutines.SuspendFunctionN (with a number).
func isFunctionClass(class sema.ClassId) bool {
	ids := sema.StandardClassIDs()
	pkg := class.Package()
	name := class.Relative().String()
	digits := func(prefix string) bool {
		n, ok := strings.CutPrefix(name, prefix)
		if !ok || n == "" {
			return false
		}
		_, err := strconv.ParseUint(n, 10, 32)
		return err == nil
	}
	return (pkg == ids.BaseKotlinPackage && digits("Function")) || (pkg == ids.BaseCoroutinesPackage && digits("SuspendFunction"))
}

// couldBenefitFromParenthesizing: (in T).() -> Unit, (T & Any).() -> Unit, (() -> Unit).() -> Unit.
func couldBenefitFromParenthesizing(p sema.Projection) bool {
	if p.Kind != sema.ProjInvariant {
		return true
	}
	d := p.Type.Value()
	switch d.Kind {
	case sema.KDefinitelyNotNull:
		return true
	case sema.KClass:
		return isFunctionClass(d.Class) && !d.Nullable
	}
	return false
}

// flexibleCompact is ConeTypeRendererForReadability.renderFlexibleTypeCompact.
func flexibleCompact(lower, upper string) (string, bool) {
	if lower == strings.ReplaceAll(upper, "?", "") {
		return strings.ReplaceAll(upper, "?", "!"), true
	}
	if strings.HasSuffix(upper, "?") && lower+"?" == upper {
		return lower + "!", true
	}
	if "("+lower+")?" == upper {
		return "(" + lower + ")!", true
	}
	collections := ""
	if strings.HasPrefix(lower, "kotlin.collections.") {
		collections = "kotlin.collections."
	}
	kotlin := ""
	if strings.HasPrefix(lower, "kotlin.") {
		kotlin = "kotlin."
	}
	if s, ok := replacePrefixes(lower, collections+"Mutable", upper, collections, collections+"(Mutable)"); ok {
		return s, true
	}
	if s, ok := replacePrefixes(lower, collections+"MutableMap.MutableEntry", upper, collections+"Map.Entry", collections+"(Mutable)Map.(Mutable)Entry"); ok {
		return s, true
	}
	return replacePrefixes(lower, kotlin+"Array<", upper, kotlin+"Array<out ", kotlin+"Array<(out) ")
}

// replacePrefixes is replacePrefixesInTypeRepresentations.
func replacePrefixes(lower, lowerPrefix, upper, upperPrefix, foldedPrefix string) (string, bool) {
	l, ok1 := strings.CutPrefix(lower, lowerPrefix)
	u, ok2 := strings.CutPrefix(upper, upperPrefix)
	if !ok1 || !ok2 {
		return "", false
	}
	folded := foldedPrefix + l
	if l == u {
		return folded, true
	}
	if l == strings.ReplaceAll(u, "?", "") || (strings.HasSuffix(u, "?") && l+"?" == u) || "("+l+")?" == u {
		return folded + "!", true
	}
	return "", false
}

func collectRendered(t sema.TypeId, classes *[]sema.ClassId, params *[]sema.TypeParamId) {
	dv := t.Value()
	d := &dv
	switch d.Kind {
	case sema.KClass:
		*classes = append(*classes, d.Class)
		for _, a := range d.Args() {
			if a.Kind != sema.ProjStar {
				collectRendered(a.Type, classes, params)
			}
		}
	case sema.KTypeParameter:
		*params = append(*params, d.Param)
	case sema.KFlexible, sema.KDynamic:
		collectRendered(d.Lower, classes, params)
		collectRendered(d.Upper, classes, params)
	case sema.KDefinitelyNotNull:
		collectRendered(d.Original(), classes, params)
	case sema.KIntersection:
		for _, x := range d.Types() {
			collectRendered(x, classes, params)
		}
	case sema.KCaptured:
		if p := d.Constructor.Data().Projection; p.Kind != sema.ProjStar {
			collectRendered(p.Type, classes, params)
		}
	case sema.KError:
		if d.Delegated() != 0 {
			collectRendered(d.Delegated(), classes, params)
		}
	}
}

// typeParameterOwnerRendered is TYPE_PARAMETER_OWNER_SYMBOL of the owner of a type parameter.
func typeParameterOwnerRendered(p sema.TypeParamId) string {
	o, ok := p.Data().Owner.Get()
	if !ok {
		return "???"
	}
	switch o.Kind {
	case sema.OwnerClass, sema.OwnerTypeAlias:
		return RenderTypeParameterOwner(ClassSym(o.Class))
	case sema.OwnerCallable:
		return RenderTypeParameterOwner(CallableSym(o.Callable))
	}
	return "???"
}
