package checkers

// Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
// expression/{FirConventionFunctionCallChecker,FirForLoopChecker,FirAssignmentOperatorCallChecker}.kt
// and declaration/FirDestructuringDeclarationChecker.kt from the Kotlin project (Copyright
// 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
// Modified: translated to Go (from the Rust port).
//
// A convention call (`a[i]`, `for (x in c)`, `val (a, b) = p`) that does not resolve is reported
// as the missing convention (NO_GET_METHOD, ITERATOR_MISSING, COMPONENT_FUNCTION_MISSING, ...),
// not as the unresolved reference of its desugared call. The error-node collector therefore
// skips the diagnostics of these calls, and the kind of the cone diagnostic is recorded when it
// is created (body.ConventionCallError: candidates do not outlive call resolution).
//
// Differences from upstream:
//   - ConeConstraintSystemHasContradiction is a ConvInapplicableCandidate with
//     SystemHasContradiction (a candidate that became inapplicable during completion).
//   - FirDestructuringDeclarationChecker runs per block over a destructuring declaration's
//     container and entries; as in kotlinc 2.4.21 the reported type is the type of the
//     destructured variable (the element type of a `for` loop). The name-based destructuring
//     diagnostics of later language versions (DESTRUCTURING_SHORT_FORM_*, UNSUPPORTED_FEATURE)
//     are not ported.

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/body"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
	"github.com/agatan/ktrs/go/internal/syntax"
)

// calleeError is the call diagnostic of an erroneous callee reference
// (`calleeReference.diagnostic`).
func calleeError(ctx *Context, call ExprNode, callee *hir.Reference) *body.CallDiagnostic {
	var id hir.ConeDiagnosticId
	switch {
	case callee.Kind == hir.RefConeError, callee.Kind == hir.RefWithCandidate && callee.ConeDiagnostic != 0:
		id = callee.ConeDiagnostic
	case callee.Kind == hir.RefResolvedError && callee.ResolvedError != nil:
		id = callee.ResolvedError.Diagnostic
	default:
		return nil
	}
	if call.Arena.Body == 0 {
		return nil
	}
	if c := ctx.Bodies.Cone(call.Arena.Body, id); c != nil && c.Kind == body.ConeCall {
		return c.Call
	}
	return nil
}

func isErrorReference(callee *hir.Reference) bool {
	switch callee.Kind {
	case hir.RefConeError, hir.RefResolvedError, hir.RefError:
		return true
	case hir.RefWithCandidate:
		return callee.ConeDiagnostic != 0
	}
	return false
}

func conventionCalleeOf(e *hir.Expr) *hir.Reference {
	switch k := e.Kind.(type) {
	case *hir.Call:
		return &k.Callee
	case *hir.ComponentCall:
		return &k.Callee
	case *hir.QualifiedAccess:
		return &k.Callee
	}
	return nil
}

func calleeNameAndSource(callee *hir.Reference) (sema.Name, sema.Source, bool) {
	switch callee.Kind {
	case hir.RefNamed, hir.RefConeError, hir.RefWithCandidate, hir.RefResolvedNamed:
		return callee.Name, callee.Source, true
	case hir.RefResolvedError:
		if callee.ResolvedError != nil {
			return callee.ResolvedError.Name, callee.ResolvedError.Source, true
		}
	}
	return 0, sema.Source{}, false
}

// resolvedNamedFunction is `toResolvedNamedFunctionSymbol()` of a successfully resolved callee.
func resolvedNamedFunction(callee *hir.Reference) sema.CallableSymbol {
	if callee.Kind == hir.RefResolvedNamed && callee.ResolvedSymbol.Kind == hir.SymCallable && callee.ResolvedSymbol.Callable.Kind() == sema.CallableFunction {
		return callee.ResolvedSymbol.Callable
	}
	return 0
}

// --------------------------------------------------------- FirConventionFunctionCallChecker

