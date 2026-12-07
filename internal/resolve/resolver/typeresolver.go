package resolver

// Port of type_resolver.rs: FirSpecificTypeResolverTransformer + FirTypeResolverImpl over the
// HIR type refs of one arena (the file arena, or a body arena with its local symbols).

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// TypeResolutionConfiguration is TypeResolutionConfiguration.
type TypeResolutionConfiguration struct {
	// Scopes are innermost first.
	Scopes []Scope
	// ContainingClasses are containingClassDeclarations (outermost first).
	ContainingClasses []sema.ClassSymbol
}

// ConeDiagKind tags a ConeDiag (the ConeDiagnostics of type resolution).
type ConeDiagKind uint8

const (
	ConeNone ConeDiagKind = iota
	// ConeUnresolvedTypeQualifier is ConeUnresolvedTypeQualifierError with the smallest
	// unresolvable prefix (Parts).
	ConeUnresolvedTypeQualifier
	// ConeTypeVisibility is ConeTypeVisibilityError (INVISIBLE_REFERENCE on the last part of the
	// prefix: Symbol, Source).
	ConeTypeVisibility
	// ConeVisibility is ConeVisibilityError on non-user types (Symbol).
	ConeVisibility
	// ConeWrongNumberOfTypeArguments is ConeWrongNumberOfTypeArgumentsError (Desired, Symbol,
	// Source, OnList).
	ConeWrongNumberOfTypeArguments
	// ConeTypeArgumentsForOuterClassWhenNestedReferenced (Source: the part).
	ConeTypeArgumentsForOuterClassWhenNestedReferenced
	// ConeOuterClassArgumentsRequired (Symbol).
	ConeOuterClassArgumentsRequired
	// ConeUnexpectedTypeArguments is ConeUnexpectedTypeArgumentsError (type arguments on a type
	// parameter; Source: the part).
	ConeUnexpectedTypeArguments
	ConeEnumEntryAsType
	// ConeIsEnumEntry: an enum entry named in the type of is.
	ConeIsEnumEntry
	// ConeAmbiguity is ConeAmbiguityError with successful candidates (Candidates).
	ConeAmbiguity
	ConeLoopInSupertype
	ConeRecursiveTypealiasExpansion
	ConeTypeParameterSupertype
	// ConeForbiddenIntersection is reported by FirDefinitelyNotNullableChecker.
	ConeForbiddenIntersection
	// ConeCyclicTypeBound is reported by FirCyclicTypeBoundsChecker.
	ConeCyclicTypeBound
	// ConeRawBuilder is a diagnostic created by the raw builder (reported elsewhere).
	ConeRawBuilder
	// ConeUnsupported is not modeled (union types, ...).
	ConeUnsupported
)

var coneDiagNames = [...]string{"None", "UnresolvedTypeQualifier", "TypeVisibility", "Visibility", "WrongNumberOfTypeArguments",
	"TypeArgumentsForOuterClassWhenNestedReferenced", "OuterClassArgumentsRequired", "UnexpectedTypeArguments", "EnumEntryAsType", "IsEnumEntry",
	"Ambiguity", "LoopInSupertype", "RecursiveTypealiasExpansion", "TypeParameterSupertype", "ForbiddenIntersection", "CyclicTypeBound", "RawBuilder",
	"Unsupported"}

type namedPart struct {
	name   sema.Name
	source sema.Source
}

// ConeDiag is a ConeDiagnostic of type resolution (the fields of Kind).
type ConeDiag struct {
	Kind       ConeDiagKind
	Parts      []namedPart
	Symbol     sema.ClassSymbol
	Source     sema.Source
	Desired    int
	OnList     bool
	Candidates []Sym
}

// ConeDiagToDiagnostic maps a type-ref diagnostic to the FIR diagnostic (toFirDiagnostics)
// reported on the error type ref with source.
func ConeDiagToDiagnostic(r *Resolver, session sema.SessionId, file sema.FileId, source sema.Source, d *ConeDiag) (Diagnostic, bool) {
	e := func(src sema.Source, p Positioning, factory string, args ...string) (Diagnostic, bool) {
		return ErrorDiagnostic(file, src, p, factory, args...), true
	}
	switch d.Kind {
	case ConeUnresolvedTypeQualifier:
		if len(d.Parts) == 0 {
			return Diagnostic{}, false
		}
		last := d.Parts[len(d.Parts)-1]
		if source.IsReal() {
			return e(last.source, Position(PositionReferencedNameByQualified), "UNRESOLVED_REFERENCE", UnresolvedReferenceArgs(last.name.String(), "", 0)...)
		}
		names := make([]string, len(d.Parts))
		for i, p := range d.Parts {
			names[i] = p.name.String()
		}
		return e(source, Position(PositionReferencedNameByQualified), "UNRESOLVED_REFERENCE", UnresolvedReferenceArgs(strings.Join(names, "."), "", 0)...)
	case ConeTypeVisibility:
		return e(d.Source, Position(PositionReferenceByQualified), "INVISIBLE_REFERENCE", deferredInvisibleReferenceArgs(r, session, ClassSym(d.Symbol))...)
	case ConeVisibility:
		return e(source, Position(PositionReferenceByQualified), "INVISIBLE_REFERENCE", deferredInvisibleReferenceArgs(r, session, ClassSym(d.Symbol))...)
	case ConeWrongNumberOfTypeArguments:
		p := Position(PositionTypeArgumentListOrSelf)
		if d.OnList {
			p = Position(PositionTypeArgumentListOfQualifierPart)
		}
		return e(d.Source, p, "WRONG_NUMBER_OF_TYPE_ARGUMENTS", fmt.Sprint(d.Desired), DeferredSymRendering(session, ClassSym(d.Symbol)))
	case ConeTypeArgumentsForOuterClassWhenNestedReferenced:
		return e(d.Source, Position(PositionTypeArgumentListOfQualifierPart), "TYPE_ARGUMENTS_FOR_OUTER_CLASS_WHEN_NESTED_REFERENCED")
	case ConeOuterClassArgumentsRequired:
		return e(source, Position(PositionDefault), "OUTER_CLASS_ARGUMENTS_REQUIRED", OuterClassArgumentsRequired(d.Symbol))
	case ConeUnexpectedTypeArguments:
		return e(d.Source, Position(PositionTypeArgumentListOfQualifierPart), "TYPE_ARGUMENTS_NOT_ALLOWED", "for type parameters")
	case ConeEnumEntryAsType:
		return e(source, Position(PositionSelectorByQualified), "ENUM_ENTRY_AS_TYPE")
	case ConeIsEnumEntry:
		return e(source, Position(PositionDefault), "IS_ENUM_ENTRY")
	case ConeAmbiguity:
		var b strings.Builder
		for _, c := range d.Candidates {
			b.WriteString("\n" + DeferredSymRendering(session, c))
		}
		return e(source, Position(PositionReferenceByQualified), "OVERLOAD_RESOLUTION_AMBIGUITY", b.String())
	case ConeLoopInSupertype:
		return e(source, Position(PositionDefault), "CYCLIC_INHERITANCE_HIERARCHY")
	case ConeRecursiveTypealiasExpansion:
		return e(source, Position(PositionDefault), "RECURSIVE_TYPEALIAS_EXPANSION")
	case ConeTypeParameterSupertype:
		return e(source, Position(PositionDefault), "SUPERTYPE_NOT_A_CLASS_OR_INTERFACE", "it is a type parameter")
	}
	return Diagnostic{}, false
}

