package body

// calls_bridge.rs, end: smart cast application and the calls.Host implementation.

import (
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"slices"
	"strconv"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// TransformExpressionUsingSmartcastInfo is transformExpressionUsingSmartcastInfo of the
// expressions transformer (CFG nodes of the access) + components.transformExpressionUsingSmartcastInfo.
func (b *Transformer) TransformExpressionUsingSmartcastInfo(id sema.ExprId) sema.ExprId {
	unwrapped := id
	if k, ok := b.Kind(id).(*hir.DesugaredAssignmentValueReference); ok {
		unwrapped = k.Expression
	}
	switch b.Kind(unwrapped).(type) {
	case *hir.Call, *hir.ComponentCall:
	case *hir.QualifiedAccess:
		b.DFA.ExitQualifiedAccessExpression(b.DfaHost(), b.Xref(unwrapped))
	case *hir.ResolvedQualifierExpr:
		b.DFA.ExitResolvedQualifierNode(b.DfaHost(), b.Xref(unwrapped))
	case *hir.WhenSubject:
	default:
		return id
	}
	return b.applySmartcastInfo(id, 0)
}

func isKindOfNothing(t sema.TypeId) bool {
	l := t.LowerBoundIfFlexible()
	return ts.IsNothing(l) || ts.IsNullableNothing(l)
}

// applySmartcastInfo is components.transformExpressionUsingSmartcastInfo (ResolveUtils.kt): the
// smart cast type of id at the current smart cast position, without a CFG node for it;
// extraUpper (0: none) is added to the upper types of its statement.
func (b *Transformer) applySmartcastInfo(id sema.ExprId, extraUpper sema.TypeId) sema.ExprId {
	r := b.Xref(id)
	st, ok := b.DFA.TypeUsingSmartcastInfoWithUpperType(b.DfaHost(), r, extraUpper)
	if !ok {
		return id
	}
	originalWithAliases := b.Ty(id)
	if originalWithAliases == 0 {
		return id
	}
	original := b.FullyExpandedType(originalWithAliases)
	if st.UpperTypesStability == hir.PropertyWithGetter {
		// expression.calleeReference.symbol: the candidate's symbol while the access is not
		// completed (a generic property passed as an argument).
		var symbol sema.CallableSymbol
		if c := b.CalleeOf(id); c != nil {
			switch c.Kind {
			case hir.RefResolvedNamed:
				if c.ResolvedSymbol.Kind == hir.SymCallable {
					symbol = c.ResolvedSymbol.Callable
				}
			case hir.RefWithCandidate:
				if cand := b.Calls.candidate(c.Candidate); cand != nil {
					symbol = cand.Symbol().CallableOrZero()
				}
			}
		}
		if symbol != 0 && symbol.Kind() == sema.CallableProperty && len(symbol.Data().TypeParameters) > 0 {
			return id
		}
	}
	isStub := original.Kind() == sema.KStub
	allUpper := make([]sema.TypeId, 0, len(st.UpperTypes)+1)
	allUpper = append(allUpper, st.UpperTypes...)
	if !isStub {
		allUpper = append(allUpper, original)
	}
	var intersected sema.TypeId
	for _, t := range allUpper {
		if t.Kind() != sema.KDynamic {
			intersected = b.TC.IntersectTypes(allUpper)
			break
		}
	}
	if intersected == original && intersected.Kind() != sema.KDynamic {
		intersected = 0
	}
	if len(st.LowerTypes) == 0 && intersected == 0 {
		return id
	}
	var withoutNullableNothing sema.TypeId
	if intersected != 0 && isKindOfNothing(intersected) && !ts.IsNullableNothing(original) && !ts.IsNothing(original) && !isStub {
		var nonNothing []sema.TypeId
		for _, t := range allUpper {
			if !isKindOfNothing(t) {
				nonNothing = append(nonNothing, t)
			}
		}
		if len(nonNothing) > 0 {
			withoutNullableNothing = b.TC.IntersectTypes(nonNothing)
		}
	}
	ty := originalWithAliases
	if intersected != 0 && st.UpperTypesStability == hir.StableValue {
		ty = intersected
	}
	var lowerTypes []hir.SmartcastLowerType
	if st.LowerTypesStability == hir.StableValue && len(st.LowerTypes) > 0 {
		lowerTypes = make([]hir.SmartcastLowerType, len(st.LowerTypes))
		for i, l := range st.LowerTypes {
			switch l.Kind {
			case dfa.DfaCone:
				lowerTypes[i] = hir.SmartcastLowerType{Kind: hir.LowerCone, Type: l.Cone}
			case dfa.DfaBooleanLiteral:
				lowerTypes[i] = hir.SmartcastLowerType{Kind: hir.LowerBooleanLiteral, Bool: l.Bool}
			default:
				var s hir.ResolvedSymbol
				if l.Symbol.Kind == dfa.SymClass {
					s = hir.ResolvedSymbol{Kind: hir.SymClass, Class: l.Symbol.Class}
				} else {
					s = hir.ResolvedSymbol{Kind: hir.SymCallable, Callable: l.Symbol.Callable}
				}
				lowerTypes[i] = hir.SmartcastLowerType{Kind: hir.LowerSymbol, Symbol: s}
			}
		}
	}
	smartcastType := intersected
	if smartcastType == 0 {
		smartcastType = original
	}
	sc := b.Alloc(b.E(id).Source, &hir.SmartCast{Original: id, SmartcastType: smartcastType, SmartcastTypeWithoutNullableNothing: withoutNullableNothing,
		UpperTypes: append([]sema.TypeId(nil), st.UpperTypes...), LowerTypes: lowerTypes, Stability: st.UpperTypesStability}, ty)
	b.DFA.ExitSmartCastExpression(b.DfaHost(), b.Xref(sc))
	return sc
}

// LastExpression is FirBlock.lastExpression (0: none).
func (b *Transformer) LastExpression(block sema.ExprId) sema.ExprId {
	k, ok := b.Kind(block).(*hir.Block)
	if !ok || len(k.Statements) == 0 {
		return 0
	}
	last := k.Statements[len(k.Statements)-1]
	if !last.IsDecl && b.IsFirExpression(last.Expr) {
		return last.Expr
	}
	return 0
}

// callHost is the calls.Host view of the transformer (a separate type: dfa.Host has methods of
// the same names with other signatures).
type callHost struct{ b *Transformer }

func (b *Transformer) callHost() calls.Host { return callHost{b} }

var _ calls.Host = callHost{}

func (h callHost) Session() *calls.Session { return h.b.CallSession }
func (h callHost) Arena() *calls.Arena     { return &h.b.arenas.calls }
func (h callHost) File() sema.FileId       { return h.b.File.Id }
func (h callHost) ContainingDeclarations() []calls.ContainingDeclaration {
	return h.b.Calls.ContainingDeclarations
}
func (h callHost) TowerDataContext() *towerdata.Context { return h.b.Ctx.TowerDataContext() }
func (h callHost) FileImportsScope() []*resolver.Scope  { return h.b.Ctx.FileImportsScope }

func calleeOfKind(k hir.ExprKind) *hir.Reference {
	switch k := k.(type) {
	case *hir.QualifiedAccess:
		return &k.Callee
	case *hir.Call:
		return &k.Callee
	case *hir.CallableReference:
		return &k.Callee
	case *hir.ComponentCall:
		return &k.Callee
	}
	return nil
}

func (h callHost) CalleeSourceOfCallWith(callSite dfa.ExprRef, p sema.TypeParamId) (sema.Source, bool) {
	b := h.b
	body, root := b.DerefXref(callSite)
	type item struct {
		body sema.BodyId
		e    sema.ExprId
	}
	stack := []item{{body, root}}
	var children []item
	for len(stack) > 0 {
		it := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		arena := b.ArenaOf(it.body)
		if arena == nil {
			continue
		}
		kind := arena.Expr(it.e).Kind
		if c := calleeOfKind(kind); c != nil {
			var symbol sema.CallableSymbol
			var source sema.Source
			switch c.Kind {
			case hir.RefResolvedNamed:
				if c.ResolvedSymbol.Kind == hir.SymCallable {
					symbol, source = c.ResolvedSymbol.Callable, c.Source
				}
			case hir.RefResolvedError:
				if c.ResolvedError.Symbol.Kind == hir.SymCallable {
					symbol, source = c.ResolvedError.Symbol.Callable, c.ResolvedError.Source
				}
			case hir.RefWithCandidate:
				// Not written yet: the callees of an outer call's arguments are written after it.
				if cand := b.Calls.candidate(c.Candidate); cand != nil {
					symbol, source = cand.Symbol().CallableOrZero(), c.Source
				}
			}
			if symbol != 0 {
				for _, tp := range symbol.Data().TypeParameters {
					if tp == p {
						return source, true
					}
				}
			}
		}
		children = children[:0]
		if f, ok := kind.(*hir.AnonymousFunctionExpr); ok {
			if d, ok := arena.Decl(f.Decl).Kind.(*hir.AnonymousFunctionDecl); ok && d.Body != nil {
				children = append(children, item{d.Body.Body, d.Body.Root})
			}
		}
		ForEachChild(kind, func(c sema.ExprId) { children = append(children, item{it.body, c}) })
		for i := len(children) - 1; i >= 0; i-- {
			stack = append(stack, children[i])
		}
	}
	return sema.Source{}, false
}

func renderLiteralValue(v hir.LiteralValue) string {
	switch v.Kind {
	case hir.ValNull:
		return "null"
	case hir.ValBool:
		return strconv.FormatBool(v.I != 0)
	case hir.ValInteger:
		return strconv.FormatInt(v.I, 10)
	case hir.ValString:
		return v.S
	case hir.ValChar:
		if v.I < 0 || v.I > 0x10FFFF || (v.I >= 0xD800 && v.I <= 0xDFFF) {
			return ""
		}
		return string(rune(v.I))
	case hir.ValFloat:
		return strconv.FormatFloat(v.F, 'f', -1, 32)
	}
	return strconv.FormatFloat(v.F, 'f', -1, 64)
}

func (h callHost) ExprKind(r dfa.ExprRef) calls.ExprKind {
	b := h.b
	body, e := b.DerefXref(r)
	arena := b.ArenaOf(body)
	if arena == nil {
		panic("body: dead expression arena in call resolution")
	}
	xref := func(e sema.ExprId) dfa.ExprRef { return b.XrefIn(body, e) }
	if q := b.Calls.qualifierOf(r); q != nil {
		return calls.ExprKind{Tag: calls.ExprResolvedQualifier, Qualifier: q}
	}
	expr := arena.Expr(e)
	switch k := expr.Kind.(type) {
	case *hir.AnonymousFunctionExpr:
		// An analyzed lambda is an argument with its type, apart from a lambda resolved as a
		// top-level lambda (e.g. a when branch with an expected type): the enclosing synthetic
		// call creates a postponed atom for it again (createRawAtom).
		_, analyzed := b.AnalyzedLambdas[declInBody{body, k.Decl}]
		if _, topLevel := b.TopLevelLambdas[declInBody{body, k.Decl}]; analyzed && !topLevel {
			return calls.ExprKind{Tag: calls.ExprOther}
		}
		decl := arena.Decl(k.Decl)
		f := decl.Kind.(*hir.AnonymousFunctionDecl)
		ty := func(t sema.TypeRefId) sema.TypeId { return arena.TypeRef(t).Ty }
		info := &calls.AnonymousFunction{Expr: r, Source: expr.Source, IsLambda: f.IsLambda, HasExplicitParameterList: f.HasExplicitParameterList,
			ValueParameterTypes: make([]sema.TypeId, len(f.ValueParameters)), ValueParameterNames: make([]sema.Name, len(f.ValueParameters)),
			IsSuspend: decl.Modifiers.Has(hir.ModSuspend)}
		_, info.IsTrailingLambda = b.TrailingLambdas[exprInBody{body, e}]
		for i, p := range f.ValueParameters {
			pd := arena.Decl(p)
			if vp, ok := pd.Kind.(*hir.ValueParameterDecl); ok {
				info.ValueParameterTypes[i] = ty(vp.TypeRef)
			}
			info.ValueParameterNames[i] = pd.Name
		}
		if f.Receiver != nil && !f.IsLambda {
			info.ReceiverType = ty(f.Receiver.TypeRef)
		}
		for _, p := range f.ContextParameters {
			if vp, ok := arena.Decl(p).Kind.(*hir.ValueParameterDecl); ok {
				if t := ty(vp.TypeRef); t != 0 {
					info.ContextParameterTypes = append(info.ContextParameterTypes, t)
				}
			}
		}
		// FirAnonymousFunction.returnType: the return type ref once resolved (an anonymous
		// function's declared one, a lambda's after its analysis).
		if !f.IsLambda || analyzed {
			info.ReturnType = ty(f.ReturnType)
		}
		if f.Label != nil {
			info.Label = f.Label.Name
		}
		return calls.ExprKind{Tag: calls.ExprAnonymousFunction, AnonymousFunction: info}
	case *hir.CallableReference:
		name, calleeSource := sema.NewName("<ref>"), sema.SourceNone
		switch k.Callee.Kind {
		case hir.RefNamed, hir.RefResolvedNamed, hir.RefConeError:
			name, calleeSource = k.Callee.Name, k.Callee.Source
		}
		info := &calls.CallableReference{Expr: r, Name: name, CalleeSource: calleeSource, HasQuestionMarkAtLHS: k.HasQuestionMarkAtLhs, HasResolvedType: expr.Ty != 0}
		if k.ExplicitReceiver != 0 {
			info.ExplicitReceiver, info.HasExplicitReceiver = xref(k.ExplicitReceiver), true
		}
		return calls.ExprKind{Tag: calls.ExprCallableReference, CallableReference: info}
	case *hir.SafeCall:
		selector := k.Selector
		for {
			sc, ok := arena.Expr(selector).Kind.(*hir.SmartCast)
			if !ok {
				break
			}
			selector = sc.Original
		}
		return calls.ExprKind{Tag: calls.ExprSafeCall, Selector: xref(selector), HasSelector: true}
	case *hir.Block:
		out := calls.ExprKind{Tag: calls.ExprBlock}
		if n := len(k.Statements); n > 0 && !k.Statements[n-1].IsDecl {
			last := k.Statements[n-1].Expr
			switch arena.Expr(last).Kind.(type) {
			case *hir.Assignment, *hir.While, *hir.DoWhile:
			default:
				out.Selector, out.HasSelector = xref(last), true
			}
		}
		return out
	case *hir.ErrorExpr:
		out := calls.ExprKind{Tag: calls.ExprErrorExpression}
		if k.Expression != 0 {
			out.Selector, out.HasSelector = xref(k.Expression), true
		}
		return out
	case *hir.QualifiedErrorAccess:
		return calls.ExprKind{Tag: calls.ExprQualifiedErrorAccess, Selector: xref(k.Selector), HasSelector: true}
	case *hir.CollectionLiteral:
		// An array literal of an annotation is its arrayOf call (generateSyntheticArrayOfCall),
		// completed with the annotation call it is an argument of.
		if c := b.Calls.candidateOf(r); c != nil {
			return calls.ExprKind{Tag: calls.ExprOther, Candidate: c}
		}
		return calls.ExprKind{Tag: calls.ExprCollectionLiteral}
	case *hir.SmartCast:
		unwrapped := k.Original
		for {
			sc, ok := arena.Expr(unwrapped).Kind.(*hir.SmartCast)
			if !ok {
				break
			}
			unwrapped = sc.Original
		}
		calleeName := ""
		if c := calleeOfKind(arena.Expr(unwrapped).Kind); c != nil {
			switch c.Kind {
			case hir.RefNamed, hir.RefResolvedNamed, hir.RefConeError, hir.RefWithCandidate:
				calleeName = c.Name.String()
			case hir.RefResolvedError:
				calleeName = c.ResolvedError.Name.String()
			case hir.RefThis, hir.RefBoundThis, hir.RefImplicitThis:
				calleeName = "this"
			}
			if _, isCallable := arena.Expr(unwrapped).Kind.(*hir.CallableReference); isCallable {
				calleeName = ""
			}
			if _, isComponent := arena.Expr(unwrapped).Kind.(*hir.ComponentCall); isComponent {
				calleeName = ""
			}
		}
		return calls.ExprKind{Tag: calls.ExprSmartCast, Original: xref(k.Original), IsStable: k.Stability == hir.StableValue, SmartcastType: k.SmartcastType,
			SmartcastTypeWithoutNullableNothing: k.SmartcastTypeWithoutNullableNothing, Stability: k.Stability, CalleeName: calleeName}
	case *hir.CheckNotNull:
		return calls.ExprKind{Tag: calls.ExprCheckNotNull, Original: xref(k.Argument), Candidate: b.Calls.candidateOf(r)}
	case *hir.CheckedSafeCallSubject:
		return calls.ExprKind{Tag: calls.ExprCheckedSafeCallSubject, Original: xref(k.OriginalReceiver)}
	case *hir.QualifiedAccess:
		switch k.Callee.Kind {
		case hir.RefBoundThis:
			t := k.Callee.BoundThis
			out := calls.ExprKind{Tag: calls.ExprThisReceiver, ImplicitValue: b.ImplicitValuesOf[r], IsImplicit: t.IsImplicit}
			if t.HasBound {
				bound := t.Bound
				out.Bound = &bound
			}
			return out
		case hir.RefThis:
			return calls.ExprKind{Tag: calls.ExprThisReceiver}
		case hir.RefSuper:
			return calls.ExprKind{Tag: calls.ExprSuperReceiver}
		}
	case *hir.InaccessibleReceiver:
		bound := k.Bound
		return calls.ExprKind{Tag: calls.ExprThisReceiver, ImplicitValue: b.ImplicitValuesOf[r], IsImplicit: true, Bound: &bound}
	case *hir.Literal:
		return calls.ExprKind{Tag: calls.ExprLiteral, RenderedValue: renderLiteralValue(k.Value), IsNull: k.Value.Kind == hir.ValNull}
	case *hir.IntegerLiteralOperatorCall:
		return calls.ExprKind{Tag: calls.ExprIntegerLiteralOperatorCall}
	}
	return calls.ExprKind{Tag: calls.ExprOther, Candidate: b.Calls.candidateOf(r)}
}

func (h callHost) ResolvedType(r dfa.ExprRef) sema.TypeId {
	e := h.b.ExprOf(r)
	if e == nil {
		panic("body: dead expression during completion")
	}
	if e.Ty == 0 {
		return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: "unresolved expression"})
	}
	return e.Ty
}

