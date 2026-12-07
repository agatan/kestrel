package checkers

// Ports of crates/kestrel_resolve/src/checkers/{expression/underscore, declaration/type_alias}
// (kotlinc 2.4.21 FirUnderscoreHelpers, FirUnderscoreChecker,
// FirReservedUnderscoreDeclarationChecker, FirAnyTypeAliasChecker).

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// isUnderscoreName is CharSequence.isUnderscore.
func isUnderscoreName(text string) bool {
	return text != "" && strings.Trim(text, "_") == ""
}

// rawIdentifier is getRawIdentifier() of a reference or name source.
func rawIdentifier(ctx *Context, source hir.Source) (string, bool) {
	if source.Src.IsNone() || ctx.Tree == nil {
		return "", false
	}
	tree := ctx.Tree
	node := syntax.NodeID(source.Src)
	for k := tree.Kind(node); k == syntax.DOT_QUALIFIED_EXPRESSION || k == syntax.SAFE_ACCESS_EXPRESSION; k = tree.Kind(node) {
		last, found := syntax.NodeID(0), false
		for c, ok := tree.FirstChild(node); ok; c, ok = tree.NextSibling(c) {
			if !tree.Kind(c).IsTrivia() {
				last, found = c, true
			}
		}
		if !found {
			return "", false
		}
		node = last
	}
	if tree.Kind(node) == syntax.CALL_EXPRESSION {
		first, ok := firstChildNode(tree, node, func(syntax.Kind) bool { return true })
		if !ok {
			return "", false
		}
		node = first
	}
	return tree.Str(node), true
}

// checkUnderscore is checkUnderscoreDiagnostics(source, isExpression).
func checkUnderscore(ctx *Context, source hir.Source, isExpression bool, r *Reporter) {
	if !(source.Kind == sema.SrcReal || source.IsDesugared(sema.DReferenceInAtomicQualifiedAccess)) {
		return
	}
	if raw, ok := rawIdentifier(ctx, source); ok && isUnderscoreName(raw) {
		factory := "UNDERSCORE_IS_RESERVED"
		if isExpression {
			factory = "UNDERSCORE_USAGE_WITHOUT_BACKTICKS"
		}
		r.ReportStrategy(source, factory, resolver.StrategyReferencedNameByQualified)
	}
}

// checkTypeRefForUnderscore is checkTypeRefForUnderscore; ty (0: none) is the resolved type.
func checkTypeRefForUnderscore(ctx *Context, a Arena, typeRef sema.TypeRefId, ty sema.TypeId, r *Reporter) {
	tr := a.TypeRef(typeRef)
	if tr.Ty != 0 {
		ty = tr.Ty
	}
	if ty == 0 || ty.IsError() {
		return
	}
	user, ok := tr.Kind.(*hir.UserTypeRef)
	if !ok {
		return
	}
	last := len(user.Qualifier) - 1
	for i := range user.Qualifier {
		part := &user.Qualifier[i]
		checkUnderscore(ctx, part.Source, true, r)
		written := ty
		if at := ty.Attrs(); at != nil && at.Abbreviation != 0 {
			written = at.Abbreviation
		}
		var resolved []sema.Projection
		if i == last && len(written.TypeArguments()) == len(part.TypeArguments) {
			resolved = written.TypeArguments()
		}
		for j, argument := range part.TypeArguments {
			switch argument.Kind {
			case hir.ProjInvariant, hir.ProjIn, hir.ProjOut:
				var t sema.TypeId
				if resolved != nil {
					t, _ = resolved[j].TypeOrNone()
				}
				checkTypeRefForUnderscore(ctx, a, argument.TypeRef, t, r)
			default:
				checkUnderscore(ctx, argument.Source, true, r)
			}
		}
	}
}