// OuterClassArgumentsRequired is RENDER_CLASS_OR_OBJECT_NAME_QUOTED: class 'Inner' (short name).
func OuterClassArgumentsRequired(c sema.ClassSymbol) string {
	st, ok := c.Data().Status.Get()
	prefix := "object"
	switch l := c.Data().Like; l.Tag {
	case sema.LikeTypeAlias:
		prefix = "typealias"
	case sema.LikeClass:
		switch {
		case ok && st.Has(sema.StatusCompanion):
			prefix = "companion object"
		case l.Class == sema.KindInterface:
			prefix = "interface"
		case l.Class == sema.KindEnumClass:
			prefix = "enum class"
		case l.Class == sema.KindEnumEntry:
			prefix = "enum entry"
		case c.ClassId().IsLocal():
			prefix = "object"
		default:
			prefix = "class"
		}
	}
	return prefix + " '" + c.ClassId().ShortName().String() + "'"
}

// ResolvedType is a resolved type reference: the cone type and the diagnostic of the error type
// ref (Kind ConeNone: none).
type ResolvedType struct {
	Type       sema.TypeId
	Diagnostic ConeDiag
}

func (t *ResolvedType) IsError() bool { return t.Diagnostic.Kind != ConeNone || t.Type.IsError() }

type applicability uint8

const (
	appHidden applicability = iota
	appVisibilityError
	appResolved
)

type candidateSymbol struct {
	classifier ScopeClassifier
	enumEntry  sema.CallableSymbol
}

func (c candidateSymbol) class() (sema.ClassSymbol, bool) {
	return c.classifier.Class, c.enumEntry == 0 && c.classifier.Class != 0
}

type typeCandidate struct {
	symbol          candidateSymbol
	substitution    ScopeSubstitution
	hasSubstitution bool
	visibilityError bool
}

type resolutionResultKind uint8

const (
	resUnresolved resolutionResultKind = iota
	resResolved
	resAmbiguity
)

type typeResolutionResult struct {
	kind       resolutionResultKind
	candidate  typeCandidate
	candidates []candidateSymbol
}

// collector is FirTypeCandidateCollector.
type collector struct {
	candidates    []typeCandidate
	applicability applicability
	hasApp        bool
}

// LocalSymbols maps the local declarations of a body arena to symbols (body resolution).
type LocalSymbols interface {
	TypeParameter(decl sema.DeclId) (sema.TypeParamId, bool)
}

// TypeResolver resolves the type refs of one file's arena (FirSpecificTypeResolverTransformer
// + FirTypeResolverImpl).
type TypeResolver struct {
	R           *Resolver
	Session     sema.SessionId
	File        *hir.File
	FileSymbols *FileSymbols
	// Body is the body arena whose type refs are resolved (nil: the file arena), with the
	// symbols of its local declarations.
	Body   *hir.Body
	Locals LocalSymbols
	// ExpandTypeAliases is expandTypeAliases of the transformer (false while resolving
	// supertypes).
	ExpandTypeAliases bool
	// BareTypesAllowed is withBareTypes: the next user type may omit its type arguments.
	BareTypesAllowed bool
	// IsOperandOfIsOperator is withIsOperandOfIsOperator.
	IsOperandOfIsOperator bool
	// Diagnostics of error type refs met so far.
	Diagnostics []Diagnostic
	// TypeAnnotationClasses are the resolved classes of the type annotations met so far.
	TypeAnnotationClasses []ExprClass
	// AliasedAnnotationTypes are the resolved types of the annotations met so far whose type ref
	// names a type alias (the expanded type with its abbreviation).
	AliasedAnnotationTypes []ExprType
}

type ExprClass struct {
	Expr  sema.ExprId
	Class sema.ClassId
}

type ExprType struct {
	Expr sema.ExprId
	Type sema.TypeId
}

func NewTypeResolver(r *Resolver, session sema.SessionId, fileIdx uint32, expandTypeAliases bool) *TypeResolver {
	s := r.Session(session)
	return &TypeResolver{R: r, Session: session, File: s.File(fileIdx), FileSymbols: &s.Sources.FileSymbols[fileIdx], ExpandTypeAliases: expandTypeAliases}
}

// NewBodyTypeResolver is a resolver for the type refs of a body arena.
func NewBodyTypeResolver(r *Resolver, session sema.SessionId, fileIdx uint32, body *hir.Body, locals LocalSymbols) *TypeResolver {
	t := NewTypeResolver(r, session, fileIdx, true)
	t.Body, t.Locals = body, locals
	return t
}

func (t *TypeResolver) arena() *hir.Body {
	if t.Body != nil {
		return t.Body
	}
	return &t.File.Arena
}

func (t *TypeResolver) report(source sema.Source, d *ConeDiag) {
	if diag, ok := ConeDiagToDiagnostic(t.R, t.Session, t.File.Id, source, d); ok {
		t.Diagnostics = append(t.Diagnostics, diag)
	}
}

