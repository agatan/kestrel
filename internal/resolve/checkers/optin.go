package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/opt_in (kotlinc 2.4.21
// FirOptInUsageAccessChecker, FirOptInUsageQualifierChecker, FirOptInEnumEntryChecker,
// FirOptInUsageTypeRefChecker, FirOptInAnnotationCallChecker, FirOptInMarkedDeclarationChecker,
// FirOptInAnnotationClassChecker and the override experimentalities of FirOverrideChecker).

import (
	"fmt"
	"slices"
	"strconv"
	"strings"
	"unicode"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// experimentality is Experimentality.
type experimentality struct {
	marker        sema.ClassId
	isError       bool
	message       string
	hasMessage    bool
	fromSupertype bool
	// supertypeName is not part of equality upstream.
	supertypeName sema.Name
}

func (e experimentality) equal(o experimentality) bool {
	return e.marker == o.marker && e.isError == o.isError && e.hasMessage == o.hasMessage && e.message == o.message && e.fromSupertype == o.fromSupertype
}

func addExperimentality(out *[]experimentality, e experimentality) {
	for _, x := range *out {
		if x.equal(e) {
			return
		}
	}
	*out = append(*out, e)
}

type optInKey struct {
	c          sema.CallableSymbol
	fromSetter bool
}

var subclassOptInRequiredClassId = sema.ParseClassId("kotlin/SubclassOptInRequired")

func classAnnotations(c sema.ClassSymbol) []sema.AnnotationValue {
	as, _ := c.Data().Annotations.Get()
	return as
}

func callableAnnotations(c sema.CallableSymbol) []sema.AnnotationValue {
	as, _ := c.Data().Annotations.Get()
	return as
}

// referencedCallableExperimentalities is callableExperimentalities of a referenced callable,
// memoized per file.
func referencedCallableExperimentalities(ctx *Context, c sema.CallableSymbol, fromSetter bool) []experimentality {
	key := optInKey{c, fromSetter}
	if r, ok := ctx.optIn[key]; ok {
		return r
	}
	var out []experimentality
	visited := ctx.takeVisited()
	callableExperimentalities(ctx, c, fromSetter, &out, visited)
	ctx.putVisited(visited)
	if ctx.optIn == nil {
		ctx.optIn = map[optInKey][]experimentality{}
	}
	ctx.optIn[key] = out
	return out
}

// markerExperimentality is loadExperimentalityForMarkerAnnotation.
func markerExperimentality(ctx *Context, marker sema.ClassId) (experimentality, bool) {
	class, ok := ctx.classLike(marker)
	if !ok {
		return experimentality{}, false
	}
	for _, a := range classAnnotations(class) {
		if a.ClassId != requiresOptInClassId {
			continue
		}
		e := experimentality{marker: marker, isError: true}
		for _, x := range a.Arguments {
			switch x.Name.String() {
			case "level":
				if x.Value.Kind == sema.ConstEnum && x.Value.Name.String() == "WARNING" {
					e.isError = false
				}
			case "message":
				if x.Value.Kind == sema.ConstString && !e.hasMessage {
					e.message, e.hasMessage = x.Value.S, true
				}
			}
		}
		return e, true
	}
	return experimentality{}, false
}

func addFromAnnotations(ctx *Context, annotations []sema.AnnotationValue, out *[]experimentality) {
	for _, a := range annotations {
		if e, ok := markerExperimentality(ctx, a.ClassId); ok {
			addExperimentality(out, e)
		}
	}
}

// addFromType is ConeKotlinType.addExperimentalities.
func addFromType(ctx *Context, t sema.TypeId, out *[]experimentality, visited *[]resolver.Sym) {
	if a := t.Attrs(); a != nil && a.Abbreviation != 0 {
		t = a.Abbreviation
	}
	t = t.LowerBoundIfFlexible()
	id := t.ClassId()
	if id == 0 {
		return
	}
	if c, ok := ctx.classLike(id); ok {
		classExperimentalities(ctx, c, out, visited)
	}
	for _, a := range fullyExpanded(ctx, t).TypeArguments() {
		if x, ok := a.TypeOrNone(); ok {
			addFromType(ctx, x, out, visited)
		}
	}
}

func classExperimentalities(ctx *Context, c sema.ClassSymbol, out *[]experimentality, visited *[]resolver.Sym) {
	s := resolver.ClassSym(c)
	if slices.Contains(*visited, s) {
		return
	}
	*visited = append(*visited, s)
	if outer, ok := c.ClassId().Outer(); ok {
		if o, ok := ctx.classLike(outer); ok {
			classExperimentalities(ctx, o, out, visited)
		}
	}
	addFromAnnotations(ctx, classAnnotations(c), out)
}

// subclassOptInMarkers are the marker classes of the @SubclassOptInRequired annotations.
func subclassOptInMarkers(annotations []sema.AnnotationValue) []sema.ClassId {
	var out []sema.ClassId
	for _, a := range annotations {
		if a.ClassId != subclassOptInRequiredClassId {
			continue
		}
		for _, x := range a.Arguments {
			switch x.Value.Kind {
			case sema.ConstClass:
				if id := x.Value.Type.ClassId(); id != 0 {
					out = append(out, id)
				}
			case sema.ConstArray:
				for _, v := range x.Value.Array {
					if v.Kind == sema.ConstClass {
						if id := v.Type.ClassId(); id != 0 {
							out = append(out, id)
						}
					}
				}
			}
		}
	}
	return out
}

// classExperimentalitiesFromSupertype is loadExperimentalitiesFromSupertype.
func classExperimentalitiesFromSupertype(ctx *Context, c sema.ClassSymbol, out *[]experimentality, visited *[]resolver.Sym) {
	firstVisit := !slices.Contains(*visited, resolver.ClassSym(c))
	classExperimentalities(ctx, c, out, visited)
	if !firstVisit {
		return
	}
	for _, marker := range subclassOptInMarkers(classAnnotations(c)) {
		if e, ok := markerExperimentality(ctx, marker); ok {
			e.fromSupertype = true
			addExperimentality(out, e)
		}
	}
}

func isSubclassOptInApplicable(ctx *Context, class sema.ClassSymbol) bool {
	k, ok := ctx.R.ClassKind(class)
	if !ok || k == sema.KindEnumClass || k == sema.KindObject || k == sema.KindAnnotationClass {
		return false
	}
	st := ctx.R.ClassStatus(class)
	return st.Modality != sema.Final && st.Modality != sema.Sealed && !st.Has(sema.StatusFunInterface) && !class.ClassId().IsLocal()
}

// callableExperimentalities is loadExperimentalities of a callable.
func callableExperimentalities(ctx *Context, c sema.CallableSymbol, fromSetter bool, out *[]experimentality, visited *[]resolver.Sym) {
	// The types are those of the (substitution override) symbol the reference resolved to: the
	// return type of `Iterator<C>.next` is C. The rest is declared on the original.
	typed := c
	c = memberscope.OriginalOrSelf(c)
	s := resolver.CallableSym(c)
	if slices.Contains(*visited, s) {
		return
	}
	*visited = append(*visited, s)
	d := c.Data()
	td := typed.Data()
	sig, hasSig := td.Signature.Get()
	if c.Kind() == sema.CallableConstructor {
		owner := calls.TypeAliasOfConstructor(c)
		if owner == 0 && d.DispatchClass != 0 {
			owner, _ = ctx.classLike(d.DispatchClass)
		}
		if owner != 0 {
			classExperimentalities(ctx, owner, out, visited)
		}
	} else {
		if t, ok := td.ReturnType.Get(); ok {
			addFromType(ctx, t, out, visited)
		}
		if hasSig && sig != nil && sig.Receiver != 0 {
			addFromType(ctx, sig.Receiver, out, visited)
		}
	}
	if (c.Kind() == sema.CallableFunction || c.Kind() == sema.CallableConstructor) && hasSig && sig != nil {
		for _, p := range sig.ValueParameters {
			addFromType(ctx, p.Type, out, visited)
		}
	}
	if c.Kind() == sema.CallableFunction {
		if property := componentProperty(ctx, c); property != 0 {
			callableExperimentalities(ctx, property, false, out, visited)
		}
	}
	if fromSetter {
		if acc, ok := d.Accessors.Get(); ok && acc.Setter != 0 {
			callableExperimentalities(ctx, acc.Setter, false, out, visited)
		}
	}
	addFromAnnotations(ctx, callableAnnotations(c), out)
}

// componentProperty is the declared property of a data class componentN function.
func componentProperty(ctx *Context, c sema.CallableSymbol) sema.CallableSymbol {
	rest, ok := strings.CutPrefix(c.Name().String(), "component")
	if !ok {
		return 0
	}
	index, err := strconv.ParseUint(rest, 10, 64)
	if err != nil || index == 0 {
		return 0
	}
	dc := c.Data().DispatchClass
	if dc == 0 {
		return 0
	}
	class, ok := ctx.classLike(dc)
	if !ok || !ctx.R.ClassStatus(class).Has(sema.StatusData) {
		return 0
	}
	if k, ok := ctx.R.ClassKind(class); !ok || k != sema.KindClass {
		return 0
	}
	primary := primaryConstructorOf(ctx, class)
	if primary == 0 {
		return 0
	}
	sig, ok := primary.Data().Signature.Get()
	if !ok || sig == nil || int(index) > len(sig.ValueParameters) {
		return 0
	}
	name := sig.ValueParameters[index-1].Name
	members, ok := class.Data().Members.Get()
	if !ok || members == nil {
		return 0
	}
	for _, m := range members.Callables[name] {
		if m.Kind() == sema.CallableProperty && m.Data().DispatchClass == class.ClassId() {
			return m
		}
	}
	return 0
}

// annotationsAccept: annotations opt in to marker (@Marker or @OptIn(Marker::class)).
func annotationsAccept(annotations []sema.AnnotationValue, marker sema.ClassId) bool {
	for _, a := range annotations {
		if a.ClassId == marker {
			return true
		}
		if a.ClassId != optInClassId {
			continue
		}
		for _, x := range a.Arguments {
			switch x.Value.Kind {
			case sema.ConstClass:
				if x.Value.Type.ClassId() == marker {
					return true
				}
			case sema.ConstArray:
				for _, v := range x.Value.Array {
					if v.Kind == sema.ConstClass && v.Type.ClassId() == marker {
						return true
					}
				}
			}
		}
	}
	return false
}

// isExperimentalityAcceptable is isExperimentalityAcceptableInContext.
func isExperimentalityAcceptable(ctx *Context, arena *Arena, e experimentality) bool {
	fq := e.marker.FqName().String()
	if ctx.Settings.OptedIn(fq) {
		return true
	}
	for i := range ctx.ContainingDeclarations {
		c := &ctx.ContainingDeclarations[i]
		var annotations []sema.AnnotationValue
		switch c.Symbol.Kind {
		case resolver.DeclCallable:
			annotations = callableAnnotations(c.Symbol.Callable)
		case resolver.DeclClass:
			annotations = classAnnotations(c.Symbol.Class)
		}
		if annotationsAccept(annotations, e.marker) || (e.fromSupertype && slices.Contains(subclassOptInMarkers(annotations), e.marker)) {
			return true
		}
		for _, a := range c.Decl.Annotations {
			if annotationCallAccepts(ctx, c.Arena.Expr(a), e.marker) {
				return true
			}
		}
		if s := c.Decl.Source; s.Kind == sema.SrcDesugared && (s.D == sema.DDataClassComponentFunction || s.D == sema.DDataClassCopyFunction || s.D == sema.DClassDelegationField) {
			return true
		}
	}
	for _, a := range ctx.File.FileAnnotations {
		if annotationCallAccepts(ctx, ctx.File.Arena.Expr(a), e.marker) {
			return true
		}
	}
	if arena != nil {
		for _, x := range ctx.containingExprs {
			for _, a := range arena.ExprAnnotations(x) {
				if annotationCallAccepts(ctx, arena.Expr(a), e.marker) {
					return true
				}
			}
		}
	}
	return false
}

// annotationCallAccepts: an annotation call is @Marker or @OptIn(Marker::class).
func annotationCallAccepts(ctx *Context, call *hir.Expr, marker sema.ClassId) bool {
	k, ok := call.Kind.(*hir.AnnotationCall)
	if !ok {
		return false
	}
	var class sema.ClassId
	if k.Resolved != nil {
		class = k.Resolved.Ty.ClassId()
	}
	nameIs := func(id sema.ClassId) bool {
		if class != 0 {
			return class == id
		}
		return k.Callee == id.ShortName()
	}
	if nameIs(marker) {
		return true
	}
	if !nameIs(optInClassId) {
		return false
	}
	src := call.Source
	if src.Src.IsNone() {
		src = k.CalleeSource
	}
	if src.Src.IsNone() || ctx.Tree == nil {
		return false
	}
	text := ctx.Tree.Str(syntax.NodeID(src.Src))
	short := marker.ShortName().String()
	fq := marker.FqName().String()
	for _, t := range strings.FieldsFunc(text, func(c rune) bool {
		return !(unicode.IsLetter(c) || unicode.IsDigit(c) || c == '_' || c == '.' || c == ':')
	}) {
		if n, ok := strings.CutSuffix(t, "::class"); ok && (n == short || strings.HasSuffix(n, "."+short) || n == fq) {
			return true
		}
	}
	return false
}

func reportExperimentalities(ctx *Context, arena *Arena, es []experimentality, source hir.Source, r *Reporter) {
	reportNotAcceptedExperimentalities(ctx, arena, es, source, false, r)
}

// reportNotAcceptedExperimentalities is reportNotAcceptedExperimentalities.
func reportNotAcceptedExperimentalities(ctx *Context, arena *Arena, es []experimentality, source hir.Source, errorsAsDeprecationWarnings bool, r *Reporter) {
	for _, e := range es {
		if isExperimentalityAcceptable(ctx, arena, e) {
			continue
		}
		fq := e.marker.FqName().String()
		verb := "should"
		if e.isError {
			verb = "must"
		}
		hasText := e.hasMessage && strings.TrimSpace(e.message) != ""
		if e.fromSupertype {
			const prefix = "This class or interface requires opt-in to be implemented"
			applicable := false
			if n := len(ctx.ContainingDeclarations); n > 0 && ctx.ContainingDeclarations[n-1].Symbol.Kind == resolver.DeclClass {
				applicable = isSubclassOptInApplicable(ctx, ctx.ContainingDeclarations[n-1].Symbol.Class)
			}
			var message string
			switch {
			case hasText:
				message = prefix + ": " + e.message
			case applicable:
				message = fmt.Sprintf("%s. Its usage %s be marked with '@%s', '@OptIn(%s::class)' or '@SubclassOptInRequired(%s::class)'", prefix, verb, fq, fq, fq)
			default:
				message = fmt.Sprintf("%s. Its usage %s be marked with '@%s' or '@OptIn(%s::class)'", prefix, verb, fq, fq)
			}
			factory := "OPT_IN_TO_INHERITANCE"
			if e.isError {
				factory = "OPT_IN_TO_INHERITANCE_ERROR"
			}
			r.Report(source, factory, fq, message)
			continue
		}
		deprecation := e.isError && errorsAsDeprecationWarnings
		var message string
		switch {
		case hasText:
			message = e.message
		case deprecation:
			message = fmt.Sprintf("This declaration needs opt-in. Its usage %s be marked with '@%s' or '@OptIn(%s::class)'. This will become an error in future releases", verb, fq, fq)
		default:
			message = fmt.Sprintf("This declaration needs opt-in. Its usage %s be marked with '@%s' or '@OptIn(%s::class)'", verb, fq, fq)
		}
		factory := "OPT_IN_USAGE"
		if e.isError && !deprecation {
			factory = "OPT_IN_USAGE_ERROR"
		}
		r.Report(source, factory, fq, message)
	}
}

// optInUsageAccessChecker is FirOptInUsageAccessChecker.
func optInUsageAccessChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if s := e.Expr.Source; s.Kind == sema.SrcDesugared && (s.D == sema.DDataClassComponentFunction || s.D == sema.DDataClassCopyFunction || s.D == sema.DPropertyFromParameter) {
		return
	}
	if n := len(ctx.containingExprs); n >= 2 {
		if a, ok := e.Arena.Expr(ctx.containingExprs[n-2]).Kind.(*hir.Assignment); ok && a.LValue == e.Id {
			return
		}
	}
	arena := &e.Arena
	var callee *hir.Reference
	var resolved *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee, resolved = &k.Callee, k.Resolved
	case *hir.Call:
		callee, resolved = &k.Callee, k.Resolved
	case *hir.CallableReference:
		callee, resolved = &k.Callee, k.Resolved
	case *hir.ComponentCall:
		callee, resolved = &k.Callee, k.Resolved
	case *hir.Assignment:
		lvalue := e.at(k.LValue)
		q, ok := lvalue.Expr.Kind.(*hir.QualifiedAccess)
		if !ok {
			return
		}
		s, ok := resolvedSymbolOf(&q.Callee)
		if !ok || s.Kind != hir.SymCallable {
			return
		}
		reportExperimentalities(ctx, arena, referencedCallableExperimentalities(ctx, s.Callable, true), lvalue.Expr.Source, r)
		return
	case *hir.DelegatedConstructorCall:
		s, ok := resolvedSymbolOf(&k.Callee)
		if !ok || s.Kind != hir.SymCallable {
			return
		}
		c := s.Callable
		var out []experimentality
		fromEnum := false
		if dc := c.Data().DispatchClass; dc != 0 {
			if class, ok := ctx.classLike(dc); ok {
				kind, ok := ctx.R.ClassKind(class)
				fromEnum = ok && kind == sema.KindEnumClass
			}
		}
		if fromEnum {
			visited := ctx.takeVisited()
			callableExperimentalities(ctx, c, false, &out, visited)
			ctx.putVisited(visited)
		} else {
			addFromAnnotations(ctx, callableAnnotations(c), &out)
		}
		reportExperimentalities(ctx, arena, out, k.CalleeSource, r)
		return
	default:
		return
	}
	if callee.Kind == hir.RefBoundThis {
		// FirThisReceiverExpression (explicit or implicit): the class of the receiver
		// parameter's type.
		reportThisReceiverExperimentalities(ctx, e, callee, r)
		return
	}
	symbol, ok := resolvedSymbolOf(callee)
	if !ok {
		return
	}
	var fromTypeArguments []experimentality
	if resolved != nil {
		for _, a := range resolved.TypeArguments {
			if t, ok := a.TypeOrNone(); ok {
				visited := ctx.takeVisited()
				addFromType(ctx, t, &fromTypeArguments, visited)
				ctx.putVisited(visited)
			}
		}
	}
	switch s := symbol; s.Kind {
	case hir.SymCallable:
		out := slices.Clone(referencedCallableExperimentalities(ctx, s.Callable, false))
		for _, x := range fromTypeArguments {
			addExperimentality(&out, x)
		}
		if _, ok := e.Expr.Kind.(*hir.QualifiedAccess); ok {
			if field := accessedExplicitField(ctx, callee); field != 0 {
				visited := ctx.takeVisited()
				callableExperimentalities(ctx, field, false, &out, visited)
				ctx.putVisited(visited)
			}
		}
		reportExperimentalities(ctx, arena, out, e.Expr.Source, r)
	case hir.SymClass:
		var out []experimentality
		visited := ctx.takeVisited()
		classExperimentalities(ctx, s.Class, &out, visited)
		ctx.putVisited(visited)
		reportExperimentalities(ctx, arena, out, e.Expr.Source, r)
	}
}

