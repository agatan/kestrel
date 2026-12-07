package calls

// CollectTypeVariableUsagesInfo, via crates/kestrel_resolve/src/calls/stages/type_variable_usages.rs.
//
// Marks the fresh type variables of a candidate that occur in invariant or contravariant
// positions of its result (recordInfoAboutTypeVariableUsagesAsInvariantOrContravariantParameter).
// simplifyLowerConstraint reads the mark: `Foo <: T?` gives `Foo!! <: T` for an unmarked T, but
// `Foo <: T` (with a fork, 2.1+) for a marked one.

import (
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func collectTypeVariableUsagesInfo(h Host, c *Candidate) bool {
	s := c.Symbol()
	if s.Kind != SymbolCallable {
		return true
	}
	fresh := c.FreshVariables()
	if len(fresh) == 0 {
		return true
	}
	if s.Callable.Kind() == sema.CallableConstructor {
		// isContainedInInvariantOrContravariantPositionsAmongTypeParameters: the constructor's
		// type parameters are those of the constructed class (or type alias).
		params := candidateTypeParameters(h, c)
		for _, v := range fresh {
			p, ok := typeParameterBased(v)
			if !ok {
				continue
			}
			for _, tp := range params {
				if tp == p && tp.Variance() != sema.Out {
					recordUsage(v)
					break
				}
			}
		}
		return true
	}
	returnType := h.ReturnType(s.Callable)
	view := usageView{x: h.Session().Ctx, h: h, system: c.System()}
	var marked []sema.TypeVarId
	for _, v := range fresh {
		if _, ok := typeParameterBased(v); ok && view.containedWithDependencies(v, returnType) {
			marked = append(marked, v)
		}
	}
	for _, v := range marked {
		recordUsage(v)
	}
	return true
}

func recordUsage(v sema.TypeVarId) { v.Data().ContainedInInvariantOrContravariantPositions.Store(true) }

// typeParameterBased is the type parameter of a ConeTypeParameterBasedTypeVariable.
func typeParameterBased(v sema.TypeVarId) (sema.TypeParamId, bool) {
	d := v.Data()
	if d.Kind == sema.TypeVarTypeParameterBased && d.OriginalTypeParameter != 0 {
		return d.OriginalTypeParameter, true
	}
	return 0, false
}

type usageView struct {
	x      ts.Context
	h      Host
	system *inference.System
}

type dependentParameter struct {
	v     sema.TypeVarId
	bound sema.TypeId // 0: none
}

// contained is isContainedInInvariantOrContravariantPositions(session, variableTypeConstructor,
// baseType, wasOutVariance).
func (w usageView) contained(variable sema.TypeVarId, base sema.TypeId, wasOut bool) bool {
	if base.Kind() != sema.KClass {
		return false
	}
	dependent, ok := w.typeParameterByVariable(variable)
	if !ok {
		return false
	}
	ss := w.h.Session()
	declaration, ok := ss.Resolver.ClassLike(ss.SessionId, base.ClassId())
	if !ok {
		return false
	}
	declared := declaration.Data().TypeParameters
	args := base.TypeArguments()
	if len(declared) < len(args) {
		return false
	}
	for i, a := range args {
		t, ok := a.TypeOrNone()
		if !ok || t.IsMarkedNullable() {
			continue
		}
		current := declared[i].Variance() == sema.Out || a.Kind == sema.ProjOut
		fromTop := wasOut && current
		tc := w.x.TypeConstructor(t)
		if ((tc.Kind == ts.TCTypeParameter && tc.Param == dependent) || (tc.Kind == ts.TCTypeVariable && tc.Var == variable)) && !fromTop {
			return true
		}
		if w.contained(variable, t, fromTop) {
			return true
		}
	}
	return false
}

// containedWithDependencies is isContainedInInvariantOrContravariantPositionsWithDependencies.
func (w usageView) containedWithDependencies(variable sema.TypeVarId, returnType sema.TypeId) bool {
	if w.contained(variable, returnType, true) {
		return true
	}
	for _, v := range w.dependingOnTypeParameter(variable) {
		if w.contained(v, returnType, true) {
			return true
		}
	}
	deps := w.dependentTypeParameters(variable, nil)
	for _, d := range deps {
		if w.contained(d.v, returnType, true) {
			return true
		}
	}
	if !w.containedAmongUpperBound(variable, deps) {
		return false
	}
	for _, d := range deps {
		p, ok := w.typeParameterByVariable(d.v)
		if !ok {
			continue
		}
		if ts.Contains(returnType, func(t sema.TypeId) bool {
			tc := w.x.TypeConstructor(t)
			return tc.Kind == ts.TCTypeParameter && tc.Param == p && !w.x.IsMarkedNullable(t)
		}) {
			return true
		}
	}
	return false
}

func declaredUpperBounds(constraints []*inference.Constraint, dst []sema.TypeId) []sema.TypeId {
	for _, k := range constraints {
		if k.Position.From().Kind == inference.PosDeclaredUpperBound && k.Kind == inference.Upper {
			dst = append(dst, k.Type)
		}
	}
	return dst
}

func containsDependent(list []dependentParameter, d dependentParameter) bool {
	for _, x := range list {
		if x == d {
			return true
		}
	}
	return false
}

// dependentTypeParameters is getDependentTypeParameters(variable, dependentTypeParametersSeen):
// the not fixed variables with a declared upper bound on variable, with the bound that mentions it.
func (w usageView) dependentTypeParameters(variable sema.TypeVarId, seen []dependentParameter) []dependentParameter {
	isVariable := func(t sema.TypeId) bool {
		tc := w.x.TypeConstructor(t)
		return tc.Kind == ts.TCTypeVariable && tc.Var == variable
	}
	var dependent []dependentParameter
	nf := w.system.NotFixedTypeVariables()
	var bounds []sema.TypeId
	for i, tc := range nf.Keys() {
		bounds = declaredUpperBounds(nf.Values()[i].Constraints().Items, bounds[:0])
		for _, b := range bounds {
			var entry dependentParameter
			found := false
			if !isVariable(b) {
				for _, u := range bounds {
					if ts.Contains(u, isVariable) {
						entry, found = dependentParameter{tc, u}, true
						break
					}
				}
			} else {
				entry, found = dependentParameter{tc, 0}, true
			}
			if found && !containsDependent(seen, entry) && entry.v != variable {
				dependent = append(dependent, entry)
			}
		}
	}
	result := append([]dependentParameter(nil), dependent...)
	for _, d := range dependent {
		if d.v != variable {
			seenNow := append(append([]dependentParameter(nil), dependent...), seen...)
			result = append(result, w.dependentTypeParameters(d.v, seenNow)...)
		}
	}
	return result
}

// containedAmongUpperBound is isContainedInInvariantOrContravariantPositionsAmongUpperBound.
func (w usageView) containedAmongUpperBound(checking sema.TypeVarId, deps []dependentParameter) bool {
	current := checking
	for _, d := range deps {
		ok := d.bound == 0 || w.contained(current, d.bound, true)
		current = d.v
		if ok {
			return true
		}
	}
	return false
}

// typeParameterByVariable is getTypeParameterByVariable(typeConstructor).
func (w usageView) typeParameterByVariable(variable sema.TypeVarId) (sema.TypeParamId, bool) {
	for _, v := range w.system.AllTypeVariables() {
		if v == variable {
			return typeParameterBased(variable)
		}
	}
	return 0, false
}

// dependingOnTypeParameter is getDependingOnTypeParameter(variable): the variables variable has
// a declared upper bound on.
func (w usageView) dependingOnTypeParameter(variable sema.TypeVarId) []sema.TypeVarId {
	vc, ok := w.system.NotFixedTypeVariables().Get(variable)
	if !ok {
		return nil
	}
	var out []sema.TypeVarId
	for _, b := range declaredUpperBounds(vc.Constraints().Items, nil) {
		if tc := w.x.TypeConstructor(b); tc.Kind == ts.TCTypeVariable {
			out = append(out, tc.Var)
		}
	}
	return out
}
