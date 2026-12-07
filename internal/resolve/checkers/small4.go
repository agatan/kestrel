package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/{accidental_override_clash,
// annotation_class_inheritance,type_constraints} and expression/{callable_reference,
// jvm_operators} (kotlinc 2.4.21 checkers of the same names).

import (
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// accidentalOverrideClashChecker is FirJvmAccidentalOverrideClashChecker.
func accidentalOverrideClashChecker(ctx *Context, d *DeclNode, r *Reporter) {
	function, ok := d.Callable()
	if !ok {
		return
	}
	name := function.Data().Id.Name
	renamed := firjava.IsSameAsRenamedInJvmBuiltin(name)
	if !renamed && !firjava.IsSameAsBuiltinMethodWithErasedValueParameters(name) {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil || !memberscope.Status(function).Has(sema.StatusOverride) {
		return
	}
	c, ok := ctx.ContainingClass()
	if !ok {
		return
	}
	ss := phase.ScopeSession(ctx.Session)
	scope := ss.UnsubstitutedScope(c.Symbol.Class)
	descriptor := firjava.ComputeJvmDescriptor(ss.Env, function)
	var hidden, regularBase sema.CallableSymbol
	scope.ProcessFunctionsByName(name, func(h sema.CallableSymbol) {
		if hidden != 0 || !memberscope.IsHiddenToOvercomeSignatureClash(h) || memberscope.Status(h).Modality == sema.Final {
			return
		}
		if firjava.ComputeJvmDescriptor(ss.Env, h) != descriptor {
			return
		}
		if base, ok := memberscope.InitialSignature(h); ok {
			hidden, regularBase = h, base
		}
	})
	if hidden == 0 {
		return
	}
	description := "a function with erased parameters"
	if renamed {
		description = "a renamed function"
	}
	r.Report(d.Decl.Source, "ACCIDENTAL_OVERRIDE_CLASH_BY_JVM_SIGNATURE",
		resolver.RenderSymbolWithContainingDeclaration(ctx.R, ctx.Session, resolver.CallableSym(hidden)), description,
		resolver.RenderSymbolWithContainingDeclaration(ctx.R, ctx.Session, resolver.CallableSym(regularBase)))
}

// annotationClassInheritanceChecker is FirAnnotationClassInheritanceChecker.
func annotationClassInheritanceChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	supertypes, ok := class.Data().Supertypes.Get()
	if !ok {
		return
	}
	type origin struct {
		class     sema.ClassSymbol
		source    sema.Source
		hasSource bool
	}
	var originating []origin
	find := func(c sema.ClassSymbol) (origin, bool) {
		for _, o := range originating {
			if o.class == c {
				return o, true
			}
		}
		return origin{}, false
	}
	if len(supertypes) == len(k.SuperTypes) {
		for i, t := range supertypes {
			if s, ok := classSymbol(ctx, t); ok {
				if _, seen := find(s); !seen {
					originating = append(originating, origin{s, d.Arena.TypeRef(k.SuperTypes[i]).Source, true})
				}
			}
		}
	}
	visited := []sema.ClassSymbol{class}
	stack := []sema.ClassSymbol{class}
	for len(stack) > 0 {
		inheritor := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		sts, ok := inheritor.Data().Supertypes.Get()
		if !ok {
			continue
		}
		var next []sema.ClassSymbol
		for _, t := range sts {
			superclass, ok := classSymbol(ctx, t)
			if !ok || slices.Contains(visited, superclass) {
				continue
			}
			visited = append(visited, superclass)
			next = append(next, superclass)
			if _, seen := find(superclass); !seen {
				o, _ := find(inheritor)
				originating = append(originating, origin{superclass, o.source, o.hasSource})
			}
			if superclass.Data().Like.Tag != sema.LikeClass {
				continue
			}
			if kind, ok := ctx.R.ClassKind(superclass); !ok || kind != sema.KindAnnotationClass {
				continue
			}
			source, has := d.Decl.Source, true
			if inheritor == class {
				o, _ := find(superclass)
				source, has = o.source, o.hasSource
			}
			if has {
				r.ReportDeprecation(source, "EXTENDING_AN_ANNOTATION_CLASS", ctx.Language(), resolver.RenderClassSymbol(ctx.R, ctx.Session, superclass))
			}
		}
		for i := len(next) - 1; i >= 0; i-- {
			stack = append(stack, next[i])
		}
	}
}

func unquoteName(n string) string {
	if len(n) >= 2 && strings.HasPrefix(n, "`") && strings.HasSuffix(n, "`") {
		return n[1 : len(n)-1]
	}
	return n
}

// typeConstraintsChecker is FirTypeConstraintsChecker (NAME_IN_CONSTRAINT_IS_NOT_A_TYPE_PARAMETER).
func typeConstraintsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	switch k := d.Decl.Kind.(type) {
	case *hir.ClassDecl:
		if k.IsAnonymousObject {
			return
		}
	case *hir.FunctionDecl, *hir.AnonymousFunctionDecl, *hir.PropertyDecl:
	default:
		return
	}
	if d.Symbol.Kind == resolver.DeclNone || !d.Decl.Source.IsReal() || d.Decl.Source.Src.IsNone() || ctx.Tree == nil {
		return
	}
	t := ctx.Tree
	node := syntax.NodeID(d.Decl.Source.Src)
	constraints, ok := t.FindChild(node, syntax.TYPE_CONSTRAINT_LIST)
	if !ok {
		return
	}
	var declared []string
	if list, ok := t.FindChild(node, syntax.TYPE_PARAMETER_LIST); ok {
		for p, ok := t.FirstChild(list); ok; p, ok = t.NextSibling(p) {
			if t.Kind(p) != syntax.TYPE_PARAMETER {
				continue
			}
			if id, ok := t.FindChild(p, syntax.IDENTIFIER); ok {
				declared = append(declared, unquoteName(t.Str(id)))
			}
		}
	}
	for c, ok := t.FirstChild(constraints); ok; c, ok = t.NextSibling(c) {
		if t.Kind(c) != syntax.TYPE_CONSTRAINT {
			continue
		}
		subject, ok := t.FindChild(c, syntax.REFERENCE_EXPRESSION)
		if !ok {
			continue
		}
		name := unquoteName(t.Str(subject))
		if !slices.Contains(declared, name) {
			r.Report(sema.RealSource(sema.Src(subject)), "NAME_IN_CONSTRAINT_IS_NOT_A_TYPE_PARAMETER", name, resolver.DeclarationName(resolver.SymOf(d.Symbol)))
		}
	}
}

// annotationInWhereClauseChecker is FirAnnotationInWhereClauseChecker.
func annotationInWhereClauseChecker(_ *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.TypeParameterDecl)
	if !ok {
		return
	}
	for _, a := range p.ConstraintAnnotations {
		call := d.Arena.Expr(a)
		if k, ok := call.Kind.(*hir.AnnotationCall); ok && k.Error != nil && k.Error.Kind == hir.DiagAnnotationInWhereClause {
			r.Report(call.Source, "ANNOTATION_IN_WHERE_CLAUSE_ERROR")
		}
	}
}

