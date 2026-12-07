package firjava

// Port of FirJavaFacade.kt, JavaSymbolProvider.kt, JavaUtils.kt (modality, class kind),
// FirJavaClass.kt, FirJavaTypeParameter.kt (bounds states) and the enum member generation of
// EnumClassUtils.kt via crates/kestrel_resolve/src/java/facade.rs.
//
// # Laziness and publication
//
// FIR builds a FirJavaClass without touching other classes and computes annotations, type
// parameter bounds, supertypes and declarations lazily. Here a class symbol is allocated
// without lookups (classSymbol -> build), then its header is completed before the symbol is
// returned: annotations, enhanced type parameter bounds and enhanced supertypes
// (completeHeader). Header computations look up other classes, which may come back to a class
// whose header is in progress on the same goroutine; such recursive requests get the symbol as
// it is, and the type environment (javaAwareEnv) serves the first-round bounds and the
// unenhanced supertypes of headers in progress. Another goroutine meeting an incomplete header
// completes it itself and the first publication wins, so goroutines never wait on each other.
// Meta-annotation lookup uses ClassAnnotations to publish annotations independently of the
// annotation class's header.
//
// Declarations (FirLazyJavaDeclarationList) are built on demand by EnsureMembers and published
// to ClassData.Members; they carry unenhanced (flexible) types. Their enhancement belongs to the
// use-site member scope (see signature.go).
//
// # Deviations
//
//   - JavaVisibilities.ProtectedStaticVisibility has no Visibility of its own and is
//     represented as ProtectedAndPackage.
//   - Effective visibility is not computed (no field in Status).
//   - Value parameter symbols of Java members are not allocated (ValueParam.Symbol is 0).

import (
	"fmt"
	"strconv"
	"sync"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/flight"
	"github.com/agatan/kestrel/internal/java"
	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/sema"
)

// FacadeKind tells which session the classes of a facade belong to: class files of a library
// session (FirDeclarationOrigin.Java.Library), or the Java sources of a source session.
type FacadeKind struct {
	Source  bool
	Session sema.SessionId
}

// Facade is FirJavaFacade plus the class cache of JavaSymbolProvider. It is safe for
// concurrent use.
type Facade struct {
	model   *java.Session
	kind    FacadeKind
	session atomic.Pointer[Session]
	mu      sync.RWMutex
	classes map[sema.ClassId]sema.ClassSymbol // 0: not a Java class here
	// builds deduplicates concurrent builds of a class.
	builds flight.Group[sema.ClassId]
	errMu  sync.Mutex
	errors []string
}

// ClassInfo is the Java data of a Java class symbol (the FirJavaClass fields ClassData has no
// field for).
type ClassInfo struct {
	Facade *Facade
	Java   *java.Class
	Outer  sema.ClassSymbol
	// OwnTypeParameters are the class's own (ClassData.TypeParameters adds the outer class's
	// for inner classes).
	OwnTypeParameters []sema.TypeParamId
	// stack is classJavaTypeParameterStack.
	stack *typeParameterStack
	// IsNonAbstractSealed is isJavaNonAbstractSealed.
	IsNonAbstractSealed  bool
	firstRoundBounds     sema.Once[[][]sema.TypeId]
	unenhancedSupertypes sema.Once[[]sema.TypeId]
	// defaultQualifiers is contextQualifiers (extractDefaultQualifiers(owner)).
	defaultQualifiers sema.Once[*QualifiersByElementType]
}

// MemberKindTag tells what a Java member symbol was built from.
type MemberKindTag uint8

const (
	// MemberMethod is Class.Methods[Index].
	MemberMethod MemberKindTag = iota
	// MemberField is Class.Fields[Index] (fields and enum entries).
	MemberField
	// MemberConstructor is Class.Constructors[Index].
	MemberConstructor
	MemberDefaultConstructor
	// MemberAnnotationConstructor: the constructor of an annotation class (parameters from its
	// methods).
	MemberAnnotationConstructor
	// MemberRecordConstructor: the canonical constructor of a source record without one.
	MemberRecordConstructor
	// MemberRecordComponentAccessor is the accessor of Class.RecordComponents[Index].
	MemberRecordComponentAccessor
	MemberEnumValues
	MemberEnumValueOf
	MemberEnumEntries
)

// MemberKind is the declaration a member was built from.
type MemberKind struct {
	Tag   MemberKindTag
	Index int
}

// MemberInfo is the Java data of a declared (unenhanced) Java member.
type MemberInfo struct {
	Class sema.ClassSymbol
	Kind  MemberKind
	// stack is the member's type parameter stack (its own on top of the class's).
	stack *typeParameterStack
	// IsPrimary is FirConstructor.isPrimary.
	IsPrimary bool
	// IsJavaRecordComponent is isJavaRecordComponent.
	IsJavaRecordComponent bool
}

