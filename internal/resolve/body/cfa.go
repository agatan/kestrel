package body

// Control-flow analyses of the checker stage, run when a control flow graph is completed.
//
// Port of crates/kestrel_resolve/src/body/cfa/mod.rs, itself a port of
// compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/collectors/
// components/ControlFlowAnalysisDiagnosticComponent.kt (which graphs are analyzed, and for which
// local variables) and of the graph-reading part of .../checkers/declaration/
// {FirMemberPropertiesChecker,FirTopLevelPropertiesChecker}.kt (collectInitializationInfo) of
// kotlinc 2.4.21 (Kotlin project, Apache License 2.0).
//
// A variable must be written before it is read, and a `val` written at most once. Whether that
// holds depends on the order in which code runs: the control flow graph of a function, of the
// initialization of a class (property initializers, `init` blocks and constructors in
// declaration order) or of a file's top-level properties.
//
// Upstream keeps every graph with its declaration and analyzes it in the checker stage. Here the
// graphs live only while a file's bodies are resolved, so the analyses run when a graph is
// completed and only their results are kept with the resolved bodies (CfaResults):
//
//   - diagnostics, by analysis unit (CfaUnit): a declaration can be resolved more than once
//     (racing computations of an implicit type), and the first recorded result of a unit wins;
//   - the facts the declaration checkers need (PropertyInitialization): which properties are
//     definitely assigned when the initialization of their class or file ends.
//
// Analysis roots are the graphs that are not part of another graph: non-local functions and
// accessors, the member and static graphs of non-local classes, the file graph. Everything
// declared inside a body is a subgraph of one of them.
//
// Implicit types. A body whose declaration has no explicit type is resolved in the
// IMPLICIT_TYPES phase, without the graphs of its class and file. Its own graph is complete then,
// so its local variables and functions are analyzed there, as a root. In BODY_RESOLVE such a body
// is already published and contributes no nodes to the graph of its class ("opaque"). A property
// initializer that could matter for the initialization of its owner (it assigns a member, reads
// one that may be uninitialized, may not complete, or, in an enum class, reads an entry or uses
// the companion object) is resolved again, privately, to rebuild its nodes (cfaReplay); any other
// opaque initializer just initializes its property. Not resolved again: an initializer that refers
// to its own property (it was resolved while the type of the property was being computed, which a
// second resolution cannot reproduce), and delegates; a delegate that assigns a member makes the
// initialization of its owner unknown, and nothing is reported for that owner.
//
// No result means unknown, not uninitialized: the declaration checkers report
// MUST_BE_INITIALIZED only for owners with recorded facts. Units of the IMPLICIT_TYPES and
// BODY_RESOLVE phases are distinct. A function analyzed in the first has an opaque body in the
// second, where only its default values are new; like kotlinc, which keeps the graph of the first
// resolution, they are not analyzed.
//
// Conditionally initialized variables (LocalPropertyCollector.conditionallyInitializedProperties):
// a variable declared in the body of a `do`-`while` loop and accessed in the condition of that
// loop is analyzed even with an initializer, as a `continue` can reach the condition before the
// declaration. They are found while the condition is resolved (cfaAccessInDoWhileCondition).
//
// Not ported: the static graph analysis of FirMemberPropertiesChecker and FirCallsEffectAnalyzer.

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// CfaAnalysis is what an analysis unit analyzes.
type CfaAnalysis uint8

const (
	// CfaLocalVariables: initialization of the local variables of a root graph
	// (FirPropertyInitializationAnalyzer).
	CfaLocalVariables CfaAnalysis = iota
	// CfaFunctionReturn: FirFunctionReturnChecker of one function.
	CfaFunctionReturn
	// CfaTailrec: FirTailrecFunctionChecker of one function.
	CfaTailrec
	// CfaEnumCompanion: FirEnumCompanionInEnumConstructorCallChecker of one class.
	CfaEnumCompanion
	// CfaEnumEntries: FirEnumEntryInitializationChecker of an enum class or of the object of one
	// entry.
	CfaEnumEntries
	// CfaProperties: initialization of the member properties of a class, or of the top-level
	// properties of a file (FirMemberPropertiesChecker / FirTopLevelPropertiesChecker).
	CfaProperties
)

// CfaUnit is an analysis of one declaration in one resolution phase: the unit diagnostics are
// recorded by.
type CfaUnit struct {
	// Owner is the declaration (HasOwner false: the file itself).
	Owner    dfa.DeclKey
	HasOwner bool
	Analysis CfaAnalysis
	// ImplicitPhase: analyzed by a resolver of the IMPLICIT_TYPES phase.
	ImplicitPhase bool
}

// InitializationOwner is the owner of initialized properties: a class, or the file (IsFile).
type InitializationOwner struct {
	Class  dfa.DeclKey
	IsFile bool
}

var fileInitializationOwner = InitializationOwner{IsFile: true}

// DeadEndKind is reachedDeadEnd of checkMemberPropertyInitialization.
type DeadEndKind uint8

const (
	// NoDeadEnd: the initialization completes.
	NoDeadEnd DeadEndKind = iota
	// DeadEndEnter: the class is declared in dead code.
	DeadEndEnter
	// DeadEndAfter: the initializer of member After (property, `init` block or constructor)
	// never completes.
	DeadEndAfter
)

// PropertyInitialization is what the initialization graph of a class or file says about its
// properties (the inputs of checkProperty: isDefinitelyAssigned and reachable).
type PropertyInitialization struct {
	// DefinitelyAssigned are the properties that are definitely assigned when the initialization
	// ends.
	DefinitelyAssigned []sema.DeclId
	// DeadEnd is where the initialization stops for good: the properties declared after it are
	// not reachable.
	DeadEnd DeadEndKind
	After   sema.DeclId
}

// CfaResults are the results of the control-flow analyses of a file.
type CfaResults struct {
	byUnit map[CfaUnit][]resolver.Diagnostic
	units  []CfaUnit
	init   map[InitializationOwner]PropertyInitialization
}