// conventionFunctionCallChecker is FirConventionFunctionCallChecker: NOT_FUNCTION_AS_OPERATOR,
// NO_GET_METHOD / NO_SET_METHOD and COMPARE_TO_TYPE_MISMATCH.
func conventionFunctionCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	// A component call is a function call (`FirComponentCall`).
	var callee *hir.Reference
	origin := hir.OriginRegular
	var resolved *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.Call:
		callee, origin, resolved = &k.Callee, k.Origin, k.Resolved
	case *hir.ComponentCall:
		callee, resolved = &k.Callee, k.Resolved
	default:
		return
	}
	var dispatch, extension sema.ExprId
	if resolved != nil {
		dispatch, extension = resolved.DispatchReceiver, resolved.ExtensionReceiver
	}
	// A delegate operator found as a property with `invoke`: body resolution keeps the call of
	// the property itself (no separate receiver access carries ConeNotFunctionAsOperator).
	if callee.Kind == hir.RefResolvedNamed && callee.ResolvedSymbol.Kind == hir.SymCallable &&
		(e.Expr.Source.IsDesugared(sema.DDelegatedPropertyGetter) || e.Expr.Source.IsDesugared(sema.DDelegatedPropertySetter)) {
		if property := callee.ResolvedSymbol.Callable; property.Kind() == sema.CallableProperty {
			r.Report(callee.Source, "NOT_FUNCTION_AS_OPERATOR", "Property", resolver.RenderSym(ctx.R, ctx.Session, resolver.CallableSym(property)))
			return
		}
	}
	onDispatch := checkNotFunctionAsOperator(ctx, *e, callee, dispatch, dispatch, r)
	onExtension := checkNotFunctionAsOperator(ctx, *e, callee, dispatch, extension, r)
	// `checkCompareToTypeMismatch`
	if !onDispatch && !onExtension && origin == hir.OriginOperator && !isErrorReference(callee) {
		if name, _, ok := calleeNameAndSource(callee); ok && e.Expr.Ty != 0 && name.String() == "compareTo" {
			t := e.Expr.Ty
			expanded := fullyExpanded(ctx, t)
			isInt := expanded.Kind() == sema.KClass && expanded.ClassId() == sema.StandardClassIDs().Int && !expanded.IsMarkedNullable()
			if !isInt && !ts.HasError(expanded) {
				r.Report(e.Expr.Source, "COMPARE_TO_TYPE_MISMATCH", renderType(t))
			}
		}
	}
	// `checkNoGetSetMethods`
	name, source, ok := calleeNameAndSource(callee)
	if !ok || !source.IsDesugared(sema.DArrayAccessNameReference) {
		return
	}
	if c := calleeError(ctx, *e, callee); c == nil || !c.IsUnresolvedName {
		return
	}
	switch name.String() {
	case "get":
		r.Report(source, "NO_GET_METHOD")
	case "set":
		r.Report(source, "NO_SET_METHOD")
	}
}

