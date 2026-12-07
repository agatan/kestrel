package body

// Accessors of the resolved tree used by the transformers (calleeReference, explicitReceiver,
// argumentList, ... of resolvable expressions) and temporary variables
// (generateTemporaryVariable, generateExplicitReceiverTemporaryVariable of TransformUtils.kt of
// kotlinc 2.4.21, Kotlin project, Apache License 2.0), via crates/kestrel_resolve/src/body/tree.rs.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

// CalleeOf is calleeReference of a resolvable expression (nil: none).
func (b *Transformer) CalleeOf(id sema.ExprId) *hir.Reference {
	switch k := b.Kind(id).(type) {
	case *hir.QualifiedAccess:
		return &k.Callee
	case *hir.Call:
		return &k.Callee
	case *hir.CallableReference:
		return &k.Callee
	case *hir.ComponentCall:
		return &k.Callee
	case *hir.DelegatedConstructorCall:
		return &k.Callee
	case *hir.AnnotationCall:
		// An annotation call being resolved (resolveAndCompleteAnnotationCall).
		if k.Resolved != nil {
			return &k.Resolved.Callee
		}
	}
	return nil
}

// SetCallee is replaceCalleeReference.
func (b *Transformer) SetCallee(id sema.ExprId, r hir.Reference) {
	c := b.CalleeOf(id)
	if c == nil {
		panic(fmt.Sprintf("body: replaceCalleeReference on %T", b.Kind(id)))
	}
	*c = r
}

// ExplicitReceiverOf is explicitReceiver (0: none).
func (b *Transformer) ExplicitReceiverOf(id sema.ExprId) sema.ExprId {
	switch k := b.Kind(id).(type) {
	case *hir.QualifiedAccess:
		return k.ExplicitReceiver
	case *hir.Call:
		return k.ExplicitReceiver
	case *hir.CallableReference:
		return k.ExplicitReceiver
	case *hir.ComponentCall:
		return k.Receiver
	}
	return 0
}

// SetExplicitReceiver is replaceExplicitReceiver.
func (b *Transformer) SetExplicitReceiver(id, r sema.ExprId) {
	switch k := b.Kind(id).(type) {
	case *hir.QualifiedAccess:
		k.ExplicitReceiver = r
	case *hir.Call:
		k.ExplicitReceiver = r
	case *hir.CallableReference:
		k.ExplicitReceiver = r
	case *hir.ComponentCall:
		if r == 0 {
			panic("body: component call receiver")
		}
		k.Receiver = r
	default:
		panic(fmt.Sprintf("body: replaceExplicitReceiver on %T", k))
	}
}

func (b *Transformer) accessSlot(id sema.ExprId) **hir.ResolvedAccess {
	switch k := b.Kind(id).(type) {
	case *hir.QualifiedAccess:
		return &k.Resolved
	case *hir.Call:
		return &k.Resolved
	case *hir.CallableReference:
		return &k.Resolved
	case *hir.ComponentCall:
		return &k.Resolved
	case *hir.DelegatedConstructorCall:
		return &k.Resolved
	}
	return nil
}

// AccessMut are the resolution results of a resolvable expression, created on demand.
func (b *Transformer) AccessMut(id sema.ExprId) *hir.ResolvedAccess {
	slot := b.accessSlot(id)
	if slot == nil {
		panic(fmt.Sprintf("body: not a resolvable expression: %T", b.Kind(id)))
	}
	if *slot == nil {
		*slot = &hir.ResolvedAccess{}
	}
	return *slot
}

// Access are the resolution results of a resolvable expression (nil: none).
func (b *Transformer) Access(id sema.ExprId) *hir.ResolvedAccess {
	if slot := b.accessSlot(id); slot != nil {
		return *slot
	}
	return nil
}

// HasArgumentMapping is argumentList is FirResolvedArgumentList.
func (b *Transformer) HasArgumentMapping(id sema.ExprId) bool {
	a := b.Access(id)
	return a != nil && a.HasArgumentMapping
}

// RawArgumentsOf is the raw argument list of a call (false: not a call).
func (b *Transformer) RawArgumentsOf(id sema.ExprId) ([]hir.Argument, bool) {
	switch k := b.Kind(id).(type) {
	case *hir.Call:
		return append([]hir.Argument(nil), k.Arguments...), true
	case *hir.DelegatedConstructorCall:
		return append([]hir.Argument(nil), k.Arguments...), true
	case *hir.AnnotationCall:
		return append([]hir.Argument(nil), k.Arguments...), true
	}
	return nil, false
}