// ResolveTypeRef is transformTypeRef: resolves id and reports its error (and the errors of
// nested type refs); false for implicit type refs (resolved later).
func (t *TypeResolver) ResolveTypeRef(cfg *TypeResolutionConfiguration, id sema.TypeRefId) (ResolvedType, bool) {
	tr := t.arena().TypeRef(id)
	if _, ok := tr.Kind.(*hir.ImplicitTypeRef); ok {
		return ResolvedType{}, false
	}
	source := tr.Source
	resolved := t.resolveType(cfg, id)
	if resolved.Diagnostic.Kind != ConeNone {
		d := resolved.Diagnostic
		t.report(source, &d)
	}
	return resolved, true
}

func okType(ty sema.TypeId) ResolvedType { return ResolvedType{Type: ty} }

func errorOther(text string) sema.TypeId {
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: text})
}

func (t *TypeResolver) resolveType(cfg *TypeResolutionConfiguration, id sema.TypeRefId) ResolvedType {
	tr := t.arena().TypeRef(id)
	annotations := tr.Annotations
	switch k := tr.Kind.(type) {
	case *hir.ImplicitTypeRef:
		panic(fmt.Sprintf("resolver: implicit type ref %v reached type resolution", id))
	case *hir.ImplicitBuiltinTypeRef:
		return okType(sema.ClassType(k.Class, nil, false))
	case *hir.ImplicitNullableAnyTypeRef:
		return okType(ts.Standard().NullableAny)
	case *hir.ResolvedTypeRef:
		return okType(k.Type)
	case *hir.TypeParameterTypeRef:
		if !k.Param.IsFile && t.Locals != nil {
			p, ok := t.Locals.TypeParameter(k.Param.Id)
			if !ok {
				panic(fmt.Sprintf("resolver: local type parameter ref %v maps to no type parameter", k.Param.Id))
			}
			return okType(sema.TypeParameterType(p, false))
		}
		s := t.FileSymbols.Get(k.Param.Id)
		if s.Kind != DeclTypeParameter {
			panic(fmt.Sprintf("resolver: type parameter ref %v maps to %+v", k.Param.Id, s))
		}
		return okType(sema.TypeParameterType(s.Param, false))
	case *hir.GeneratedTypeRef:
		args := make([]sema.Projection, len(k.Args))
		for i, a := range k.Args {
			r, ok := t.ResolveTypeRef(cfg, a)
			if !ok {
				panic("resolver: implicit type argument in generated type ref")
			}
			args[i] = sema.InvariantOf(r.Type)
		}
		return okType(sema.ClassType(k.Class, args, false))
	case *hir.ErrorTypeRef:
		if k.PartiallyResolved != 0 {
			t.ResolveTypeRef(cfg, k.PartiallyResolved)
		}
		if k.Diagnostic.Kind == hir.DiagSyntax {
			return ResolvedType{Type: sema.ErrorType(sema.ErrorKind{Tag: sema.ErrSyntax, Text: k.Diagnostic.Message}), Diagnostic: ConeDiag{Kind: ConeRawBuilder}}
		}
		return ResolvedType{Type: errorOther("raw builder error"), Diagnostic: ConeDiag{Kind: ConeRawBuilder}}
	case *hir.DynamicTypeRef:
		attrs := t.computeTypeAttributes(cfg, annotations, false)
		lower := sema.ClassType(sema.StandardClassIDs().Nothing, nil, false)
		ty := sema.Intern(sema.TypeSpec{Kind: sema.KDynamic, Lower: lower, Upper: ts.Standard().NullableAny, Attrs: &attrs})
		if tr.Source.IsReal() {
			t.Diagnostics = append(t.Diagnostics, ErrorDiagnostic(t.File.Id, tr.Source, Position(PositionDefault), "UNSUPPORTED", "Dynamic type is only supported in Kotlin JS."))
		}
		return okType(ty)
	case *hir.IntersectionTypeRef:
		l, lok := t.ResolveTypeRef(cfg, k.Left)
		t.ResolveTypeRef(cfg, k.Right)
		if lok && l.Type.Kind() == sema.KTypeParameter {
			return okType(sema.DefinitelyNotNullType(l.Type))
		}
		return ResolvedType{Type: errorOther("forbidden intersection"), Diagnostic: ConeDiag{Kind: ConeForbiddenIntersection}}
	case *hir.UnionTypeRef:
		for _, x := range k.Types {
			t.ResolveTypeRef(cfg, x)
		}
		return ResolvedType{Type: errorOther("union types"), Diagnostic: ConeDiag{Kind: ConeUnsupported}}
	case *hir.FunctionTypeRef:
		// Bare types are allowed for the cast type itself, not for the types of a function
		// type (R22: the Rust kestrel lets the first nested user type, `G` of `x as G.(G) -> G`,
		// take the flag).
		t.BareTypesAllowed = false
		return t.createFunctionType(cfg, k, annotations)
	case *hir.UserTypeRef:
		bare := t.BareTypesAllowed
		t.BareTypesAllowed = false
		return t.resolveUserTypeRef(cfg, k.Qualifier, k.Nullable, annotations, bare)
	}
	panic(fmt.Sprintf("resolver: unexpected type ref %T", tr.Kind))
}

func (t *TypeResolver) resolvedOrError(cfg *TypeResolutionConfiguration, id sema.TypeRefId) sema.TypeId {
	if r, ok := t.ResolveTypeRef(cfg, id); ok {
		return r.Type
	}
	return errorOther("implicit type in type position")
}