// recordDiagnostics records the diagnostics of a unit; the first result of a unit wins.
func (r *CfaResults) recordDiagnostics(unit CfaUnit, ds []resolver.Diagnostic) {
	if len(ds) == 0 {
		return
	}
	if r.byUnit == nil {
		r.byUnit = map[CfaUnit][]resolver.Diagnostic{}
	}
	if _, ok := r.byUnit[unit]; !ok {
		r.byUnit[unit] = ds
		r.units = append(r.units, unit)
	}
}

func (r *CfaResults) recordInitialization(owner InitializationOwner, facts PropertyInitialization) {
	if r.init == nil {
		r.init = map[InitializationOwner]PropertyInitialization{}
	}
	if _, ok := r.init[owner]; !ok {
		r.init[owner] = facts
	}
}

// diagnostics are all recorded diagnostics, in recording order.
func (r *CfaResults) diagnostics() []resolver.Diagnostic {
	var out []resolver.Diagnostic
	for _, u := range r.units {
		out = append(out, r.byUnit[u]...)
	}
	return out
}

func (r *CfaResults) initialization(owner InitializationOwner) (PropertyInitialization, bool) {
	f, ok := r.init[owner]
	return f, ok
}

// repeatable is a statement that can run more than once (PropertyDeclarationCollector.Data
// .repeatable): a loop, or an anonymous function whose invocation kind allows revisiting.
type repeatable struct {
	isLambda bool
	loop     dfa.ExprRef
	lambda   dfa.DeclKey
}

func loopRepeatable(l dfa.ExprRef) repeatable   { return repeatable{loop: l} }
func lambdaRepeatable(f dfa.DeclKey) repeatable { return repeatable{isLambda: true, lambda: f} }

// declaredIn is a candidate declared inside a repeatable statement.
type declaredIn struct {
	repeatable repeatable
	symbol     sema.CallableSymbol
}

// doWhileProperty is a local variable declared in a do-while loop, with the repeatables it was
// declared in (declaredVariablesInLoop, should it become a candidate).
type doWhileProperty struct {
	symbol      sema.CallableSymbol
	repeatables []repeatable
}

// doWhileLoop is a `do`-`while` loop being resolved.
type doWhileLoop struct {
	properties []doWhileProperty
	// inCondition: the condition of the loop is being resolved.
	inCondition bool
}

// cfaMarkT is CfaMark: positions in the per-root state, taken when a possible root is entered.
type cfaMarkT struct{ candidates, replayed int }

// CfaState is the state of the control-flow analyses of the file being resolved.
type CfaState struct {
	// implicitPhase: the resolver belongs to the IMPLICIT_TYPES phase (or computes an implicit
	// type on demand).
	implicitPhase bool
	// candidates are the local variables declared without initializer or delegate
	// (requiresInitialization(isForInitialization = false)), not analyzed yet.
	candidates []sema.CallableSymbol
	// repeatables are the loops and revisitable lambdas being resolved, outermost first.
	repeatables []repeatable
	// declaredInRepeatable is declaredVariablesInLoop restricted to candidates.
	declaredInRepeatable []declaredIn
	// doWhileLoops are doWhileLoopProperties and insideDoWhileConditions of
	// LocalPropertyCollector: the `do`-`while` loops being resolved, outermost first.
	doWhileLoops []doWhileLoop
	// replayed are published bodies resolved again to rebuild their graph nodes, until the graph
	// of their owner is analyzed.
	replayed []*ResolvedBody
	// replaying: a published body is being resolved again (its own analyses were recorded when
	// it was first resolved).
	replaying bool
	// unknownInitialization are the owners whose initialization cannot be analyzed.
	unknownInitialization []InitializationOwner
}

func newCfaState(implicitPhase bool) *CfaState { return &CfaState{implicitPhase: implicitPhase} }

func (s *CfaState) replayedArena(body sema.BodyId) *hir.Body {
	for _, rb := range s.replayed {
		if rb.Body == body {
			return &rb.Arena
		}
	}
	return nil
}

func (s *CfaState) replayedSymbols(body sema.BodyId) ([]LocalSymbol, bool) {
	for _, rb := range s.replayed {
		if rb.Body == body {
			return rb.DeclSymbols, true
		}
	}
	return nil, false
}

// receiverFactsKind is dispatchReceiver?.unwrapSmartcastExpression() as far as the analyses
// distinguish it.
type receiverFactsKind uint8

const (
	// receiverOther: no dispatch receiver, or one that is neither `this` nor a qualifier.
	receiverOther receiverFactsKind = iota
	// receiverThis: FirThisReceiverExpression with its boundSymbol (HasBound).
	receiverThis
	// receiverQualifier: FirResolvedQualifier with its qualifierSymbol (0: none).
	receiverQualifier
)

type receiverFacts struct {
	kind      receiverFactsKind
	hasBound  bool
	bound     hir.ThisOwner
	qualifier sema.ClassSymbol
}

// isThisOf is (receiver as? FirThisReceiverExpression)?.calleeReference?.boundSymbol == expected
// (expected 0: no class, which a missing bound symbol equals).
func (r receiverFacts) isThisOf(expected sema.ClassSymbol) bool {
	bound := r.kind == receiverThis && r.hasBound
	if expected == 0 {
		return !bound
	}
	return bound && r.bound.Kind == hir.ThisClass && r.bound.Class == expected
}

// matches is hasMatchingReceiver of PropertyInitializationCheckProcessor.
func (r receiverFacts) matches(expected sema.ClassSymbol) bool {
	var qualifier sema.ClassSymbol
	if r.kind == receiverQualifier {
		qualifier = r.qualifier
	}
	return r.isThisOf(expected) || qualifier == expected
}

