package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/{property_field_type,object_constructor}
// and expression/{expression_expected,initialization_before_declaration,conversion,named_vararg}
// (kotlinc 2.4.21 checkers of the same names).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// propertyFieldTypeChecker is FirPropertyFieldTypeChecker.
func propertyFieldTypeChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || p.BackingField == 0 {
		return
	}
	field := d.Arena.Decl(p.BackingField)
	bf, ok := field.Kind.(*hir.BackingFieldDecl)
	if !ok || bf.IsDefault {
		return
	}
	if p.Initializer != nil {
		if root, ok := codeRoot(ctx, d.Arena, *p.Initializer); ok {
			r.Report(root.Expr.Source, "PROPERTY_INITIALIZER_WITH_EXPLICIT_FIELD_DECLARATION")
		}
	}
	if p.IsVar {
		r.Report(d.Decl.Source, "VAR_PROPERTY_WITH_EXPLICIT_BACKING_FIELD")
	}
	fieldType := d.Arena.TypeRef(bf.TypeRef).Ty
	if fieldType == 0 {
		if s := ctx.SymbolOf(d.Arena, p.BackingField); s.Kind == resolver.DeclCallable {
			fieldType, _ = s.Callable.Data().ReturnType.Get()
		}
	}
	if field.Modifiers.Has(hir.ModLateinit) && fieldType != 0 && ctx.Types().CanBeNull(fieldType, false) {
		r.Report(field.Source, "LATEINIT_NULLABLE_BACKING_FIELD")
	}
	if p.Delegate != nil {
		r.Report(field.Source, "BACKING_FIELD_FOR_DELEGATED_PROPERTY")
	} else if p.Getter != 0 {
		g := d.Arena.Decl(p.Getter)
		if g.Source.IsReal() && !g.Source.Src.IsNone() {
			r.Report(g.Source, "PROPERTY_WITH_EXPLICIT_FIELD_AND_ACCESSORS")
		}
	}
	c, ok := d.Callable()
	if !ok || fieldType == 0 {
		return
	}
	propertyType, ok := c.Data().ReturnType.Get()
	if !ok || fieldType.IsError() {
		return
	}
	if propertyType.IsError() {
		r.Report(d.Decl.Source, "INCONSISTENT_BACKING_FIELD_TYPE")
		return
	}
	if coneTypesEqual(fieldType, propertyType) {
		r.Report(field.Source, "REDUNDANT_EXPLICIT_BACKING_FIELD")
	} else if !ts.IsSubtypeOf(ts.NewTypeCheckerState(ctx.Types(), false, false, false, ts.NoHooks{}), fieldType, propertyType) {
		r.Report(d.Decl.Source, "INCONSISTENT_BACKING_FIELD_TYPE")
	}
}

// objectConstructorChecker is FirObjectConstructorChecker (SELF_CALL_IN_NESTED_OBJECT_CONSTRUCTOR).
func objectConstructorChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok || k.IsAnonymousObject || k.ClassKind != sema.KindObject {
		return
	}
	object, ok := d.Class()
	if !ok {
		return
	}
	outer, ok := object.ClassId().Outer()
	if !ok {
		return
	}
	var superClass sema.ClassId
	if sts, ok := object.Data().Supertypes.Get(); ok {
		for _, t := range sts {
			x := fullyExpanded(ctx, t)
			if x.Kind() != sema.KClass {
				continue
			}
			if c, ok := ctx.classLike(x.ClassId()); ok {
				if kind, ok := ctx.R.ClassKind(c); !ok || kind != sema.KindInterface {
					superClass = x.ClassId()
					break
				}
			}
		}
	}
	if superClass != outer {
		return
	}
	for _, id := range k.Declarations {
		c, ok := d.Arena.Decl(id).Kind.(*hir.ConstructorDecl)
		if !ok || !c.IsPrimary {
			continue
		}
		if c.DelegatedCall != nil {
			if call, ok := codeRoot(ctx, d.Arena, *c.DelegatedCall); ok {
				visitSelfCalls(object, call, call.Expr.Source, r)
			}
		}
		return
	}
}

