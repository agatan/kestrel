package body

// The checks of the checker stage that read a completed control flow graph (see cfa.go).
//
// Port of crates/kestrel_resolve/src/body/cfa/{function_return,tailrec,enum_companion,
// enum_entries}.rs, themselves ports of compiler/fir/checkers/... /checkers/declaration/
// {FirFunctionReturnChecker,FirTailrecFunctionChecker (the graph-reading part),
// FirEnumCompanionInEnumConstructorCallChecker,FirEnumEntryInitializationChecker}.kt and of the
// traversal of analysis/cfa/VariableInitializationCheckProcessor.kt (runCheck,
// processQualifiedAccess, processSubGraphs) for enum entries, of kotlinc 2.4.21 (Kotlin project,
// Apache License 2.0).

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ------------------------------------------------------------------ function return

// checkFunctionReturn is checkHasReturnIfBlock (FirFunctionReturnChecker): a function with a
// block body and a return type other than Unit must not reach the end of its body.
func checkFunctionReturn(b *Transformer, cfg *dfa.Cfg, function dfa.DeclKey, graph dfa.GraphId) (resolver.Diagnostic, bool) {
	decl := b.cfaDecl(function)
	// Generated functions are not written with a body.
	if !decl.Source.IsReal() {
		return resolver.Diagnostic{}, false
	}
	switch k := decl.Kind.(type) {
	case *hir.AccessorDecl:
		if !k.IsGetter {
			return resolver.Diagnostic{}, false
		}
	case *hir.AnonymousFunctionDecl:
		if k.IsLambda {
			return resolver.Diagnostic{}, false
		}
	case *hir.FunctionDecl:
	default:
		return resolver.Diagnostic{}, false
	}
	exit := cfg.Graph(graph).ExitNode
	previous := cfg.N(exit).PreviousNodes
	blockExit, found := dfa.NodeId(0), false
	for i := len(previous) - 1; i >= 0; i-- {
		if cfg.Kind(previous[i]).Kind == dfa.NBlockExit {
			blockExit, found = previous[i], true
			break
		}
	}
	if !found || cfg.IsDead(blockExit) {
		return resolver.Diagnostic{}, false
	}
	// Without a known return type nothing is reported (it is an error of its own). The symbol of
	// an anonymous function gets its type when its call is completed: the declared type of
	// `fun(): T { }` is read from its type ref (an implicit one stands for Unit, or for an
	// expected type that is not checked here).
	var returnType sema.TypeId
	if f, ok := decl.Kind.(*hir.AnonymousFunctionDecl); ok {
		arena := b.cfaArena(function.Body)
		if arena == nil || f.ReturnType == 0 || int(f.ReturnType.Idx()) >= len(arena.TypeRefs) {
			return resolver.Diagnostic{}, false
		}
		typeRef := arena.TypeRef(f.ReturnType)
		if _, implicit := typeRef.Kind.(*hir.ImplicitTypeRef); implicit || typeRef.Ty == 0 {
			return resolver.Diagnostic{}, false
		}
		returnType = typeRef.Ty
	} else {
		s := b.cfaSymbol(function)
		if s == 0 {
			return resolver.Diagnostic{}, false
		}
		t, ok := s.Data().ReturnType.Get()
		if !ok {
			return resolver.Diagnostic{}, false
		}
		returnType = t
	}
	// A getter without a declared type has the type of its property, which is not known here
	// when it could not be read from the body (`val x = ... get() { }`): upstream then compares
	// the property type, here nothing is reported.
	if _, ok := decl.Kind.(*hir.AccessorDecl); ok && returnType.IsError() {
		return resolver.Diagnostic{}, false
	}
	if ts.IsUnit(b.FullyExpandedType(returnType)) {
		return resolver.Diagnostic{}, false
	}
	return b.cfaDiagnostic(decl.Source, "NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY")
}

// ------------------------------------------------------------------ tailrec

// tailrecCallKind is TailrecCallKind, ordered from least to most severe.
type tailrecCallKind uint8

const (
	tailrecValid tailrecCallKind = iota
	tailrecFollowingInstructions
	tailrecInsideTry
	tailrecWrongReceiver
	tailrecDefaultArguments
)

type exprInArena struct {
	body sema.BodyId
	expr sema.ExprId
}