// accessFacts is what the analyses read from a FirQualifiedAccessExpression.
type accessFacts struct {
	// symbol is calleeReference.toResolvedCallableSymbol() (references resolved with an error
	// included; 0: none).
	symbol   sema.CallableSymbol
	receiver receiverFacts
	source   sema.Source
	// isInvokeReceiver: the access is the receiver resolution creates for a candidate
	// `f.invoke(...)` of a call `f(...)`. It has a graph node here, but none upstream (KT-76534),
	// where the receiver of the chosen candidate is checked with its call instead.
	isInvokeReceiver bool
	// isError: the callee reference is resolved with an error (FirResolvedErrorReference).
	isError bool
	ty      sema.TypeId
}

// UnwrapReceiverOnlySubstitutionOverride: a substitution override that only changes the dispatch
// receiver type of its original (`Base<T>.x: Any?` seen through `Derived : Base<String>`) stands
// for the same property. In the scope of an intersection type (`this` smart-cast to a subclass)
// the member scopes pick either the original or such a copy; the analyses, which compare symbols
// with the declared members of a class, work on the original.
func UnwrapReceiverOnlySubstitutionOverride(symbol sema.CallableSymbol) sema.CallableSymbol {
	for {
		original, ok := memberscope.OriginalForSubstitutionOverride(symbol)
		if !ok {
			return symbol
		}
		a, okA := symbol.Data().ReturnType.Get()
		b, okB := original.Data().ReturnType.Get()
		if !okA || !okB || a != b || signatureReceiver(symbol) != signatureReceiver(original) {
			return symbol
		}
		symbol = original
	}
}

func signatureReceiver(c sema.CallableSymbol) sema.TypeId {
	if s := SignatureOf(c); s != nil {
		return s.Receiver
	}
	return 0
}

// resolvedCallableOf is FirReference.toResolvedCallableSymbol() (0: none).
func resolvedCallableOf(r *hir.Reference) sema.CallableSymbol {
	var symbol sema.CallableSymbol
	switch r.Kind {
	case hir.RefResolvedNamed:
		if r.ResolvedSymbol.Kind != hir.SymCallable {
			return 0
		}
		symbol = r.ResolvedSymbol.Callable
	case hir.RefResolvedError:
		if r.ResolvedError == nil || r.ResolvedError.Symbol.Kind != hir.SymCallable || r.ResolvedError.Symbol.Callable == 0 {
			return 0
		}
		symbol = r.ResolvedError.Symbol.Callable
	default:
		return 0
	}
	return UnwrapReceiverOnlySubstitutionOverride(symbol)
}

// exprAt is the expression id of arena, nil when it does not exist: a racing resolution of the
// body may have been published instead of the one the graph was built from, so nodes are read
// defensively.
func exprAt(arena *hir.Body, id sema.ExprId) *hir.Expr {
	if arena == nil || id == 0 || int(id.Idx()) >= len(arena.Exprs) {
		return nil
	}
	return arena.Expr(id)
}

func unwrapSmartCastIn(arena *hir.Body, id sema.ExprId) sema.ExprId {
	for {
		s, ok := arena.Expr(id).Kind.(*hir.SmartCast)
		if !ok {
			return id
		}
		id = s.Original
	}
}

// calleeAndResolved are the callee reference and resolved access of a qualified access, call,
// component call or callable reference (nil: none of those).
func calleeAndResolved(kind hir.ExprKind) (*hir.Reference, *hir.ResolvedAccess) {
	switch k := kind.(type) {
	case *hir.QualifiedAccess:
		return &k.Callee, k.Resolved
	case *hir.Call:
		return &k.Callee, k.Resolved
	case *hir.ComponentCall:
		return &k.Callee, k.Resolved
	case *hir.CallableReference:
		return &k.Callee, k.Resolved
	}
	return nil, nil
}

// accessFactsOf are the facts of the qualified access id of arena (false: no
// FirQualifiedAccessExpression).
func accessFactsOf(arena *hir.Body, id sema.ExprId) (accessFacts, bool) {
	e := exprAt(arena, id)
	if e == nil {
		return accessFacts{}, false
	}
	callee, resolved := calleeAndResolved(e.Kind)
	if callee == nil {
		return accessFacts{}, false
	}
	receiver := receiverFacts{kind: receiverOther}
	if resolved != nil && resolved.DispatchReceiver != 0 {
		r := unwrapSmartCastIn(arena, resolved.DispatchReceiver)
		switch k := arena.Expr(r).Kind.(type) {
		case *hir.QualifiedAccess:
			switch k.Callee.Kind {
			case hir.RefBoundThis:
				receiver = receiverFacts{kind: receiverThis, hasBound: k.Callee.BoundThis.HasBound, bound: k.Callee.BoundThis.Bound}
			case hir.RefThis, hir.RefImplicitThis:
				receiver = receiverFacts{kind: receiverThis}
			}
		case *hir.ResolvedQualifierExpr:
			receiver = receiverFacts{kind: receiverQualifier, qualifier: k.Q.Symbol}
		}
	}
	return accessFacts{
		symbol: resolvedCallableOf(callee), receiver: receiver, source: e.Source,
		isInvokeReceiver: e.Source.IsDesugared(sema.DImplicitInvokeCall), isError: callee.Kind == hir.RefResolvedError, ty: e.Ty,
	}, true
}

// HasBackingField is FirProperty.hasBackingField of a source property with resolved status:
// member gives the declarations of its accessors and backing field, refersToField whether the
// resolved body of an accessor refers to the backing field (isReferredViaField, which upstream
// sets while it resolves the body).
func HasBackingField(p *hir.PropertyDecl, status sema.Status, member func(sema.DeclId) *hir.Decl, refersToField func(hir.Code) bool) bool {
	if status.Modality == sema.Abstract || status.Has(sema.StatusExpect) || p.Delegate != nil {
		return false
	}
	if p.BackingField != 0 {
		if bf, ok := member(p.BackingField).Kind.(*hir.BackingFieldDecl); ok && !bf.IsDefault {
			return true
		}
	}
	type accessor struct {
		body       *hir.Code
		isAbstract bool
	}
	accessorOf := func(id sema.DeclId) accessor {
		d := member(id)
		if a, ok := d.Kind.(*hir.AccessorDecl); ok {
			return accessor{a.Body, d.Modifiers.Has(hir.ModAbstract)}
		}
		return accessor{}
	}
	if p.Getter == 0 {
		return true
	}
	getter := accessorOf(p.Getter)
	if p.IsVar && p.Setter == 0 {
		return true
	}
	if p.Setter != 0 {
		if s := accessorOf(p.Setter); s.body == nil && !s.isAbstract {
			return true
		}
	}
	if getter.body == nil && !getter.isAbstract {
		return true
	}
	if getter.body != nil && refersToField(*getter.body) {
		return true
	}
	if p.Setter != 0 {
		if s := accessorOf(p.Setter); s.body != nil && refersToField(*s.body) {
			return true
		}
	}
	return false
}

