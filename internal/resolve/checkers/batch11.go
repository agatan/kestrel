package checkers

// Port of crates/kestrel_resolve/src/checkers/types/array_of_nothing and expression/reified
// (kotlin 2.4.21 FirArrayOfNothing*Checker, FirReifiedChecker).

import (
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func arrayElement(ctx *Context, t sema.TypeId) (sema.TypeId, bool) {
	if t.Kind() != sema.KClass || t.ClassId() != sema.StandardClassIDs().Array {
		return 0, false
	}
	args := t.TypeArguments()
	if len(args) == 0 {
		return 0, false
	}
	e, ok := args[0].TypeOrNone()
	if !ok {
		return 0, false
	}
	return fullyExpanded(ctx, e), true
}

// unsupportedArrayOfNothing is the representation of an unsupported Array<Nothing> type ("": none).
func unsupportedArrayOfNothing(ctx *Context, t sema.TypeId) string {
	e, ok := arrayElement(ctx, t)
	switch {
	case !ok:
		return ""
	case ts.IsNothing(e):
		return "Array<Nothing>"
	case ts.IsNullableNothing(e) && !supports(ctx, FeatureNullableNothingInReifiedPosition):
		return "Array<Nothing?>"
	}
	return ""
}

func isArrayOfNullableNothing(ctx *Context, t sema.TypeId) bool {
	e, ok := arrayElement(ctx, t)
	return ok && ts.IsNullableNothing(e)
}

func isMalformedExpandedType(ctx *Context, t sema.TypeId, allowNullableNothing bool) bool {
	expanded := fullyExpanded(ctx, t)
	if expanded.Kind() == sema.KClass && expanded.ClassId() == sema.StandardClassIDs().Array {
		if args := expanded.TypeArguments(); len(args) == 1 {
			if e, ok := args[0].TypeOrNone(); ok {
				e = fullyExpanded(ctx, e)
				if ts.IsNothing(e) || (ts.IsNullableNothing(e) && !allowNullableNothing) {
					return true
				}
			}
		}
	}
	for _, a := range expanded.TypeArguments() {
		if x, ok := a.TypeOrNone(); ok && isMalformedExpandedType(ctx, fullyExpanded(ctx, x), allowNullableNothing) {
			return true
		}
	}
	return false
}

// arrayOfNothingTypeChecker is FirArrayOfNothingTypeChecker.
func arrayOfNothingTypeChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	if t.Ty == 0 {
		return
	}
	expanded := fullyExpanded(ctx, t.Ty)
	var last *Containing
	if n := len(ctx.ContainingDeclarations); n > 0 {
		last = &ctx.ContainingDeclarations[n-1]
		if p, ok := last.Decl.Kind.(*hir.ValueParameterDecl); ok && p.IsVararg {
			return
		}
	}
	isAlias := false
	if last != nil {
		_, isAlias = last.Decl.Kind.(*hir.TypeAliasDecl)
	}
	if !isAlias {
		if kind := unsupportedArrayOfNothing(ctx, expanded); kind != "" {
			r.Report(t.TypeRef.Source, "UNSUPPORTED", "'"+kind+"' is an invalid array type.")
		}
	}
	if supports(ctx, FeatureNullableNothingInReifiedPosition) && isArrayOfNullableNothing(ctx, expanded) {
		report := !isAlias
		if isAlias && last.Symbol.Kind == resolver.DeclClass {
			if e, ok := last.Symbol.Class.Data().AliasExpansion.Get(); ok && isMalformedExpandedType(ctx, e, false) {
				report = true
			}
		}
		if report {
			r.Report(t.TypeRef.Source, "UNSUPPORTED", "'Array<Nothing?>' is not supported on the JVM.")
		}
	}
}

func checkArrayOfNothingTypeAndArguments(ctx *Context, t sema.TypeId, source sema.Source, nullable bool, warning string, r *Reporter) {
	expanded := fullyExpanded(ctx, t)
	message := ""
	if nullable {
		if isArrayOfNullableNothing(ctx, expanded) {
			message = "'Array<Nothing?>' is not supported on the JVM."
		}
	} else if kind := unsupportedArrayOfNothing(ctx, expanded); kind != "" {
		message = "Expression cannot have a type of '" + kind + "'."
	}
	if message != "" {
		factory := "UNSUPPORTED"
		if warning != "" {
			factory = warning
		}
		r.Report(source, factory, message)
		return
	}
	for _, a := range expanded.TypeArguments() {
		if x, ok := a.TypeOrNone(); ok {
			checkArrayOfNothingTypeAndArguments(ctx, x, source, nullable, warning, r)
		}
	}
}

