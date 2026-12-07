package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/reassignment.rs:
// FirReassignmentAndInvisibleSetterChecker (kotlinc 2.4.21).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// reassignmentAndInvisibleSetterChecker is FirReassignmentAndInvisibleSetterChecker.
func reassignmentAndInvisibleSetterChecker(ctx *Context, e *ExprNode, r *Reporter) {
	a, ok := e.Expr.Kind.(*hir.Assignment)
	if !ok {
		return
	}
	lvalue := e.at(a.LValue)
	access, hasAccess := unwrapLValue(lvalue)
	reference := lvalueReference(lvalue)
	checkInvisibleSetter(ctx, lvalue, access, hasAccess, reference, r)
	checkValReassignmentViaBackingField(ctx, lvalue, reference, r)
	checkValReassignmentOnValueParameterOrEnumEntry(lvalue, reference, r)
	checkVariableExpected(ctx, lvalue, access, hasAccess, reference, r)
	checkValReassignment(ctx, lvalue, access, hasAccess, reference, r)
}

func unwrapLValue(lvalue ExprNode) (ExprNode, bool) {
	inner := lvalue
	if d, ok := lvalue.Expr.Kind.(*hir.DesugaredAssignmentValueReference); ok {
		inner = lvalue.at(d.Expression)
	}
	switch inner.Expr.Kind.(type) {
	case *hir.QualifiedAccess, *hir.Call, *hir.ComponentCall, *hir.CallableReference:
		return inner, true
	}
	return ExprNode{}, false
}

func lvalueReference(lvalue ExprNode) *hir.Reference {
	switch k := lvalue.Expr.Kind.(type) {
	case *hir.SmartCast:
		return lvalueReference(lvalue.at(k.Original))
	case *hir.DesugaredAssignmentValueReference:
		return lvalueReference(lvalue.at(k.Expression))
	case *hir.QualifiedAccess:
		return &k.Callee
	case *hir.Call:
		return &k.Callee
	case *hir.ComponentCall:
		return &k.Callee
	case *hir.CallableReference:
		return &k.Callee
	case *hir.DelegatedConstructorCall:
		return &k.Callee
	}
	return nil
}

func resolvedCallableOfRef(ref *hir.Reference) sema.CallableSymbol {
	if ref == nil {
		return 0
	}
	var s sema.CallableSymbol
	switch ref.Kind {
	case hir.RefResolvedNamed:
		if ref.ResolvedSymbol.Kind != hir.SymCallable {
			return 0
		}
		s = ref.ResolvedSymbol.Callable
	case hir.RefResolvedError:
		if ref.ResolvedError == nil || ref.ResolvedError.Symbol.Kind != hir.SymCallable || ref.ResolvedError.Symbol.Callable == 0 {
			return 0
		}
		s = ref.ResolvedError.Symbol.Callable
	default:
		return 0
	}
	return body.UnwrapReceiverOnlySubstitutionOverride(s)
}

type variableKind uint8

const (
	varNone variableKind = iota
	varProperty
	varLocalProperty
	varSyntheticProperty
	varField
	varBackingField
	varDelegateField
	varValueParameter
	varEnumEntry
)

// declarationOf is the declaration of a callable of this file, with its arena.
func declarationOf(ctx *Context, c sema.CallableSymbol) (Arena, *hir.Decl, bool) {
	o := c.Data().Origin
	switch o.Kind {
	case sema.OriginSource:
		if o.File == ctx.File.Id {
			return Arena{A: &ctx.File.Arena}, ctx.File.Arena.Decl(o.Decl), true
		}
	case sema.OriginLocal:
		if o.File == ctx.File.Id {
			if b, _, ok := ctx.Bodies.Resolved(o.Body); ok {
				return Arena{A: b, Body: o.Body}, b.Decl(o.Decl), true
			}
		}
	}
	return Arena{}, nil, false
}

