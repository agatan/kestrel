package checkers

// Port of crates/kestrel_resolve/src/checkers/types/projection_relation and
// expression/instantiation (kotlinc 2.4.21 FirProjectionRelationChecker,
// FirClassInstantiationChecker / FirConstructorCallChecker / FirAbstractSuperCallChecker /
// FirSuperCallWithDefaultsChecker).

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type typeArgumentData struct {
	constructor sema.TypeId
	index       int
	projection  sema.Projection
	source      sema.Source
}

// aliasSubstitutor applies the substitutions of nested type alias expansions (innermost first).
type aliasSubstitutor struct{ maps []resolver.AliasSubstitution }

func (s aliasSubstitutor) then(first resolver.AliasSubstitution) aliasSubstitutor {
	return aliasSubstitutor{append([]resolver.AliasSubstitution{first}, s.maps...)}
}

func (s aliasSubstitutor) substituteOrSelf(c ts.Context, t sema.TypeId) sema.TypeId {
	for _, m := range s.maps {
		if x, ok := resolver.SubstituteAliasType(c, m, t); ok {
			t = x
		}
	}
	return t
}

func (s aliasSubstitutor) substituteArgument(c ts.Context, p sema.Projection) (sema.Projection, bool) {
	var current sema.Projection
	has := false
	for _, m := range s.maps {
		in := p
		if has {
			in = current
		}
		if x, ok := resolver.SubstituteAliasProjection(c, m, in); ok {
			current, has = x, true
		}
	}
	return current, has
}

// projectionRelationChecker is FirProjectionRelationChecker.
func projectionRelationChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	if !t.TypeRef.Source.IsReal() || t.Ty == 0 {
		return
	}
	var sources []sema.Source
	switch k := t.TypeRef.Kind.(type) {
	case *hir.UserTypeRef:
		for i := len(k.Qualifier) - 1; i >= 0; i-- {
			for _, a := range k.Qualifier[i].TypeArguments {
				sources = append(sources, a.Source)
			}
		}
	case *hir.FunctionTypeRef:
		refs := append([]sema.TypeRefId{}, k.ContextParameters...)
		if k.Receiver != 0 {
			refs = append(refs, k.Receiver)
		}
		for _, p := range k.Parameters {
			refs = append(refs, p.TypeRef)
		}
		refs = append(refs, k.ReturnType)
		for _, x := range refs {
			sources = append(sources, t.Arena.TypeRef(x).Source)
		}
	default:
		return
	}
	abbreviated := t.Ty
	if a := t.Ty.Attrs(); a != nil && a.Abbreviation != 0 {
		abbreviated = a.Abbreviation
	}
	checkProjectionRelation(ctx, sources, abbreviated, "", r)
}

func regularClassOf(ctx *Context, t sema.TypeId) (sema.ClassSymbol, bool) {
	l := t.LowerBoundIfFlexible()
	id := l.ClassId()
	if id == 0 {
		return 0, false
	}
	s, ok := ctx.R.ClassOfType(ctx.Session, l)
	if !ok || s.Data().Like.Tag != sema.LikeClass {
		return 0, false
	}
	return s, true
}

func checkProjectionRelation(ctx *Context, sources []sema.Source, abbreviated sema.TypeId, deprecationWarning string, r *Reporter) {
	problematic := collectProjectionsFromTypeRef(ctx, sources, abbreviated)
	expanded := fullyExpanded(ctx, abbreviated)
	for _, data := range problematic {
		class, ok := regularClassOf(ctx, data.constructor)
		if !ok {
			continue
		}
		params := class.Data().TypeParameters
		if data.index >= len(params) {
			continue
		}
		variance := params[data.index].Data().Variance
		kind := data.projection.Kind
		conflicting := kind == sema.ProjConflicting || (kind == sema.ProjIn && variance == sema.Out) || (kind == sema.ProjOut && variance == sema.In)
		redundant := (kind == sema.ProjIn && variance == sema.In) || (kind == sema.ProjOut && variance == sema.Out)
		var factory string
		switch {
		case conflicting && deprecationWarning != "":
			factory = deprecationWarning
		case conflicting && abbreviated != expanded:
			factory = "CONFLICTING_PROJECTION_IN_TYPEALIAS_EXPANSION"
		case conflicting:
			factory = "CONFLICTING_PROJECTION"
		case redundant:
			factory = "REDUNDANT_PROJECTION"
		default:
			continue
		}
		r.Report(data.source, factory, renderType(expanded))
	}
}

