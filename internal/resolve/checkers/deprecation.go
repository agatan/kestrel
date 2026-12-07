package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/deprecation (kotlinc 2.4.21
// FirDeprecationChecker, FirDeprecatedTypeChecker, FirDeprecatedQualifierChecker, the import
// part of FirImportsChecker and the annotation-based deprecation infos of deprecationUtils.kt).

import (
	"fmt"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// deprecationLevel is DeprecationLevelValue.
type deprecationLevel uint8

const (
	levelWarning deprecationLevel = iota
	levelError
	levelHidden
)

// deprecationInfo is FirDeprecationInfo.
type deprecationInfo struct {
	Level   deprecationLevel
	Message string
}

func stringArg(a *sema.AnnotationValue, name string) (string, bool) {
	for _, x := range a.Arguments {
		if x.Name.String() == name {
			if x.Value.Kind == sema.ConstString {
				return x.Value.S, true
			}
			return "", false
		}
	}
	return "", false
}

func parseLanguageVersion(s string) (ts.LanguageVersion, bool) {
	parts := strings.Split(s, ".")
	if len(parts) < 2 {
		return ts.LanguageVersion{}, false
	}
	a, err1 := strconv.ParseUint(parts[0], 10, 8)
	b, err2 := strconv.ParseUint(parts[1], 10, 8)
	if err1 != nil || err2 != nil {
		return ts.LanguageVersion{}, false
	}
	return ts.LanguageVersion{Major: uint8(a), Minor: uint8(b)}, true
}

var javaLangDeprecated = sema.ParseClassId("java/lang/Deprecated")

// deprecationOfAnnotations is the worst @Deprecated of a symbol's annotations.
func deprecationOfAnnotations(annotations []sema.AnnotationValue, api ts.LanguageVersion) (deprecationInfo, bool) {
	ids := sema.StandardClassIDs()
	var since *sema.AnnotationValue
	hasDeprecated, hasJava := false, false
	for i := range annotations {
		switch annotations[i].ClassId {
		case ids.Annotations.Deprecated:
			hasDeprecated = true
		case ids.Annotations.DeprecatedSinceKotlin:
			if since == nil {
				since = &annotations[i]
			}
		case javaLangDeprecated:
			hasJava = true
		}
	}
	if hasDeprecated {
		var worst deprecationInfo
		found := false
		for i := range annotations {
			a := &annotations[i]
			if a.ClassId != ids.Annotations.Deprecated {
				continue
			}
			level := levelWarning
			for _, x := range a.Arguments {
				if x.Name.String() == "level" {
					if x.Value.Kind == sema.ConstEnum {
						switch x.Value.Name.String() {
						case "ERROR":
							level = levelError
						case "HIDDEN":
							level = levelHidden
						}
					}
					break
				}
			}
			if since != nil {
				reached := func(name string) bool {
					s, ok := stringArg(since, name)
					if !ok {
						return false
					}
					v, ok := parseLanguageVersion(s)
					return ok && v.AtMost(api)
				}
				switch {
				case reached("hiddenSince"):
					level = levelHidden
				case reached("errorSince"):
					level = levelError
				case reached("warningSince"):
					level = levelWarning
				default:
					continue
				}
			}
			if !found || level > worst.Level {
				msg, _ := stringArg(a, "message")
				worst, found = deprecationInfo{level, msg}, true
			}
		}
		return worst, found
	}
	if hasJava {
		return deprecationInfo{Level: levelWarning}, true
	}
	return deprecationInfo{}, false
}

func callableDeprecation(ctx *Context, c sema.CallableSymbol) (deprecationInfo, bool) {
	original := memberscope.OriginalOrSelf(c)
	if original.Kind() == sema.CallableEnumEntry {
		origin := original.Data().Origin
		if origin.IsJava() {
			if ctx.Settings.CompilerBefore(2, 4, 0) {
				return deprecationInfo{}, false
			}
		} else if s, ok := origin.HasSession(); !ok || s != ctx.Session {
			return deprecationInfo{}, false
		}
	}
	if local, ok := localAnnotations(ctx, original.Data().Origin, original.Kind() == sema.CallablePropertyAccessor, hir.TargetNone, false); ok {
		return localDeprecation(ctx, local)
	}
	annotations, ok := original.Data().Annotations.Get()
	if !ok {
		return deprecationInfo{}, false
	}
	return deprecationOfAnnotations(annotations, ctx.Language().LanguageVersion)
}

// localAnnotations are the annotations of a local class or of a member of one, read from its
// resolved annotation calls (false: not such a declaration). hasTarget: for a property, only
// the annotations it targets at that accessor.
func localAnnotations(ctx *Context, origin sema.Origin, isAccessor bool, target hir.AnnotationUseSiteTarget, hasTarget bool) ([]sema.AnnotationValue, bool) {
	if origin.Kind != sema.OriginLocal || origin.File != ctx.File.Id {
		return nil, false
	}
	resolved, _, ok := ctx.Bodies.Resolved(origin.Body)
	if !ok {
		return nil, false
	}
	arena := Arena{A: resolved, Body: origin.Body}
	decl := origin.Decl
	declaration := arena.Decl(decl)
	isClass := false
	if _, ok := declaration.Kind.(*hir.ClassDecl); ok {
		isClass = true
	}
	classOf := func(member sema.DeclId) bool {
		for i := range resolved.Decls {
			if k, ok := resolved.Decls[i].Kind.(*hir.ClassDecl); ok {
				for _, d := range k.Declarations {
					if d == member {
						return true
					}
				}
			}
		}
		return false
	}
	out := []sema.AnnotationValue{}
	read := func(annotations []sema.ExprId, accept func(hir.AnnotationUseSiteTarget) bool) {
		for _, a := range annotations {
			call, ok := arena.Expr(a).Kind.(*hir.AnnotationCall)
			if !ok || !accept(call.UseSiteTarget) {
				continue
			}
			t := AnnotationClass(ctx, arena, a)
			if t == 0 || t.ClassId() == 0 {
				continue
			}
			value := sema.AnnotationValue{ClassId: t.ClassId()}
			if call.Resolved != nil {
				for _, m := range call.Resolved.ArgumentMapping {
					node := newExprNode(arena, m.Expr)
					r, ok := evaluateExpression(ctx, node)
					if !ok || !r.Evaluated {
						continue
					}
					var constant sema.ConstValue
					switch {
					case r.Value.Kind == valLiteral && r.Value.HasLit:
						constant = r.Value.Lit
					case r.Value.Kind == valEnumEntry:
						if node.Expr.Ty == 0 || node.Expr.Ty.ClassId() == 0 {
							continue
						}
						constant = sema.ConstValue{Kind: sema.ConstEnum, Class: node.Expr.Ty.ClassId(), Name: r.Value.Name}
					default:
						continue
					}
					value.Arguments = append(value.Arguments, sema.AnnotationArgument{Name: m.Name, Value: constant})
				}
			}
			out = append(out, value)
		}
	}
	all := func(hir.AnnotationUseSiteTarget) bool { return true }
	switch {
	case isAccessor:
		propertyIdx := -1
		var property *hir.PropertyDecl
		for i := range resolved.Decls {
			if p, ok := resolved.Decls[i].Kind.(*hir.PropertyDecl); ok && (p.Getter == decl || p.Setter == decl) && decl != 0 {
				propertyIdx, property = i, p
				break
			}
		}
		if propertyIdx < 0 || !classOf(sema.DeclIdOf(propertyIdx)) {
			return nil, false
		}
		accessorTarget := hir.TargetPropertySetter
		if property.Getter == decl {
			accessorTarget = hir.TargetPropertyGetter
		}
		read(declaration.Annotations, all)
		read(resolved.Decls[propertyIdx].Annotations, func(t hir.AnnotationUseSiteTarget) bool { return t == accessorTarget })
	case isClass:
		read(declaration.Annotations, all)
	default:
		if !classOf(decl) {
			return nil, false
		}
		if hasTarget {
			read(declaration.Annotations, func(t hir.AnnotationUseSiteTarget) bool { return t == target })
		} else {
			read(declaration.Annotations, func(t hir.AnnotationUseSiteTarget) bool {
				switch t {
				case hir.TargetPropertyGetter, hir.TargetPropertySetter, hir.TargetField, hir.TargetPropertyDelegateField, hir.TargetSetterParameter:
					return false
				}
				return true
			})
		}
	}
	return out, true
}

func localDeprecation(ctx *Context, annotations []sema.AnnotationValue) (deprecationInfo, bool) {
	d, ok := deprecationOfAnnotations(annotations, ctx.Language().LanguageVersion)
	if !ok || d.Level == levelHidden {
		return deprecationInfo{}, false
	}
	return d, true
}

type callSite uint8

const (
	siteRead callSite = iota
	siteWrite
	siteOther
)

// useSiteDeprecation is getDeprecation(session, callSite).
func useSiteDeprecation(ctx *Context, c sema.CallableSymbol, site callSite) (deprecationInfo, bool) {
	original := memberscope.OriginalOrSelf(c)
	accessorDeprecation := func() (deprecationInfo, bool) {
		accessors, ok := original.Data().Accessors.Get()
		if !ok {
			return deprecationInfo{}, false
		}
		var accessor sema.CallableSymbol
		switch site {
		case siteRead:
			accessor = accessors.Getter
		case siteWrite:
			accessor = accessors.Setter
		}
		if accessor == 0 {
			return deprecationInfo{}, false
		}
		return callableDeprecation(ctx, accessor)
	}
	switch original.Kind() {
	case sema.CallableSyntheticProperty:
		return accessorDeprecation()
	case sema.CallableProperty:
		if d, ok := accessorDeprecation(); ok {
			return d, true
		}
		if site != siteOther {
			target := hir.TargetPropertyGetter
			if site == siteWrite {
				target = hir.TargetPropertySetter
			}
			if a, ok := localAnnotations(ctx, original.Data().Origin, false, target, true); ok {
				if d, ok := localDeprecation(ctx, a); ok {
					return d, true
				}
			}
		}
	}
	return callableDeprecation(ctx, c)
}

func classDeprecation(ctx *Context, c sema.ClassSymbol) (deprecationInfo, bool) {
	if local, ok := localAnnotations(ctx, c.Data().Origin, false, hir.TargetNone, false); ok {
		return localDeprecation(ctx, local)
	}
	annotations, ok := c.Data().Annotations.Get()
	if !ok {
		return deprecationInfo{}, false
	}
	return deprecationOfAnnotations(annotations, ctx.Language().LanguageVersion)
}

// classLikeDeprecation is getDeprecationForCallSite of a class-like symbol.
func classLikeDeprecation(ctx *Context, c sema.ClassSymbol) (deprecationInfo, bool) {
	worst, found := classDeprecation(ctx, c)
	if c.Data().Like.Tag != sema.LikeTypeAlias {
		return worst, found
	}
	expansion, ok := ctx.R.AliasExpansion(c)
	if !ok {
		return worst, found
	}
	forEachType(fullyExpanded(ctx, expansion), func(t sema.TypeId) {
		id := t.ClassId()
		if id == 0 {
			return
		}
		symbol, ok := ctx.classLike(id)
		if !ok {
			return
		}
		d, ok := classLikeDeprecation(ctx, symbol)
		if ok && (!found || d.Level > worst.Level) {
			worst, found = d, true
		}
	})
	return worst, found
}

// isTypeAliasExpansionOf: the deprecation d of a type alias comes from its expansion.
func isTypeAliasExpansionOf(ctx *Context, alias sema.ClassSymbol, d deprecationInfo) bool {
	if alias.Data().Like.Tag != sema.LikeTypeAlias {
		return false
	}
	own, ok := classDeprecation(ctx, alias)
	return !ok || own.Level < d.Level
}

func reportDeprecationInfo(source hir.Source, name string, d deprecationInfo, r *Reporter) {
	factory := "DEPRECATION"
	if d.Level != levelWarning {
		factory = "DEPRECATION_ERROR"
	}
	r.Report(source, factory, name, resolver.OptionalSentence(d.Message))
}

// reportAPIStatus is reportDeprecation.
func reportAPIStatus(source hir.Source, name string, isTypeAliasExpansion bool, d deprecationInfo, r *Reporter) {
	if !isTypeAliasExpansion {
		reportDeprecationInfo(source, name, d, r)
		return
	}
	factory := "TYPEALIAS_EXPANSION_DEPRECATION"
	if d.Level != levelWarning {
		factory = "TYPEALIAS_EXPANSION_DEPRECATION_ERROR"
	}
	r.Report(source, factory, name, name, d.Message)
}

type deprecationMigration struct {
	feature Feature
	issue   string
}

// reportClassLike is reportApiStatusIfNeeded for a class-like symbol.
func reportClassLike(ctx *Context, source hir.Source, symbol sema.ClassSymbol, migration *deprecationMigration, r *Reporter) {
	d, ok := classLikeDeprecation(ctx, symbol)
	if !ok {
		return
	}
	name := resolver.RenderClassSymbol(ctx.R, ctx.Session, symbol)
	if migration != nil && d.Level != levelWarning && !supports(ctx, migration.feature) {
		if !migration.feature.HasSince {
			panic(fmt.Sprintf("checkers: migration feature %s has no version", migration.feature.Name))
		}
		since := migration.feature.Since
		feature := fmt.Sprintf("This will become an error in language version %d.%d. See https://youtrack.jetbrains.com/issue/%s.", since.Major, since.Minor, migration.issue)
		r.Report(source, "DEPRECATION_ERROR_MIGRATION_PERIOD_WARNING", name, resolver.OptionalSentence(d.Message), feature)
		return
	}
	reportAPIStatus(source, name, isTypeAliasExpansionOf(ctx, symbol, d), d, r)
}

// isExcludedDeprecationSource is isExcludedSourceKind.
func isExcludedDeprecationSource(s hir.Source) bool {
	if s.Kind != sema.SrcDesugared {
		return false
	}
	switch s.D {
	case sema.DDataClassComponentFunction, sema.DDataClassCopyFunction, sema.DDataClassCopyFunctionParameter, sema.DPropertyFromParameter:
		return true
	}
	return false
}

// isDelegatedPropertySelfAccess is isDelegatedPropertySelfAccess.
func isDelegatedPropertySelfAccess(ctx *Context, s hir.Source, symbol sema.CallableSymbol) bool {
	if s.Kind != sema.SrcDesugared {
		return false
	}
	switch s.D {
	case sema.DDelegatedPropertyGetter, sema.DDelegatedPropertySetter, sema.DDelegatedPropertySetterValueParameter, sema.DDelegatedPropertyDelegateExpression:
	default:
		return false
	}
	n := len(ctx.ContainingDeclarations)
	for i := n - 1; i >= 0 && i >= n-2; i-- {
		if c := ctx.ContainingDeclarations[i].Symbol; c.Kind == resolver.DeclCallable && c.Callable == symbol {
			return true
		}
	}
	return false
}

// deprecationChecker is FirDeprecationChecker.
func deprecationChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if isExcludedDeprecationSource(e.Expr.Source) {
		return
	}
	if n := len(ctx.containingExprs); n >= 2 {
		if a, ok := e.Arena.Expr(ctx.containingExprs[n-2]).Kind.(*hir.Assignment); ok && a.LValue == e.Id {
			return
		}
	}
	target, site := *e, siteOther
	switch k := e.Expr.Kind.(type) {
	case *hir.Assignment:
		lvalue := k.LValue
	loop:
		for {
			switch x := e.Arena.Expr(lvalue).Kind.(type) {
			case *hir.SmartCast:
				lvalue = x.Original
			case *hir.DesugaredAssignmentValueReference:
				lvalue = x.Expression
			default:
				break loop
			}
		}
		target, site = e.at(lvalue), siteWrite
	case *hir.QualifiedAccess:
		site = siteRead
	}
	var callee *hir.Reference
	switch k := target.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee = &k.Callee
	case *hir.Call:
		callee = &k.Callee
	case *hir.CallableReference:
		callee = &k.Callee
	case *hir.ComponentCall:
		callee = &k.Callee
	case *hir.DelegatedConstructorCall:
		callee = &k.Callee
	default:
		return
	}
	// calleeReference.resolved: a FirResolvedErrorReference is a FirResolvedNamedReference too.
	var symbol sema.CallableSymbol
	var source hir.Source
	switch {
	case callee.Kind == hir.RefResolvedNamed && callee.ResolvedSymbol.Kind == hir.SymCallable:
		symbol, source = callee.ResolvedSymbol.Callable, callee.Source
	case callee.Kind == hir.RefResolvedError && callee.ResolvedError != nil && callee.ResolvedError.Symbol.Kind == hir.SymCallable:
		symbol, source = callee.ResolvedError.Symbol.Callable, callee.ResolvedError.Source
	default:
		return
	}
	if isDelegatedPropertySelfAccess(ctx, e.Expr.Source, symbol) {
		return
	}
	if source.Src.IsNone() {
		source = target.Expr.Source
	}
	name := func() string { return resolver.RenderCallableSymbol(ctx.R, ctx.Session, symbol) }
	if k, ok := e.Expr.Kind.(*hir.DelegatedConstructorCall); ok {
		if d, ok := callableDeprecation(ctx, symbol); ok {
			expansion := false
			if t := e.Arena.TypeRef(k.ConstructedType).Ty; t != 0 {
				a := fullyExpanded(ctx, t).Attrs()
				expansion = a != nil && a.Abbreviation != 0
			}
			reportAPIStatus(source, name(), expansion, d, r)
		}
		return
	}
	worst, found := useSiteDeprecation(ctx, symbol, site)
	var throughAlias sema.ClassSymbol
	if symbol.Kind() == sema.CallableConstructor {
		throughAlias = calls.TypeAliasOfConstructor(symbol)
		class := throughAlias
		if class == 0 {
			if dc := symbol.Data().DispatchClass; dc != 0 {
				class, _ = ctx.classLike(dc)
			}
		}
		if class != 0 {
			if cd, ok := classLikeDeprecation(ctx, class); ok && (!found || cd.Level >= worst.Level) {
				worst, found = cd, true
			}
		}
	}
	if found {
		reportAPIStatus(source, name(), throughAlias != 0 && isTypeAliasExpansionOf(ctx, throughAlias, worst), worst, r)
	}
	reportCallToDeprecatedOverrideOfHidden(ctx, &target, symbol, source, name, r)
}