// callableReferenceChecker is FirCallableReferenceChecker.
func callableReferenceChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.CallableReference)
	if !ok {
		return
	}
	if k.HasQuestionMarkAtLhs {
		isQualifier := false
		if k.ExplicitReceiver != 0 {
			rcv := e.at(k.ExplicitReceiver)
			for {
				sc, ok := rcv.Expr.Kind.(*hir.SmartCast)
				if !ok {
					break
				}
				rcv = rcv.at(sc.Original)
			}
			_, isQualifier = rcv.Expr.Kind.(*hir.ResolvedQualifierExpr)
		}
		if !isQualifier {
			r.Report(e.Expr.Source, "SAFE_CALLABLE_REFERENCE_CALL")
		}
	}
	var symbol hir.ResolvedSymbol
	var source sema.Source
	switch k.Callee.Kind {
	case hir.RefResolvedNamed:
		symbol, source = k.Callee.ResolvedSymbol, k.Callee.Source
	case hir.RefResolvedError:
		if k.Callee.ResolvedError == nil {
			return
		}
		symbol, source = k.Callee.ResolvedError.Symbol, k.Callee.ResolvedError.Source
	default:
		return
	}
	if !source.IsReal() || symbol.Kind != hir.SymCallable || symbol.Callable == 0 {
		return
	}
	callable := symbol.Callable
	if callable.Kind() == sema.CallableConstructor {
		id := callable.Data().DispatchClass
		if id == 0 {
			id = callable.Data().Id.Class
		}
		if id != 0 {
			if c, ok := ctx.classLike(id); ok {
				if kind, ok := ctx.R.ClassKind(c); ok && kind == sema.KindAnnotationClass {
					r.Report(source, "CALLABLE_REFERENCE_TO_ANNOTATION_CONSTRUCTOR")
				}
			}
		}
	}
	sig := SignatureOfCallable(callable)
	if sig == nil {
		sig = &sema.Signature{}
	}
	isExtensionMember := callable.Kind() != sema.CallableConstructor && sig.Receiver != 0 && callable.Data().DispatchClass != 0
	if isExtensionMember && resolver.CallableVisibility(ctx.R, callable) != sema.LocalVisibility {
		r.Report(source, "EXTENSION_IN_CLASS_REFERENCE_NOT_ALLOWED", resolver.DeclarationName(resolver.CallableSym(callable)))
	}
	if len(sig.ContextParameters) > 0 && supports(ctx, FeatureContextParameters) && !supports(ctx, FeatureCallableReferencesToContextual) {
		r.Report(source, "CALLABLE_REFERENCE_TO_CONTEXTUAL_DECLARATION", resolver.RenderCallableSymbol(ctx.R, ctx.Session, callable))
	}
	if e.Expr.Ty == 0 {
		return
	}
	expanded := fullyExpanded(ctx, e.Expr.Ty).LowerBoundIfFlexible()
	if expanded.Kind() != sema.KClass {
		return
	}
	id := expanded.ClassId()
	if id.Package().String() != "kotlin.reflect" {
		return
	}
	switch id.ShortName().String() {
	case "KMutableProperty0", "KMutableProperty1", "KMutableProperty2":
	default:
		return
	}
	if t, ok := callable.Data().ReturnType.Get(); ok && ts.HasCapture(t) {
		r.Report(source, "MUTABLE_PROPERTY_WITH_CAPTURED_TYPE")
	}
}