// checkNotFunctionAsOperator: a property or object used as an operator through its `invoke`
// (ConeNotFunctionAsOperator on the receiver of the `invoke` call); true when
// NOT_FUNCTION_AS_OPERATOR was reported.
func checkNotFunctionAsOperator(ctx *Context, call ExprNode, callee *hir.Reference, dispatch, receiver sema.ExprId, r *Reporter) bool {
	if dispatch != 0 {
		if t := call.Arena.Expr(dispatch).Ty; t != 0 && t.Kind() == sema.KDynamic {
			return false
		}
	}
	if receiver == 0 {
		return false
	}
	unwrapped := unwrapSmartcastNode(call.at(receiver))
	var nonFatal []hir.ConeDiagnosticId
	switch k := unwrapped.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		if k.Resolved != nil {
			nonFatal = k.Resolved.NonFatalDiagnostics
		}
	case *hir.Call:
		if k.Resolved != nil {
			nonFatal = k.Resolved.NonFatalDiagnostics
		}
	case *hir.CallableReference:
		if k.Resolved != nil {
			nonFatal = k.Resolved.NonFatalDiagnostics
		}
	case *hir.ComponentCall:
		if k.Resolved != nil {
			nonFatal = k.Resolved.NonFatalDiagnostics
		}
	case *hir.ResolvedQualifierExpr:
		nonFatal = k.Q.NonFatalDiagnostics
	default:
		return false
	}
	if call.Arena.Body == 0 {
		return false
	}
	var symbol hir.ResolvedSymbol
	found := false
	for _, d := range nonFatal {
		if c := ctx.Bodies.Cone(call.Arena.Body, d); c != nil && c.Kind == body.ConeNotFunctionAsOperator {
			symbol, found = c.Symbol, true
			break
		}
	}
	if !found {
		return false
	}
	if t := unwrapped.Expr.Ty; t != 0 {
		if cid := t.ClassId(); cid != 0 && cid.ShortName().String() == "iterator" {
			r.Report(unwrapped.Expr.Source, "ITERATOR_MISSING")
			return false
		}
	}
	// Not reported for an ambiguous operator.
	if c := calleeError(ctx, call, callee); c != nil && c.Factory == "ASSIGN_OPERATOR_AMBIGUITY" {
		return false
	}
	var kind, rendered string
	switch symbol.Kind {
	case hir.SymCallable:
		kind = "Object"
		if symbol.Callable.Kind() == sema.CallableProperty {
			kind = "Property"
		}
		rendered = resolver.RenderSym(ctx.R, ctx.Session, resolver.CallableSym(symbol.Callable))
	case hir.SymClass:
		kind, rendered = "Object", resolver.RenderSym(ctx.R, ctx.Session, resolver.ClassSym(symbol.Class))
	default:
		return false
	}
	// Reported on the callee reference of the call (the operator).
	_, source, ok := calleeNameAndSource(callee)
	if !ok {
		return false
	}
	r.Report(source, "NOT_FUNCTION_AS_OPERATOR", kind, rendered)
	return true
}

// --------------------------------------------------------- FirAssignmentOperatorCallChecker

// assignmentOperatorCallChecker is FirAssignmentOperatorCallChecker.
func assignmentOperatorCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok || k.Origin != hir.OriginOperator {
		return
	}
	function := resolvedNamedFunction(&k.Callee)
	if function == 0 {
		return
	}
	// `FirOperationNameConventions.ASSIGNMENT_NAMES`
	var operator string
	switch function.Name().String() {
	case "plusAssign":
		operator = "+="
	case "minusAssign":
		operator = "-="
	case "timesAssign":
		operator = "*="
	case "divAssign":
		operator = "/="
	case "remAssign":
		operator = "%="
	default:
		return
	}
	t := e.Expr.Ty
	if t == 0 || ts.IsUnit(fullyExpanded(ctx, t)) {
		return
	}
	r.Report(e.Expr.Source, "ASSIGNMENT_OPERATOR_SHOULD_RETURN_UNIT", resolver.RenderSym(ctx.R, ctx.Session, resolver.CallableSym(function)), operator)
}

// ------------------------------------------------------------------------ FirForLoopChecker

type forLoopFactories struct {
	ambiguity, missing, noneApplicable, nullableReceiver string
}

// forLoopParts are the parts of a desugared `for` loop block (statements[0] is the
// `<iterator>` variable, statements[1] the `while` loop over `hasNext()`).
type forLoopParts struct {
	iteratorCall ExprNode
	// rangeSource is `iteratorCall.explicitReceiver?.source ?: iteratorCall.source`.
	rangeSource sema.Source
	// rangeExpr is the `in` expression (the explicit receiver of the `iterator()` call).
	rangeExpr   ExprNode
	hasRange    bool
	hasNextCall ExprNode
	loopBody    ExprNode
}