// accessedExplicitField is the field of loadExperimentalitiesFromExplicitField: the explicit backing
// field a property access reads (tryAccessExplicitFieldSymbol).
func accessedExplicitField(ctx *Context, callee *hir.Reference) sema.CallableSymbol {
	if callee.Kind != hir.RefResolvedNamed || callee.ResolvedSymbol.Kind != hir.SymCallable ||
		callee.ResolvedKind.Kind != hir.RefPropertyWithExplicitBackingField || !callee.ResolvedKind.HasVisibleBackingField {
		return 0
	}
	if ctx.InlineFunction != 0 && !ctx.InlineBodySuppressed {
		return 0
	}
	property := callee.ResolvedSymbol.Callable
	if !isEffectivelyFinal(ctx, property, memberscope.Status(property).Modality) {
		return 0
	}
	return memberscope.ExplicitBackingFieldOf(ctx.Bodies.Phase().ScopeSession(ctx.Session).Env, property)
}

// optInUsageQualifierChecker is FirOptInUsageQualifierChecker.
func optInUsageQualifierChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.ResolvedQualifierExpr)
	if !ok || k.Q.Symbol == 0 {
		return
	}
	q := k.Q
	symbol := q.Symbol
	visited := ctx.takeVisited()
	var all []experimentality
	classExperimentalities(ctx, symbol, &all, visited)
	hard := len(all)
	if q.AccessedObject != 0 && q.ResolvedToCompanionObject {
		classExperimentalities(ctx, q.AccessedObject, &all, visited)
	}
	ctx.putVisited(visited)
	source := e.Expr.Source
	if source.Src.IsNone() {
		n := len(ctx.containingExprs)
		if n < 2 {
			return
		}
		source = e.Arena.Expr(ctx.containingExprs[n-2]).Source
	}
	arena := &e.Arena
	reportExperimentalities(ctx, arena, all[:hard], source, r)
	if len(all) > hard {
		recentlyFixed := func() bool {
			if e.Arena.Body == 0 {
				return false
			}
			for _, x := range q.NonFatalDiagnostics {
				if c := ctx.Bodies.Cone(e.Arena.Body, x); c != nil && c.Kind == body.ConeResolvedToCompanionObjectWasRecentlyFixed {
					return true
				}
			}
			return false
		}
		asWarnings := !supports(ctx, FeatureReportOptInUsageOnCompanionObjectAccesses) || (!supports(ctx, FeatureReportDeprecatedCompanionInDelegation) && recentlyFixed())
		reportNotAcceptedExperimentalities(ctx, arena, all[hard:], source, asWarnings, r)
	}
	var parent *ExprNode
	for i := len(ctx.containingExprs) - 2; i >= 0; i-- {
		p := e.at(ctx.containingExprs[i])
		var res *hir.ResolvedAccess
		switch pk := p.Expr.Kind.(type) {
		case *hir.QualifiedAccess:
			res = pk.Resolved
		case *hir.Call:
			res = pk.Resolved
		}
		if res != nil && res.DispatchReceiver == e.Id {
			parent = &p
			break
		}
	}
	if parent == nil {
		return
	}
	for c, ok := symbol, true; ok; {
		inside := false
		for _, d := range ctx.ContainingDeclarations {
			if d.Symbol.Kind == resolver.DeclClass && d.Symbol.Class == c {
				inside = true
			}
		}
		if isExperimentalMarker(c) && !inside {
			r.Report(parent.Expr.Source, "OPT_IN_MARKER_CAN_ONLY_BE_USED_AS_ANNOTATION_OR_ARGUMENT_IN_OPT_IN")
		}
		outer, has := c.ClassId().Outer()
		if !has {
			break
		}
		c, ok = ctx.classLike(outer)
	}
}

