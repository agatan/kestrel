package memberscope

// Port of FirFakeOverrideGenerator.kt via scopes/member/fake_override.rs. Callable copies
// (substitution overrides, intersection overrides, delegated members) are new symbols with a
// synthetic origin of the use-site session, Original pointing to the copied declaration, an
// explicit DispatchReceiverType, a status copied from the base (whose status must be
// resolved), and a substituted signature. Data FIR keeps in declaration attributes that has
// no field in CallableData lives in CopyExtras.
//
// Deviations (as in the Rust port): value parameters of copies get no symbols; annotations are
// copied only when the base's annotations are already resolved (consumers fall back to
// Original).

import (
	"fmt"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// DelegatedWrapperData is DelegatedWrapperData.
type DelegatedWrapperData struct {
	// Wrapped is the member of the delegate's type.
	Wrapped         sema.CallableSymbol
	ContainingClass sema.ClassId
	// DelegateFieldIndex is the index of the delegated supertype in the class header (the
	// delegate field $$delegate_<index>).
	DelegateFieldIndex uint32
}

// CopyExtras are the declaration attributes of callable copies without a CallableData field.
type CopyExtras struct {
	// DeferredReturnType is deferredCallableCopyReturnType.
	DeferredReturnType *DeferredReturnType
	// ContainsMultipleNonSubsumed is FirIntersectionCallableSymbol.containsMultipleNonSubsumed.
	ContainsMultipleNonSubsumed bool
	// Delegated is delegatedWrapperData.
	Delegated *DelegatedWrapperData
}

var copyExtras shardedMap[sema.CallableSymbol, *CopyExtras]

// CopyExtrasOf are the extras of a callable copy (nil for declarations and trivial copies).
func CopyExtrasOf(s sema.CallableSymbol) *CopyExtras {
	e, _ := copyExtras.get(s)
	return e
}

// NewParameterType is a replacement type of a value parameter of a copy.
type NewParameterType struct {
	Type, VarargElement sema.TypeId
}

// CopySpec are the arguments of createCopyForFir* (zero values: keep the base's).
type CopySpec struct {
	Kind sema.SyntheticKind
	Id   sema.CallableId
	// DispatchReceiverType is newDispatchReceiverType.
	DispatchReceiverType sema.TypeId
	IsExpect             bool
	NewModality          *sema.Modality
	NewVisibility        *sema.Visibility
	NewSetterVisibility  *sema.Visibility
	MarkAsOverride       bool
	NewReceiverType      sema.TypeId
	// NewContextParameterTypes and NewParameterTypes: nil keeps all; an entry 0 / nil keeps
	// the base's.
	NewContextParameterTypes []sema.TypeId
	HasNewContextTypes       bool
	NewParameterTypes        []*NewParameterType
	HasNewParameterTypes     bool
	NewReturnType            sema.TypeId
	// NewTypeParameters are the substituted copies (createNewTypeParametersAndSubstitutor).
	NewTypeParameters    []sema.TypeParamId
	HasNewTypeParameters bool
	DeferredReturnType   *DeferredReturnType
	// Original is originalForSubstitutionOverride / originalForIntersectionOverride / the
	// delegated member.
	Original                    sema.CallableSymbol
	Intersections               []sema.CallableSymbol
	ContainsMultipleNonSubsumed bool
	Delegated                   *DelegatedWrapperData
	CopyDefaultValues           bool
	// ExplicitBackingFieldReturnType / ExplicitBackingFieldDeferredReturnType (zero: the base
	// field's type).
	ExplicitBackingFieldReturnType         sema.TypeId
	ExplicitBackingFieldDeferredReturnType *DeferredReturnType
	// BaseBackingField is baseBackingField (0: the base property's explicit backing field).
	BaseBackingField sema.CallableSymbol
}

func NewCopySpec(kind sema.SyntheticKind, id sema.CallableId, original sema.CallableSymbol) *CopySpec {
	st, _ := original.Data().Status.Get()
	return &CopySpec{Kind: kind, Id: id, IsExpect: st.Has(sema.StatusExpect), MarkAsOverride: true, Original: original}
}

// resolvedStatus is checkStatusIsResolved.
func resolvedStatus(m sema.CallableSymbol) sema.Status {
	st, ok := m.Data().Status.Get()
	if !ok {
		panic(fmt.Sprintf("memberscope: status should be resolved for a declaration to create its fake override, otherwise the status of the fake override will never be resolved. The status was unresolved for %v", m.Data().Id))
	}
	return st
}

// copyStatus is FirDeclarationStatus.copy(visibility, modality, isExpect, isOverride); override
// 0 keeps the flag, 1 clears it, 2 sets it.
func copyStatus(base sema.Status, v *sema.Visibility, m *sema.Modality, isExpect bool, override int) sema.Status {
	flags := base.Flags &^ sema.StatusExpect
	if isExpect {
		flags |= sema.StatusExpect
	}
	switch override {
	case 1:
		flags &^= sema.StatusOverride
	case 2:
		flags |= sema.StatusOverride
	}
	st := sema.Status{Visibility: base.Visibility, Modality: base.Modality, Flags: flags}
	if v != nil {
		st.Visibility = *v
	}
	if m != nil {
		st.Modality = *m
	}
	return st
}

func boolOverride(b bool) int {
	if b {
		return 2
	}
	return 1
}

func copyValueParam(p sema.ValueParam, n *NewParameterType, copyDefaultValues bool) sema.ValueParam {
	q := sema.ValueParam{Name: p.Name, Type: p.Type, VarargElement: p.VarargElement, HasDefault: p.HasDefault && copyDefaultValues,
		IsCrossinline: p.IsCrossinline, IsNoinline: p.IsNoinline}
	if n != nil {
		q.Type, q.VarargElement = n.Type, n.VarargElement
	}
	return q
}

// allocCopy allocates a copy; typeParameters get the new symbol as owner when they are fresh
// copies.
// allocCopy allocates a copy with its status and annotations, the signature (nil: set later)
// and the return type (0: unset or deferred), all backed by one storage.
func allocCopy(env Env, kind sema.CallableKind, spec *CopySpec, status sema.Status, typeParameters []sema.TypeParamId, ownsTypeParameters bool,
	sig *sema.Signature, rt sema.TypeId) sema.CallableSymbol {
	origin := sema.Origin{Kind: sema.OriginSynthetic, Session: env.SessionId(), Synthetic: spec.Kind}
	st := &sema.CallableStorage{Status: status, Signature: sig, ReturnType: rt}
	which := sema.StoreStatus
	if a, ok := spec.Original.Data().Annotations.Get(); ok {
		st.Annotations = a
		which |= sema.StoreAnnotations
	}
	if sig != nil {
		which |= sema.StoreSignature
	}
	if rt != 0 {
		which |= sema.StoreReturnType
	}
	s := sema.AllocCallable(kind, spec.Id, origin, func(d *sema.CallableData) {
		// The dispatch receiver of an inner class's constructor is the outer instance; its class
		// stays the constructed one.
		if kind != sema.CallableConstructor && spec.DispatchReceiverType != 0 && spec.DispatchReceiverType.Kind() == sema.KClass {
			d.DispatchClass = spec.DispatchReceiverType.ClassId()
		} else {
			d.DispatchClass = spec.Id.Class
		}
		d.DispatchReceiverType = spec.DispatchReceiverType
		d.TypeParameters = typeParameters
		d.Original = spec.Original
		d.Intersections = spec.Intersections
		st.Bind(d, which)
	})
	if ownsTypeParameters {
		for _, tp := range typeParameters {
			if !tp.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerCallable, Callable: s}) {
				panic("memberscope: type parameter copy owned twice")
			}
		}
	}
	return s
}