// checkTailrec is FirTailrecFunctionChecker.check after the virtual-member check (a tailrec
// function must call itself only as the last thing it does, so that the call can be compiled
// into a loop). TAILREC_ON_VIRTUAL_MEMBER_ERROR, which needs no graph, belongs to the declaration
// checker.
func checkTailrec(b *Transformer, cfg *dfa.Cfg, function dfa.DeclKey, graph dfa.GraphId) []resolver.Diagnostic {
	decl := b.cfaDecl(function)
	// FirTailrecFunctionChecker is a function checker: `tailrec fun() {}` too.
	switch decl.Kind.(type) {
	case *hir.FunctionDecl, *hir.AnonymousFunctionDecl:
	default:
		return nil
	}
	if !decl.Source.IsReal() {
		return nil
	}
	symbol := b.cfaSymbol(function)
	if symbol == 0 {
		return nil
	}
	status, ok := symbol.Data().Status.Get()
	if !ok || !status.Has(sema.StatusTailrec) {
		return nil
	}
	returnTypeMayBeNullable := false
	if r, ok := symbol.Data().ReturnType.Get(); ok {
		returnTypeMayBeNullable = b.TC.CanBeNull(r, false)
	}
	ownerClass := symbol.Data().DispatchClass
	ownerIsSingleton := false
	if ownerClass != 0 {
		if c, ok := b.R.ClassLike(b.Session, ownerClass); ok {
			k, ok := b.R.ClassKind(c)
			ownerIsSingleton = ok && (k == sema.KindObject || k == sema.KindEnumEntry)
		}
	}
	parameterCount := 0
	if s := SignatureOf(symbol); s != nil {
		parameterCount = len(s.ValueParameters)
	}
	type call struct {
		at   exprInArena
		kind tailrecCallKind
	}
	// graph.traverse visits the subgraphs too (lambdas, local functions).
	var calls []call
	for _, n := range cfg.AllNodes(graph) {
		node := cfg.Kind(n)
		if node.Kind != dfa.NFunctionCallExit {
			continue
		}
		body, id := b.DerefXref(node.Expr)
		arena := b.cfaArena(body)
		e := exprAt(arena, id)
		if e == nil {
			continue
		}
		k, ok := e.Kind.(*hir.Call)
		if !ok || k.Callee.Kind != hir.RefResolvedNamed || k.Callee.ResolvedSymbol.Kind != hir.SymCallable {
			continue
		}
		target := k.Callee.ResolvedSymbol.Callable
		if target != symbol || target.Kind() != sema.CallableFunction {
			continue
		}
		argumentCount := len(k.Arguments)
		if k.Resolved != nil && k.Resolved.HasArgumentMapping {
			argumentCount = len(k.Resolved.ArgumentMapping)
		}
		var kind tailrecCallKind
		if argumentCount != parameterCount && status.Has(sema.StatusOverride) {
			// Overridden functions using default arguments at tail call are not included: KT-4285
			kind = tailrecDefaultArguments
		} else {
			sameReceiver := true
			if k.Resolved != nil && k.Resolved.DispatchReceiver != 0 {
				sameReceiver = ownerIsSingleton || isThisOfClass(arena.Expr(k.Resolved.DispatchReceiver), ownerClass)
			}
			switch {
			case !sameReceiver:
				kind = tailrecWrongReceiver
			case hasMoreFollowingInstructions(cfg, n, function, returnTypeMayBeNullable):
				kind = tailrecFollowingInstructions
			case !cfg.IsDead(n):
				kind = tailrecValid
			default:
				continue
			}
		}
		calls = append(calls, call{exprInArena{body, id}, kind})
	}
	// Tailrec calls inside `try` expressions (any part of them).
	insideTry := map[exprInArena]struct{}{}
	var bodies []sema.BodyId
	for _, c := range calls {
		if !slices.Contains(bodies, c.at.body) {
			bodies = append(bodies, c.at.body)
		}
	}
	for _, body := range bodies {
		arena := b.cfaArena(body)
		if arena == nil {
			continue
		}
		for i := range arena.Exprs {
			if _, ok := arena.Exprs[i].Kind.(*hir.Try); !ok {
				continue
			}
			var stack []sema.ExprId
			push := func(c sema.ExprId) { stack = append(stack, c) }
			forEachCheckedChild(arena.Exprs[i].Kind, push)
			for len(stack) > 0 {
				c := stack[len(stack)-1]
				stack = stack[:len(stack)-1]
				k := exprInArena{body, c}
				if _, seen := insideTry[k]; seen {
					continue
				}
				insideTry[k] = struct{}{}
				forEachCheckedChild(arena.Expr(c).Kind, push)
			}
		}
	}
	kinds := map[exprInArena]tailrecCallKind{}
	var order []exprInArena
	for _, c := range calls {
		kind := c.kind
		if _, ok := insideTry[c.at]; ok && kind < tailrecInsideTry {
			kind = tailrecInsideTry
		}
		if _, ok := kinds[c.at]; !ok {
			order = append(order, c.at)
		}
		kinds[c.at] = kind
	}
	var out []resolver.Diagnostic
	tailrecCount := 0
	for _, at := range order {
		var factory string
		switch kinds[at] {
		case tailrecValid:
			tailrecCount++
			continue
		case tailrecInsideTry:
			factory = "TAIL_RECURSION_IN_TRY_IS_NOT_SUPPORTED"
		default:
			factory = "NON_TAIL_RECURSIVE_CALL"
		}
		if arena := b.cfaArena(at.body); arena != nil {
			if d, ok := b.cfaDiagnostic(arena.Expr(at.expr).Source, factory); ok {
				out = append(out, d)
			}
		}
	}
	if tailrecCount == 0 {
		if d, ok := b.cfaDiagnostic(decl.Source, "NO_TAIL_CALLS_FOUND"); ok {
			out = append(out, d)
		}
	}
	return out
}

