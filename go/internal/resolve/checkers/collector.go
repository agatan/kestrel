package checkers

// Port of the diagnostic collector (AbstractDiagnosticCollectorVisitor,
// CheckerRunningDiagnosticCollectorVisitor) via crates/ktrs_resolve/src/checkers/collector.rs:
// visits a file and runs the checkers on every element. Non-local declarations and header type
// refs come from the file arena (their resolved types from the symbols, see headertypes.go);
// executable code from the resolved body arenas.
//
// Bodies are not resolved in Go yet: visiting code requires BodyResults.Resolved, and the
// expressions of body arenas (expression traversal, contract calls) are not ported. A resolved
// body panics instead of being skipped silently.

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
)

type collector struct {
	ctx      *Context
	checkers *Checkers
	reporter *Reporter
}

// FileInput is one file to check.
type FileInput struct {
	R       *resolver.Resolver
	Session sema.SessionId
	// FileIdx is the index of the file in its session.
	FileIdx uint32
	Bodies  BodyResults
}

// CheckFile runs checkers over a file (CheckerRunningDiagnosticCollectorVisitor over FirFile).
// The result is unfiltered: effective severities and @Suppress are not applied.
func CheckFile(in FileInput, checkers *Checkers) []resolver.Diagnostic {
	s := in.R.Session(in.Session)
	file := s.File(in.FileIdx)
	ctx := &Context{R: in.R, Session: in.Session, File: file, FileIdx: in.FileIdx, FileSymbols: &s.Sources.FileSymbols[in.FileIdx], Bodies: in.Bodies}
	c := &collector{ctx, checkers, &Reporter{File: file.Id}}
	c.visitFile()
	return c.reporter.Diagnostics
}

func runDecl(list []DeclarationChecker, ctx *Context, d *DeclNode, r *Reporter) {
	for _, c := range list {
		c(ctx, d, r)
	}
}

func runExpr(list []ExpressionChecker, ctx *Context, e *ExprNode, r *Reporter) {
	for _, c := range list {
		c(ctx, e, r)
	}
}

// visitFile is visitFile.
func (c *collector) visitFile() {
	file := c.ctx.File
	for _, f := range c.checkers.Declarations.File {
		f(c.ctx, c.reporter)
	}
	a := Arena{A: &file.Arena}
	for _, x := range file.FileAnnotations {
		c.visitExpr(a, x)
	}
	for _, d := range file.Declarations {
		c.visitDecl(a, d)
	}
}

func (c *collector) checkDeclaration(d *DeclNode) {
	dc := &c.checkers.Declarations
	ctx, r := c.ctx, c.reporter
	runDecl(dc.Basic, ctx, d, r)
	switch k := d.Decl.Kind.(type) {
	case *hir.ClassDecl:
		runDecl(dc.ClassLike, ctx, d, r)
		runDecl(dc.Class, ctx, d, r)
		if k.IsAnonymousObject {
			runDecl(dc.AnonymousObject, ctx, d, r)
		} else {
			runDecl(dc.RegularClass, ctx, d, r)
		}
	case *hir.TypeAliasDecl:
		runDecl(dc.ClassLike, ctx, d, r)
		runDecl(dc.TypeAlias, ctx, d, r)
	case *hir.FunctionDecl:
		runDecl(dc.Callable, ctx, d, r)
		runDecl(dc.Function, ctx, d, r)
		runDecl(dc.SimpleFunction, ctx, d, r)
	case *hir.ConstructorDecl:
		runDecl(dc.Callable, ctx, d, r)
		runDecl(dc.Function, ctx, d, r)
		runDecl(dc.Constructor, ctx, d, r)
	case *hir.PropertyDecl:
		runDecl(dc.Callable, ctx, d, r)
		runDecl(dc.Property, ctx, d, r)
	case *hir.AccessorDecl:
		runDecl(dc.Callable, ctx, d, r)
		runDecl(dc.Function, ctx, d, r)
		runDecl(dc.PropertyAccessor, ctx, d, r)
	case *hir.BackingFieldDecl:
		runDecl(dc.Callable, ctx, d, r)
		runDecl(dc.BackingField, ctx, d, r)
	case *hir.FieldDecl:
		runDecl(dc.Callable, ctx, d, r)
	case *hir.ValueParameterDecl:
		runDecl(dc.Callable, ctx, d, r)
		runDecl(dc.ValueParameter, ctx, d, r)
	case *hir.TypeParameterDecl:
		runDecl(dc.TypeParameter, ctx, d, r)
	case *hir.EnumEntryDecl:
		runDecl(dc.Callable, ctx, d, r)
		runDecl(dc.EnumEntry, ctx, d, r)
	case *hir.AnonymousInitializerDecl:
		runDecl(dc.AnonymousInitializer, ctx, d, r)
	case *hir.AnonymousFunctionDecl:
		runDecl(dc.Callable, ctx, d, r)
		runDecl(dc.Function, ctx, d, r)
		runDecl(dc.AnonymousFunction, ctx, d, r)
	case *hir.DanglingModifierListDecl:
	}
}