// ArenaRefersTo: an expression of the resolved arena refers to symbol.
func ArenaRefersTo(arena *hir.Body, symbol sema.CallableSymbol) bool {
	for i := range arena.Exprs {
		if q, ok := arena.Exprs[i].Kind.(*hir.QualifiedAccess); ok && resolvedCallableOf(&q.Callee) == symbol {
			return true
		}
	}
	return false
}

// isPropertySymbol is symbol is FirPropertySymbol (toResolvedPropertySymbol).
func isPropertySymbol(c sema.CallableSymbol) bool {
	switch c.Kind() {
	case sema.CallableProperty, sema.CallableLocalVariable, sema.CallableSyntheticProperty:
		return true
	}
	return false
}

// ------------------------------------------------------------------ facts

// cfaArena is the resolved arena of body for the analyses: the one whose nodes the graphs refer
// to (nil: none).
func (b *Transformer) cfaArena(body sema.BodyId) *hir.Body { return b.ArenaOf(body) }

// cfaAccess are the facts of the access a QualifiedAccessNode (or the receiver of an implicit
// invoke) stands for.
func (b *Transformer) cfaAccess(expr dfa.ExprRef) (accessFacts, bool) {
	body, id := b.DerefXref(expr)
	return accessFactsOf(b.cfaArena(body), id)
}

// cfaAssignmentFacts are the facts of the left-hand side of the assignment of a
// VariableAssignmentNode.
type cfaAssignmentFacts struct {
	// access is the unwrapLValue() access (hasAccess false: none).
	access    accessFacts
	hasAccess bool
	// symbol is the calleeReference symbol (0: none).
	symbol sema.CallableSymbol
	// source is lValue.source.
	source sema.Source
}

func (b *Transformer) cfaAssignment(expr dfa.ExprRef) (cfaAssignmentFacts, bool) {
	body, id := b.DerefXref(expr)
	arena := b.cfaArena(body)
	e := exprAt(arena, id)
	if e == nil {
		return cfaAssignmentFacts{}, false
	}
	a, ok := e.Kind.(*hir.Assignment)
	if !ok {
		return cfaAssignmentFacts{}, false
	}
	out := cfaAssignmentFacts{source: arena.Expr(a.LValue).Source}
	// unwrapLValue()
	unwrapped := a.LValue
	if d, ok := arena.Expr(a.LValue).Kind.(*hir.DesugaredAssignmentValueReference); ok {
		unwrapped = d.Expression
	}
	out.access, out.hasAccess = accessFactsOf(arena, unwrapped)
	// calleeReference (toReferenceImpl: through smart casts too)
	if t, ok := accessFactsOf(arena, unwrapLValueTarget(arena, a.LValue)); ok {
		out.symbol = t.symbol
	}
	return out, true
}

// unwrapLValueTarget unwraps smart casts and desugared assignment value references.
func unwrapLValueTarget(arena *hir.Body, id sema.ExprId) sema.ExprId {
	for {
		switch k := arena.Expr(id).Kind.(type) {
		case *hir.SmartCast:
			id = k.Original
		case *hir.DesugaredAssignmentValueReference:
			id = k.Expression
		default:
			return id
		}
	}
}

// cfaVariableDecl is the declaration of a variable of this file (symbol.fir; nil: none).
func (b *Transformer) cfaVariableDecl(c sema.CallableSymbol) *hir.Decl {
	o := c.Data().Origin
	switch o.Kind {
	case sema.OriginSource:
		if o.File == b.File.Id {
			return b.File.Arena.Decl(o.Decl)
		}
	case sema.OriginLocal:
		if o.File == b.File.Id {
			if a := b.cfaArena(o.Body); a != nil {
				return a.Decl(o.Decl)
			}
		}
	}
	return nil
}

// cfaSymbol is the symbol of the callable declaration key (declaration.symbol), in the
// resolution the graphs refer to (0: none).
func (b *Transformer) cfaSymbol(key dfa.DeclKey) sema.CallableSymbol {
	if key.Body == 0 {
		if s := b.FileDeclSymbol(key.Decl); s.Kind == resolver.DeclCallable {
			return s.Callable
		}
		return 0
	}
	symbols, ok := b.DeclSymbolsOf(key.Body)
	if !ok || int(key.Decl.Idx()) >= len(symbols) {
		return 0
	}
	if s := symbols[key.Decl.Idx()]; s.Kind == LocalCallable {
		return s.Callable
	}
	return 0
}

// cfaDecl is the resolved declaration key refers to (local declarations carry resolution
// results).
func (b *Transformer) cfaDecl(key dfa.DeclKey) *hir.Decl {
	if key.Body == 0 {
		return b.File.Arena.Decl(key.Decl)
	}
	if a := b.cfaArena(key.Body); a != nil && int(key.Decl.Idx()) < len(a.Decls) {
		return a.Decl(key.Decl)
	}
	return dfa.HirDecl(b.File, key)
}

