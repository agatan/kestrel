package body

// Port of FirAbstractContractResolveTransformerDispatcher.kt and ConeEffectExtractor.kt from the
// Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
// contributors, Apache License 2.0). Modified: translated to Go.
//
// The CONTRACTS phase of source functions, computed on demand (any goroutine, cached per symbol)
// instead of as a separate pass: the legacy contract { ... } call (first statement of the body)
// is resolved with the function's body context on a private clone of the body arena (nothing is
// published: BODY_RESOLVE resolves the body again), then its lambda is converted to effects by
// the ConeEffectExtractor.
//
// Erroneous effects (unresolvedEffects) are kept beside the resolved contract with the reason
// FirContractChecker reports for them (SourceContractDescription).
//
// Not ported: contracts of local functions and anonymous functions, and the contract [...]
// syntax (FirRawContractDescription).

import (
	"fmt"
	"strconv"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/goroutine"
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// UnresolvedEffect is a statement of a contract block that is no valid effect (unresolvedEffects).
type UnresolvedEffect struct {
	Source sema.Source
	// Reason of the diagnostic FirContractChecker.DiagnosticExtractor finds in the element (""
	// with HasReason false: none, nothing is reported then).
	Reason    string
	HasReason bool
	// InferenceErrors are the expressions of the element FirExpressionWithErrorTypeChecker
	// reports INFERENCE_ERROR on (their types are errors of the CONTRACTS phase).
	InferenceErrors []sema.Source
}

// SourceContractKind is the outcome of the CONTRACTS phase for a source description.
type SourceContractKind uint8

const (
	// ContractDropped: the contract call is not kotlin.contracts.contract: no description.
	ContractDropped SourceContractKind = iota
	// ContractError is FirErrorContractDescription: the call's argument is not a lambda with a
	// body.
	ContractError
	// ContractResolved is FirResolvedContractDescription.
	ContractResolved
)

// SourceContractDescription is what the CONTRACTS phase makes of the description of a source
// function.
type SourceContractDescription struct {
	Kind     SourceContractKind
	Contract *contract.ResolvedContract
	// EffectSources are the statements of contract.effects; IgnoredEffects counts the valid
	// effects left out of them.
	EffectSources  []sema.Source
	IgnoredEffects int
	Unresolved     []UnresolvedEffect
}

var sourceContracts sync.Map // sema.CallableSymbol -> *SourceContractDescription

// goroutineSet is a set of symbols per goroutine.
type goroutineSet struct {
	mu sync.Mutex
	m  map[uint64]map[sema.CallableSymbol]struct{}
}

func (s *goroutineSet) contains(symbol sema.CallableSymbol) bool {
	g := goroutine.Key()
	s.mu.Lock()
	defer s.mu.Unlock()
	_, ok := s.m[g][symbol]
	return ok
}

func (s *goroutineSet) with(symbol sema.CallableSymbol, f func()) {
	g := goroutine.Key()
	s.mu.Lock()
	if s.m == nil {
		s.m = map[uint64]map[sema.CallableSymbol]struct{}{}
	}
	set := s.m[g]
	if set == nil {
		set = map[sema.CallableSymbol]struct{}{}
		s.m[g] = set
	}
	set[symbol] = struct{}{}
	s.mu.Unlock()
	defer func() {
		s.mu.Lock()
		delete(set, symbol)
		if len(set) == 0 {
			delete(s.m, g)
		}
		s.mu.Unlock()
	}()
	f()
}

// computingContracts are the source contracts being resolved on each goroutine.
var computingContracts goroutineSet

// SourceContract is the resolved contract of a source function or secondary constructor (nil: no
// contract description, the contract call is not kotlin.contracts.contract, or an error contract).
func SourceContract(p *Phase, symbol sema.CallableSymbol) *contract.ResolvedContract {
	d := SourceContractDescriptionOf(p, symbol)
	if d == nil || d.Kind != ContractResolved {
		return nil
	}
	return d.Contract
}

// SourceContractDescriptionOf is the contract description of a source function, secondary
// constructor or accessor after the CONTRACTS phase; nil when it has no legacy contract { } call,
// or while it is computed on this goroutine.
func SourceContractDescriptionOf(p *Phase, symbol sema.CallableSymbol) *SourceContractDescription {
	o := symbol.Data().Origin
	desc, body := sourceContractDescriptionOf(p, symbol)
	if desc == nil || !desc.IsLegacy || body == nil {
		return nil
	}
	if v, ok := sourceContracts.Load(symbol); ok {
		return v.(*SourceContractDescription)
	}
	// A contract whose resolution needs itself on this goroutine (through implicit types of
	// declarations calling the function with lambda arguments) is not available yet.
	if computingContracts.contains(symbol) {
		return nil
	}
	var result *SourceContractDescription
	computingContracts.with(symbol, func() {
		result = resolveFunctionContract(p, o.Session, o.File, o.Decl, symbol, *body, desc.ContractCall)
	})
	v, _ := sourceContracts.LoadOrStore(symbol, result)
	return v.(*SourceContractDescription)
}

// resolveFunctionContract is transformNamedFunction / transformConstructor of
// FirDeclarationsContractResolveTransformer along the designation file -> outer classes ->
// function.
func resolveFunctionContract(p *Phase, session sema.SessionId, file sema.FileId, decl sema.DeclId, symbol sema.CallableSymbol, body hir.Code, contractCall sema.ExprId) *SourceContractDescription {
	_, fileIdx := p.R.FileLoc(file)
	rs := p.R.Session(session)
	h := p.R.HirFile(file)
	// The session's parents have no entries for accessors: their designation is the property's.
	var property sema.DeclId
	if _, ok := h.Arena.Decl(decl).Kind.(*hir.AccessorDecl); ok {
		for i := range h.Arena.Decls {
			if pd, ok := h.Arena.Decls[i].Kind.(*hir.PropertyDecl); ok && (pd.Getter == decl || pd.Setter == decl) {
				property = sema.DeclIdOf(i)
				break
			}
		}
		if property == 0 {
			panic("body: accessor without its property")
		}
	}
	start := decl
	if property != 0 {
		start = property
	}
	var path []sema.DeclId
	for cur := rs.Parent(fileIdx, start); cur != 0; cur = rs.Parent(fileIdx, cur) {
		path = append(path, cur)
	}
	for i, j := 0, len(path)-1; i < j; i, j = i+1, j-1 {
		path[i], path[j] = path[j], path[i]
	}
	t := NewTransformer(p, session, fileIdx, false)
	t.enterFile()
	var result *SourceContractDescription
	t.withDesignation(path, func() {
		if property != 0 {
			// owner.valueParameters + owner.propertySymbol.fir.contextParameters.
			propertySymbol := t.FileCallable(property)
			t.WithPropertyAccessorForContract(property, decl, func() {
				result = t.resolveLegacyContract(symbol, propertySymbol, body, contractCall)
			})
		} else {
			result = t.resolveContractOfFunction(decl, symbol, body, contractCall)
		}
	})
	t.DFA.GraphBuilder.Release()
	if result == nil {
		return &SourceContractDescription{Kind: ContractDropped}
	}
	return result
}

// withDesignation enters the classes of path (outermost first) like ResolveAlongDesignation.
func (b *Transformer) withDesignation(path []sema.DeclId, f func()) {
	if len(path) == 0 {
		f()
		return
	}
	class, rest := path[0], path[1:]
	sym := b.FileClass(class)
	label := b.File.Arena.Decl(class).Name
	key := dfa.DeclKey{Decl: class}
	b.WithContainingClass(sym, func() {
		b.WithSwitchedTowerDataModeForStaticNestedClass(sym, func() {
			b.WithScopesForClass(sym, label, nil, nil, func() {
				b.WithContainer(Container{Kind: ContainerClass, Class: sym, Decl: key}, func() { b.withDesignation(rest, f) })
			})
		})
	})
}

// resolveContractOfFunction is withNamedFunction + forFunctionBody, or withConstructor +
// forConstructorBody, around transformContractDescriptionOwner (nil: neither).
func (b *Transformer) resolveContractOfFunction(decl sema.DeclId, symbol sema.CallableSymbol, body hir.Code, contractCall sema.ExprId) *SourceContractDescription {
	r := hir.FileRef(decl)
	key := dfa.DeclKey{Decl: decl}
	var result *SourceContractDescription
	switch k := b.File.Arena.Decl(decl).Kind.(type) {
	case *hir.FunctionDecl:
		b.WithTypeParametersOf(symbol.Data().TypeParameters, func() {
			b.WithContainer(Container{Kind: ContainerCallable, Callable: symbol, Decl: key, CallableKind: CcFunction}, func() {
				b.forFunctionBody(r, symbol, k.ContextParameters, k.ValueParameters, func() {
					result = b.resolveLegacyContract(symbol, symbol, body, contractCall)
				})
			})
		})
	case *hir.ConstructorDecl:
		b.WithContainer(Container{Kind: ContainerCallable, Callable: symbol, Decl: key, CallableKind: CcConstructor}, func() {
			b.forSecondaryConstructorBody(r, k.ValueParameters, func() {
				result = b.resolveLegacyContract(symbol, symbol, body, contractCall)
			})
		})
	}
	return result
}

// resolveLegacyContract is transformLegacyRawContractDescriptionOwner: the contract { ... } call
// of body, resolved privately in the current body context of owner; the context parameters are
// those of contextOwner (the property of an accessor, else owner).
func (b *Transformer) resolveLegacyContract(owner, contextOwner sema.CallableSymbol, body hir.Code, contractCall sema.ExprId) *SourceContractDescription {
	b.DFA.EnterContractDescription(b.DfaHost())
	wasInside := b.InsideContractDescription
	b.InsideContractDescription = true
	var result *SourceContractDescription
	b.WithPrivateBody(body, func(sema.ExprId) {
		call := b.TransformExpr(contractCall, calls.ContextIndependent)
		result = b.extractLegacyContract(call, owner, contextOwner)
	})
	b.InsideContractDescription = wasInside
	b.DFA.ExitContractDescription()
	return result
}

// extractLegacyContract is the effects of a resolved contract { ... } call
// (buildResolvedContractDescription).
func (b *Transformer) extractLegacyContract(call sema.ExprId, owner, contextOwner sema.CallableSymbol) *SourceContractDescription {
	dropped, errored := &SourceContractDescription{Kind: ContractDropped}, &SourceContractDescription{Kind: ContractError}
	k, ok := b.Kind(call).(*hir.Call)
	if !ok {
		return dropped
	}
	if id, ok := resolvedCallableId(&k.Callee); !ok || id != contractsId("", "contract") {
		// A user-defined contract: the description is dropped.
		return dropped
	}
	// arguments.singleOrNull() as? FirAnonymousFunctionExpression, a lambda with a body.
	var argument sema.ExprId
	if k.Resolved != nil && k.Resolved.HasArgumentMapping {
		if len(k.Resolved.ArgumentMapping) != 1 {
			return errored
		}
		argument = k.Resolved.ArgumentMapping[0].Expr
	} else {
		if len(k.Arguments) != 1 {
			return errored
		}
		argument = k.Arguments[0].Expr
	}
	lambda, ok := b.Kind(argument).(*hir.AnonymousFunctionExpr)
	if !ok {
		return errored
	}
	af, ok := b.Arena.Decl(lambda.Decl).Kind.(*hir.AnonymousFunctionDecl)
	if !ok || !af.IsLambda || af.Body == nil {
		return errored
	}
	blk, ok := b.Kind(af.Body.Root).(*hir.Block)
	if !ok {
		return errored
	}
	signature, contextSignature := SignatureOf(owner), SignatureOf(contextOwner)
	if signature == nil || contextSignature == nil {
		return dropped
	}
	x := &coneEffectExtractor{t: b, owner: owner, ownerHasReceiver: signature.Receiver != 0}
	for _, p := range signature.ValueParameters {
		x.parameters = append(x.parameters, p.Symbol)
	}
	for _, p := range contextSignature.ContextParameters {
		x.parameters = append(x.parameters, p.Symbol)
	}
	result := &SourceContractDescription{Kind: ContractResolved, Contract: &contract.ResolvedContract{}}
	for _, s := range blk.Statements {
		var e element
		var source sema.Source
		if s.IsDecl {
			// visitElement.
			e, source = illegalElement(), b.Arena.Decl(s.Decl).Source
		} else {
			source = b.E(s.Expr).Source
			if source.IsDesugared(sema.DImplicitReturnFromExpressionBody) {
				continue
			}
			e = x.visit(s.Expr)
		}
		switch e.kind {
		case elEffect:
			result.Contract.Effects = append(result.Contract.Effects, *e.effect)
			result.EffectSources = append(result.EffectSources, source)
		case elIgnoredEffect:
			result.IgnoredEffects++
		case elErroneous:
			result.Unresolved = append(result.Unresolved, UnresolvedEffect{Source: source, Reason: e.reason, HasReason: e.hasReason, InferenceErrors: b.inferenceErrorsIn(s)})
		default:
			// Not an effect: DiagnosticExtractor finds no diagnostic in a valid element.
			result.Unresolved = append(result.Unresolved, UnresolvedEffect{Source: source, InferenceErrors: b.inferenceErrorsIn(s)})
		}
	}
	return result
}

// inferenceErrorsIn are the sources of the expressions of statement s that
// FirExpressionWithErrorTypeChecker reports INFERENCE_ERROR on: typed with an InferenceError
// error type, with no diagnostic of their own or of their callee.
func (b *Transformer) inferenceErrorsIn(s hir.Stmt) []sema.Source {
	if s.IsDecl {
		return nil
	}
	var out []sema.Source
	var visit func(e sema.ExprId)
	visit = func(e sema.ExprId) {
		x := b.E(e)
		ForEachChild(x.Kind, visit)
		t := x.Ty
		if t == 0 || t.Kind() != sema.KError || t.Data().Error().Tag != sema.ErrInferenceError || x.Source.Src.IsNone() {
			return
		}
		switch k := x.Kind.(type) {
		case *hir.Block, *hir.SafeCall, *hir.SmartCast, *hir.ErrorExpr:
			return
		case *hir.QualifiedAccess:
			if k.Callee.Kind == hir.RefError || k.Callee.Kind == hir.RefConeError || k.Callee.Kind == hir.RefResolvedError {
				return
			}
		case *hir.Call:
			if k.Callee.Kind == hir.RefError || k.Callee.Kind == hir.RefConeError || k.Callee.Kind == hir.RefResolvedError {
				return
			}
		}
		out = append(out, x.Source)
	}
	visit(s.Expr)
	return out
}

var contractsPackage = sema.ParseFqName("kotlin.contracts")

func contractsId(class, name string) sema.CallableId {
	if class == "" {
		return sema.TopLevelCallableId(contractsPackage, sema.NewName(name))
	}
	return sema.MemberCallableId(sema.NewClassId(contractsPackage, sema.FqNameOf(sema.NewName(class)), false), sema.NewName(name))
}

func booleanId(name string) sema.CallableId {
	return sema.MemberCallableId(sema.StandardClassIDs().Boolean, sema.NewName(name))
}

// resolvedCallableId is toResolvedCallableSymbol()?.callableId (of the declaration, through
// fake overrides).
func resolvedCallableId(callee *hir.Reference) (sema.CallableId, bool) {
	var s hir.ResolvedSymbol
	switch callee.Kind {
	case hir.RefResolvedNamed:
		s = callee.ResolvedSymbol
	case hir.RefResolvedError:
		// FirResolvedErrorReference is a resolved reference too.
		s = callee.ResolvedError.Symbol
	default:
		return sema.CallableId{}, false
	}
	if s.Kind != hir.SymCallable {
		return sema.CallableId{}, false
	}
	return memberscope.UnwrapFakeOverrides(s.Callable).Data().Id, true
}

type elementKind uint8

const (
	elEffect elementKind = iota
	// elIgnoredEffect: a valid effect data flow analysis does not use
	// (ConeReturnsResultOfDeclaration).
	elIgnoredEffect
	elBoolean
	// elParameter is ConeValueParameterReference / ConeBooleanValueParameterReference.
	elParameter
	// elConstant is ConeConstantReference (TRUE/FALSE are also boolean expressions).
	elConstant
	// elErroneous: an element with erroneous == true (class: the element classes it is an
	// instance of; reason: the diagnostic FirContractChecker.DiagnosticExtractor returns for it).
	elErroneous
)

type erroneousClass uint8

const (
	// errElement is KtErroneousContractElement: an effect declaration and a boolean expression.
	errElement erroneousClass = iota
	// errEffect: an effect declaration with an erroneous part (KtErroneousCallsEffectDeclaration).
	errEffect
	// errBoolean: a boolean expression with an erroneous part (KtErroneousIsInstancePredicate).
	errBoolean
	// errParameter is KtErroneousValueParameterReference.
	errParameter
)

// element is ConeContractDescriptionElement.
type element struct {
	kind      elementKind
	effect    *contract.EffectDeclaration
	boolean   *contract.BooleanExpression
	index     int32
	isBoolean bool
	constant  contract.ConstantReference
	class     erroneousClass
	reason    string
	hasReason bool
}

// part is a part of an element: the valid part, or the reason found in the erroneous one.
type part[T any] struct {
	value     T
	ok        bool
	reason    string
	hasReason bool
}

func okPart[T any](v T) part[T] { return part[T]{value: v, ok: true} }
func errPart[T any](reason string, hasReason bool) part[T] {
	return part[T]{reason: reason, hasReason: hasReason}
}

// erroneous is ConeContractDescriptionError.asElement().
func erroneous(reason string) element {
	return element{kind: elErroneous, class: errElement, reason: reason, hasReason: true}
}

// illegalElement is ConeContractDescriptionError.IllegalElement.
func illegalElement() element { return erroneous("illegal element in contract description") }

func erroneousOf[A any](class erroneousClass, a part[A]) element {
	return element{kind: elErroneous, class: class, reason: a.reason, hasReason: a.hasReason}
}

// combine is the element built from two parts, or the erroneous element of class class whose
// diagnostic is the first one found in the parts.
func combine[A, B any](class erroneousClass, a part[A], b part[B], build func(A, B) element) element {
	if a.ok && b.ok {
		return build(a.value, b.value)
	}
	e := element{kind: elErroneous, class: class}
	switch {
	case !a.ok && a.hasReason:
		e.reason, e.hasReason = a.reason, true
	case !b.ok && b.hasReason:
		e.reason, e.hasReason = b.reason, true
	}
	return e
}

// wrap is combine of one part.
func wrap[A any](class erroneousClass, a part[A], build func(A) element) element {
	if a.ok {
		return build(a.value)
	}
	return erroneousOf(class, a)
}

// intoEffect is as? ConeEffectDeclaration (false: not one; a nil effect: a valid effect data
// flow analysis does not use).
func (e element) intoEffect() (part[*contract.EffectDeclaration], bool) {
	switch {
	case e.kind == elEffect:
		return okPart(e.effect), true
	case e.kind == elIgnoredEffect:
		return okPart[*contract.EffectDeclaration](nil), true
	case e.kind == elErroneous && (e.class == errElement || e.class == errEffect):
		return errPart[*contract.EffectDeclaration](e.reason, e.hasReason), true
	}
	return part[*contract.EffectDeclaration]{}, false
}

// intoBoolean is as? ConeBooleanExpression.
func (e element) intoBoolean() (part[*contract.BooleanExpression], bool) {
	switch {
	case e.kind == elBoolean:
		return okPart(e.boolean), true
	case e.kind == elParameter && e.isBoolean:
		return okPart(&contract.BooleanExpression{Kind: contract.BoolParameter, Parameter: e.index}), true
	case e.kind == elConstant && e.constant == contract.True:
		return okPart(&contract.BooleanExpression{Kind: contract.BoolConstant, Value: true}), true
	case e.kind == elConstant && e.constant == contract.False:
		return okPart(&contract.BooleanExpression{Kind: contract.BoolConstant, Value: false}), true
	case e.kind == elErroneous && (e.class == errElement || e.class == errBoolean):
		return errPart[*contract.BooleanExpression](e.reason, e.hasReason), true
	}
	return part[*contract.BooleanExpression]{}, false
}

// renderCallableId is CallableId.toString().
func renderCallableId(id sema.CallableId) string {
	pkg := strings.ReplaceAll(id.Package.String(), ".", "/")
	if id.Class != 0 {
		return pkg + "/" + id.Class.Relative().String() + "." + id.Name.String()
	}
	return pkg + "/" + id.Name.String()
}

// renderLiteral is FirLiteralExpression.render().
func renderLiteral(v hir.LiteralValue) string {
	switch v.Kind {
	case hir.ValNull:
		return "Null(null)"
	case hir.ValBool:
		return fmt.Sprintf("Boolean(%v)", v.I != 0)
	case hir.ValChar:
		r := rune(v.I)
		if v.I < 0 || v.I > 0x10FFFF || (v.I >= 0xD800 && v.I <= 0xDFFF) {
			r = '�'
		}
		return "Char(" + string(r) + ")"
	case hir.ValInteger:
		return "Int(" + strconv.FormatInt(v.I, 10) + ")"
	case hir.ValFloat:
		return "Float(" + rustFloat(v.F, 32) + ")"
	case hir.ValDouble:
		return "Double(" + rustFloat(v.F, 64) + ")"
	}
	return "String(" + v.S + ")"
}

// rustFloat is the Rust Display of a float (shortest representation, no exponent).
func rustFloat(f float64, bits int) string {
	s := strconv.FormatFloat(f, 'f', -1, bits)
	return s
}

// opaque is the text kotlinc prints for an element or expression whose class has no toString
// (ClassName@identityHash, different in every run).
const opaque = "<element>"

// coneEffectExtractor is ConeEffectExtractor over the resolved contract lambda.
type coneEffectExtractor struct {
	t     *Transformer
	owner sema.CallableSymbol
	// parameters are valueAndContextParameters.
	parameters       []sema.CallableSymbol
	ownerHasReceiver bool
}

func (x *coneEffectExtractor) feature(name string, since ts.LanguageVersion) bool {
	l := x.t.R.Language(x.t.Session)
	if on, ok := l.ExplicitFeatures[name]; ok {
		return on
	}
	return since.AtMost(l.LanguageVersion)
}

var v23, v25 = ts.LanguageVersion{Major: 2, Minor: 3}, ts.LanguageVersion{Major: 2, Minor: 5}

// booleanOf is asContractBooleanExpression.
func (x *coneEffectExtractor) booleanOf(e sema.ExprId) part[*contract.BooleanExpression] {
	if p, ok := x.visit(e).intoBoolean(); ok {
		return p
	}
	return errPart[*contract.BooleanExpression](fmt.Sprintf("'%s' is not a boolean expression", opaque), true)
}

// parameterOf is asContractValueExpression(argumentName) (e 0: no argument).
func (x *coneEffectExtractor) parameterOf(e sema.ExprId, argumentName string) part[int32] {
	if e == 0 {
		return errPart[int32](fmt.Sprintf("no argument for call '%s' found", argumentName), true)
	}
	el := x.visit(e)
	switch {
	case el.kind == elParameter:
		return okPart(el.index)
	case el.kind == elErroneous && (el.class == errParameter || el.class == errElement):
		// errElement: NotAParameterReference(element).
		return errPart[int32](el.reason, el.hasReason)
	}
	return errPart[int32]("element is not a parameter or receiver reference", true)
}

func effectElement(d contract.EffectDeclaration) element { return element{kind: elEffect, effect: &d} }
func booleanElement(b contract.BooleanExpression) element {
	return element{kind: elBoolean, boolean: &b}
}

func (x *coneEffectExtractor) visit(e sema.ExprId) element {
	b := x.t
	expr := b.E(e)
	switch k := expr.Kind.(type) {
	case *hir.Call:
		return x.visitCall(k)
	case *hir.BooleanOperator:
		op := contract.Or
		if k.IsAnd {
			op = contract.And
		}
		return combine(errBoolean, x.booleanOf(k.Left), x.booleanOf(k.Right), func(l, r *contract.BooleanExpression) element {
			return booleanElement(contract.BooleanExpression{Kind: contract.BoolBinary, Left: l, Right: r, Op: op})
		})
	case *hir.Equality:
		isNegated := k.Op == hir.OpNotEq || k.Op == hir.OpNotIdentity
		lit, ok := b.Kind(k.Right).(*hir.Literal)
		if !ok {
			return erroneous(fmt.Sprintf("'%s' is not a constant reference", opaque))
		}
		if lit.Value.Kind != hir.ValNull {
			return erroneous(renderLiteral(lit.Value) + "is not a null")
		}
		return wrap(errBoolean, x.parameterOf(k.Left, "other"), func(index int32) element {
			return booleanElement(contract.BooleanExpression{Kind: contract.BoolIsNull, Parameter: index, Negated: isNegated})
		})
	case *hir.SmartCast:
		return x.visit(k.Original)
	case *hir.QualifiedAccess:
		if k.Callee.Kind == hir.RefBoundThis {
			if t := k.Callee.BoundThis; t.HasBound && expr.Ty != 0 {
				return x.visitThis(t.Bound, expr.Ty)
			}
			return erroneous("can't resolve 'this' reference")
		}
		if k.Callee.Kind != hir.RefResolvedNamed || k.Callee.ResolvedSymbol.Kind != hir.SymCallable {
			return erroneous(fmt.Sprintf("unresolved call '%s' in contract description", referenceName(&k.Callee)))
		}
		c := k.Callee.ResolvedSymbol.Callable
		name := c.Data().Id.Name
		illegal := func(reason string) element {
			return element{kind: elErroneous, class: errParameter, reason: reason, hasReason: true}
		}
		if c.Kind() != sema.CallableValueParameter {
			return illegal(fmt.Sprintf("'%s' is not a value parameter", name))
		}
		index := -1
		for i, p := range x.parameters {
			if p == c {
				index = i
				break
			}
		}
		if index < 0 {
			return illegal(fmt.Sprintf("value parameter '%s' is not found in parameters of outer function", name))
		}
		t, _ := c.Data().ReturnType.Get()
		return element{kind: elParameter, index: int32(index), isBoolean: t == b.Builtin().Boolean}
	case *hir.Literal:
		switch k.Value.Kind {
		case hir.ValNull:
			return element{kind: elConstant, constant: contract.Null}
		case hir.ValBool:
			if k.Value.I != 0 {
				return element{kind: elConstant, constant: contract.True}
			}
			return element{kind: elConstant, constant: contract.False}
		}
		return erroneous(renderLiteral(k.Value) + "is not a null, true or false")
	case *hir.TypeOperatorCall:
		reference := x.parameterOf(k.Argument, "target")
		t := b.Arena.TypeRef(k.TypeRef).Ty
		if t == 0 {
			return illegalElement()
		}
		t = b.FullyExpandedType(t)
		if t.Kind() == sema.KTypeParameter {
			// KtErroneousIsInstancePredicate: its diagnostic, whatever the argument is.
			param := t.Value().Param
			name := param.Data().Name
			owned := false
			for _, p := range x.owner.Data().TypeParameters {
				if p == param {
					owned = true
				}
			}
			if !owned {
				return element{kind: elErroneous, class: errBoolean, reason: fmt.Sprintf("type parameter '%s' does not belong to contract owner", name), hasReason: true}
			}
			if !param.Data().IsReified && !x.feature("AllowCheckForErasedTypesInContracts", v23) {
				return element{kind: elErroneous, class: errBoolean, reason: fmt.Sprintf("type parameter '%s' is not reified", name), hasReason: true}
			}
		}
		negated := k.Op == hir.OpNotIs
		return wrap(errBoolean, reference, func(index int32) element {
			return booleanElement(contract.BooleanExpression{Kind: contract.BoolIsInstance, Parameter: index, Type: t, Negated: negated})
		})
	}
	return illegalElement()
}

func (x *coneEffectExtractor) visitCall(k *hir.Call) element {
	id, ok := resolvedCallableId(&k.Callee)
	if !ok {
		return erroneous(fmt.Sprintf("unresolved call '%s' in contract description", referenceName(&k.Callee)))
	}
	var args []sema.ExprId
	if k.Resolved != nil && k.Resolved.HasArgumentMapping {
		for _, m := range k.Resolved.ArgumentMapping {
			args = append(args, m.Expr)
		}
	} else {
		for _, a := range k.Arguments {
			if a.Kind != hir.ArgSpread {
				args = append(args, a.Expr)
			}
		}
	}
	receiver := k.ExplicitReceiver
	name := id.Name.String()
	noReceiver := fmt.Sprintf("no receiver for call '%s' found", name)
	noArgument := fmt.Sprintf("no argument for call '%s' found", name)
	firstArg := sema.ExprId(0)
	if len(args) > 0 {
		firstArg = args[0]
	}
	effectOfReceiver := func() part[*contract.EffectDeclaration] {
		if receiver != 0 {
			if p, ok := x.visit(receiver).intoEffect(); ok {
				return p
			}
		}
		return errPart[*contract.EffectDeclaration](noReceiver, true)
	}
	booleanOfReceiver := func() part[*contract.BooleanExpression] {
		if receiver != 0 {
			if p, ok := x.visit(receiver).intoBoolean(); ok {
				return p
			}
		}
		return errPart[*contract.BooleanExpression](noReceiver, true)
	}
	notDsl := func() element {
		return erroneous(fmt.Sprintf("'%s' is not part of the contracts DSL", renderCallableId(id)))
	}
	switch id {
	case contractsId("SimpleEffect", "implies"):
		condition := errPart[*contract.BooleanExpression](noArgument, true)
		if firstArg != 0 {
			if p, ok := x.visit(firstArg).intoBoolean(); ok {
				condition = p
			}
		}
		return combine(errEffect, effectOfReceiver(), condition, func(effect *contract.EffectDeclaration, condition *contract.BooleanExpression) element {
			if effect == nil {
				return element{kind: elIgnoredEffect}
			}
			return effectElement(contract.EffectDeclaration{Kind: contract.EffectConditional, Effect: effect, Condition: condition})
		})
	case contractsId("ContractBuilder", "returns"):
		value := okPart(contract.Wildcard)
		if firstArg != 0 {
			if el := x.visit(firstArg); el.kind == elConstant {
				value = okPart(el.constant)
			} else {
				// KtErroneousConstantReference(NotAConstant(value)).
				value = errPart[contract.ConstantReference](fmt.Sprintf("'%s' is not a constant reference", opaque), true)
			}
		}
		return wrap(errEffect, value, func(v contract.ConstantReference) element {
			return effectElement(contract.EffectDeclaration{Kind: contract.EffectReturns, Value: v})
		})
	case contractsId("ContractBuilder", "returnsNotNull"):
		return effectElement(contract.EffectDeclaration{Kind: contract.EffectReturns, Value: contract.NotNull})
	case contractsId("ContractBuilder", "callsInPlace"):
		reference := x.parameterOf(firstArg, "lambda")
		kind := contract.Unknown
		if len(args) > 1 {
			parsed, ok := x.parseInvocationKind(args[1])
			if !ok {
				// KtErroneousCallsEffectDeclaration: its diagnostic, whatever the reference is.
				return element{kind: elErroneous, class: errEffect, reason: fmt.Sprintf("'%s' is not a valid invocation kind", opaque), hasReason: true}
			}
			kind = parsed
		}
		return wrap(errEffect, reference, func(index int32) element {
			return effectElement(contract.EffectDeclaration{Kind: contract.EffectCallsInPlace, Parameter: index, Range: kind})
		})
	case contractsId("ContractBuilder", "implies"):
		if !x.feature("ConditionImpliesReturnsContracts", v23) {
			return notDsl()
		}
		condition := booleanOfReceiver()
		if firstArg == 0 {
			return element{kind: elErroneous, class: errElement, reason: noArgument, hasReason: true}
		}
		effect, ok := x.visit(firstArg).intoEffect()
		if !ok {
			return illegalElement()
		}
		return combine(errEffect, condition, effect, func(condition *contract.BooleanExpression, effect *contract.EffectDeclaration) element {
			if effect == nil {
				return element{kind: elIgnoredEffect}
			}
			return effectElement(contract.EffectDeclaration{Kind: contract.EffectConditionalReturns, Condition: condition, Effect: effect})
		})
	case contractsId("ContractBuilder", "holdsIn"):
		if !x.feature("HoldsInContracts", v23) {
			return notDsl()
		}
		return combine(errEffect, booleanOfReceiver(), x.parameterOf(firstArg, "lambda"), func(condition *contract.BooleanExpression, index int32) element {
			return effectElement(contract.EffectDeclaration{Kind: contract.EffectHoldsIn, Condition: condition, Parameter: index})
		})
	case contractsId("ContractBuilder", "returnsResultOf"):
		if !x.t.R.Language(x.t.Session).ReturnValueChecker || !x.feature("AllowReturnsResultOfContract", v25) {
			return erroneous("requires language features '-Xallow-returns-result-of', '-Xreturn-value-checker' to be enabled")
		}
		// ConeReturnsResultOfDeclaration: DiagnosticExtractor does not look into it.
		if x.parameterOf(firstArg, "lambda").ok {
			return element{kind: elIgnoredEffect}
		}
		return element{kind: elErroneous, class: errEffect}
	case booleanId("and"), booleanId("or"):
		left := errPart[*contract.BooleanExpression](noReceiver, true)
		if receiver != 0 {
			left = x.booleanOf(receiver)
		}
		right := errPart[*contract.BooleanExpression](noArgument, true)
		if firstArg != 0 {
			right = x.booleanOf(firstArg)
		}
		op := contract.Or
		if id == booleanId("and") {
			op = contract.And
		}
		return combine(errBoolean, left, right, func(l, r *contract.BooleanExpression) element {
			return booleanElement(contract.BooleanExpression{Kind: contract.BoolBinary, Left: l, Right: r, Op: op})
		})
	case booleanId("not"):
		argument := errPart[*contract.BooleanExpression](noReceiver, true)
		if receiver != 0 {
			argument = x.booleanOf(receiver)
		}
		return wrap(errBoolean, argument, func(a *contract.BooleanExpression) element {
			return booleanElement(contract.BooleanExpression{Kind: contract.BoolNot, Left: a})
		})
	}
	return notDsl()
}

// visitThis is visitThisReceiverExpression.
func (x *coneEffectExtractor) visitThis(bound hir.ThisOwner, ty sema.TypeId) element {
	allowed := false
	switch bound.Kind {
	case hir.ThisExtensionReceiver:
		// declaration == owner || owner.isAccessorOf(declaration)
		c := bound.Callable
		allowed = c == x.owner
		if a, ok := c.Data().Accessors.Get(); ok && (a.Getter == x.owner || a.Setter == x.owner) {
			allowed = true
		}
	case hir.ThisClass:
		dc := x.owner.Data().DispatchClass
		allowed = dc != 0 && dc == bound.Class.Data().ClassId && !x.ownerHasReceiver
	}
	if allowed {
		return element{kind: elParameter, index: -1, isBoolean: ty == x.t.Builtin().Boolean}
	}
	return erroneous("'this' can only be a qualified reference to the extension receiver of contract owner.")
}

// parseInvocationKind is parseInvocationKind.
func (x *coneEffectExtractor) parseInvocationKind(e sema.ExprId) (contract.EventOccurrencesRange, bool) {
	q, ok := x.t.Kind(e).(*hir.QualifiedAccess)
	if !ok {
		return 0, false
	}
	id, ok := resolvedCallableId(&q.Callee)
	if !ok {
		return 0, false
	}
	switch id {
	case contractsId("InvocationKind", "EXACTLY_ONCE"):
		return contract.ExactlyOnce, true
	case contractsId("InvocationKind", "AT_LEAST_ONCE"):
		return contract.AtLeastOnce, true
	case contractsId("InvocationKind", "AT_MOST_ONCE"):
		return contract.AtMostOnce, true
	case contractsId("InvocationKind", "UNKNOWN"):
		return contract.Unknown, true
	}
	return 0, false
}

// referenceName is (calleeReference as? FirNamedReference)?.name, else <unresolved>.
func referenceName(callee *hir.Reference) string {
	switch callee.Kind {
	case hir.RefNamed, hir.RefResolved, hir.RefWithCandidate, hir.RefResolvedNamed, hir.RefConeError:
		return callee.Name.String()
	case hir.RefResolvedError:
		return callee.ResolvedError.Name.String()
	case hir.RefError:
		if callee.HasName {
			return callee.Name.String()
		}
	}
	return "<unresolved>"
}

var _ = resolver.Diagnostic{}
