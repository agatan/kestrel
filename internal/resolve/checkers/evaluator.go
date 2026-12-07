package checkers

// Port of crates/kestrel_resolve/src/checkers/evaluator: FirExpressionEvaluator.evaluateExpression
// at the checker stage (EvaluationVisitor of kotlinc 2.4.21 FirExpressionEvaluator.kt). It
// computes the result kind and source, and values only as far as they decide a kind; where it
// cannot decide, the expression counts as evaluated.

import (
	"strings"
	"unicode/utf16"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// evalFailure is a FirEvaluatorResult.NotEvaluated subclass.
type evalFailure uint8

const (
	failNotConst evalFailure = iota
	failResolutionError
	failEnumNotConst
	failNotKClassLiteral
	failKClassLiteralOfTypeParameterError
	failNotConstValInConstExpression
	failControlFlowNotSupported
	failDivisionByZero
	failTrimMarginBlankPrefix
)

type evalValueKind uint8

const (
	// valLiteral is a FirLiteralExpression (HasLit false: the value is not computed).
	valLiteral evalValueKind = iota
	valEnumEntry
	valCallableReference
	valOther
)

type evalValue struct {
	Kind   evalValueKind
	HasLit bool
	Lit    sema.ConstValue
	// Name: valEnumEntry, valCallableReference.
	Name sema.Name
}

// evaluation is FirEvaluatorResult.
type evaluation struct {
	Evaluated bool
	Value     evalValue
	Failure   evalFailure
	Source    hir.Source
}

var evalUnknown = evaluation{Evaluated: true}

func evaluated(v evalValue) evaluation { return evaluation{Evaluated: true, Value: v} }
func evalLit(v sema.ConstValue) evaluation {
	return evaluated(evalValue{Kind: valLiteral, HasLit: true, Lit: v})
}
func evalOther() evaluation { return evaluated(evalValue{Kind: valOther}) }
func notEvaluated(f evalFailure, s hir.Source) evaluation {
	return evaluation{Failure: f, Source: s}
}

// evaluateExpression is FirExpressionEvaluator.evaluateExpression (false: no resolved type).
func evaluateExpression(ctx *Context, e ExprNode) (evaluation, bool) {
	if e.Expr.Ty == 0 {
		return evaluation{}, false
	}
	return (&exprEvaluator{ctx}).eval(e), true
}

var kotlinPackage = sema.ParseFqName("kotlin")
var kotlinReflectPackage = sema.ParseFqName("kotlin.reflect")

// isArrayOfFunction is isArrayOfOrArrayDotOfFunction.
func isArrayOfFunction(c sema.CallableSymbol) bool {
	id := c.Data().Id
	if id.Package != kotlinPackage {
		return false
	}
	n := id.Name.String()
	if id.Class != 0 {
		return n == "of"
	}
	switch n {
	case "arrayOf", "emptyArray", "booleanArrayOf", "byteArrayOf", "charArrayOf", "doubleArrayOf", "floatArrayOf", "intArrayOf",
		"longArrayOf", "shortArrayOf", "ubyteArrayOf", "uintArrayOf", "ulongArrayOf", "ushortArrayOf":
		return true
	}
	return false
}

// resolvedSymbolOf is the resolved callee of a reference (incl. resolved errors).
func resolvedSymbolOf(r *hir.Reference) (hir.ResolvedSymbol, bool) {
	switch r.Kind {
	case hir.RefResolvedNamed:
		return r.ResolvedSymbol, true
	case hir.RefResolvedError:
		if r.ResolvedError != nil {
			return r.ResolvedError.Symbol, true
		}
	}
	return hir.ResolvedSymbol{}, false
}

type exprEvaluator struct{ ctx *Context }

func (v *exprEvaluator) intrinsic() bool {
	return v.ctx.Language().Supports(ts.IntrinsicConstEvaluation)
}

func (v *exprEvaluator) legacy() bool { return v.ctx.Settings.CompilerBefore(2, 5, 0) }

func (v *exprEvaluator) notEvaluated(f evalFailure, s hir.Source) evaluation {
	if (f == failControlFlowNotSupported || f == failDivisionByZero || f == failTrimMarginBlankPrefix) && v.legacy() {
		f = failNotConst
	}
	return notEvaluated(f, s)
}

func (v *exprEvaluator) expanded(t sema.TypeId) sema.TypeId {
	return fullyExpanded(v.ctx, t.LowerBoundIfFlexible())
}

func (v *exprEvaluator) typeClass(e ExprNode) sema.ClassId {
	if e.Expr.Ty == 0 {
		return 0
	}
	return v.expanded(e.Expr.Ty).ClassId()
}

func isConstType(c sema.ClassId) bool {
	ids := sema.StandardClassIDs()
	return ids.IsPrimitiveType(c) || ids.IsUnsignedType(c) || c == ids.String
}

func (v *exprEvaluator) hasAllowedCompileTimeType(e ExprNode) bool {
	if _, ok := e.Expr.Kind.(*hir.ErrorExpr); ok || e.Expr.Ty == 0 {
		return true
	}
	t := v.expanded(e.Expr.Ty)
	switch t.Kind() {
	case sema.KClass:
		return !t.Value().Nullable && isConstType(t.Value().Class)
	case sema.KIntegerLiteral, sema.KError:
		return true
	}
	return false
}

func (v *exprEvaluator) isUnsigned(e ExprNode) bool {
	return sema.StandardClassIDs().IsUnsignedType(v.typeClass(e))
}

// literal is evaluateOr<FirLiteralExpression>: (value, has value, failure).
func (v *exprEvaluator) literal(e ExprNode) (sema.ConstValue, bool, *evaluation) {
	r := v.eval(e)
	if !r.Evaluated {
		return sema.ConstValue{}, false, &r
	}
	if r.Value.Kind != valLiteral {
		f := notEvaluated(failNotConst, e.Expr.Source)
		return sema.ConstValue{}, false, &f
	}
	return r.Value.Lit, r.Value.HasLit, nil
}

// check is evaluateOr<FirElement>: only failures matter.
func (v *exprEvaluator) check(e ExprNode) (evalValue, *evaluation) {
	r := v.eval(e)
	if !r.Evaluated {
		return evalValue{}, &r
	}
	return r.Value, nil
}

func (v *exprEvaluator) eval(e ExprNode) evaluation {
	source := e.Expr.Source
	ids := sema.StandardClassIDs()
	switch k := e.Expr.Kind.(type) {
	case *hir.ErrorExpr:
		return notEvaluated(failResolutionError, source)
	case *hir.Literal:
		c, ok := resolver.LiteralConst(k.Kind, &k.Value, v.typeClass(e))
		if !ok {
			return evalUnknown
		}
		return evalLit(c)
	case *hir.QualifiedAccess:
		if k.Callee.Kind == hir.RefBoundThis {
			b := k.Callee.BoundThis
			switch {
			case b == nil || !b.HasBound:
				return notEvaluated(failResolutionError, source)
			case b.Bound.Kind == hir.ThisClass:
				if kind, ok := v.ctx.R.ClassKind(b.Bound.Class); ok && kind == sema.KindObject {
					return evalOther()
				}
			}
			return notEvaluated(failNotConst, source)
		}
		s, ok := resolvedSymbolOf(&k.Callee)
		if !ok || s.Kind != hir.SymCallable {
			return notEvaluated(failResolutionError, source)
		}
		return v.propertyAccess(e, s.Callable, k.Resolved)
	case *hir.CallableReference:
		s, ok := resolvedSymbolOf(&k.Callee)
		if !ok {
			return evalUnknown
		}
		if e.Expr.Ty != 0 && v.expanded(e.Expr.Ty).ClassId() != 0 && v.expanded(e.Expr.Ty).ClassId().Package() == kotlinReflectPackage {
			if k.Resolved != nil && k.Resolved.DispatchReceiver != 0 {
				if _, f := v.check(e.at(k.Resolved.DispatchReceiver)); f != nil {
					return *f
				}
			}
		}
		if s.Kind == hir.SymCallable {
			name := s.Callable.Name()
			if s.Callable.Kind() == sema.CallableConstructor {
				name = sema.NewName("<init>")
			}
			return evaluated(evalValue{Kind: valCallableReference, Name: name})
		}
		return evalOther()
	case *hir.ResolvedQualifierExpr:
		return evalOther()
	case *hir.When:
		return v.notEvaluated(failControlFlowNotSupported, source)
	case *hir.GetClass:
		return v.getClass(e, e.at(k.Argument))
	case *hir.CollectionLiteral:
		for _, el := range k.Elements {
			if _, f := v.check(e.at(el)); f != nil {
				return *f
			}
		}
		return evalOther()
	case *hir.Call:
		if v.typeClass(e) == ids.KClass {
			return notEvaluated(failNotKClassLiteral, source)
		}
		s, ok := resolvedSymbolOf(&k.Callee)
		if !ok {
			switch k.Callee.Kind {
			case hir.RefConeError, hir.RefError:
				return notEvaluated(failNotConst, source)
			}
			return evalUnknown
		}
		if s.Kind != hir.SymCallable {
			return notEvaluated(failNotConst, source)
		}
		args := make([]ExprNode, len(k.Arguments))
		for i, a := range k.Arguments {
			args[i] = e.at(a.Expr)
		}
		switch s.Callable.Kind() {
		case sema.CallableFunction:
			return v.namedFunction(e, s.Callable, k.Resolved, args)
		case sema.CallableConstructor:
			return v.constructorCall(e, args)
		}
		return notEvaluated(failNotConst, source)
	case *hir.IntegerLiteralOperatorCall:
		return v.eval(e.at(k.Call))
	case *hir.Comparison:
		c, has, f := v.literal(e.at(k.CompareToCall))
		switch {
		case f != nil:
			return *f
		case !has:
			return evalUnknown
		case c.Kind != sema.ConstInt:
			return notEvaluated(failNotConst, source)
		}
		var b bool
		switch k.Op {
		case hir.OpLt:
			b = c.I < 0
		case hir.OpLtEq:
			b = c.I <= 0
		case hir.OpGt:
			b = c.I > 0
		default:
			b = c.I >= 0
		}
		return evalLit(sema.ConstValue{Kind: sema.ConstBool, I: boolInt(b)})
	case *hir.Equality:
		if k.Op == hir.OpIdentity || k.Op == hir.OpNotIdentity {
			return notEvaluated(failNotConst, source)
		}
		var values [2]sema.ConstValue
		var has [2]bool
		for i, x := range [2]sema.ExprId{k.Left, k.Right} {
			n := e.at(x)
			if !v.hasAllowedCompileTimeType(n) || (!v.intrinsic() && v.isUnsigned(n)) {
				return notEvaluated(failNotConst, n.Expr.Source)
			}
			c, h, f := v.literal(n)
			if f != nil {
				return *f
			}
			values[i], has[i] = c, h
		}
		if !has[0] || !has[1] {
			return evalUnknown
		}
		eq, ok := resolver.ConstEquals(values[0], values[1])
		if !ok {
			return evalUnknown
		}
		return evalLit(sema.ConstValue{Kind: sema.ConstBool, I: boolInt(eq == (k.Op == hir.OpEq))})
	case *hir.BooleanOperator:
		l, r := e.at(k.Left), e.at(k.Right)
		for _, x := range [2]ExprNode{l, r} {
			if x.Expr.Ty != 0 {
				if c := v.expanded(x.Expr.Ty).ClassId(); c != 0 && c != ids.Boolean {
					return notEvaluated(failNotConst, x.Expr.Source)
				}
			}
		}
		a, ha, f := v.literal(l)
		if f != nil {
			return *f
		}
		b, hb, f := v.literal(r)
		if f != nil {
			return *f
		}
		switch {
		case ha && hb && a.Kind == sema.ConstBool && b.Kind == sema.ConstBool:
			if k.IsAnd {
				return evalLit(sema.ConstValue{Kind: sema.ConstBool, I: boolInt(a.I != 0 && b.I != 0)})
			}
			return evalLit(sema.ConstValue{Kind: sema.ConstBool, I: boolInt(a.I != 0 || b.I != 0)})
		case ha && a.Kind != sema.ConstBool:
			return notEvaluated(failNotConst, l.Expr.Source)
		case hb && b.Kind != sema.ConstBool:
			return notEvaluated(failNotConst, r.Expr.Source)
		}
		return evalUnknown
	case *hir.StringConcatenation:
		var sb strings.Builder
		known := true
		for _, x := range k.Arguments {
			a := e.at(x)
			if !isNullLiteral(a) && !v.hasAllowedCompileTimeType(a) {
				return notEvaluated(failNotConst, a.Expr.Source)
			}
			c, h, f := v.literal(a)
			if f != nil {
				return *f
			}
			if known {
				part, ok := "", false
				if h {
					part, ok = resolver.ConstToString(c)
				}
				if ok {
					sb.WriteString(part)
				} else {
					known = false
				}
			}
		}
		if !known {
			return evalUnknown
		}
		return evalLit(sema.ConstValue{Kind: sema.ConstString, S: sb.String()})
	case *hir.TypeOperatorCall:
		if k.Op != hir.OpAs {
			return notEvaluated(failNotConst, source)
		}
		arg := e.at(k.Argument)
		c, h, f := v.literal(arg)
		if f != nil {
			return *f
		}
		if arg.Expr.Ty != 0 && e.Expr.Ty != 0 && !isSubtypeOf(v.ctx, arg.Expr.Ty, e.Expr.Ty) {
			return notEvaluated(failNotConst, source)
		}
		return evaluated(evalValue{Kind: valLiteral, HasLit: h, Lit: c})
	case *hir.SmartCast, *hir.Stub, *hir.VarargArguments:
		return evalUnknown
	case *hir.Block:
		if len(k.Statements) == 1 {
			if s := k.Statements[0]; !s.IsDecl {
				return v.eval(e.at(s.Expr))
			}
		}
	}
	return notEvaluated(failNotConst, source)
}

func boolInt(b bool) int64 {
	if b {
		return 1
	}
	return 0
}

// getClass is visitGetClassCall.
func (v *exprEvaluator) getClass(e, argument ExprNode) evaluation {
	if _, ok := argument.Expr.Kind.(*hir.ResolvedReifiedParameterReference); ok {
		return notEvaluated(failKClassLiteralOfTypeParameterError, e.Expr.Source)
	}
	ids := sema.StandardClassIDs()
	isError := argument.Expr.Ty == 0
	var t sema.TypeId
	if !isError {
		t = v.expanded(argument.Expr.Ty)
		if t.IsError() {
			return notEvaluated(failNotConst, e.Expr.Source)
		}
		for t.ClassId() == ids.Array {
			args := t.TypeArguments()
			if len(args) == 0 {
				break
			}
			inner, ok := args[0].TypeOrNone()
			if !ok {
				break
			}
			t = v.expanded(inner)
		}
		if t.Kind() == sema.KTypeParameter {
			return notEvaluated(failKClassLiteralOfTypeParameterError, e.Expr.Source)
		}
	}
	if _, ok := argument.Expr.Kind.(*hir.ResolvedQualifierExpr); isError || ok {
		return evalOther()
	}
	return notEvaluated(failNotKClassLiteral, e.Expr.Source)
}

// propertyAccess is visitPropertyAccessExpression.
func (v *exprEvaluator) propertyAccess(e ExprNode, c sema.CallableSymbol, resolved *hir.ResolvedAccess) evaluation {
	source := e.Expr.Source
	switch c.Kind() {
	case sema.CallableEnumEntry:
		return evaluated(evalValue{Kind: valEnumEntry, Name: c.Name()})
	case sema.CallableField:
		st := resolver.CallableStatus(v.ctx.R, c)
		if !st.Has(sema.StatusStatic) || st.Modality != sema.Final {
			return notEvaluated(failNotConst, source)
		}
		if k, ok := constantOf(c); ok {
			return evalLit(resolver.ConvertConst(k, v.typeClass(e)))
		}
		return notEvaluated(failNotConst, source)
	case sema.CallableProperty, sema.CallableSyntheticProperty, sema.CallableLocalVariable:
		if f := v.validate(e, c, resolved); f != nil {
			return *f
		}
		if v.isCompileTimeBuiltinProperty(c) {
			return v.builtinProperty(e, c, resolved)
		}
		if isConstCallable(v.ctx, c) {
			if k, ok := resolver.ConstValueOf(v.ctx.R, c); ok {
				return evalLit(resolver.ConvertConst(k, v.typeClass(e)))
			}
			return v.constInitializer(c, source)
		}
	}
	return notEvaluated(failNotConst, source)
}

// constInitializer evaluates the initializer of a `const val` of the checked session without
// a value: the failure of its initializer, on the access.
func (v *exprEvaluator) constInitializer(c sema.CallableSymbol, source hir.Source) evaluation {
	o := c.Data().Origin
	if o.Kind != sema.OriginSource || o.Session != v.ctx.Session {
		return evalUnknown
	}
	p, ok := v.ctx.R.HirFile(o.File).Arena.Decl(o.Decl).Kind.(*hir.PropertyDecl)
	if !ok || p.Initializer == nil {
		return evalUnknown
	}
	phase := v.ctx.Bodies.Phase()
	if phase == nil {
		return evalUnknown
	}
	b := phase.ResolvedAwait(o.File, p.Initializer.Body)
	if b == nil {
		return evalUnknown
	}
	if v.ctx.evalVisited == nil {
		v.ctx.evalVisited = map[sema.CallableSymbol]struct{}{}
	}
	if _, busy := v.ctx.evalVisited[c]; busy {
		return notEvaluated(failNotConst, source)
	}
	v.ctx.evalVisited[c] = struct{}{}
	result := v.eval(newExprNode(Arena{A: &b.Arena, Body: p.Initializer.Body}, b.Root))
	delete(v.ctx.evalVisited, c)
	if result.Evaluated {
		return evalUnknown
	}
	return notEvaluated(result.Failure, source)
}

// validate is validate(propertySymbol, propertyAccessExpression).
func (v *exprEvaluator) validate(e ExprNode, c sema.CallableSymbol, resolved *hir.ResolvedAccess) *evaluation {
	source := e.Expr.Source
	fail := func(f evalFailure) *evaluation { r := notEvaluated(f, source); return &r }
	rt, ok := c.Data().ReturnType.Get()
	if !ok {
		return fail(failNotConst)
	}
	if k, ok := classSymbol(v.ctx, rt); ok {
		if kind, ok := v.ctx.R.ClassKind(k); ok && kind == sema.KindEnumClass {
			return fail(failEnumNotConst)
		}
	}
	if c.Kind() == sema.CallableLocalVariable {
		if v.legacy() {
			return fail(failNotConst)
		}
		return fail(failNotConstValInConstExpression)
	}
	if v.typeClass(e) == sema.StandardClassIDs().KClass {
		return fail(failNotKClassLiteral)
	}
	if v.isCompileTimeBuiltinProperty(c) {
		return nil
	}
	if isConstCallable(v.ctx, c) {
		var receivers []sema.ExprId
		if resolved != nil {
			for _, r := range [2]sema.ExprId{resolved.DispatchReceiver, resolved.ExtensionReceiver} {
				if r != 0 {
					receivers = append(receivers, r)
				}
			}
		}
		if len(receivers) == 2 {
			return fail(failNotConst)
		}
		for _, r := range receivers {
			if _, f := v.check(e.at(r)); f != nil {
				return f
			}
		}
		return nil
	}
	switch k, ok := initializerKindOf(v.ctx, c); {
	case ok && k == initLiteral && !resolver.CallableStatus(v.ctx.R, c).Has(sema.StatusIsVar):
		return fail(failNotConstValInConstExpression)
	case ok && k == initGetClass:
		return fail(failNotKClassLiteral)
	}
	return fail(failNotConst)
}

// isCompileTimeBuiltinProperty is isCompileTimeBuiltinProperty.
func (v *exprEvaluator) isCompileTimeBuiltinProperty(c sema.CallableSymbol) bool {
	ids := sema.StandardClassIDs()
	receiver := c.Data().DispatchClass
	if receiver == 0 {
		if sig := calls.SignatureOfCallable(c); sig != nil && sig.Receiver != 0 {
			receiver = v.expanded(sig.Receiver).ClassId()
		}
	}
	if receiver == 0 {
		return false
	}
	name := c.Name().String()
	if v.intrinsic() && name == "name" && isEnumOrKCallableName(c) {
		return true
	}
	switch name {
	case "length":
		return receiver == ids.String
	case "code":
		return receiver == ids.Char
	}
	return false
}

// builtinProperty is the String.length / Char.code / Enum.name / KCallable.name branch.
func (v *exprEvaluator) builtinProperty(e ExprNode, c sema.CallableSymbol, resolved *hir.ResolvedAccess) evaluation {
	source := e.Expr.Source
	var receiver sema.ExprId
	if resolved != nil {
		receiver = resolved.DispatchReceiver
		if receiver == 0 {
			receiver = resolved.ExtensionReceiver
		}
	}
	if receiver == 0 {
		return notEvaluated(failNotConst, source)
	}
	r := e.at(receiver)
	if c.Name().String() == "name" {
		val, f := v.check(r)
		switch {
		case f != nil:
			return *f
		case val.Kind == valEnumEntry || val.Kind == valCallableReference:
			return evalLit(sema.ConstValue{Kind: sema.ConstString, S: val.Name.String()})
		}
		return notEvaluated(failNotConst, source)
	}
	k, h, f := v.literal(r)
	switch {
	case f != nil:
		return *f
	case h && k.Kind == sema.ConstString && c.Name().String() == "length":
		return evalLit(sema.ConstValue{Kind: sema.ConstInt, I: int64(len(utf16.Encode([]rune(k.S))))})
	case h && k.Kind == sema.ConstChar:
		return evalLit(sema.ConstValue{Kind: sema.ConstInt, I: int64(int32(k.I))})
	}
	return evalUnknown
}

type builtinKind uint8

const (
	builtinNo builtinKind = iota
	builtinYes
	builtinIntrinsic
)

// namedFunction is visitNamedFunction.
func (v *exprEvaluator) namedFunction(e ExprNode, c sema.CallableSymbol, resolved *hir.ResolvedAccess, args []ExprNode) evaluation {
	source := e.Expr.Source
	if isArrayOfFunction(c) {
		for _, a := range args {
			if _, f := v.check(a); f != nil {
				return *f
			}
		}
		return evalOther()
	}
	var receivers []ExprNode
	if resolved != nil {
		for _, r := range [2]sema.ExprId{resolved.DispatchReceiver, resolved.ExtensionReceiver} {
			if r != 0 {
				receivers = append(receivers, e.at(r))
			}
		}
	}
	var first *ExprNode
	if len(receivers) > 0 {
		first = &receivers[0]
	}
	if v.compileTimeBuiltinCall(c, first) == builtinNo {
		return notEvaluated(failNotConst, source)
	}
	type opt struct {
		v   sema.ConstValue
		has bool
	}
	var values []opt
	for _, x := range append(receivers, args...) {
		if !v.hasAllowedCompileTimeType(x) {
			return notEvaluated(failNotConst, x.Expr.Source)
		}
		k, h, f := v.literal(x)
		if f != nil {
			return *f
		}
		values = append(values, opt{k, h})
	}
	isNull := func(o opt) bool { return o.has && o.v.Kind == sema.ConstNull }
	if (len(values) >= 1 && isNull(values[0])) || (len(values) == 2 && isNull(values[1])) {
		return notEvaluated(failNotConst, source)
	}
	name := c.Name().String()
	var result sema.ConstValue
	hasResult := false
	switch len(values) {
	case 1:
		if values[0].has {
			result, hasResult = resolver.EvaluateConstOperator(name, values[0].v, nil)
		}
	case 2:
		a, b := values[0], values[1]
		if c.Data().Id.Package == kotlinPackage && (name == "div" || name == "rem" || name == "mod" || name == "floorDiv") {
			integral := func(o opt) bool { return !(o.has && (o.v.Kind == sema.ConstFloat || o.v.Kind == sema.ConstDouble)) }
			if integral(a) && integral(b) && b.has && isZeroConst(b.v) {
				return v.notEvaluated(failDivisionByZero, source)
			}
		}
		if name == "trimMargin" && b.has && b.v.Kind == sema.ConstString && strings.TrimSpace(b.v.S) == "" {
			return v.notEvaluated(failTrimMarginBlankPrefix, source)
		}
		if a.has && b.has {
			bv := b.v
			result, hasResult = resolver.EvaluateConstOperator(name, a.v, &bv)
		}
	default:
		return notEvaluated(failNotConst, source)
	}
	if class := v.typeClass(e); class != 0 && !isConstType(class) {
		return notEvaluated(failNotConst, source)
	}
	if !hasResult {
		return evalUnknown
	}
	return evalLit(resolver.ConvertConst(result, v.typeClass(e)))
}

var intrinsicNames = map[string]struct{}{}

func init() {
	for _, n := range strings.Fields("plus minus times div rem mod floorDiv compareTo equals toString and or xor inv shl shr ushr not " +
		"unaryPlus unaryMinus inc dec toByte toShort toInt toLong toFloat toDouble toChar toUByte toUShort toUInt " +
		"toULong code get trim trimStart trimEnd trimIndent trimMargin uppercase lowercase") {
		intrinsicNames[n] = struct{}{}
	}
}

var intrinsicPackages = []sema.FqName{sema.ParseFqName("kotlin"), sema.ParseFqName("kotlin.text"), sema.ParseFqName("kotlin.experimental")}

// compileTimeBuiltinCall is isCompileTimeBuiltinCall.
func (v *exprEvaluator) compileTimeBuiltinCall(c sema.CallableSymbol, dispatchReceiver *ExprNode) builtinKind {
	id := c.Data().Id
	if !id.Package.StartsWith(kotlinPackage) {
		return builtinNo
	}
	name := id.Name.String()
	ids := sema.StandardClassIDs()
	if v.intrinsic() {
		ownerOk := false
		if id.Class != 0 {
			ownerOk = isConstType(id.Class)
		} else {
			for _, p := range intrinsicPackages {
				ownerOk = ownerOk || id.Package == p
			}
		}
		if _, ok := intrinsicNames[name]; ownerOk && ok {
			return builtinIntrinsic
		}
		return builtinNo
	}
	if id.Package != kotlinPackage {
		return builtinNo
	}
	var receiver sema.ClassId
	if dispatchReceiver != nil {
		receiver = v.typeClass(*dispatchReceiver)
	}
	if receiver != 0 && ids.IsUnsignedType(receiver) {
		return builtinNo
	}
	switch name {
	case "plus", "minus", "times", "div", "rem", "unaryPlus", "unaryMinus", "not", "inv", "and", "or", "xor", "shl", "shr", "ushr", "compareTo",
		"floorDiv", "mod", "code",
		"toString", "toDouble", "toFloat", "toLong", "toInt", "toShort", "toByte", "toChar":
		return builtinYes
	case "get":
		if receiver == ids.String {
			return builtinYes
		}
	}
	return builtinNo
}

// constructorCall is visitConstructorCall.
func (v *exprEvaluator) constructorCall(e ExprNode, args []ExprNode) evaluation {
	if e.Expr.Ty == 0 {
		return evalUnknown
	}
	class := v.expanded(e.Expr.Ty).ClassId()
	if class == 0 {
		return evalUnknown
	}
	if k, ok := v.ctx.classLike(class); ok {
		if kind, ok := v.ctx.R.ClassKind(k); ok && kind == sema.KindAnnotationClass {
			for _, a := range args {
				if _, f := v.check(a); f != nil {
					return *f
				}
			}
			return evalOther()
		}
	}
	if sema.StandardClassIDs().IsUnsignedType(class) {
		if len(args) > 0 {
			if _, _, f := v.literal(args[0]); f != nil {
				return *f
			}
		}
		return evalUnknown
	}
	return notEvaluated(failNotConst, e.Expr.Source)
}

func isZeroConst(v sema.ConstValue) bool {
	switch v.Kind {
	case sema.ConstByte, sema.ConstShort, sema.ConstInt, sema.ConstLong, sema.ConstChar, sema.ConstUByte, sema.ConstUShort, sema.ConstUInt, sema.ConstULong:
		return v.I == 0
	}
	return false
}

func unwrapOriginals(c sema.CallableSymbol) sema.CallableSymbol {
	for c.Data().Original != 0 {
		c = c.Data().Original
	}
	return c
}

// isEnumOrKCallableName is callableId.isEnumName || callableId.isKCallableName.
func isEnumOrKCallableName(c sema.CallableSymbol) bool {
	id := unwrapOriginals(c).Data().Id
	if id.Class == 0 {
		return false
	}
	return id.Class == sema.StandardClassIDs().Enum || (id.Class.Package() == kotlinReflectPackage && id.Class.ShortName().String() == "KCallable")
}

// constantOf is CallableData.Constant of a symbol or the symbol it was copied from.
func constantOf(c sema.CallableSymbol) (sema.ConstValue, bool) {
	for c != 0 {
		if v, ok := c.Data().Constant.Get(); ok && v != nil {
			return *v, true
		}
		c = c.Data().Original
	}
	return sema.ConstValue{}, false
}

func isConstCallable(ctx *Context, c sema.CallableSymbol) bool {
	return resolver.CallableStatus(ctx.R, c).Has(sema.StatusConst)
}

type initializerKind uint8

const (
	initLiteral initializerKind = iota
	initGetClass
	initOther
)

// initializerKindOf is the kind of propertySymbol.resolvedInitializer of a source property.
func initializerKindOf(ctx *Context, c sema.CallableSymbol) (initializerKind, bool) {
	c = unwrapOriginals(c)
	kind := func(k hir.ExprKind) initializerKind {
		switch k.(type) {
		case *hir.Literal:
			return initLiteral
		case *hir.GetClass:
			return initGetClass
		}
		return initOther
	}
	phase := ctx.Bodies.Phase()
	o := c.Data().Origin
	switch o.Kind {
	case sema.OriginSource:
		file := ctx.R.HirFile(o.File)
		p, ok := file.Arena.Decl(o.Decl).Kind.(*hir.PropertyDecl)
		if !ok || p.Initializer == nil {
			return 0, false
		}
		if phase != nil {
			if b := phase.ResolvedAwait(o.File, p.Initializer.Body); b != nil {
				return kind(b.Arena.Expr(b.Root).Kind), true
			}
		}
		return kind(file.Body(p.Initializer.Body).Expr(p.Initializer.Root).Kind), true
	case sema.OriginLocal:
		if phase == nil {
			return 0, false
		}
		b := phase.ResolvedAwait(o.File, o.Body)
		if b == nil {
			return 0, false
		}
		p, ok := b.Arena.Decl(o.Decl).Kind.(*hir.PropertyDecl)
		if !ok || p.Initializer == nil {
			return 0, false
		}
		return kind(b.Arena.Expr(p.Initializer.Root).Kind), true
	}
	return 0, false
}

// unwrapErrorExpression is the node an annotation argument stands for.
func unwrapErrorExpression(e ExprNode) ExprNode {
	if k, ok := e.Expr.Kind.(*hir.ErrorExpr); ok && k.Expression != 0 {
		return e.at(k.Expression)
	}
	return e
}