func registerExtras(s sema.CallableSymbol, deferred *DeferredReturnType, spec *CopySpec) {
	if deferred == nil && !spec.ContainsMultipleNonSubsumed && spec.Delegated == nil {
		return
	}
	copyExtras.insertIfAbsent(s, &CopyExtras{DeferredReturnType: deferred, ContainsMultipleNonSubsumed: spec.ContainsMultipleNonSubsumed, Delegated: spec.Delegated})
}

// configuredSignature is the signature part of configureAnnotationsTypeParametersAndSignature.
type configuredSignature struct {
	typeParameters        []sema.TypeParamId
	ownsTypeParameters    bool
	receiver              sema.TypeId
	contextParameterTypes []sema.TypeId
	hasContextTypes       bool
	parameterTypes        []*NewParameterType
	hasParameterTypes     bool
	returnType            sema.TypeId
	deferred              *DeferredReturnType
}

func configureTypeParametersAndSignature(env Env, base sema.CallableSymbol, spec *CopySpec) configuredSignature {
	bd := base.Data()
	bs := signature(base)
	if len(bd.TypeParameters) > 0 && !spec.HasNewTypeParameters {
		// Copy the type parameters even without a substitution (each declaration owns its own).
		copied, s := CreateNewTypeParametersAndSubstitutor(env, bd.TypeParameters, EmptySubstitutor, spec.Kind, true)
		ctx := typeContext(env)
		pts := make([]*NewParameterType, len(bs.ValueParameters))
		for i, p := range bs.ValueParameters {
			if t, ok := s.SubstituteOrNull(ctx, p.Type); ok {
				n := &NewParameterType{Type: t}
				if p.VarargElement != 0 {
					n.VarargElement = s.SubstituteOrSelf(ctx, p.VarargElement)
				}
				pts[i] = n
			}
		}
		// substituteReceiverAndReturnType.
		var receiver sema.TypeId
		if spec.NewReceiverType != 0 {
			if t, ok := s.SubstituteOrNull(ctx, spec.NewReceiverType); ok {
				receiver = t
			}
		}
		if receiver == 0 && bs.Receiver != 0 {
			if t, ok := s.SubstituteOrNull(ctx, bs.Receiver); ok {
				receiver = t
			}
		}
		var cts []sema.TypeId
		if spec.HasNewContextTypes {
			for _, t := range spec.NewContextParameterTypes {
				var r sema.TypeId
				if t != 0 {
					if x, ok := s.SubstituteOrNull(ctx, t); ok {
						r = x
					}
				}
				cts = append(cts, r)
			}
		} else {
			for _, p := range bs.ContextParameters {
				var r sema.TypeId
				if x, ok := s.SubstituteOrNull(ctx, p.Type); ok {
					r = x
				}
				cts = append(cts, r)
			}
		}
		var rt sema.TypeId
		var deferred *DeferredReturnType
		if spec.NewReturnType != 0 {
			if x, ok := s.SubstituteOrNull(ctx, spec.NewReturnType); ok {
				rt = x
			}
		} else if t, ok := bd.ReturnType.Get(); ok {
			if x, ok := s.SubstituteOrNull(ctx, t); ok {
				rt = x
			}
		} else {
			deferred = &DeferredReturnType{Substitutor: s, Base: base}
		}
		return configuredSignature{typeParameters: copied, ownsTypeParameters: true, receiver: receiver, contextParameterTypes: cts, hasContextTypes: true,
			parameterTypes: pts, hasParameterTypes: true, returnType: rt, deferred: deferred}
	}
	c := configuredSignature{receiver: spec.NewReceiverType, contextParameterTypes: spec.NewContextParameterTypes, hasContextTypes: spec.HasNewContextTypes,
		parameterTypes: spec.NewParameterTypes, hasParameterTypes: spec.HasNewParameterTypes, returnType: spec.NewReturnType, deferred: spec.DeferredReturnType}
	if spec.HasNewTypeParameters {
		c.typeParameters = spec.NewTypeParameters
		c.ownsTypeParameters = !sameParams(spec.NewTypeParameters, bd.TypeParameters)
	}
	return c
}