func variableKindOf(ctx *Context, c sema.CallableSymbol) variableKind {
	switch c.Kind() {
	case sema.CallableProperty:
		return varProperty
	case sema.CallableLocalVariable:
		return varLocalProperty
	case sema.CallableSyntheticProperty:
		return varSyntheticProperty
	case sema.CallableValueParameter:
		return varValueParameter
	case sema.CallableEnumEntry:
		return varEnumEntry
	case sema.CallableField:
		o := c.Data().Origin
		switch o.Kind {
		case sema.OriginSource:
			if _, ok := ctx.R.HirFile(o.File).Arena.Decl(o.Decl).Kind.(*hir.BackingFieldDecl); ok {
				return varBackingField
			}
			return varDelegateField
		case sema.OriginLocal:
			if _, d, ok := declarationOf(ctx, c); ok {
				if _, ok := d.Kind.(*hir.BackingFieldDecl); ok {
					return varBackingField
				}
			}
			return varDelegateField
		}
		return varField
	}
	return varNone
}

func variableStatus(ctx *Context, c sema.CallableSymbol) (sema.Status, bool) {
	if s, ok := c.Data().Status.Get(); ok {
		return s, true
	}
	if c.Data().Origin.Kind == sema.OriginSource {
		return resolver.CallableStatus(ctx.R, c), true
	}
	return sema.Status{}, false
}

func isVarSymbol(ctx *Context, c sema.CallableSymbol) bool {
	if c.Kind() == sema.CallableSyntheticProperty {
		a, ok := c.Data().Accessors.Get()
		return ok && a.Setter != 0
	}
	s, ok := variableStatus(ctx, c)
	return ok && s.Has(sema.StatusIsVar)
}

func checkInvisibleSetter(ctx *Context, lvalue, access ExprNode, hasAccess bool, ref *hir.Reference, r *Reporter) {
	// A reference with a visibility error is skipped: the resolution did not mark it.
	property := resolvedCallableOfRef(ref)
	if property == 0 || (property.Kind() != sema.CallableProperty && property.Kind() != sema.CallableSyntheticProperty) || !hasAccess {
		return
	}
	var resolved *hir.ResolvedAccess
	switch k := access.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		resolved = k.Resolved
	case *hir.Call:
		resolved = k.Resolved
	}
	if resolved == nil || access.Arena.IsFile() {
		return
	}
	invisible := false
	for _, d := range resolved.NonFatalDiagnostics {
		if c := ctx.Bodies.Cone(access.Arena.Body, d); c != nil && c.Kind == body.ConeInvisibleSetter {
			invisible = true
			break
		}
	}
	if !invisible {
		return
	}
	visibility := "private"
	if accessors, ok := memberscope.UnwrapFakeOverrides(property).Data().Accessors.Get(); ok && accessors.Setter != 0 {
		v := resolver.CallableVisibility(ctx.R, accessors.Setter)
		if v == sema.UnknownVisibility || v == sema.LocalVisibility {
			return
		}
		visibility = resolver.RenderVisibility(v)
	}
	owner := "file"
	if id := property.Data().Id.Class; id != 0 {
		owner = "'" + id.Package().Concat(id.Relative()).String() + "'"
	}
	r.Report(lvalue.Expr.Source, "INVISIBLE_SETTER", property.Name().String(), visibility, owner)
}

func checkValReassignmentViaBackingField(ctx *Context, lvalue ExprNode, ref *hir.Reference, r *Reporter) {
	if ref == nil || ref.Kind != hir.RefResolvedNamed || ref.ResolvedSymbol.Kind != hir.SymCallable {
		return
	}
	field := ref.ResolvedSymbol.Callable
	if variableKindOf(ctx, field) != varBackingField {
		return
	}
	stack := ctx.ContainingDeclarations
	getterAt := -1
	for i := len(stack) - 1; i >= 0; i-- {
		if a, ok := stack[i].Decl.Kind.(*hir.AccessorDecl); ok && a.IsGetter {
			getterAt = i
			break
		}
	}
	if getterAt < 1 {
		return
	}
	property := stack[getterAt-1]
	p, ok := property.Decl.Kind.(*hir.PropertyDecl)
	if !ok || p.IsVar || property.Symbol.Kind != resolver.DeclCallable {
		return
	}
	ps := property.Symbol.Callable
	if a, ok := ps.Data().Accessors.Get(); !ok || a.BackingField != field {
		return
	}
	source := ref.Source
	if source.Src.IsNone() {
		source = lvalue.Expr.Source
	}
	r.Report(source, "VAL_REASSIGNMENT_VIA_BACKING_FIELD_ERROR", ps.Name().String())
}