// optInEnumEntryChecker is FirOptInEnumEntryChecker.
func optInEnumEntryChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.EnumEntryDecl)
	if !ok || k.Initializer != nil {
		return
	}
	c, ok := d.Callable()
	if !ok || c.Data().DispatchClass == 0 {
		return
	}
	class, ok := ctx.classLike(c.Data().DispatchClass)
	if !ok {
		return
	}
	primary := primaryConstructorOf(ctx, class)
	if primary == 0 {
		return
	}
	var out []experimentality
	addFromAnnotations(ctx, callableAnnotations(primary), &out)
	if !supports(ctx, FeatureCheckOptInOnPureEnumEntries) {
		for i := range out {
			out[i].isError = false
		}
	}
	reportExperimentalities(ctx, &d.Arena, out, d.Decl.Source, r)
}

// checkOverriddenExperimentalities is FirOverrideChecker.checkOverriddenExperimentalities.
func checkOverriddenExperimentalities(ctx *Context, a Arena, member sema.CallableSymbol, decl, classDecl *hir.Decl, class sema.ClassSymbol, overridden []sema.CallableSymbol, r *Reporter) {
	var out []experimentality
	for _, o := range overridden {
		unwrapped := []sema.CallableSymbol{o}
		if memberscope.IsIntersectionOverride(o) {
			unwrapped = o.Data().Intersections
		}
		for _, x := range unwrapped {
			var className sema.Name
			if id := x.Data().Id.Class; id != 0 {
				className = id.ShortName()
			}
			for _, an := range callableAnnotations(x) {
				if e, ok := markerExperimentality(ctx, an.ClassId); ok {
					e.supertypeName = className
					addExperimentality(&out, e)
				}
			}
		}
	}
	if len(out) == 0 {
		return
	}
	var parameter *hir.Decl
	if p, ok := decl.Kind.(*hir.PropertyDecl); ok && p.FromParameter != 0 {
		parameter = a.Decl(p.FromParameter)
	}
	callAccepts := func(annotations []sema.ExprId, marker sema.ClassId) bool {
		for _, x := range annotations {
			if annotationCallAccepts(ctx, a.Expr(x), marker) {
				return true
			}
		}
		return false
	}
	for _, e := range out {
		own := annotationsAccept(callableAnnotations(member), e.marker) || callAccepts(decl.Annotations, e.marker) ||
			(parameter != nil && callAccepts(parameter.Annotations, e.marker)) ||
			decl.Source.IsDesugared(sema.DDataClassComponentFunction) || decl.Source.IsDesugared(sema.DDataClassCopyFunction)
		inClass := annotationsAccept(classAnnotations(class), e.marker) || callAccepts(classDecl.Annotations, e.marker)
		if own || inClass || isExperimentalityAcceptable(ctx, &a, e) {
			continue
		}
		fq := e.marker.FqName().String()
		verb := "should"
		if e.isError {
			verb = "must"
		}
		supertype := "???"
		if e.supertypeName != 0 {
			supertype = e.supertypeName.String()
		}
		markerMessage := ""
		if e.hasMessage && strings.TrimSpace(e.message) != "" {
			if strings.HasSuffix(e.message, ".") {
				markerMessage = e.message + " "
			} else {
				markerMessage = e.message + ". "
			}
		}
		message := fmt.Sprintf("Base declaration of supertype '%s' needs opt-in. %sThe declaration override %s be annotated with '@%s' or '@OptIn(%s::class)'", supertype, markerMessage, verb, fq, fq)
		factory := "OPT_IN_OVERRIDE"
		if e.isError {
			factory = "OPT_IN_OVERRIDE_ERROR"
		}
		r.Report(decl.Source, factory, fq, message)
	}
}