// underscoreChecker is FirUnderscoreChecker.
func underscoreChecker(ctx *Context, e *ExprNode, r *Reporter) {
	var callee *hir.Reference
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee = &k.Callee
	case *hir.CallableReference:
		callee = &k.Callee
	case *hir.Call:
		if k.IsImplicitInvoke {
			var receiverName sema.Name
			if k.ExplicitReceiver != 0 {
				rcv := e.at(k.ExplicitReceiver)
				if q, ok := rcv.Expr.Kind.(*hir.QualifiedAccess); ok && rcv.Expr.Source.IsDesugared(sema.DImplicitInvokeCall) {
					switch {
					case q.Callee.Kind == hir.RefResolvedNamed:
						receiverName = q.Callee.Name
					case q.Callee.Kind == hir.RefResolvedError && q.Callee.ResolvedError != nil:
						receiverName = q.Callee.ResolvedError.Name
					}
				}
			}
			if receiverName == 0 || !isUnderscoreName(receiverName.String()) {
				return
			}
			switch k.Callee.Kind {
			case hir.RefResolvedNamed:
				checkUnderscore(ctx, k.Callee.Source, true, r)
			case hir.RefResolvedError:
				if k.Callee.ResolvedError != nil {
					checkUnderscore(ctx, k.Callee.ResolvedError.Source, true, r)
				}
			}
			return
		}
		var function sema.CallableSymbol
		switch k.Callee.Kind {
		case hir.RefResolvedNamed:
			if k.Callee.ResolvedSymbol.Kind == hir.SymCallable {
				function = k.Callee.ResolvedSymbol.Callable
			}
		case hir.RefResolvedError:
			if k.Callee.ResolvedError != nil && k.Callee.ResolvedError.Symbol.Kind == hir.SymCallable {
				function = k.Callee.ResolvedError.Symbol.Callable
			}
		}
		if function == 0 {
			return
		}
		var name sema.Name
		switch function.Kind() {
		case sema.CallableConstructor:
			if dc := function.Data().DispatchClass; dc != 0 {
				name = dc.ShortName()
			}
		case sema.CallableFunction:
			name = function.Data().Id.Name
		}
		if name == 0 || !isUnderscoreName(name.String()) {
			return
		}
		callee = &k.Callee
	case *hir.ResolvedQualifierExpr:
		checkUnderscore(ctx, e.Expr.Source, true, r)
		return
	case *hir.AnnotationCall:
		if t := AnnotationClass(ctx, e.Arena, e.Id); t != 0 {
			if c := fullyExpanded(ctx, t).ClassId(); c != 0 && isUnderscoreName(c.ShortName().String()) {
				checkUnderscore(ctx, k.CalleeSource, true, r)
			}
		}
		return
	default:
		return
	}
	switch callee.Kind {
	case hir.RefResolvedNamed, hir.RefNamed, hir.RefResolved:
		checkUnderscore(ctx, callee.Source, true, r)
	case hir.RefResolvedError:
		if callee.ResolvedError != nil {
			checkUnderscore(ctx, callee.ResolvedError.Source, true, r)
		}
	}
}

// reservedUnderscoreDeclarationChecker is FirReservedUnderscoreDeclarationChecker.
func reservedUnderscoreDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	switch k := d.Decl.Kind.(type) {
	case *hir.ClassDecl, *hir.TypeAliasDecl:
		reportIfUnderscore(ctx, d.Arena, d.Decl, d.Symbol, false, r)
	case *hir.PropertyDecl:
		if !k.IsCatchParameter {
			reportIfUnderscore(ctx, d.Arena, d.Decl, d.Symbol, false, r)
		}
	case *hir.TypeParameterDecl:
		reportIfUnderscore(ctx, d.Arena, d.Decl, d.Symbol, false, r)
		var bounds []sema.TypeId
		if d.Symbol.Kind == resolver.DeclTypeParameter {
			if b, ok := d.Symbol.Param.Data().Bounds.Get(); ok && len(b) == len(k.Bounds) {
				bounds = b
			}
		}
		for i, bound := range k.Bounds {
			var t sema.TypeId
			if bounds != nil {
				t = bounds[i]
			}
			checkTypeRefForUnderscore(ctx, d.Arena, bound, t, r)
		}
	case *hir.FunctionDecl:
		reportIfUnderscore(ctx, d.Arena, d.Decl, d.Symbol, false, r)
		underscoreParameters(ctx, d, k.ValueParameters, false, r)
	case *hir.ConstructorDecl:
		underscoreParameters(ctx, d, k.ValueParameters, false, r)
	case *hir.AnonymousFunctionDecl:
		underscoreParameters(ctx, d, k.ValueParameters, true, r)
	case *hir.AccessorDecl:
		underscoreParameters(ctx, d, k.ValueParameters, true, r)
	}
}