func (h callHost) ExprSource(r dfa.ExprRef) sema.Source {
	e := h.b.ExprOf(r)
	if e == nil {
		panic("body: dead expression")
	}
	return e.Source
}

func (h callHost) anonymousFunctionOf(r dfa.ExprRef) (*hir.Body, *hir.Decl, *hir.AnonymousFunctionDecl, bool) {
	body, e := h.b.DerefXref(r)
	arena := h.b.ArenaOf(body)
	if arena == nil || int(e.Idx()) >= len(arena.Exprs) {
		return nil, nil, nil, false
	}
	k, ok := arena.Expr(e).Kind.(*hir.AnonymousFunctionExpr)
	if !ok {
		return nil, nil, nil, false
	}
	decl := arena.Decl(k.Decl)
	f, ok := decl.Kind.(*hir.AnonymousFunctionDecl)
	return arena, decl, f, ok
}

func (h callHost) IsTrailingLambdaOnNewLine(r dfa.ExprRef) bool {
	_, _, f, ok := h.anonymousFunctionOf(r)
	return ok && f.IsTrailingLambdaOnNewLine
}

func (h callHost) AnonymousFunctionValueParameters(r dfa.ExprRef) ([]calls.ParameterTypeAndSource, bool) {
	arena, _, f, ok := h.anonymousFunctionOf(r)
	if !ok {
		return nil, false
	}
	out := make([]calls.ParameterTypeAndSource, len(f.ValueParameters))
	for i, p := range f.ValueParameters {
		parameter := arena.Decl(p)
		var declared sema.TypeId
		if vp, ok := parameter.Kind.(*hir.ValueParameterDecl); ok {
			if tr := arena.TypeRef(vp.TypeRef); !isImplicitTypeRef(tr) {
				declared = tr.Ty
			}
		}
		out[i] = calls.ParameterTypeAndSource{Type: declared, Source: parameter.Source}
	}
	return out, true
}