// forEachCheckedChild is the acceptChildren order of the checkers: the children of
// ForEachChild, with the resolved receivers and the mapped arguments of calls.
func forEachCheckedChild(kind hir.ExprKind, f func(sema.ExprId)) {
	ForEachChild(kind, f)
	var resolved *hir.ResolvedAccess
	var explicit sema.ExprId
	switch k := kind.(type) {
	case *hir.QualifiedAccess:
		resolved, explicit = k.Resolved, k.ExplicitReceiver
	case *hir.Call:
		resolved, explicit = k.Resolved, k.ExplicitReceiver
		if k.Resolved != nil && k.Resolved.HasArgumentMapping {
			for _, a := range k.Resolved.ArgumentMapping {
				f(a.Expr)
			}
		}
	}
	if resolved == nil {
		return
	}
	for _, r := range append([]sema.ExprId{resolved.DispatchReceiver, resolved.ExtensionReceiver}, resolved.ContextArguments...) {
		if r != 0 && r != explicit {
			f(r)
		}
	}
}

// isThisOfClass is dispatchReceiver is FirThisReceiverExpression &&
// calleeReference.boundSymbol == dispatchReceiverOwner.
func isThisOfClass(e *hir.Expr, owner sema.ClassId) bool {
	q, ok := e.Kind.(*hir.QualifiedAccess)
	if !ok || q.Callee.Kind != hir.RefBoundThis || owner == 0 {
		return false
	}
	bt := q.Callee.BoundThis
	return bt.HasBound && bt.Bound.Kind == hir.ThisClass && bt.Bound.Class.ClassId() == owner
}

// hasMoreFollowingInstructions is CFGNode.hasMoreFollowingInstructions.
func hasMoreFollowingInstructions(cfg *dfa.Cfg, node dfa.NodeId, function dfa.DeclKey, returnTypeMayBeNullable bool) bool {
	for _, next := range cfg.N(node).FollowingNodes {
		edge := cfg.EdgeTo(node, next)
		if !edge.Kind.UsedInCfa() || edge.Kind.IsDead() {
			continue
		}
		if edge.Kind.IsBack() {
			return true
		}
		n := cfg.Kind(next)
		var hasMore bool
		switch {
		case n.Kind == dfa.NFunctionExit:
			// Exiting another function: the call is inside a nested local function.
			return n.Decl != function
		case n.Kind == dfa.NElvisLhsExit && !returnTypeMayBeNullable:
			exit, ok := correspondingElvisExit(cfg, next)
			if !ok {
				return true
			}
			hasMore = hasMoreFollowingInstructions(cfg, exit, function, returnTypeMayBeNullable)
		case n.IsTailrecExit():
			hasMore = hasMoreFollowingInstructions(cfg, next, function, returnTypeMayBeNullable)
		default:
			return true
		}
		if hasMore {
			return true
		}
	}
	return false
}