// optInUsageTypeRefChecker is FirOptInUsageTypeRefChecker.
func optInUsageTypeRefChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	if !t.TypeRef.Source.IsReal() || t.Ty == 0 {
		return
	}
	ty := t.Ty
	if n := len(ctx.ContainingDeclarations); n > 0 && !t.Nested {
		c := ctx.ContainingDeclarations[n-1]
		if vp, ok := c.Decl.Kind.(*hir.ValueParameterDecl); ok && vp.IsVararg && vp.TypeRef == t.Id && c.Symbol.Kind == resolver.DeclCallable {
			if rt, ok := c.Symbol.Callable.Data().ReturnType.Get(); ok {
				ty = rt
			}
		}
	}
	expanded := fullyExpanded(ctx, ty).LowerBoundIfFlexible()
	expandedAbbreviated := false
	if a := expanded.Attrs(); a != nil && a.Abbreviation != 0 {
		ty, expandedAbbreviated = a.Abbreviation, true
	}
	ty = ty.LowerBoundIfFlexible()
	id := ty.ClassId()
	if id == 0 {
		return
	}
	c, ok := ctx.classLike(id)
	if !ok {
		return
	}
	processed := c
	if expandedAbbreviated {
		if eid := expanded.ClassId(); eid != 0 {
			if k, ok := ctx.classLike(eid); ok {
				processed = k
			}
		}
	}
	isAnnotationType := false
	if n := len(ctx.callsOrAssignments); n > 0 && ctx.callsOrAssignments[n-1].Body == t.Arena.Body {
		if ac, ok := t.Arena.Expr(ctx.callsOrAssignments[n-1].Expr).Kind.(*hir.AnnotationCall); ok && ac.TypeRef == t.Id {
			isAnnotationType = true
		}
	}
	if !isAnnotationType {
		classId := processed.ClassId()
		if classId == requiresOptInClassId || classId == optInClassId {
			r.Report(t.TypeRef.Source, "OPT_IN_CAN_ONLY_BE_USED_AS_ANNOTATION")
		} else if isExperimentalMarker(processed) {
			r.Report(t.TypeRef.Source, "OPT_IN_MARKER_CAN_ONLY_BE_USED_AS_ANNOTATION_OR_ARGUMENT_IN_OPT_IN")
		} else if user, ok := t.TypeRef.Kind.(*hir.UserTypeRef); ok {
			for outer, has := processed.ClassId().Outer(); has; {
				o, found := ctx.classLike(outer)
				if !found {
					break
				}
				named := false
				for _, p := range user.Qualifier {
					named = named || p.Name == o.ClassId().ShortName()
				}
				if named && isExperimentalMarker(o) {
					r.Report(t.TypeRef.Source, "OPT_IN_MARKER_CAN_ONLY_BE_USED_AS_ANNOTATION_OR_ARGUMENT_IN_OPT_IN")
				}
				outer, has = o.ClassId().Outer()
			}
		}
	}
	isSupertypeRef := false
	if n := len(ctx.ContainingDeclarations); n > 0 {
		k := ctx.ContainingDeclarations[n-1]
		if cd, ok := k.Decl.Kind.(*hir.ClassDecl); ok && k.Arena.Body == t.Arena.Body && slices.Contains(cd.SuperTypes, t.Id) {
			isSupertypeRef = true
		}
	}
	var out []experimentality
	load := classExperimentalities
	if isSupertypeRef {
		load = classExperimentalitiesFromSupertype
	}
	visited := ctx.takeVisited()
	load(ctx, c, &out, visited)
	ctx.putVisited(visited)
	if expandedAbbreviated {
		if eid := expanded.ClassId(); eid != 0 {
			if k, ok := ctx.classLike(eid); ok {
				visited := ctx.takeVisited()
				load(ctx, k, &out, visited)
				ctx.putVisited(visited)
			}
		}
	}
	for _, a := range ty.TypeArguments() {
		if x, ok := a.TypeOrNone(); ok {
			visited := ctx.takeVisited()
			addFromType(ctx, x, &out, visited)
			ctx.putVisited(visited)
		}
	}
	reportExperimentalities(ctx, &t.Arena, out, t.TypeRef.Source, r)
}