func visitSelfCalls(object sema.ClassSymbol, e ExprNode, parent sema.Source, r *Reporter) {
	source := e.Expr.Source
	if source.Src.IsNone() {
		source = parent
	}
	switch k := e.Expr.Kind.(type) {
	case *hir.AnonymousObjectExpr, *hir.GetClass, *hir.CallableReference:
		return
	case *hir.QualifiedAccess:
		if k.Callee.Kind == hir.RefBoundThis && k.Callee.BoundThis != nil {
			if b := k.Callee.BoundThis; b.HasBound && b.Bound.Kind == hir.ThisClass && b.Bound.Class == object {
				r.Report(source, "SELF_CALL_IN_NESTED_OBJECT_CONSTRUCTOR_ERROR")
			}
		}
	case *hir.ResolvedQualifierExpr:
		if k.Q.Symbol == object || k.Q.AccessedObject == object {
			r.Report(source, "SELF_CALL_IN_NESTED_OBJECT_CONSTRUCTOR_ERROR")
		}
	}
	forEachChild(e.Expr.Kind, func(c sema.ExprId) { visitSelfCalls(object, e.at(c), source, r) })
	if f, ok := e.Expr.Kind.(*hir.AnonymousFunctionExpr); ok {
		if fd, ok := e.Arena.Decl(f.Decl).Kind.(*hir.AnonymousFunctionDecl); ok && fd.Body != nil {
			visitSelfCalls(object, e.at(fd.Body.Root), source, r)
		}
	}
}

// expressionExpectedChecker is FirExpressionExpectedChecker.
func expressionExpectedChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.ErrorExpr)
	if !ok || k.Diagnostic.Kind != hir.DiagExpressionExpected {
		return
	}
	source := e.Expr.Source
	if source.Src.IsNone() || source.IsDesugared(sema.DDesugaredForLoop) || ctx.Tree == nil {
		return
	}
	factory := "EXPRESSION_EXPECTED"
	switch ctx.Tree.Kind(syntax.NodeID(source.Src)) {
	case syntax.BINARY_EXPRESSION:
		factory = "ASSIGNMENT_IN_EXPRESSION_CONTEXT"
	case syntax.FUN:
		factory = "ANONYMOUS_FUNCTION_WITH_NAME"
	case syntax.WHEN_CONDITION_IN_RANGE, syntax.WHEN_CONDITION_IS_PATTERN, syntax.WHEN_CONDITION_EXPRESSION:
		factory = "EXPECTED_CONDITION"
	}
	r.Report(source, factory)
}

// forLoopStatementAssignmentChecker is FirForLoopStatementAssignmentChecker.
func forLoopStatementAssignmentChecker(ctx *Context, e *ExprNode, r *Reporter) {
	c := ctx.containingExprs
	if len(c) < 2 {
		return
	}
	parent := c[len(c)-2]
	if !e.Arena.Expr(parent).Source.IsDesugared(sema.DDesugaredForLoop) {
		return
	}
	usedAsStatement := false
	if len(c) >= 3 {
		switch k := e.Arena.Expr(c[len(c)-3]).Kind.(type) {
		case *hir.Block:
			for _, s := range k.Statements {
				usedAsStatement = usedAsStatement || (!s.IsDecl && s.Expr == parent)
			}
		case *hir.ErrorExpr:
			usedAsStatement = true
		}
	}
	if !usedAsStatement {
		r.Report(e.Expr.Source, "EXPRESSION_EXPECTED")
	}
}