// correspondingElvisExit is ElvisLhsExitNode.correspondingElvisExitNode.
func correspondingElvisExit(cfg *dfa.Cfg, lhsExit dfa.NodeId) (dfa.NodeId, bool) {
	for _, notNull := range cfg.N(lhsExit).FollowingNodes {
		if cfg.Kind(notNull).Kind != dfa.NElvisLhsIsNotNull {
			continue
		}
		for _, n := range cfg.N(notNull).FollowingNodes {
			if cfg.Kind(n).Kind == dfa.NElvisExit {
				return n, true
			}
		}
		return 0, false
	}
	return 0, false
}

// ------------------------------------------------------------------ enum companion

// checkEnumCompanion is FirEnumCompanionInEnumConstructorCallChecker.check for a completed class
// graph: the companion object of an enum class is initialized after its entries, so code that
// runs while the entries are created (their constructor arguments, the enum's initializers) must
// not use it.
func checkEnumCompanion(b *Transformer, cfg *dfa.Cfg, class dfa.DeclKey, symbol sema.ClassSymbol, memberGraph dfa.GraphId) []resolver.Diagnostic {
	classDecl, ok := dfa.HirDecl(b.File, class).Kind.(*hir.ClassDecl)
	if !ok {
		return nil
	}
	var enumClass sema.ClassSymbol
	switch classDecl.ClassKind {
	case sema.KindEnumClass:
		enumClass = symbol
	case sema.KindEnumEntry:
		// containingDeclarations.lastIsInstanceOrNull<FirRegularClassSymbol>(): the enum class of
		// the entry, its super class.
		enumClass = enumSuperClass(b, symbol)
		if enumClass == 0 {
			return nil
		}
	default:
		return nil
	}
	companion, ok := b.CompanionObjectSymbol(enumClass)
	if !ok {
		return nil
	}
	var out []resolver.Diagnostic
	analyzeEnumCompanionGraph(b, cfg, memberGraph, companion, enumClass, &out)
	if classDecl.ClassKind == sema.KindEnumEntry {
		for _, d := range classDecl.Declarations {
			key := dfa.DeclKey{Body: class.Body, Decl: d}
			if c, ok := dfa.HirDecl(b.File, key).Kind.(*hir.ConstructorDecl); ok && c.IsPrimary {
				if g, ok := cfg.GraphRef(key); ok {
					analyzeEnumCompanionGraph(b, cfg, g, companion, enumClass, &out)
				}
				break
			}
		}
	}
	return out
}

// enumSuperClass is the enum class among the supertypes of symbol (0: none).
func enumSuperClass(b *Transformer, symbol sema.ClassSymbol) sema.ClassSymbol {
	supertypes, ok := symbol.Data().Supertypes.Get()
	if !ok {
		return 0
	}
	for _, s := range supertypes {
		t := b.FullyExpandedType(s)
		if t.Kind() != sema.KClass {
			continue
		}
		c, ok := b.R.ClassLike(b.Session, t.ClassId())
		if !ok {
			continue
		}
		if k, ok := b.R.ClassKind(c); ok && k == sema.KindEnumClass {
			return c
		}
	}
	return 0
}