// createFunctionType is createFunctionType.
func (t *TypeResolver) createFunctionType(cfg *TypeResolutionConfiguration, f *hir.FunctionTypeRef, annotations []sema.ExprId) ResolvedType {
	var params []sema.Projection
	for _, c := range f.ContextParameters {
		params = append(params, sema.InvariantOf(t.resolvedOrError(cfg, c)))
	}
	if f.Receiver != 0 {
		params = append(params, sema.InvariantOf(t.resolvedOrError(cfg, f.Receiver)))
	}
	for _, p := range f.Parameters {
		ty := t.resolvedOrError(cfg, p.TypeRef)
		if p.Name != 0 {
			ty = withParameterNameAttribute(ty, p.Name)
		}
		params = append(params, sema.InvariantOf(ty))
	}
	params = append(params, sema.InvariantOf(t.resolvedOrError(cfg, f.ReturnType)))
	kind := sema.FunctionKind
	if f.IsSuspend {
		kind = sema.SuspendFunctionKind
	}
	arity := len(f.ContextParameters) + len(f.Parameters)
	if f.Receiver != 0 {
		arity++
	}
	attrs := t.computeTypeAttributes(cfg, annotations, true)
	if f.Receiver != 0 {
		attrs.Flags |= sema.AttrExtensionFunctionType
	}
	if len(f.ContextParameters) > 0 {
		attrs.ContextFunctionTypeParams = uint8(len(f.ContextParameters))
	}
	return okType(sema.ClassTypeWithAttrs(kind.NumberedClassId(arity), params, f.Nullable, &attrs))
}

// computeTypeAttributes is computeTypeAttributes: resolves the annotation types of a type ref
// and maps the compiler attributes; other annotations are kept as custom attributes.
func (t *TypeResolver) computeTypeAttributes(cfg *TypeResolutionConfiguration, annotations []sema.ExprId, allowExtensionFunctionType bool) sema.Attrs {
	var attrs sema.Attrs
	ids := sema.StandardClassIDs()
	for _, a := range annotations {
		classId, ok := t.ResolveAnnotationType(cfg, a)
		if !ok {
			continue
		}
		t.TypeAnnotationClasses = append(t.TypeAnnotationClasses, ExprClass{a, classId})
		switch classId {
		case ids.Annotations.ExtensionFunctionType:
			if allowExtensionFunctionType {
				attrs.Flags |= sema.AttrExtensionFunctionType
			}
		case ids.Annotations.UnsafeVariance:
			attrs.Flags |= sema.AttrUnsafeVariance
		case ids.Annotations.Exact:
			attrs.Flags |= sema.AttrExact
		case ids.Annotations.NoInfer:
			attrs.Flags |= sema.AttrNoInfer
		case ids.Annotations.ParameterName:
			if attrs.Flags&sema.AttrParameterName == 0 {
				attrs.Flags |= sema.AttrParameterName
				attrs.ParameterName = t.parameterNameArgument(a)
			}
			attrs.Annotations = append(attrs.Annotations, classId)
		default:
			attrs.Annotations = append(attrs.Annotations, classId)
		}
	}
	return attrs
}

// parameterNameArgument is the string literal passed as name to a @ParameterName annotation of
// a type ref (0: none).
func (t *TypeResolver) parameterNameArgument(annotation sema.ExprId) sema.Name {
	call, ok := t.arena().Expr(annotation).Kind.(*hir.AnnotationCall)
	if !ok || len(call.Arguments) != 1 {
		return 0
	}
	a := call.Arguments[0]
	if !(a.Kind == hir.ArgPositional || (a.Kind == hir.ArgNamed && a.Name.String() == "name")) {
		return 0
	}
	var expr *hir.Expr
	if t.Body != nil {
		expr = t.Body.Expr(a.Expr)
	} else {
		expr = t.File.Body(call.ArgumentsBody).Expr(a.Expr)
	}
	if lit, ok := expr.Kind.(*hir.Literal); ok && lit.Value.Kind == hir.ValString {
		return sema.NewName(lit.Value.S)
	}
	return 0
}

// ResolveAnnotationType resolves the type of an annotation call (transformAnnotationCall of the
// TYPES phase): the expanded class id of the annotation, if resolved.
func (t *TypeResolver) ResolveAnnotationType(cfg *TypeResolutionConfiguration, annotation sema.ExprId) (sema.ClassId, bool) {
	call, ok := t.arena().Expr(annotation).Kind.(*hir.AnnotationCall)
	if !ok {
		panic(fmt.Sprintf("resolver: annotation %v is not an annotation call", annotation))
	}
	r, ok := t.ResolveTypeRef(cfg, call.TypeRef)
	if !ok || r.Type.IsError() {
		return 0, false
	}
	if r.Type.Attrs().Abbreviation != 0 || r.Type.Kind() != sema.KClass {
		t.AliasedAnnotationTypes = append(t.AliasedAnnotationTypes, ExprType{annotation, r.Type})
	}
	if r.Type.Kind() != sema.KClass {
		return 0, false
	}
	return r.Type.ClassId(), true
}

func (t *TypeResolver) resolveTypeProjection(cfg *TypeResolutionConfiguration, p *hir.TypeProjectionRef) sema.Projection {
	switch p.Kind {
	case hir.ProjInvariant:
		return sema.InvariantOf(t.resolvedOrError(cfg, p.TypeRef))
	case hir.ProjIn:
		return sema.InOf(t.resolvedOrError(cfg, p.TypeRef))
	case hir.ProjOut:
		return sema.OutOf(t.resolvedOrError(cfg, p.TypeRef))
	}
	return sema.StarProjection
}

func qualifierParts(q []hir.QualifierPart) []namedPart {
	out := make([]namedPart, len(q))
	for i, p := range q {
		out[i] = namedPart{p.Name, p.Source}
	}
	return out
}