// initializationBeforeDeclarationChecker is FirInitializationBeforeDeclarationChecker.
func initializationBeforeDeclarationChecker(ctx *Context, e *ExprNode, r *Reporter) {
	a, ok := e.Expr.Kind.(*hir.Assignment)
	if !ok {
		return
	}
	lvalue := e.at(a.LValue)
	property := resolvedCallableOfRef(lvalueReference(lvalue))
	if property == 0 || property.Kind() != sema.CallableProperty {
		return
	}
	o := property.Data().Origin
	var propertyBody sema.BodyId
	switch {
	case o.Kind == sema.OriginSource && o.File == ctx.File.Id:
	case o.Kind == sema.OriginLocal && o.File == ctx.File.Id:
		propertyBody = o.Body
	default:
		return
	}
	propertyDecl := o.Decl
	stack := ctx.ContainingDeclarations
	for i := len(stack) - 1; i >= 0; i-- {
		containing := stack[i]
		switch k := containing.Decl.Kind.(type) {
		case *hir.ClassDecl:
			if i+1 < len(stack) {
				member := stack[i+1]
				sameArena := containing.Arena.Body == propertyBody
				position := func(d sema.DeclId) int {
					for j, m := range k.Declarations {
						if m == d {
							return j
						}
					}
					return -1
				}
				p, m := position(propertyDecl), position(member.Id)
				if sameArena && p >= 0 && m >= 0 && p > m {
					factory := "INITIALIZATION_BEFORE_DECLARATION"
					if k.IsAnonymousObject && !supports(ctx, FeatureForbidInitializationBeforeDeclarationInAnonymous) {
						factory = "INITIALIZATION_BEFORE_DECLARATION_WARNING"
					}
					r.Report(lvalue.Expr.Source, factory, resolver.RenderCallableSymbol(ctx.R, ctx.Session, property))
				}
			}
			if !k.IsAnonymousObject {
				return
			}
		case *hir.ConstructorDecl, *hir.FunctionDecl, *hir.AccessorDecl, *hir.AnonymousFunctionDecl, *hir.EnumEntryDecl:
			return
		}
	}
}

// hasIntegerLiteralTypeAmbiguity is has_integer_literal_type_ambiguity of type_compat.rs.
func hasIntegerLiteralTypeAmbiguity(e ExprNode) bool {
	cur := e
	for {
		switch k := cur.Expr.Kind.(type) {
		case *hir.Literal:
			switch k.Kind {
			case hir.LitInt, hir.LitUnsignedInt, hir.LitIntegerLiteral, hir.LitUnsignedIntegerLiteral:
				return true
			}
			return false
		case *hir.IntegerLiteralOperatorCall:
			call, ok := cur.Arena.Expr(k.Call).Kind.(*hir.Call)
			if !ok {
				return false
			}
			receiver := call.ExplicitReceiver
			if call.Resolved != nil && call.Resolved.DispatchReceiver != 0 {
				receiver = call.Resolved.DispatchReceiver
			}
			if receiver == 0 {
				return false
			}
			cur = cur.at(receiver)
		default:
			return false
		}
	}
}

// redundantCallOfConversionMethodChecker is FirRedundantCallOfConversionMethodChecker.
func redundantCallOfConversionMethodChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok || k.Resolved == nil || k.Resolved.ExtensionReceiver != 0 {
		return
	}
	var name string
	switch k.Callee.Kind {
	case hir.RefResolvedNamed:
		name = k.Callee.Name.String()
	case hir.RefResolvedError:
		if k.Callee.ResolvedError == nil {
			return
		}
		name = k.Callee.ResolvedError.Name.String()
	default:
		return
	}
	ids := sema.StandardClassIDs()
	targets := map[string]sema.ClassId{
		"toString": ids.String, "toDouble": ids.Double, "toFloat": ids.Float, "toLong": ids.Long, "toInt": ids.Int, "toChar": ids.Char,
		"toShort": ids.Short, "toByte": ids.Byte, "toULong": ids.ULong, "toUInt": ids.UInt, "toUShort": ids.UShort, "toUByte": ids.UByte,
	}
	target, ok := targets[name]
	if !ok || k.Resolved.DispatchReceiver == 0 {
		return
	}
	receiver := e.at(k.Resolved.DispatchReceiver)
	if hasIntegerLiteralTypeAmbiguity(receiver) {
		return
	}
	t := receiver.Expr.Ty
	if t == 0 {
		return
	}
	var this sema.ClassId
	if _, isLiteral := receiver.Expr.Kind.(*hir.Literal); isLiteral {
		if t.Kind() == sema.KClass {
			this = t.ClassId()
		}
	} else if t.Kind() != sema.KFlexible && !t.IsMarkedNullable() {
		abbreviated := t
		if a := t.Attrs(); a != nil && a.Abbreviation != 0 {
			abbreviated = a.Abbreviation
		}
		annotated := false
		if abbreviated.Kind() == sema.KClass {
			if s, ok := ctx.classLike(abbreviated.ClassId()); ok {
				as, _ := s.Data().Annotations.Get()
				for _, a := range as {
					annotated = annotated || a.ClassId == sema.ParseClassId("kotlinx/cinterop/UnsafeNumber")
				}
			}
		}
		if !annotated {
			if x := fullyExpanded(ctx, t); x.Kind() == sema.KClass {
				this = x.ClassId()
			}
		}
	}
	if this != 0 && this == target {
		r.Report(e.Expr.Source, "REDUNDANT_CALL_OF_CONVERSION_METHOD")
	}
}