// sideTable is a process-wide symbol -> data table, read on hot paths from every goroutine:
// lock-free reads (sema.DenseTable).
type sideTable[K ~uint32, V any] struct{ t sema.DenseTable[K, V] }

func (t *sideTable[K, V]) get(k K) *V       { return t.t.Get(k) }
func (t *sideTable[K, V]) insert(k K, v *V) { t.t.Set(k, v) }

var (
	classInfos  sideTable[sema.ClassSymbol, ClassInfo]
	memberInfos sideTable[sema.CallableSymbol, MemberInfo]
)

// JavaClassInfo is the Java data of a Java class symbol (nil for other classes).
func JavaClassInfo(s sema.ClassSymbol) *ClassInfo { return classInfos.get(s) }

// JavaMemberInfo is the Java data of a declared Java member (nil for other callables).
func JavaMemberInfo(s sema.CallableSymbol) *MemberInfo { return memberInfos.get(s) }

// CopyMemberInfo registers copy (a renamed or re-typed copy of a declared Java method,
// buildJavaMethodCopy) as built from the same Java declaration as original.
func CopyMemberInfo(original, copy sema.CallableSymbol) {
	if i := JavaMemberInfo(original); i != nil {
		c := *i
		memberInfos.insert(copy, &c)
	}
}

// NewFacade creates a facade over a Java model session; bind the session (Bind) before use,
// as it usually contains the facade's provider.
func NewFacade(model *java.Session, kind FacadeKind) *Facade {
	return &Facade{model: model, kind: kind, classes: map[sema.ClassId]sema.ClassSymbol{}}
}

// Bind binds the session; it panics when called twice.
func (f *Facade) Bind(s Session) {
	if !f.session.CompareAndSwap(nil, &s) {
		panic("firjava: Java facade bound twice")
	}
}

func (f *Facade) Session() Session {
	s := f.session.Load()
	if s == nil {
		panic("firjava: Java facade used before its session was bound")
	}
	return *s
}

func (f *Facade) Kind() FacadeKind     { return f.kind }
func (f *Facade) Model() *java.Session { return f.model }

// Errors are the errors met while building Java models (the lookups that hit them found
// nothing).
func (f *Facade) Errors() []string {
	f.errMu.Lock()
	defer f.errMu.Unlock()
	return append([]string(nil), f.errors...)
}

func (f *Facade) report(what string) {
	f.errMu.Lock()
	f.errors = append(f.errors, what)
	f.errMu.Unlock()
}

// ModelClass is the Java model of a class (JavaClassFinder.findClass), built without loading
// symbols; nil when there is none (or it could not be built: reported).
func (f *Facade) ModelClass(id sema.ClassId) *java.Class {
	c, err := f.model.FindClass(id)
	if err != nil {
		f.report(id.String() + ": " + err.Error())
		return nil
	}
	return c
}

// ClassSymbol is JavaSymbolProvider.getClassLikeSymbolByClassId: the class symbol with its
// header complete (or in progress on this goroutine).
func (f *Facade) ClassSymbol(id sema.ClassId) (sema.ClassSymbol, bool) {
	s := f.getOrBuild(id)
	if s == 0 {
		return 0, false
	}
	completeHeader(s)
	return s, true
}

// ClassAnnotations are the raw declaration annotations, independent of bounds, supertypes and
// enhancement.
func (f *Facade) ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool) {
	s := f.getOrBuild(id)
	if s == 0 {
		return nil, false
	}
	return declarationAnnotations(s, JavaClassInfo(s)), true
}

func (f *Facade) getOrBuild(id sema.ClassId) sema.ClassSymbol {
	if id.IsLocal() {
		return 0
	}
	f.mu.RLock()
	s, ok := f.classes[id]
	f.mu.RUnlock()
	if ok {
		return s
	}
	// One build per class at a time: build looks up no other class but the outer ones, so a
	// goroutine waiting for another's build waits for a bounded amount of work.
	for {
		var out sema.ClassSymbol
		if f.builds.Do(id, func() { out = f.buildAndPublish(id) }) {
			return out
		}
		f.mu.RLock()
		s, ok := f.classes[id]
		f.mu.RUnlock()
		if ok {
			return s
		}
	}
}

// buildAndPublish builds the symbol of id and publishes it, or returns the one published
// meanwhile.
func (f *Facade) buildAndPublish(id sema.ClassId) sema.ClassSymbol {
	start := perfcount.Now()
	built := f.build(id)
	f.mu.Lock()
	defer f.mu.Unlock()
	if old, ok := f.classes[id]; ok {
		if perfcount.On {
			classRace.Build(start, true)
		}
		return old
	}
	f.classes[id] = built
	if perfcount.On {
		classRace.Build(start, false)
		if built != 0 {
			recordClassBuilt(built, perfcount.Now()-start)
		}
	}
	return built
}