func forLoopOf(e ExprNode) (forLoopParts, bool) {
	var parts forLoopParts
	if !e.Expr.Source.IsDesugared(sema.DDesugaredForLoop) {
		return parts, false
	}
	block, ok := e.Expr.Kind.(*hir.Block)
	if !ok || len(block.Statements) < 2 || !block.Statements[0].IsDecl || block.Statements[1].IsDecl {
		return parts, false
	}
	iterator := e.Arena.Decl(block.Statements[0].Decl)
	p, ok := iterator.Kind.(*hir.PropertyDecl)
	if !ok || !iterator.Source.IsDesugared(sema.DDesugaredForLoop) {
		return parts, false
	}
	loop, ok := e.Arena.Expr(block.Statements[1].Expr).Kind.(*hir.While)
	if !ok || p.Initializer == nil {
		return parts, false
	}
	parts.iteratorCall = e.at(p.Initializer.Root)
	call, ok := parts.iteratorCall.Expr.Kind.(*hir.Call)
	if !ok {
		return parts, false
	}
	parts.rangeSource = parts.iteratorCall.Expr.Source
	if call.ExplicitReceiver != 0 {
		if s := e.Arena.Expr(call.ExplicitReceiver).Source; !s.Src.IsNone() {
			parts.rangeSource = s
		}
		parts.rangeExpr, parts.hasRange = e.at(call.ExplicitReceiver), true
	}
	parts.hasNextCall = e.at(loop.Condition)
	if _, ok := parts.hasNextCall.Expr.Kind.(*hir.Call); !ok {
		return parts, false
	}
	parts.loopBody = e.at(loop.Block)
	return parts, true
}

// childOfKinds is the first child of node with one of the kinds.
func childOfKinds(t *syntax.Tree, node syntax.NodeID, kinds ...syntax.Kind) (syntax.NodeID, bool) {
	for c, end := node+1, t.SubtreeEnd(node); c < end; c = t.SubtreeEnd(c) {
		for _, k := range kinds {
			if t.Kind(c) == k {
				return c, true
			}
		}
	}
	return 0, false
}

// forLoopChecker is FirForLoopChecker.
func forLoopChecker(ctx *Context, e *ExprNode, r *Reporter) {
	loop, ok := forLoopOf(*e)
	if !ok {
		return
	}
	source := loop.rangeSource
	iterator := forLoopFactories{ambiguity: "ITERATOR_AMBIGUITY", missing: "ITERATOR_MISSING", nullableReceiver: "ITERATOR_ON_NULLABLE"}
	if checkSpecialFunctionCall(ctx, loop.iteratorCall, source, &iterator, r) {
		return
	}
	hasNext := forLoopFactories{ambiguity: "HAS_NEXT_FUNCTION_AMBIGUITY", missing: "HAS_NEXT_MISSING", noneApplicable: "HAS_NEXT_FUNCTION_NONE_APPLICABLE"}
	checkSpecialFunctionCall(ctx, loop.hasNextCall, source, &hasNext, r)

	block, ok := loop.loopBody.Expr.Kind.(*hir.Block)
	if !ok || len(block.Statements) == 0 || !block.Statements[0].IsDecl {
		return
	}
	parameter := e.Arena.Decl(block.Statements[0].Decl)
	p, ok := parameter.Kind.(*hir.PropertyDecl)
	if !ok || p.Initializer == nil {
		return
	}
	nextCall := e.at(p.Initializer.Root)
	if _, ok := nextCall.Expr.Kind.(*hir.Call); !ok || !nextCall.Expr.Source.IsDesugared(sema.DDesugaredForLoop) {
		return
	}
	next := forLoopFactories{ambiguity: "NEXT_AMBIGUITY", missing: "NEXT_MISSING", noneApplicable: "NEXT_NONE_APPLICABLE"}
	checkSpecialFunctionCall(ctx, nextCall, source, &next, r)

	// `loopParameterSource.valOrVarKeyword`
	parameterSource := parameter.Source
	if !parameterSource.Src.IsNone() && ctx.Tree != nil {
		if keyword, ok := childOfKinds(ctx.Tree, syntax.NodeID(parameterSource.Src), syntax.VAL_KEYWORD, syntax.VAR_KEYWORD); ok {
			text := "var"
			if ctx.Tree.Kind(keyword) == syntax.VAL_KEYWORD {
				text = "val"
			}
			r.Report(parameterSource, "VAL_OR_VAR_ON_LOOP_PARAMETER", text)
		}
	}
}