// cfaEvaluatedInPlace is FirBasedSymbol.evaluatedInPlace of the declaration of a graph.
func (b *Transformer) cfaEvaluatedInPlace(owner dfa.GraphOwner) bool {
	if owner.Kind != dfa.OwnerDecl {
		return true
	}
	switch k := b.cfaDecl(owner.Decl).Kind.(type) {
	case *hir.AnonymousFunctionDecl:
		return k.Resolved != nil && k.Resolved.HasInvocationKind
	case *hir.ClassDecl:
		return k.IsAnonymousObject
	case *hir.ConstructorDecl:
		return true
	case *hir.FunctionDecl, *hir.AccessorDecl:
		return false
	}
	return true
}

// cfaEvaluatedInline is FirDeclaration.evaluatedInline of the declaration of a graph.
func (b *Transformer) cfaEvaluatedInline(owner dfa.GraphOwner) bool {
	if owner.Kind != dfa.OwnerDecl {
		return true
	}
	switch k := b.cfaDecl(owner.Decl).Kind.(type) {
	case *hir.AnonymousFunctionDecl:
		return k.Resolved != nil && k.Resolved.InlineStatus == hir.InlineStatusInline
	case *hir.ConstructorDecl:
		return true
	case *hir.FunctionDecl, *hir.AccessorDecl, *hir.ClassDecl:
		return false
	}
	return true
}

// cfaHasBackingField is FirProperty.hasBackingField of a property declared in this file.
func (b *Transformer) cfaHasBackingField(property dfa.DeclKey, symbol sema.CallableSymbol) bool {
	p, ok := b.cfaDecl(property).Kind.(*hir.PropertyDecl)
	if !ok {
		return false
	}
	status, ok := symbol.Data().Status.Get()
	if !ok {
		return false
	}
	accessors, _ := symbol.Data().Accessors.Get()
	field := accessors.BackingField
	return HasBackingField(p, status, func(d sema.DeclId) *hir.Decl { return b.cfaDecl(dfa.DeclKey{Body: property.Body, Decl: d}) }, func(code hir.Code) bool {
		if field == 0 {
			return false
		}
		a := b.cfaArena(code.Body)
		return a != nil && ArenaRefersTo(a, field)
	})
}

// cfaDiagnostic is reporter.reportOn(source, FACTORY, args) (false: a source without a node).
func (b *Transformer) cfaDiagnostic(source sema.Source, name string, args ...string) (resolver.Diagnostic, bool) {
	if source.Src.IsNone() {
		return resolver.Diagnostic{}, false
	}
	f := resolver.FactoryNamed(name)
	return resolver.Diagnostic{File: b.File.Id, Source: source, Positioning: f.Positioning, Factory: f.Name, Args: args, Severity: f.DefaultSeverity()}, true
}

func (b *Transformer) cfaUnit(owner dfa.DeclKey, hasOwner bool, analysis CfaAnalysis) CfaUnit {
	return CfaUnit{Owner: owner, HasOwner: hasOwner, Analysis: analysis, ImplicitPhase: b.Cfa.implicitPhase}
}

// ------------------------------------------------------------------ resolution hooks

// cfaMark: a possible analysis root is entered.
func (b *Transformer) cfaMark() cfaMarkT {
	return cfaMarkT{candidates: len(b.Cfa.candidates), replayed: len(b.Cfa.replayed)}
}

// cfaEnterLoop: a loop is entered.
func (b *Transformer) cfaEnterLoop(loop dfa.ExprRef) {
	b.Cfa.repeatables = append(b.Cfa.repeatables, loopRepeatable(loop))
}

// cfaEnterAnonymousFunction: the body of an anonymous function is entered; returns whether it is
// a repeatable statement, for cfaExitRepeatable.
func (b *Transformer) cfaEnterAnonymousFunction(function dfa.DeclKey) bool {
	k, ok := dfaHost{b}.InvocationKind(function)
	revisitable := ok && k.CanBeRevisited()
	if revisitable {
		b.Cfa.repeatables = append(b.Cfa.repeatables, lambdaRepeatable(function))
	}
	return revisitable
}

func (b *Transformer) cfaExitRepeatable() {
	b.Cfa.repeatables = b.Cfa.repeatables[:len(b.Cfa.repeatables)-1]
}

// cfaEnterDoWhileLoop: a `do`-`while` loop is entered (visitDoWhileLoop).
func (b *Transformer) cfaEnterDoWhileLoop() {
	b.Cfa.doWhileLoops = append(b.Cfa.doWhileLoops, doWhileLoop{})
}

// cfaEnterDoWhileCondition: the block of the innermost `do`-`while` loop is resolved; its
// condition follows.
func (b *Transformer) cfaEnterDoWhileCondition() {
	b.Cfa.doWhileLoops[len(b.Cfa.doWhileLoops)-1].inCondition = true
}

func (b *Transformer) cfaExitDoWhileLoop() {
	b.Cfa.doWhileLoops = b.Cfa.doWhileLoops[:len(b.Cfa.doWhileLoops)-1]
}

// cfaDeclareLocal: a local variable was declared (visitProperty); it belongs to the innermost
// `do`-`while` loop being resolved.
func (b *Transformer) cfaDeclareLocal(symbol sema.CallableSymbol) {
	if b.Cfa.replaying || len(b.Cfa.doWhileLoops) == 0 {
		return
	}
	l := &b.Cfa.doWhileLoops[len(b.Cfa.doWhileLoops)-1]
	l.properties = append(l.properties, doWhileProperty{symbol, slices.Clone(b.Cfa.repeatables)})
}

// cfaAccessInDoWhileCondition is visitQualifiedAccessExpression: an access, inside the condition
// of a `do`-`while` loop, to a variable declared in that loop makes the variable conditionally
// initialized: it is analyzed like a variable without initializer.
func (b *Transformer) cfaAccessInDoWhileCondition(access sema.ExprId) {
	if b.Cfa.replaying {
		return
	}
	inCondition := false
	for _, l := range b.Cfa.doWhileLoops {
		inCondition = inCondition || l.inCondition
	}
	if !inCondition {
		return
	}
	symbol := b.ResolvedCallable(access)
	if symbol == 0 {
		return
	}
	var repeatables []repeatable
	found := false
	for _, l := range b.Cfa.doWhileLoops {
		if !l.inCondition {
			continue
		}
		for _, p := range l.properties {
			if p.symbol == symbol {
				repeatables, found = p.repeatables, true
				break
			}
		}
		if found {
			break
		}
	}
	if !found || slices.Contains(b.Cfa.candidates, symbol) {
		return
	}
	b.Cfa.candidates = append(b.Cfa.candidates, symbol)
	for _, r := range repeatables {
		b.Cfa.declaredInRepeatable = append(b.Cfa.declaredInRepeatable, declaredIn{r, symbol})
	}
}

