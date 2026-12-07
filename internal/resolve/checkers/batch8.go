package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/{jvm_names,cyclic_type_bounds} and
// expression/reflection_api (kotlinc 2.4.21 FirJvm*NameCheckers, FirCyclicTypeBoundsChecker,
// FirReflectionApiCallChecker).

import (
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
	"github.com/agatan/kestrel/internal/syntax/ast"
)

func checkJvmName(name string, source sema.Source, r *Reporter) {
	if !source.IsReal() || source.Src.IsNone() {
		return
	}
	pick := func(chars string) string {
		var b strings.Builder
		for _, c := range chars {
			if strings.ContainsRune(name, c) {
				b.WriteRune(c)
			}
		}
		return b.String()
	}
	if illegal := pick(`.;[]/<>:\`); illegal != "" {
		r.Report(source, "INVALID_CHARACTERS", "contains illegal characters: "+illegal)
	} else if dangerous := pick(`?*"|%`); dangerous != "" {
		r.Report(source, "DANGEROUS_CHARACTERS", dangerous)
	}
}

// jvmNamesDeclarationChecker is FirJvmNameDeclarationChecker (the name characters).
func jvmNamesDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	switch k := d.Decl.Kind.(type) {
	case *hir.ClassDecl:
		if k.IsAnonymousObject {
			return
		}
	case *hir.FunctionDecl, *hir.PropertyDecl, *hir.TypeParameterDecl, *hir.EnumEntryDecl, *hir.TypeAliasDecl, *hir.ValueParameterDecl:
	default:
		return
	}
	if d.Decl.Name.IsSpecial() {
		src := d.Decl.Source.Src
		if src.IsNone() || ctx.Tree == nil {
			return
		}
		found := false
		for c, ok := ctx.Tree.FirstChild(syntax.NodeID(src)); ok && !found; c, ok = ctx.Tree.NextSibling(c) {
			found = ctx.Tree.Kind(c) == syntax.IDENTIFIER && sema.Identifier(ctx.Tree.Str(c)) == d.Decl.Name
		}
		if !found {
			return
		}
	}
	checkJvmName(d.Decl.Name.String(), d.Decl.Source, r)
}

// jvmNamesFileChecker is FirJvmNameFileChecker (package name segments).
func jvmNamesFileChecker(ctx *Context, r *Reporter) {
	t := ctx.Tree
	if t == nil {
		return
	}
	f, ok := ast.RootFile(t)
	if !ok {
		return
	}
	directive, ok := f.PackageDirective(t)
	if !ok {
		return
	}
	for _, n := range directive.PackageNames(t) {
		checkJvmName(sema.Identifier(n.ReferencedName(t)).String(), ctx.File.PackageSource, r)
	}
}

// functionalTypeParameterChecker is FirJvmFunctionalTypeParameterNameChecker.
func functionalTypeParameterChecker(_ *Context, t *TypeRefNode, r *Reporter) {
	if f, ok := t.TypeRef.Kind.(*hir.FunctionTypeRef); ok {
		for _, p := range f.Parameters {
			if p.Name != 0 {
				checkJvmName(p.Name.String(), p.Source, r)
			}
		}
	}
}

var reflectionFactoryImplId = sema.ParseClassId("kotlin/reflect/jvm/internal/ReflectionFactoryImpl")

// reflectionApiCallChecker is FirReflectionApiCallChecker.
func reflectionApiCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	callee, resolved, _, ok := calleeAndResolvedOf(e.Expr.Kind)
	if !ok {
		return
	}
	if _, isComponent := e.Expr.Kind.(*hir.ComponentCall); isComponent {
		return
	}
	var name string
	var source sema.Source
	switch callee.Kind {
	case hir.RefResolvedNamed:
		if callee.ResolvedSymbol.Kind != hir.SymCallable {
			return
		}
		name, source = callee.ResolvedSymbol.Callable.Name().String(), callee.Source
	case hir.RefResolvedError:
		if callee.ResolvedError == nil || callee.ResolvedError.Symbol.Kind != hir.SymCallable || callee.ResolvedError.Symbol.Callable == 0 {
			return
		}
		name, source = callee.ResolvedError.Symbol.Callable.Name().String(), callee.ResolvedError.Source
	default:
		return
	}
	if resolved == nil || resolved.DispatchReceiver == 0 {
		return
	}
	receiverType := e.Arena.Expr(resolved.DispatchReceiver).Ty
	if receiverType == 0 {
		return
	}
	if _, ok := ctx.classLike(reflectionFactoryImplId); ok {
		return
	}
	if pkg := ctx.File.Package.String(); pkg == "kotlin.reflect" || strings.HasPrefix(pkg, "kotlin.reflect.") {
		return
	}
	if source.Src.IsNone() {
		source = e.Expr.Source
	}
	forEachClassId(receiverType, func(t sema.TypeId) sema.TypeId { return fullyExpanded(ctx, t) }, func(c sema.ClassId) {
		if c.Package().String() == "kotlin.reflect" && !isAllowedReflectionApi(name, c) {
			r.Report(source, "NO_REFLECTION_IN_CLASS_PATH")
		}
	})
}