// reportCallToDeprecatedOverrideOfHidden is reportCallToDeprecatedOverrideOfHidden.
func reportCallToDeprecatedOverrideOfHidden(ctx *Context, e *ExprNode, symbol sema.CallableSymbol, source hir.Source, name func() string, r *Reporter) {
	var a *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		a = k.Resolved
	case *hir.Call:
		a = k.Resolved
	}
	if a == nil || e.Arena.Body == 0 {
		return
	}
	flagged := false
	for _, d := range a.NonFatalDiagnostics {
		if c := ctx.Bodies.Cone(e.Arena.Body, d); c != nil && c.Kind == body.ConeCallToDeprecatedOverrideOfHidden {
			flagged = true
			break
		}
	}
	if !flagged {
		return
	}
	callableName := symbol.Name()
	if acc, ok := memberscope.SyntheticPropertyAccessors(symbol); ok && acc.Getter != 0 {
		callableName = memberscope.OriginalOrSelf(acc.Getter).Name()
	}
	message := "This declaration is redundant in Kotlin and might be removed soon."
	switch callableName.String() {
	case "getFirst":
		message = "This declaration will be renamed in a future version of Kotlin. Please consider using the 'first()' stdlib extension if the collection supports fast random access."
	case "getLast":
		message = "This declaration will be renamed in a future version of Kotlin. Please consider using the 'last()' stdlib extension if the collection supports fast random access."
	}
	r.Report(source, "DEPRECATION", name(), resolver.OptionalSentence(message))
}

