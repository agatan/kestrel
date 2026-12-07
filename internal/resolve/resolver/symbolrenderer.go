package resolver

// Port of checkers/symbol_renderer.rs: FirDiagnosticRenderers.SYMBOL and its variants
// (FirRenderer with the partial or all-modifier renderer, DiagnosticStaticPolicy,
// FirCallableSignatureRenderer for readability).

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type modifiersMode uint8

const (
	// modsPartial is FirPartialModifierRenderer(DiagnosticStaticPolicy) (SYMBOL).
	modsPartial modifiersMode = iota
	// modsAll is FirAllModifierRenderer(DiagnosticStaticPolicy) (SYMBOL_WITH_ALL_MODIFIERS).
	modsAll
	// modsNone (TYPE_PARAMETER_OWNER_SYMBOL) also renders no callable signature.
	modsNone
)

// symbolRenderer renders symbols for one diagnostic.
type symbolRenderer struct {
	// r is nil for TYPE_PARAMETER_OWNER_SYMBOL, which needs no supertypes or statuses.
	r         *Resolver
	session   sema.SessionId
	modifiers modifiersMode
	types     *TypeRenderer
}

// RenderSym is FirDiagnosticRenderers.SYMBOL.
func RenderSym(r *Resolver, session sema.SessionId, s Sym) string {
	return (&symbolRenderer{r: r, session: session, types: ShortTypeRenderer()}).render(s)
}

// RenderCallableSymbol is SYMBOL of a callable.
func RenderCallableSymbol(r *Resolver, session sema.SessionId, c sema.CallableSymbol) string {
	return RenderSym(r, session, CallableSym(c))
}

// RenderClassSymbol is SYMBOL of a class-like symbol.
func RenderClassSymbol(r *Resolver, session sema.SessionId, c sema.ClassSymbol) string {
	return RenderSym(r, session, ClassSym(c))
}

// RenderValueParameter is SYMBOL of a value parameter of a signature (name: Type).
func RenderValueParameter(r *Resolver, session sema.SessionId, p *sema.ValueParam) string {
	var b strings.Builder
	(&symbolRenderer{r: r, session: session, types: ShortTypeRenderer()}).valueParameter(p, &b)
	return b.String()
}

// RenderSymbolWithAllModifiers is FirDiagnosticRenderers.SYMBOL_WITH_ALL_MODIFIERS.
func RenderSymbolWithAllModifiers(r *Resolver, session sema.SessionId, s Sym) string {
	return (&symbolRenderer{r: r, session: session, modifiers: modsAll, types: ShortTypeRenderer()}).render(s)
}

// RenderTypeParameterOwner is FirDiagnosticRenderers.TYPE_PARAMETER_OWNER_SYMBOL: the owner
// with its type parameters and their bounds, without modifiers, signature or supertypes.
func RenderTypeParameterOwner(s Sym) string {
	return (&symbolRenderer{modifiers: modsNone, types: ShortTypeRenderer()}).render(s)
}

// RenderSymbolWithContainingDeclaration is FirDiagnosticRenderers.SYMBOL_WITH_CONTAINING_DECLARATION:
// 'fun f(): Unit' defined in 'a.B' for members, the quoted symbol otherwise.
func RenderSymbolWithContainingDeclaration(r *Resolver, session sema.SessionId, s Sym) string {
	return symbolWithContainingDeclaration(s, RenderSym(r, session, s))
}

// DeferredSymbolWithContainingDeclaration is RenderSymbolWithContainingDeclaration with the
// symbol rendered when the diagnostics are collected (DeferredSymRendering): the return type
// of a callable may still be computed when a failed candidate is reported.
func DeferredSymbolWithContainingDeclaration(session sema.SessionId, s Sym) string {
	return symbolWithContainingDeclaration(s, DeferredSymRendering(session, s))
}