// build is convertJavaClassToFir: allocation only, no lookups of other classes.
func (f *Facade) build(id sema.ClassId) sema.ClassSymbol {
	jc := f.ModelClass(id)
	if jc == nil {
		return 0
	}
	// FirJavaFacade.findClass: class files with Kotlin metadata are not Java classes.
	if !jc.IsFromSource() && hasMetadataAnnotation(jc.Annotations) {
		return 0
	}
	// A source session's facade only provides its sources (class files belong to the library
	// session).
	if f.kind.Source && !jc.IsFromSource() {
		return 0
	}
	var outer sema.ClassSymbol
	if o, ok := id.Outer(); ok {
		outer = f.getOrBuild(o)
	}
	var origin sema.Origin
	switch {
	case !jc.Origin.IsSource:
		origin = sema.Origin{Kind: sema.OriginJava, Root: uint32(jc.Origin.Root)}
	case f.kind.Source:
		origin = sema.Origin{Kind: sema.OriginJavaSource, Session: f.kind.Session}
	default:
		panic("firjava: Java source class " + id.String() + " in a library facade")
	}
	own := make([]sema.TypeParamId, len(jc.TypeParameters))
	for i := range jc.TypeParameters {
		own[i] = sema.AllocTypeParam(jc.TypeParameters[i].Name, sema.Invariant, false)
	}
	stack := &typeParameterStack{}
	if outer != 0 {
		if oi := JavaClassInfo(outer); oi != nil {
			stack.parent = oi.stack
		}
	}
	for i := range jc.TypeParameters {
		stack.own = append(stack.own, stackEntry{java.TypeParameterRef{Owner: java.TypeParameterOwner{Kind: java.OwnerClass, Class: id}, Name: jc.TypeParameters[i].Name}, own[i]})
	}
	isStatic := jc.Modifiers.IsStatic
	all := append([]sema.TypeParamId(nil), own...)
	if !isStatic && outer != 0 {
		all = append(all, outer.Data().TypeParameters...)
	}
	kind := classKind(jc)
	modality := classModality(jc)
	var flags uint32
	if id.IsNested() && !isStatic {
		flags |= sema.StatusInner
	}
	if kind == sema.KindInterface && !jc.IsSealed {
		flags |= sema.StatusFunInterface
	}
	st := sema.Status{Visibility: visibility(jc.Modifiers.Visibility), Modality: modality, Flags: flags}
	var inheritors []sema.ClassId
	if modality == sema.Sealed {
		m := JavaToKotlin()
		for _, t := range jc.PermittedTypes {
			if t.Classifier.Kind != java.ClassifierClass {
				continue
			}
			c := t.Classifier.Class
			if k, ok := m.MapJavaToKotlin(c.FqName()); ok {
				c = k
			}
			inheritors = append(inheritors, c)
		}
	}
	sym := sema.AllocClass(id, origin, sema.ClassLikeKind{Tag: sema.LikeClass, Class: kind}, all, func(d *sema.ClassData) {
		d.Status.Set(st)
		if modality == sema.Sealed {
			d.SealedInheritors.Set(inheritors)
		}
	})
	for _, p := range own {
		p.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerClass, Class: sym})
	}
	classInfos.insert(sym, &ClassInfo{Facade: f, Java: jc, Outer: outer, OwnTypeParameters: own, stack: stack,
		IsNonAbstractSealed: modality == sema.Sealed && kind == sema.KindClass && !jc.Modifiers.IsAbstract})
	return sym
}

// HasPackage is hasPackage.
func (f *Facade) HasPackage(pkg sema.FqName) bool {
	b, err := f.model.HasPackage(pkg)
	if err != nil {
		f.report("package " + pkg.String() + ": " + err.Error())
		return false
	}
	return b
}

// classKind is JavaClass.classKind.
func classKind(c *java.Class) sema.ClassKind {
	switch {
	case c.IsAnnotationType:
		return sema.KindAnnotationClass
	case c.IsInterface:
		return sema.KindInterface
	case c.IsEnum:
		return sema.KindEnumClass
	}
	return sema.KindClass
}

// classModality is JavaClass.modality.
func classModality(c *java.Class) sema.Modality {
	switch {
	case c.IsAnnotationType || c.IsEnum:
		return sema.Final
	case c.IsSealed:
		return sema.Sealed
	case c.Modifiers.IsAbstract:
		return sema.Abstract
	case c.Modifiers.IsFinal:
		return sema.Final
	}
	return sema.Open
}

// memberModality is JavaModifierListOwner.modality of a method.
func memberModality(m java.Modifiers) sema.Modality {
	switch {
	case m.IsAbstract:
		return sema.Abstract
	case m.IsFinal:
		return sema.Final
	}
	return sema.Open
}