// cfaDeclareUninitializedLocal: a local variable without initializer and delegate was declared.
func (b *Transformer) cfaDeclareUninitializedLocal(symbol sema.CallableSymbol) {
	if b.Cfa.replaying {
		return
	}
	b.Cfa.candidates = append(b.Cfa.candidates, symbol)
	for _, r := range b.Cfa.repeatables {
		b.Cfa.declaredInRepeatable = append(b.Cfa.declaredInRepeatable, declaredIn{r, symbol})
	}
}

// cfaTakeCandidates takes the candidates declared since mark.
func (b *Transformer) cfaTakeCandidates(mark cfaMarkT) []sema.CallableSymbol {
	at := min(mark.candidates, len(b.Cfa.candidates))
	taken := slices.Clone(b.Cfa.candidates[at:])
	b.Cfa.candidates = b.Cfa.candidates[:at]
	if len(b.Cfa.candidates) == 0 && len(taken) == 0 {
		b.Cfa.declaredInRepeatable = nil
	}
	return taken
}

// cfaDiscard: the function entered at mark has a body that was published before: its graph was
// analyzed when the body was resolved. kotlinc does not analyze the graph again either, so the
// local variables of its default values (the only code resolved now) are never checked.
func (b *Transformer) cfaDiscard(mark cfaMarkT) { b.cfaTakeCandidates(mark) }

func (b *Transformer) cfaRecord(unit CfaUnit, ds []resolver.Diagnostic) {
	if len(ds) > 0 {
		b.Phase.recordCfaDiagnostics(b.File.Id, unit, ds)
	}
}

// cfaAnalyzeRoot is the local variable analysis of a root: graphs with the candidates declared
// since mark.
func (b *Transformer) cfaAnalyzeRoot(cfg *dfa.Cfg, owner dfa.DeclKey, hasOwner bool, graphs []dfa.GraphId, mark cfaMarkT) {
	candidates := b.cfaTakeCandidates(mark)
	if len(candidates) == 0 {
		return
	}
	declared := b.Cfa.declaredInRepeatable
	b.Cfa.declaredInRepeatable = nil
	var ds []resolver.Diagnostic
	for _, g := range graphs {
		ds = append(ds, analyzeLocalVariables(b, cfg, g, candidates, declared)...)
	}
	if len(b.Cfa.candidates) > 0 {
		// Variables of an enclosing root are still to be analyzed.
		b.Cfa.declaredInRepeatable = declared
	}
	b.cfaRecord(b.cfaUnit(owner, hasOwner, CfaLocalVariables), ds)
}

// cfaFunctionCompleted: the graph of a function (named or anonymous function, accessor,
// constructor) is complete.
func (b *Transformer) cfaFunctionCompleted(cfg *dfa.Cfg, function dfa.DeclKey, graph dfa.GraphId, hasGraph bool, mark cfaMarkT) {
	if !hasGraph || b.Cfa.replaying {
		return
	}
	if d, ok := checkFunctionReturn(b, cfg, function, graph); ok {
		b.cfaRecord(b.cfaUnit(function, true, CfaFunctionReturn), []resolver.Diagnostic{d})
	}
	b.cfaRecord(b.cfaUnit(function, true, CfaTailrec), checkTailrec(b, cfg, function, graph))
	// Roots: non-local functions and accessors (a constructor is part of its class graph).
	if function.Body == 0 {
		switch b.File.Arena.Decl(function.Decl).Kind.(type) {
		case *hir.FunctionDecl, *hir.AccessorDecl:
			b.cfaAnalyzeRoot(cfg, function, true, []dfa.GraphId{graph}, mark)
		}
	}
}

// cfaPropertyCompleted: the initializer graph of a property is complete.
func (b *Transformer) cfaPropertyCompleted(cfg *dfa.Cfg, property dfa.DeclKey, graph dfa.GraphId, hasGraph bool, mark cfaMarkT) {
	// A root only without the graph of its class or file (IMPLICIT_TYPES phase).
	if hasGraph && property.Body == 0 && b.Cfa.implicitPhase && !b.Cfa.replaying {
		b.cfaAnalyzeRoot(cfg, property, true, []dfa.GraphId{graph}, mark)
	}
}

// cfaClassCompleted: the member and static graphs of a class are complete.
func (b *Transformer) cfaClassCompleted(cfg *dfa.Cfg, class dfa.DeclKey, symbol sema.ClassSymbol, result dfa.CfgExitClassResult, mark cfaMarkT) {
	if !b.Cfa.replaying {
		analyzeMemberProperties(b, cfg, InitializationOwner{Class: class}, symbol, result.MemberGraph)
		b.cfaRecord(b.cfaUnit(class, true, CfaEnumCompanion), checkEnumCompanion(b, cfg, class, symbol, result.MemberGraph))
		b.cfaRecord(b.cfaUnit(class, true, CfaEnumEntries), checkEnumEntries(b, cfg, class, symbol, result.MemberGraph))
		if class.Body == 0 {
			graphs := []dfa.GraphId{result.MemberGraph}
			if result.HasStatic {
				graphs = append(graphs, result.StaticGraph)
			}
			b.cfaAnalyzeRoot(cfg, class, true, graphs, mark)
		}
	}
	if class.Body == 0 {
		b.Cfa.replayed = b.Cfa.replayed[:min(mark.replayed, len(b.Cfa.replayed))]
	}
}