// deprecatedQualifierChecker is FirDeprecatedQualifierChecker.
func deprecatedQualifierChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.ResolvedQualifierExpr)
	if !ok {
		return
	}
	q := k.Q
	s := e.Expr.Source
	if isExcludedDeprecationSource(s) || s.Kind == sema.SrcImplicit || s.Src.IsNone() || q.Symbol == 0 {
		return
	}
	invoked := false
	if n := len(ctx.containingExprs); n >= 2 {
		if p, ok := e.Arena.Expr(ctx.containingExprs[n-2]).Kind.(*hir.Call); ok && p.IsImplicitInvoke && p.ExplicitReceiver != 0 && p.ExplicitReceiver == e.Id {
			invoked = true
		}
	}
	var migration *deprecationMigration
	if invoked {
		migration = &deprecationMigration{FeatureReportDeprecationsOfClassifiersInImplicitInvokes, "KT-82456"}
	}
	reportClassLike(ctx, s, q.Symbol, migration, r)
	if q.AccessedObject == 0 || !q.ResolvedToCompanionObject {
		return
	}
	companion := q.AccessedObject
	d, ok := classDeprecation(ctx, companion)
	if !ok {
		return
	}
	name := resolver.RenderClassSymbol(ctx.R, ctx.Session, companion)
	recentlyFixed := false
	if e.Arena.Body != 0 {
		for _, x := range q.NonFatalDiagnostics {
			if c := ctx.Bodies.Cone(e.Arena.Body, x); c != nil && c.Kind == body.ConeResolvedToCompanionObjectWasRecentlyFixed {
				recentlyFixed = true
				break
			}
		}
	}
	if d.Level != levelWarning && recentlyFixed && !supports(ctx, FeatureReportDeprecatedCompanionInDelegation) {
		r.Report(s, "DEPRECATION_ERROR_MIGRATION_PERIOD_WARNING", name, resolver.OptionalSentence(d.Message),
			"This will become an error in language version 2.5. See https://youtrack.jetbrains.com/issue/KTLC-408.")
		return
	}
	reportDeprecationInfo(s, name, d, r)
}

