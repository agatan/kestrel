package calls

// Port of crates/ktrs_resolve/src/calls/typealias_constructors.rs: the constructor copies of
// TypeAliasConstructorsSubstitutingScope.

import (
	"sync"

	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

type aliasConstructorKey struct {
	alias       sema.ClassSymbol
	constructor sema.CallableSymbol
}

var aliasConstructors struct {
	mu      sync.Mutex
	cache   map[aliasConstructorKey]sema.CallableSymbol
	aliasOf map[sema.CallableSymbol]sema.ClassSymbol
}

// typeAliasOfConstructor is the type alias of a type alias constructor (0: none).
// It is read for every candidate: a lock-free table (aliasOfConstructor), written under the mutex.
func typeAliasOfConstructor(s sema.CallableSymbol) sema.ClassSymbol {
	if a := aliasOfConstructor.Get(s); a != nil {
		return *a
	}
	return 0
}

// aliasOfConstructor is aliasConstructors.aliasOf for lock-free reads.
var aliasOfConstructor sema.DenseTable[sema.CallableSymbol, sema.ClassSymbol]

// typeAliasConstructor is the constructor of alias copied from the constructor of its expanded
// class (false: the alias does not expand to a class).
func typeAliasConstructor(h Host, alias sema.ClassSymbol, constructor sema.CallableSymbol) (sema.CallableSymbol, bool) {
	key := aliasConstructorKey{alias, constructor}
	aliasConstructors.mu.Lock()
	if c, ok := aliasConstructors.cache[key]; ok {
		aliasConstructors.mu.Unlock()
		return c, true
	}
	aliasConstructors.mu.Unlock()
	s := h.Session()
	c := s.Ctx
	e, ok := s.Resolver.AliasExpansion(alias)
	if !ok {
		return 0, false
	}
	expansion := c.FullyExpandedType(e)
	if expansion.Kind() != sema.KClass {
		return 0, false
	}
	class, ok := s.Resolver.ClassLike(s.SessionId, expansion.ClassId())
	if !ok {
		return 0, false
	}
	var m []ts.ParamSubstitution
	args := expansion.TypeArguments()
	for i, p := range class.Data().TypeParameters {
		if i >= len(args) {
			break
		}
		if t, ok := args[i].TypeOrNone(); ok {
			m = append(m, ts.ParamSubstitution{Param: p, Type: t})
		}
	}
	sub := ts.CreateSubstitutorByMap(m, false)
	subst := func(t sema.TypeId) sema.TypeId {
		if t == 0 || sub == nil {
			return t
		}
		return ts.SubstituteOrSelf(sub, c, t)
	}
	o := constructor.Data()
	sig, ok := o.Signature.Get()
	if !ok || sig == nil {
		return 0, false
	}
	params := make([]sema.ValueParam, len(sig.ValueParameters))
	for i, p := range sig.ValueParameters {
		p.Type, p.VarargElement = subst(p.Type), subst(p.VarargElement)
		params[i] = p
	}
	contexts := make([]sema.ValueParam, len(sig.ContextParameters))
	for i, p := range sig.ContextParameters {
		p.Type = subst(p.Type)
		contexts[i] = p
	}
	// outerType(expandedType): a type alias of an inner class (typealias OI = Outer.Inner) has the
	// outer type as extension receiver (Outer().OI() reads as fun Outer.OI(): OI).
	receiver := subst(sig.Receiver)
	if s.Resolver.IsInner(class) {
		if containing, ok := s.Resolver.ContainingClass(s.SessionId, class); ok {
			own := s.Resolver.OwnTypeParameterCount(class)
			var outerArgs []sema.Projection
			if own < len(args) {
				outerArgs = args[own:]
			}
			receiver = sema.ClassType(containing.ClassId(), outerArgs, false)
		}
	}
	copied := sema.AllocCallable(sema.CallableConstructor, o.Id, sema.Origin{Kind: sema.OriginSynthetic, Session: s.SessionId, Synthetic: sema.SynTypeAliasConstructor},
		func(d *sema.CallableData) {
			d.DispatchClass, d.TypeParameters, d.Original = o.DispatchClass, alias.Data().TypeParameters, constructor
			if st, ok := o.Status.Get(); ok {
				d.Status.Set(st)
			}
			d.Signature.Set(&sema.Signature{Receiver: receiver, ContextParameters: contexts, ValueParameters: params})
			d.ReturnType.Set(expansion)
			as, _ := o.Annotations.Get()
			d.Annotations.Set(as)
		})
	aliasConstructors.mu.Lock()
	defer aliasConstructors.mu.Unlock()
	if aliasConstructors.cache == nil {
		aliasConstructors.cache, aliasConstructors.aliasOf = map[aliasConstructorKey]sema.CallableSymbol{}, map[sema.CallableSymbol]sema.ClassSymbol{}
	}
	if existing, ok := aliasConstructors.cache[key]; ok {
		return existing, true
	}
	aliasConstructors.cache[key] = copied
	aliasConstructors.aliasOf[copied] = alias
	aliasOfConstructor.Set(copied, &alias)
	return copied, true
}