func isImplicitTypeRef(tr *hir.TypeRef) bool {
	_, ok := tr.Kind.(*hir.ImplicitTypeRef)
	return ok
}

func (h callHost) IsImplicitUnitOfBareReturn(r dfa.ExprRef) bool {
	e := h.b.ExprOf(r)
	_, isUnit := e.Kind.(*hir.Unit)
	return isUnit && e.Source.IsDesugared(sema.DImplicitUnitReturn)
}

func (h callHost) IsImplicitUnitForEmptyLambda(r dfa.ExprRef) bool {
	return h.b.ExprOf(r).Source.IsDesugared(sema.DImplicitUnitForEmptyLambda)
}

func (h callHost) ReturnType(s sema.CallableSymbol) sema.TypeId {
	// ReturnTypeCalculatorForFullBodyResolve.Contract: the CONTRACTS phase runs before implicit
	// types are computed.
	if t, ok := h.b.contractPhaseReturnType(s); ok {
		return t
	}
	return ReturnType(h.b.Phase, s)
}

// contractPhaseReturnType is ReturnTypeCalculatorForFullBodyResolve.Contract inside a contract
// description: the CONTRACTS phase runs before implicit types are computed.
func (b *Transformer) contractPhaseReturnType(s sema.CallableSymbol) (sema.TypeId, bool) {
	if !b.InsideContractDescription || !hasImplicitDeclaredReturnType(b, s) {
		return 0, false
	}
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrInferenceError, Text: "Cannot calculate return type during full-body resolution (local class/object?)"}), true
}