// inconsistentOperatorFromJavaCallChecker is FirJvmInconsistentOperatorFromJavaCallChecker.
func inconsistentOperatorFromJavaCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok || k.Origin != hir.OriginOperator {
		return
	}
	symbol := resolvedCallable(*e)
	if symbol == 0 || symbol.Kind() != sema.CallableFunction || symbol.Name().String() != "contains" {
		return
	}
	sig := SignatureOfCallable(symbol)
	if sig == nil || len(sig.ValueParameters) != 1 {
		return
	}
	p := sig.ValueParameters[0].Type.LowerBoundIfFlexible()
	if p.Kind() != sema.KClass || p.ClassId() != sema.StandardClassIDs().Any {
		return
	}
	var source sema.Source
	switch k.Callee.Kind {
	case hir.RefResolvedNamed:
		source = k.Callee.Source
	case hir.RefResolvedError:
		if k.Callee.ResolvedError == nil {
			return
		}
		source = k.Callee.ResolvedError.Source
	default:
		return
	}
	var visited []sema.CallableSymbol
	checkConcurrentHashMapContains(ctx, symbol, source, &visited, r)
}

func checkConcurrentHashMapContains(ctx *Context, symbol sema.CallableSymbol, source sema.Source, visited *[]sema.CallableSymbol, r *Reporter) bool {
	if slices.Contains(*visited, symbol) {
		return false
	}
	*visited = append(*visited, symbol)
	id := memberscope.OriginalOrSelf(symbol).Data().Id
	if id.Name.String() == "contains" && id.Class != 0 && id.Class == sema.ParseClassId("java/util/concurrent/ConcurrentHashMap") {
		r.Report(source, "CONCURRENT_HASH_MAP_CONTAINS_OPERATOR_ERROR")
		return true
	}
	classId := memberscope.ContainingClassLookupTag(symbol)
	if classId == 0 {
		return false
	}
	class, ok := ctx.classLike(classId)
	phase := ctx.Bodies.Phase()
	if !ok || phase == nil {
		return false
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	for _, o := range memberscope.GetDirectOverriddenSafe(scope, symbol) {
		if o.Kind() == sema.CallableFunction && checkConcurrentHashMapContains(ctx, o, source, visited, r) {
			return true
		}
	}
	return false
}
