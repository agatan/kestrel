// Package checkers ports the checker stage of FIR (compiler/fir/checkers) via
// crates/kestrel_resolve/src/checkers: a collector visits a file and runs the registered checkers
// on every declaration, type reference and expression.
//
// # Module map (upstream → file)
//
//   - checkers.api .../context/CheckerContext.kt, KtDiagnosticReportHelpers.kt → context.go
//   - checkers.common .../collectors/*.kt → collector.go
//   - DeclarationCheckers / CommonDeclarationCheckers / JvmDeclarationCheckers → registry.go
//   - declaration checkers → decl_*.go
//
// Header-only analysis (NoBodies) skips the checkers that need the body resolution phase, as
// in the Rust header-only mode; PhaseBodies gives the BODY_RESOLVE results.
package checkers

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// Sym is a FirBasedSymbol of a declaration: a source declaration of the file or a local
// declaration of a resolved body (Kind DeclNone: none).
type Sym = resolver.DeclSymbol

// BodyResults are the resolved bodies of the checked file (the BODY_RESOLVE results).
type BodyResults interface {
	// Resolved is the resolved arena of body and its root (false: not resolved, header-only
	// analysis).
	Resolved(body sema.BodyId) (*hir.Body, sema.ExprId, bool)
	// LocalSymbol is the symbol body resolution created for a local declaration of body.
	LocalSymbol(body sema.BodyId, decl sema.DeclId) Sym
	// Phase is the body resolution phase (inference components, scope sessions; nil: bodies
	// were not resolved).
	Phase() *body.Phase
	// Cone is a cone diagnostic of body (e.g. the nonFatalDiagnostics of a resolved access; nil:
	// none).
	Cone(body sema.BodyId, id hir.ConeDiagnosticId) *body.ConeDiagnostic
	// PropertyInitialization is what the initialization graph of a class of the file, or of the
	// file's top-level properties, says about its properties (false: not analyzed).
	PropertyInitialization(owner body.InitializationOwner) (body.PropertyInitialization, bool)
	// AnnotationCall is the resolved copy of the annotation call of the file arena whose
	// argument arena is body.
	AnnotationCall(body sema.BodyId) (sema.ExprId, bool)
}

// NoBodies: only declarations and header type refs are checked.
type NoBodies struct{}

func (NoBodies) Resolved(sema.BodyId) (*hir.Body, sema.ExprId, bool) { return nil, 0, false }
func (NoBodies) LocalSymbol(sema.BodyId, sema.DeclId) Sym            { return Sym{} }
func (NoBodies) Phase() *body.Phase                                  { return nil }
func (NoBodies) Cone(sema.BodyId, hir.ConeDiagnosticId) *body.ConeDiagnostic {
	return nil
}
func (NoBodies) PropertyInitialization(body.InitializationOwner) (body.PropertyInitialization, bool) {
	return body.PropertyInitialization{}, false
}
func (NoBodies) AnnotationCall(sema.BodyId) (sema.ExprId, bool) { return 0, false }

// PhaseBodies are the resolved bodies of a file in the BODY_RESOLVE store.
type PhaseBodies struct {
	P    *body.Phase
	File sema.FileId
}

func (b PhaseBodies) Resolved(id sema.BodyId) (*hir.Body, sema.ExprId, bool) {
	r := b.P.Resolved(b.File, id)
	if r == nil {
		return nil, 0, false
	}
	return &r.Arena, r.Root, true
}

func (b PhaseBodies) LocalSymbol(id sema.BodyId, decl sema.DeclId) Sym {
	r := b.P.Resolved(b.File, id)
	if r == nil || decl == 0 || int(decl.Idx()) >= len(r.DeclSymbols) {
		return Sym{}
	}
	switch s := r.DeclSymbols[decl.Idx()]; s.Kind {
	case body.LocalCallable:
		return Sym{Kind: resolver.DeclCallable, Callable: s.Callable}
	case body.LocalClass:
		return Sym{Kind: resolver.DeclClass, Class: s.Class}
	case body.LocalTypeParameter:
		return Sym{Kind: resolver.DeclTypeParameter, Param: s.TypeParam}
	}
	return Sym{}
}

func (b PhaseBodies) Phase() *body.Phase { return b.P }