func isInline(s sema.CallableSymbol) bool {
	st, ok := s.Data().Status.Get()
	return ok && st.Has(sema.StatusInline)
}

// visitDecl is visitWithDeclaration: checks the declaration, then visits its children with the
// declaration on the context stack.
func (c *collector) visitDecl(a Arena, id sema.DeclId) {
	decl := a.Decl(id)
	symbol := c.ctx.SymbolOf(a, id)
	node := &DeclNode{a, id, decl, symbol}
	c.checkDeclaration(node)
	c.ctx.ContainingDeclarations = append(c.ctx.ContainingDeclarations, Containing{a, id, decl, symbol})
	callable, isCallable := node.Callable()
	savedInline, savedSuppressed := c.ctx.InlineFunction, c.ctx.InlineBodySuppressed
	if isCallable && isInline(callable) {
		c.ctx.InlineFunction, c.ctx.InlineBodySuppressed = callable, false
	}
	for _, x := range decl.Annotations {
		c.visitExpr(a, x)
	}
	var signature *sema.Signature
	var returnType sema.TypeId
	if isCallable {
		if s, ok := callable.Data().Signature.Get(); ok {
			signature = s
		}
		returnType, _ = callable.Data().ReturnType.Get()
	}
	receiver := func() sema.TypeId {
		if signature == nil {
			return 0
		}
		return signature.Receiver
	}
	contextParameters := func() []sema.ValueParam {
		if signature == nil {
			return nil
		}
		return signature.ContextParameters
	}
	valueParameters := func() []sema.ValueParam {
		if signature == nil {
			return nil
		}
		return signature.ValueParameters
	}
	switch k := decl.Kind.(type) {
	case *hir.ClassDecl:
		for _, p := range k.TypeParameters {
			c.visitDecl(a, p)
		}
		for _, p := range k.ContextParameters {
			c.visitDecl(a, p)
		}
		var supertypes []sema.TypeId
		if class, ok := node.Class(); ok {
			if s, ok := class.Data().Supertypes.Get(); ok && len(s) == len(k.SuperTypes) {
				supertypes = s
			}
		}
		for i, t := range k.SuperTypes {
			var ty sema.TypeId
			if supertypes != nil {
				ty = supertypes[i]
			}
			c.visitTypeRef(a, t, ty)
		}
		for _, m := range k.Declarations {
			c.visitDecl(a, m)
		}
	case *hir.TypeAliasDecl:
		for _, p := range k.TypeParameters {
			c.visitDecl(a, p)
		}
		var ty sema.TypeId
		if class, ok := node.Class(); ok {
			ty, _ = class.Data().AliasExpansion.Get()
		}
		c.visitTypeRef(a, k.Expanded, ty)
	case *hir.FunctionDecl:
		for _, p := range k.TypeParameters {
			c.visitDecl(a, p)
		}
		if k.Receiver != nil {
			for _, x := range k.Receiver.Annotations {
				c.visitExpr(a, x)
			}
			c.visitTypeRef(a, k.Receiver.TypeRef, receiver())
		}
		c.visitParameters(a, k.ContextParameters, contextParameters(), signature != nil)
		c.visitParameters(a, k.ValueParameters, valueParameters(), signature != nil)
		c.visitTypeRef(a, k.ReturnType, returnType)
		if k.Body != nil {
			c.visitCode(a, *k.Body)
		}
	case *hir.ConstructorDecl:
		c.visitParameters(a, k.ContextParameters, contextParameters(), signature != nil)
		c.visitParameters(a, k.ValueParameters, valueParameters(), signature != nil)
		if k.DelegatedCall != nil {
			c.visitCode(a, *k.DelegatedCall)
		}
		if k.Body != nil {
			c.visitCode(a, *k.Body)
		}
	case *hir.PropertyDecl:
		for _, p := range k.TypeParameters {
			c.visitDecl(a, p)
		}
		if k.Receiver != nil {
			for _, x := range k.Receiver.Annotations {
				c.visitExpr(a, x)
			}
			c.visitTypeRef(a, k.Receiver.TypeRef, receiver())
		}
		c.visitParameters(a, k.ContextParameters, contextParameters(), signature != nil)
		// A property from a constructor parameter shares the parameter's type ref, which the
		// parameter visits.
		if k.FromParameter == 0 {
			c.visitTypeRef(a, k.ReturnType, returnType)
		}
		if k.Initializer != nil {
			c.visitCode(a, *k.Initializer)
		}
		if k.Delegate != nil {
			c.visitCode(a, *k.Delegate)
		}
		for _, x := range [...]sema.DeclId{k.Getter, k.Setter, k.BackingField} {
			if x != 0 {
				c.visitDecl(a, x)
			}
		}
	case *hir.AccessorDecl:
		c.visitParameters(a, k.ValueParameters, valueParameters(), signature != nil)
		if !k.IsDefault {
			c.visitTypeRef(a, k.ReturnType, returnType)
		}
		if k.Body != nil {
			c.visitCode(a, *k.Body)
		}
	case *hir.BackingFieldDecl:
		if k.Initializer != nil {
			c.visitCode(a, *k.Initializer)
		}
	case *hir.FieldDecl:
		c.visitCode(a, k.Initializer)
	case *hir.ValueParameterDecl:
		if k.DefaultValue != nil {
			c.visitCode(a, *k.DefaultValue)
		}
	case *hir.TypeParameterDecl:
		var bounds []sema.TypeId
		if symbol.Kind == resolver.DeclTypeParameter {
			if bs, ok := symbol.Param.Data().Bounds.Get(); ok && len(bs) == len(k.Bounds) {
				bounds = bs
			}
		}
		for i, b := range k.Bounds {
			var ty sema.TypeId
			if bounds != nil {
				ty = bounds[i]
			}
			c.visitTypeRef(a, b, ty)
		}
	case *hir.EnumEntryDecl:
		if k.Initializer != nil {
			c.visitCode(a, *k.Initializer)
		}
	case *hir.AnonymousInitializerDecl:
		if k.Body != nil {
			c.visitCode(a, *k.Body)
		}
	case *hir.AnonymousFunctionDecl:
		if k.Receiver != nil {
			c.visitTypeRef(a, k.Receiver.TypeRef, receiver())
		}
		c.visitParameters(a, k.ValueParameters, valueParameters(), signature != nil)
		c.visitTypeRef(a, k.ReturnType, returnType)
		if k.Body != nil {
			c.visitCode(a, *k.Body)
		}
	case *hir.DanglingModifierListDecl:
		for _, p := range k.ContextParameters {
			c.visitDecl(a, p)
		}
	}
	c.ctx.InlineFunction, c.ctx.InlineBodySuppressed = savedInline, savedSuppressed
	c.ctx.ContainingDeclarations = c.ctx.ContainingDeclarations[:len(c.ctx.ContainingDeclarations)-1]
}

