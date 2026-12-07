package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/class_variance (kotlinc 2.4.21
// FirClassVarianceChecker).

import (
	"fmt"
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type varianceChecker struct {
	ctx   *Context
	arena Arena
	r     *Reporter
}

// classVarianceChecker is FirClassVarianceChecker.
func classVarianceChecker(ctx *Context, d *DeclNode, r *Reporter) {
	class, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	symbol, ok := d.Class()
	if !ok {
		return
	}
	c := &varianceChecker{ctx, d.Arena, r}
	c.checkTypeParameters(class.TypeParameters, sema.Out)
	if supers, ok := symbol.Data().Supertypes.Get(); ok && len(supers) == len(class.SuperTypes) {
		for i, ref := range class.SuperTypes {
			c.checkTypeRef(ref, supers[i], sema.Out, nil)
		}
	}
	for _, m := range class.Declarations {
		member := d.Arena.Decl(m)
		s := ctx.SymbolOf(d.Arena, m)
		switch s.Kind {
		case resolver.DeclCallable:
			if st, ok := s.Callable.Data().Status.Get(); ok && st.Visibility == sema.Private {
				continue
			}
			switch k := member.Kind.(type) {
			case *hir.FunctionDecl:
				c.checkTypeParameters(k.TypeParameters, sema.In)
				c.checkCallable(m, s.Callable)
			case *hir.PropertyDecl:
				c.checkTypeParameters(k.TypeParameters, sema.In)
				c.checkCallable(m, s.Callable)
			}
		case resolver.DeclClass:
			if st, ok := s.Class.Data().Status.Get(); ok && st.Visibility == sema.Private {
				continue
			}
			if k, ok := member.Kind.(*hir.TypeAliasDecl); ok && s.Class.Data().Like.Tag == sema.LikeTypeAlias {
				c.checkTypeParameters(k.TypeParameters, sema.In)
			}
		}
	}
}

// effectiveProjectionKind is EnrichedProjectionKind.getEffectiveProjectionKind (false: STAR).
func effectiveProjectionKind(parameter, argument sema.Variance) (sema.Variance, bool) {
	a, b := parameter, argument
	if argument == sema.Invariant {
		a, b = argument, parameter
	}
	if (a == sema.In && b == sema.Out) || (a == sema.Out && b == sema.In) {
		return 0, false
	}
	return b, true
}

func oppositeVariance(v sema.Variance) sema.Variance {
	switch v {
	case sema.In:
		return sema.Out
	case sema.Out:
		return sema.In
	}
	return sema.Invariant
}

// allowsPosition is Variance.allowsPosition.
func allowsPosition(declared, position sema.Variance) bool {
	switch position {
	case sema.In:
		return declared != sema.Out
	case sema.Out:
		return declared != sema.In
	}
	return declared == sema.Invariant
}

func renderPositionVariance(v sema.Variance) string {
	switch v {
	case sema.In:
		return "in"
	case sema.Out:
		return "out"
	}
	return "invariant"
}

func (c *varianceChecker) checkTypeParameters(params []sema.DeclId, v sema.Variance) {
	for _, tp := range params {
		decl, ok := c.arena.Decl(tp).Kind.(*hir.TypeParameterDecl)
		if !ok {
			continue
		}
		s := c.ctx.SymbolOf(c.arena, tp)
		if s.Kind != resolver.DeclTypeParameter {
			continue
		}
		bounds, ok := s.Param.Data().Bounds.Get()
		if !ok || len(bounds) != len(decl.Bounds) {
			continue
		}
		for i, ref := range decl.Bounds {
			c.checkTypeRef(ref, bounds[i], v, nil)
		}
	}
}

func (c *varianceChecker) checkCallable(member sema.DeclId, callable sema.CallableSymbol) {
	decl := c.arena.Decl(member)
	sig, ok := callable.Data().Signature.Get()
	if !ok || sig == nil {
		return
	}
	var contextParameters, valueParameters []sema.DeclId
	var receiver *hir.ReceiverParameter
	var returnTypeRef sema.TypeRefId
	switch k := decl.Kind.(type) {
	case *hir.FunctionDecl:
		contextParameters, valueParameters, receiver, returnTypeRef = k.ContextParameters, k.ValueParameters, k.Receiver, k.ReturnType
	case *hir.PropertyDecl:
		contextParameters, receiver, returnTypeRef = k.ContextParameters, k.Receiver, k.ReturnType
	default:
		return
	}
	parameterTypeRef := func(p sema.DeclId) sema.TypeRefId {
		if v, ok := c.arena.Decl(p).Kind.(*hir.ValueParameterDecl); ok {
			return v.TypeRef
		}
		return 0
	}
	if decl.Source.IsReal() {
		if len(contextParameters) == len(sig.ContextParameters) {
			for i, p := range contextParameters {
				c.checkTypeRef(parameterTypeRef(p), sig.ContextParameters[i].Type, sema.In, nil)
			}
		}
		if callable.Kind() == sema.CallableFunction && len(valueParameters) == len(sig.ValueParameters) {
			for i, p := range valueParameters {
				c.checkTypeRef(parameterTypeRef(p), sig.ValueParameters[i].Type, sema.In, nil)
			}
		}
	}
	isVarOrLateinit := false
	if callable.Kind() == sema.CallableProperty {
		if st, ok := callable.Data().Status.Get(); ok {
			isVarOrLateinit = st.Has(sema.StatusIsVar) || st.Has(sema.StatusLateinit)
		}
	}
	returnVariance := sema.Out
	if isVarOrLateinit {
		returnVariance = sema.Invariant
	}
	if rt, ok := callable.Data().ReturnType.Get(); ok {
		ref := c.arena.TypeRef(returnTypeRef)
		var source *hir.Source
		if _, implicit := ref.Kind.(*hir.ImplicitTypeRef); implicit || (!ref.Source.IsReal() && decl.Source.IsReal()) {
			s := decl.Source
			source = &s
		}
		c.checkTypeRef(returnTypeRef, rt, returnVariance, source)
	}
	if receiver != nil && sig.Receiver != 0 {
		c.checkTypeRef(receiver.TypeRef, sig.Receiver, sema.In, nil)
	}
}

// checkTypeRef is checkVarianceConflict(typeRef, variance, source); typeRef 0: none.
func (c *varianceChecker) checkTypeRef(typeRef sema.TypeRefId, ty sema.TypeId, v sema.Variance, source *hir.Source) {
	expanded := fullyExpanded(c.ctx, ty)
	if source == nil && typeRef != 0 {
		s := c.arena.TypeRef(typeRef).Source
		source = &s
	}
	c.check(expanded, v, typeRef, expanded, source, false)
}

// argumentTypeRefs is extractArgumentsTypeRefAndSource (0 for `*`).
func (c *varianceChecker) argumentTypeRefs(typeRef sema.TypeRefId) ([]sema.TypeRefId, bool) {
	if typeRef == 0 {
		return nil, false
	}
	var out []sema.TypeRefId
	switch k := c.arena.TypeRef(typeRef).Kind.(type) {
	case *hir.UserTypeRef:
		for i := len(k.Qualifier) - 1; i >= 0; i-- {
			for _, a := range k.Qualifier[i].TypeArguments {
				if a.Kind == hir.ProjStar || a.Kind == hir.ProjPlaceholder {
					out = append(out, 0)
				} else {
					out = append(out, a.TypeRef)
				}
			}
		}
	case *hir.FunctionTypeRef:
		out = append(out, k.ContextParameters...)
		if k.Receiver != 0 {
			out = append(out, k.Receiver)
		}
		for _, p := range k.Parameters {
			out = append(out, p.TypeRef)
		}
		out = append(out, k.ReturnType)
	default:
		return nil, false
	}
	return out, true
}

func (c *varianceChecker) check(ty sema.TypeId, v sema.Variance, typeRef sema.TypeRefId, containing sema.TypeId, source *hir.Source, inAbbreviation bool) {
	reportDnnAndFlexible := c.ctx.Language().Supports(ts.ReportTypeVarianceConflictsInDnnAndFlexible)
	d := ty.Value()
	switch d.Kind {
	case sema.KTypeParameter:
		c.checkTypeParameter(d.Param, ty, v, containing, source, inAbbreviation)
	case sema.KClass:
		expanded := fullyExpanded(c.ctx, ty)
		id := expanded.ClassId()
		if id == 0 {
			return
		}
		class, ok := c.ctx.classLike(id)
		if !ok || class.Data().Like.Tag == sema.LikeTypeAlias {
			return
		}
		params := class.Data().TypeParameters
		refs, hasRefs := c.argumentTypeRefs(typeRef)
		isTypealiasExpansion := false
		if a := ty.Attrs(); a != nil && a.Abbreviation != 0 {
			isTypealiasExpansion = true
		}
		for i, a := range expanded.TypeArguments() {
			if i >= len(params) {
				continue
			}
			var av sema.Variance
			switch a.Kind {
			case sema.ProjIn:
				av = sema.In
			case sema.ProjOut:
				av = sema.Out
			case sema.ProjInvariant, sema.ProjConflicting:
				av = sema.Invariant
			default:
				continue
			}
			effective, ok := effectiveProjectionKind(params[i].Data().Variance, av)
			if !ok {
				continue
			}
			nv := sema.Invariant
			switch effective {
			case sema.Out:
				nv = v
			case sema.In:
				nv = oppositeVariance(v)
			}
			var sub sema.TypeRefId
			if hasRefs && i < len(refs) {
				sub = refs[i]
			}
			subSource := source
			if sub != 0 {
				s := c.arena.TypeRef(sub).Source
				subSource = &s
			}
			c.check(a.Type, nv, sub, containing, subSource, isTypealiasExpansion)
		}
	case sema.KDefinitelyNotNull, sema.KFlexible, sema.KDynamic:
		if reportDnnAndFlexible {
			c.check(d.Lower, v, typeRef, containing, source, inAbbreviation)
		}
	case sema.KIntersection:
		for _, x := range d.Types() {
			c.check(x, v, typeRef, containing, source, inAbbreviation)
		}
	case sema.KError:
	default:
		panic(fmt.Sprintf("checkers: unexpected type %v in checkVarianceConflict", ty))
	}
}

func (c *varianceChecker) checkTypeParameter(param sema.TypeParamId, ty sema.TypeId, v sema.Variance, containing sema.TypeId, source *hir.Source, inAbbreviation bool) {
	if source == nil {
		return
	}
	declared := param.Data().Variance
	if allowsPosition(declared, v) {
		return
	}
	if a := fullyExpanded(c.ctx, ty).Attrs(); a != nil && a.Flags&sema.AttrUnsafeVariance != 0 {
		return
	}
	factory := "TYPE_VARIANCE_CONFLICT_ERROR"
	if inAbbreviation {
		factory = "TYPE_VARIANCE_CONFLICT_IN_EXPANDED_TYPE"
	}
	c.r.Report(*source, factory, resolver.RenderSym(c.ctx.R, c.ctx.Session, resolver.TypeParameterSym(param)),
		renderPositionVariance(declared), renderPositionVariance(v), renderType(containing))
}

// ---- crates/kestrel_resolve/src/checkers/declaration/type_parameter_graphs (kotlinc 2.4.21
// FirFiniteBoundRestrictionChecker, FirNonExpansiveInheritanceRestrictionChecker).

// constituentTypes is forEachType into a set.
func constituentTypes(t sema.TypeId, out *[]sema.TypeId) {
	d := t.Value()
	switch d.Kind {
	case sema.KFlexible:
		constituentTypes(d.Lower, out)
		constituentTypes(d.Upper, out)
	case sema.KDefinitelyNotNull:
		constituentTypes(d.Lower, out)
	case sema.KIntersection:
		for _, x := range d.Types() {
			constituentTypes(x, out)
		}
	case sema.KClass:
		for _, a := range t.TypeArguments() {
			if x, ok := a.TypeOrNone(); ok {
				constituentTypes(x, out)
			}
		}
	}
	if !slices.Contains(*out, t) {
		*out = append(*out, t)
	}
}

type typeParamRef struct {
	param  sema.TypeParamId
	source *hir.Source
}

// typeParameterRefs are the type parameters of the class with their sources (nil for outer ones).
func typeParameterRefs(ctx *Context, d *DeclNode, class sema.ClassSymbol) []typeParamRef {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok {
		return nil
	}
	var refs []typeParamRef
	for _, id := range k.TypeParameters {
		if s := ctx.SymbolOf(d.Arena, id); s.Kind == resolver.DeclTypeParameter {
			src := d.Arena.Decl(id).Source
			refs = append(refs, typeParamRef{s.Param, &src})
		}
	}
	for _, p := range class.Data().TypeParameters {
		if !slices.ContainsFunc(refs, func(r typeParamRef) bool { return r.param == p }) {
			refs = append(refs, typeParamRef{p, nil})
		}
	}
	return refs
}

func javaContainer(p sema.TypeParamId) (sema.ClassSymbol, bool) {
	o, ok := p.Data().Owner.Get()
	if !ok || (o.Kind != sema.OwnerClass && o.Kind != sema.OwnerTypeAlias) || !o.Class.Data().Origin.IsJava() {
		return 0, false
	}
	return o.Class, true
}

type typeEdges struct {
	keys  []sema.TypeId
	edges [][]sema.TypeId
}

func (g *typeEdges) entry(t sema.TypeId) int {
	if i := slices.Index(g.keys, t); i >= 0 {
		return i
	}
	g.keys = append(g.keys, t)
	g.edges = append(g.edges, nil)
	return len(g.keys) - 1
}

// finiteBoundRestrictionChecker is FirFiniteBoundRestrictionChecker.
func finiteBoundRestrictionChecker(ctx *Context, d *DeclNode, r *Reporter) {
	class, ok := d.Class()
	if !ok || len(class.Data().TypeParameters) == 0 {
		return
	}
	g := &typeEdges{}
	var visited []sema.ClassSymbol
	var visit func(cone sema.TypeId)
	visit = func(cone sema.TypeId) {
		var constituents []sema.TypeId
		for _, b := range collectTypeUpperBounds(ctx, cone) {
			constituentTypes(b, &constituents)
		}
		for _, t := range constituents {
			id := t.ClassId()
			if id == 0 {
				continue
			}
			symbol, ok := ctx.classLike(id)
			if !ok {
				continue
			}
			params := symbol.Data().TypeParameters
			if !slices.Contains(visited, symbol) {
				visited = append(visited, symbol)
				for _, p := range params {
					visit(sema.TypeParameterType(p, false))
				}
			}
			args := t.TypeArguments()
			if len(params) != len(args) {
				continue
			}
			for i, p := range params {
				if args[i].Kind == sema.ProjInvariant {
					continue
				}
				pt := sema.TypeParameterType(p, false)
				from := g.entry(cone)
				if !slices.Contains(g.edges[from], pt) {
					g.edges[from] = append(g.edges[from], pt)
				}
				g.entry(pt)
			}
		}
	}
	refs := typeParameterRefs(ctx, d, class)
	for _, ref := range refs {
		visit(sema.TypeParameterType(ref.param, false))
	}
	inCycle := func(start sema.TypeId) bool {
		seen := []sema.TypeId{start}
		stack := []sema.TypeId{start}
		for len(stack) > 0 {
			current := stack[len(stack)-1]
			stack = stack[:len(stack)-1]
			i := slices.Index(g.keys, current)
			if i < 0 {
				continue
			}
			for _, n := range g.edges[i] {
				if n == start {
					return true
				}
				if !slices.Contains(seen, n) {
					seen = append(seen, n)
					stack = append(stack, n)
				}
			}
		}
		return false
	}
	var problems []sema.TypeId
	for _, k := range g.keys {
		if inCycle(k) {
			problems = append(problems, k)
		}
	}
	if len(problems) == 0 {
		return
	}
	for _, ref := range refs {
		if slices.Contains(problems, sema.TypeParameterType(ref.param, false)) {
			if ref.source != nil {
				r.Report(*ref.source, "FINITE_BOUNDS_VIOLATION")
			}
			return
		}
	}
	problems = slices.Compact(problems)
	var names []string
	for _, t := range problems {
		if t.Kind() != sema.KTypeParameter {
			continue
		}
		c, ok := javaContainer(t.Value().Param)
		if !ok {
			return
		}
		names = append(names, c.ClassId().ShortName().String())
	}
	r.Report(d.Decl.Source, "FINITE_BOUNDS_VIOLATION_IN_JAVA", strings.Join(names, ", "))
}

type paramNode struct {
	class sema.ClassSymbol
	param sema.TypeParamId
}

type expansionGraph struct {
	keys      []paramNode
	edges     [][]paramNode
	expansive [][2]paramNode
}

func (g *expansionGraph) add(from, to paramNode, expansive bool) {
	if i := slices.Index(g.keys, from); i >= 0 {
		if !slices.Contains(g.edges[i], to) {
			g.edges[i] = append(g.edges[i], to)
		}
	} else {
		g.keys = append(g.keys, from)
		g.edges = append(g.edges, []paramNode{to})
	}
	e := [2]paramNode{from, to}
	if expansive && !slices.Contains(g.expansive, e) {
		g.expansive = append(g.expansive, e)
	}
}

// inCycle is isEdgeInCycle: from is reachable from to.
func (g *expansionGraph) inCycle(e [2]paramNode) bool {
	seen := []paramNode{e[1]}
	stack := []paramNode{e[1]}
	for len(stack) > 0 {
		current := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if current == e[0] {
			return true
		}
		if i := slices.Index(g.keys, current); i >= 0 {
			for _, n := range g.edges[i] {
				if !slices.Contains(seen, n) {
					seen = append(seen, n)
					stack = append(stack, n)
				}
			}
		}
	}
	return false
}

// nonExpansiveInheritanceRestrictionChecker is FirNonExpansiveInheritanceRestrictionChecker.
func nonExpansiveInheritanceRestrictionChecker(ctx *Context, d *DeclNode, r *Reporter) {
	class, ok := d.Class()
	if !ok || len(class.Data().TypeParameters) == 0 || class.Data().Like.Tag != sema.LikeClass {
		return
	}
	g := &expansionGraph{}
	addEdges := func(params []sema.TypeParamId, constituents []sema.TypeId, symbol sema.ClassSymbol, to paramNode, expansive bool) {
		for _, p := range params {
			if slices.Contains(constituents, sema.TypeParameterType(p, false)) || slices.Contains(constituents, sema.TypeParameterType(p, true)) {
				g.add(paramNode{symbol, p}, to, expansive)
			}
		}
	}
	visited := []sema.ClassSymbol{class}
	c := ctx.Types()
	var visit func(symbol sema.ClassSymbol)
	visit = func(symbol sema.ClassSymbol) {
		params := symbol.Data().TypeParameters
		if len(params) == 0 {
			return
		}
		supers, ok := symbol.Data().Supertypes.Get()
		if !ok {
			return
		}
		var all []sema.TypeId
		for _, s := range supers {
			var cs []sema.TypeId
			constituentTypes(s, &cs)
			all = append(all, cs...)
		}
		for _, t := range all {
			target, ok := classSymbol(ctx, t)
			if !ok {
				continue
			}
			if !slices.Contains(visited, target) {
				visited = append(visited, target)
				visit(target)
			}
			tparams := target.Data().TypeParameters
			args := t.TypeArguments()
			if len(tparams) != len(args) {
				continue
			}
			var substitutor *ts.ConeSubstitutorByMap
			if slices.ContainsFunc(args, func(a sema.Projection) bool { return a.Kind != sema.ProjInvariant }) {
				var subst []ts.ParamSubstitution
				for i, p := range tparams {
					if x, ok := args[i].TypeOrNone(); ok {
						subst = append(subst, ts.ParamSubstitution{Param: p, Type: x})
					}
				}
				substitutor = ts.CreateSubstitutorByMap(subst, false)
			}
			for i, projection := range args {
				to := paramNode{target, tparams[i]}
				if projection.Kind == sema.ProjInvariant {
					argument := projection.Type
					var cs []sema.TypeId
					constituentTypes(argument, &cs)
					unwrapped := argument.LowerBoundIfFlexible()
					if unwrapped.Kind() == sema.KDefinitelyNotNull {
						unwrapped = unwrapped.Value().Lower
					}
					addEdges(params, cs, symbol, to, unwrapped.Kind() != sema.KTypeParameter)
					continue
				}
				var bounds []sema.TypeId
				if substitutor != nil {
					if declared, ok := tparams[i].Data().Bounds.Get(); ok {
						for _, b := range declared {
							if s, ok := substitutor.SubstituteOrNull(c, b); ok && !slices.Contains(bounds, s) {
								bounds = append(bounds, s)
							}
						}
					}
				}
				if x, ok := projection.TypeOrNone(); ok && !slices.Contains(bounds, x) {
					bounds = append(bounds, x)
				}
				var cs []sema.TypeId
				for _, b := range bounds {
					for _, closure := range collectTypeUpperBounds(ctx, b) {
						constituentTypes(closure, &cs)
					}
				}
				addEdges(params, cs, symbol, to, true)
			}
		}
	}
	visit(class)
	var problems []paramNode
	for _, e := range g.expansive {
		if !g.inCycle(e) {
			continue
		}
		for _, n := range e {
			if !slices.Contains(problems, n) {
				problems = append(problems, n)
			}
		}
	}
	if len(problems) == 0 {
		return
	}
	for _, ref := range typeParameterRefs(ctx, d, class) {
		if slices.Contains(problems, paramNode{class, ref.param}) {
			source := d.Decl.Source
			if ref.source != nil {
				source = *ref.source
			}
			r.Report(source, "EXPANSIVE_INHERITANCE")
			return
		}
	}
	if slices.ContainsFunc(problems, func(n paramNode) bool { return !n.class.Data().Origin.IsJava() }) {
		return
	}
	names := make([]string, len(problems))
	for i, n := range problems {
		names[i] = n.class.ClassId().ShortName().String()
	}
	r.Report(d.Decl.Source, "EXPANSIVE_INHERITANCE_IN_JAVA", strings.Join(names, ", "))
}