// hasImplicitDeclaredReturnType: s (or the original of a fake override) is a non-local source
// function or property declared without a return type (its return type ref is unresolved before IMPLICIT_TYPES_BODY_RESOLVE).
func hasImplicitDeclaredReturnType(b *Transformer, s sema.CallableSymbol) bool {
	// A substitution or intersection override computes its type from the original's
	// (CallableCopyTypeCalculator), which is not resolved before IMPLICIT_TYPES_BODY_RESOLVE
	// either (kotlinc 2.4.21 fails there with an internal error): never computed here.
	s = memberscope.UnwrapFakeOverrides(s)
	o := s.Data().Origin
	if o.Kind != sema.OriginSource {
		return false
	}
	var typeRef sema.TypeRefId
	arena := &b.R.HirFile(o.File).Arena
	switch k := arena.Decl(o.Decl).Kind.(type) {
	case *hir.PropertyDecl:
		typeRef = k.ReturnType
	case *hir.FunctionDecl:
		typeRef = k.ReturnType
	default:
		return false
	}
	if typeRef == 0 {
		return false
	}
	_, implicit := arena.TypeRef(typeRef).Kind.(*hir.ImplicitTypeRef)
	return implicit
}
func (h callHost) PrepareReturnType(s sema.CallableSymbol) { h.b.jumpToLocalClassMember(s) }

