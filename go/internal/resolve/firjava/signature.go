package firjava

// Port of SignatureEnhancement.kt (FirSignatureEnhancement, FirEnhancedSymbolsStorage),
// FakePureImplementationsProvider.kt and extractDefaultQualifiers of
// FirAnnotationTypeQualifierResolver.kt via crates/ktrs_resolve/src/java/enhancement/signature.rs.
//
//   - Class headers (type parameter bounds, supertypes) are enhanced in the class's own session
//     (enhanceClassHeaderOnly) when the header is completed (see facade.go).
//   - Members are enhanced for a use-site session by EnhancedSymbolsStorage, given the members
//     they override in that session's use-site scope. The inputs are the unenhanced members'
//     converted types, which facade.go computes with the conversion modes enhancement uses.
//
// Not ported (as in the Rust port): inheritedKtPrivateCls, the must-use status of
// @CheckReturnValue-like annotations and setEqualityBoundTypeFromOverridden.

import (
	"strings"
	"sync"
	"unicode"

	"github.com/agatan/ktrs/go/internal/java"
	"github.com/agatan/ktrs/go/internal/resolve/operators"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

var packageInfoName = sema.NewName("package-info")

// classDefaultQualifiers is extractDefaultQualifiers(firClass): the outer class's (or the
// package's) defaults merged with the class's annotations; cached per class (nil: none).
func classDefaultQualifiers(s sema.ClassSymbol) *QualifiersByElementType {
	info := JavaClassInfo(s)
	if info == nil {
		return nil
	}
	if q, ok := info.defaultQualifiers.Get(); ok {
		return q
	}
	// Annotation arguments can include raw generic class literals, whose conversion erases
	// bounds and can re-enter header completion: computed outside the publication slot.
	r := qualifierResolver{info.Facade.Session()}
	var parent *QualifiersByElementType
	if info.Outer != 0 {
		parent = classDefaultQualifiers(info.Outer)
	} else {
		// Module annotations (module-info) are not loaded.
		pkg := s.ClassId().Package()
		var javaAnnotations []java.Annotation
		if p := info.Facade.ModelClass(sema.TopLevelClassId(pkg, packageInfoName)); p != nil {
			javaAnnotations = p.Annotations
		} else {
			as, err := info.Facade.model.SourcePackageAnnotations(pkg)
			if err != nil {
				info.Facade.report("package-info of " + pkg.String() + ": " + err.Error())
			}
			javaAnnotations = as
		}
		parent = r.extractAndMergeDefaultQualifiers(nil, info.Facade.convertAnnotations(javaAnnotations, false), false)
	}
	q := r.extractAndMergeDefaultQualifiers(parent, classAnnotations(s, info), false)
	info.defaultQualifiers.Set(q)
	q, _ = info.defaultQualifiers.Get()
	return q
}

func classAnnotations(s sema.ClassSymbol, info *ClassInfo) []sema.AnnotationValue {
	if a, ok := s.Data().Annotations.Get(); ok {
		return a
	}
	return info.Facade.convertAnnotations(info.Java.Annotations, info.Java.IsDeprecatedInJavadoc)
}

func newParts(ctx ts.Context, r qualifierResolver, containerAnnotations []sema.AnnotationValue, isCovariant, forceOnlyHead bool,
	applicability ApplicabilityType, defaults *QualifiersByElementType, isVararg bool) *signatureParts {
	return &signatureParts{ctx: ctx, resolver: r, containerAnnotationsRaw: containerAnnotations, isCovariant: isCovariant,
		forceOnlyHeadTypeConstructor: forceOnlyHead, containerApplicabilityType: applicability, containerDefaultTypeQualifiers: defaults,
		containerIsVarargParameter: isVararg}
}

// overriddenType is an overridden type component and its type enhanced for warnings (0: none).
type overriddenType struct{ typ, warning sema.TypeId }

// enhanceType is EnhancementSignatureParts.enhance: the type and the type enhanced for
// warnings when it differs (0 otherwise).
func enhanceType(p *signatureParts, t sema.TypeId, overridden []overriddenType, predefined TypeEnhancementInfo) (sema.TypeId, sema.TypeId) {
	types := make([]sema.TypeId, len(overridden))
	warnings := make([]sema.TypeId, len(overridden))
	for i, o := range overridden {
		types[i], warnings[i] = o.typ, o.warning
	}
	q := p.computeIndexedQualifiers(t, types, warnings, predefined, false)
	enhanced, ok := enhance(p.ctx, t, &q, false)
	if !ok {
		enhanced = t
	}
	w, ok := enhancedTypeForWarning(p.ctx, t, &q)
	if !ok {
		w = 0
	}
	return enhanced, w
}

// enhanceClassTypeParameterBounds is enhanceTypeParameterBounds for the own type parameters
// of a class: second round of conversion, then head-only and full enhancement.
func enhanceClassTypeParameterBounds(s sema.ClassSymbol, info *ClassInfo) [][]sema.TypeId {
	session := info.Facade.Session()
	ctx := javaContext(session)
	r := qualifierResolver{session}
	context := classDefaultQualifiers(s)
	c := info.Facade.converter(info.stack)
	out := make([][]sema.TypeId, len(info.Java.TypeParameters))
	for i := range info.Java.TypeParameters {
		second := convertBounds(c, &info.Java.TypeParameters[i], modeTypeParameterBoundAfterFirstRound)
		as, _ := info.OwnTypeParameters[i].Data().Annotations.Get()
		out[i] = enhanceBounds(ctx, r, as, context, second)
	}
	return out
}

func enhanceBounds(ctx ts.Context, r qualifierResolver, annotations []sema.AnnotationValue, context *QualifiersByElementType, bounds []sema.TypeId) []sema.TypeId {
	out := make([]sema.TypeId, len(bounds))
	for i, b := range bounds {
		h, _ := enhanceType(newParts(ctx, r, annotations, false, true, ApplicabilityTypeParameterBounds, context, false), b, nil, nil)
		out[i], _ = enhanceType(newParts(ctx, r, annotations, false, false, ApplicabilityTypeParameterBounds, context, false), h, nil, nil)
	}
	return out
}

// unenhancedSuperTypes is FirJavaClass.computeSuperTypeRefsByJavaClass resolved (SUPERTYPE
// mode), [Any] when the class declares none.
func unenhancedSuperTypes(info *ClassInfo) []sema.TypeId {
	c := info.Facade.converter(info.stack)
	if len(info.Java.Supertypes) == 0 {
		return []sema.TypeId{sema.ClassType(sema.StandardClassIDs().Any, nil, false)}
	}
	out := make([]sema.TypeId, len(info.Java.Supertypes))
	for i := range info.Java.Supertypes {
		t := java.ClassifierTypeOf(&info.Java.Supertypes[i])
		out[i] = c.toResolvedType(&t, modeSupertype)
	}
	return out
}

// enhanceClassSuperTypes is FirSignatureEnhancement.enhanceSuperTypes (with @PurelyImplements
// and the fake pure implementations).
func enhanceClassSuperTypes(s sema.ClassSymbol, info *ClassInfo) []sema.TypeId {
	session := info.Facade.Session()
	ctx := javaContext(session)
	r := qualifierResolver{session}
	context := classDefaultQualifiers(s)
	nonEnhanced := unenhancedSuperTypes(info)
	pure := purelyImplementedSupertype(s, info, session)
	var excluded sema.ClassId
	if pure != 0 {
		excluded = pure.ClassId()
	}
	p := newParts(ctx, r, nil, false, false, ApplicabilityTypeUse, context, false)
	out := make([]sema.TypeId, 0, len(nonEnhanced)+1)
	for _, t := range nonEnhanced {
		e, _ := enhanceType(p, t, nil, nil)
		if excluded == 0 || e.Kind() != sema.KClass || e.ClassId() != excluded {
			out = append(out, e)
		}
	}
	if pure != 0 {
		out = append(out, pure)
	}
	return out
}

// fakePureImplementation is FakePureImplementationsProvider.getPurelyImplementedInterface.
func fakePureImplementation(class sema.ClassId) (sema.ClassId, bool) {
	var target string
	switch class.FqName().String() {
	case "java.util.ArrayList", "java.util.LinkedList":
		target = "kotlin/collections/MutableList"
	case "java.util.HashSet", "java.util.TreeSet", "java.util.LinkedHashSet":
		target = "kotlin/collections/MutableSet"
	case "java.util.HashMap", "java.util.TreeMap", "java.util.LinkedHashMap", "java.util.concurrent.ConcurrentHashMap",
		"java.util.concurrent.ConcurrentSkipListMap":
		target = "kotlin/collections/MutableMap"
	case "java.util.function.UnaryOperator":
		target = "java/util/function/Function"
	case "java.util.function.BinaryOperator":
		target = "java/util/function/BiFunction"
	default:
		return 0, false
	}
	return sema.ParseClassId(target), true
}

// isValidJavaFqName is isValidJavaFqName.
func isValidJavaFqName(s string) bool {
	for _, part := range strings.Split(s, ".") {
		for i, c := range part {
			if i == 0 && !(unicode.IsLetter(c) || c == '_' || c == '$') {
				return false
			}
			if i > 0 && !(unicode.IsLetter(c) || unicode.IsDigit(c) || c == '_' || c == '$') {
				return false
			}
		}
		if part == "" {
			return false
		}
	}
	return true
}

var purelyImplementsFq = sema.ParseFqName("kotlin.jvm.PurelyImplements")

// purelyImplementedSupertype is getPurelyImplementedSupertype (0: none).
func purelyImplementedSupertype(s sema.ClassSymbol, info *ClassInfo, session Session) sema.TypeId {
	var id sema.ClassId
	fromAnnotation := false
	for _, a := range classAnnotations(s, info) {
		if a.ClassId.FqName() != purelyImplementsFq {
			continue
		}
		if len(a.Arguments) > 0 && a.Arguments[0].Value.Kind == sema.ConstString {
			v := a.Arguments[0].Value.S
			if strings.TrimSpace(v) != "" && isValidJavaFqName(v) {
				fq := sema.ParseFqName(v)
				parent, ok := fq.Parent()
				if !ok {
					parent = sema.FqRoot
				}
				id, fromAnnotation = sema.TopLevelClassId(parent, fq.ShortName()), true
			}
		}
		break
	}
	if !fromAnnotation {
		var ok bool
		if id, ok = fakePureImplementation(s.ClassId()); !ok {
			return 0
		}
	}
	super, ok := session.ClassSymbol(id)
	if !ok {
		return 0
	}
	superCount := len(super.Data().TypeParameters)
	params := s.Data().TypeParameters
	var args []sema.Projection
	switch {
	case len(params) == superCount:
		for _, p := range params {
			args = append(args, sema.InvariantOf(sema.TypeParameterType(p, false)))
		}
	case len(params) == 1 && superCount > 1 && !fromAnnotation:
		for range superCount {
			args = append(args, sema.InvariantOf(sema.TypeParameterType(params[0], false)))
		}
	default:
		return 0
	}
	return sema.ClassType(id, args, false)
}

// ----------------------------------------------------------------------------- members

// EnhancementWarnings are the types of an enhanced member enhanced for warnings
// (EnhancedTypeForWarningAttribute upstream); 0 where nothing is enhanced for warnings.
// Checkers report NULLABILITY_MISMATCH_BASED_ON_JAVA_ANNOTATIONS from them.
type EnhancementWarnings struct {
	ReturnType, Receiver sema.TypeId
	ValueParameters      []sema.TypeId
}

// EnhancedMemberInfo is what an enhanced member was enhanced from.
type EnhancedMemberInfo struct {
	Unenhanced sema.CallableSymbol
	Warnings   *EnhancementWarnings
}

var enhancedInfos sideTable[sema.CallableSymbol, EnhancedMemberInfo]

// EnhancedMemberInfoOf is the enhancement data of an enhanced Java member (nil for others).
func EnhancedMemberInfoOf(s sema.CallableSymbol) *EnhancedMemberInfo { return enhancedInfos.get(s) }

// EnhancedSymbolsStorage is FirEnhancedSymbolsStorage of a use-site session.
type EnhancedSymbolsStorage struct {
	Session Session
	mu      sync.RWMutex
	cache   map[sema.CallableSymbol]sema.CallableSymbol
}

func NewEnhancedSymbolsStorage(s Session) *EnhancedSymbolsStorage {
	return &EnhancedSymbolsStorage{Session: s, cache: map[sema.CallableSymbol]sema.CallableSymbol{}}
}

func (st *EnhancedSymbolsStorage) cached(m sema.CallableSymbol) (sema.CallableSymbol, bool) {
	st.mu.RLock()
	e, ok := st.cache[m]
	st.mu.RUnlock()
	return e, ok
}

func (st *EnhancedSymbolsStorage) store(m, e sema.CallableSymbol) sema.CallableSymbol {
	st.mu.Lock()
	defer st.mu.Unlock()
	if old, ok := st.cache[m]; ok {
		return old
	}
	st.cache[m] = e
	return e
}

// Enhanced is enhancedFunction / enhancedConstructor / enhancedProperty: the enhanced version
// of a declared Java member, given the members it overrides; other symbols are returned as
// they are. Cached per member (a racing duplicate is dropped).
func (st *EnhancedSymbolsStorage) Enhanced(member sema.CallableSymbol, overridden []sema.CallableSymbol) sema.CallableSymbol {
	if e, ok := st.cached(member); ok {
		return e
	}
	info := JavaMemberInfo(member)
	if info == nil {
		return member
	}
	enhanced := member
	if s, w, ok := enhanceMember(st.Session, member, info, overridden, false); ok {
		enhancedInfos.insert(s, &EnhancedMemberInfo{Unenhanced: member, Warnings: w})
		enhanced = s
	}
	return st.store(member, enhanced)
}

// EnhancedIntersectionOverride is enhancedFunction of an intersection override whose dispatch
// receiver is the Java class and whose key is an enhanced Java member
// (isEnhanceableIntersection); not registered as an enhanced Java member.
func (st *EnhancedSymbolsStorage) EnhancedIntersectionOverride(member sema.CallableSymbol, overridden []sema.CallableSymbol) sema.CallableSymbol {
	if e, ok := st.cached(member); ok {
		return e
	}
	key := UnwrapFakeOverrides(member)
	ei := EnhancedMemberInfoOf(key)
	if ei == nil {
		return member
	}
	java := JavaMemberInfo(ei.Unenhanced)
	if java == nil {
		return member
	}
	enhanced := member
	if s, _, ok := enhanceMember(st.Session, member, java, overridden, true); ok {
		enhanced = s
	}
	return st.store(member, enhanced)
}

// isFromSupertypes: a substitution or intersection override.
func isFromSupertypes(s sema.CallableSymbol) bool {
	o := s.Data().Origin
	return o.Kind == sema.OriginSynthetic &&
		(o.Synthetic == sema.SynFakeOverride || o.Synthetic == sema.SynSubstitutionOverrideCallSite || o.Synthetic == sema.SynIntersectionOverride)
}

// UnwrapFakeOverrides is unwrapFakeOverrides.
func UnwrapFakeOverrides(s sema.CallableSymbol) sema.CallableSymbol {
	for isFromSupertypes(s) && s.Data().Original != 0 {
		s = s.Data().Original
	}
	return s
}

func overriddenWarnings(m sema.CallableSymbol) *EnhancementWarnings {
	if i := EnhancedMemberInfoOf(UnwrapFakeOverrides(m)); i != nil {
		return i.Warnings
	}
	return nil
}

// overriddenParameterWarning is the type enhanced for warnings of the index-th parameter
// position of an overridden member.
func overriddenParameterWarning(m sema.CallableSymbol, index int) sema.TypeId {
	w := overriddenWarnings(m)
	sig, ok := m.Data().Signature.Get()
	if w == nil || !ok || sig == nil {
		return 0
	}
	contexts := len(sig.ContextParameters)
	if index < contexts {
		return 0
	}
	if sig.Receiver != 0 && index == contexts {
		return w.Receiver
	}
	shift := contexts
	if sig.Receiver != 0 {
		shift++
	}
	if i := index - shift; i >= 0 && i < len(w.ValueParameters) {
		return w.ValueParameters[i]
	}
	return 0
}

// overriddenParameterType is TypeInSignature.ValueParameter(index).getTypeRef(member).
func overriddenParameterType(m sema.CallableSymbol, index int) (sema.TypeId, bool) {
	d := m.Data()
	sig, ok := d.Signature.Get()
	if !ok || sig == nil {
		return 0, false
	}
	contexts := len(sig.ContextParameters)
	if index < contexts {
		return sig.ContextParameters[index].Type, true
	}
	if sig.Receiver != 0 && index == contexts {
		return sig.Receiver, true
	}
	if d.Kind == sema.CallableProperty || d.Kind == sema.CallableSyntheticProperty {
		return d.ReturnType.Get()
	}
	shift := contexts
	if sig.Receiver != 0 {
		shift++
	}
	if i := index - shift; i >= 0 && i < len(sig.ValueParameters) {
		return sig.ValueParameters[i].Type, true
	}
	return 0, false
}

// descriptor is the JVM descriptor of a Java type's erasure (computeJvmDescriptor).
func descriptor(class *java.Class, t *java.Type, methodTypeParameters []java.TypeParameter, visited []sema.Name) string {
	switch t.Kind {
	case java.TypePrimitive:
		return [...]string{"V", "Z", "C", "B", "S", "I", "F", "J", "D"}[t.Primitive]
	case java.TypeArray:
		return "[" + descriptor(class, t.Component, methodTypeParameters, visited)
	case java.TypeWildcard:
		return "Ljava/lang/Object;"
	}
	c := t.Classifier.Classifier
	switch c.Kind {
	case java.ClassifierClass:
		return "L" + internalName(c.Class) + ";"
	case java.ClassifierUnresolved:
		return "L" + strings.ReplaceAll(c.Unresolved.String(), ".", "/") + ";"
	}
	// Cyclic bounds (A extends B, B extends A) erase to Object.
	if contains(visited, c.Param.Name) {
		return "Ljava/lang/Object;"
	}
	visited = append(visited, c.Param.Name)
	for _, ps := range [2][]java.TypeParameter{methodTypeParameters, class.TypeParameters} {
		for i := range ps {
			if ps[i].Name != c.Param.Name {
				continue
			}
			if len(ps[i].UpperBounds) == 0 {
				return "Ljava/lang/Object;"
			}
			b := java.ClassifierTypeOf(&ps[i].UpperBounds[0])
			return descriptor(class, &b, methodTypeParameters, visited)
		}
	}
	return "Ljava/lang/Object;"
}

func internalName(id sema.ClassId) string {
	pkg := id.Package().SlashString()
	rel := strings.ReplaceAll(id.Relative().String(), ".", "$")
	if pkg == "" {
		return rel
	}
	return pkg + "/" + rel
}

// predefinedInfo is PREDEFINED_FUNCTION_ENHANCEMENT_INFO_BY_SIGNATURE[signature] of a method.
func predefinedInfo(class sema.ClassId, jc *java.Class, m *java.Method, session Session) *PredefinedFunctionEnhancementInfo {
	var b strings.Builder
	b.WriteString(internalName(class) + "." + m.Name.String() + "(")
	for i := range m.ValueParameters {
		b.WriteString(descriptor(jc, &m.ValueParameters[i].Type, m.TypeParameters, nil))
	}
	b.WriteString(")" + descriptor(jc, &m.ReturnType, m.TypeParameters, nil))
	key := b.String()
	info := predefinedFunctionEnhancementInfoBySignature()[key]
	if info == nil {
		return nil
	}
	i := info.forLanguageVersion(session.Settings().LanguageVersion)
	if len(i.ParametersInfo) != len(m.ValueParameters) {
		panic("firjava: predefined enhancement info for " + key + " has a wrong number of parameters")
	}
	return &i
}

// parameterAnnotations are the annotations of the index-th value parameter of a Java member.
func parameterAnnotations(info *ClassInfo, kind MemberKind, index int) []sema.AnnotationValue {
	jc := info.Java
	var params []java.ValueParameter
	switch kind.Tag {
	case MemberMethod:
		params = jc.Methods[kind.Index].ValueParameters
	case MemberConstructor:
		if k := &jc.Constructors[kind.Index]; k.IsCompact && jc.IsRecord {
			return info.Facade.convertAnnotations(jc.RecordComponents[index].Annotations, false)
		}
		params = jc.Constructors[kind.Index].ValueParameters
	case MemberRecordConstructor:
		return info.Facade.convertAnnotations(jc.RecordComponents[index].Annotations, false)
	default:
		return nil
	}
	if index >= len(params) {
		return nil
	}
	return info.Facade.convertAnnotations(params[index].Annotations, false)
}

const returnValueFlags = sema.StatusReturnValueMustUse | sema.StatusReturnValueIgnorable

// enhanceMember is enhanceMethod / enhance(original, name) of a declared Java member, or of an
// intersection override in its Java class (info is then the Java declaration it was copied
// from). ok false when the member is not enhanceable.
// emptySignature is the shared signature of enhanced fields (never modified).
var emptySignature = sema.Signature{}

func enhanceMember(session Session, member sema.CallableSymbol, info *MemberInfo, overridden []sema.CallableSymbol, intersection bool) (sema.CallableSymbol, *EnhancementWarnings, bool) {
	ci := JavaClassInfo(info.Class)
	if ci == nil {
		return 0, nil, false
	}
	d := member.Data()
	switch {
	// Not Java declarations upstream (entries has a Kotlin origin; enum entries keep their
	// resolved type).
	case info.Kind.Tag == MemberEnumEntries:
		return 0, nil, false
	case info.Kind.Tag == MemberField && ci.Java.Fields[info.Kind.Index].IsEnumEntry:
		return 0, nil, false
	}
	ctx := javaContext(session)
	r := qualifierResolver{session}
	context := classDefaultQualifiers(info.Class)
	annotations, _ := d.Annotations.Get()
	// computeDefaultQualifiers: none for fake overrides.
	var defaults *QualifiersByElementType
	if !intersection {
		defaults = r.extractAndMergeDefaultQualifiers(context, annotations, false)
	}
	returnType, ok := d.ReturnType.Get()
	if !ok {
		panic("firjava: Java member without a return type")
	}
	st, _ := d.Status.Get()

	if info.Kind.Tag == MemberField {
		fd := &ci.Java.Fields[info.Kind.Index]
		t, w := enhanceType(newParts(ctx, r, annotations, true, false, ApplicabilityField, defaults, false), returnType, nil, nil)
		if fd.Modifiers.IsStatic && fd.HasConstantNotNullInitializer {
			if l := t.LowerBoundIfFlexible(); l.Kind() == sema.KClass && l.ClassId() == sema.StandardClassIDs().String {
				t = ctx.WithNullability(t, false)
			}
		}
		c, _ := d.Constant.Get()
		storage := &sema.CallableStorage{Status: st, Signature: &emptySignature, ReturnType: t, Annotations: annotations, Constant: c}
		s := sema.AllocCallable(d.Kind, d.Id, d.Origin, func(nd *sema.CallableData) {
			nd.DispatchClass = d.DispatchClass
			storage.Bind(nd, sema.StoreStatus|sema.StoreSignature|sema.StoreReturnType|sema.StoreAnnotations|sema.StoreConstant)
		})
		var warnings *EnhancementWarnings
		if w != 0 {
			warnings = &EnhancementWarnings{ReturnType: w}
		}
		return s, warnings, true
	}

	// enhanceTypeParameterBounds(firMethod): own type parameters of the member.
	var ownParams []sema.TypeParamId
	for _, p := range d.TypeParameters {
		if o, ok := p.Data().Owner.Get(); ok && o.Kind == sema.OwnerCallable && o.Callable == member {
			ownParams = append(ownParams, p)
		}
	}
	// The copied type parameters of a generic intersection override have no Java bounds to
	// enhance from here; such members keep their flexible signature.
	if intersection && len(ownParams) > 0 {
		return 0, nil, false
	}
	var ownJavaParams []java.TypeParameter
	switch info.Kind.Tag {
	case MemberMethod:
		ownJavaParams = ci.Java.Methods[info.Kind.Index].TypeParameters
	case MemberConstructor:
		ownJavaParams = ci.Java.Constructors[info.Kind.Index].TypeParameters
	}
	enhancedBounds := make([][]sema.TypeId, min(len(ownJavaParams), len(ownParams)))
	conv := ci.Facade.converter(info.stack)
	for i := range enhancedBounds {
		second := convertBounds(conv, &ownJavaParams[i], modeTypeParameterBoundAfterFirstRound)
		as, _ := ownParams[i].Data().Annotations.Get()
		enhancedBounds[i] = enhanceBounds(ctx, r, as, context, second)
	}
	boundsOf := make(map[sema.TypeParamId][]sema.TypeId, len(enhancedBounds))
	for i, b := range enhancedBounds {
		boundsOf[ownParams[i]] = b
	}
	// The parts of the return type and value parameters see the enhanced bounds.
	parts := func(p *signatureParts) *signatureParts {
		p.enhancedBounds = boundsOf
		return p
	}

	// The JVM descriptor of an intersection override (with the substituted types) is not
	// computed; none of the predefined signatures is inherited without being declared.
	var predefined *PredefinedFunctionEnhancementInfo
	if !intersection && info.Kind.Tag == MemberMethod {
		predefined = predefinedInfo(info.Class.ClassId(), ci.Java, &ci.Java.Methods[info.Kind.Index], session)
	}

	isFunction := d.Kind == sema.CallableFunction
	// enhanceReturnType: the return type enhanced against the overridden return types get
	// computes (TypeInSignature.Return / ReturnPossiblyDeferred).
	enhanceReturnType := func(get func(sema.CallableSymbol) (sema.TypeId, bool)) (sema.TypeId, sema.TypeId) {
		var overriddenReturns []overriddenType
		for _, o := range overridden {
			if t, ok := get(o); ok {
				var w sema.TypeId
				if ow := overriddenWarnings(o); ow != nil {
					w = ow.ReturnType
				}
				overriddenReturns = append(overriddenReturns, overriddenType{t, w})
			}
		}
		var pre TypeEnhancementInfo
		if predefined != nil {
			pre = predefined.ReturnTypeInfo
		}
		return enhanceType(parts(newParts(ctx, r, annotations, true, false, ApplicabilityMethodReturnType, defaults, false)), returnType, overriddenReturns, pre)
	}
	// An overridden member with an implicit (not yet computed) return type defers the return
	// type (DeferredCallableCopyReturnType "Deferred for Enhancement (Overriddens with Implicit
	// Types)").
	deferred := false
	if isFunction {
		for _, o := range overridden {
			if _, ok := o.Data().ReturnType.Get(); !ok {
				deferred = true
			}
		}
	}
	newReturn, returnWarning := returnType, sema.TypeId(0)
	if isFunction && !deferred {
		newReturn, returnWarning = enhanceReturnType(func(o sema.CallableSymbol) (sema.TypeId, bool) { return o.Data().ReturnType.Get() })
	}

	// The shape (context parameters, receiver) of the representative overridden member: most
	// context parameters, then with a receiver, first such.
	contextCount, hasReceiver := 0, false
	bestCtx, bestRecv := -1, false
	for _, o := range overridden {
		sig, _ := o.Data().Signature.Get()
		nc, rc := 0, false
		if sig != nil {
			nc, rc = len(sig.ContextParameters), sig.Receiver != 0
		}
		if nc > bestCtx || (nc == bestCtx && rc && !bestRecv) {
			bestCtx, bestRecv = nc, rc
			contextCount, hasReceiver = nc, rc
		}
	}

	sig, _ := d.Signature.Get()
	type enhancedParam struct{ t, w sema.TypeId }
	enhancedParams := make([]enhancedParam, len(sig.ValueParameters))
	for index, vp := range sig.ValueParameters {
		pa := parameterAnnotations(ci, info.Kind, index)
		pd := r.extractAndMergeDefaultQualifiers(defaults, pa, false)
		var overriddenTypes []overriddenType
		for _, o := range overridden {
			if t, ok := overriddenParameterType(o, index); ok {
				overriddenTypes = append(overriddenTypes, overriddenType{t, overriddenParameterWarning(o, index)})
			}
		}
		var pre TypeEnhancementInfo
		if predefined != nil && index < len(predefined.ParametersInfo) {
			pre = predefined.ParametersInfo[index]
		}
		t, w := enhanceType(parts(newParts(ctx, r, pa, false, false, ApplicabilityValueParameter, pd, vp.VarargElement != 0)), vp.Type, overriddenTypes, pre)
		enhancedParams[index] = enhancedParam{t, w}
	}

	// copyTypeParametersWithNewContainingDeclaration.
	newParams := make([]sema.TypeParamId, len(ownParams))
	var substitution []ts.ParamSubstitution
	for i, o := range ownParams {
		od := o.Data()
		newParams[i] = sema.AllocTypeParam(od.Name, od.Variance, od.IsReified)
		substitution = append(substitution, ts.ParamSubstitution{Param: o, Type: sema.TypeParameterType(newParams[i], false)})
	}
	subst := func(t sema.TypeId) sema.TypeId { return t }
	if len(newParams) > 0 {
		s := ts.CreateSubstitutorByMap(substitution, false)
		if s != nil {
			subst = func(t sema.TypeId) sema.TypeId {
				if t == 0 {
					return 0
				}
				return s.SubstituteOrSelf(ctx, t)
			}
		}
	}
	for i, n := range newParams {
		if i < len(enhancedBounds) {
			bs := make([]sema.TypeId, len(enhancedBounds[i]))
			for k, b := range enhancedBounds[i] {
				bs[k] = subst(b)
			}
			n.Data().Bounds.Set(bs)
		}
		as, _ := ownParams[i].Data().Annotations.Get()
		n.Data().Annotations.Set(as)
	}

	newSig := &sema.Signature{}
	warnings := &EnhancementWarnings{ReturnType: subst(returnWarning)}
	anyWarning := returnWarning != 0
	for index, vp := range sig.ValueParameters {
		ep := enhancedParams[index]
		t := subst(ep.t)
		anyWarning = anyWarning || ep.w != 0
		w := subst(ep.w)
		p := vp
		p.Type = t
		if p.VarargElement != 0 {
			p.VarargElement = ArrayElementType(t)
		}
		switch {
		case index < contextCount:
			newSig.ContextParameters = append(newSig.ContextParameters, p)
		case hasReceiver && index == contextCount:
			newSig.Receiver, warnings.Receiver = t, w
		default:
			newSig.ValueParameters = append(newSig.ValueParameters, p)
			warnings.ValueParameters = append(warnings.ValueParameters, w)
		}
	}

	if st.Flags&returnValueFlags == 0 {
		if predefined != nil && predefined.MustUseReturnValue {
			st.Flags |= sema.StatusReturnValueMustUse
		} else {
			for _, o := range overridden {
				if os, ok := o.Data().Status.Get(); ok && os.Flags&returnValueFlags != 0 {
					st.Flags |= os.Flags & returnValueFlags
					break
				}
			}
		}
	}

	var tps []sema.TypeParamId
	for _, p := range d.TypeParameters {
		if !contains(ownParams, p) {
			tps = append(tps, p)
		}
	}
	tps = append(tps, newParams...)
	finalReturn := subst(newReturn)
	storage := &sema.CallableStorage{Signature: newSig, ReturnType: finalReturn, Annotations: annotations}
	stored := sema.StoreSignature | sema.StoreReturnType | sema.StoreAnnotations | sema.StoreConstant
	if deferred {
		stored &^= sema.StoreReturnType
	}
	s := sema.AllocCallable(d.Kind, d.Id, d.Origin, func(nd *sema.CallableData) {
		nd.DispatchClass = d.DispatchClass
		nd.DispatchReceiverType = d.DispatchReceiverType
		if intersection {
			// FirIntersectionOverrideFunctionSymbol(methodId, overriddenMembers).
			nd.Original = d.Original
			nd.Intersections = append([]sema.CallableSymbol(nil), overridden...)
		}
		nd.TypeParameters = tps
		storage.Bind(nd, stored)
	})
	if deferred {
		// The return type enhanced for warnings is not recorded: the warnings are read without
		// synchronization once the member is created.
		deferredEnhancements.Store(s, newDeferredEnhancedReturnType(overridden, func(get func(sema.CallableSymbol) (sema.TypeId, bool)) sema.TypeId {
			t, _ := enhanceReturnType(get)
			return subst(t)
		}))
	}
	for _, p := range newParams {
		p.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerCallable, Callable: s})
	}
	// updateIsOperatorFlagIfNeeded.
	if isFunction {
		var dispatch sema.TypeId
		if !st.Has(sema.StatusStatic) {
			dispatch = s.Data().DispatchReceiverType
			if dispatch == 0 {
				dispatch = DefaultType(info.Class)
			}
		}
		// Java methods are never suspend: the status the check would read is not needed yet.
		isOperator := false
		if deferred {
			isOperator = operators.IsOperatorWithReturnType(ctx, s, dispatch, finalReturn)
		} else {
			isOperator = operators.IsOperator(ctx, s, dispatch)
		}
		if isOperator {
			st.Flags |= sema.StatusOperator
		}
	}
	s.Data().Status.Set(st)
	return s, warningsOrNil(anyWarning, warnings), true
}