func sameParams(a, b []sema.TypeParamId) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

// buildSignature is configureAnnotationsAndSignature: the final signature and return type of a
// copy (return type 0 when deferred).
func buildSignature(base sema.CallableSymbol, c *configuredSignature, copyDefaultValues, withValueParameters bool) (*sema.Signature, sema.TypeId, *DeferredReturnType) {
	bs := signature(base)
	deferred := c.deferred
	baseReturn, hasBaseReturn := base.Data().ReturnType.Get()
	if deferred == nil && !hasBaseReturn {
		deferred = &DeferredReturnType{Substitutor: EmptySubstitutor, Base: base}
	}
	var rt sema.TypeId
	if deferred == nil {
		rt = c.returnType
		if rt == 0 {
			rt = baseReturn
		}
	}
	sig := &sema.Signature{}
	if withValueParameters {
		for i, p := range bs.ValueParameters {
			var n *NewParameterType
			if c.hasParameterTypes && i < len(c.parameterTypes) {
				n = c.parameterTypes[i]
			}
			sig.ValueParameters = append(sig.ValueParameters, copyValueParam(p, n, copyDefaultValues))
		}
	}
	for i, p := range bs.ContextParameters {
		var n *NewParameterType
		if c.hasContextTypes && i < len(c.contextParameterTypes) && c.contextParameterTypes[i] != 0 {
			n = &NewParameterType{Type: c.contextParameterTypes[i]}
		}
		sig.ContextParameters = append(sig.ContextParameters, copyValueParam(p, n, false))
	}
	if bs.Receiver != 0 {
		sig.Receiver = bs.Receiver
		if c.receiver != 0 {
			sig.Receiver = c.receiver
		}
	}
	return sig, rt, deferred
}

