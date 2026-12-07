package checkers

// @Suppress handling: port of crates/kestrel_resolve/src/checkers/suppression.rs
// (AbstractDiagnosticCollector.getDiagnosticsSuppressedForContainer,
// AbstractDiagnosticCollectorVisitor.addSuppressedDiagnosticsToContext,
// CheckerContext.isDiagnosticSuppressed, the pending reporter's commit semantics and
// FirAnnotationExpressionChecker.checkErrorSuppression of kotlinc 2.4.21).
//
// Upstream, a diagnostic is dropped when the checker context of its element has it suppressed;
// the context accumulates the @Suppress arguments of all enclosing annotation containers.
// Annotation containers enclose their elements syntactically, so here a diagnostic is suppressed
// when an annotation container on the CST path from its element to the file root suppresses it.
// This applies to the diagnostics of all phases of a file in one place.

import (
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

const (
	suppressAllInfos    = "infos"
	suppressAllWarnings = "warnings"
	suppressAllErrors   = "errors"
)

// suppressed are the suppressions of one annotation container.
type suppressed struct{ names []string }

func (s *suppressed) suppresses(factory string) bool {
	// ERROR_SUPPRESSION (a warning about a suppressed error) cannot be suppressed.
	if factory == "ERROR_SUPPRESSION" {
		return false
	}
	all := suppressAllErrors // diagnostics outside the factory table (syntax errors) are errors
	if f, ok := resolver.FindFactory(factory); ok {
		switch f.Severity {
		case resolver.FactoryInfo:
			all = suppressAllInfos
		case resolver.FactoryWarning:
			all = suppressAllWarnings
		}
	}
	return slices.Contains(s.names, all) || slices.Contains(s.names, factory)
}

type suppressName struct {
	name   string
	source sema.Source
}

// suppressCall is a @Suppress annotation call with its literal arguments.
type suppressCall struct {
	source sema.Source
	target hir.AnnotationUseSiteTarget
	names  []suppressName
}

// Suppressions are the suppressions of one file, by annotation container CST node.
type Suppressions struct {
	byContainer map[syntax.NodeID]*suppressed
}

// CollectSuppressions collects the @Suppress annotations of a file (file annotations,
// declarations, type refs and annotated expressions) and reports ERROR_SUPPRESSION on
// suppressed error names.
func CollectSuppressions(r *resolver.Resolver, session sema.SessionId, fileIdx uint32, tree *syntax.Tree, bodies BodyResults, settings *DiagnosticSettings, reporter *Reporter) *Suppressions {
	file := r.Session(session).File(fileIdx)
	suppress := sema.StandardClassIDs().Annotations.Suppress
	var byName map[string]bool
	resolveByName := func(q []sema.Name) bool {
		key := make([]string, len(q))
		for i, n := range q {
			key[i] = n.String()
		}
		k := strings.Join(key, ".")
		v, ok := byName[k]
		if !ok {
			v = resolvesTo(r, session, fileIdx, q, suppress)
			if byName == nil {
				byName = map[string]bool{}
			}
			byName[k] = v
		}
		return v
	}
	// Arguments are constants after the constant evaluation phase (`"A" + "B"`).
	evaluate := func(arena *hir.Body, e sema.ExprId) (string, bool) {
		return resolver.StringConstant(r, session, fileIdx, arena, e)
	}
	isSuppress := func(arena *hir.Body, id sema.ExprId, call *hir.AnnotationCall) bool {
		if call.Resolved != nil {
			t := call.Resolved.Ty
			return t != 0 && t.Kind() == sema.KClass && t.ClassId() == suppress
		}
		// The TYPES phase resolved the annotations of non-local declarations with the scopes of
		// their containing classes: an `annotation class Suppress` nested in one of them is not
		// kotlin.Suppress.
		if arena == &file.Arena {
			if c, ok := r.AnnotationClassOf(session, fileIdx, id); ok {
				return c == suppress
			}
		}
		if u, ok := arena.TypeRef(call.TypeRef).Kind.(*hir.UserTypeRef); ok {
			q := make([]sema.Name, len(u.Qualifier))
			for i, p := range u.Qualifier {
				q[i] = p.Name
			}
			return resolveByName(q)
		}
		return false
	}
	var calls []suppressCall
	// Annotation calls of non-local declarations live in the file arena, their arguments in the
	// ArgumentsBody arenas.
	for i := range file.Arena.Exprs {
		e := &file.Arena.Exprs[i]
		call, ok := e.Kind.(*hir.AnnotationCall)
		if !ok || !isSuppress(&file.Arena, sema.ExprId(i+1), call) {
			continue
		}
		arena := file.Body(call.ArgumentsBody)
		if b, _, ok := bodies.Resolved(call.ArgumentsBody); ok {
			arena = b
		}
		calls = append(calls, suppressCall{e.Source, call.UseSiteTarget, literalArguments(evaluate, arena, e)})
	}
	for i := range file.Bodies {
		id := sema.BodyId(i + 1)
		arena := file.Body(id)
		if b, _, ok := bodies.Resolved(id); ok {
			arena = b
		}
		for j := range arena.Exprs {
			e := &arena.Exprs[j]
			call, ok := e.Kind.(*hir.AnnotationCall)
			if !ok || call.ArgumentsBody != id || !isSuppress(arena, sema.ExprId(j+1), call) {
				continue
			}
			calls = append(calls, suppressCall{e.Source, call.UseSiteTarget, literalArguments(evaluate, arena, e)})
		}
	}
	s := &Suppressions{}
	if len(calls) > 0 {
		s.byContainer = map[syntax.NodeID]*suppressed{}
	}
	// A body arena keeps the raw annotation call next to its resolved copy; containers are keyed
	// by CST node, so duplicates merge.
	slices.SortStableFunc(calls, func(a, b suppressCall) int { return int(a.source.Src) - int(b.source.Src) })
	calls = slices.CompactFunc(calls, func(a, b suppressCall) bool { return a.source.Src == b.source.Src })
	for _, call := range calls {
		if call.source.Src.IsNone() {
			continue
		}
		container, ok := annotationContainer(tree, syntax.NodeID(call.source.Src))
		if !ok {
			continue
		}
		// FirAnnotationExpressionChecker checks every annotation of every container: an
		// untargeted annotation of a val/var primary constructor parameter is on the parameter
		// and, in the param-property mode, on its property too (Suppress allows both targets).
		copies := 1
		if call.target == hir.TargetNone && isPrimaryConstructorProperty(tree, container) {
			l := r.Language(session)
			on, explicit := l.ExplicitFeatures[FeaturePropertyParamAnnotationDefaultTargetMode.Name]
			if (explicit && on) || (!explicit && FeaturePropertyParamAnnotationDefaultTargetMode.Since.AtMost(l.LanguageVersion)) {
				copies = 2
			}
		}
		container, ok = targetContainer(tree, container, call.target)
		var entry *suppressed
		if ok {
			entry = s.byContainer[container]
			if entry == nil {
				entry = &suppressed{}
				s.byContainer[container] = entry
			}
		}
		for _, n := range call.names {
			if !settings.DontWarnOnErrorSuppression {
				parameter := ""
				if _, found := slices.BinarySearch(firNonSuppressibleErrorNames, n.name); found {
					parameter = n.name
				} else if n.name == suppressAllErrors {
					parameter = "all errors"
				}
				if parameter != "" {
					for range copies {
						reporter.Report(n.source, "ERROR_SUPPRESSION", parameter)
					}
				}
			}
			name := n.name
			switch name {
			case suppressAllInfos, suppressAllWarnings, suppressAllErrors:
			default:
				name = strings.ToUpper(name)
			}
			if entry != nil {
				entry.names = append(entry.names, name)
			}
		}
	}
	return s
}

// IsSuppressed: d is suppressed by an enclosing @Suppress.
func (s *Suppressions) IsSuppressed(tree *syntax.Tree, d *resolver.Diagnostic) bool {
	if len(s.byContainer) == 0 || d.Source.Src.IsNone() {
		return false
	}
	n := syntax.NodeID(d.Source.Src)
	for {
		if c := s.byContainer[n]; c != nil && c.suppresses(d.Factory) {
			return true
		}
		p, ok := tree.ParentOK(n)
		if !ok {
			return false
		}
		n = p
	}
}

// Retain drops the suppressed diagnostics.
func (s *Suppressions) Retain(tree *syntax.Tree, ds []resolver.Diagnostic) []resolver.Diagnostic {
	return slices.DeleteFunc(ds, func(d resolver.Diagnostic) bool { return s.IsSuppressed(tree, &d) })
}

// resolvesTo: the annotation type qualifier resolves to target in the file scopes (imports,
// package members, default imports). Only for annotation calls the TYPES phase did not resolve
// (AnnotationClassOf, which also sees the nested classifiers of the containing classes).
func resolvesTo(r *resolver.Resolver, session sema.SessionId, fileIdx uint32, q []sema.Name, target sema.ClassId) bool {
	if len(q) == 0 {
		return false
	}
	if len(q) > 1 {
		// A qualified name: package-qualified kotlin.Suppress.
		return sema.FqNameOf(q...) == target.Package().Concat(target.Relative()) && !target.IsNested()
	}
	scopes := resolver.FileScopesOf(r, session, fileIdx)
	for i := range scopes.Scopes {
		var found sema.ClassId
		scopes.Scopes[i].ProcessClassifiersByNameWithSubstitution(r, session, q[0], func(c resolver.ScopeClassifier, _ resolver.ScopeSubstitution) {
			if found == 0 && c.Class != 0 {
				found = c.Class.ClassId()
			}
		})
		if found != 0 {
			return found == target
		}
	}
	return false
}

// literalArguments are the string literal arguments of a @Suppress(names) call
// (unwrapVarargValue), with sources.
func literalArguments(evaluate func(*hir.Body, sema.ExprId) (string, bool), arena *hir.Body, call *hir.Expr) []suppressName {
	k, ok := call.Kind.(*hir.AnnotationCall)
	if !ok {
		return nil
	}
	var out []suppressName
	if k.Resolved != nil {
		for _, m := range k.Resolved.ArgumentMapping {
			if m.Name.String() == "names" {
				collectLiterals(evaluate, arena, m.Expr, &out)
			}
		}
		return out
	}
	for _, a := range k.Arguments {
		if (a.Kind == hir.ArgNamed || a.Kind == hir.ArgNamedSpread) && a.Name.String() != "names" {
			continue
		}
		collectLiterals(evaluate, arena, a.Expr, &out)
	}
	return out
}

func collectLiterals(evaluate func(*hir.Body, sema.ExprId) (string, bool), arena *hir.Body, e sema.ExprId, out *[]suppressName) {
	expr := arena.Expr(e)
	switch k := expr.Kind.(type) {
	case *hir.Literal:
		if k.Value.Kind == hir.ValString {
			*out = append(*out, suppressName{k.Value.S, expr.Source})
			return
		}
	case *hir.VarargArguments:
		for _, a := range k.Arguments {
			collectLiterals(evaluate, arena, a, out)
		}
		return
	case *hir.CollectionLiteral:
		for _, a := range k.Elements {
			collectLiterals(evaluate, arena, a, out)
		}
		return
	case *hir.Call:
		// arrayOf("A", "B") (raw or resolved).
		if name, ok := calleeName(&k.Callee); ok && name == "arrayOf" {
			if k.Resolved != nil && k.Resolved.HasArgumentMapping {
				for _, m := range k.Resolved.ArgumentMapping {
					collectLiterals(evaluate, arena, m.Expr, out)
				}
			} else {
				for _, a := range k.Arguments {
					collectLiterals(evaluate, arena, a.Expr, out)
				}
			}
			return
		}
	}
	if s, ok := evaluate(arena, e); ok {
		*out = append(*out, suppressName{s, expr.Source})
	}
}

func calleeName(r *hir.Reference) (string, bool) {
	switch r.Kind {
	case hir.RefNamed, hir.RefResolved, hir.RefWithCandidate, hir.RefResolvedNamed:
		return r.Name.String(), true
	case hir.RefResolvedError:
		if r.ResolvedError != nil {
			return r.ResolvedError.Name.String(), true
		}
	}
	return "", false
}

// targetContainer is the element a @Suppress with use-site target applies to, as FIR attaches
// the annotation: on a property, @get:/@set:/@setparam: belong to the explicit accessor (its
// parameter), @field:/@delegate: to the backing or delegate field, which contain nothing
// checked; on a constructor parameter, every target but @param: belongs to the generated
// property, its field or accessors, not to the parameter whose diagnostics are checked. False:
// it suppresses nothing. Measured against kotlinc 2.4.21. Other combinations are not applicable
// to @Suppress and keep the container.
func targetContainer(tree *syntax.Tree, container syntax.NodeID, target hir.AnnotationUseSiteTarget) (syntax.NodeID, bool) {
	accessor := func(keyword syntax.Kind) (syntax.NodeID, bool) {
		for c, ok := tree.FirstChild(container); ok; c, ok = tree.NextSibling(c) {
			if tree.Kind(c) == syntax.PROPERTY_ACCESSOR {
				if _, ok := tree.FindChild(c, keyword); ok {
					return c, true
				}
			}
		}
		return 0, false
	}
	if target == hir.TargetNone || target == hir.TargetAll {
		return container, true
	}
	switch tree.Kind(container) {
	case syntax.PROPERTY:
		switch target {
		case hir.TargetPropertyGetter:
			return accessor(syntax.GET_KEYWORD)
		case hir.TargetPropertySetter:
			return accessor(syntax.SET_KEYWORD)
		case hir.TargetSetterParameter:
			setter, ok := accessor(syntax.SET_KEYWORD)
			if !ok {
				return 0, false
			}
			for l, ok := tree.FirstChild(setter); ok; l, ok = tree.NextSibling(l) {
				if tree.Kind(l) != syntax.VALUE_PARAMETER_LIST {
					continue
				}
				if p, ok := tree.FindChild(l, syntax.VALUE_PARAMETER); ok {
					return p, true
				}
			}
			return 0, false
		case hir.TargetField, hir.TargetPropertyDelegateField:
			return 0, false
		}
	case syntax.VALUE_PARAMETER:
		switch target {
		case hir.TargetProperty, hir.TargetField, hir.TargetPropertyGetter, hir.TargetPropertySetter, hir.TargetSetterParameter, hir.TargetPropertyDelegateField:
			return 0, false
		}
	}
	return container, true
}

// annotationContainer is the annotation container of an annotation entry: the declaration,
// type reference, annotated expression or file the annotation belongs to.
func annotationContainer(tree *syntax.Tree, entry syntax.NodeID) (syntax.NodeID, bool) {
	cur, ok := tree.ParentOK(entry)
	if !ok {
		return 0, false
	}
	for {
		switch tree.Kind(cur) {
		case syntax.MODIFIER_LIST, syntax.ANNOTATION:
			cur, ok = tree.ParentOK(cur)
			if !ok {
				return 0, false
			}
		case syntax.FILE_ANNOTATION_LIST:
			return 0, true
		default:
			return cur, true
		}
	}
}

// isPrimaryConstructorProperty: node is a val/var parameter of a primary constructor.
func isPrimaryConstructorProperty(tree *syntax.Tree, node syntax.NodeID) bool {
	if tree.Kind(node) != syntax.VALUE_PARAMETER {
		return false
	}
	if _, ok := tree.FindChild(node, syntax.VAL_KEYWORD); !ok {
		if _, ok := tree.FindChild(node, syntax.VAR_KEYWORD); !ok {
			return false
		}
	}
	list, ok := tree.ParentOK(node)
	if !ok || tree.Kind(list) != syntax.VALUE_PARAMETER_LIST {
		return false
	}
	ctor, ok := tree.ParentOK(list)
	return ok && tree.Kind(ctor) == syntax.PRIMARY_CONSTRUCTOR
}