// DeferredEnhancedReturnType computes the deferred return type of an enhanced Java member from
// the return types get computes for the members it overrides (forcing their implicit types);
// false while one of them cannot be computed (the caller publishes the first computed type).
type DeferredEnhancedReturnType func(get func(sema.CallableSymbol) (sema.TypeId, bool)) (sema.TypeId, bool)

// newDeferredEnhancedReturnType: enhance runs only once every overridden return type is known,
// so a type enhanced without one of them is never published. It holds no lock: a computation
// re-entered through implicit type resolution computes again (the implicit type resolution
// breaks a cycle with a recursion error type), and concurrent ones compute the same type.
func newDeferredEnhancedReturnType(overridden []sema.CallableSymbol, enhance func(get func(sema.CallableSymbol) (sema.TypeId, bool)) sema.TypeId) DeferredEnhancedReturnType {
	return func(get func(sema.CallableSymbol) (sema.TypeId, bool)) (sema.TypeId, bool) {
		for _, o := range overridden {
			if _, ok := get(o); !ok {
				return 0, false
			}
		}
		return enhance(get), true
	}
}

var deferredEnhancements sync.Map // sema.CallableSymbol -> DeferredEnhancedReturnType

// DeferredReturnTypeOf is the deferred return type of an enhanced Java member (nil: none).
func DeferredReturnTypeOf(s sema.CallableSymbol) DeferredEnhancedReturnType {
	if f, ok := deferredEnhancements.Load(s); ok {
		return f.(DeferredEnhancedReturnType)
	}
	return nil
}

func warningsOrNil(any bool, w *EnhancementWarnings) *EnhancementWarnings {
	if any {
		return w
	}
	return nil
}

// UnenhancedJavaSupertypes are the supertypes of a Java class as written, converted without
// enhancement or loading other classes' headers (false: not a Java class of this facade): what
// the loop check of the SUPERTYPES phase follows through Java sources.
func UnenhancedJavaSupertypes(s sema.ClassSymbol) ([]sema.TypeId, bool) {
	info := JavaClassInfo(s)
	if info == nil {
		return nil, false
	}
	return unenhancedSuperTypes(info), true
}