func (b *Transformer) SetRawArguments(id sema.ExprId, args []hir.Argument) {
	switch k := b.Kind(id).(type) {
	case *hir.Call:
		k.Arguments = args
	case *hir.DelegatedConstructorCall:
		k.Arguments = args
	case *hir.AnnotationCall:
		k.Arguments = args
	default:
		panic(fmt.Sprintf("body: not a call: %T", k))
	}
}

// ResolvedCallable is calleeReference.toResolvedCallableSymbol() (0: none).
func (b *Transformer) ResolvedCallable(id sema.ExprId) sema.CallableSymbol {
	if c := b.CalleeOf(id); c != nil && c.Kind == hir.RefResolvedNamed && c.ResolvedSymbol.Kind == hir.SymCallable {
		return c.ResolvedSymbol.Callable
	}
	return 0
}

// ResolvedCalleeHasContract: the resolved callee of a call has a contract.
func (b *Transformer) ResolvedCalleeHasContract(id sema.ExprId) bool {
	c := b.ResolvedCallable(id)
	return c != 0 && hasContract(b, c)
}

// UnwrapSmartcastExpression is unwrapSmartcastExpression.
func (b *Transformer) UnwrapSmartcastExpression(id sema.ExprId) sema.ExprId {
	if s, ok := b.Kind(id).(*hir.SmartCast); ok {
		return s.Original
	}
	return id
}

// UnwrapExpression is unwrapExpression (smart casts, desugared assignment value references).
func (b *Transformer) UnwrapExpression(id sema.ExprId) sema.ExprId {
	for {
		switch k := b.Kind(id).(type) {
		case *hir.SmartCast:
			id = k.Original
		case *hir.DesugaredAssignmentValueReference:
			id = k.Expression
		default:
			return id
		}
	}
}

// SignatureOf is the resolved signature of a callable (nil while not resolved).
func SignatureOf(c sema.CallableSymbol) *sema.Signature {
	s, _ := c.Data().Signature.Get()
	return s
}

func isVariableKind(k sema.CallableKind) bool {
	switch k {
	case sema.CallableProperty, sema.CallableLocalVariable, sema.CallableValueParameter, sema.CallableField, sema.CallableSyntheticProperty, sema.CallableEnumEntry:
		return true
	}
	return false
}

// VariableSymbolOf is the variable an expression refers to (toResolvedVariableSymbol, or the
// candidate symbol of a not yet completed access; 0: none).
func (b *Transformer) VariableSymbolOf(id sema.ExprId) sema.CallableSymbol {
	id = b.UnwrapSmartcastExpression(id)
	c := b.ResolvedCallable(id)
	if c == 0 {
		c = b.candidateSymbol(id)
	}
	if c != 0 && isVariableKind(c.Data().Kind) {
		return c
	}
	return 0
}

// IsVar is FirVariable.isVar.
func (b *Transformer) IsVar(c sema.CallableSymbol) bool {
	d := c.Data()
	switch d.Kind {
	case sema.CallableLocalVariable, sema.CallableProperty, sema.CallableField:
		if st, ok := d.Status.Get(); ok {
			return st.Has(sema.StatusIsVar)
		}
		if d.Origin.Kind == sema.OriginLocal || d.Origin.Kind == sema.OriginSource {
			return b.localOrSourceIsVar(c)
		}
		return false
	case sema.CallableSyntheticProperty:
		a, ok := d.Accessors.Get()
		return ok && a.Setter != 0
	}
	return false
}

func (b *Transformer) localOrSourceIsVar(c sema.CallableSymbol) bool {
	o := c.Data().Origin
	switch {
	case o.Kind == sema.OriginLocal && o.File == b.File.Id && o.Body == b.BodyId:
		p, ok := b.Arena.Decl(o.Decl).Kind.(*hir.PropertyDecl)
		return ok && p.IsVar
	case o.Kind == sema.OriginSource:
		p, ok := b.R.HirFile(o.File).Arena.Decl(o.Decl).Kind.(*hir.PropertyDecl)
		return ok && p.IsVar
	}
	return false
}

func unresolvedErrorType(text string) sema.TypeId {
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: text})
}