// checkSpecialFunctionCall is `checkSpecialFunctionCall`: whether the call has an error.
func checkSpecialFunctionCall(ctx *Context, call ExprNode, source sema.Source, factories *forLoopFactories, r *Reporter) bool {
	callee := conventionCalleeOf(call.Expr)
	if callee == nil {
		return false
	}
	if !isErrorReference(callee) {
		if function := resolvedNamedFunction(callee); function != 0 {
			if !resolver.CallableStatus(ctx.R, function).Has(sema.StatusOperator) {
				r.Report(source, "OPERATOR_MODIFIER_REQUIRED", resolver.RenderSymbolWithContainingDeclaration(ctx.R, ctx.Session, resolver.CallableSym(function)))
			}
		}
		return false
	}
	c := calleeError(ctx, call, callee)
	if c == nil || c.Convention == nil {
		return true
	}
	switch err := c.Convention; err.Kind {
	case body.ConvAmbiguity:
		factory := factories.ambiguity
		if factories.noneApplicable != "" && !err.IsSuccess {
			factory = factories.noneApplicable
		}
		r.Report(source, factory, err.Candidates)
	case body.ConvUnresolvedName:
		r.Report(source, factories.missing)
	case body.ConvInapplicableWrongReceiver:
		if factories.noneApplicable != "" {
			r.Report(source, factories.noneApplicable, err.Candidates)
		} else {
			// Only `iterator()` has no NONE_APPLICABLE factory.
			r.Report(source, factories.missing)
		}
	case body.ConvInapplicableCandidate:
		// `is ConeConstraintSystemHasContradiction`: ITERATOR_MISSING for `iterator()` only.
		if err.SystemHasContradiction {
			if callee.Name.String() == "iterator" {
				r.Report(source, factories.missing)
			}
			return true
		}
		for _, problem := range err.Problems {
			if problem.UnsafeReceiver != 0 {
				switch {
				case factories.nullableReceiver != "":
					r.Report(source, factories.nullableReceiver, renderType(problem.UnsafeReceiver))
				case factories.noneApplicable != "":
					r.Report(source, factories.noneApplicable, err.Candidate)
				default:
					panic("checkers: a for-loop convention has a nullable receiver or a none-applicable factory")
				}
				return true
			}
			r.Report(source, "OPERATOR_MODIFIER_REQUIRED", problem.NonOperator)
		}
	}
	return true
}

// -------------------------------------------------------- FirDestructuringDeclarationChecker

// destructured is what a positional destructuring declaration destructures
// (`originalDestructuringDeclarationOrInitializer`).
type destructured struct {
	// source is the initializer of `val (a, b) = initializer`, the range of
	// `for ((a, b) in range)`, the parameter of `{ (a, b) -> }`.
	source sema.Source
	// ty is the type of the destructured variable.
	ty sema.TypeId
	// isValueParameter is `originalDestructuringDeclaration is FirValueParameter`.
	isValueParameter bool
}

// destructuringContainer is the variable holding a destructured value.
type destructuringContainer struct {
	id           sema.DeclId
	symbol       sema.CallableSymbol
	destructured *destructured
}

func nodeKindIs(ctx *Context, s sema.Source, kind syntax.Kind) bool {
	return !s.Src.IsNone() && ctx.Tree != nil && ctx.Tree.Kind(syntax.NodeID(s.Src)) == kind
}