func visibility(v java.Visibility) sema.Visibility {
	switch v {
	case java.VisPublic:
		return sema.Public
	case java.VisPrivate:
		return sema.Private
	case java.VisProtectedAndPackage, java.VisProtectedStatic:
		return sema.ProtectedAndPackage
	case java.VisPackage:
		return sema.PackagePrivate
	}
	return sema.LocalVisibility
}

// ----------------------------------------------------------------------------- header

func isHeaderComplete(s sema.ClassSymbol) bool {
	_, ok := s.Data().Supertypes.Get()
	return ok
}

// completeHeader completes the header of a Java class (annotations, type parameter bounds,
// supertypes) unless it is complete or in progress on this goroutine.
func completeHeader(s sema.ClassSymbol) {
	if isHeaderComplete(s) {
		return
	}
	info := JavaClassInfo(s)
	if info == nil {
		return
	}
	headersInProgress.guarded(s, func() {
		info.firstRound()
		declarationAnnotations(s, info)
		for i := range info.Java.TypeParameters {
			p := info.OwnTypeParameters[i]
			if _, ok := p.Data().Annotations.Get(); !ok {
				p.Data().Annotations.Set(info.Facade.convertAnnotations(info.Java.TypeParameters[i].Annotations, false))
			}
		}
		missing := false
		for _, p := range info.OwnTypeParameters {
			if _, ok := p.Data().Bounds.Get(); !ok {
				missing = true
			}
		}
		if missing {
			bounds := enhanceClassTypeParameterBounds(s, info)
			for i, p := range info.OwnTypeParameters {
				p.Data().Bounds.Set(bounds[i])
			}
		}
		s.Data().Supertypes.Set(enhanceClassSuperTypes(s, info))
	})
}

// declarationAnnotations are published independently of this class's header.
func declarationAnnotations(s sema.ClassSymbol, info *ClassInfo) []sema.AnnotationValue {
	return s.Data().Annotations.GetOrInit(func() []sema.AnnotationValue {
		return info.Facade.convertAnnotations(info.Java.Annotations, info.Java.IsDeprecatedInJavadoc)
	})
}

// firstRound is FirJavaTypeParameter.performFirstRoundOfBoundsResolution for the class's own
// parameters: conversion without loading classes.
func (info *ClassInfo) firstRound() [][]sema.TypeId {
	return info.firstRoundBounds.GetOrInit(func() [][]sema.TypeId {
		c := info.Facade.converter(info.stack)
		out := make([][]sema.TypeId, len(info.Java.TypeParameters))
		for i := range info.Java.TypeParameters {
			out[i] = convertBounds(c, &info.Java.TypeParameters[i], modeTypeParameterBoundFirstRound)
		}
		return out
	})
}

// convertBounds are the Java bounds of a type parameter in mode (Any! when none are declared).
func convertBounds(c typeConverter, jp *java.TypeParameter, mode conversionMode) []sema.TypeId {
	if len(jp.UpperBounds) == 0 {
		return []sema.TypeId{anyFlexible()}
	}
	out := make([]sema.TypeId, len(jp.UpperBounds))
	for i := range jp.UpperBounds {
		t := java.ClassifierTypeOf(&jp.UpperBounds[i])
		out[i] = c.toResolvedType(&t, mode)
	}
	return out
}

func ownIndex(info *ClassInfo, p sema.TypeParamId) int {
	for i, x := range info.OwnTypeParameters {
		if x == p {
			return i
		}
	}
	return -1
}

func ownerClassInfo(p sema.TypeParamId) (sema.ClassSymbol, *ClassInfo) {
	o, ok := p.Data().Owner.Get()
	if !ok || o.Kind != sema.OwnerClass {
		return 0, nil
	}
	return o.Class, JavaClassInfo(o.Class)
}

// typeParameterBoundsOrPartial are the bounds of a Java type parameter whose bounds are not
// published: completes the owner's header unless it is in progress on this goroutine, then
// falls back to the first-round bounds.
func typeParameterBoundsOrPartial(p sema.TypeParamId) []sema.TypeId {
	if b, ok := p.Data().Bounds.Get(); ok {
		return b
	}
	class, info := ownerClassInfo(p)
	if info == nil {
		panic("firjava: bounds of type parameter " + p.Name().String() + " requested before they were resolved")
	}
	completeHeader(class)
	if b, ok := p.Data().Bounds.Get(); ok {
		return b
	}
	return info.firstRound()[ownIndex(info, p)]
}

// typeParameterBoundsForErasure are the bounds as eraseToUpperBound sees them (published,
// first-round, or none).
func typeParameterBoundsForErasure(p sema.TypeParamId) []sema.TypeId {
	if b, ok := p.Data().Bounds.Get(); ok {
		return b
	}
	if _, info := ownerClassInfo(p); info != nil {
		return typeParameterBoundsOrPartial(p)
	}
	return nil
}