// analyzeEnumCompanionGraph is analyzeGraph.
func analyzeEnumCompanionGraph(b *Transformer, cfg *dfa.Cfg, graph dfa.GraphId, companion, enumClass sema.ClassSymbol, out *[]resolver.Diagnostic) {
	for _, node := range cfg.Graph(graph).Nodes {
		for _, sub := range cfg.SubGraphs(node) {
			g := cfg.Graph(sub)
			descend := false
			switch g.Kind {
			case dfa.GraphAnonymousFunctionCalledInPlace, dfa.GraphPropertyInitializer, dfa.GraphClassInitializer:
				descend = true
			case dfa.GraphClass:
				if g.Declaration.Kind == dfa.OwnerDecl {
					c, ok := b.cfaDecl(g.Declaration.Decl).Kind.(*hir.ClassDecl)
					descend = ok && c.IsAnonymousObject
				}
			}
			if descend {
				analyzeEnumCompanionGraph(b, cfg, sub, companion, enumClass, out)
			}
		}
		n := cfg.Kind(node)
		if n.Kind != dfa.NQualifiedAccess && n.Kind != dfa.NFunctionCallExit {
			continue
		}
		body, id := b.DerefXref(n.Expr)
		arena := b.cfaArena(body)
		e := exprAt(arena, id)
		if e == nil {
			continue
		}
		var explicit sema.ExprId
		var resolved *hir.ResolvedAccess
		var callee *hir.Reference
		switch k := e.Kind.(type) {
		case *hir.QualifiedAccess:
			explicit, resolved, callee = k.ExplicitReceiver, k.Resolved, &k.Callee
		case *hir.Call:
			explicit, resolved, callee = k.ExplicitReceiver, k.Resolved, &k.Callee
		default:
			continue
		}
		// allReceiverExpressions.
		var receivers []sema.ExprId
		if explicit != 0 {
			receivers = append(receivers, explicit)
		}
		if resolved != nil {
			for _, r := range []sema.ExprId{resolved.DispatchReceiver, resolved.ExtensionReceiver} {
				if r != 0 {
					receivers = append(receivers, r)
				}
			}
			receivers = append(receivers, resolved.ContextArguments...)
		}
		isStaticCallee := func() bool {
			if callee.Kind != hir.RefResolvedNamed || callee.ResolvedSymbol.Kind != hir.SymCallable {
				return false
			}
			st, ok := callee.ResolvedSymbol.Callable.Data().Status.Get()
			return ok && st.Has(sema.StatusStatic)
		}
		for _, r := range receivers {
			if enumCompanionClassSymbolOf(b, arena.Expr(unwrapSmartCastIn(arena, r)), isStaticCallee) != companion {
				continue
			}
			source := arena.Expr(r).Source
			if source.Src.IsNone() {
				source = e.Source
			}
			if d, ok := b.cfaDiagnostic(source, "UNINITIALIZED_ENUM_COMPANION", enumClass.ClassId().ShortName().String()); ok {
				*out = append(*out, d)
			}
			break
		}
	}
}

// enumCompanionClassSymbolOf is getClassSymbol (0: none).
func enumCompanionClassSymbolOf(b *Transformer, e *hir.Expr, isStaticCallee func() bool) sema.ClassSymbol {
	switch k := e.Kind.(type) {
	case *hir.ResolvedQualifierExpr:
		q := k.Q
		if b.R.Language(b.Session).Supports(ts.FixedUninitializedEnumCompanionCheck) {
			// resolvedSymbolOrCompanionSymbol(): the accessed object, which is the companion of
			// the expansion of a type alias.
			if q.ResolvedToCompanionObject {
				return q.AccessedObject
			}
			return q.Symbol
		}
		if isStaticCallee() && e.Source.Src.IsNone() {
			// Before companion blocks, unqualified accesses to static members had no dispatch
			// receiver.
			return 0
		}
		s := q.Symbol
		if s == 0 {
			return 0
		}
		expanded := s
		if _, ok := b.R.ClassKind(s); !ok {
			alias, ok := s.Data().AliasExpansion.Get()
			if !ok {
				return 0
			}
			t := b.FullyExpandedType(alias)
			if t.Kind() != sema.KClass {
				return 0
			}
			c, ok := b.R.ClassLike(b.Session, t.ClassId())
			if !ok {
				return 0
			}
			expanded = c
		}
		if c, ok := b.CompanionObjectSymbol(expanded); ok {
			return c
		}
		return expanded
	case *hir.QualifiedAccess:
		if k.Callee.Kind == hir.RefBoundThis {
			bt := k.Callee.BoundThis
			if bt.HasBound && bt.Bound.Kind == hir.ThisClass {
				return bt.Bound.Class
			}
		}
	}
	return 0
}

// ------------------------------------------------------------------ enum entries