// namedVarargChecker is FirNamedVarargChecker.
func namedVarargChecker(ctx *Context, e *ExprNode, r *Reporter) {
	var arguments []hir.Argument
	var callee *hir.Reference
	var resolved *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.Call:
		arguments, callee, resolved = k.Arguments, &k.Callee, k.Resolved
	case *hir.DelegatedConstructorCall:
		arguments, callee, resolved = k.Arguments, &k.Callee, k.Resolved
	default:
		return
	}
	if resolved == nil || !resolved.HasArgumentMapping {
		return
	}
	function := resolvedCallable(*e)
	if function == 0 {
		return
	}
	sig := SignatureOfCallable(function)
	if sig == nil {
		return
	}
	isErrorReference := callee.Kind == hir.RefResolvedError
	for _, a := range arguments {
		var isFakeSpread bool
		switch a.Kind {
		case hir.ArgNamed:
			isFakeSpread = true
		case hir.ArgNamedSpread:
		default:
			continue
		}
		parameter, ok := mappedParameter(e, resolved.ArgumentMapping, a.Expr)
		if !ok || int(parameter) >= len(sig.ValueParameters) || sig.ValueParameters[parameter].VarargElement == 0 {
			continue
		}
		if !isFakeSpread {
			if !isErrorReference {
				r.Report(a.Source, "REDUNDANT_SPREAD_OPERATOR_IN_NAMED_FORM_IN_FUNCTION")
			}
			continue
		}
		expression := e.at(a.Expr)
		t := expression.Expr.Ty
		if t == 0 {
			continue
		}
		t = fullyExpanded(ctx, t).LowerBoundIfFlexible()
		if _, isCollection := expression.Expr.Kind.(*hir.CollectionLiteral); t.IsError() || isCollection || isAnyArrayType(t) {
			continue
		}
		r.ReportDeprecation(expression.Expr.Source, "ASSIGNING_SINGLE_ELEMENT_TO_VARARG_IN_NAMED_FORM_FUNCTION", ctx.Language(), renderType(sig.ValueParameters[parameter].Type))
	}
}

func mappedParameter(e *ExprNode, mapping []hir.MappedArgument, argument sema.ExprId) (uint32, bool) {
	for _, m := range mapping {
		if m.Expr == argument {
			return m.Parameter, true
		}
		if v, ok := e.Arena.Expr(m.Expr).Kind.(*hir.VarargArguments); ok {
			for _, x := range v.Arguments {
				if x == argument {
					return m.Parameter, true
				}
			}
		}
	}
	return 0, false
}

func isAnyArrayType(t sema.TypeId) bool {
	if t.Kind() != sema.KClass {
		return false
	}
	ids := sema.StandardClassIDs()
	c := t.ClassId()
	if c == ids.Array {
		return true
	}
	for _, a := range ids.PrimitiveArrayTypeByElementType {
		if a == c {
			return true
		}
	}
	for _, a := range ids.UnsignedArrayTypeByElementType {
		if a == c {
			return true
		}
	}
	return false
}

// coneTypesEqual is ConeKotlinType.equals for class types: the class, the nullability and the type
// arguments, not the attributes (`(Int) -> Unit` equals `Int.() -> Unit` and
// `context(Int) () -> Unit`).
func coneTypesEqual(a, b sema.TypeId) bool {
	if a == b {
		return true
	}
	if a.Kind() != sema.KClass || b.Kind() != sema.KClass {
		return false
	}
	if a.ClassId() != b.ClassId() || a.IsMarkedNullable() != b.IsMarkedNullable() {
		return false
	}
	x, y := a.TypeArguments(), b.TypeArguments()
	if len(x) != len(y) {
		return false
	}
	for i := range x {
		if x[i].Kind != y[i].Kind || !coneTypesEqual(x[i].Type, y[i].Type) {
			return false
		}
	}
	return true
}