// resolveUserTypeRef is transformTypeRef + resolveType for a FirUserTypeRef, then
// transformType / buildErrorType.
func (t *TypeResolver) resolveUserTypeRef(cfg *TypeResolutionConfiguration, qualifier []hir.QualifierPart, nullable bool, annotations []sema.ExprId, bare bool) ResolvedType {
	partProjections := make([][]sema.Projection, len(qualifier))
	for i := range qualifier {
		ps := make([]sema.Projection, len(qualifier[i].TypeArguments))
		for j := range qualifier[i].TypeArguments {
			ps[j] = t.resolveTypeProjection(cfg, &qualifier[i].TypeArguments[j])
		}
		partProjections[i] = ps
	}
	result := t.resolveUserTypeToSymbol(cfg, qualifier)
	resolved := t.resolveUserType(cfg, qualifier, partProjections, &result, nullable, annotations, bare)
	ty, diag := resolved.Type, resolved.Diagnostic
	if result.kind == resResolved && !ty.IsError() {
		if sym, ok := result.candidate.symbol.class(); ok && sym.Data().Like.Tag == sema.LikeTypeAlias {
			ty = t.expandIfTypeAlias(sym, ty)
		}
	}
	if diag.Kind == ConeNone && result.kind == resResolved && result.candidate.visibilityError {
		if sym, ok := result.candidate.symbol.class(); ok {
			diag = ConeDiag{Kind: ConeVisibility, Symbol: sym}
		}
	}
	switch diag.Kind {
	case ConeUnresolvedTypeQualifier:
		n := t.partiallyResolvedQualifierCount(cfg, qualifier)
		diag.Parts = smallestUnresolvablePrefix(diag.Parts, n)
	case ConeVisibility:
		n := t.partiallyResolvedQualifierCount(cfg, qualifier)
		prefix := smallestUnresolvablePrefix(qualifierParts(qualifier), n)
		diag = ConeDiag{Kind: ConeTypeVisibility, Symbol: diag.Symbol, Source: prefix[len(prefix)-1].source}
	}
	return ResolvedType{Type: ty, Diagnostic: diag}
}

// expandIfTypeAlias is expandIfTypeAlias.
func (t *TypeResolver) expandIfTypeAlias(alias sema.ClassSymbol, ty sema.TypeId) sema.TypeId {
	fromLibrary := !alias.Data().Origin.IsSource()
	if !fromLibrary && !t.ExpandTypeAliases {
		return ty
	}
	return t.R.FullyExpandedType(t.Session, ty, t.R.AliasExpansion)
}

// partiallyResolvedQualifierCount is the number of leading qualifier parts that resolve
// (tryCalculatingPartiallyResolvedTypeRef, else calculatePartiallyResolvablePackageSegments).
func (t *TypeResolver) partiallyResolvedQualifierCount(cfg *TypeResolutionConfiguration, qualifier []hir.QualifierPart) int {
	if len(qualifier) > 1 {
		for n := len(qualifier) - 1; n >= 1; n-- {
			prefix := qualifier[:n]
			res := t.resolveUserTypeToSymbol(cfg, prefix)
			if res.kind != resResolved || res.candidate.visibilityError || res.candidate.symbol.enumEntry != 0 {
				continue
			}
			unexpected := false
			if res.candidate.symbol.classifier.Param != 0 {
				for _, p := range prefix {
					if len(p.TypeArguments) > 0 {
						unexpected = true
					}
				}
			}
			if !unexpected {
				return n
			}
		}
	}
	if len(qualifier) <= 1 {
		return 0
	}
	segments := make([]sema.Name, len(qualifier))
	for i, p := range qualifier {
		segments[i] = p.Name
	}
	for len(segments) > 1 {
		segments = segments[:len(segments)-1]
		if t.R.HasPackage(t.Session, sema.FqNameOf(segments...)) {
			return len(segments)
		}
	}
	return 0
}

// resolveUserTypeToSymbol is resolveUserTypeToSymbol.
func (t *TypeResolver) resolveUserTypeToSymbol(cfg *TypeResolutionConfiguration, qualifier []hir.QualifierPart) typeResolutionResult {
	var col collector
	name := qualifier[0].Name
	rest := qualifier[1:]
	process := func(c ScopeClassifier, sub ScopeSubstitution) {
		if resolved, ok := t.resolveSymbol(c, rest); ok {
			t.processCandidate(cfg, &col, resolved, sub, true)
		}
	}
	for i := range cfg.Scopes {
		if col.hasApp && col.applicability == appResolved {
			break
		}
		scope := &cfg.Scopes[i]
		if scope.Kind == ScopeDefaultStarImporting {
			found := false
			scope.Star.processClassifiersByName(t.R, t.Session, name, func(c sema.ClassSymbol) {
				process(ScopeClassifier{Class: c}, ScopeSubstitution{})
				found = col.hasApp && col.applicability == appResolved
			})
			if !found {
				scope.Low.processClassifiersByName(t.R, t.Session, name, func(c sema.ClassSymbol) { process(ScopeClassifier{Class: c}, ScopeSubstitution{}) })
			}
			continue
		}
		scope.ProcessClassifiersByNameWithSubstitution(t.R, t.Session, name, process)
	}
	if !(col.hasApp && col.applicability == appResolved) {
		if sym, ok := t.resolveFullyQualifiedSymbol(qualifier); ok {
			t.processCandidate(cfg, &col, candidateSymbol{classifier: ScopeClassifier{Class: sym}}, ScopeSubstitution{}, false)
		}
	}
	col.candidates = filterOutAmbiguousTypealiases(col.candidates, func(c typeCandidate) (sema.ClassId, bool) {
		if s, ok := c.symbol.class(); ok {
			return s.ClassId(), true
		}
		return 0, false
	})
	switch len(col.candidates) {
	case 0:
		return typeResolutionResult{kind: resUnresolved}
	case 1:
		return typeResolutionResult{kind: resResolved, candidate: col.candidates[0]}
	}
	syms := make([]candidateSymbol, len(col.candidates))
	for i, c := range col.candidates {
		syms[i] = c.symbol
	}
	return typeResolutionResult{kind: resAmbiguity, candidates: syms}
}

// processCandidate is FirTypeCandidateCollector.processCandidate.
func (t *TypeResolver) processCandidate(cfg *TypeResolutionConfiguration, col *collector, symbol candidateSymbol, sub ScopeSubstitution, hasSub bool) {
	app := appResolved
	if c, ok := symbol.class(); ok {
		app = classApplicability(t.R, t.Session, t.File.Id, cfg.ContainingClasses, c)
	}
	if !col.hasApp || app > col.applicability {
		col.applicability, col.hasApp = app, true
		col.candidates = col.candidates[:0]
	}
	if app != col.applicability {
		return
	}
	for _, c := range col.candidates {
		if c.symbol == symbol {
			return
		}
	}
	col.candidates = append(col.candidates, typeCandidate{symbol: symbol, substitution: sub, hasSubstitution: hasSub, visibilityError: app == appVisibilityError})
}