// CreateCopyForFunction is createCopyForFirFunction.
func CreateCopyForFunction(env Env, base sema.CallableSymbol, spec *CopySpec) sema.CallableSymbol {
	bst := resolvedStatus(base)
	c := configureTypeParametersAndSignature(env, base, spec)
	sig, rt, deferred := buildSignature(base, &c, spec.CopyDefaultValues, true)
	st := copyStatus(bst, spec.NewVisibility, spec.NewModality, spec.IsExpect, boolOverride(spec.MarkAsOverride || bst.Has(sema.StatusOverride)))
	s := allocCopy(env, sema.CallableFunction, spec, st, c.typeParameters, c.ownsTypeParameters, sig, rt)
	registerExtras(s, deferred, spec)
	return s
}

// CreateCopyForConstructor is createCopyForFirConstructor (default values are copied:
// constructors override nothing).
func CreateCopyForConstructor(env Env, base sema.CallableSymbol, spec *CopySpec) sema.CallableSymbol {
	bst := resolvedStatus(base)
	c := configureTypeParametersAndSignature(env, base, spec)
	sig, rt, deferred := buildSignature(base, &c, true, true)
	s := allocCopy(env, sema.CallableConstructor, spec, copyStatus(bst, nil, nil, spec.IsExpect, 0), c.typeParameters, c.ownsTypeParameters, sig, rt)
	registerExtras(s, deferred, spec)
	return s
}

// CreateCopyForProperty is createCopyForFirProperty (with copies of the accessors).
func CreateCopyForProperty(env Env, base sema.CallableSymbol, spec *CopySpec) sema.CallableSymbol {
	bst := resolvedStatus(base)
	c := configureTypeParametersAndSignature(env, base, spec)
	sig, rt, deferred := buildSignature(base, &c, false, false)
	s := allocCopy(env, sema.CallableProperty, spec, copyStatus(bst, spec.NewVisibility, spec.NewModality, spec.IsExpect, 2), c.typeParameters, c.ownsTypeParameters, sig, rt)
	baseAccessors, _ := base.Data().Accessors.Get()
	accessor := func(ba sema.CallableSymbol, v *sema.Visibility, sig *sema.Signature, rt sema.TypeId) sema.CallableSymbol {
		ast := resolvedStatus(ba)
		as := *spec
		as.Id = sema.CallableId{Package: spec.Id.Package, Class: spec.Id.Class, Name: ba.Name()}
		as.Original = ba
		as.Intersections = nil
		if v == nil {
			v = &ast.Visibility
		}
		return allocCopy(env, sema.CallablePropertyAccessor, &as, copyStatus(ast, v, spec.NewModality, spec.IsExpect, 2), nil, false, sig, rt)
	}
	var acc sema.PropertyAccessors
	if baseAccessors.Getter != 0 {
		acc.Getter = accessor(baseAccessors.Getter, spec.NewVisibility, &sema.Signature{}, rt)
	}
	if baseAccessors.Setter != 0 {
		ret := sema.ClassType(sema.StandardClassIDs().Unit, nil, false)
		if t, ok := baseAccessors.Setter.Data().ReturnType.Get(); ok {
			ret = t
		}
		st := accessor(baseAccessors.Setter, spec.NewSetterVisibility, nil, ret)
		if rt != 0 {
			initSetterSignature(st, rt)
		}
		acc.Setter = st
	}
	// backingField = (baseBackingField ?: baseProperty.getExplicitBackingField())?.let { ... }.
	field := spec.BaseBackingField
	if field == 0 {
		field = ExplicitBackingFieldOf(env, base)
	}
	if field != 0 {
		acc.BackingField = copyBackingField(env, field, spec)
	}
	s.Data().Accessors.Set(acc)
	registerExtras(s, deferred, spec)
	return s
}