// arrayOfNothingQualifiedChecker is FirArrayOfNothingQualifierChecker (accesses).
func arrayOfNothingQualifiedChecker(ctx *Context, e *ExprNode, r *Reporter) {
	callee, _, _, ok := calleeAndResolvedOf(e.Expr.Kind)
	if !ok {
		return
	}
	var source sema.Source
	switch callee.Kind {
	case hir.RefResolvedNamed, hir.RefNamed, hir.RefResolved:
		source = callee.Source
	case hir.RefResolvedError:
		if callee.ResolvedError == nil {
			return
		}
		source = callee.ResolvedError.Source
	default:
		return
	}
	if e.Expr.Ty == 0 {
		return
	}
	checkArrayOfNothingTypeAndArguments(ctx, e.Expr.Ty, source, false, "", r)
	if supports(ctx, FeatureNullableNothingInReifiedPosition) {
		checkArrayOfNothingTypeAndArguments(ctx, e.Expr.Ty, source, true, "", r)
	}
}

// arrayOfNothingClassLiteralChecker is FirArrayOfNothingQualifierChecker (class literals).
func arrayOfNothingClassLiteralChecker(ctx *Context, e *ExprNode, r *Reporter) {
	g, ok := e.Expr.Kind.(*hir.GetClass)
	if !ok {
		return
	}
	qualifier := unwrapSmartcastNode(e.at(g.Argument))
	if _, ok := qualifier.Expr.Kind.(*hir.ResolvedQualifierExpr); !ok || e.Expr.Ty == 0 {
		return
	}
	warning := ""
	if !supports(ctx, FeatureForbidArrayOfNothingInLhsOfClassLiteral) {
		warning = "UNSUPPORTED_ARRAY_OF_NOTHING_IN_CLASS_LITERAL_LHS"
	}
	checkArrayOfNothingTypeAndArguments(ctx, e.Expr.Ty, qualifier.Expr.Source, false, warning, r)
	checkArrayOfNothingTypeAndArguments(ctx, e.Expr.Ty, qualifier.Expr.Source, true, warning, r)
}

// reifiedChecker is FirReifiedChecker.
func reifiedChecker(ctx *Context, e *ExprNode, r *Reporter) {
	var callee *hir.Reference
	var written []hir.TypeProjectionRef
	var access *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee, written, access = &k.Callee, k.TypeArguments, k.Resolved
	case *hir.Call:
		callee, written, access = &k.Callee, k.TypeArguments, k.Resolved
	case *hir.CallableReference:
		callee, written, access = &k.Callee, k.TypeArguments, k.Resolved
	default:
		return
	}
	symbol := resolvedCallable(*e)
	if symbol == 0 || access == nil {
		return
	}
	if isArrayOfCall(symbol) && inAnnotationCall(ctx, e) {
		return
	}
	typeParameters := symbol.Data().TypeParameters
	if symbol.Kind() == sema.CallableConstructor && len(typeParameters) == 0 {
		if dc := symbol.Data().DispatchClass; dc != 0 {
			if c, ok := ctx.classLike(dc); ok {
				typeParameters = c.Data().TypeParameters
			}
		}
	}
	var calleeSource sema.Source
	switch callee.Kind {
	case hir.RefResolvedNamed:
		calleeSource = callee.Source
	case hir.RefResolvedError:
		if callee.ResolvedError == nil {
			return
		}
		calleeSource = callee.ResolvedError.Source
	default:
		return
	}
	count := min(len(access.TypeArguments), len(typeParameters))
	for i := 0; i < count; i++ {
		var writtenSource sema.Source
		hasWritten := i < len(written)
		if hasWritten {
			writtenSource = written[i].Source
		}
		source := calleeSource
		if hasWritten && !writtenSource.Src.IsNone() {
			source = writtenSource
		}
		if source.Src.IsNone() {
			continue
		}
		argument, ok := access.TypeArguments[i].TypeOrNone()
		if !ok {
			continue
		}
		argument = fullyExpanded(ctx, argument)
		parameter := typeParameters[i]
		isExplicit := hasWritten && writtenSource.IsReal() && !writtenSource.Src.IsNone()
		if isReifiedTypeParameterOrFromKotlinArray(parameter) {
			checkReifiedArgument(ctx, argument, parameter, source, isExplicit, false, false, r)
		}
	}
}