// resolveSymbol is resolveSymbol(symbol, remainingQualifier).
func (t *TypeResolver) resolveSymbol(c ScopeClassifier, rest []hir.QualifierPart) (candidateSymbol, bool) {
	if c.Param != 0 {
		return candidateSymbol{classifier: c}, len(rest) == 0
	}
	if len(rest) == 0 {
		return candidateSymbol{classifier: c}, true
	}
	if s, ok := t.resolveLocalClassChain(c.Class, rest); ok {
		return candidateSymbol{classifier: ScopeClassifier{Class: s}}, true
	}
	if s, ok := t.resolveSymbolWithPrefix(c.Class.ClassId(), rest); ok {
		return candidateSymbol{classifier: ScopeClassifier{Class: s}}, true
	}
	if e, ok := t.resolveEnumEntrySymbol(c.Class.ClassId(), rest); ok {
		return candidateSymbol{enumEntry: e}, true
	}
	return candidateSymbol{}, false
}

// resolveLocalClassChain: the nested classifiers of a local class (A.B with a local A), which
// are not in the symbol provider, through their declared member scopes.
func (t *TypeResolver) resolveLocalClassChain(outermost sema.ClassSymbol, rest []hir.QualifierPart) (sema.ClassSymbol, bool) {
	if !outermost.ClassId().IsLocal() || outermost.Data().Like.Tag != sema.LikeClass {
		return 0, false
	}
	current := outermost
	for _, part := range rest {
		if current.Data().Like.Tag != sema.LikeClass {
			return 0, false
		}
		scope, ok := NestedClassifierScope(current)
		if !ok {
			return 0, false
		}
		var matching sema.ClassSymbol
		scope.ProcessClassifiersByNameWithSubstitution(t.R, t.Session, part.Name, func(c ScopeClassifier, _ ScopeSubstitution) {
			if c.Class != 0 {
				matching = c.Class
			}
		})
		if matching == 0 {
			return 0, false
		}
		current = matching
	}
	return current, true
}

// resolveSymbolWithPrefix is FirQualifierResolverImpl.resolveSymbolWithPrefix.
func (t *TypeResolver) resolveSymbolWithPrefix(prefix sema.ClassId, rest []hir.QualifierPart) (sema.ClassSymbol, bool) {
	rel := prefix.Relative()
	for _, p := range rest {
		rel = rel.Child(p.Name)
	}
	return t.R.ClassLike(t.Session, sema.NewClassId(prefix.Package(), rel, false))
}

// resolveEnumEntrySymbol is resolveEnumEntrySymbol.
func (t *TypeResolver) resolveEnumEntrySymbol(classId sema.ClassId, rest []hir.QualifierPart) (sema.CallableSymbol, bool) {
	if len(rest) == 0 {
		return 0, false
	}
	last, init := rest[len(rest)-1], rest[:len(rest)-1]
	var enumClass sema.ClassSymbol
	var ok bool
	if len(init) == 0 {
		enumClass, ok = t.R.ClassLike(t.Session, classId)
	} else {
		enumClass, ok = t.resolveSymbolWithPrefix(classId, init)
	}
	if !ok {
		return 0, false
	}
	if k, ok := t.R.ClassKind(enumClass); !ok || k != sema.KindEnumClass {
		return 0, false
	}
	m, ok := firjava.ClassMembers(enumClass)
	if !ok {
		return 0, false
	}
	for _, e := range m.EnumEntries {
		if e.Name() == last.Name && e.Kind() == sema.CallableEnumEntry {
			return e, true
		}
	}
	return 0, false
}

// resolveFullyQualifiedSymbol is FirQualifierResolverImpl.resolveFullyQualifiedSymbol.
func (t *TypeResolver) resolveFullyQualifiedSymbol(parts []hir.QualifierPart) (sema.ClassSymbol, bool) {
	if len(parts) <= 1 {
		return 0, false
	}
	names := make([]sema.Name, len(parts))
	for i, p := range parts {
		names[i] = p.Name
	}
	for split := len(parts) - 1; split >= 0; split-- {
		if s, ok := t.R.ClassLike(t.Session, sema.NewClassId(sema.FqNameOf(names[:split]...), sema.FqNameOf(names[split:]...), false)); ok {
			return s, true
		}
	}
	return 0, false
}

// resolveUserType is resolveUserType.
func (t *TypeResolver) resolveUserType(cfg *TypeResolutionConfiguration, qualifier []hir.QualifierPart, partProjections [][]sema.Projection, result *typeResolutionResult,
	nullable bool, annotations []sema.ExprId, bare bool) ResolvedType {
	errorOf := func(d ConeDiag) ResolvedType {
		n := sema.BoolFalse
		if nullable {
			n = sema.BoolTrue
		}
		return ResolvedType{Type: sema.ErrorTypeWith(errorKindOf(&d, qualifier), 0, n), Diagnostic: d}
	}
	var args []sema.Projection
	isPossibleBareType := bare
	if bare {
		for _, p := range qualifier {
			if len(p.TypeArguments) > 0 {
				isPossibleBareType = false
			}
		}
	}
	if result.kind == resResolved && !isPossibleBareType {
		if sym, ok := result.candidate.symbol.class(); ok {
			var d ConeDiag
			if args, d = t.initExplicitTypeArguments(sym, qualifier, partProjections); d.Kind != ConeNone {
				return errorOf(d)
			}
			var sub *ScopeSubstitution
			if result.candidate.hasSubstitution {
				sub = &result.candidate.substitution
			}
			if args, d = t.addImplicitTypeArguments(cfg, sym, sub, args); d.Kind != ConeNone {
				return errorOf(d)
			}
		}
	}
	if result.kind != resResolved {
		if result.kind == resAmbiguity {
			syms := make([]Sym, len(result.candidates))
			for i, c := range result.candidates {
				switch {
				case c.enumEntry != 0:
					syms[i] = CallableSym(c.enumEntry)
				case c.classifier.Param != 0:
					syms[i] = TypeParameterSym(c.classifier.Param)
				default:
					syms[i] = ClassSym(c.classifier.Class)
				}
			}
			return errorOf(ConeDiag{Kind: ConeAmbiguity, Candidates: syms})
		}
		return errorOf(ConeDiag{Kind: ConeUnresolvedTypeQualifier, Parts: qualifierParts(qualifier)})
	}
	symbol := result.candidate.symbol
	if symbol.enumEntry != 0 {
		if t.IsOperandOfIsOperator {
			return errorOf(ConeDiag{Kind: ConeIsEnumEntry})
		}
		return errorOf(ConeDiag{Kind: ConeEnumEntryAsType})
	}
	classifier := symbol.classifier
	if classifier.Param != 0 {
		for _, part := range qualifier {
			if len(part.TypeArguments) > 0 {
				return errorOf(ConeDiag{Kind: ConeUnexpectedTypeArguments, Source: part.Source})
			}
		}
	}
	isFunctionType := false
	if classifier.Class != 0 {
		_, isFn := sema.FunctionTypeKindOf(classifier.Class.ClassId())
		isFunctionType = isFn || isSomeFunctionClass(classifier.Class.ClassId())
	}
	attrs := t.computeTypeAttributes(cfg, annotations, isFunctionType)
	if classifier.Class != 0 {
		// bindSymbolToLookupTag: a redeclared class (not the provider's class of its ClassId)
		// stays the class of the type.
		if c, ok := t.R.ClassLike(t.Session, classifier.Class.ClassId()); ok && c != classifier.Class {
			attrs.BoundClass = classifier.Class
		}
		return okType(sema.ClassTypeWithAttrs(classifier.Class.ClassId(), args, nullable, &attrs))
	}
	ty := sema.TypeParameterType(classifier.Param, nullable)
	if !attrs.IsEmpty() {
		ty = ty.WithAttrs(&attrs)
	}
	return okType(ty)
}