func (b PhaseBodies) Cone(id sema.BodyId, c hir.ConeDiagnosticId) *body.ConeDiagnostic {
	r := b.P.Resolved(b.File, id)
	if r == nil || c == 0 {
		return nil
	}
	return r.Cone(c)
}

func (b PhaseBodies) PropertyInitialization(owner body.InitializationOwner) (body.PropertyInitialization, bool) {
	return b.P.PropertyInitialization(b.File, owner)
}

func (b PhaseBodies) AnnotationCall(id sema.BodyId) (sema.ExprId, bool) {
	r := b.P.Resolved(b.File, id)
	if r == nil || r.AnnotationCall == 0 {
		return 0, false
	}
	return r.AnnotationCall, true
}

// Arena is the arena a node lives in: the file arena (Body 0: non-local declarations, header
// type refs and annotations) or a resolved body arena.
type Arena struct {
	A    *hir.Body
	Body sema.BodyId
}

func (a Arena) Decl(id sema.DeclId) *hir.Decl          { return a.A.Decl(id) }
func (a Arena) Expr(id sema.ExprId) *hir.Expr          { return a.A.Expr(id) }
func (a Arena) TypeRef(id sema.TypeRefId) *hir.TypeRef { return a.A.TypeRef(id) }
func (a Arena) ExprAnnotations(id sema.ExprId) []sema.ExprId {
	return a.A.Annotations(id)
}
func (a Arena) IsFile() bool { return a.Body == 0 }

// DeclNode is a declaration being checked (FirDeclaration + its symbol).
type DeclNode struct {
	Arena  Arena
	Id     sema.DeclId
	Decl   *hir.Decl
	Symbol Sym
}

func (d *DeclNode) Callable() (sema.CallableSymbol, bool) {
	return d.Symbol.Callable, d.Symbol.Kind == resolver.DeclCallable
}

func (d *DeclNode) Class() (sema.ClassSymbol, bool) {
	return d.Symbol.Class, d.Symbol.Kind == resolver.DeclClass
}

// ExprNode is an expression being checked: a node of a resolved body arena, or an annotation
// call of a non-local declaration (file arena).
type ExprNode struct {
	Arena Arena
	Id    sema.ExprId
	Expr  *hir.Expr
}

func newExprNode(a Arena, id sema.ExprId) ExprNode { return ExprNode{a, id, a.Expr(id)} }

// TypeRefNode is a type reference being checked (FirResolvedTypeRef) with its resolved type.
type TypeRefNode struct {
	Arena   Arena
	Id      sema.TypeRefId
	TypeRef *hir.TypeRef
	// Ty is coneType; 0 when the type could not be determined (implicit or unresolved).
	Ty sema.TypeId
	// Nested: the type ref is nested in another one (a type argument or a function type part).
	Nested bool
	// ExpressionTypeArgument: a type argument written on an expression (a call, a qualifier).
	ExpressionTypeArgument bool
}

// Containing is an element of containingDeclarations.
type Containing struct {
	Arena  Arena
	Id     sema.DeclId
	Decl   *hir.Decl
	Symbol Sym
}

// callOrAssignment is an element of callsOrAssignments with the arena it lives in.
type callOrAssignment struct {
	Body sema.BodyId
	Expr sema.ExprId
}

