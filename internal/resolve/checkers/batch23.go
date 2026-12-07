package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/annotation_arguments (kotlinc 2.4.21
// FirAnnotationExpressionChecker).

import (
	"fmt"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type mappedAnnotationArgument struct {
	name string
	node ExprNode
}

// annotationExpressionChecker is FirAnnotationExpressionChecker.
func annotationExpressionChecker(ctx *Context, e *ExprNode, r *Reporter) {
	checkNotAClass(ctx, e, r)
	k, ok := e.Expr.Kind.(*hir.AnnotationCall)
	if !ok || isCopiedAnnotation(ctx) {
		return
	}
	var args Arena
	hasArgs := false
	if e.Arena.Body != 0 && e.Arena.Body == k.ArgumentsBody {
		args, hasArgs = e.Arena, true
	} else if a, _, ok := ctx.Bodies.Resolved(k.ArgumentsBody); ok {
		args, hasArgs = Arena{A: a, Body: k.ArgumentsBody}, true
	}
	var classId sema.ClassId
	if t := AnnotationClass(ctx, e.Arena, e.Id); t != 0 {
		classId = fullyExpanded(ctx, t).ClassId()
	}
	if parameters := versionAnnotationParameters(classId); hasArgs && parameters != nil {
		var mapping []mappedAnnotationArgument
		for i, a := range k.Arguments {
			var name string
			switch a.Kind {
			case hir.ArgNamed:
				for _, p := range parameters {
					if p == a.Name.String() {
						name = p
					}
				}
			case hir.ArgPositional:
				if i < len(parameters) {
					name = parameters[i]
				}
			}
			if name == "" {
				continue
			}
			mapping = append(mapping, mappedAnnotationArgument{name, unwrapErrorExpression(newExprNode(args, a.Expr))})
		}
		checkAnnotationsWithVersion(ctx, classId, mapping, r)
		checkDeprecatedSinceKotlinArguments(e.Expr.Source, classId, mapping, r)
	}
	if hasArgs {
		nodes := make([]ExprNode, len(k.Arguments))
		for i, a := range k.Arguments {
			nodes[i] = newExprNode(args, a.Expr)
		}
		checkArgumentsInsideAnnotationCall(nodes, !supports(ctx, FeatureAllowAnnotationsOnArgumentsOfAnnotations), r)
	}
	if k.Error != nil || len(k.Arguments) == 0 || !hasArgs {
		return
	}
	for _, a := range k.Arguments {
		if factory, source, ok := checkAnnotationArgument(ctx, unwrapErrorExpression(newExprNode(args, a.Expr)), r); ok {
			r.Report(source, factory)
		}
	}
}

func versionAnnotationParameters(id sema.ClassId) []string {
	if id == 0 {
		return nil
	}
	switch id.String() {
	case "kotlin/SinceKotlin":
		return []string{"version"}
	case "kotlin/internal/RequireKotlin":
		return []string{"version", "message", "level", "versionKind", "errorCode"}
	case "kotlin/DeprecatedSinceKotlin":
		return []string{"warningSince", "errorSince", "hiddenSince"}
	}
	return nil
}

// parseVersionOrReport is parseVersionExpressionOrReport.
func parseVersionOrReport(e ExprNode, r *Reporter) (ts.LanguageVersion, bool) {
	l, ok := e.Expr.Kind.(*hir.Literal)
	if !ok || l.Kind != hir.LitString || l.Value.Kind != hir.ValString {
		return ts.LanguageVersion{}, false
	}
	number := func(p string) bool {
		if p == "" {
			return false
		}
		for i := 0; i < len(p); i++ {
			if p[i] < '0' || p[i] > '9' {
				return false
			}
		}
		return p == "0" || p[0] != '0'
	}
	parts := strings.Split(l.Value.S, ".")
	valid := len(parts) >= 2 && len(parts) <= 3
	for _, p := range parts {
		valid = valid && number(p)
	}
	if !valid {
		r.Report(e.Expr.Source, "ILLEGAL_KOTLIN_VERSION_STRING_VALUE")
		return ts.LanguageVersion{}, false
	}
	component := func(p string) uint8 {
		v, err := strconv.ParseUint(p, 10, 8)
		if err != nil {
			return 255
		}
		return uint8(v)
	}
	return ts.LanguageVersion{Major: component(parts[0]), Minor: component(parts[1])}, true
}

func languageVersionGreater(a, b ts.LanguageVersion) bool { return !a.AtMost(b) }

var (
	sinceKotlinClassId   = sema.ParseClassId("kotlin/SinceKotlin")
	requireKotlinClassId = sema.ParseClassId("kotlin/internal/RequireKotlin")
)

// checkAnnotationsWithVersion is checkAnnotationsWithVersion.
func checkAnnotationsWithVersion(ctx *Context, id sema.ClassId, mapping []mappedAnnotationArgument, r *Reporter) {
	if id != sinceKotlinClassId && id != requireKotlinClassId {
		return
	}
	for _, m := range mapping {
		if m.name != "version" {
			continue
		}
		v, ok := parseVersionOrReport(m.node, r)
		if !ok {
			return
		}
		specified := ctx.Language().LanguageVersion
		if id == sinceKotlinClassId && languageVersionGreater(v, specified) {
			r.Report(m.node.Expr.Source, "NEWER_VERSION_IN_SINCE_KOTLIN", fmt.Sprintf("%d.%d", specified.Major, specified.Minor))
		}
		return
	}
}

// checkDeprecatedSinceKotlinArguments is checkDeprecatedSinceKotlin.
func checkDeprecatedSinceKotlinArguments(source hir.Source, id sema.ClassId, mapping []mappedAnnotationArgument, r *Reporter) {
	if id != sema.StandardClassIDs().Annotations.DeprecatedSinceKotlin {
		return
	}
	if len(mapping) == 0 {
		r.Report(source, "DEPRECATED_SINCE_KOTLIN_WITHOUT_ARGUMENTS")
	}
	var versions [3]ts.LanguageVersion
	var has [3]bool
	for _, m := range mapping {
		i := -1
		switch m.name {
		case "warningSince":
			i = 0
		case "errorSince":
			i = 1
		case "hiddenSince":
			i = 2
		}
		if i < 0 {
			continue
		}
		if v, ok := parseVersionOrReport(m.node, r); ok {
			versions[i], has[i] = v, true
		}
	}
	unordered := func(a, b int) bool { return has[a] && has[b] && languageVersionGreater(versions[a], versions[b]) }
	if unordered(0, 1) || unordered(0, 2) || unordered(1, 2) {
		r.Report(source, "DEPRECATED_SINCE_KOTLIN_WITH_UNORDERED_VERSIONS")
	}
}

// checkArgumentsInsideAnnotationCall is checkArgumentsInsideAnnotationCall.
func checkArgumentsInsideAnnotationCall(arguments []ExprNode, reportOnArguments bool, r *Reporter) {
	for _, arg := range arguments {
		unwrapped := unwrapErrorExpression(arg)
		if v, ok := unwrapped.Expr.Kind.(*hir.VarargArguments); ok {
			nested := make([]ExprNode, len(v.Arguments))
			for i, x := range v.Arguments {
				nested[i] = unwrapped.at(x)
			}
			checkArgumentsInsideAnnotationCall(nested, false, r)
			continue
		}
		factory := ""
		if ee, ok := arg.Expr.Kind.(*hir.ErrorExpr); ok && ee.Expression == 0 {
			factory = "ANNOTATION_USED_AS_ANNOTATION_ARGUMENT"
		} else if reportOnArguments {
			factory = "ANNOTATION_ON_ANNOTATION_ARGUMENT"
		}
		if factory != "" {
			for _, a := range unwrapped.Arena.ExprAnnotations(unwrapped.Id) {
				r.Report(unwrapped.Arena.Expr(a).Source, factory)
			}
		}
		if c, ok := unwrapped.Expr.Kind.(*hir.CollectionLiteral); ok {
			nested := make([]ExprNode, len(c.Elements))
			for i, x := range c.Elements {
				nested[i] = unwrapped.at(x)
			}
			checkArgumentsInsideAnnotationCall(nested, reportOnArguments, r)
		}
	}
}

// isCopiedAnnotation: annotations reached through a declaration they were copied to.
func isCopiedAnnotation(ctx *Context) bool {
	n := len(ctx.ContainingDeclarations)
	for i := n - 1; i >= 0 && i >= n-2; i-- {
		d := ctx.ContainingDeclarations[i].Decl
		if d.Source.IsDesugared(sema.DPropertyFromParameter) || d.Origin == hir.OriginDataClassMember {
			return true
		}
	}
	return false
}

// checkAnnotationArgument is checkAnnotationArgumentWithSubElements.
func checkAnnotationArgument(ctx *Context, e ExprNode, r *Reporter) (string, hir.Source, bool) {
	switch k := e.Expr.Kind.(type) {
	case *hir.CollectionLiteral:
		elements := make([]ExprNode, len(k.Elements))
		for i, x := range k.Elements {
			elements[i] = e.at(x)
		}
		f, ok := checkAnnotationElements(ctx, elements, r)
		return f, e.Expr.Source, ok
	case *hir.Call:
		if s, ok := resolvedSymbolOf(&k.Callee); ok && s.Kind == hir.SymCallable && isArrayOfFunction(s.Callable) {
			elements := make([]ExprNode, len(k.Arguments))
			for i, a := range k.Arguments {
				elements[i] = e.at(a.Expr)
			}
			f, ok := checkAnnotationElements(ctx, elements, r)
			return f, e.Expr.Source, ok
		}
	}
	res, ok := evaluateExpression(ctx, e)
	if !ok || res.Evaluated {
		return "", hir.Source{}, false
	}
	source := res.Source
	if ctx.Settings.CompilerBefore(2, 5, 0) {
		source = e.Expr.Source
	}
	switch res.Failure {
	case failEnumNotConst:
		return "ANNOTATION_ARGUMENT_MUST_BE_ENUM_CONST", source, true
	case failNotKClassLiteral:
		return "ANNOTATION_ARGUMENT_MUST_BE_KCLASS_LITERAL", source, true
	case failKClassLiteralOfTypeParameterError:
		return "ANNOTATION_ARGUMENT_KCLASS_LITERAL_OF_TYPE_PARAMETER_ERROR", source, true
	case failNotConstValInConstExpression:
		return "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION", source, true
	case failControlFlowNotSupported:
		return "ANNOTATION_ARGUMENT_WITH_CONTROL_FLOW_NOT_SUPPORTED", source, true
	case failResolutionError:
		k, ok := e.Expr.Kind.(*hir.Call)
		if !ok {
			return "", hir.Source{}, false
		}
		args := make([]ExprNode, len(k.Arguments))
		for i, a := range k.Arguments {
			args[i] = e.at(a.Expr)
		}
		f, ok := checkAnnotationElements(ctx, args, r)
		return f, source, ok
	}
	return "ANNOTATION_ARGUMENT_MUST_BE_CONST", source, true
}

// checkAnnotationElements is checkArguments.
func checkAnnotationElements(ctx *Context, elements []ExprNode, r *Reporter) (string, bool) {
	usedNonConst := false
	for _, el := range elements {
		factory, source, ok := checkAnnotationArgument(ctx, el, r)
		if !ok {
			continue
		}
		if factory != "ANNOTATION_ARGUMENT_MUST_BE_KCLASS_LITERAL" {
			usedNonConst = true
		}
		r.Report(source, factory)
	}
	return "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION", usedNonConst
}

// checkNotAClass is checkNotAClass.
func checkNotAClass(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.AnnotationCall)
	if !ok {
		return
	}
	var ty sema.TypeId
	switch {
	case k.Resolved != nil:
		ty = k.Resolved.Ty
	case e.Arena.IsFile():
		ty, _ = ctx.R.AliasedAnnotationType(ctx.Session, ctx.FileIdx, e.Id)
	default:
		ty = e.Expr.Ty
	}
	if ty != 0 && ty.Kind() == sema.KTypeParameter {
		r.Report(e.Arena.TypeRef(k.TypeRef).Source, "NOT_A_CLASS")
	}
}