// initExplicitTypeArguments is initExplicitTypeArguments.
func (t *TypeResolver) initExplicitTypeArguments(symbol sema.ClassSymbol, qualifier []hir.QualifierPart, partProjections [][]sema.Projection) ([]sema.Projection, ConeDiag) {
	var out []sema.Projection
	current, hasCurrent := symbol, true
	allowed := true
	for i := len(qualifier) - 1; i >= 0 && hasCurrent; i-- {
		part := &qualifier[i]
		decl := current
		count := len(part.TypeArguments)
		desired := t.R.OwnTypeParameterCount(decl)
		if allowed {
			if desired != count {
				return nil, ConeDiag{Kind: ConeWrongNumberOfTypeArguments, Desired: desired, Symbol: decl, Source: part.Source, OnList: count != 0}
			}
		} else if count > 0 {
			return nil, ConeDiag{Kind: ConeTypeArgumentsForOuterClassWhenNestedReferenced, Source: part.Source}
		}
		out = append(out, partProjections[i]...)
		allowed = t.R.IsInner(decl)
		current, hasCurrent = t.R.ContainingClass(t.Session, decl)
	}
	return out, ConeDiag{}
}

// addImplicitTypeArguments is addImplicitTypeArguments.
func (t *TypeResolver) addImplicitTypeArguments(cfg *TypeResolutionConfiguration, symbol sema.ClassSymbol, sub *ScopeSubstitution, out []sema.Projection) ([]sema.Projection, ConeDiag) {
	explicit := len(out)
	var diag ConeDiag
	ctx := t.R.TypeContext(t.Session)
	var last sema.ClassSymbol
	if n := len(cfg.ContainingClasses); n > 0 {
		last = cfg.ContainingClasses[n-1]
	}
	for i, p := range symbol.Data().TypeParameters {
		if i < explicit {
			continue
		}
		isOuter := !IsOwnTypeParameter(p, symbol)
		if !isOuter || t.isValidTypeParameterFromOuterDeclaration(p, last) {
			if sub != nil {
				if x, ok := sub.SubstituteOrNull(ctx, sema.TypeParameterType(p, false)); ok {
					out = append(out, sema.InvariantOf(x))
					continue
				}
			}
		}
		out = append(out, sema.StarProjection)
		if diag.Kind == ConeNone {
			o, _ := p.Data().Owner.Get()
			if o.Kind != sema.OwnerClass && o.Kind != sema.OwnerTypeAlias {
				panic(fmt.Sprintf("resolver: outer type parameter owned by %+v", o))
			}
			diag = ConeDiag{Kind: ConeOuterClassArgumentsRequired, Symbol: o.Class}
		}
	}
	return out, diag
}

// isValidTypeParameterFromOuterDeclaration is isValidTypeParameterFromOuterDeclaration.
func (t *TypeResolver) isValidTypeParameterFromOuterDeclaration(p sema.TypeParamId, declaration sema.ClassSymbol) bool {
	if declaration == 0 {
		return true
	}
	if o, ok := p.Data().Owner.Get(); ok {
		if o.Kind == sema.OwnerCallable || (o.Kind == sema.OwnerClass && o.Class.ClassId().IsLocal()) {
			return true
		}
	}
	var visited []sema.ClassSymbol
	return t.containsTypeParameter(p, declaration, &visited)
}

func (t *TypeResolver) containsTypeParameter(p sema.TypeParamId, c sema.ClassSymbol, visited *[]sema.ClassSymbol) bool {
	for _, v := range *visited {
		if v == c {
			return false
		}
	}
	*visited = append(*visited, c)
	for _, x := range c.Data().TypeParameters {
		if x == p {
			return true
		}
	}
	sts, ok := t.R.PublishedSupertypes(c)
	if !ok {
		return true
	}
	for _, st := range sts {
		if st.Kind() != sema.KClass {
			return true
		}
		sym, ok := t.R.ClassLike(t.Session, st.ClassId())
		if !ok {
			return true
		}
		if sym.Data().Like.Tag == sema.LikeTypeAlias {
			e, ok := t.R.AliasExpansion(sym)
			if !ok {
				continue
			}
			e = t.R.FullyExpandedType(t.Session, e, t.R.AliasExpansion)
			if e.Kind() != sema.KClass {
				continue
			}
			s, ok := t.R.ClassLike(t.Session, e.ClassId())
			if !ok {
				continue
			}
			sym = s
		}
		if sym.Data().Like.Tag == sema.LikeClass && t.containsTypeParameter(p, sym, visited) {
			return true
		}
	}
	return false
}