func symbolWithContainingDeclaration(s Sym, rendered string) string {
	var containing sema.ClassId
	switch {
	case s.Callable != 0:
		containing = s.Callable.Data().Id.Class
	case s.Param != 0:
		if o, ok := s.Param.Data().Owner.Get(); ok && (o.Kind == sema.OwnerClass || o.Kind == sema.OwnerTypeAlias) {
			containing = o.Class.ClassId()
		}
	}
	if containing != 0 {
		return "'" + rendered + "' defined in " + NameOfDeclarationOrFile(containing)
	}
	return "'" + rendered + "'"
}

// NameOfDeclarationOrFile is FirDiagnosticRenderers.NAME_OF_DECLARATION_OR_FILE (0: file).
func NameOfDeclarationOrFile(id sema.ClassId) string {
	if id == 0 {
		return "file"
	}
	return "'" + id.FqName().String() + "'"
}

// DeclarationName is FirDiagnosticRenderers.DECLARATION_NAME.
func DeclarationName(s Sym) string {
	switch {
	case s.Callable != 0:
		return s.Callable.Name().String()
	case s.Class != 0:
		return s.Class.ClassId().ShortName().String()
	}
	return s.Param.Name().String()
}

// ClassOrObjectQuoted is FirDiagnosticRenderers.RENDER_CLASS_OR_OBJECT_QUOTED.
func ClassOrObjectQuoted(c sema.ClassSymbol) string {
	kind := "Class"
	if l := c.Data().Like; l.Tag == sema.LikeClass {
		switch l.Class {
		case sema.KindObject:
			kind = "Object"
		case sema.KindInterface:
			kind = "Interface"
		}
	}
	return kind + " '" + c.ClassId().Relative().String() + "'"
}

// ClassOrObjectNameQuoted is FirDiagnosticRenderers.RENDER_CLASS_OR_OBJECT_NAME_QUOTED.
func ClassOrObjectNameQuoted(c sema.ClassSymbol) string { return OuterClassArgumentsRequired(c) }

func (s *symbolRenderer) status(c sema.CallableSymbol) sema.Status {
	if st, ok := c.Data().Status.Get(); ok {
		return st
	}
	return CallableStatus(s.mustResolver(), c)
}

func (s *symbolRenderer) mustResolver() *Resolver {
	if s.r == nil {
		panic("resolver: symbol rendering with modifiers needs the resolver")
	}
	return s.r
}

func (s *symbolRenderer) render(x Sym) string {
	var b strings.Builder
	switch {
	case x.Class != 0:
		s.class(x.Class, &b)
	case x.Callable != 0:
		s.callable(x.Callable, &b)
	default:
		b.WriteString(x.Param.Name().String())
	}
	return strings.TrimSpace(b.String())
}

func modifier(out *strings.Builder, m string) {
	out.WriteString(m)
	out.WriteByte(' ')
}

// modifierVisibility is FirModifierRenderer.Visibility.asString.
func modifierVisibility(v sema.Visibility) string {
	switch v {
	case sema.Public:
		return "public"
	case sema.Protected:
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
		return "public/*package*/"
	case sema.ProtectedAndPackage:
		return "protected/*protected and package*/"
	}
	return "public?"
}

func modifierModality(m sema.Modality) string {
	switch m {
	case sema.Final:
		return "final"
	case sema.Sealed:
		return "sealed"
	case sema.Open:
		return "open"
	}
	return "abstract"
}

