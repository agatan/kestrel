package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/{value_based_identity,critical_section}
// (kotlinc 2.4.21 FirJvmIdentity*Checkers, FirSuspensionPointInsideMutexLockChecker).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func isJavaValueBasedClass(ctx *Context, t sema.TypeId) bool {
	l := t.LowerBoundIfFlexible()
	if l.Kind() != sema.KClass {
		return false
	}
	c, ok := ctx.classLike(l.ClassId())
	if !ok {
		return false
	}
	as, _ := c.Data().Annotations.Get()
	for _, a := range as {
		if a.ClassId == sema.ParseClassId("jdk/internal/ValueBased") {
			return true
		}
	}
	return false
}

func isPrimitiveOrNullablePrimitive(t sema.TypeId) bool {
	return t.Kind() == sema.KClass && sema.StandardClassIDs().IsPrimitiveType(t.ClassId())
}

func isFlexiblePrimitive(t sema.TypeId) bool {
	return t.Kind() == sema.KFlexible && isPrimitiveOrNullablePrimitive(t.Value().Lower) && isPrimitiveOrNullablePrimitive(t.Value().Upper)
}

func isValueClassType(ctx *Context, t sema.TypeId) bool {
	if t.Kind() != sema.KClass {
		return false
	}
	c, ok := ctx.classLike(t.ClassId())
	return ok && ctx.R.ClassStatus(c).Has(sema.StatusValueClass)
}

func isValueType(ctx *Context, t sema.TypeId) bool {
	return isPrimitiveOrNullablePrimitive(t) || isValueClassType(ctx, t) || isFlexiblePrimitive(t) || isJavaValueBasedClass(ctx, t)
}

// identityEqualsOnJavaValueBasedClassChecker is FirJvmIdentityEqualsOnJavaValueBasedClassChecker.
func identityEqualsOnJavaValueBasedClassChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Equality)
	if !ok || (k.Op != hir.OpIdentity && k.Op != hir.OpNotIdentity) {
		return
	}
	arguments := []ExprNode{e.at(k.Left), e.at(k.Right)}
	for _, a := range arguments {
		if t := a.Expr.Ty; t != 0 && t.Kind() == sema.KClass && t.IsMarkedNullable() && t.ClassId() == sema.StandardClassIDs().Nothing {
			return
		}
	}
	for _, a := range arguments {
		if t := a.Expr.Ty; t != 0 && isJavaValueBasedClass(ctx, t) {
			r.Report(a.Expr.Source, "IDENTITY_SENSITIVE_OPERATIONS_WITH_VALUE_TYPE", renderType(t))
		}
	}
}

// identitySensitiveCallWithValueTypeObjectChecker is FirJvmIdentitySensitiveCallWithValueTypeObjectChecker.
func identitySensitiveCallWithValueTypeObjectChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok || k.Resolved == nil {
		return
	}
	function := resolvedCallable(*e)
	if function == 0 || !k.Resolved.HasArgumentMapping {
		return
	}
	id := function.Data().Id
	class := ""
	if id.Class != 0 {
		class = id.Class.String()
	}
	pkg, name := id.Package.String(), id.Name.String()
	mapping := k.Resolved.ArgumentMapping
	if id.Class == 0 && pkg == "kotlin" && name == "synchronized" {
		sig := SignatureOfCallable(function)
		if sig == nil {
			return
		}
		for _, m := range mapping {
			if int(m.Parameter) >= len(sig.ValueParameters) || sig.ValueParameters[m.Parameter].Name.String() != "lock" {
				continue
			}
			argument := e.at(m.Expr)
			t := argument.Expr.Ty
			if t == 0 {
				continue
			}
			if ts.IsPrimitive(t) || isValueClassType(ctx, t) {
				r.ReportDeprecation(argument.Expr.Source, "SYNCHRONIZED_BLOCK_ON_VALUE_CLASS_OR_PRIMITIVE", ctx.Language(), renderType(t))
			}
			if isJavaValueBasedClass(ctx, t) {
				r.Report(argument.Expr.Source, "SYNCHRONIZED_BLOCK_ON_JAVA_VALUE_BASED_CLASS", renderType(t))
			}
			if isFlexiblePrimitive(t) {
				r.Report(argument.Expr.Source, "IDENTITY_SENSITIVE_OPERATIONS_WITH_VALUE_TYPE", renderType(t))
			}
		}
		return
	}
	isCtor := func(simple string) bool { return name == "<init>" || name == simple }
	firstArg := (pkg == "java.lang" && class == "java/lang/System" && name == "identityHashCode") ||
		(pkg == "java.lang.ref" && class == "java/lang/ref/Cleaner" && name == "register") ||
		(pkg == "java.lang.ref" && class == "java/lang/ref/PhantomReference" && isCtor("PhantomReference")) ||
		(pkg == "java.lang.ref" && class == "java/lang/ref/SoftReference" && isCtor("SoftReference")) ||
		(pkg == "java.lang.ref" && class == "java/lang/ref/WeakReference" && isCtor("WeakReference"))
	if firstArg {
		if len(mapping) == 0 {
			return
		}
		argument := e.at(mapping[0].Expr)
		if t := argument.Expr.Ty; t != 0 && isValueType(ctx, t) {
			r.Report(argument.Expr.Source, "IDENTITY_SENSITIVE_OPERATIONS_WITH_VALUE_TYPE", renderType(t))
		}
		return
	}
	firstTypeArg := pkg == "java.util" && ((class == "java/util/IdentityHashMap" && isCtor("IdentityHashMap")) || (class == "java/util/WeakHashMap" && isCtor("WeakHashMap")))
	if !firstTypeArg {
		return
	}
	inferred := func() (sema.TypeId, bool) {
		if len(k.Resolved.TypeArguments) == 0 {
			return 0, false
		}
		a := k.Resolved.TypeArguments[0]
		switch a.Kind {
		case sema.ProjInvariant, sema.ProjOut, sema.ProjIn:
			return a.Type, true
		}
		return 0, false
	}
	var t sema.TypeId
	var source sema.Source
	explicit := false
	if len(k.TypeArguments) > 0 {
		w := k.TypeArguments[0]
		switch w.Kind {
		case hir.ProjInvariant, hir.ProjIn, hir.ProjOut:
			t = e.Arena.TypeRef(w.TypeRef).Ty
			if t == 0 {
				return
			}
			source, explicit = w.Source, true
		case hir.ProjPlaceholder:
			x, ok := inferred()
			if !ok {
				return
			}
			t, source = x, w.Source
		default:
			return
		}
	} else {
		x, ok := inferred()
		if !ok || k.Callee.Kind != hir.RefResolvedNamed {
			return
		}
		t, source = x, k.Callee.Source
	}
	switch {
	case t.Kind() == sema.KFlexible:
		t = t.Value().Upper
	case explicit:
		t = ctx.Types().WithNullability(t, true)
	}
	if isValueType(ctx, t) {
		r.Report(source, "IDENTITY_SENSITIVE_OPERATIONS_WITH_VALUE_TYPE", renderType(t))
	}
}