// optInAnnotationCallChecker is FirOptInAnnotationCallChecker.
func optInAnnotationCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.AnnotationCall)
	if !ok {
		return
	}
	t := AnnotationClass(ctx, e.Arena, e.Id)
	if t == 0 || t.ClassId() == 0 {
		return
	}
	classId := t.ClassId()
	isOptIn := classId == optInClassId
	if !isOptIn && classId != subclassOptInRequiredClassId {
		return
	}
	if isOptIn && len(k.Arguments) == 0 {
		r.Report(e.Expr.Source, "OPT_IN_WITHOUT_ARGUMENTS")
		return
	}
	if !isOptIn {
		if n := len(ctx.containingExprs); n >= 2 {
			annotated := ctx.containingExprs[n-2]
			if _, ok := e.Arena.Expr(annotated).Kind.(*hir.AnonymousObjectExpr); ok && slices.Contains(e.Arena.ExprAnnotations(annotated), e.Id) {
				r.Report(e.Expr.Source, "SUBCLASS_OPT_IN_INAPPLICABLE", "final class")
				return
			}
		}
		if n := len(ctx.ContainingDeclarations); n > 0 && ctx.ContainingDeclarations[n-1].Symbol.Kind == resolver.DeclClass {
			class := ctx.ContainingDeclarations[n-1].Symbol.Class
			if class.Data().Like.Tag == sema.LikeClass {
				kind, hasKind := ctx.R.ClassKind(class)
				representation := "class"
				if hasKind {
					switch kind {
					case sema.KindInterface:
						representation = "interface"
					case sema.KindEnumClass:
						representation = "enum class"
					case sema.KindEnumEntry:
						representation = "enum entry"
					case sema.KindAnnotationClass:
						representation = "annotation class"
					case sema.KindObject:
						representation = "object"
					}
				}
				st := ctx.R.ClassStatus(class)
				message := ""
				switch {
				case hasKind && (kind == sema.KindEnumClass || kind == sema.KindObject || kind == sema.KindAnnotationClass):
					message = representation
				case st.Modality == sema.Final:
					message = "final " + representation
				case st.Modality == sema.Sealed:
					message = "sealed " + representation
				case st.Has(sema.StatusFunInterface):
					message = "fun interface"
				case class.ClassId().IsLocal():
					message = "local " + representation
				}
				if message != "" {
					r.Report(e.Expr.Source, "SUBCLASS_OPT_IN_INAPPLICABLE", message)
					return
				}
			}
		}
	}
	var args Arena
	if e.Arena.Body != 0 && e.Arena.Body == k.ArgumentsBody {
		args = e.Arena
	} else if a, _, ok := ctx.Bodies.Resolved(k.ArgumentsBody); ok {
		args = Arena{A: a, Body: k.ArgumentsBody}
	} else {
		return
	}
	var literals []sema.ExprId
	var stack []sema.ExprId
	for i := len(k.Arguments) - 1; i >= 0; i-- {
		stack = append(stack, k.Arguments[i].Expr)
	}
	pushRev := func(ids []sema.ExprId) {
		for i := len(ids) - 1; i >= 0; i-- {
			stack = append(stack, ids[i])
		}
	}
	for len(stack) > 0 {
		x := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		switch ak := args.Expr(x).Kind.(type) {
		case *hir.GetClass:
			literals = append(literals, x)
		case *hir.CollectionLiteral:
			pushRev(ak.Elements)
		case *hir.VarargArguments:
			pushRev(ak.Arguments)
		case *hir.Call:
			for i := len(ak.Arguments) - 1; i >= 0; i-- {
				stack = append(stack, ak.Arguments[i].Expr)
			}
		}
	}
	for _, x := range literals {
		literal := args.Expr(x)
		if literal.Ty == 0 {
			continue
		}
		targs := literal.Ty.TypeArguments()
		if len(targs) == 0 {
			continue
		}
		argument, ok := targs[0].TypeOrNone()
		if !ok {
			continue
		}
		marker := fullyExpanded(ctx, argument).ClassId()
		if marker == 0 {
			continue
		}
		class, ok := ctx.classLike(marker)
		if !ok || class.Data().Like.Tag != sema.LikeClass {
			continue
		}
		if _, isMarker := markerExperimentality(ctx, marker); isMarker {
			continue
		}
		factory := "SUBCLASS_OPT_IN_ARGUMENT_IS_NOT_MARKER"
		if isOptIn {
			factory = "OPT_IN_ARGUMENT_IS_NOT_MARKER"
		}
		r.Report(literal.Source, factory, marker.FqName().String())
	}
}