func typeAliasOf(ctx *Context, t sema.TypeId) (sema.ClassSymbol, bool) {
	if t.Kind() != sema.KClass {
		return 0, false
	}
	s, ok := ctx.classLike(t.ClassId())
	return s, ok && s.Data().Like.Tag == sema.LikeTypeAlias
}

func collectProjectionsFromTypeRef(ctx *Context, sources []sema.Source, abbreviated sema.TypeId) []typeArgumentData {
	args := abbreviated.TypeArguments()
	var shallow []typeArgumentData
	for i, p := range args {
		if i >= len(sources) {
			break
		}
		if p.Kind == sema.ProjIn || p.Kind == sema.ProjOut {
			shallow = append(shallow, typeArgumentData{abbreviated, i, p, sources[i]})
		}
	}
	alias, ok := typeAliasOf(ctx, abbreviated)
	if !ok {
		return shallow
	}
	sourceOf := func(p sema.Projection) (sema.Source, bool) {
		for i := len(shallow) - 1; i >= 0; i-- {
			if shallow[i].projection == p {
				return shallow[i].source, true
			}
		}
		return sema.Source{}, false
	}
	var result []typeArgumentData
	fromTypeAliasExpansion(ctx, ctx.Types(), alias, abbreviated, aliasSubstitutor{}, &result, func(i int) (sema.Source, bool) {
		if i >= len(args) {
			return sema.Source{}, false
		}
		return sourceOf(args[i])
	})
	return result
}

type paramSource struct {
	param  sema.TypeParamId
	source sema.Source
}

func fromTypeAliasExpansion(ctx *Context, c ts.Context, alias sema.ClassSymbol, ty sema.TypeId, previous aliasSubstitutor, result *[]typeArgumentData, sourceAt func(int) (sema.Source, bool)) {
	expansion, ok := ctx.R.AliasExpansion(alias)
	if !ok {
		return
	}
	params := alias.Data().TypeParameters
	args := ty.TypeArguments()
	n := min(len(params), len(args))
	var interesting resolver.AliasSubstitution
	var sources []paramSource
	for i := 0; i < n; i++ {
		if s, ok := sourceAt(i); ok {
			interesting.Params = append(interesting.Params, params[i])
			interesting.Args = append(interesting.Args, args[i])
			sources = append(sources, paramSource{params[i], s})
		}
	}
	if len(sources) == 0 {
		return
	}
	next := previous.then(interesting)
	rhs := expansion
	if a := expansion.Attrs(); a != nil && a.Abbreviation != 0 {
		rhs = a.Abbreviation
	}
	collectFromExpansion(ctx, c, rhs, next, sources, result)
}

func collectFromExpansion(ctx *Context, c ts.Context, ty sema.TypeId, previous aliasSubstitutor, sources []paramSource, result *[]typeArgumentData) {
	if ty.Kind() != sema.KClass && ty.Kind() != sema.KError {
		return
	}
	sourceOfParameter := func(p sema.Projection) (sema.Source, bool) {
		t, ok := p.TypeOrNone()
		if !ok || t.Kind() != sema.KTypeParameter {
			return sema.Source{}, false
		}
		for _, s := range sources {
			if s.param == t.Value().Param {
				return s.source, true
			}
		}
		return sema.Source{}, false
	}
	if alias, ok := typeAliasOf(ctx, ty); ok {
		args := ty.TypeArguments()
		fromTypeAliasExpansion(ctx, c, alias, ty, previous, result, func(i int) (sema.Source, bool) {
			if i >= len(args) {
				return sema.Source{}, false
			}
			return sourceOfParameter(args[i])
		})
		return
	}
	substituted := previous.substituteOrSelf(c, ty)
	for index, argument := range ty.TypeArguments() {
		unsubstituted, ok := argument.TypeOrNone()
		if !ok {
			continue
		}
		collectFromExpansion(ctx, c, unsubstituted, previous, sources, result)
		if unsubstituted.Kind() != sema.KTypeParameter {
			continue
		}
		sa, ok := previous.substituteArgument(c, argument)
		if !ok {
			continue
		}
		source, ok := sourceOfParameter(argument)
		if !ok {
			panic(fmt.Sprintf("checkers: no source of the type alias parameter %v", unsubstituted))
		}
		*result = append(*result, typeArgumentData{substituted, index, sa, source})
	}
}