func underscoreParameters(ctx *Context, d *DeclNode, parameters []sema.DeclId, singleAllowed bool, r *Reporter) {
	for _, p := range parameters {
		reportIfUnderscore(ctx, d.Arena, d.Arena.Decl(p), ctx.SymbolOf(d.Arena, p), singleAllowed, r)
	}
}

// reportIfUnderscore is reportIfUnderscore.
func reportIfUnderscore(ctx *Context, a Arena, decl *hir.Decl, symbol Sym, singleAllowed bool, r *Reporter) {
	source := decl.Source
	_, isProperty := decl.Kind.(*hir.PropertyDecl)
	unusedVariable := isProperty && decl.Name.IsSpecial()
	if source.Kind == sema.SrcReal && !source.Src.IsNone() && !unusedVariable && ctx.Tree != nil {
		if id, ok := firstChildNode(ctx.Tree, syntax.NodeID(source.Src), func(k syntax.Kind) bool { return k == syntax.IDENTIFIER }); ok {
			if raw := ctx.Tree.Str(id); isUnderscoreName(raw) && !(singleAllowed && raw == "_") {
				r.Report(source, "UNDERSCORE_IS_RESERVED")
			}
		}
	}
	var callable sema.CallableSymbol
	if symbol.Kind == resolver.DeclCallable {
		callable = symbol.Callable
	}
	returnType := func() sema.TypeId {
		if callable == 0 {
			return 0
		}
		t, _ := callable.Data().ReturnType.Get()
		return t
	}
	switch k := decl.Kind.(type) {
	case *hir.ValueParameterDecl:
		checkTypeRefForUnderscore(ctx, a, k.TypeRef, returnType(), r)
	case *hir.FunctionDecl:
		checkTypeRefForUnderscore(ctx, a, k.ReturnType, returnType(), r)
		if k.Receiver != nil {
			var receiver sema.TypeId
			if callable != 0 {
				if sig, ok := callable.Data().Signature.Get(); ok && sig != nil {
					receiver = sig.Receiver
				}
			}
			checkTypeRefForUnderscore(ctx, a, k.Receiver.TypeRef, receiver, r)
		}
	}
}

// featureUnsupportedMessage is LanguageFeatureMessageRenderer(UNSUPPORTED) of a checker feature.
func featureUnsupportedMessage(f Feature) string {
	if f.HasSince {
		return unsupportedFeatureMessageOf(f.Name, fmt.Sprintf("%d.%d", f.Since.Major, f.Since.Minor), "")
	}
	argument := ""
	if f.Name == FeatureLocalTypeAliases.Name {
		argument = "-Xlocal-type-aliases"
	}
	return unsupportedFeatureMessageOf(f.Name, "", argument)
}

var compilerRequiredAnnotations = map[string]bool{
	"kotlin/Deprecated": true, "kotlin/annotation/Target": true, "kotlin/DeprecatedSinceKotlin": true, "kotlin/SinceKotlin": true,
	"kotlin/IntroducedAt": true, "kotlin/WasExperimental": true, "java/lang/annotation/Target": true, "kotlin/jvm/JvmName": true,
	"java/lang/Deprecated": true, "kotlin/jvm/JvmRecord": true, "kotlin/jvm/JvmInline": true,
}