func isSuspendFunctionType(ctx *Context, t sema.TypeId) bool {
	t = fullyExpanded(ctx, t).LowerBoundIfFlexible()
	if t.Kind() != sema.KClass {
		return false
	}
	k, ok := sema.FunctionTypeKindOf(t.ClassId())
	return ok && (k == sema.SuspendFunctionKind || k == sema.KSuspendFunctionKind)
}

// suspensionPointInsideMutexLockChecker is FirSuspensionPointInsideMutexLockChecker.
func suspensionPointInsideMutexLockChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if _, ok := e.Expr.Kind.(*hir.Call); !ok {
		return
	}
	symbol := resolvedCallable(*e)
	if symbol == 0 {
		return
	}
	if st, ok := symbol.Data().Status.Get(); !ok || !st.Has(sema.StatusSuspend) {
		return
	}
	var lambda sema.DeclId
	mutexLockFound, suspendFound := false, false
	enclosing := ctx.containingExprs
	if len(enclosing) > 0 {
		enclosing = enclosing[:len(enclosing)-1]
	}
	type fn struct {
		root      sema.ExprId
		isSuspend bool
	}
	var functions []fn
	for _, d := range ctx.ContainingDeclarations {
		if d.Arena.IsFile() || d.Arena.Body != e.Arena.Body {
			continue
		}
		if f, ok := d.Decl.Kind.(*hir.FunctionDecl); ok && f.Body != nil {
			functions = append(functions, fn{f.Body.Root, d.Decl.Modifiers.Has(hir.ModSuspend)})
		}
	}
loop:
	for i := len(enclosing) - 1; i >= 0; i-- {
		id := enclosing[i]
		for _, f := range functions {
			if f.root == id {
				if f.isSuspend {
					suspendFound = true
					break loop
				}
				break
			}
		}
		switch k := e.Arena.Expr(id).Kind.(type) {
		case *hir.AnonymousFunctionExpr:
			if e.Arena.Decl(k.Decl).Modifiers.Has(hir.ModSuspend) {
				suspendFound = true
				break loop
			}
			lambda = k.Decl
		case *hir.Call:
			if k.Callee.Kind != hir.RefResolvedNamed || k.Callee.ResolvedSymbol.Kind != hir.SymCallable || k.Resolved == nil {
				continue
			}
			callable := k.Callee.ResolvedSymbol.Callable
			var parameter *sema.ValueParam
			if lambda != 0 && k.Resolved.HasArgumentMapping {
				for _, m := range k.Resolved.ArgumentMapping {
					if af, ok := e.Arena.Expr(m.Expr).Kind.(*hir.AnonymousFunctionExpr); ok && af.Decl == lambda {
						if sig := SignatureOfCallable(callable); sig != nil && int(m.Parameter) < len(sig.ValueParameters) {
							parameter = &sig.ValueParameters[m.Parameter]
						}
						break
					}
				}
			}
			if parameter != nil && isSuspendFunctionType(ctx, parameter.Type) {
				suspendFound = true
				break loop
			}
			cid := callable.Data().Id
			isSynchronized := cid.Class == 0 && cid.Package.String() == "kotlin" && cid.Name.String() == "synchronized"
			isWithLock := cid.Class == 0 && cid.Package.String() == "kotlin.concurrent" && cid.Name.String() == "withLock"
			if (isSynchronized && parameter != nil && parameter.Name.String() == "block") || isWithLock {
				mutexLockFound = true
			}
		}
	}
	if !suspendFound {
		for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
			d := ctx.ContainingDeclarations[i]
			switch d.Decl.Kind.(type) {
			case *hir.FunctionDecl, *hir.AnonymousFunctionDecl:
				if d.Decl.Modifiers.Has(hir.ModSuspend) {
					suspendFound = true
				}
			}
			if suspendFound {
				break
			}
		}
	}
	if mutexLockFound && suspendFound {
		r.Report(e.Expr.Source, "SUSPENSION_POINT_INSIDE_CRITICAL_SECTION", resolver.DeclarationName(resolver.CallableSym(symbol)))
	}
}