func (h callHost) WithCallableReferenceTowerDataContext(e dfa.ExprRef, f func(calls.Host)) {
	if ctx, ok := h.b.Ctx.CallableReferenceContexts[e]; ok {
		h.b.WithTowerDataContext(ctx, func() { f(h) })
		return
	}
	f(h)
}

func (h callHost) ResolvedVariableOf(r dfa.ExprRef) sema.CallableSymbol {
	body, e := h.b.DerefXref(r)
	arena := h.b.ArenaOf(body)
	if sc, ok := arena.Expr(e).Kind.(*hir.SmartCast); ok {
		e = sc.Original
	}
	if q, ok := arena.Expr(e).Kind.(*hir.QualifiedAccess); ok && q.Callee.Kind == hir.RefResolvedNamed && q.Callee.ResolvedSymbol.Kind == hir.SymCallable {
		return q.Callee.ResolvedSymbol.Callable
	}
	return 0
}

// DataFlowVariable is the variable of r as a comparable key: real variables are equal by
// structure (RealVariable.Equal, as Rust's PartialEq), so a fresh variable for the same symbol and
// receivers maps to the first one met (the local variable scope cache of CacheLocalVariableScopes
// finds the captured type of a stable receiver again, KT-68606).
func (h callHost) DataFlowVariable(r dfa.ExprRef) any {
	v, ok := h.b.DFA.OrCreateVariable(h.b.DfaHost(), r)
	if !ok {
		return nil
	}
	if v.Real != nil {
		v.Real = h.b.canonicalRealVariable(v.Real)
	}
	return v
}

// canonicalRealVariable is the first real variable met that is Equal to v.
func (b *Transformer) canonicalRealVariable(v *dfa.RealVariable) *dfa.RealVariable {
	if b.realVariables == nil {
		b.realVariables = map[uint64][]*dfa.RealVariable{}
	}
	for _, c := range b.realVariables[v.Hash()] {
		if c == v || c.Equal(v) {
			return c
		}
	}
	b.realVariables[v.Hash()] = append(b.realVariables[v.Hash()], v)
	return v
}

func (h callHost) InferenceSession() *calls.InferenceSession { return h.b.InferenceSession }

func (b *Transformer) simpleCallCone(factory string, args []string, source sema.Source, hasSource bool) hir.ConeDiagnosticId {
	return b.Cone(ConeDiagnostic{Kind: ConeCall, Call: &CallDiagnostic{Factory: factory, Args: args, Source: source, HasSource: hasSource, Severity: resolver.SeverityError}})
}