// cfaFileCompleted: the file graph (the initializers of the top-level properties) is complete.
func (b *Transformer) cfaFileCompleted(cfg *dfa.Cfg, graph dfa.GraphId, hasGraph bool) {
	if hasGraph {
		analyzeMemberProperties(b, cfg, fileInitializationOwner, 0, graph)
		b.cfaAnalyzeRoot(cfg, dfa.DeclKey{}, false, []dfa.GraphId{graph}, cfaMarkT{})
	}
	b.Cfa.replayed = nil
}

// ------------------------------------------------------------------ opaque initializers

// cfaInitializationOwner is the class whose initialization graph the member being transformed
// belongs to, or the file (with its class symbol, 0 for the file; false elsewhere).
func (b *Transformer) cfaInitializationOwner() (InitializationOwner, sema.ClassSymbol, bool) {
	// The innermost container is the member itself.
	cs := b.Ctx.Containers
	if len(cs) == 0 || cs[len(cs)-1].Kind != ContainerCallable {
		return InitializationOwner{}, 0, false
	}
	if len(cs) < 2 {
		return InitializationOwner{}, 0, false
	}
	switch c := cs[len(cs)-2]; c.Kind {
	case ContainerClass:
		return InitializationOwner{Class: c.Decl}, c.Class, true
	case ContainerFile:
		return fileInitializationOwner, 0, true
	}
	return InitializationOwner{}, 0, false
}

// cfaInitializedBy: symbol is a property initialized by owner (a member of the class, or a
// top-level property of this file); its declaration (0: not one).
func (b *Transformer) cfaInitializedBy(symbol sema.CallableSymbol, owner sema.ClassSymbol) sema.DeclId {
	if symbol.Kind() != sema.CallableProperty {
		return 0
	}
	o := symbol.Data().Origin
	if o.Kind != sema.OriginSource || o.File != b.File.Id {
		return 0
	}
	var ownerId sema.ClassId
	if owner != 0 {
		ownerId = owner.ClassId()
	}
	if symbol.Data().DispatchClass != ownerId {
		return 0
	}
	return o.Decl
}

// opaqueEffect is what an opaque body does to the initialization of its owner.
type opaqueEffect uint8

const (
	opaqueNone opaqueEffect = iota
	// opaqueReads: it reads a property that may be uninitialized, or may not complete.
	opaqueReads
	// opaqueAssigns: it assigns a property of the owner.
	opaqueAssigns
)

// cfaScanOpaque is what an already published initializer or delegate of the non-local property
// does to the initialization of its owner, as far as a scan of its resolved arena can tell.
func (b *Transformer) cfaScanOpaque(property sema.DeclId, code hir.Code, ownerKey InitializationOwner, owner sema.ClassSymbol) opaqueEffect {
	return b.cfaScanOpaqueBody(property, code, ownerKey, owner, false)
}

// cfaScanOpaqueBody is cfaScanOpaque; for a delegate, the generated references to its property
// (the KProperty arguments of provideDelegate) are no recursion.
func (b *Transformer) cfaScanOpaqueBody(property sema.DeclId, code hir.Code, ownerKey InitializationOwner, owner sema.ClassSymbol, isDelegate bool) opaqueEffect {
	published := b.Phase.Resolved(b.File.Id, code.Body)
	if published == nil {
		return opaqueNone
	}
	arena := &published.Arena
	var members []sema.DeclId
	ownerIsEnum := false
	if ownerKey.IsFile {
		members = b.File.Declarations
	} else {
		c, ok := b.File.Arena.Decl(ownerKey.Class.Decl).Kind.(*hir.ClassDecl)
		if !ok {
			return opaqueNone
		}
		members = c.Declarations
		// The initializers of an enum class and of the objects of its entries are checked for
		// reads of entries that do not exist yet (enum entries).
		ownerIsEnum = c.ClassKind == sema.KindEnumClass || c.ClassKind == sema.KindEnumEntry
	}
	position := func(d sema.DeclId) int { return slices.Index(members, d) }
	// ... and for accesses to the companion of the enum class (enum companion).
	var enumCompanion sema.ClassSymbol
	if ownerIsEnum && owner != 0 {
		enumClass := owner
		if k, ok := b.R.ClassKind(owner); ok && k == sema.KindEnumEntry {
			enumClass = enumSuperClass(b, owner)
		}
		if enumClass != 0 {
			enumCompanion, _ = b.CompanionObjectSymbol(enumClass)
		}
	}
	usesCompanion := func(e *hir.Expr) bool {
		if enumCompanion == 0 {
			return false
		}
		switch k := e.Kind.(type) {
		case *hir.ResolvedQualifierExpr:
			return k.Q.Symbol == enumCompanion || k.Q.AccessedObject == enumCompanion
		case *hir.QualifiedAccess:
			return calleeUsesCompanion(&k.Callee, enumCompanion)
		case *hir.Call:
			return calleeUsesCompanion(&k.Callee, enumCompanion)
		}
		return false
	}
	// A body that refers to its own property was resolved while the type of the property was
	// being computed (a recursion error). Resolving it again, with the type known, would not
	// rebuild the same graph: it stays opaque. (A property with an explicit type can be published
	// early only for its explicit backing field, whose references to the property resolve the
	// same way again.)
	hasImplicitType := true
	if p, ok := b.File.Arena.Decl(property).Kind.(*hir.PropertyDecl); ok {
		_, hasImplicitType = b.File.Arena.TypeRef(p.ReturnType).Kind.(*hir.ImplicitTypeRef)
	}
	if hasImplicitType {
		for i := range arena.Exprs {
			if isDelegate && arena.Exprs[i].Source.Kind == sema.SrcDesugared {
				continue
			}
			switch arena.Exprs[i].Kind.(type) {
			case *hir.QualifiedAccess, *hir.Call, *hir.CallableReference:
				callee, _ := calleeAndResolved(arena.Exprs[i].Kind)
				if s := resolvedCallableOf(callee); s != 0 && b.cfaInitializedBy(s, owner) == property {
					return opaqueNone
				}
			}
		}
	}
	ownPosition, hasOwnPosition := 0, false
	effect := opaqueNone
	for i := range arena.Exprs {
		e := &arena.Exprs[i]
		// The initializer may not complete: the members after it may be unreachable.
		if e.Ty != 0 && ts.IsNothing(e.Ty) {
			effect = max(effect, opaqueReads)
		}
		if usesCompanion(e) {
			effect = max(effect, opaqueReads)
		}
		switch k := e.Kind.(type) {
		case *hir.Assignment:
			if t, ok := accessFactsOf(arena, unwrapLValueTarget(arena, k.LValue)); ok && t.symbol != 0 && b.cfaInitializedBy(t.symbol, owner) != 0 {
				return opaqueAssigns
			}
		case *hir.QualifiedAccess:
			s := resolvedCallableOf(&k.Callee)
			if ownerIsEnum && s != 0 && s.Kind() == sema.CallableEnumEntry {
				effect = max(effect, opaqueReads)
				continue
			}
			if s == 0 {
				continue
			}
			read := b.cfaInitializedBy(s, owner)
			if read == 0 {
				continue
			}
			// A property declared before this one with an initializer or delegate is initialized
			// here.
			initializedAtDeclaration := false
			if p, ok := b.File.Arena.Decl(read).Kind.(*hir.PropertyDecl); ok {
				initializedAtDeclaration = p.Initializer != nil || p.Delegate != nil
			}
			if !hasOwnPosition {
				ownPosition, hasOwnPosition = position(property), true
			}
			r := position(read)
			before := r >= 0 && ownPosition >= 0 && r < ownPosition
			if !(initializedAtDeclaration && before) {
				effect = max(effect, opaqueReads)
			}
		}
	}
	return effect
}