// supertypesOrPartial are the supertypes of a Java class whose supertypes are not published:
// completes the header unless it is in progress on this goroutine, then falls back to the
// unenhanced supertypes.
func supertypesOrPartial(s sema.ClassSymbol) []sema.TypeId {
	completeHeader(s)
	if st, ok := s.Data().Supertypes.Get(); ok {
		return st
	}
	info := JavaClassInfo(s)
	return info.unenhancedSupertypes.GetOrInit(func() []sema.TypeId { return unenhancedSuperTypes(info) })
}

// ----------------------------------------------------------------------------- members

// EnsureMembers builds and publishes the declared members of a Java class
// (FirLazyJavaDeclarationList); it does nothing for other classes or when already done.
func EnsureMembers(s sema.ClassSymbol) {
	if _, ok := s.Data().Members.Get(); ok {
		return
	}
	info := JavaClassInfo(s)
	if info == nil {
		return
	}
	completeHeader(s)
	membersInProgress.guarded(s, func() {
		// One build per class at a time (waiting is refused where it would close a cycle).
		for {
			if _, ok := s.Data().Members.Get(); ok {
				return
			}
			if memberBuilds.Do(s, func() {
				start := perfcount.Now()
				m := buildMembers(s, info)
				set := s.Data().Members.Set(m)
				if perfcount.On {
					membersRace.Build(start, !set)
				}
			}) {
				return
			}
		}
	})
}

// memberBuilds deduplicates concurrent builds of the declarations of a class.
var memberBuilds flight.Group[sema.ClassSymbol]

// ClassMembers are the declared members of a class, built first for a Java class whose members
// are not yet (FirLazyJavaDeclarationList). Use it wherever Java classes reach.
func ClassMembers(s sema.ClassSymbol) (*sema.ClassMembers, bool) {
	EnsureMembers(s)
	return s.Data().Members.Get()
}

// DefaultType is FirClass.defaultType().
func DefaultType(s sema.ClassSymbol) sema.TypeId {
	ps := s.Data().TypeParameters
	args := make([]sema.Projection, len(ps))
	for i, p := range ps {
		args[i] = sema.InvariantOf(sema.TypeParameterType(p, false))
	}
	return sema.ClassType(s.ClassId(), args, false)
}

type memberBuilder struct {
	sym     sema.ClassSymbol
	origin  sema.Origin
	members sema.ClassMembers
	// constructorDispatchReceiver of constructors of inner classes: the outer class type.
	constructorDispatchReceiver sema.TypeId
}

func (b *memberBuilder) add(s sema.CallableSymbol, isStatic bool) {
	m := &b.members.Callables
	if isStatic {
		m = &b.members.StaticCallables
	}
	if *m == nil {
		*m = map[sema.Name][]sema.CallableSymbol{}
	}
	(*m)[s.Name()] = append((*m)[s.Name()], s)
}

type memberSpec struct {
	kind                  sema.CallableKind
	name                  sema.Name
	javaKind              MemberKind
	stack                 *typeParameterStack
	ownTypeParameters     []sema.TypeParamId
	classTypeParameters   bool
	status                sema.Status
	signature             sema.Signature
	returnType            sema.TypeId
	annotations           []sema.AnnotationValue
	constant              *sema.ConstValue
	isPrimary             bool
	isJavaRecordComponent bool
	accessors             bool
}

func (b *memberBuilder) alloc(m *memberSpec) sema.CallableSymbol {
	classID := b.sym.ClassId()
	var tps []sema.TypeParamId
	if m.classTypeParameters {
		// classTypeParameters = firJavaClass.typeParameters.filterIsInstance<FirTypeParameter>():
		// the class's own type parameters, not the outer ones an inner class captures.
		for _, p := range b.sym.Data().TypeParameters {
			if o, ok := p.Data().Owner.Get(); ok && (o.Kind == sema.OwnerClass || o.Kind == sema.OwnerTypeAlias) && o.Class == b.sym {
				tps = append(tps, p)
			}
		}
	}
	tps = append(tps, m.ownTypeParameters...)
	// One allocation backs the signature and every Once of the member.
	st := &struct {
		sema.CallableStorage
		sig sema.Signature
	}{sig: m.signature}
	st.CallableStorage = sema.CallableStorage{Status: m.status, Signature: &st.sig, ReturnType: m.returnType, Annotations: m.annotations, Constant: m.constant}
	which := sema.StoreStatus | sema.StoreSignature | sema.StoreReturnType | sema.StoreAnnotations | sema.StoreConstant
	if m.accessors {
		which |= sema.StoreAccessors
	}
	s := sema.AllocCallable(m.kind, sema.MemberCallableId(classID, m.name), b.origin, func(d *sema.CallableData) {
		d.TypeParameters = tps
		if m.kind == sema.CallableConstructor {
			d.DispatchReceiverType = b.constructorDispatchReceiver
		}
		st.Bind(d, which)
	})
	for _, p := range m.ownTypeParameters {
		p.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerCallable, Callable: s})
	}
	memberInfos.insert(s, &MemberInfo{Class: b.sym, Kind: m.javaKind, stack: m.stack, IsPrimary: m.isPrimary, IsJavaRecordComponent: m.isJavaRecordComponent})
	return s
}