func forEachClassId(t sema.TypeId, expand func(sema.TypeId) sema.TypeId, f func(sema.ClassId)) {
	switch t.Kind() {
	case sema.KFlexible, sema.KDefinitelyNotNull:
		forEachClassId(t.Value().Lower, expand, f)
	case sema.KIntersection:
		for _, x := range t.Data().Types() {
			forEachClassId(x, expand, f)
		}
	case sema.KCaptured:
		for _, x := range t.Value().Constructor.Supertypes() {
			forEachClassId(x, expand, f)
		}
	case sema.KTypeVariable, sema.KStub, sema.KIntegerLiteral:
	case sema.KTypeParameter:
		bounds, _ := t.Value().Param.Data().Bounds.Get()
		for _, b := range bounds {
			forEachClassId(b, expand, f)
		}
	default:
		if x := expand(t); x.Kind() == sema.KClass {
			f(x.ClassId())
		}
	}
}

func isAllowedReflectionApi(name string, class sema.ClassId) bool {
	className := class.Relative().String()
	switch name {
	case "equals", "hashCode", "toString", "invoke", "name":
		return true
	}
	if className == "KClass" && (name == "simpleName" || name == "isInstance" || name == "qualifiedName") {
		return true
	}
	if name == "get" || name == "set" {
		switch className {
		case "KProperty0", "KProperty1", "KProperty2", "KMutableProperty0", "KMutableProperty1", "KMutableProperty2":
			return true
		}
	}
	switch className {
	case "KType", "KTypeParameter", "KTypeProjection", "KTypeProjection.Companion", "KVariance":
		return true
	}
	return false
}

func typeParameterOf(t sema.TypeId) (sema.TypeParamId, bool) {
	t = t.LowerBoundIfFlexible()
	switch t.Kind() {
	case sema.KTypeParameter:
		return t.Value().Param, true
	case sema.KDefinitelyNotNull:
		return typeParameterOf(t.Value().Lower)
	}
	return 0, false
}

func declTypeParameters(d *hir.Decl) []sema.DeclId {
	switch k := d.Kind.(type) {
	case *hir.ClassDecl:
		return k.TypeParameters
	case *hir.FunctionDecl:
		return k.TypeParameters
	case *hir.PropertyDecl:
		return k.TypeParameters
	}
	return nil
}

// cyclicTypeBoundsChecker is FirCyclicTypeBoundsChecker.
func cyclicTypeBoundsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	isClass := false
	switch k := d.Decl.Kind.(type) {
	case *hir.ClassDecl:
		if k.IsAnonymousObject {
			return
		}
		isClass = true
	case *hir.FunctionDecl, *hir.PropertyDecl:
	default:
		return
	}
	typeParameters := declTypeParameters(d.Decl)
	if len(typeParameters) == 0 {
		return
	}
	symbolOf := func(a Arena, p sema.DeclId) (sema.TypeParamId, bool) {
		s := ctx.SymbolOf(a, p)
		return s.Param, s.Kind == resolver.DeclTypeParameter
	}
	recorded := ctx.R.CyclicTypeParameterBounds(ctx.Session, ctx.FileIdx)
	originalBounds := func(p sema.TypeParamId) []sema.TypeId {
		if b, ok := recorded[p]; ok {
			return b
		}
		if phase := ctx.Bodies.Phase(); phase != nil {
			if b, ok := phase.LocalCyclicTypeParameterBounds(p); ok {
				return b
			}
		}
		b, _ := p.Data().Bounds.Get()
		return b
	}
	var processed, path []sema.TypeParamId
	var cycles [][]sema.TypeParamId
	var find func(p sema.TypeParamId)
	find = func(p sema.TypeParamId) {
		if !slices.Contains(processed, p) {
			processed = append(processed, p)
			path = append(path, p)
			var next []sema.TypeParamId
			for _, b := range originalBounds(p) {
				if n, ok := typeParameterOf(b); ok && !slices.Contains(next, n) {
					next = append(next, n)
				}
			}
			for _, n := range next {
				find(n)
			}
			path = path[:len(path)-1]
		} else if len(path) > 0 {
			start := slices.Index(path, p)
			if start < 0 {
				start = len(path)
			}
			cycles = append(cycles, slices.Clone(path[start:]))
		}
	}
	for _, p := range typeParameters {
		if t, ok := symbolOf(d.Arena, p); ok {
			find(t)
		}
	}
	declarationOf := func(t sema.TypeParamId) (Arena, sema.DeclId, bool) {
		for _, p := range typeParameters {
			if s, ok := symbolOf(d.Arena, p); ok && s == t {
				return d.Arena, p, true
			}
		}
		for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
			c := ctx.ContainingDeclarations[i]
			for _, p := range declTypeParameters(c.Decl) {
				if s, ok := symbolOf(c.Arena, p); ok && s == t {
					return c.Arena, p, true
				}
			}
		}
		return Arena{}, 0, false
	}
	for _, cycle := range cycles {
		parts := make([]string, len(cycle))
		for i, t := range cycle {
			parts[i] = resolver.RenderSym(ctx.R, ctx.Session, resolver.TypeParameterSym(t))
		}
		rendered := strings.Join(parts, ", ")
		for _, t := range cycle {
			a, p, ok := declarationOf(t)
			if !ok {
				continue
			}
			decl := a.Decl(p)
			if !isClass {
				r.Report(decl.Source, "CYCLIC_GENERIC_UPPER_BOUND", rendered)
				continue
			}
			tp, ok := decl.Kind.(*hir.TypeParameterDecl)
			if !ok {
				continue
			}
			bounds := originalBounds(t)
			if len(bounds) != len(tp.Bounds) {
				continue
			}
			for i, b := range bounds {
				if n, ok := typeParameterOf(b); ok && slices.Contains(cycle, n) {
					r.Report(a.TypeRef(tp.Bounds[i]).Source, "CYCLIC_GENERIC_UPPER_BOUND", rendered)
				}
			}
		}
	}
}