func (h callHost) BuildResolvedQualifier(q calls.ResolvedQualifier) dfa.ExprRef {
	b := h.b
	var errorId hir.ConeDiagnosticId
	switch {
	case q.Symbol != 0 && q.VisibilityError:
		errorId = b.simpleCallCone("INVISIBLE_REFERENCE", resolver.InvisibleReferenceArgs(b.R, b.Session, resolver.ClassSym(q.Symbol)), sema.Source{}, false)
	case q.Symbol != 0 && q.HasNestedClassAccessedViaInstanceReference:
		errorId = b.simpleCallCone("NESTED_CLASS_ACCESSED_VIA_INSTANCE_REFERENCE", []string{resolver.ClassOrObjectNameQuoted(q.Symbol)}, q.NestedClassAccessedViaInstanceReference, true)
	}
	var classId sema.ClassId
	if q.RelativeClassName != 0 {
		if q.Symbol != 0 {
			classId = q.Symbol.ClassId()
		} else {
			classId = sema.NewClassId(q.Package, q.RelativeClassName, false)
		}
	}
	// FirQualifierWithTypeArgumentsChecker: ConeTypeArgumentsForOuterClass of a qualifier whose
	// class is not inner.
	isInner := false
	if q.Symbol != 0 {
		if status, ok := q.Symbol.Data().Status.Get(); ok {
			isInner = status.Has(sema.StatusInner)
		}
	}
	var nonFatal []hir.ConeDiagnosticId
	if q.TypeArgumentsForOuterClass && !isInner {
		nonFatal = append(nonFatal, b.simpleCallCone("TYPE_ARGUMENTS_FOR_OUTER_CLASS_WHEN_NESTED_REFERENCED", nil, sema.Source{}, false))
	}
	node := &hir.ResolvedQualifier{Package: q.Package, ClassId: classId, Symbol: q.Symbol, AccessedObject: q.AccessedObjectSymbol,
		ResolvedToCompanionObject: q.ResolvedToCompanionObject, TypeArguments: append([]sema.Projection(nil), q.TypeArguments...),
		NonFatalDiagnostics: nonFatal, Error: errorId}
	if q.HasExplicitParent {
		node.ExplicitParent = b.exprOfRef(q.ExplicitParent)
	}
	e := b.Alloc(q.Source, &hir.ResolvedQualifierExpr{Q: node}, q.ResolvedType)
	r := b.Xref(e)
	stored := q
	b.Calls.setQualifier(r, &stored)
	return r
}

func (h callHost) MarkQualifierNotUsedAsExpression(r dfa.ExprRef) {
	b := h.b
	if q := b.Calls.qualifierOf(r); q != nil {
		c := *q
		c.AccessedObjectSymbol, c.ResolvedToCompanionObject = 0, false
		b.Calls.setQualifier(r, &c)
	}
	if k, ok := b.Kind(b.exprOfRef(r)).(*hir.ResolvedQualifierExpr); ok {
		k.Q.AccessedObject, k.Q.ResolvedToCompanionObject = 0, false
	}
}

func (h callHost) MarkQualifierNotFunctionAsOperator(r dfa.ExprRef, s sema.ClassSymbol) {
	b := h.b
	e := b.exprOfRef(r)
	d := b.Cone(ConeDiagnostic{Kind: ConeNotFunctionAsOperator, Symbol: hir.ResolvedSymbol{Kind: hir.SymClass, Class: s}})
	if k, ok := b.Kind(e).(*hir.ResolvedQualifierExpr); ok {
		k.Q.NonFatalDiagnostics = append(k.Q.NonFatalDiagnostics, d)
	}
}

func (h callHost) MarkQualifierResolvedToCompanionRecentlyFixed(r dfa.ExprRef) {
	b := h.b
	k, ok := b.Kind(b.exprOfRef(r)).(*hir.ResolvedQualifierExpr)
	if !ok {
		return
	}
	for _, d := range k.Q.NonFatalDiagnostics {
		if b.ConeOf(d).Kind == ConeResolvedToCompanionObjectWasRecentlyFixed {
			return
		}
	}
	k.Q.NonFatalDiagnostics = append(k.Q.NonFatalDiagnostics, b.Cone(ConeDiagnostic{Kind: ConeResolvedToCompanionObjectWasRecentlyFixed}))
}

func (h callHost) ImplicitReceiverExpression(v *towerdata.ImplicitValue) dfa.ExprRef {
	return h.b.Xref(h.b.implicitReceiverExpressionOf(v))
}