func calleeUsesCompanion(callee *hir.Reference, companion sema.ClassSymbol) bool {
	if callee.Kind == hir.RefBoundThis {
		bt := callee.BoundThis
		return bt.HasBound && bt.Bound.Kind == hir.ThisClass && bt.Bound.Class == companion
	}
	s := resolvedCallableOf(callee)
	return s != 0 && s.Data().DispatchClass == companion.ClassId()
}

// cfaInitializerNeedsReplay: the initializer init of the non-local property, already published
// by the IMPLICIT_TYPES phase, has to be resolved again for the initialization analysis of its
// owner (see the file comment).
func (b *Transformer) cfaInitializerNeedsReplay(property hir.DeclRef, init hir.Code) bool {
	if !property.IsFile || b.Cfa.implicitPhase || b.Cfa.replaying {
		return false
	}
	ownerKey, owner, ok := b.cfaInitializationOwner()
	if !ok {
		return false
	}
	return b.cfaScanOpaque(property.Id, init, ownerKey, owner) != opaqueNone
}

// cfaDelegateNeedsReplay is cfaInitializerNeedsReplay for the delegate of the non-local property.
func (b *Transformer) cfaDelegateNeedsReplay(property hir.DeclRef, delegate hir.Code) bool {
	if !property.IsFile || b.Cfa.implicitPhase || b.Cfa.replaying {
		return false
	}
	ownerKey, owner, ok := b.cfaInitializationOwner()
	if !ok {
		return false
	}
	return b.cfaScanOpaqueBody(property.Id, delegate, ownerKey, owner, true) != opaqueNone
}

// cfaReplay resolves the published body code again with f, to rebuild its graph nodes, and keeps
// the private result until the graph of its owner is analyzed. Returns the type and root of the
// published body, as resolveCode does.
func (b *Transformer) cfaReplay(code hir.Code, f func(root sema.ExprId) sema.ExprId) (sema.TypeId, sema.ExprId) {
	published := b.Phase.Resolved(b.File.Id, code.Body)
	if published == nil {
		panic("body: a replayed body is published")
	}
	replaying := b.Cfa.replaying
	b.Cfa.replaying = true
	var root sema.ExprId
	resolved := b.WithPrivateBody(code, func(r sema.ExprId) { root = f(r) })
	b.Cfa.replaying = replaying
	resolved.Root = root
	b.Cfa.replayed = append(b.Cfa.replayed, resolved)
	return published.Arena.Expr(published.Root).Ty, published.Root
}

// cfaOpaqueDelegate: the delegate of the non-local property is already published: it is not
// resolved again, so an assignment of a member inside it makes the initialization of the owner
// unknown.
func (b *Transformer) cfaOpaqueDelegate(property hir.DeclRef, delegate hir.Code) {
	if !property.IsFile || b.Cfa.implicitPhase || b.Cfa.replaying {
		return
	}
	ownerKey, owner, ok := b.cfaInitializationOwner()
	if !ok {
		return
	}
	if b.cfaScanOpaque(property.Id, delegate, ownerKey, owner) == opaqueAssigns && !slices.Contains(b.Cfa.unknownInitialization, ownerKey) {
		b.Cfa.unknownInitialization = append(b.Cfa.unknownInitialization, ownerKey)
	}
}

func (b *Transformer) cfaIsReplaying() bool { return b.Cfa.replaying }

// initializationNodes are the nodes of graph and of its subgraphs that take part in the
// initialization of a class or file: the subgraphs of class exit nodes (member functions of
// local classes) are left out when skipClassExits.
func initializationNodes(cfg *dfa.Cfg, graph dfa.GraphId, skipClassExits bool) []dfa.NodeId {
	var out []dfa.NodeId
	stack := []dfa.GraphId{graph}
	seen := map[dfa.GraphId]struct{}{}
	for len(stack) > 0 {
		g := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if _, ok := seen[g]; ok {
			continue
		}
		seen[g] = struct{}{}
		for _, n := range cfg.Graph(g).Nodes {
			out = append(out, n)
			if skipClassExits && cfg.Kind(n).Kind == dfa.NClassExit && cfg.Graph(cfg.N(n).Owner).ExitNode == n {
				continue
			}
			stack = append(stack, cfg.SubGraphs(n)...)
		}
	}
	return out
}