func status(v sema.Visibility, m sema.Modality, flags uint32) sema.Status {
	return sema.Status{Visibility: v, Modality: m, Flags: flags}
}

// memberTypeParameters allocates a member's own type parameters and pushes them on a stack
// derived from the class's.
func memberTypeParameters(info *ClassInfo, owner java.TypeParameterOwner, params []java.TypeParameter) (*typeParameterStack, []sema.TypeParamId) {
	if len(params) == 0 {
		return info.stack, nil
	}
	ids := make([]sema.TypeParamId, len(params))
	stack := &typeParameterStack{parent: info.stack}
	for i := range params {
		ids[i] = sema.AllocTypeParam(params[i].Name, sema.Invariant, false)
		stack.own = append(stack.own, stackEntry{java.TypeParameterRef{Owner: owner, Name: params[i].Name}, ids[i]})
	}
	c := info.Facade.converter(stack)
	for i := range params {
		// Unenhanced bounds (FirJavaTypeParameter.initialBounds, as the override checker sees them).
		ids[i].Data().Bounds.Set(convertBounds(c, &params[i], modeDefault))
		ids[i].Data().Annotations.Set(info.Facade.convertAnnotations(params[i].Annotations, false))
	}
	return stack, ids
}

// ArrayElementType is the element type of a converted array type (arrayElementType of its
// lower bound; 0 when it is not an array).
func ArrayElementType(t sema.TypeId) sema.TypeId {
	l := t.LowerBoundIfFlexible()
	if l.Kind() != sema.KClass {
		return 0
	}
	ids := sema.StandardClassIDs()
	c := l.ClassId()
	if c == ids.Array {
		if args := l.TypeArguments(); len(args) > 0 {
			if a, ok := args[0].TypeOrNone(); ok {
				return a
			}
		}
		return 0
	}
	for e, a := range ids.PrimitiveArrayTypeByElementType {
		if a == c {
			return sema.ClassType(e, nil, false)
		}
	}
	return 0
}