// isMarkerCall is getAnnotationClassForOptInMarker.
func isMarkerCall(ctx *Context, a Arena, x sema.ExprId) bool {
	t := AnnotationClass(ctx, a, x)
	if t == 0 || t.ClassId() == 0 {
		return false
	}
	c, ok := ctx.classLike(t.ClassId())
	return ok && isExperimentalMarker(c)
}

// isExperimentalMarker: a regular class annotated with @RequiresOptIn.
func isExperimentalMarker(c sema.ClassSymbol) bool {
	if c.Data().Like.Tag != sema.LikeClass {
		return false
	}
	for _, a := range classAnnotations(c) {
		if a.ClassId == requiresOptInClassId {
			return true
		}
	}
	return false
}

// optInMarkedDeclarationChecker is FirOptInMarkedDeclarationChecker.
func optInMarkedDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	wrongTarget := func(a sema.ExprId, target string) {
		r.Report(d.Arena.Expr(a).Source, "OPT_IN_MARKER_ON_WRONG_TARGET", target)
	}
	for _, a := range d.Decl.Annotations {
		if !isMarkerCall(ctx, d.Arena, a) {
			continue
		}
		call, ok := d.Arena.Expr(a).Kind.(*hir.AnnotationCall)
		if !ok {
			continue
		}
		switch k := d.Decl.Kind.(type) {
		case *hir.AccessorDecl:
			if k.IsGetter {
				wrongTarget(a, "getter")
			}
		case *hir.ValueParameterDecl:
			moved := false
			if k.HasValOrVar && call.UseSiteTarget == hir.TargetNone {
				if ts, ok := allowedTargetsOfCall(ctx, d.Arena, a); ok && !slices.Contains(ts, tValueParameter) {
					moved = true
				}
			}
			if !moved {
				wrongTarget(a, "parameter")
			}
		case *hir.PropertyDecl:
			if isLocalPropertyDecl(d.Decl, k) {
				wrongTarget(a, "variable")
			}
		}
		_, isField := d.Decl.Kind.(*hir.BackingFieldDecl)
		if isField || call.UseSiteTarget == hir.TargetPropertyDelegateField {
			wrongTarget(a, "field")
		}
	}
	var receiver *hir.ReceiverParameter
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		receiver = k.Receiver
	case *hir.PropertyDecl:
		receiver = k.Receiver
	}
	if receiver != nil {
		for _, a := range receiver.Annotations {
			if isMarkerCall(ctx, d.Arena, a) {
				wrongTarget(a, "parameter")
			}
		}
	}
}