// memberModifiers is renderModifiers(memberDeclaration) of the partial or all-modifier
// renderer; staticModifier is DiagnosticStaticPolicy.renderStatic ("" : none).
func (s *symbolRenderer) memberModifiers(st sema.Status, isLocalProperty, isJavaInterface bool, staticModifier string, isValueClass bool, out *strings.Builder) {
	all := s.modifiers == modsAll
	if all && !isLocalProperty {
		modifier(out, modifierVisibility(st.Visibility))
		modifier(out, modifierModality(st.Modality))
	}
	if st.Has(sema.StatusExpect) {
		modifier(out, "expect")
	}
	if st.Has(sema.StatusActual) {
		modifier(out, "actual")
	}
	if all && st.Has(sema.StatusExternal) {
		modifier(out, "external")
	}
	if all && st.Has(sema.StatusOverride) {
		modifier(out, "override")
	}
	if st.Has(sema.StatusStatic) && staticModifier != "" {
		modifier(out, staticModifier)
	}
	if st.Has(sema.StatusInner) {
		modifier(out, "inner")
	}
	if st.Has(sema.StatusCompanion) {
		modifier(out, "companion")
	}
	if st.Has(sema.StatusData) {
		modifier(out, "data")
	}
	if st.Has(sema.StatusFunInterface) && !isJavaInterface {
		modifier(out, "fun")
	}
	if all {
		if st.Has(sema.StatusInline) {
			modifier(out, "inline")
		}
		if isValueClass {
			modifier(out, "value")
		}
		if st.Has(sema.StatusOperator) {
			modifier(out, "operator")
		}
		if st.Has(sema.StatusInfix) {
			modifier(out, "infix")
		}
		if st.Has(sema.StatusTailrec) {
			modifier(out, "tailrec")
		}
	}
	if st.Has(sema.StatusSuspend) {
		modifier(out, "suspend")
	}
	if all {
		if st.Has(sema.StatusConst) {
			modifier(out, "const")
		}
		if st.Has(sema.StatusLateinit) {
			modifier(out, "lateinit")
		}
	}
}

// class is FirRenderer.visitRegularClass / visitTypeAlias / visitAnonymousObject.
func (s *symbolRenderer) class(c sema.ClassSymbol, out *strings.Builder) {
	d := c.Data()
	if d.Like.Tag == sema.LikeAnonymousObject {
		out.WriteString("object : ")
		// TYPE_PARAMETER_OWNER_SYMBOL renders without a resolver: the supertypes of an anonymous
		// object are resolved with it (FirRenderer reads its superTypeRefs). The Rust port panics
		// here (R17 of docs/GO_REWRITE.md).
		supertypes, ok := c.Data().Supertypes.Get()
		if !ok && s.r != nil {
			supertypes = s.r.Supertypes(c)
		}
		s.separatedTypes(supertypes, out)
		return
	}
	if s.modifiers != modsNone {
		st := s.mustResolver().ClassStatus(c)
		isJavaInterface := d.Like.Tag == sema.LikeClass && d.Like.Class == sema.KindInterface && d.Origin.IsJava()
		s.memberModifiers(st, false, isJavaInterface, staticPolicy(d.Origin, false), st.Has(sema.StatusValueClass), out)
	}
	if d.Like.Tag == sema.LikeTypeAlias {
		out.WriteString("typealias")
	} else {
		switch d.Like.Class {
		case sema.KindClass:
			out.WriteString("class")
		case sema.KindInterface:
			out.WriteString("interface")
		case sema.KindEnumClass:
			out.WriteString("enum class")
		case sema.KindEnumEntry:
			out.WriteString("enum entry")
		case sema.KindAnnotationClass:
			out.WriteString("annotation class")
		case sema.KindObject:
			out.WriteString("object")
		}
	}
	out.WriteByte(' ')
	out.WriteString(d.ClassId.ShortName().String())
	if len(d.TypeParameters) > 0 {
		out.WriteByte('<')
		for i, p := range d.TypeParameters {
			if i > 0 {
				out.WriteString(", ")
			}
			s.typeParameterRef(p, d.Like.Tag != sema.LikeTypeAlias && !IsOwnTypeParameter(p, c), out)
		}
		out.WriteByte('>')
	}
	if s.modifiers == modsNone {
		return
	}
	if d.Like.Tag == sema.LikeTypeAlias {
		if e, ok := d.AliasExpansion.Get(); ok {
			out.WriteString(" = " + s.types.RenderTypeRef(e))
		}
		return
	}
	if sts := s.mustResolver().Supertypes(c); len(sts) > 0 {
		out.WriteString(" : ")
		s.separatedTypes(sts, out)
	}
}

func (s *symbolRenderer) separatedTypes(types []sema.TypeId, out *strings.Builder) {
	for i, t := range types {
		if i > 0 {
			out.WriteString(", ")
		}
		out.WriteString(s.types.RenderTypeRef(t))
	}
}