// destructuringDeclarationChecker is FirDestructuringDeclarationChecker, over the statements of
// a block: the variable holding the destructured value (`<destruct>`) followed by its entries,
// or the entries of the destructured parameters of a lambda.
func destructuringDeclarationChecker(ctx *Context, e *ExprNode, r *Reporter) {
	block, ok := e.Expr.Kind.(*hir.Block)
	if !ok {
		return
	}
	// The last variable that is not an entry (the container of the entries following it), and
	// what it destructures once an entry asked for it.
	var lastVariable sema.DeclId
	hasLastVariable := false
	var container *destructuringContainer
	for _, statement := range block.Statements {
		if !statement.IsDecl {
			continue
		}
		id := statement.Decl
		decl := e.Arena.Decl(id)
		p, ok := decl.Kind.(*hir.PropertyDecl)
		if !ok {
			continue
		}
		isEntry := nodeKindIs(ctx, decl.Source, syntax.DESTRUCTURING_DECLARATION_ENTRY)
		var initializer ExprNode
		hasInitializer := p.Initializer != nil
		if hasInitializer {
			initializer = e.at(p.Initializer.Root)
		}
		isComponentCall := false
		if hasInitializer {
			switch initializer.Expr.Kind.(type) {
			case *hir.ComponentCall:
				isComponentCall = true
				if isEntry && hasLastVariable {
					checkFullFormLanguageFeature(ctx, syntax.NodeID(decl.Source.Src), e.Arena.Decl(lastVariable).Source, r)
				}
			case *hir.QualifiedAccess:
				if isEntry && hasLastVariable {
					checkFullFormLanguageFeature(ctx, syntax.NodeID(decl.Source.Src), e.Arena.Decl(lastVariable).Source, r)
				}
			}
		}
		if !isComponentCall {
			if isEntry {
				continue
			}
			// `val (...) = initializer`: `checkInitializer`.
			if isMissingInitializer(*e, p) && nodeKindIs(ctx, decl.Source, syntax.DESTRUCTURING_DECLARATION) {
				r.Report(decl.Source, "INITIALIZER_REQUIRED_FOR_DESTRUCTURING_DECLARATION")
			}
			lastVariable, hasLastVariable = id, true
			continue
		}
		componentCall := initializer
		k := componentCall.Expr.Kind.(*hir.ComponentCall)
		if !isEntry {
			continue
		}
		// The initializer is a component call, so the destructuring is positional: `(a = b)` is
		// the name-based short form (EnableNameBasedDestructuringShortForm, `sinceVersion =
		// null`, `-Xname-based-destructuring=complete`).
		entryNode := syntax.NodeID(decl.Source.Src)
		if eq, ok := ctx.Tree.FindChild(entryNode, syntax.EQ); ok {
			message := unsupportedFeatureMessageOf("EnableNameBasedDestructuringShortForm", "", "-Xname-based-destructuring=complete")
			r.Report(sema.RealSource(sema.Src(eq)), "UNSUPPORTED_FEATURE", message)
		}
		destructuredVariable := resolvedCallable(e.at(k.Receiver))
		if destructuredVariable == 0 {
			continue
		}
		if container == nil || !hasLastVariable || container.id != lastVariable {
			container = nil
			if hasLastVariable {
				if s := ctx.SymbolOf(e.Arena, lastVariable); s.Kind == resolver.DeclCallable {
					container = &destructuringContainer{lastVariable, s.Callable, containerVariable(ctx, *e, lastVariable, s.Callable)}
				}
			}
		}
		var what *destructured
		if container != nil && container.symbol == destructuredVariable {
			what = container.destructured
		} else {
			what = destructuredLambdaParameter(ctx, destructuredVariable)
		}
		if what == nil {
			continue
		}
		checkDestructuringEntry(ctx, *e, id, componentCall, &k.Callee, what, r)
	}
}