func checkValReassignmentOnValueParameterOrEnumEntry(lvalue ExprNode, ref *hir.Reference, r *Reporter) {
	v := resolvedCallableOfRef(ref)
	if v != 0 && (v.Kind() == sema.CallableValueParameter || v.Kind() == sema.CallableEnumEntry) {
		r.Report(lvalue.Expr.Source, "VAL_REASSIGNMENT", v.Name().String())
	}
}

func checkVariableExpected(ctx *Context, lvalue, access ExprNode, hasAccess bool, ref *hir.Reference, r *Reporter) {
	isPropertyAccess := false
	if hasAccess {
		if q, ok := access.Expr.Kind.(*hir.QualifiedAccess); ok {
			switch q.Callee.Kind {
			case hir.RefThis, hir.RefBoundThis, hir.RefImplicitThis, hir.RefSuper:
			default:
				isPropertyAccess = true
			}
		}
	}
	if isPropertyAccess {
		isVariable := false
		if c := resolvedCallableOfRef(ref); c != 0 {
			switch c.Kind() {
			case sema.CallableFunction, sema.CallablePropertyAccessor, sema.CallableConstructor, sema.CallableAnonymousFunction:
			default:
				isVariable = true
			}
		}
		if isVariable || isConflictingError(ctx, access, ref) {
			return
		}
	}
	r.Report(lvalue.Expr.Source, "VARIABLE_EXPECTED")
}

// isConflictingError is FirReference.isConflictingError: an error reference whose diagnostic
// already tells that a variable is expected, is an unresolved name, or has a property candidate.
func isConflictingError(ctx *Context, access ExprNode, ref *hir.Reference) bool {
	if ref == nil {
		return false
	}
	var id hir.ConeDiagnosticId
	switch ref.Kind {
	case hir.RefConeError:
		id = ref.ConeDiagnostic
	case hir.RefWithCandidate:
		id = ref.ConeDiagnostic
	case hir.RefResolvedError:
		if ref.ResolvedError == nil {
			return false
		}
		id = ref.ResolvedError.Diagnostic
	default:
		return false
	}
	if id == 0 {
		return false
	}
	cd := ctx.Bodies.Cone(access.Arena.Body, id)
	if cd == nil {
		return false
	}
	switch cd.Kind {
	case body.ConeSimple:
		return cd.Simple == body.DkVariableExpected
	case body.ConeUnresolvedNameKind:
		return true
	case body.ConeCall:
		return cd.Call != nil && (cd.Call.IsUnresolvedName || cd.Call.HasPropertyCandidate)
	}
	return false
}

func checkValReassignment(ctx *Context, lvalue, access ExprNode, hasAccess bool, ref *hir.Reference, r *Reporter) {
	v := resolvedCallableOfRef(ref)
	if v == 0 {
		return
	}
	kind := variableKindOf(ctx, v)
	if kind == varNone {
		return
	}
	status, ok := variableStatus(ctx, v)
	if !ok || isVarSymbol(ctx, v) || status.Has(sema.StatusLateinit) {
		return
	}
	switch kind {
	case varProperty, varLocalProperty:
		if (kind == varLocalProperty || isInFileGraph(ctx, v)) && requiresInitialization(ctx, v, false) {
			return
		}
		if requiresInitialization(ctx, v, true) && isInOwnersInitializer(ctx, access, hasAccess, v) {
			return
		}
	case varSyntheticProperty, varField:
	default:
		return
	}
	r.Report(lvalue.Expr.Source, "VAL_REASSIGNMENT", v.Name().String())
}

