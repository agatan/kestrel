package memberscope

// Port of the SAM interface detection of FirSamResolver.kt (resolveFunctionTypeIfSamInterface,
// getSamInfoForPossibleSamType, getSingleAbstractMethodOrNull) via
// crates/kestrel_resolve/src/java/sam.rs: which interfaces (Java or Kotlin `fun interface`s) are
// SAM types, their single abstract method and the function type a lambda converts to. SAM
// constructors and compiler-plugin SAM conversion transformers are not ported.

import (
	"slices"

	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// SamInfo is SAMInfo: the abstract method and its (unsubstituted) function type.
type SamInfo struct {
	Symbol       sema.CallableSymbol
	FunctionType sema.TypeId
}

// SamConversionInfo is SamConversionInfo.
type SamConversionInfo struct {
	FunctionalType sema.TypeId
	SamType        sema.TypeId
}

// samResult is a cached resolveFunctionTypeIfSamInterface (ok false: not a SAM interface).
type samResult struct {
	info SamInfo
	ok   bool
}

var publicMethodNamesInObject = map[string]bool{"equals": true, "hashCode": true, "getClass": true, "wait": true, "notify": true, "notifyAll": true, "toString": true}

func isAbstractMember(f sema.CallableSymbol) bool {
	st, ok := f.Data().Status.Get()
	return ok && st.Modality == sema.Abstract
}

func hasTypeOf(t sema.TypeId, class sema.ClassId, allowNullable bool) bool {
	return classIdOf(t.LowerBoundIfFlexible()) == class && (allowNullable || !t.UpperBoundIfFlexible().IsMarkedNullable() || t.Kind() == sema.KFlexible)
}

// isPublicInObject is isPublicInObject.
func isPublicInObject(f sema.CallableSymbol, checkOnlyName bool) bool {
	if !isJavaOrEnhancement(f) {
		return false
	}
	name := f.Data().Id.Name.String()
	if !publicMethodNamesInObject[name] {
		return false
	}
	if checkOnlyName {
		return true
	}
	sig, ok := f.Data().Signature.Get()
	if !ok || sig == nil || sig.Receiver != 0 || len(sig.ContextParameters) != 0 {
		return false
	}
	p := sig.ValueParameters
	ids := sema.StandardClassIDs()
	switch name {
	case "equals":
		return len(p) == 1 && hasTypeOf(p[0].Type, ids.Any, true)
	case "wait":
		switch len(p) {
		case 0:
			return true
		case 1:
			return hasTypeOf(p[0].Type, ids.Long, false)
		case 2:
			return hasTypeOf(p[0].Type, ids.Long, false) && hasTypeOf(p[1].Type, ids.Int, false)
		}
		return false
	}
	return len(p) == 0
}

// functionTypeForAbstractMethod is createFunctionType for a SAM method.
func functionTypeForAbstractMethod(f sema.CallableSymbol) sema.TypeId {
	d := f.Data()
	sig, ok := d.Signature.Get()
	if !ok || sig == nil {
		panic("memberscope: SAM method without a signature")
	}
	kind := sema.FunctionKind
	if st, ok := d.Status.Get(); ok && st.Has(sema.StatusSuspend) {
		kind = sema.SuspendFunctionKind
	}
	args := make([]sema.Projection, 0, len(sig.ContextParameters)+len(sig.ValueParameters)+2)
	for _, p := range sig.ContextParameters {
		args = append(args, sema.InvariantOf(p.Type))
	}
	if sig.Receiver != 0 {
		args = append(args, sema.InvariantOf(sig.Receiver))
	}
	for _, p := range sig.ValueParameters {
		args = append(args, sema.InvariantOf(p.Type))
	}
	arity := len(args)
	rt, ok := d.ReturnType.Get()
	if !ok {
		panic("memberscope: SAM method without a return type")
	}
	args = append(args, sema.InvariantOf(rt))
	attrs := &sema.Attrs{ContextFunctionTypeParams: uint8(len(sig.ContextParameters))}
	if sig.Receiver != 0 {
		attrs.Flags |= sema.AttrExtensionFunctionType
	}
	return sema.ClassTypeWithAttrs(kind.NumberedClassId(arity), args, false, attrs)
}

// hasMoreThanOneAbstractFunctionOrAbstractProperty over the declared members.
func hasMoreThanOneAbstractFunctionOrAbstractProperty(class sema.ClassSymbol) bool {
	firjava.EnsureMembers(class)
	members, ok := class.Data().Members.Get()
	if !ok || members == nil {
		return false
	}
	wasAbstractFunction := false
	for _, ss := range members.Callables {
		for _, s := range ss {
			switch {
			case s.Kind() == sema.CallableProperty && isAbstractMember(s):
				return true
			case s.Kind() == sema.CallableFunction && isAbstractMember(s) && !isPublicInObject(s, true):
				if wasAbstractFunction {
					return true
				}
				wasAbstractFunction = true
			}
		}
	}
	return false
}

// singleAbstractMethod is getSingleAbstractMethodOrNull.
func (ss *ScopeSession) singleAbstractMethod(class sema.ClassSymbol) (sema.CallableSymbol, bool) {
	like := class.Data().Like
	if like.Tag != sema.LikeClass || like.Class != sema.KindInterface || hasMoreThanOneAbstractFunctionOrAbstractProperty(class) {
		return 0, false
	}
	scope := ss.UnsubstitutedScope(class)
	var result sema.CallableSymbol
	incorrect := false
	names := make([]sema.Name, 0, len(scope.CallableNames()))
	for n := range scope.CallableNames() {
		names = append(names, n)
	}
	slices.SortFunc(names, func(a, b sema.Name) int {
		switch x, y := a.String(), b.String(); {
		case x < y:
			return -1
		case x > y:
			return 1
		}
		return 0
	})
	for _, name := range names {
		if incorrect {
			break
		}
		scope.ProcessPropertiesByName(name, func(p sema.CallableSymbol) {
			if p.Kind() == sema.CallableProperty && isAbstractMember(p) {
				incorrect = true
			}
		})
		if incorrect {
			break
		}
		scope.ProcessFunctionsByName(name, func(f sema.CallableSymbol) {
			if !isAbstractMember(f) || isPublicInObject(f, false) {
				return
			}
			if result != 0 {
				incorrect = true
			} else {
				result = f
			}
		})
	}
	if result == 0 || incorrect || len(result.Data().TypeParameters) != 0 {
		return 0, false
	}
	return result, true
}

// ResolveFunctionTypeIfSamInterface is resolveFunctionTypeIfSamInterface (cached per scope
// session).
func (ss *ScopeSession) ResolveFunctionTypeIfSamInterface(class sema.ClassSymbol) (SamInfo, bool) {
	r := ss.sams.getOrInsertWith(class, func() samResult {
		st, ok := class.Data().Status.Get()
		if !ok || !st.Has(sema.StatusFunInterface) {
			return samResult{}
		}
		m, ok := ss.singleAbstractMethod(class)
		if !ok {
			return samResult{}
		}
		return samResult{SamInfo{m, functionTypeForAbstractMethod(m)}, true}
	})
	return r.info, r.ok
}

// SamInfoForPossibleSamType is getSamInfoForPossibleSamType.
func (ss *ScopeSession) SamInfoForPossibleSamType(t sema.TypeId) (SamConversionInfo, bool) {
	ctx := ts.NewContext(ss.Env)
	switch t.Kind() {
	case sema.KClass:
		f, ok := ss.functionTypeForPossibleSamType(ctx.FullyExpandedType(t))
		return SamConversionInfo{f, t}, ok
	case sema.KFlexible:
		d := t.Value()
		lower, ok := ss.SamInfoForPossibleSamType(d.Lower)
		if !ok {
			return SamConversionInfo{}, false
		}
		if ts.IsTrivialFlexible(t) {
			return SamConversionInfo{ctx.ToTrivialFlexibleType(lower.FunctionalType.LowerBoundIfFlexible()), t}, true
		}
		upper, ok := ss.SamInfoForPossibleSamType(d.Upper)
		if !ok {
			return SamConversionInfo{}, false
		}
		return SamConversionInfo{ts.NewFlexible(lower.FunctionalType.LowerBoundIfFlexible(), upper.FunctionalType.UpperBoundIfFlexible()), t}, true
	case sema.KCaptured:
		if l := t.Value().Constructor.Data().LowerType; l != 0 {
			return ss.SamInfoForPossibleSamType(l)
		}
	}
	return SamConversionInfo{}, false
}

// functionTypeForPossibleSamType is getFunctionTypeForPossibleSamType.
func (ss *ScopeSession) functionTypeForPossibleSamType(t sema.TypeId) (sema.TypeId, bool) {
	id := classIdOf(t)
	if id == 0 {
		return 0, false
	}
	class, ok := ss.Env.ClassSymbol(id)
	if !ok || class.Data().Like.Tag != sema.LikeClass {
		return 0, false
	}
	info, ok := ss.ResolveFunctionTypeIfSamInterface(class)
	if !ok {
		return 0, false
	}
	ctx := ts.NewContext(ss.Env)
	f := ss.substitutorWithUpperBounds(class.Data().TypeParameters, t).SubstituteOrSelf(ctx, info.FunctionType)
	return ctx.WithNullabilityOf(f, t), true
}

// substitutorWithUpperBounds is buildSubstitutorWithUpperBounds: star projections become the
// first bound (unless it refers to the class's type parameters).
func (ss *ScopeSession) substitutorWithUpperBounds(params []sema.TypeParamId, t sema.TypeId) *Substitutor {
	args := t.TypeArguments()
	m := make([]ts.ParamSubstitution, 0, min(len(params), len(args)))
	for i := range min(len(params), len(args)) {
		p := params[i]
		ty, ok := args[i].TypeOrNone()
		if !ok {
			bounds := ss.Env.TypeParameterBounds(p)
			switch {
			case len(bounds) == 0:
				ty = ts.Standard().NullableAny
			case ts.Contains(bounds[0], func(x sema.TypeId) bool {
				return x.Kind() == sema.KTypeParameter && slices.Contains(params, x.Value().Param)
			}):
				ty = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrCannotInferTypeParameterType, Param: p,
					Text: "Parameter " + p.Name().String() + " has a cycle in its upper bounds"})
			default:
				ty = bounds[0]
			}
		}
		m = append(m, ts.ParamSubstitution{Param: p, Type: ty})
	}
	return SubstitutorByMap(m, false)
}