// checkEnumEntries is FirEnumEntryInitializationChecker.check for the completed member graph of
// class: the entries of an enum class are created in declaration order, after which nothing else
// of the class has run. Code that runs while an instance is created (property initializers,
// `init` blocks, constructor arguments of an entry) must not read an entry that does not exist
// yet: UNINITIALIZED_ENUM_ENTRY. For the enum class every entry is uninitialized; for the object
// of an entry, the entry itself and those declared after it. Runs once for the enum class and
// once for the object of each entry, instead of once for the enum class with a loop over its
// entries.
func checkEnumEntries(b *Transformer, cfg *dfa.Cfg, class dfa.DeclKey, symbol sema.ClassSymbol, memberGraph dfa.GraphId) []resolver.Diagnostic {
	if !b.R.Language(b.Session).Supports(ts.ProperUninitializedEnumEntryAccessAnalysis) {
		return nil
	}
	classDecl, ok := b.cfaDecl(class).Kind.(*hir.ClassDecl)
	if !ok {
		return nil
	}
	var uninitialized []sema.CallableSymbol
	switch {
	case classDecl.ClassKind == sema.KindEnumClass && class.Body == 0:
		// checkClass(declaration, enumEntrySymbols)
		for _, e := range enumEntries(b, class) {
			uninitialized = append(uninitialized, e.symbol)
		}
	case classDecl.ClassKind == sema.KindEnumEntry:
		// checkEnumEntries: the object of an entry, with the entries before it removed.
		enumClass := enumSuperClass(b, symbol)
		if enumClass == 0 {
			return nil
		}
		o := enumClass.Data().Origin
		if o.Kind != sema.OriginSource || o.File != b.File.Id {
			return nil
		}
		all := enumEntries(b, dfa.DeclKey{Decl: o.Decl})
		own := -1
		for i, e := range all {
			if e.hasInitializer && e.initializer == class.Body {
				own = i
				break
			}
		}
		if own < 0 {
			return nil
		}
		for _, e := range all[own:] {
			uninitialized = append(uninitialized, e.symbol)
		}
	default:
		return nil
	}
	if len(uninitialized) == 0 {
		return nil
	}
	var out []resolver.Diagnostic
	runEnumEntries(b, cfg, memberGraph, uninitialized, false, &out)
	return out
}

type enumEntry struct {
	symbol sema.CallableSymbol
	// initializer is the body of the initializer (the anonymous object of an entry with
	// arguments or a body; hasInitializer false: none).
	initializer    sema.BodyId
	hasInitializer bool
}

// enumEntries are the entries of the enum class class in declaration order.
func enumEntries(b *Transformer, class dfa.DeclKey) []enumEntry {
	c, ok := b.cfaDecl(class).Kind.(*hir.ClassDecl)
	if !ok {
		return nil
	}
	var out []enumEntry
	for _, d := range c.Declarations {
		key := dfa.DeclKey{Body: class.Body, Decl: d}
		e, ok := b.cfaDecl(key).Kind.(*hir.EnumEntryDecl)
		if !ok {
			continue
		}
		s := b.cfaSymbol(key)
		if s == 0 {
			continue
		}
		entry := enumEntry{symbol: s}
		if e.Initializer != nil {
			entry.initializer, entry.hasInitializer = e.Initializer.Body, true
		}
		out = append(out, entry)
	}
	return out
}

// runEnumEntries is runCheck with the info of every node empty
// (EnumEntryInitializationInfoData.getValue): no entry is ever initialized inside the graph.
func runEnumEntries(b *Transformer, cfg *dfa.Cfg, graph dfa.GraphId, uninitialized []sema.CallableSymbol, doNotReport bool, out *[]resolver.Diagnostic) {
	for _, node := range cfg.Graph(graph).Nodes {
		switch n := cfg.Kind(node); n.Kind {
		case dfa.NQualifiedAccess:
			// processQualifiedAccess; hasMatchingReceiver is always true here.
			if doNotReport {
				continue
			}
			access, ok := b.cfaAccess(n.Expr)
			if !ok || access.isInvokeReceiver || access.isError || access.symbol == 0 || !slices.Contains(uninitialized, access.symbol) {
				continue
			}
			if d, ok := b.cfaDiagnostic(access.source, "UNINITIALIZED_ENUM_ENTRY", access.symbol.Name().String()); ok {
				*out = append(*out, d)
			}
		case dfa.NVariableDeclarationExit, dfa.NVariableAssignment, dfa.NFunctionCallEnter:
			// An implicit invoke on an enum entry is a call of the entry's member, not handled
			// (FirImplicitInvokeCall branch of runCheck).
		default:
			// processSubGraphs: member functions (the subgraphs of the class exit node) are not
			// part of the initialization.
			if g := cfg.Graph(graph); g.ExitNode == node && g.Kind == dfa.GraphClass {
				continue
			}
			for _, sub := range cfg.SubGraphs(node) {
				// Reads in functions and lambdas that are not called in place are allowed.
				k := cfg.Graph(sub).Kind
				later := k == dfa.GraphFunction || k == dfa.GraphAnonymousFunction || k == dfa.GraphLocalFunction
				runEnumEntries(b, cfg, sub, uninitialized, doNotReport || later, out)
			}
		}
	}
}