func requiresInitialization(ctx *Context, property sema.CallableSymbol, forInitialization bool) bool {
	if property.Kind() == sema.CallableSyntheticProperty {
		return false
	}
	a, decl, ok := declarationOf(ctx, property)
	if !ok {
		return false
	}
	p, ok := decl.Kind.(*hir.PropertyDecl)
	if !ok {
		return false
	}
	status, ok := variableStatus(ctx, property)
	if !ok {
		return false
	}
	hasField := propertyHasBackingField(ctx, a, p, property, status)
	if forInitialization {
		return p.Delegate != nil || hasField
	}
	explicitFieldInitializer := false
	if p.BackingField != 0 {
		if bf, ok := a.Decl(p.BackingField).Kind.(*hir.BackingFieldDecl); ok && bf.Initializer != nil {
			explicitFieldInitializer = true
		}
	}
	return hasField && p.Initializer == nil && !explicitFieldInitializer && !p.IsCatchParameter
}

func evaluatedInPlace(c Containing) bool {
	switch k := c.Decl.Kind.(type) {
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

func isInFileGraph(ctx *Context, property sema.CallableSymbol) bool {
	o := property.Data().Origin
	if property.Data().DispatchClass != 0 || o.Kind != sema.OriginSource || o.File != ctx.File.Id {
		return false
	}
	stack := ctx.ContainingDeclarations
	if len(stack) == 0 {
		return true
	}
	if _, ok := stack[0].Decl.Kind.(*hir.PropertyDecl); !ok {
		return false
	}
	for i := 0; i+1 < len(stack); i++ {
		if !isSubGraphOf(stack[i], stack[i+1]) {
			return false
		}
	}
	return true
}

func isSubGraphOf(outer, inner Containing) bool {
	switch k := inner.Decl.Kind.(type) {
	case *hir.AnonymousFunctionDecl, *hir.FunctionDecl, *hir.ClassDecl:
		return true
	case *hir.ConstructorDecl, *hir.AnonymousInitializerDecl:
		_, ok := outer.Decl.Kind.(*hir.ClassDecl)
		return ok
	case *hir.PropertyDecl:
		return k.Initializer != nil || k.Delegate != nil
	case *hir.ValueParameterDecl:
		return k.DefaultValue != nil
	}
	return false
}

func isInOwnersInitializer(ctx *Context, access ExprNode, hasAccess bool, property sema.CallableSymbol) bool {
	if !hasAccess {
		return false
	}
	q, ok := access.Expr.Kind.(*hir.QualifiedAccess)
	if !ok || q.Resolved == nil || q.Resolved.DispatchReceiver == 0 {
		return false
	}
	receiver := access.at(q.Resolved.DispatchReceiver)
	for {
		sc, ok := receiver.Expr.Kind.(*hir.SmartCast)
		if !ok {
			break
		}
		receiver = receiver.at(sc.Original)
	}
	rq, ok := receiver.Expr.Kind.(*hir.QualifiedAccess)
	if !ok || rq.Callee.Kind != hir.RefBoundThis || rq.Callee.BoundThis == nil {
		return false
	}
	bt := rq.Callee.BoundThis
	if !bt.HasBound || bt.Bound.Kind != hir.ThisClass {
		return false
	}
	uninitializedThis := bt.Bound.Class
	if property.Data().DispatchClass != uninitializedThis.ClassId() {
		return false
	}
	stack := ctx.ContainingDeclarations
	index := -1
	for i, c := range stack {
		if c.Symbol.Kind == resolver.DeclClass && c.Symbol.Class == uninitializedThis {
			index = i
			break
		}
	}
	if index < 0 {
		return false
	}
	for i := index; i < len(stack); i++ {
		if _, ok := stack[i].Decl.Kind.(*hir.ClassDecl); !ok {
			continue
		}
		if i+1 >= len(stack) {
			continue
		}
		container := stack[i+1]
		if _, ok := container.Decl.Kind.(*hir.PropertyDecl); ok && i+2 < len(stack) {
			if _, ok := stack[i+2].Decl.Kind.(*hir.AccessorDecl); ok {
				container = stack[i+2]
			}
		}
		if !evaluatedInPlace(container) {
			return false
		}
	}
	return true
}