// DelegateExpressionType is the type of the delegate expression of a property
// (delegateFieldSymbol.fir.delegate!!.resolvedType).
func (b *Transformer) DelegateExpressionType(property hir.DeclRef) sema.TypeId {
	p, ok := b.Decl(property).Kind.(*hir.PropertyDecl)
	if !ok {
		panic("body: delegate field of a non-property")
	}
	if p.Delegate == nil {
		return unresolvedErrorType("no delegate")
	}
	if !property.IsFile {
		if t := b.Ty(p.Delegate.Root); t != 0 {
			return t
		}
		return unresolvedErrorType("unresolved delegate")
	}
	if a := b.ArenaOf(p.Delegate.Body); a != nil {
		if t := a.Expr(p.Delegate.Root).Ty; t != 0 {
			return t
		}
	}
	return unresolvedErrorType("unresolved delegate")
}

// GenerateTemporaryVariable is generateTemporaryVariable(name, initializer, typeRef): a local
// val declared in the current arena, resolved (its symbol created and stored in the local
// scope).
func (b *Transformer) GenerateTemporaryVariable(name sema.Name, initializer sema.ExprId, t sema.TypeId, source sema.Source) sema.DeclId {
	if b.BodyId == 0 {
		panic("body: temporary variable outside a body")
	}
	typeRef := b.AllocTypeRef(hir.TypeRef{Source: source, Kind: &hir.ResolvedTypeRef{Type: t}, Ty: t})
	decl := hir.Decl{
		Source: source, Name: name, Origin: hir.OriginSource, Modifiers: hir.ModLocal,
		Kind: &hir.PropertyDecl{ReturnType: typeRef, Initializer: &hir.Code{Body: b.BodyId, Root: initializer}, IsLocal: true},
	}
	d := b.AllocDecl(decl)
	sym := b.createLocalVariableSymbol(d, name, sema.CallableLocalVariable)
	sym.Data().ReturnType.Set(t)
	b.Ctx.StoreVariable(name, sym)
	return d
}

// GenerateExplicitReceiverTemporaryVariable is generateExplicitReceiverTemporaryVariable:
// val <receiver> = a for a.b += c / a.b++ when a is not a stable reference (0: none needed).
func (b *Transformer) GenerateExplicitReceiverTemporaryVariable(expression sema.ExprId, source sema.Source) sema.DeclId {
	q, ok := b.Kind(expression).(*hir.QualifiedAccess)
	if !ok || q.ExplicitReceiver == 0 {
		return 0
	}
	receiver := q.ExplicitReceiver
	unwrapped := b.UnwrapSmartcastExpression(receiver)
	stable := false
	switch k := b.Kind(unwrapped).(type) {
	case *hir.ResolvedQualifierExpr, *hir.Literal:
		stable = true
	case *hir.QualifiedAccess:
		if k.Callee.Kind == hir.RefBoundThis {
			stable = true
		} else {
			v := b.VariableSymbolOf(unwrapped)
			stable = v != 0 && !b.IsVar(v) && b.ExplicitReceiverOf(unwrapped) == 0
		}
	}
	if stable {
		return 0
	}
	t := b.ResolvedTypeOf(receiver)
	tmp := b.GenerateTemporaryVariable(sema.NewName("<receiver>"), receiver, t, source)
	access := b.TemporaryVariableAccess(tmp, source)
	b.SetExplicitReceiver(expression, access)
	return tmp
}

// TemporaryVariableAccess is FirProperty.toQualifiedAccess(): a resolved access to a temporary
// variable.
func (b *Transformer) TemporaryVariableAccess(decl sema.DeclId, source sema.Source) sema.ExprId {
	name := b.Arena.Decl(decl).Name
	s := b.LocalSymbol(decl)
	if s.Kind != LocalCallable {
		panic(fmt.Sprintf("body: temporary variable %v has symbol %+v", decl, s))
	}
	t := b.ReturnTypeOf(s.Callable)
	return b.Alloc(source, &hir.QualifiedAccess{Callee: resolvedNamedRef(name, hir.ResolvedSymbol{Kind: hir.SymCallable, Callable: s.Callable}, hir.ResolvedReferenceKind{}, source)}, t)
}

// resolvedNamedRef is a FirResolvedNamedReference.
func resolvedNamedRef(name sema.Name, s hir.ResolvedSymbol, kind hir.ResolvedReferenceKind, source sema.Source) hir.Reference {
	return hir.Reference{Kind: hir.RefResolvedNamed, Name: name, HasName: true, ResolvedSymbol: s, ResolvedKind: kind, Source: source}
}

func callableSym(c sema.CallableSymbol) hir.ResolvedSymbol {
	return hir.ResolvedSymbol{Kind: hir.SymCallable, Callable: c}
}

func classSym(c sema.ClassSymbol) hir.ResolvedSymbol {
	return hir.ResolvedSymbol{Kind: hir.SymClass, Class: c}
}