func buildMembers(s sema.ClassSymbol, info *ClassInfo) *sema.ClassMembers {
	jc := info.Java
	f := info.Facade
	classID := s.ClassId()
	classStatus, _ := s.Data().Status.Get()
	isInner := classStatus.Has(sema.StatusInner)
	b := &memberBuilder{sym: s, origin: s.Data().Origin}
	if isInner && info.Outer != 0 {
		b.constructorDispatchReceiver = DefaultType(info.Outer)
	}
	classConverter := f.converter(info.stack)
	isAnnotation := jc.IsAnnotationType

	for i := range jc.Fields {
		fd := &jc.Fields[i]
		annotations := f.convertAnnotations(fd.Annotations, fd.IsDeprecatedInJavadoc)
		isStatic := fd.Modifiers.IsStatic
		var flags uint32
		if isStatic {
			flags = sema.StatusStatic
		}
		if fd.IsEnumEntry {
			ty := classConverter.toResolvedType(&fd.Type, modeAnnotationMember)
			e := b.alloc(&memberSpec{kind: sema.CallableEnumEntry, name: fd.Name, javaKind: MemberKind{MemberField, i}, stack: info.stack,
				status: status(visibility(fd.Modifiers.Visibility), sema.Final, flags), returnType: ty, annotations: annotations})
			b.members.EnumEntries = append(b.members.EnumEntries, e)
			b.add(e, isStatic)
			continue
		}
		ty := classConverter.toResolvedType(&fd.Type, modeDefault)
		if !fd.Modifiers.IsFinal {
			flags |= sema.StatusIsVar
		}
		var c *sema.ConstValue
		if fd.InitializerValue != nil {
			v := constant(fd.InitializerValue)
			c = &v
		}
		b.add(b.alloc(&memberSpec{kind: sema.CallableField, name: fd.Name, javaKind: MemberKind{MemberField, i}, stack: info.stack,
			status: status(visibility(fd.Modifiers.Visibility), sema.Final, flags), returnType: ty, annotations: annotations, constant: c}), isStatic)
	}

	// Annotation constructor parameters: value first, then the others in order.
	var annotationValueParam *sema.ValueParam
	var annotationParams []sema.ValueParam
	modeFor := func(name sema.Name) conversionMode {
		switch {
		case !isAnnotation:
			return modeDefault
		case name == nameValue:
			return modeAnnotationConstructorParameter
		}
		return modeAnnotationMember
	}
	for i := range jc.Methods {
		m := &jc.Methods[i]
		if java.IsObjectMethodInInterface(jc, m) {
			continue
		}
		stack, own := memberTypeParameters(info, java.TypeParameterOwner{Kind: java.OwnerMethod, Class: classID, Index: uint32(i)}, m.TypeParameters)
		c := f.converter(stack)
		memberMode := modeDefault
		if isAnnotation {
			memberMode = modeAnnotationMember
		}
		returnType := c.toResolvedType(&m.ReturnType, memberMode)
		var flags uint32
		if m.Modifiers.IsStatic {
			flags |= sema.StatusStatic
		}
		if m.IsNative {
			flags |= sema.StatusExternal
		}
		isRecordComponent := false
		if jc.IsRecord && len(m.ValueParameters) == 0 {
			for k := range jc.RecordComponents {
				if jc.RecordComponents[k].Name == m.Name {
					isRecordComponent = true
				}
			}
		}
		b.add(b.alloc(&memberSpec{kind: sema.CallableFunction, name: m.Name, javaKind: MemberKind{MemberMethod, i}, stack: stack, ownTypeParameters: own,
			status:    status(visibility(m.Modifiers.Visibility), memberModality(m.Modifiers), flags),
			signature: sema.Signature{ValueParameters: javaValueParameters(c, m.ValueParameters)}, returnType: returnType,
			annotations: f.convertAnnotations(m.Annotations, m.IsDeprecatedInJavadoc), isJavaRecordComponent: isRecordComponent}), m.Modifiers.IsStatic)
		if isAnnotation {
			ty := c.toResolvedType(&m.ReturnType, modeFor(m.Name))
			var element sema.TypeId
			if m.ReturnType.Kind == java.TypeArray && m.Name == nameValue {
				element = ArrayElementType(ty)
			}
			p := sema.ValueParam{Name: m.Name, Type: ty, VarargElement: element, HasDefault: m.AnnotationParameterDefaultValue != nil}
			if m.Name == nameValue {
				annotationValueParam = &p
			} else {
				annotationParams = append(annotationParams, p)
			}
		}
	}

	classType := DefaultType(s)
	var ctorFlags uint32
	if isInner {
		ctorFlags = sema.StatusInner
	}
	className := classID.ShortName()
	allocCtor := func(kind MemberKind, stack *typeParameterStack, own []sema.TypeParamId, v sema.Visibility, flags uint32, params []sema.ValueParam,
		annotations []sema.AnnotationValue, isPrimary bool) {
		c := b.alloc(&memberSpec{kind: sema.CallableConstructor, name: className, javaKind: kind, stack: stack, ownTypeParameters: own,
			classTypeParameters: true, status: status(v, sema.Final, flags), signature: sema.Signature{ValueParameters: params},
			returnType: classType, annotations: annotations, isPrimary: isPrimary})
		b.members.Constructors = append(b.members.Constructors, c)
	}
	if len(jc.Constructors) == 0 && classKind(jc) == sema.KindClass && !jc.IsRecord && jc.HasDefaultConstructor {
		allocCtor(MemberKind{Tag: MemberDefaultConstructor}, info.stack, nil, classStatus.Visibility, ctorFlags, nil, nil, true)
	}
	for i := range jc.Constructors {
		k := &jc.Constructors[i]
		stack, own := memberTypeParameters(info, java.TypeParameterOwner{Kind: java.OwnerConstructor, Class: classID, Index: uint32(i)}, k.TypeParameters)
		c := f.converter(stack)
		params := javaValueParameters(c, k.ValueParameters)
		if jc.IsRecord && k.IsCompact {
			// PSI's LightCompactConstructorParameters: the record components.
			params = recordComponentParameters(c, jc)
		}
		allocCtor(MemberKind{MemberConstructor, i}, stack, own, visibility(k.Modifiers.Visibility), ctorFlags, params,
			f.convertAnnotations(k.Annotations, k.IsDeprecatedInJavadoc), jc.IsRecord && isCanonicalConstructor(jc, k))
	}

	if jc.IsEnum {
		ids := sema.StandardClassIDs()
		enumType := sema.ClassType(classID, nil, false)
		st := status(sema.Public, sema.Final, sema.StatusStatic|sema.StatusHasStableParameterNames)
		b.add(b.alloc(&memberSpec{kind: sema.CallableFunction, name: sema.KnownValues, javaKind: MemberKind{Tag: MemberEnumValues}, stack: info.stack,
			status: st, returnType: sema.ClassType(ids.Array, []sema.Projection{sema.InvariantOf(enumType)}, false)}), true)
		b.add(b.alloc(&memberSpec{kind: sema.CallableFunction, name: sema.KnownValueOf, javaKind: MemberKind{Tag: MemberEnumValueOf}, stack: info.stack,
			status: st, signature: sema.Signature{ValueParameters: []sema.ValueParam{{Name: nameValue, Type: sema.ClassType(ids.String, nil, false)}}},
			returnType: enumType}), true)
		b.add(b.alloc(&memberSpec{kind: sema.CallableProperty, name: sema.KnownEntries, javaKind: MemberKind{Tag: MemberEnumEntries}, stack: info.stack,
			status: status(sema.Public, sema.Final, sema.StatusStatic), returnType: sema.ClassType(ids.EnumEntries, []sema.Projection{sema.InvariantOf(enumType)}, false),
			accessors: true}), true)
	}

	if isAnnotation {
		var params []sema.ValueParam
		if annotationValueParam != nil {
			params = append(params, *annotationValueParam)
		}
		params = append(params, annotationParams...)
		allocCtor(MemberKind{Tag: MemberAnnotationConstructor}, info.stack, nil, sema.Public, sema.StatusHasStableParameterNames, params, nil, true)
	}

	// Records from sources get their accessors and canonical constructor generated (class files
	// contain them).
	if jc.IsRecord && jc.IsFromSource() {
		for i := range jc.RecordComponents {
			rc := &jc.RecordComponents[i]
			hasAccessor := false
			for k := range jc.Methods {
				if jc.Methods[k].Name == rc.Name && len(jc.Methods[k].ValueParameters) == 0 {
					hasAccessor = true
				}
			}
			if hasAccessor {
				continue
			}
			b.add(b.alloc(&memberSpec{kind: sema.CallableFunction, name: rc.Name, javaKind: MemberKind{MemberRecordComponentAccessor, i}, stack: info.stack,
				status: status(sema.Public, sema.Final, 0), returnType: classConverter.toResolvedType(&rc.Type, modeDefault), isJavaRecordComponent: true}), false)
		}
		hasPrimary := false
		for _, c := range b.members.Constructors {
			if mi := JavaMemberInfo(c); mi != nil && mi.IsPrimary {
				hasPrimary = true
			}
		}
		if !hasPrimary {
			allocCtor(MemberKind{Tag: MemberRecordConstructor}, info.stack, nil, sema.Public, 0, recordComponentParameters(classConverter, jc), nil, true)
		}
	}
	// Nested classifiers (existingNestedClassifierNames).
	for _, n := range jc.InnerClassNames {
		if b.members.Classifiers == nil {
			b.members.Classifiers = map[sema.Name]sema.ClassId{}
		}
		b.members.Classifiers[n] = classID.Nested(n)
	}
	return &b.members
}