// checkFullFormLanguageFeature is `checkFullFormLanguageFeature` of an entry in ParensFull
// syntax (`(val a = x)`: a `val` or `var` in the entry, no `[` in the destructuring
// declaration).
func checkFullFormLanguageFeature(ctx *Context, entry syntax.NodeID, container sema.Source, r *Reporter) {
	if ctx.Language().Supports(ts.NameBasedDestructuring) {
		return
	}
	if nodeKindIs(ctx, container, syntax.DESTRUCTURING_DECLARATION) {
		if _, ok := ctx.Tree.FindChild(syntax.NodeID(container.Src), syntax.LBRACKET); ok {
			return
		}
	}
	if keyword, ok := childOfKinds(ctx.Tree, entry, syntax.VAL_KEYWORD, syntax.VAR_KEYWORD); ok {
		r.Report(sema.RealSource(sema.Src(keyword)), "UNSUPPORTED_FEATURE", unsupportedFeatureMessage(ts.NameBasedDestructuring))
	}
}

// isMissingInitializer is `isMissingInitializer`: no initializer, or the error expression of
// a syntax error.
func isMissingInitializer(block ExprNode, p *hir.PropertyDecl) bool {
	return p.Initializer == nil || isSyntaxError(block.at(p.Initializer.Root))
}

func isSyntaxError(e ExprNode) bool {
	k, ok := e.Expr.Kind.(*hir.ErrorExpr)
	return ok && k.Diagnostic.Kind == hir.DiagSyntax
}

// containerVariable is what the variable id holding a destructured value destructures
// (`val (a, b) = initializer` or the parameter of a `for` loop): nil when its initializer is
// missing.
func containerVariable(ctx *Context, block ExprNode, id sema.DeclId, symbol sema.CallableSymbol) *destructured {
	p, ok := block.Arena.Decl(id).Kind.(*hir.PropertyDecl)
	if !ok {
		return nil
	}
	ty, hasType := symbol.Data().ReturnType.Get()
	if p.IsForLoopParameter {
		// `for ((entry, ...) in range)`: the range (the explicit receiver of the `iterator()`
		// call) is what upstream reports on and tests with `isMissingInitializer`
		// (`for ((a, b)) {}` gets no component diagnostics); the type is the loop variable's
		// (kotlinc 2.4.21: "destructuring of type 'String'" for a `List<String>` range).
		rangeExpr, ok := enclosingForLoopRange(ctx, block)
		if !ok || isSyntaxError(rangeExpr) {
			return nil
		}
		source := rangeExpr.Expr.Source
		if source.Src.IsNone() {
			if p.Initializer == nil {
				return nil
			}
			source = block.Arena.Expr(p.Initializer.Root).Source
		}
		if !hasType {
			return nil
		}
		return &destructured{source: source, ty: ty}
	}
	if isMissingInitializer(block, p) || !hasType {
		return nil
	}
	return &destructured{source: block.Arena.Expr(p.Initializer.Root).Source, ty: ty}
}

// enclosingForLoopRange is the range of the `for` loop whose body block is block (the block of
// the loop's `while`).
func enclosingForLoopRange(ctx *Context, block ExprNode) (ExprNode, bool) {
	// containingExprs: ..., the desugared `for` block, its `while` loop, block.
	n := len(ctx.containingExprs)
	if n < 3 {
		return ExprNode{}, false
	}
	loop, ok := forLoopOf(block.at(ctx.containingExprs[n-3]))
	if !ok || loop.loopBody.Id != block.Id || !loop.hasRange {
		return ExprNode{}, false
	}
	return loop.rangeExpr, true
}