// visitParameters visits value parameters with their declared types from the owner's
// signature (header parameters have no symbol of their own).
func (c *collector) visitParameters(a Arena, params []sema.DeclId, signature []sema.ValueParam, hasSignature bool) {
	for i, p := range params {
		c.visitDecl(a, p)
		vp, ok := a.Decl(p).Kind.(*hir.ValueParameterDecl)
		if !ok {
			continue
		}
		var ty sema.TypeId
		if hasSignature && i < len(signature) {
			ty = signature[i].Type
			if e := signature[i].VarargElement; e != 0 {
				ty = e
			}
		}
		c.ctx.ContainingDeclarations = append(c.ctx.ContainingDeclarations, Containing{a, p, a.Decl(p), c.ctx.SymbolOf(a, p)})
		c.visitTypeRef(a, vp.TypeRef, ty)
		c.ctx.ContainingDeclarations = c.ctx.ContainingDeclarations[:len(c.ctx.ContainingDeclarations)-1]
	}
}

// visitCode visits executable code: the resolved arena of a non-local body.
func (c *collector) visitCode(a Arena, code hir.Code) {
	if !a.IsFile() {
		panic("checkers: code of resolved bodies is not visited yet (body checkers are not ported)")
	}
	if _, _, ok := c.ctx.Bodies.Resolved(code.Body); ok {
		panic("checkers: code of resolved bodies is not visited yet (body checkers are not ported)")
	}
}