func (h callHost) BuildInvokeReceiver(request calls.InvokeReceiverRequest) (dfa.ExprRef, bool) {
	b := h.b
	c := request.Candidate
	if _, ok := candidateSymbolToResolved(c.Symbol()); !ok {
		return 0, false
	}
	name := c.CallInfo.Name
	var explicit sema.ExprId
	if er := request.OriginalExplicitReceiver; er != nil && !er.IsStub {
		explicit = b.exprOfRef(er.Expr)
	}
	// fakeSourceForImplicitInvokeCallReceiver: the source of the call's callee reference (f of
	// f()), for the access and its reference.
	call := b.exprOfRef(request.CallSite.Expr)
	calleeSource := b.E(call).Source
	if ref := b.CalleeOf(call); ref != nil {
		switch ref.Kind {
		case hir.RefNamed, hir.RefWithCandidate, hir.RefResolvedNamed, hir.RefConeError:
			calleeSource = ref.Source
		case hir.RefResolvedError:
			calleeSource = ref.ResolvedError.Source
		}
	}
	source := calleeSource.WithKind(sema.DImplicitInvokeCall)
	access := b.Alloc(source, &hir.QualifiedAccess{Callee: hir.Reference{Kind: hir.RefNamed, Name: name, HasName: true, Source: source}, ExplicitReceiver: explicit}, 0)
	b.storeNamedReference(access, calls.NamedReference{Kind: calls.RefWithCandidate, Candidate: c}, sema.Source{}, false)
	completed := b.CompleteCall(access, calls.ReceiverResolution, false)
	// No CFG node for the receiver (dataFlowAnalyzer.getTypeUsingSmartcastInfo without
	// exitQualifiedAccessExpression): the invoke may not be chosen, and the smart cast is the
	// one before the call's arguments. The type of an accessible explicit backing field is
	// added to the statement, as processBackingFieldAccess would for the CFG node.
	fieldType, _ := b.DfaHost().ExplicitBackingFieldType(b.Xref(completed))
	return b.Xref(b.applySmartcastInfo(completed, fieldType)), true
}

func (h callHost) MatchingParameterFunctionType(function sema.CallableSymbol) sema.TypeId {
	return h.b.MatchingParameterFunctionTypes[function]
}

func (h callHost) CallableReferenceAnalyzed(reference dfa.ExprRef, resolvedType sema.TypeId) {
	body, e := h.b.DerefXref(reference)
	if body == h.b.BodyId {
		h.b.SetTy(e, resolvedType)
	}
}

func (h callHost) AnalyzeLambda(request calls.LambdaAnalysisRequest) calls.LambdaAnalysisResult {
	b := h.b
	e := b.exprOfRef(request.Lambda.Expr)
	d := b.Kind(e).(*hir.AnonymousFunctionExpr).Decl
	f := b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl)
	// lambda.matchingParameterFunctionType = lambdaAtom.expectedType
	if s := b.LocalSymbol(d); s.Kind == LocalCallable && request.ExpectedType != 0 {
		b.MatchingParameterFunctionTypes[s.Callable] = request.ExpectedType
	}
	params := f.ValueParameters
	if request.NeedItParameter && len(params) == 0 && len(request.Parameters) > 0 {
		it := b.createItParameter(d, request.Parameters[0])
		f.ValueParameters = []sema.DeclId{it}
		params = f.ValueParameters
	}
	for i, p := range params {
		if i >= len(request.Parameters) {
			break
		}
		if s := b.LocalSymbol(p); s.Kind == LocalCallable {
			s.Callable.Data().ReturnType.Set(request.Parameters[i])
		}
	}
	// A lambda already resolved as a top-level lambda (resolveAnonymousFunctionExpressionWithSyntheticOuterCall,
	// e.g. a when branch with an expected type) is a lambda argument of the enclosing synthetic
	// call again; transforming its resolved body again changes nothing, so only its return
	// expressions are collected.
	_, reanalysis := b.AnalyzedLambdas[declInBody{b.BodyId, d}]
	if _, has := b.LambdaContextParameters[declInBody{b.BodyId, d}]; !has && len(f.ContextParameters) == 0 && len(request.ContextParameters) > 0 {
		contexts := make([]LambdaContextParameter, len(request.ContextParameters))
		for i, t := range request.ContextParameters {
			contexts[i] = LambdaContextParameter{Symbol: b.createLambdaContextParameter(d, t), Type: t}
			// visitErrorTypeRef on the type ref of the context parameter (the lambda's source).
			if x, ok := syntaxErrorDiagnostic(b.File.Id, b.Arena.Decl(d).Source, t); ok && !slices.ContainsFunc(b.Diagnostics, func(y resolver.Diagnostic) bool { return y.Factory == x.Factory && y.Source == x.Source }) {
				b.Diagnostics = append(b.Diagnostics, x)
			}
		}
		b.LambdaContextParameters[declInBody{b.BodyId, d}] = contexts
	}
	for i, p := range f.ContextParameters {
		if i >= len(request.ContextParameters) {
			break
		}
		if s := b.LocalSymbol(p); s.Kind == LocalCallable {
			s.Callable.Data().ReturnType.Set(request.ContextParameters[i])
		}
	}
	// The error type ref of the lambda's receiver parameter (its source is the lambda's), e.g.
	// ConeCannotInferReceiverParameterType when the receiver type was still a type variable at
	// analysis (approximateLambdaInputType).
	if t := request.ReceiverType; t != 0 {
		if x, ok := lambdaReceiverTypeDiagnostic(b.File.Id, b.Arena.Decl(d).Source, t); ok && !slices.ContainsFunc(b.Diagnostics, func(y resolver.Diagnostic) bool { return y.Factory == x.Factory && y.Source == x.Source }) {
			b.Diagnostics = append(b.Diagnostics, x)
		}
	}
	key := dfa.DeclKey{Body: b.BodyId, Decl: d}
	dependent := request.ExpectedReturnType == 0
	if dependent {
		b.Ctx.AnonymousFunctionsAnalyzedInDependentContext[key] = struct{}{}
	}
	run := func() {
		old := b.InferenceSession
		if request.PCLASession != nil {
			b.InferenceSession = &calls.InferenceSession{PCLA: request.PCLASession}
		}
		b.LambdaAnalyzedReturnTypes[declInBody{b.BodyId, d}] = request.ExpectedReturnType
		b.resolveAnonymousFunctionBody(e, d, request.ReceiverType, request.ExpectedReturnType)
		b.InferenceSession = old
	}
	switch saved, ok := b.Ctx.AnonymousFunctionContexts[key]; {
	case reanalysis:
	case ok:
		b.WithTowerDataContext(saved, run)
	default:
		run()
	}
	if dependent {
		delete(b.Ctx.AnonymousFunctionsAnalyzedInDependentContext, key)
	}
	f = b.Arena.Decl(d).Kind.(*hir.AnonymousFunctionDecl)
	var result calls.LambdaAnalysisResult
	if f.Body == nil {
		return result
	}
	var returns []sema.ExprId
	root := f.Body.Root
	b.collectLambdaReturns(root, d, &returns)
	// returnExpressionsOfAnonymousFunction includes the last statement, also when it is a jump:
	// lastStatement as? FirExpression ?: buildUnitExpression { source = last statement }.
	// FirAnonymousFunction.lastStatement(): the last statement, through nested blocks.
	var last sema.ExprId
	if blk, ok := b.Kind(root).(*hir.Block); ok && len(blk.Statements) > 0 {
		st := blk.Statements[len(blk.Statements)-1]
		for !st.IsDecl {
			inner, ok := b.Kind(st.Expr).(*hir.Block)
			if !ok || len(inner.Statements) == 0 {
				break
			}
			st = inner.Statements[len(inner.Statements)-1]
		}
		if !st.IsDecl && b.IsFirExpression(st.Expr) {
			last = st.Expr
		} else {
			var source sema.Source
			if st.IsDecl {
				source = b.Arena.Decl(st.Decl).Source
			} else {
				source = b.E(st.Expr).Source
			}
			last = b.Alloc(source.WithKind(sema.DImplicitUnitOfLastStatement), &hir.Unit{}, b.Builtin().Unit)
		}
	}
	// ControlFlowGraphBuilder.returnExpressionsOfAnonymousFunction, BlockExitNode: the last
	// statement of a lambda is no result when it is an explicit return to the lambda itself;
	// the block of an expression-bodied anonymous function is none either.
	if last != 0 {
		lastIsResult := true
		if ret, ok := b.Kind(last).(*hir.Return); ok && ret.Target.Kind == hir.ReturnAnonymousFunction && !ret.Target.Function.IsFile && ret.Target.Function.Id == d {
			lastIsResult = !f.IsLambda && !f.HasExpressionBody
		}
		if lastIsResult {
			returns = append(returns, last)
		}
		result.LastExpression, result.HasLastExpression = b.Xref(last), true
	}
	result.ReturnExpressions = make([]dfa.ExprRef, len(returns))
	for i, x := range returns {
		result.ReturnExpressions[i] = b.Xref(x)
	}
	return result
}