// destructuredLambdaParameter is the destructured parameter of the lambda whose body is being
// checked.
func destructuredLambdaParameter(ctx *Context, parameter sema.CallableSymbol) *destructured {
	if len(ctx.ContainingDeclarations) == 0 {
		return nil
	}
	function := &ctx.ContainingDeclarations[len(ctx.ContainingDeclarations)-1]
	f, ok := function.Decl.Kind.(*hir.AnonymousFunctionDecl)
	if !ok {
		return nil
	}
	for _, p := range f.ValueParameters {
		if s := ctx.SymbolOf(function.Arena, p); s.Kind == resolver.DeclCallable && s.Callable == parameter {
			ty, ok := parameter.Data().ReturnType.Get()
			if !ok {
				return nil
			}
			return &destructured{source: function.Arena.Decl(p).Source, ty: ty, isValueParameter: true}
		}
	}
	return nil
}

// checkDestructuringEntry: the checks of one `val (entry, ...)` entry, `reportGivenDiagnostic`
// and `checkComponentTypeMismatch`.
func checkDestructuringEntry(ctx *Context, block ExprNode, entry sema.DeclId, componentCall ExprNode, callee *hir.Reference, what *destructured, r *Reporter) {
	if what.source.Src.IsNone() {
		return
	}
	entrySource := block.Arena.Decl(entry).Source
	n, _, ok := calleeNameAndSource(callee)
	if !ok {
		return
	}
	name := n.String()
	missing := func() { r.Report(what.source, "COMPONENT_FUNCTION_MISSING", name, renderType(what.ty)) }
	if c := calleeError(ctx, componentCall, callee); c != nil {
		err := c.Convention
		switch {
		case err != nil && (err.Kind == body.ConvUnresolvedName || err.Kind == body.ConvHiddenCandidate || err.Kind == body.ConvInapplicableWrongReceiver):
			missing()
		case err != nil && err.Kind == body.ConvAmbiguity && err.IsSuccess:
			r.Report(what.source, "COMPONENT_FUNCTION_AMBIGUITY", name, err.Candidates, renderType(what.ty))
		case err != nil && err.Kind == body.ConvAmbiguity:
			missing()
		// `is ConeConstraintSystemHasContradiction`: COMPONENT_FUNCTION_MISSING when the
		// component has an error type (`operator fun <T> X.component1(): T`), else nothing.
		case err != nil && err.Kind == body.ConvInapplicableCandidate && err.SystemHasContradiction:
			if t := componentCall.Expr.Ty; t != 0 && t.IsError() {
				missing()
			}
		case err != nil && err.Kind == body.ConvInapplicableCandidate && fullyExpanded(ctx, what.ty).IsMarkedNullable():
			r.Report(what.source, "COMPONENT_FUNCTION_ON_NULLABLE", name, renderType(what.ty))
		case err != nil && err.Kind == body.ConvVisibility:
			r.Report(entrySource, "INVISIBLE_REFERENCE", err.Args...)
		case err == nil || err.Kind == body.ConvInapplicableCandidate || err.Kind == body.ConvOther:
			// `reportDefaultDiagnostics`: `diagnostic.toFirDiagnostics(session,
			// componentCall.source, null)`.
			r.Diagnostics = append(r.Diagnostics, c.DefaultDiagnostics...)
		}
	}
	// `checkComponentTypeMismatch`
	componentType := componentCall.Expr.Ty
	if componentType == 0 {
		return
	}
	s := ctx.SymbolOf(block.Arena, entry)
	if s.Kind != resolver.DeclCallable {
		return
	}
	expectedType, ok := s.Callable.Data().ReturnType.Get()
	if !ok {
		return
	}
	if !isSubtypeOf(ctx, componentType, expectedType) {
		source := what.source
		if what.isValueParameter {
			source = entrySource
		}
		rr := resolver.NewTypeRenderer([]sema.TypeId{componentType, expectedType})
		r.Report(source, "COMPONENT_FUNCTION_RETURN_TYPE_MISMATCH", name, rr.Render(componentType), rr.Render(expectedType))
	}
}