// anyTypeAliasChecker is FirAnyTypeAliasChecker.
func anyTypeAliasChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.TypeAliasDecl)
	if !ok {
		return
	}
	topLevel := len(ctx.ContainingDeclarations) == 0
	if !topLevel {
		feature := FeatureNestedTypeAliases
		if k.IsLocal {
			feature = FeatureLocalTypeAliases
		}
		if !supports(ctx, feature) {
			r.Report(d.Decl.Source, "UNSUPPORTED_FEATURE", featureUnsupportedMessage(feature))
		}
	}
	alias, ok := d.Class()
	if !ok {
		return
	}
	typeRef := d.Arena.TypeRef(k.Expanded)
	expansion := typeRef.Ty
	if expansion == 0 {
		if expansion, ok = alias.Data().AliasExpansion.Get(); !ok {
			return
		}
	}
	fully := fullyExpanded(ctx, expansion)
	if !topLevel && !d.Decl.Modifiers.Has(hir.ModInner) {
		var outer []sema.TypeParamId
		capturedOuterTypeParameters(ctx, alias, fully, &outer)
		if len(outer) > 0 {
			rendered := make([]string, len(outer))
			for i, p := range outer {
				rendered[i] = resolver.RenderSymbolWithContainingDeclaration(ctx.R, ctx.Session, resolver.TypeParameterSym(p))
			}
			r.Report(typeRef.Source, "TYPEALIAS_EXPANSION_CAPTURES_OUTER_TYPE_PARAMETERS", strings.Join(rendered, ", "))
		}
	}
	if _, isDynamic := typeRef.Kind.(*hir.DynamicTypeRef); isDynamic {
		r.Report(typeRef.Source, "TYPEALIAS_SHOULD_EXPAND_TO_CLASS", "dynamic")
	} else if !ts.HasError(fully) {
		var class sema.ClassSymbol
		if id := fully.ClassId(); id != 0 {
			if c, ok := ctx.classLike(id); ok && c.Data().Like.Tag == sema.LikeClass {
				class = c
			}
		}
		if class != 0 {
			if kind, ok := ctx.R.ClassKind(class); ok && kind == sema.KindAnnotationClass && compilerRequiredAnnotations[class.ClassId().String()] {
				r.ReportDeprecation(typeRef.Source, "TYPEALIAS_EXPANDS_TO_COMPILER_REQUIRED_ANNOTATION", ctx.Language(), class.ClassId().FqName().String())
			}
		}
		if class == 0 || isDynamicType(fully) {
			rhs := expansion
			if a := expansion.Attrs(); a != nil && a.Abbreviation != 0 {
				rhs = a.Abbreviation
			}
			rhsAlias := false
			if id := rhs.ClassId(); id != 0 {
				if c, ok := ctx.classLike(id); ok && c.Data().Like.Tag == sema.LikeTypeAlias {
					rhsAlias = true
				}
			}
			if a := fully.Attrs(); a != nil && a.Abbreviation != 0 {
				rhsAlias = true
			}
			if !rhsAlias {
				r.Report(typeRef.Source, "TYPEALIAS_SHOULD_EXPAND_TO_CLASS", renderType(fully))
			}
		}
	}
	checkTypeRefForUnderscore(ctx, d.Arena, k.Expanded, expansion, r)
	if isMalformedExpandedType(ctx, fully, supports(ctx, FeatureNullableNothingInReifiedPosition)) {
		r.Report(typeRef.Source, "TYPEALIAS_EXPANDS_TO_ARRAY_OF_NOTHINGS", renderType(fully))
	}
}

// isDynamicType is ConeDynamicType: the flexible type Nothing..Any? written dynamic.
func isDynamicType(t sema.TypeId) bool {
	d := t.Value()
	if d.Kind != sema.KFlexible {
		return false
	}
	return ts.IsNothing(d.Lower) && d.Upper.IsMarkedNullable() && d.Upper.ClassId() == sema.StandardClassIDs().Any
}

// capturedOuterTypeParameters is checkRecursively: the type parameters in the expansion that
// the alias does not declare.
func capturedOuterTypeParameters(ctx *Context, alias sema.ClassSymbol, t sema.TypeId, out *[]sema.TypeParamId) {
	for _, a := range t.TypeArguments() {
		if x, ok := a.TypeOrNone(); ok {
			capturedOuterTypeParameters(ctx, alias, fullyExpanded(ctx, x), out)
		}
	}
	d := t.Value()
	if d.Kind != sema.KTypeParameter {
		return
	}
	o, ok := d.Param.Data().Owner.Get()
	own := ok && (o.Kind == sema.OwnerTypeAlias || o.Kind == sema.OwnerClass) && o.Class == alias
	for _, x := range *out {
		if x == d.Param {
			return
		}
	}
	if !own {
		*out = append(*out, d.Param)
	}
}