// isSomeFunctionClass is isSomeFunctionType for kotlin.Function & co. (the attribute is
// allowed on them).
func isSomeFunctionClass(id sema.ClassId) bool {
	ids := sema.StandardClassIDs()
	return id == ids.Function || id == ids.SuspendFunction || id == ids.KFunction
}

// withParameterNameAttribute is withParameterNameAnnotation: @ParameterName(name) on the type of
// a named function type parameter.
func withParameterNameAttribute(t sema.TypeId, name sema.Name) sema.TypeId {
	attrs := *t.Attrs()
	attrs.Flags |= sema.AttrParameterName
	attrs.ParameterName = name
	return t.WithAttrs(&attrs)
}

func errorKindOf(d *ConeDiag, qualifier []hir.QualifierPart) sema.ErrorKind {
	names := make([]string, len(qualifier))
	for i, p := range qualifier {
		names[i] = p.Name.String()
	}
	q := strings.Join(names, ".")
	// ConeDiagnostic.readableDescriptionAsTypeConstructor (the reason) of the diagnostics with a
	// constant reason; the Rust port renders a Debug dump of its ConeDiag (internal ids) and the
	// qualifier instead (R13 of docs/GO_REWRITE.md).
	switch d.Kind {
	case ConeUnresolvedTypeQualifier:
		return sema.ErrorKind{Tag: sema.ErrUnresolvedType, Text: q}
	case ConeWrongNumberOfTypeArguments:
		return sema.ErrorKind{Tag: sema.ErrOther, Text: "Wrong number of type arguments"}
	case ConeTypeArgumentsForOuterClassWhenNestedReferenced:
		return sema.ErrorKind{Tag: sema.ErrOther, Text: "Type arguments for outer class are redundant when nested class is referenced"}
	case ConeOuterClassArgumentsRequired:
		return sema.ErrorKind{Tag: sema.ErrOther, Text: "Type arguments should be specified for an outer class"}
	}
	return sema.ErrorKind{Tag: sema.ErrOther, Text: coneDiagNames[d.Kind] + ": " + q}
}

// smallestUnresolvablePrefix is smallestUnresolvablePrefix.
func smallestUnresolvablePrefix(parts []namedPart, resolvedCount int) []namedPart {
	total := len(parts)
	unresolved := total - min(resolvedCount, total)
	if unresolved > 1 {
		return parts[:total-(unresolved-1)]
	}
	return parts
}

var (
	jvmThrowsId   = sema.ParseClassId("kotlin/jvm/Throws")
	throwsAliasId = sema.ParseClassId("kotlin/Throws")
)

// filterOutAmbiguousTypealiases is FirTypeCandidateCollector.filterOutAmbiguousTypealiases with
// the JVM classTypealiasesThatDontCauseAmbiguity (kotlin.jvm.Throws -> kotlin.Throws): when both
// the class and its alias are found, the alias is dropped.
func filterOutAmbiguousTypealiases[T any](candidates []T, classId func(T) (sema.ClassId, bool)) []T {
	if len(candidates) <= 1 {
		return candidates
	}
	has := false
	for _, c := range candidates {
		if id, ok := classId(c); ok && id == jvmThrowsId {
			has = true
		}
	}
	if !has {
		return candidates
	}
	kept := candidates[:0]
	for _, c := range candidates {
		if id, ok := classId(c); !ok || id != throwsAliasId {
			kept = append(kept, c)
		}
	}
	return kept
}

// classApplicability is the applicability FirTypeCandidateCollector.processCandidate gives a
// class-like symbol.
func classApplicability(r *Resolver, session sema.SessionId, file sema.FileId, containing []sema.ClassSymbol, c sema.ClassSymbol) applicability {
	switch {
	case r.IsDeprecationLevelHidden(c):
		return appHidden
	case !IsClassVisible(r, session, file, containing, c):
		return appVisibilityError
	}
	return appResolved
}

// ClassCandidateCollector is FirTypeCandidateCollector over the classifiers a scope offers for a
// constructor call (getFirstClassifierOrNull), each with a payload.
type ClassCandidateCollector[T any] struct {
	candidates []classCandidate[T]
	app        applicability
	hasApp     bool
}

type classCandidate[T any] struct {
	class   sema.ClassSymbol
	payload T
}

func (c *ClassCandidateCollector[T]) Process(r *Resolver, session sema.SessionId, file sema.FileId, containing []sema.ClassSymbol, class sema.ClassSymbol, payload T) {
	app := classApplicability(r, session, file, containing, class)
	if !c.hasApp || app > c.app {
		c.app, c.hasApp = app, true
		c.candidates = c.candidates[:0]
	}
	if app != c.app {
		return
	}
	for _, x := range c.candidates {
		if x.class == class {
			return
		}
	}
	c.candidates = append(c.candidates, classCandidate[T]{class, payload})
}

// Reset empties the collector for reuse (keeping its capacity).
func (c *ClassCandidateCollector[T]) Reset() {
	clear(c.candidates)
	*c = ClassCandidateCollector[T]{candidates: c.candidates[:0]}
}

// Single is getResult().resolvedCandidateOrNull(): the single candidate of the best
// applicability; false when there is none or they are ambiguous.
func (c *ClassCandidateCollector[T]) Single() (sema.ClassSymbol, T, bool) {
	cs := filterOutAmbiguousTypealiases(c.candidates, func(x classCandidate[T]) (sema.ClassId, bool) { return x.class.ClassId(), true })
	if len(cs) == 1 {
		return cs[0].class, cs[0].payload, true
	}
	var zero T
	return 0, zero, false
}

// FilterOutAmbiguousTypealiases is FirTypeCandidateCollector.filterOutAmbiguousTypealiases over
// classifier symbols.
func FilterOutAmbiguousTypealiases(candidates []sema.ClassSymbol) []sema.ClassSymbol {
	return filterOutAmbiguousTypealiases(candidates, func(c sema.ClassSymbol) (sema.ClassId, bool) { return c.ClassId(), true })
}
