package resolver

// Port of diagnostics.rs: a Diagnostic is FIR's KtDiagnostic (factory name, the source element
// it was created on, the positioning strategy of the factory, rendered arguments, severity).
// Positions are computed only when rendering (from the syntax tree), so phases stay independent
// of the CST. Phases run in parallel; every diagnostic carries its own file and is pushed to a
// shared DiagnosticSink, whose TakeSorted yields a deterministic order without duplicates.
//
// The positioning strategies are ports of PositioningStrategies.kt over the kestrel CST.

import (
	"cmp"
	"slices"
	"sync"

	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// Severity is the diagnostic severity.
type Severity uint8

const (
	SeverityWarning Severity = iota
	// SeverityFixedWarning: a warning whose level was set by -Xwarning-level=NAME:warning (not
	// affected by -Werror).
	SeverityFixedWarning
	SeverityError
)

// Positioning is a SourceElementPositioningStrategies entry used by the ported factories.
type Positioning struct {
	Kind PositioningKind
	// N is the segment index of PositionImportSegmentFromLast.
	N uint32
	// Strategy of PositionStrategy.
	Strategy Strategy
}

type PositioningKind uint8

const (
	// PositionDefault is DEFAULT.
	PositionDefault PositioningKind = iota
	// PositionReferencedNameByQualified is REFERENCED_NAME_BY_QUALIFIED.
	PositionReferencedNameByQualified
	// PositionReferenceByQualified is REFERENCE_BY_QUALIFIED.
	PositionReferenceByQualified
	PositionImportLastName
	PositionImportAlias
	PositionTypeArgumentListOrSelf
	PositionSelectorByQualified
	// PositionImportSegmentFromLast is DEFAULT on import.getSourceForImportSegment(N) of an
	// import directive source.
	PositionImportSegmentFromLast
	// PositionTypeArgumentListOfQualifierPart is the KtTypeArgumentList of the user type whose
	// reference expression is the source; the source itself when it has none.
	PositionTypeArgumentListOfQualifierPart
	// PositionEqOrLastChild is VARIABLE_INITIALIZER of kotlinc before 2.5 (light tree).
	PositionEqOrLastChild
	// PositionStrategy is a SourceElementPositioningStrategies entry of the checkers'
	// factories (Positioning.Strategy).
	PositionStrategy
	// PositionSyntaxError is SYNTAX_ERROR on the offsets of an error element: the element's own
	// range; always valid.
	PositionSyntaxError
)

func Position(k PositioningKind) Positioning { return Positioning{Kind: k} }

// Diagnostic is a reported diagnostic.
type Diagnostic struct {
	File sema.FileId
	// Source is the element the diagnostic was created on (KtSourceElement).
	Source      sema.Source
	Positioning Positioning
	// Factory is the FIR factory name, e.g. UNRESOLVED_REFERENCE.
	Factory string
	// Args are the rendered arguments (in factory parameter order).
	Args     []string
	Severity Severity
	// Repeat numbers the copies of a diagnostic kotlinc reports more than once on the same
	// element with the same arguments (0: the first); diagnostics are deduplicated otherwise.
	Repeat uint8
}

func ErrorDiagnostic(file sema.FileId, source sema.Source, p Positioning, factory string, args ...string) Diagnostic {
	return Diagnostic{File: file, Source: source, Positioning: p, Factory: factory, Args: args, Severity: SeverityError}
}

// TreeView is the tree a diagnostic's position and validity are computed on: kotlinc's CLI
// reports on the light tree, the diagnostic tests of the compiler test data on the PSI.
type TreeView uint8

const (
	ViewPsi TreeView = iota
	ViewLightTree
)

// Range is the text range in the file according to the positioning strategy, as the
// diagnostic tests of the Kotlin compiler see it (ViewPsi); false without source.
func (d *Diagnostic) Range(tree *syntax.Tree) (uint32, uint32, bool) { return d.RangeIn(tree, ViewPsi) }

func (d *Diagnostic) RangeIn(tree *syntax.Tree, view TreeView) (uint32, uint32, bool) {
	if d.Source.Src.IsNone() {
		return 0, 0, false
	}
	node := syntax.NodeID(d.Source.Src)
	if d.Positioning.Kind == PositionStrategy {
		return markStrategy(tree, node, d.Positioning.Strategy, view)
	}
	if d.Positioning.Kind == PositionSyntaxError {
		return tree.Start(node), tree.End(node), true
	}
	// PositioningStrategy.isValid: diagnostics on elements ending in a syntax error are not
	// reported.
	if HasSyntaxErrors(tree, node, view) {
		return 0, 0, false
	}
	target := node
	switch d.Positioning.Kind {
	case PositionReferencedNameByQualified, PositionReferenceByQualified:
		target = findReference(tree, node)
	case PositionImportLastName:
		target = importLastName(tree, node)
	case PositionImportAlias:
		target = importAlias(tree, node)
	case PositionTypeArgumentListOrSelf:
		element := node
		if s, ok := selectorIfQualified(tree, node); ok {
			element = s
		}
		if c, ok := firstChildOfKind(tree, element, syntax.TYPE_ARGUMENT_LIST); ok {
			target = c
		}
	case PositionSelectorByQualified:
		target = selectorByQualified(tree, node)
	case PositionTypeArgumentListOfQualifierPart:
		if p, ok := tree.ParentOK(node); ok {
			if c, ok := firstChildOfKind(tree, p, syntax.TYPE_ARGUMENT_LIST); ok {
				target = c
			}
		}
	case PositionImportSegmentFromLast:
		if s, ok := ImportSegmentSource(tree, d.Source.Src, int(d.Positioning.N)); ok {
			target = syntax.NodeID(s)
		}
	case PositionEqOrLastChild:
		if c, ok := firstChildOfKind(tree, node, syntax.EQ); ok {
			target = c
		} else if c, ok := lastCodeChild(tree, node); ok {
			target = c
		}
	}
	s, e := MarkElement(tree, target)
	return s, e, true
}

// childNodes are the non-trivia children of id (kestrel SyntaxTree.child_nodes).
func childNodes(tree *syntax.Tree, id syntax.NodeID) []syntax.NodeID {
	var out []syntax.NodeID
	for c, ok := tree.FirstChild(id); ok; c, ok = tree.NextSibling(c) {
		if !tree.Kind(c).IsTrivia() {
			out = append(out, c)
		}
	}
	return out
}

func firstChildOfKind(tree *syntax.Tree, id syntax.NodeID, k syntax.Kind) (syntax.NodeID, bool) {
	for c, ok := tree.FirstChild(id); ok; c, ok = tree.NextSibling(c) {
		if tree.Kind(c) == k {
			return c, true
		}
	}
	return 0, false
}

func lastCodeChild(tree *syntax.Tree, id syntax.NodeID) (syntax.NodeID, bool) {
	var last syntax.NodeID
	found := false
	for c, ok := tree.FirstChild(id); ok; c, ok = tree.NextSibling(c) {
		if !tree.Kind(c).IsTrivia() {
			last, found = c, true
		}
	}
	return last, found
}

// HasSyntaxErrors is hasSyntaxErrors: the element or its last composite child (recursively) is
// an error element. On the light tree an error element after other content of an element does
// not make it invalid; an element that begins with an error element stays invalid.
func HasSyntaxErrors(tree *syntax.Tree, node syntax.NodeID, view TreeView) bool {
	if tree.Kind(node) == syntax.ERROR_ELEMENT {
		return true
	}
	var last syntax.NodeID
	found := false
	i := 0
	for c, ok := tree.FirstChild(node); ok; c, ok = tree.NextSibling(c) {
		k := tree.Kind(c)
		if k.IsTrivia() {
			continue
		}
		if k == syntax.ERROR_ELEMENT {
			if view == ViewPsi || i == 0 {
				last, found = c, true
			}
		} else if !k.IsToken() {
			last, found = c, true
		}
		i++
	}
	return found && HasSyntaxErrors(tree, last, view)
}

// MarkElement is markElement: the element range without leading/trailing comments and
// whitespace children.
func MarkElement(tree *syntax.Tree, node syntax.NodeID) (uint32, uint32) {
	var start func(n syntax.NodeID) uint32
	start = func(n syntax.NodeID) uint32 {
		for c, ok := tree.FirstChild(n); ok; c, ok = tree.NextSibling(c) {
			if !tree.Kind(c).IsTrivia() {
				return start(c)
			}
		}
		return tree.Start(n)
	}
	var end func(n syntax.NodeID) uint32
	end = func(n syntax.NodeID) uint32 {
		if c, ok := lastCodeChild(tree, n); ok {
			return end(c)
		}
		return tree.End(n)
	}
	return start(node), end(node)
}

func selectorIfQualified(tree *syntax.Tree, node syntax.NodeID) (syntax.NodeID, bool) {
	switch tree.Kind(node) {
	case syntax.DOT_QUALIFIED_EXPRESSION, syntax.SAFE_ACCESS_EXPRESSION:
		var last syntax.NodeID
		found := false
		for _, c := range childNodes(tree, node) {
			if !tree.Kind(c).IsTrivia() {
				last, found = c, true
			}
		}
		return last, found
	}
	return 0, false
}

func isUserOrNullable(k syntax.Kind) bool { return k == syntax.USER_TYPE || k == syntax.NULLABLE_TYPE }

func findChildNode(tree *syntax.Tree, id syntax.NodeID, pred func(syntax.Kind) bool) (syntax.NodeID, bool) {
	for _, c := range childNodes(tree, id) {
		if pred(tree.Kind(c)) {
			return c, true
		}
	}
	return 0, false
}

// selectorByQualified is SELECTOR_BY_QUALIFIED.
func selectorByQualified(tree *syntax.Tree, node syntax.NodeID) syntax.NodeID {
	switch tree.Kind(node) {
	case syntax.DOT_QUALIFIED_EXPRESSION, syntax.SAFE_ACCESS_EXPRESSION:
		if s, ok := selectorIfQualified(tree, node); ok {
			return selectorByQualified(tree, s)
		}
		return node
	case syntax.IMPORT_DIRECTIVE:
		if a, ok := firstChildOfKind(tree, node, syntax.IMPORT_ALIAS); ok {
			if id, ok := firstChildOfKind(tree, a, syntax.IDENTIFIER); ok {
				return id
			}
		}
		if r, ok := importedReference(tree, node); ok {
			return selectorByQualified(tree, r)
		}
		return node
	case syntax.TYPE_REFERENCE:
		// typeElement?.getReferencedTypeExpression()
		el, ok := findChildNode(tree, node, isUserOrNullable)
		for ok {
			switch tree.Kind(el) {
			case syntax.USER_TYPE:
				if r, ok := firstChildOfKind(tree, el, syntax.REFERENCE_EXPRESSION); ok {
					return r
				}
				return node
			case syntax.NULLABLE_TYPE:
				el, ok = findChildNode(tree, el, isUserOrNullable)
			default:
				ok = false
			}
		}
		return node
	}
	return node
}

// findReference is FindReferencePositioningStrategy.mark for the element kinds header phases
// report on.
func findReference(tree *syntax.Tree, node syntax.NodeID) syntax.NodeID {
	switch tree.Kind(node) {
	case syntax.DOT_QUALIFIED_EXPRESSION, syntax.SAFE_ACCESS_EXPRESSION:
		if s, ok := selectorIfQualified(tree, node); ok {
			switch tree.Kind(s) {
			case syntax.CALL_EXPRESSION:
				if cs := childNodes(tree, s); len(cs) > 0 {
					return cs[0]
				}
				return s
			case syntax.REFERENCE_EXPRESSION:
				return s
			}
		}
		return node
	case syntax.CALL_EXPRESSION:
		if cs := childNodes(tree, node); len(cs) > 0 {
			return cs[0]
		}
		return node
	case syntax.ANNOTATION_ENTRY:
		if c, ok := firstChildOfKind(tree, node, syntax.CONSTRUCTOR_CALLEE); ok {
			return c
		}
		return node
	case syntax.TYPE_REFERENCE:
		if n, ok := findChildNode(tree, node, func(k syntax.Kind) bool { return k == syntax.NULLABLE_TYPE }); ok {
			if c, ok := findChildNode(tree, n, func(k syntax.Kind) bool {
				return k == syntax.USER_TYPE || k == syntax.FUNCTION_TYPE || k == syntax.DYNAMIC_TYPE
			}); ok {
				return c
			}
		}
		return node
	case syntax.IMPORT_DIRECTIVE:
		if r, ok := importedReference(tree, node); ok {
			return r
		}
		return node
	}
	return node
}

func importedReference(tree *syntax.Tree, imp syntax.NodeID) (syntax.NodeID, bool) {
	return findChildNode(tree, imp, func(k syntax.Kind) bool {
		return k == syntax.DOT_QUALIFIED_EXPRESSION || k == syntax.REFERENCE_EXPRESSION
	})
}

func importLastName(tree *syntax.Tree, node syntax.NodeID) syntax.NodeID {
	if tree.Kind(node) != syntax.IMPORT_DIRECTIVE {
		return node
	}
	r, ok := importedReference(tree, node)
	if !ok {
		return node
	}
	if tree.Kind(r) == syntax.DOT_QUALIFIED_EXPRESSION {
		if s, ok := selectorIfQualified(tree, r); ok {
			return s
		}
	}
	return r
}

func importAlias(tree *syntax.Tree, node syntax.NodeID) syntax.NodeID {
	if a, ok := firstChildOfKind(tree, node, syntax.IMPORT_ALIAS); ok {
		if id, ok := firstChildOfKind(tree, a, syntax.IDENTIFIER); ok {
			return id
		}
	}
	return importLastName(tree, node)
}

// ImportSegmentSource is FirImport.getSourceForImportSegment(indexFromLast): the reference
// expression of the indexFromLast-th segment of the imported name counted from the end
// (0 = last).
func ImportSegmentSource(tree *syntax.Tree, imp sema.Src, indexFromLast int) (sema.Src, bool) {
	cur, ok := importedReference(tree, syntax.NodeID(imp))
	if !ok {
		return 0, false
	}
	for range indexFromLast {
		if tree.Kind(cur) != syntax.DOT_QUALIFIED_EXPRESSION {
			return 0, false
		}
		next, ok := findChildNode(tree, cur, func(k syntax.Kind) bool { return !k.IsTrivia() })
		if !ok {
			return 0, false
		}
		cur = next
	}
	if tree.Kind(cur) == syntax.DOT_QUALIFIED_EXPRESSION {
		s, ok := selectorIfQualified(tree, cur)
		if !ok {
			return 0, false
		}
		cur = s
	}
	return sema.Src(cur), true
}

// DiagnosticSink is the shared, goroutine-safe diagnostic collector.
type DiagnosticSink struct {
	// r expands the deferred renderings of the diagnostics when they are taken.
	r           *Resolver
	mu          sync.Mutex
	diagnostics []Diagnostic
}

func (s *DiagnosticSink) Report(d Diagnostic) {
	s.mu.Lock()
	s.diagnostics = append(s.diagnostics, d)
	s.mu.Unlock()
}

func (s *DiagnosticSink) ReportAll(ds []Diagnostic) {
	s.mu.Lock()
	s.diagnostics = append(s.diagnostics, ds...)
	s.mu.Unlock()
}

func (s *DiagnosticSink) Len() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return len(s.diagnostics)
}