func isReifiedTypeParameterOrFromKotlinArray(p sema.TypeParamId) bool {
	d := p.Data()
	if d.IsReified {
		return true
	}
	o, ok := d.Owner.Get()
	return ok && o.Kind == sema.OwnerClass && o.Class.ClassId() == sema.StandardClassIDs().Array
}

func checkReifiedArgument(ctx *Context, argument sema.TypeId, parameter sema.TypeParamId, source sema.Source, isExplicit, isArray, inDnnOrFlexible bool, r *Reporter) {
	expanded := fullyExpanded(ctx, argument)
	deprecation := inDnnOrFlexible && !supports(ctx, FeatureReportReificationProblemsInDnnAndFlexible)
	if expanded.Kind() == sema.KClass && expanded.ClassId() == sema.StandardClassIDs().Array {
		for _, a := range expanded.TypeArguments() {
			if a.Kind == sema.ProjInvariant {
				checkReifiedArgument(ctx, a.Type, parameter, source, isExplicit, true, false, r)
			}
		}
		return
	}
	switch argument.Kind() {
	case sema.KTypeParameter:
		p := argument.Value().Param
		if !p.Data().IsReified {
			factory := "TYPE_PARAMETER_AS_REIFIED"
			switch {
			case deprecation:
				factory = "TYPE_PARAMETER_AS_REIFIED_DEPRECATION_WARNING"
			case isArray:
				factory = "TYPE_PARAMETER_AS_REIFIED_ARRAY_ERROR"
			}
			r.Report(source, factory, p.Data().Name.String())
		}
		return
	case sema.KDefinitelyNotNull:
		checkReifiedArgument(ctx, argument.Value().Lower, parameter, source, isExplicit, isArray, true, r)
		if isExplicit {
			r.Report(source, "DEFINITELY_NON_NULLABLE_AS_REIFIED")
		}
		return
	case sema.KCaptured:
		r.Report(source, "REIFIED_TYPE_FORBIDDEN_SUBSTITUTION", renderType(argument))
		return
	}
	if isUnsupportedNothing(ctx, argument) {
		r.Report(source, "REIFIED_TYPE_FORBIDDEN_SUBSTITUTION", renderType(argument))
		return
	}
	switch argument.Kind() {
	case sema.KIntersection:
		var rendered []string
		for _, t := range argument.Data().Types() {
			rendered = append(rendered, "'"+renderType(t)+"'")
		}
		name := parameter.Data().Name.String()
		if deprecation {
			r.Report(source, "TYPE_INTERSECTION_AS_REIFIED_DEPRECATION_WARNING", name, strings.Join(rendered, ", "))
		} else {
			r.ReportDeprecation(source, "TYPE_INTERSECTION_AS_REIFIED", ctx.Language(), name, strings.Join(rendered, ", "))
		}
	case sema.KFlexible:
		checkReifiedArgument(ctx, argument.Value().Lower, parameter, source, isExplicit, isArray, true, r)
	}
}

func isUnsupportedNothing(ctx *Context, t sema.TypeId) bool {
	if t.Kind() != sema.KClass || t.ClassId() != sema.StandardClassIDs().Nothing {
		return false
	}
	return !t.IsMarkedNullable() || !supports(ctx, FeatureNullableNothingInReifiedPosition)
}

func isArrayOfCall(c sema.CallableSymbol) bool {
	name := c.Name().String()
	return c.Kind() == sema.CallableFunction && c.Data().DispatchClass == 0 && c.Data().Id.Package.String() == "kotlin" &&
		(name == "arrayOf" || name == "emptyArray" || strings.HasSuffix(name, "ArrayOf"))
}

func inAnnotationCall(ctx *Context, e *ExprNode) bool {
	for _, c := range ctx.callsOrAssignments {
		var a *hir.Body
		switch {
		case c.Body == e.Arena.Body:
			a = e.Arena.A
		case c.Body == 0:
			a = &ctx.File.Arena
		default:
			b, _, ok := ctx.Bodies.Resolved(c.Body)
			if !ok {
				continue
			}
			a = b
		}
		if _, ok := a.Expr(c.Expr).Kind.(*hir.AnnotationCall); ok {
			return true
		}
	}
	return false
}
