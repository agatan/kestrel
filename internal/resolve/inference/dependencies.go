package inference

// Port of TypeVariableDependencyInformationProvider.kt via
// crates/kestrel_resolve/src/inference/dependency_provider.rs.

import (
	"slices"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type varSet = map[sema.TypeVarId]struct{}

// DependencyProvider is TypeVariableDependencyInformationProvider.
type DependencyProvider struct {
	outerTypeVariables   varSet
	pclaEnhancementsIn21 bool
	// deep: not oriented edges (A has UPPER(Function1<B, R>) => A and B are related deeply).
	deep edges
	// shallow: not oriented edges (A has UPPER(B) => A and B are related shallowly).
	shallow edges
	// postponeArgumentsEdges are oriented edges.
	postponeArgumentsEdges edges
	// The related sets (small: slices).
	relatedToAllOutputTypes                    []sema.TypeVarId
	relatedToTopLevelType                      []sema.TypeVarId
	relatedToAtomsWithExpectedTypeAsStaticRcvr []sema.TypeVarId
	relatedToOuterTypeVariables                []sema.TypeVarId
}

func NewDependencyProvider(s *System, postponed []PostponedAtom, topLevelType sema.TypeId) *DependencyProvider {
	p := &DependencyProvider{outerTypeVariables: s.outerTypeVariables(), pclaEnhancementsIn21: s.Components.Features.PCLAEnhancementsIn21}
	p.computeConstraintEdges(s)
	p.computePostponeArgumentsEdges(s, postponed)
	p.computeRelatedToAllOutputTypes(s, postponed)
	if topLevelType != 0 {
		s.forAllMyTypeVariables(topLevelType, func(v sema.TypeVarId) {
			p.relatedToTopLevelType = p.addAllRelatedNodes(p.relatedToTopLevelType, v, true)
		})
	}
	for _, a := range postponed {
		if a.Analyzed() || !isExpectedTypeAsStaticReceiver(a) {
			continue
		}
		if et := a.ExpectedType(); et != 0 {
			if v, ok := s.myTypeVariable(s.Ctx().TypeConstructor(et)); ok {
				p.relatedToAtomsWithExpectedTypeAsStaticRcvr = p.addAllRelatedNodes(p.relatedToAtomsWithExpectedTypeAsStaticRcvr, v, true)
			}
		}
	}
	if p.outerTypeVariables != nil {
		p.relatedToOuterTypeVariables = []sema.TypeVarId{}
		for v := range p.outerTypeVariables {
			p.relatedToOuterTypeVariables = p.addAllRelatedNodes(p.relatedToOuterTypeVariables, v, true)
		}
	}
	return p
}

func has(s varSet, v sema.TypeVarId) bool { _, ok := s[v]; return ok }

func (p *DependencyProvider) IsVariableRelatedToTopLevelType(v sema.TypeVarId) bool {
	return slices.Contains(p.relatedToTopLevelType, v)
}

func (p *DependencyProvider) IsRelatedToAtomWithExpectedTypeAsStaticReceiver(v sema.TypeVarId) bool {
	return slices.Contains(p.relatedToAtomsWithExpectedTypeAsStaticRcvr, v)
}

func (p *DependencyProvider) IsRelatedToOuterTypeVariable(v sema.TypeVarId) bool {
	if p.pclaEnhancementsIn21 {
		return slices.Contains(p.relatedToOuterTypeVariables, v)
	}
	// To be removed together with LV 2.0.
	if p.outerTypeVariables == nil {
		return false
	}
	for _, it := range p.deep.of(v) {
		if has(p.outerTypeVariables, it) {
			return true
		}
	}
	return false
}

func (p *DependencyProvider) IsVariableRelatedToAnyOutputType(v sema.TypeVarId) bool {
	return slices.Contains(p.relatedToAllOutputTypes, v)
}

// DeeplyDependentVariables (nil: none).
func (p *DependencyProvider) DeeplyDependentVariables(v sema.TypeVarId) []sema.TypeVarId {
	return p.deep.of(v)
}

// ShallowlyDependentVariables (nil: none).
func (p *DependencyProvider) ShallowlyDependentVariables(v sema.TypeVarId) []sema.TypeVarId {
	return p.shallow.of(v)
}

func (p *DependencyProvider) AreVariablesDependentShallowly(a, b sema.TypeVarId) bool {
	if a == b {
		return true
	}
	deps, ok := p.shallow.get(a)
	if !ok {
		return false
	}
	if slices.Contains(deps, b) {
		return true
	}
	for _, d := range p.shallow.targets {
		if slices.Contains(d, a) && slices.Contains(d, b) {
			return true
		}
	}
	return false
}

// edges are the edges of a dependency graph: insertion ordered, distinct targets by source
// (slices: the graphs of a call are small).
type edges struct {
	sources []sema.TypeVarId
	targets [][]sema.TypeVarId
}

func (e *edges) get(from sema.TypeVarId) ([]sema.TypeVarId, bool) {
	for i, s := range e.sources {
		if s == from {
			return e.targets[i], true
		}
	}
	return nil, false
}

func (e *edges) of(from sema.TypeVarId) []sema.TypeVarId {
	t, _ := e.get(from)
	return t
}

func (e *edges) add(from, to sema.TypeVarId) {
	for i, s := range e.sources {
		if s == from {
			if !slices.Contains(e.targets[i], to) {
				e.targets[i] = append(e.targets[i], to)
			}
			return
		}
	}
	e.sources = append(e.sources, from)
	e.targets = append(e.targets, []sema.TypeVarId{to})
}

func (p *DependencyProvider) computeConstraintEdges(s *System) {
	c := s.Ctx()
	for _, vwc := range s.storage.NotFixed.Values() {
		from := vwc.TypeVariable
		for _, constraint := range vwc.Constraints().Items {
			tc := c.NonClassTypeConstructor(constraint.Type)
			s.forAllMyTypeVariables(constraint.Type, func(it sema.TypeVarId) {
				p.deep.add(from, it)
				p.deep.add(it, from)
			})
			if to, ok := s.myTypeVariable(tc); ok {
				p.shallow.add(from, to)
				p.shallow.add(to, from)
			}
		}
	}
}

func (p *DependencyProvider) computePostponeArgumentsEdges(s *System, postponed []PostponedAtom) {
	for _, a := range postponed {
		if a.Analyzed() {
			continue
		}
		f, ok := a.(FunctionLikeAtom)
		if !ok || f.OutputType() == 0 {
			continue
		}
		var inOutput []sema.TypeVarId
		s.forAllMyTypeVariables(f.OutputType(), func(it sema.TypeVarId) {
			for _, x := range inOutput {
				if x == it {
					return
				}
			}
			inOutput = append(inOutput, it)
		})
		if len(inOutput) == 0 {
			continue
		}
		for _, in := range f.InputTypes() {
			s.forAllMyTypeVariables(in, func(from sema.TypeVarId) {
				for _, to := range inOutput {
					p.postponeArgumentsEdges.add(from, to)
				}
			})
		}
	}
}

func (p *DependencyProvider) computeRelatedToAllOutputTypes(s *System, postponed []PostponedAtom) {
	for _, a := range postponed {
		if a.Analyzed() {
			continue
		}
		f, ok := a.(FunctionLikeAtom)
		if !ok || f.OutputType() == 0 {
			continue
		}
		var found []sema.TypeVarId
		s.forAllMyTypeVariables(f.OutputType(), func(it sema.TypeVarId) { found = append(found, it) })
		for _, it := range found {
			p.relatedToAllOutputTypes = p.addAllRelatedNodes(p.relatedToAllOutputTypes, it, false)
		}
	}
}

// addAllRelatedNodes is addAllRelatedNodes(to, node, includePostponedEdges) (iterative; only
// the resulting set matters).
func (p *DependencyProvider) addAllRelatedNodes(to []sema.TypeVarId, node sema.TypeVarId, includePostponedEdges bool) []sema.TypeVarId {
	stack := []sema.TypeVarId{node}
	for len(stack) > 0 {
		n := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if slices.Contains(to, n) {
			continue
		}
		to = append(to, n)
		stack = append(stack, p.deep.of(n)...)
		if includePostponedEdges {
			stack = append(stack, p.postponeArgumentsEdges.of(n)...)
		}
	}
	return to
}

// myTypeVariable is isMyTypeVariable(typeConstructor): a not fixed type variable of the system.
func (s *System) myTypeVariable(tc ts.TypeConstructor) (sema.TypeVarId, bool) {
	v, ok := asTypeVariable(tc)
	return v, ok && s.storage.NotFixed.Has(v)
}

// forAllMyTypeVariables is KotlinTypeMarker.forAllMyTypeVariables(action).
func (s *System) forAllMyTypeVariables(t sema.TypeId, action func(sema.TypeVarId)) {
	c := s.Ctx()
	c.Contains(t, func(it sema.TypeId) bool {
		if v, ok := s.myTypeVariable(c.NonClassTypeConstructor(it)); ok {
			action(v)
		}
		return false
	})
}
