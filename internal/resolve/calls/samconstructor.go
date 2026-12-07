package calls

// SAM constructors: buildSamConstructorForRegularClass / getSamConstructor of FirSamResolver.kt,
// via crates/kestrel_resolve/src/calls/sam_constructor.rs.

import (
	"slices"
	"sync"

	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// samConstructors caches getSamConstructor per class or type alias (0: none).
var samConstructors sync.Map // sema.ClassSymbol → sema.CallableSymbol

// samConstructor is FirSamResolver.getSamConstructor(firClassOrTypeAlias).
func samConstructor(h Host, class sema.ClassSymbol) (sema.CallableSymbol, bool) {
	var build func(Host, sema.ClassSymbol) sema.CallableSymbol
	switch class.Data().Like.Tag {
	case sema.LikeClass:
		build = buildSamConstructorForRegularClass
	case sema.LikeTypeAlias:
		build = buildSamConstructorForTypeAlias
	default:
		return 0, false
	}
	if v, ok := samConstructors.Load(class); ok {
		s := v.(sema.CallableSymbol)
		return s, s != 0
	}
	v, _ := samConstructors.LoadOrStore(class, build(h, class))
	s := v.(sema.CallableSymbol)
	return s, s != 0
}

func samConstructorId(c sema.ClassId) sema.CallableId {
	outer, _ := c.Outer()
	return sema.CallableId{Package: c.Package(), Class: outer, Name: c.ShortName()}
}

// buildSamConstructorForTypeAlias is buildSamConstructorForTypeAlias(typeAliasSymbol): the SAM
// constructor of the expanded class with the alias's type parameters, the parameter types
// substituted by the expansion and the expanded type as return type.
func buildSamConstructorForTypeAlias(h Host, alias sema.ClassSymbol) sema.CallableSymbol {
	ss := h.Session()
	x := ss.Ctx
	e, ok := ss.Resolver.AliasExpansion(alias)
	if !ok {
		return 0
	}
	expansion := x.FullyExpandedType(e)
	if expansion.Kind() != sema.KClass {
		return 0
	}
	class, ok := ss.Resolver.ClassLike(ss.SessionId, expansion.ClassId())
	if !ok || class.Data().Like.Tag != sema.LikeClass {
		return 0
	}
	forClass, ok := samConstructor(h, class)
	if !ok {
		return 0
	}
	o := forClass.Data()
	// buildSubstitutorWithUpperBounds(type): the constructor owns the type parameters.
	own := o.TypeParameters
	args := expansion.TypeArguments()
	m := make([]ts.ParamSubstitution, 0, len(own))
	for i, p := range own {
		if i >= len(args) {
			break
		}
		t, ok := args[i].TypeOrNone()
		if !ok {
			bounds, _ := p.Data().Bounds.Get()
			switch {
			case len(bounds) == 0:
				t = ts.Standard().NullableAny
			case ts.Contains(bounds[0], func(y sema.TypeId) bool {
				return y.Kind() == sema.KTypeParameter && slices.Contains(own, y.Value().Param)
			}):
				t = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrCannotInferTypeParameterType, Param: p,
					Text: "Parameter " + p.Data().Name.String() + " has a cycle in its upper bounds"})
			default:
				t = bounds[0]
			}
		}
		m = append(m, ts.ParamSubstitution{Param: p, Type: t})
	}
	sub := memberscope.SubstitutorByMap(m, false)
	sig, ok := o.Signature.Get()
	if !ok {
		return 0
	}
	subst := func(t sema.TypeId) sema.TypeId {
		if t == 0 {
			return 0
		}
		return sub.SubstituteOrSelf(x, t)
	}
	substParams := func(ps []sema.ValueParam) []sema.ValueParam {
		out := make([]sema.ValueParam, len(ps))
		for i, p := range ps {
			p.Type, p.VarargElement = subst(p.Type), subst(p.VarargElement)
			out[i] = p
		}
		return out
	}
	newSig := &sema.Signature{ContextParameters: substParams(sig.ContextParameters), ValueParameters: substParams(sig.ValueParameters)}
	annotations, _ := o.Annotations.Get()
	status, hasStatus := o.Status.Get()
	return sema.AllocCallable(sema.CallableFunction, samConstructorId(alias.ClassId()), sema.Origin{Kind: sema.OriginSynthetic, Session: ss.SessionId, Synthetic: sema.SynSamConstructor},
		func(d *sema.CallableData) {
			d.DispatchClass = 0
			d.TypeParameters = alias.Data().TypeParameters
			d.Original = forClass
			if hasStatus {
				d.Status.Set(status)
			}
			d.Signature.Set(newSig)
			d.ReturnType.Set(expansion)
			d.Annotations.Set(annotations)
		})
}

// buildSamConstructorForRegularClass is buildSamConstructorForRegularClass(classSymbol).
func buildSamConstructorForRegularClass(h Host, class sema.ClassSymbol) sema.CallableSymbol {
	ss := h.Session()
	info, ok := ss.Scopes.ResolveFunctionTypeIfSamInterface(class)
	if !ok {
		return 0
	}
	x := ss.Ctx
	classId := class.ClassId()
	oldParams := class.Data().TypeParameters
	newParams := make([]sema.TypeParamId, len(oldParams))
	m := make([]ts.ParamSubstitution, len(oldParams))
	for i, p := range oldParams {
		newParams[i] = sema.AllocTypeParam(p.Data().Name, sema.Invariant, false)
		m[i] = ts.ParamSubstitution{Param: p, Type: sema.TypeParameterType(newParams[i], false)}
	}
	sub := memberscope.SubstitutorByMap(m, false)
	for i, n := range newParams {
		old := x.GetUpperBounds(oldParams[i])
		bounds := make([]sema.TypeId, len(old))
		for j, b := range old {
			bounds[j] = sub.SubstituteOrSelf(x, b)
		}
		n.Data().Bounds.Set(bounds)
		n.Data().Annotations.Set(nil)
	}
	status := ss.Resolver.ClassStatus(class)
	status.Modality = sema.Final
	args := make([]sema.Projection, len(newParams))
	for i, p := range newParams {
		args[i] = sema.InvariantOf(sema.TypeParameterType(p, false))
	}
	parameter := sema.ValueParam{Name: sema.Identifier("function"), Type: sub.SubstituteOrSelf(x, info.FunctionType)}
	annotations, _ := info.Symbol.Data().Annotations.Get()
	symbol := sema.AllocCallable(sema.CallableFunction, samConstructorId(classId), sema.Origin{Kind: sema.OriginSynthetic, Session: ss.SessionId, Synthetic: sema.SynSamConstructor},
		func(d *sema.CallableData) {
			d.DispatchClass = 0
			d.TypeParameters = newParams
			d.Status.Set(status)
			d.ReturnType.Set(sema.ClassType(classId, args, false))
			d.Signature.Set(&sema.Signature{ValueParameters: []sema.ValueParam{parameter}})
			d.Annotations.Set(annotations)
		})
	for _, p := range newParams {
		p.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerCallable, Callable: symbol})
	}
	return symbol
}