// ------------------------------------------------------------------ instantiation

func calleeOfKind(kind hir.ExprKind) *hir.Reference {
	callee, _, _, ok := calleeAndResolvedOf(kind)
	if !ok {
		return nil
	}
	return callee
}

func calleeSourceOf(c *hir.Reference) sema.Source {
	switch c.Kind {
	case hir.RefResolvedNamed:
		return c.Source
	case hir.RefResolvedError:
		if c.ResolvedError != nil {
			return c.ResolvedError.Source
		}
	}
	return sema.SourceNone
}

func resolvedConstructor(c *hir.Reference, discardErrorReference bool) sema.CallableSymbol {
	var s sema.CallableSymbol
	switch c.Kind {
	case hir.RefResolvedNamed:
		if c.ResolvedSymbol.Kind == hir.SymCallable {
			s = c.ResolvedSymbol.Callable
		}
	case hir.RefResolvedError:
		if !discardErrorReference && c.ResolvedError != nil && c.ResolvedError.Symbol.Kind == hir.SymCallable {
			s = c.ResolvedError.Symbol.Callable
		}
	}
	if s == 0 || s.Kind() != sema.CallableConstructor {
		return 0
	}
	return s
}

func constructedClass(ctx *Context, constructor sema.CallableSymbol) (sema.ClassSymbol, bool) {
	t, ok := constructor.Data().ReturnType.Get()
	if !ok {
		return 0, false
	}
	return classSymbol(ctx, t)
}

func explicitReceiverIsSuper(e *ExprNode) bool {
	rcv, ok := explicitReceiverOf(e.Expr.Kind)
	if !ok || rcv == 0 {
		return false
	}
	q, ok := e.Arena.Expr(rcv).Kind.(*hir.QualifiedAccess)
	return ok && q.Callee.Kind == hir.RefSuper
}

func isJavaOrigin(o sema.Origin) bool {
	return o.Kind == sema.OriginJava || o.Kind == sema.OriginJavaSource
}

// classInstantiationChecker is FirClassInstantiationChecker.
func classInstantiationChecker(ctx *Context, e *ExprNode, r *Reporter) {
	callee := calleeOfKind(e.Expr.Kind)
	if callee == nil {
		return
	}
	constructor := resolvedConstructor(callee, false)
	if constructor == 0 {
		return
	}
	class, ok := constructedClass(ctx, constructor)
	if !ok {
		return
	}
	modality := ctx.R.ClassStatus(class).Modality
	if k, ok := ctx.R.ClassKind(class); modality == sema.Abstract && ok && k == sema.KindClass {
		source := e.Expr.Source
		if _, isRef := e.Expr.Kind.(*hir.CallableReference); isRef {
			source = calleeSourceOf(callee)
		}
		r.Report(source, "CREATING_AN_INSTANCE_OF_ABSTRACT_CLASS")
	}
	// FirSealedClassConstructorCallChecker: a non-abstract sealed Java class may be instantiated.
	if modality == sema.Sealed && !isAllowedJavaNonAbstractSealedClass(ctx, class) && resolvedConstructor(callee, true) != 0 {
		r.Report(e.Expr.Source, "SEALED_CLASS_CONSTRUCTOR_CALL")
	}
}