func compareArgs(a, b []string) int { return slices.Compare(a, b) }

// TakeSorted is all diagnostics in deterministic order, without duplicates, their deferred
// renderings expanded.
func (s *DiagnosticSink) TakeSorted() []Diagnostic {
	s.mu.Lock()
	v := s.diagnostics
	s.diagnostics = nil
	s.mu.Unlock()
	return SortDiagnostics(s.r, v)
}

// SortDiagnostics is the order and deduplication of TakeSorted (deferred arguments expanded)
// over v, in place: sorting a part of a sorted list together with diagnostics of its own
// files gives that part of the sorted list of all of them.
func SortDiagnostics(r *Resolver, v []Diagnostic) []Diagnostic {
	ExpandDeferredArgs(r, v)
	slices.SortStableFunc(v, func(a, b Diagnostic) int {
		return cmp.Or(cmp.Compare(a.File, b.File), cmp.Compare(a.Source.Src, b.Source.Src), cmp.Compare(a.Factory, b.Factory), compareArgs(a.Args, b.Args),
			cmp.Compare(a.Positioning.Kind, b.Positioning.Kind), cmp.Compare(a.Positioning.N, b.Positioning.N),
			cmp.Compare(a.Positioning.Strategy, b.Positioning.Strategy))
	})
	return slices.CompactFunc(v, func(a, b Diagnostic) bool {
		return a.File == b.File && a.Source.Src == b.Source.Src && a.Factory == b.Factory && slices.Equal(a.Args, b.Args)
	})
}