// optInAnnotationClassChecker is FirOptInAnnotationClassChecker.
func optInAnnotationClassChecker(ctx *Context, d *DeclNode, r *Reporter) {
	class, ok := d.Class()
	if !ok {
		return
	}
	if !slices.ContainsFunc(classAnnotations(class), func(a sema.AnnotationValue) bool { return a.ClassId == requiresOptInClassId }) {
		return
	}
	ids := sema.StandardClassIDs().Annotations
	callOf := func(id sema.ClassId) (sema.ExprId, bool) {
		for _, a := range d.Decl.Annotations {
			if t := AnnotationClass(ctx, d.Arena, a); t != 0 && t.ClassId() == id {
				return a, true
			}
		}
		return 0, false
	}
	if ret, ok := annotationRetention(class); ok && ret == "SOURCE" {
		if a, ok := callOf(ids.Retention); ok {
			r.Report(d.Arena.Expr(a).Source, "OPT_IN_MARKER_WITH_WRONG_RETENTION")
		}
	}
	var wrong []string
	for _, t := range classAllowedTargets(class) {
		switch t {
		case tExpression, tFile, tType, tTypeParameter:
			wrong = append(wrong, t.description())
		}
	}
	if len(wrong) > 0 {
		if a, ok := callOf(ids.Target); ok {
			r.Report(d.Arena.Expr(a).Source, "OPT_IN_MARKER_WITH_WRONG_TARGET", strings.Join(wrong, ", "))
		}
	}
}