// deprecatedTypeChecker is FirDeprecatedTypeChecker.
func deprecatedTypeChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	if !t.TypeRef.Source.IsReal() || t.Ty == 0 {
		return
	}
	abbreviated := t.Ty
	if a := t.Ty.Attrs(); a != nil && a.Abbreviation != 0 {
		abbreviated = a.Abbreviation
	}
	id := abbreviated.LowerBoundIfFlexible().ClassId()
	if id == 0 {
		return
	}
	symbol, ok := ctx.classLike(id)
	if !ok {
		return
	}
	reportClassLike(ctx, t.TypeRef.Source, symbol, nil, r)
}

// deprecatedImportChecker is the deprecation part of FirImportsChecker.
func deprecatedImportChecker(ctx *Context, r *Reporter) {
	imports := resolver.FileImportsOf(ctx.R, ctx.Session, ctx.FileIdx)
	noDeprecationOnImports := supports(ctx, FeatureNoDeprecationOnImportStatements)
	for i := range imports.Imports {
		imp := &imports.Imports[i]
		if !imp.Source.IsReal() || imp.ImportedFqName.IsRoot() {
			continue
		}
		parent, hasParent := imp.ResolvedParentClassId()
		var classId sema.ClassId
		if hasParent {
			classId = parent
		} else if p, ok := imp.ImportedFqName.Parent(); ok {
			classId = sema.TopLevelClassId(p, imp.ImportedFqName.ShortName())
		}
		previouslyIgnored := false
		if !hasParent && noDeprecationOnImports && classId != 0 {
			classId, _ = classId.Outer()
			previouslyIgnored = true
		}
		for classId != 0 {
			if symbol, ok := ctx.classLike(classId); ok {
				var migration *deprecationMigration
				if previouslyIgnored {
					migration = &deprecationMigration{FeatureReportDeprecationsOfOuterImportedClasses, "KTLC-397"}
				}
				reportClassLike(ctx, imp.Source, symbol, migration, r)
			}
			classId, _ = classId.Outer()
			previouslyIgnored = true
		}
	}
}