func (s *symbolRenderer) typeParameters(params []sema.TypeParamId, out *strings.Builder) {
	if len(params) == 0 {
		return
	}
	out.WriteByte('<')
	for i, p := range params {
		if i > 0 {
			out.WriteString(", ")
		}
		s.typeParameterRef(p, false, out)
	}
	out.WriteByte('>')
}

// typeParameterRef is renderTypeParameter(typeParameter, forOuterTypeRef): bounds other than a
// nullable Any are rendered.
func (s *symbolRenderer) typeParameterRef(p sema.TypeParamId, forOuterTypeRef bool, out *strings.Builder) {
	d := p.Data()
	if d.IsReified && s.modifiers != modsNone {
		out.WriteString("reified ")
	}
	switch d.Variance {
	case sema.In:
		out.WriteString("in ")
	case sema.Out:
		out.WriteString("out ")
	}
	if forOuterTypeRef {
		out.WriteString("Outer(" + d.Name.String() + ")")
	} else {
		out.WriteString(d.Name.String())
	}
	bs, _ := d.Bounds.Get()
	var bounds []sema.TypeId
	for _, b := range bs {
		if !(b.IsMarkedNullable() && isAnyClass(b)) {
			bounds = append(bounds, b)
		}
	}
	if len(bounds) > 0 {
		out.WriteString(" : ")
		s.separatedTypes(bounds, out)
	}
}

func signatureOf(c sema.CallableSymbol) *sema.Signature {
	if sig, ok := c.Data().Signature.Get(); ok && sig != nil {
		return sig
	}
	return &sema.Signature{}
}

func (s *symbolRenderer) returnType(c sema.CallableSymbol, out *strings.Builder) {
	out.WriteString(": ")
	if t, ok := c.Data().ReturnType.Get(); ok {
		out.WriteString(s.types.RenderTypeRef(t))
	}
}

// callable is FirRenderer.visitCallableDeclaration (and visitConstructor, visitValueParameter,
// visitPropertyAccessor).
func (s *symbolRenderer) callable(c sema.CallableSymbol, out *strings.Builder) {
	d := c.Data()
	sig := signatureOf(c)
	switch d.Kind {
	case sema.CallableValueParameter:
		out.WriteString(d.Id.Name.String() + ": ")
		if t, ok := d.ReturnType.Get(); ok {
			out.WriteString(s.types.RenderTypeRef(t))
		}
		return
	case sema.CallableConstructor:
		s.contexts(sig.ContextParameters, out)
		if s.modifiers == modsAll {
			modifier(out, modifierVisibility(s.status(c).Visibility))
		}
		if s.modifiers != modsNone {
			st := s.status(c)
			if st.Has(sema.StatusExpect) {
				modifier(out, "expect")
			}
			if st.Has(sema.StatusActual) {
				modifier(out, "actual")
			}
		}
		if outer, ok := s.innerConstructorOuter(c); ok {
			out.WriteString(s.types.Render(outer) + ".")
		}
		out.WriteString("constructor")
		s.typeParameters(s.constructorTypeParameters(c), out)
		if s.modifiers != modsNone {
			s.valueParameters(sig.ValueParameters, out)
		} else {
			out.WriteString("()")
		}
		s.returnType(c, out)
		return
	case sema.CallablePropertyAccessor:
		if strings.HasPrefix(d.Id.Name.String(), "<get-") {
			out.WriteString("get")
		} else {
			out.WriteString("set")
		}
		s.valueParameters(sig.ValueParameters, out)
		s.returnType(c, out)
		return
	}
	s.contexts(sig.ContextParameters, out)
	isLocal := d.Kind == sema.CallableLocalVariable || (d.Origin.Kind == sema.OriginLocal && d.Kind == sema.CallableProperty && d.DispatchClass == 0)
	if s.modifiers != modsNone && d.Kind != sema.CallableLocalVariable {
		s.memberModifiers(s.status(c), isLocal, false, staticPolicy(d.Origin, d.Kind == sema.CallableEnumEntry), false, out)
	}
	switch d.Kind {
	case sema.CallableFunction, sema.CallableAnonymousFunction:
		out.WriteString("fun")
	case sema.CallableProperty, sema.CallableLocalVariable, sema.CallableSyntheticProperty:
		if isLocal {
			out.WriteString("local ")
		}
		if isVarCallable(c, s.status(c)) {
			out.WriteString("var")
		} else {
			out.WriteString("val")
		}
	case sema.CallableField:
		out.WriteString("field")
	case sema.CallableEnumEntry:
		out.WriteString("enum entry")
	default:
		out.WriteString("unknown")
	}
	if len(d.TypeParameters) > 0 {
		out.WriteByte(' ')
		s.typeParameters(d.TypeParameters, out)
	}
	out.WriteByte(' ')
	if sig.Receiver != 0 {
		out.WriteString(s.types.RenderTypeRef(sig.Receiver) + ".")
	}
	out.WriteString(d.Id.Name.String())
	if (d.Kind == sema.CallableFunction || d.Kind == sema.CallableAnonymousFunction) && s.modifiers != modsNone {
		s.valueParameters(sig.ValueParameters, out)
	}
	if s.modifiers == modsNone {
		return
	}
	s.returnType(c, out)
}