// recordComponentParameters are the record components as constructor parameters.
func recordComponentParameters(c typeConverter, jc *java.Class) []sema.ValueParam {
	params := make([]sema.ValueParam, len(jc.RecordComponents))
	for i := range jc.RecordComponents {
		rc := &jc.RecordComponents[i]
		ty := c.toResolvedType(&rc.Type, modeDefault)
		var element sema.TypeId
		if rc.IsVararg {
			element = ArrayElementType(ty)
		}
		params[i] = sema.ValueParam{Name: rc.Name, Type: ty, VarargElement: element}
	}
	return params
}

// isCanonicalConstructor is JavaPsiRecordUtil.isCanonicalConstructor: the compact constructor,
// or one whose parameter types erase to the record component types (names do not matter).
func isCanonicalConstructor(jc *java.Class, k *java.Constructor) bool {
	if k.IsCompact {
		return true
	}
	if len(k.ValueParameters) != len(jc.RecordComponents) {
		return false
	}
	for i := range k.ValueParameters {
		if descriptor(jc, &k.ValueParameters[i].Type, k.TypeParameters, nil) != descriptor(jc, &jc.RecordComponents[i].Type, nil, nil) {
			return false
		}
	}
	return true
}

func javaValueParameters(c typeConverter, params []java.ValueParameter) []sema.ValueParam {
	if len(params) == 0 {
		return nil
	}
	out := make([]sema.ValueParam, len(params))
	for i := range params {
		p := &params[i]
		ty := c.toResolvedType(&p.Type, modeDefault)
		var element sema.TypeId
		if p.IsVararg {
			element = ArrayElementType(ty)
		}
		name := p.Name
		if name == 0 {
			name = sema.NewName("p" + strconv.Itoa(i))
		}
		out[i] = sema.ValueParam{Name: name, Type: ty, VarargElement: element}
	}
	return out
}

var _ = fmt.Sprint