// ------------------------------------------------------------------------------ types

func (c *collector) visitTypeRef(a Arena, id sema.TypeRefId, headerType sema.TypeId) {
	c.visitTypeRefIn(a, id, headerType, false, false)
}

func (c *collector) visitTypeRefIn(a Arena, id sema.TypeRefId, headerType sema.TypeId, nested, expressionTypeArgument bool) {
	tr := a.TypeRef(id)
	switch tr.Kind.(type) {
	case *hir.ImplicitTypeRef, *hir.ImplicitBuiltinTypeRef, *hir.ImplicitNullableAnyTypeRef:
		return
	}
	// shouldSkipErrorTypeReporting: copies of type refs made by the raw builder are not checked
	// (the original is).
	if !tr.Source.IsReal() {
		return
	}
	ty := tr.Ty
	if ty == 0 {
		ty = headerType
	}
	node := &TypeRefNode{a, id, tr, ty, nested, expressionTypeArgument}
	for _, t := range c.checkers.Types.TypeRef {
		t(c.ctx, node, c.reporter)
	}
	for _, x := range tr.Annotations {
		c.visitExpr(a, x)
	}
	for _, n := range nestedTypes(a, id, ty) {
		c.visitTypeRefIn(a, n.id, n.ty, true, false)
	}
}

// ------------------------------------------------------------------------------ expressions

func (c *collector) checkExpression(e *ExprNode) {
	ec := &c.checkers.Expressions
	runExpr(ec.Basic, c.ctx, e, c.reporter)
	switch e.Expr.Kind.(type) {
	case *hir.AnnotationCall:
		runExpr(ec.Call, c.ctx, e, c.reporter)
		runExpr(ec.AnnotationCall, c.ctx, e, c.reporter)
	default:
		panic("checkers: expressions of resolved bodies are not checked yet")
	}
}

func (c *collector) visitExpr(a Arena, id sema.ExprId) {
	c.ctx.containingExprs = append(c.ctx.containingExprs, id)
	c.visitExprInner(a, id)
	c.ctx.containingExprs = c.ctx.containingExprs[:len(c.ctx.containingExprs)-1]
}

func (c *collector) visitExprInner(a Arena, id sema.ExprId) {
	node := newExprNode(a, id)
	call, ok := node.Expr.Kind.(*hir.AnnotationCall)
	if !ok {
		panic("checkers: expressions of resolved bodies are not visited yet")
	}
	// Annotation call arguments live in their own arena (ArgumentsBody).
	c.checkExpression(&node)
	savedInline := c.ctx.InlineFunction
	c.ctx.InlineFunction = 0
	c.ctx.callsOrAssignments = append(c.ctx.callsOrAssignments, callOrAssignment{a.Body, id})
	// annotationTypeRef (opt-in and deprecation of the annotation class).
	c.visitTypeRef(a, call.TypeRef, AnnotationClass(c.ctx, a, id))
	if _, _, ok := c.ctx.Bodies.Resolved(call.ArgumentsBody); ok || (!a.IsFile() && a.Body == call.ArgumentsBody) {
		panic("checkers: annotation arguments of resolved bodies are not visited yet")
	}
	c.ctx.callsOrAssignments = c.ctx.callsOrAssignments[:len(c.ctx.callsOrAssignments)-1]
	c.ctx.InlineFunction = savedInline
}

// AnnotationClass is the resolved annotation class type of an annotation call of arena.
func AnnotationClass(ctx *Context, a Arena, x sema.ExprId) sema.TypeId {
	call := a.Expr(x)
	if k, ok := call.Kind.(*hir.AnnotationCall); ok && k.Resolved != nil {
		return k.Resolved.Ty
	}
	if !a.IsFile() {
		// annotationTypeRef.coneType of an annotation without arguments to resolve.
		return call.Ty
	}
	class, ok := ctx.R.AnnotationClassOf(ctx.Session, ctx.FileIdx, x)
	if !ok {
		return 0
	}
	return sema.ClassType(class, nil, false)
}