// reportThisReceiverExperimentalities is the FirThisReceiverExpression case of
// FirOptInUsageAccessChecker: an implicit receiver is reported on the access it belongs to.
func reportThisReceiverExperimentalities(ctx *Context, e *ExprNode, callee *hir.Reference, r *Reporter) {
	if !callee.BoundThis.HasBound || e.Expr.Ty == 0 {
		return
	}
	t := e.Expr.Ty.LowerBoundIfFlexible()
	if t.Kind() != sema.KClass {
		return
	}
	class, ok := ctx.classLike(t.ClassId())
	if !ok {
		return
	}
	var out []experimentality
	visited := ctx.takeVisited()
	classExperimentalities(ctx, class, &out, visited)
	ctx.putVisited(visited)
	if len(out) == 0 {
		return
	}
	source := e.Expr.Source
	if source.Src.IsNone() {
		n := len(ctx.containingExprs)
		if n < 2 {
			return
		}
		source = e.Arena.Expr(ctx.containingExprs[n-2]).Source
	}
	reportExperimentalities(ctx, &e.Arena, out, source, r)
}

// takeVisited is an empty visited list for an opt-in walk, reusing the one the last walk put
// back; a walk started inside another one gets its own. Pair with putVisited.
func (ctx *Context) takeVisited() *[]resolver.Sym {
	v := ctx.freeVisited
	if v == nil {
		return &[]resolver.Sym{}
	}
	ctx.freeVisited = nil
	*v = (*v)[:0]
	return v
}

func (ctx *Context) putVisited(v *[]resolver.Sym) { ctx.freeVisited = v }