// constructorCallChecker is FirConstructorCallChecker.
func constructorCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok {
		return
	}
	constructor := resolvedConstructor(&k.Callee, false)
	if constructor == 0 {
		return
	}
	returnType, ok := constructor.Data().ReturnType.Get()
	if !ok {
		return
	}
	o := constructor.Data().Origin
	isTypeAliasConstructor := o.Kind == sema.OriginSynthetic && o.Synthetic == sema.SynTypeAliasConstructor
	captures := ts.HasCapture(returnType)
	for _, a := range returnType.TypeArguments() {
		captures = captures || a.Kind != sema.ProjInvariant
	}
	if isTypeAliasConstructor && captures {
		r.ReportDeprecation(e.Expr.Source, "CONSTRUCTOR_OR_SUPERTYPE_ON_TYPEALIAS_WITH_TYPE_PROJECTION", ctx.Language())
	}
	class, hasClass := classSymbol(ctx, returnType)
	if hasClass {
		if kind, ok := ctx.R.ClassKind(class); ok && kind == sema.KindEnumClass {
			r.Report(e.Expr.Source, "ENUM_CLASS_CONSTRUCTOR_CALL")
		}
	}
	if k.Callee.Kind != hir.RefResolvedNamed {
		return
	}
	v := resolver.CallableVisibility(ctx.R, constructor)
	if v != sema.Protected && v != sema.ProtectedAndPackage {
		return
	}
	original := memberscope.UnwrapFakeOverrides(constructor)
	if isJavaOrigin(original.Data().Origin) && original.Data().Id.Package == ctx.File.Package {
		return
	}
	if !hasClass {
		return
	}
	for _, d := range ctx.ContainingDeclarations {
		if d.Symbol.Kind == resolver.DeclClass && d.Symbol.Class == class {
			return
		}
	}
	r.Report(calleeSourceOf(&k.Callee), "PROTECTED_CONSTRUCTOR_NOT_IN_SUPER_CALL", resolver.RenderCallableSymbol(ctx.R, ctx.Session, constructor))
}

// abstractSuperCallChecker is FirAbstractSuperCallChecker.
func abstractSuperCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if !explicitReceiverIsSuper(e) {
		return
	}
	callee := calleeOfKind(e.Expr.Kind)
	if callee == nil {
		return
	}
	symbol := resolvedCallable(*e)
	if symbol == 0 {
		return
	}
	isAbstract := func(s sema.CallableSymbol) bool { return resolver.CallableStatus(ctx.R, s).Modality == sema.Abstract }
	abstractCall := isAbstract(symbol)
	if !abstractCall {
		for _, i := range symbol.Data().Intersections {
			isInterface := false
			if dc := i.Data().DispatchClass; dc != 0 {
				if c, ok := ctx.classLike(dc); ok {
					k, ok := ctx.R.ClassKind(c)
					isInterface = ok && k == sema.KindInterface
				}
			}
			if !isInterface {
				abstractCall = isAbstract(i)
				break
			}
		}
	}
	if abstractCall {
		r.Report(calleeSourceOf(callee), "ABSTRACT_SUPER_CALL")
	}
}

// superCallWithDefaultsChecker is FirSuperCallWithDefaultsChecker.
func superCallWithDefaultsChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok || !explicitReceiverIsSuper(e) {
		return
	}
	function := resolvedCallable(*e)
	if function == 0 || function.Kind() != sema.CallableFunction {
		return
	}
	function = memberscope.UnwrapFakeOverrides(function)
	dc := function.Data().DispatchClass
	if dc == 0 {
		return
	}
	containing, ok := ctx.classLike(dc)
	if !ok || k.Resolved == nil || !k.Resolved.HasArgumentMapping {
		return
	}
	sig := SignatureOfCallable(function)
	if sig == nil || len(k.Resolved.ArgumentMapping) >= len(sig.ValueParameters) {
		return
	}
	hasDefaults := func(f sema.CallableSymbol) bool {
		if resolver.CallableStatus(ctx.R, f).Has(sema.StatusOverride) {
			return false
		}
		s := SignatureOfCallable(f)
		if s == nil {
			return false
		}
		for _, p := range s.ValueParameters {
			if p.HasDefault {
				return true
			}
		}
		return false
	}
	withDefaults := hasDefaults(function)
	if !withDefaults {
		phase := ctx.Bodies.Phase()
		if phase == nil {
			return
		}
		scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(containing)
		memberscope.Prewarm(scope, memberscope.OverriddenFunction, function.Name())
		withDefaults = memberscope.AnyOverriddenOf(scope, memberscope.OverriddenFunction, function, hasDefaults)
	}
	if withDefaults {
		r.Report(calleeSourceOf(&k.Callee), "SUPER_CALL_WITH_DEFAULT_PARAMETERS", function.Name().String())
	}
}