// constructorTypeParameters is calls::symbol_utils::type_parameters of a constructor.
func (s *symbolRenderer) constructorTypeParameters(c sema.CallableSymbol) []sema.TypeParamId {
	d := c.Data()
	isTypeAliasConstructor := d.Origin.Kind == sema.OriginSynthetic && d.Origin.Synthetic == sema.SynTypeAliasConstructor
	if len(d.TypeParameters) == 0 && !isTypeAliasConstructor && d.DispatchClass != 0 && s.r != nil {
		if cls, ok := s.r.ClassLike(s.session, d.DispatchClass); ok {
			all := cls.Data().TypeParameters
			own := 0
			for own < len(all) && IsOwnTypeParameter(all[own], cls) {
				own++
			}
			return all[:own]
		}
	}
	return d.TypeParameters
}

// innerConstructorOuter is the outer class type of an inner class constructor
// (dispatchReceiverType).
func (s *symbolRenderer) innerConstructorOuter(c sema.CallableSymbol) (sema.TypeId, bool) {
	d := c.Data()
	if d.Origin.Kind == sema.OriginSynthetic && d.Origin.Synthetic == sema.SynTypeAliasConstructor {
		return 0, false
	}
	if d.DispatchClass == 0 {
		return 0, false
	}
	r := s.mustResolver()
	class, ok := r.ClassLike(s.session, d.DispatchClass)
	if !ok || !r.ClassStatus(class).Has(sema.StatusInner) {
		return 0, false
	}
	outerId, ok := class.ClassId().Outer()
	if !ok {
		return 0, false
	}
	outer, ok := r.ClassLike(s.session, outerId)
	if !ok {
		return 0, false
	}
	return memberscope.DefaultType(outer), true
}

func (s *symbolRenderer) contexts(params []sema.ValueParam, out *strings.Builder) {
	if len(params) == 0 {
		return
	}
	out.WriteString("context(")
	for i := range params {
		if i > 0 {
			out.WriteString(", ")
		}
		s.valueParameter(&params[i], out)
	}
	out.WriteString(") ")
}

func (s *symbolRenderer) valueParameters(params []sema.ValueParam, out *strings.Builder) {
	out.WriteByte('(')
	for i := range params {
		if i > 0 {
			out.WriteString(", ")
		}
		s.valueParameter(&params[i], out)
	}
	out.WriteByte(')')
}

// valueParameter is FirCallableSignatureRenderer.renderParameter (for readability: vararg
// element types, " = ..." defaults, _ for unused names).
func (s *symbolRenderer) valueParameter(p *sema.ValueParam, out *strings.Builder) {
	if p.IsCrossinline {
		out.WriteString("crossinline ")
	}
	if p.IsNoinline {
		out.WriteString("noinline ")
	}
	if p.VarargElement != 0 {
		out.WriteString("vararg ")
	}
	if p.Name != sema.KnownNoNameProvided {
		if p.Name == sema.KnownUnderscoreForUnusedVar {
			out.WriteByte('_')
		} else {
			out.WriteString(p.Name.String())
		}
		out.WriteString(": ")
	}
	if p.VarargElement != 0 {
		out.WriteString(s.types.Render(p.VarargElement))
	} else {
		out.WriteString(s.types.RenderTypeRef(p.Type))
	}
	if p.HasDefault {
		out.WriteString(" = ...")
	}
}