// Context is CheckerContext.
type Context struct {
	R           *resolver.Resolver
	Session     sema.SessionId
	File        *hir.File
	FileIdx     uint32
	FileSymbols *resolver.FileSymbols
	Bodies      BodyResults
	// Tree is the file's syntax tree (nil in header-only runs without one).
	Tree     *syntax.Tree
	Settings *DiagnosticSettings
	// ContainingDeclarations are containingDeclarations (outermost first).
	ContainingDeclarations []Containing
	// callsOrAssignments are the enclosing qualified accesses, calls, annotation calls,
	// delegated constructor calls and assignments (outermost first).
	callsOrAssignments []callOrAssignment
	// containingExprs are containingElements restricted to the expressions enclosing the
	// current one in its arena (outermost first; the current expression is last).
	containingExprs []sema.ExprId
	// IsContractBody is isContractBody.
	IsContractBody bool
	// InlineFunction is the enclosing inline function (inlinableParameterContext), if any.
	InlineFunction sema.CallableSymbol
	// InlineBodySuppressed: inlineFunctionBodyContext is null inside InlineFunction.
	InlineBodySuppressed bool
	// restrictedSuspension memoizes the RestrictsSuspension answer of receiver types in this file
	// (tri-state: see restrictedness).
	restrictedSuspension map[sema.TypeId]restrictedness
	// evalVisited are the const vals whose initializer the evaluator is evaluating (visitedCallables).
	evalVisited map[sema.CallableSymbol]struct{}
	// approximator is the ConeTypeApproximator of the checkers of this file (created on first use).
	approximator *ts.Approximator
	// optIn memoizes the experimentalities of the callables the file references.
	optIn map[optInKey][]experimentality
	// freeVisited is the visited list of opt-in walks (takeVisited).
	freeVisited *[]resolver.Sym
	// sortedNames memoizes sortedCallableNames per member scope.
	sortedNames map[memberscope.TypeScope][]sema.Name
}

func (c *Context) FileId() sema.FileId { return c.File.Id }

func (c *Context) Env() resolver.SessionEnv { return c.R.Env(c.Session) }

// Types is the type context of the use-site session.
func (c *Context) Types() ts.Context { return c.R.TypeContext(c.Session) }

func (c *Context) Language() *resolver.LanguageVersionSettings { return c.R.Language(c.Session) }

// FileSymbol is the symbol of a declaration of the file arena.
func (c *Context) FileSymbol(decl sema.DeclId) Sym { return c.FileSymbols.Get(decl) }

// SymbolOf is the symbol of a declaration of arena.
func (c *Context) SymbolOf(a Arena, decl sema.DeclId) Sym {
	if a.IsFile() {
		return c.FileSymbol(decl)
	}
	return c.Bodies.LocalSymbol(a.Body, decl)
}

// ContainingClass is findClosest<FirClassSymbol>().
func (c *Context) ContainingClass() (Containing, bool) {
	for i := len(c.ContainingDeclarations) - 1; i >= 0; i-- {
		if c.ContainingDeclarations[i].Symbol.Kind == resolver.DeclClass {
			return c.ContainingDeclarations[i], true
		}
	}
	return Containing{}, false
}

// Reporter collects the diagnostics of one file (DiagnosticReporter).
type Reporter struct {
	File        sema.FileId
	Diagnostics []resolver.Diagnostic
}

// Report is reporter.reportOn(source, FACTORY, args...) with the factory's positioning.
func (r *Reporter) Report(source sema.Source, name string, args ...string) {
	f := resolver.FactoryNamed(name)
	r.ReportPositioned(source, f, f.Positioning, args...)
}

// ReportPositioned is reportOn(source, FACTORY, args..., positioningStrategy). Sources
// without PSI are not reported. Severity settings apply when the file is finished, so the
// checker output itself does not depend on them.
func (r *Reporter) ReportPositioned(source sema.Source, f *resolver.Factory, p resolver.Positioning, args ...string) {
	if source.Src == sema.SrcNone {
		return
	}
	if len(args) > int(f.Arity) {
		panic("checkers: " + f.Name + " takes fewer arguments")
	}
	r.Diagnostics = append(r.Diagnostics, resolver.Diagnostic{File: r.File, Source: source, Positioning: p, Factory: f.Name, Args: args, Severity: f.DefaultSeverity()})
}

// ReportDeprecation is reportOn(source, FACTORY.chooseFactory(context), args...) for a
// KtDiagnosticFactoryForDeprecation named base.
func (r *Reporter) ReportDeprecation(source sema.Source, base string, language *resolver.LanguageVersionSettings, args ...string) {
	f := resolver.ChooseDeprecationFactory(base, language)
	r.ReportPositioned(source, f, f.Positioning, args...)
}

// ReportStrategy is reportOn(source, FACTORY, args..., positioningStrategy) with one of the
// SourceElementPositioningStrategies.
func (r *Reporter) ReportStrategy(source sema.Source, name string, s resolver.Strategy, args ...string) {
	r.ReportPositioned(source, resolver.FactoryNamed(name), resolver.Positioning{Kind: resolver.PositionStrategy, Strategy: s}, args...)
}