// collectLambdaReturns collects the returns to lambda in its body (through local variable
// initializers and the nested lambdas analyzed so far), in body order: the return jumps in the
// lambda's graph (ControlFlowGraphBuilder.returnExpressionsOfAnonymousFunction).
func (b *Transformer) collectLambdaReturns(root sema.ExprId, lambda sema.DeclId, out *[]sema.ExprId) {
	start := len(*out)
	stack := []sema.ExprId{root}
	for len(stack) > 0 {
		e := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		kind := b.Kind(e)
		switch k := kind.(type) {
		case *hir.Return:
			if k.Target.Kind == hir.ReturnAnonymousFunction && !k.Target.Function.IsFile && k.Target.Function.Id == lambda {
				*out = append(*out, k.Result)
			}
		case *hir.Block:
			for _, st := range k.Statements {
				if st.IsDecl {
					if p, ok := b.Arena.Decl(st.Decl).Kind.(*hir.PropertyDecl); ok && p.Initializer != nil {
						stack = append(stack, p.Initializer.Root)
					}
				}
			}
		case *hir.AnonymousFunctionExpr:
			// The graph of a nested lambda holds its jumps only once it is analyzed: a lambda
			// still postponed (e.g. the last statement, resolved in dependent mode) contributes
			// no return to the outer one.
			if _, analyzed := b.AnalyzedLambdas[declInBody{b.BodyId, k.Decl}]; analyzed {
				if f, ok := b.Arena.Decl(k.Decl).Kind.(*hir.AnonymousFunctionDecl); ok && f.Body != nil {
					stack = append(stack, f.Body.Root)
				}
			}
		}
		ForEachChild(kind, func(c sema.ExprId) { stack = append(stack, c) })
	}
	s := (*out)[start:]
	for i, j := 0, len(s)-1; i < j; i, j = i+1, j-1 {
		s[i], s[j] = s[j], s[i]
	}
}

// hasResolvedType: the expression already has a type (FirExpression.isResolved).
func (b *Transformer) hasResolvedType(id sema.ExprId) bool { return b.Ty(id) != 0 }

func (b *Transformer) buildResolvedQualifier(q calls.ResolvedQualifier) dfa.ExprRef {
	return b.callHost().BuildResolvedQualifier(q)
}

func (b *Transformer) markQualifierNotUsedAsExpression(q dfa.ExprRef) {
	b.callHost().MarkQualifierNotUsedAsExpression(q)
}