// CallableStatus is the resolved status of a callable, or before STATUS (header-phase
// diagnostics) the declared one of its source declaration (copies: of their original).
func CallableStatus(r *Resolver, c sema.CallableSymbol) sema.Status {
	d := c.Data()
	if st, ok := d.Status.Get(); ok {
		return st
	}
	if d.Origin.Kind == sema.OriginSource {
		session, idx := r.FileLoc(d.Origin.File)
		return ProvisionalCallableStatus(r.Session(session).File(idx), d.Origin.Decl)
	}
	if d.Original != 0 {
		return CallableStatus(r, d.Original)
	}
	panic(fmt.Sprintf("resolver: status of %v (%v) is not resolved", d.Id, d.Origin.Kind))
}

// staticPolicy is DiagnosticStaticPolicy.renderStatic ("": none).
func staticPolicy(o sema.Origin, isEnumEntry bool) string {
	switch {
	case isEnumEntry:
		return ""
	case o.IsJava():
		return "static"
	}
	return "companion"
}

func isVarCallable(c sema.CallableSymbol, st sema.Status) bool {
	d := c.Data()
	if d.Kind == sema.CallableSyntheticProperty {
		a, ok := d.Accessors.Get()
		return ok && a.Setter != 0
	}
	return st.Has(sema.StatusIsVar)
}

func isAnyClass(t sema.TypeId) bool {
	return t.Kind() == sema.KClass && t.ClassId() == sema.StandardClassIDs().Any
}

// UnresolvedReferenceArgs are the arguments of UNRESOLVED_REFERENCE (receiverType 0: none).
func UnresolvedReferenceArgs(name, operatorToken string, receiverType sema.TypeId) []string {
	operator := ""
	if strings.TrimSpace(operatorToken) != "" {
		operator = " for operator '" + operatorToken + "'"
	}
	receiver := ""
	if receiverType != 0 {
		// unwrapToSimpleTypeUsingLowerBound() as? ConeClassLikeType.
		if t := receiverType.LowerBoundIfFlexible(); t.Kind() == sema.KClass && !ts.HasError(t) {
			receiver = " on receiver of type '" + RenderTypeArg(t) + "'"
		}
	}
	return []string{name, operator, receiver}
}

// InvisibleReferenceArgs is toInvisibleReferenceDiagnostic: INVISIBLE_REFERENCE(symbol,
// visibility, containing class).
func InvisibleReferenceArgs(r *Resolver, session sema.SessionId, s Sym) []string {
	return invisibleReferenceArgs(r, s, RenderSym(r, session, s))
}

// deferredInvisibleReferenceArgs is InvisibleReferenceArgs with the symbol rendered at
// expansion (DeferredSymRendering): nothing of the symbol is rendered now.
func deferredInvisibleReferenceArgs(r *Resolver, session sema.SessionId, s Sym) []string {
	return invisibleReferenceArgs(r, s, DeferredSymRendering(session, s))
}

func invisibleReferenceArgs(r *Resolver, s Sym, rendered string) []string {
	var visibility sema.Visibility
	var containing sema.ClassId
	switch {
	case s.Callable != 0:
		visibility, containing = CallableStatus(r, s.Callable).Visibility, s.Callable.Data().Id.Class
	case s.Class != 0:
		visibility = r.ClassStatus(s.Class).Visibility
		containing, _ = s.Class.ClassId().Outer()
	default:
		panic("resolver: INVISIBLE_REFERENCE of a type parameter")
	}
	return []string{rendered, RenderVisibility(visibility), NameOfDeclarationOrFile(containing)}
}