// copyBackingField is the buildBackingField { ... } of createCopyForFirProperty.
func copyBackingField(env Env, field sema.CallableSymbol, spec *CopySpec) sema.CallableSymbol {
	fs := *spec
	fs.Id = sema.CallableId{Package: spec.Id.Package, Class: spec.Id.Class, Name: field.Name()}
	fs.Original = field
	fs.Intersections = nil
	fs.ContainsMultipleNonSubsumed = false
	fs.Delegated = nil
	var rt sema.TypeId
	var deferred *DeferredReturnType
	switch {
	case spec.ExplicitBackingFieldReturnType != 0:
		rt = spec.ExplicitBackingFieldReturnType
	case spec.ExplicitBackingFieldDeferredReturnType != nil:
		deferred = spec.ExplicitBackingFieldDeferredReturnType
	default:
		if t, ok := field.Data().ReturnType.Get(); ok {
			rt = t
		} else {
			deferred = &DeferredReturnType{Substitutor: EmptySubstitutor, Base: field}
		}
	}
	s := allocCopy(env, sema.CallableField, &fs, resolvedStatus(field), nil, false, &sema.Signature{}, rt)
	registerExtras(s, deferred, &fs)
	return s
}

// CreateCopyForField is createCopyForFirField / createSubstitutionOverrideField.
func CreateCopyForField(env Env, base sema.CallableSymbol, spec *CopySpec) sema.CallableSymbol {
	bst := resolvedStatus(base)
	c := configureTypeParametersAndSignature(env, base, spec)
	sig, rt, deferred := buildSignature(base, &c, false, false)
	s := allocCopy(env, sema.CallableField, spec, copyStatus(bst, spec.NewVisibility, spec.NewModality, spec.IsExpect, 0), nil, false, sig, rt)
	registerExtras(s, deferred, spec)
	return s
}

// CallableIdForSubstitutionOverride is createSymbolForSubstitutionOverride: the copy's callable
// id (in the derived class when given).
func CallableIdForSubstitutionOverride(base sema.CallableSymbol, derived sema.ClassId) sema.CallableId {
	id := base.Data().Id
	if derived != 0 {
		return sema.MemberCallableId(derived, id.Name)
	}
	return id
}

// CreateNewTypeParametersAndSubstitutor is createNewTypeParametersAndSubstitutor: copies the
// original type parameters (with substituted bounds) and returns the substitutor for all other
// types: own type parameters first, then s (so that a bound B : A substituted with {A -> B} does
// not refer to itself, KT-70389), then the constructed class's own type parameters. The copies
// are nil when nothing changed and recreation is not forced.
func CreateNewTypeParametersAndSubstitutor(env Env, original []sema.TypeParamId, s *Substitutor, _ sema.SyntheticKind, force bool) ([]sema.TypeParamId, *Substitutor) {
	if len(original) == 0 {
		return nil, s
	}
	copies := make([]sema.TypeParamId, len(original))
	for i, tp := range original {
		d := tp.Data()
		copies[i] = sema.AllocTypeParam(d.Name, d.Variance, d.IsReified)
		if a, ok := d.Annotations.Get(); ok {
			copies[i].Data().Annotations.Set(a)
		}
	}
	isConstructedClassTypeParameter := func(p sema.TypeParamId) bool {
		o, ok := p.Data().Owner.Get()
		return ok && o.Kind == sema.OwnerClass
	}
	pairs := func(constructedClass bool) []ts.ParamSubstitution {
		var out []ts.ParamSubstitution
		for i, o := range original {
			if isConstructedClassTypeParameter(o) == constructedClass {
				out = append(out, ts.ParamSubstitution{Param: o, Type: sema.TypeParameterType(copies[i], false)})
			}
		}
		return out
	}
	chained := SubstitutorByMap(pairs(false), false).Chain(s).Chain(SubstitutorByMap(pairs(true), false))
	ctx := typeContext(env)
	changed := force
	for i, o := range original {
		ob := o.Bounds()
		bounds := make([]sema.TypeId, len(ob))
		for k, b := range ob {
			if x, ok := chained.SubstituteOrNull(ctx, b); ok {
				changed = true
				bounds[k] = x
			} else {
				bounds[k] = b
			}
		}
		copies[i].Data().Bounds.Set(bounds)
	}
	if !changed {
		return nil, s
	}
	return copies, chained
}

// AccessorName is the name of a property accessor symbol (<get-x> / <set-x>).
func AccessorName(property sema.Name, setter bool) sema.Name {
	if setter {
		return sema.NewName("<set-" + property.String() + ">")
	}
	return sema.NewName("<get-" + property.String() + ">")
}
