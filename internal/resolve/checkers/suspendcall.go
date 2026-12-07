package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/{restricted_suspension,suspend_call}
// (kotlinc 2.4.21 FirSuspendCallChecker with its RestrictsSuspension part,
// FirSuspendModifierCallChecker parts).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// restrictedness is an answer that may be unknown (types not resolved, cycles).
type restrictedness uint8

const (
	restrictedUnknown restrictedness = iota
	restrictedNo
	restrictedYes
)

func anyRestricted(ctx *Context, types []sema.TypeId) restrictedness {
	unknown := false
	for _, t := range types {
		switch isRestricted(ctx, t) {
		case restrictedYes:
			return restrictedYes
		case restrictedUnknown:
			unknown = true
		}
	}
	if unknown {
		return restrictedUnknown
	}
	return restrictedNo
}

func isRestricted(ctx *Context, t sema.TypeId) restrictedness {
	if ctx.restrictedSuspension == nil {
		ctx.restrictedSuspension = map[sema.TypeId]restrictedness{}
	}
	if v, ok := ctx.restrictedSuspension[t]; ok {
		return v
	}
	ctx.restrictedSuspension[t] = restrictedUnknown
	expanded := fullyExpanded(ctx, t)
	v := restrictedNo
	switch expanded.Kind() {
	case sema.KClass:
		class, ok := ctx.classLike(expanded.ClassId())
		if !ok {
			v = restrictedUnknown
			break
		}
		as, ok := class.Data().Annotations.Get()
		if !ok {
			v = restrictedUnknown
			break
		}
		found := false
		for _, a := range as {
			found = found || a.ClassId == sema.StandardClassIDs().Annotations.RestrictsSuspension
		}
		if found {
			v = restrictedYes
		} else {
			v = anyRestricted(ctx, ctx.R.Supertypes(class))
		}
	case sema.KTypeParameter:
		bounds, ok := expanded.Value().Param.Data().Bounds.Get()
		if !ok {
			v = restrictedUnknown
		} else {
			v = anyRestricted(ctx, bounds)
		}
	case sema.KFlexible:
		v = isRestricted(ctx, expanded.Value().Upper)
	case sema.KDefinitelyNotNull:
		v = isRestricted(ctx, expanded.Value().Lower)
	case sema.KCaptured:
		c := expanded.Value().Constructor
		if !c.HasSupertypes() {
			v = restrictedUnknown
		} else {
			v = anyRestricted(ctx, c.Supertypes())
		}
	case sema.KIntersection:
		v = anyRestricted(ctx, expanded.Data().Types())
	case sema.KTypeVariable, sema.KStub, sema.KError:
		v = restrictedUnknown
	}
	ctx.restrictedSuspension[t] = v
	return v
}

func sameReceiver(e ExprNode, owner hir.ThisOwner) bool {
	e = unwrapSmartcastNode(e)
	var parameter sema.CallableSymbol
	if owner.Kind == hir.ThisContextReceiver {
		if s := SignatureOfCallable(owner.Callable); s != nil && int(owner.Index) < len(s.ContextParameters) {
			parameter = s.ContextParameters[owner.Index].Symbol
		}
	}
	if q, ok := e.Expr.Kind.(*hir.QualifiedAccess); ok && q.Callee.Kind == hir.RefBoundThis && q.Callee.BoundThis != nil {
		bt := q.Callee.BoundThis
		if bt.HasBound && bt.Bound == owner {
			return true
		}
		return bt.HasBound && bt.Bound.Kind == hir.ThisContextReceiver && parameter != 0 && bt.Bound.Callable == parameter
	}
	return parameter != 0 && resolvedCallable(e) == parameter
}

// suspensionAllowed is restricted_suspension::allowed (unknown: false, unknown).
func suspensionAllowed(ctx *Context, e *ExprNode, enclosing Containing, called sema.CallableSymbol) (bool, bool) {
	if enclosing.Symbol.Kind != resolver.DeclCallable {
		return false, false
	}
	function := enclosing.Symbol.Callable
	signature := SignatureOfCallable(function)
	var extension sema.TypeId
	var contexts []sema.TypeId
	if f, ok := enclosing.Decl.Kind.(*hir.AnonymousFunctionDecl); ok {
		if f.Resolved == nil {
			return false, false
		}
		ty := fullyExpanded(ctx, f.Resolved.FunctionType)
		attrs := ty.Attrs()
		n := 0
		var flags uint16
		if attrs != nil {
			n, flags = int(attrs.ContextFunctionTypeParams), attrs.Flags
		}
		args := ty.TypeArguments()
		for i := 0; i < n; i++ {
			if i >= len(args) {
				return false, false
			}
			x, ok := args[i].TypeOrNone()
			if !ok {
				return false, false
			}
			contexts = append(contexts, x)
		}
		if flags&sema.AttrExtensionFunctionType != 0 {
			if n >= len(args) {
				return false, false
			}
			x, ok := args[n].TypeOrNone()
			if !ok {
				return false, false
			}
			extension = x
		}
	} else {
		if signature == nil {
			return false, false
		}
		extension = signature.Receiver
		for _, p := range signature.ContextParameters {
			contexts = append(contexts, p.Type)
		}
	}
	if len(contexts) > 0 {
		ok := signature != nil && len(signature.ContextParameters) == len(contexts)
		if ok {
			for _, p := range signature.ContextParameters {
				ok = ok && p.Symbol != 0
			}
		}
		if !ok {
			return false, false
		}
	}
	var owners []hir.ThisOwner
	if dc := function.Data().DispatchClass; dc != 0 {
		c, ok := ctx.classLike(dc)
		if !ok {
			return false, false
		}
		owners = append(owners, hir.ThisOwner{Kind: hir.ThisClass, Class: c})
	}
	if extension != 0 {
		owners = append(owners, hir.ThisOwner{Kind: hir.ThisExtensionReceiver, Callable: function})
	}
	for i := range contexts {
		owners = append(owners, hir.ThisOwner{Kind: hir.ThisContextReceiver, Callable: function, Index: uint32(i)})
	}
	var restrictedOwners []hir.ThisOwner
	if extension != 0 {
		switch isRestricted(ctx, extension) {
		case restrictedUnknown:
			return false, false
		case restrictedYes:
			restrictedOwners = append(restrictedOwners, hir.ThisOwner{Kind: hir.ThisExtensionReceiver, Callable: function})
		}
	}
	for i, t := range contexts {
		switch isRestricted(ctx, t) {
		case restrictedUnknown:
			return false, false
		case restrictedYes:
			restrictedOwners = append(restrictedOwners, hir.ThisOwner{Kind: hir.ThisContextReceiver, Callable: function, Index: uint32(i)})
		}
	}
	var resolved *hir.ResolvedAccess
	switch k := e.Expr.Kind.(type) {
	case *hir.Call:
		resolved = k.Resolved
	case *hir.QualifiedAccess:
		resolved = k.Resolved
	case *hir.ComponentCall:
		resolved = k.Resolved
	}
	if resolved == nil {
		return false, false
	}
	dispatch, extensionReceiver := resolved.DispatchReceiver, resolved.ExtensionReceiver
	type contextReceiver struct {
		expr sema.ExprId
		ty   sema.TypeId
	}
	var contextReceivers []contextReceiver
	calledSig := SignatureOfCallable(called)
	if calledSig == nil {
		return false, false
	}
	extensionType := calledSig.Receiver
	var invoked sema.TypeId
	call, isCall := e.Expr.Kind.(*hir.Call)
	if isCall && call.IsImplicitInvoke && dispatch != 0 {
		if t := e.Arena.Expr(dispatch).Ty; t != 0 {
			t = fullyExpanded(ctx, t)
			if t.Kind() == sema.KClass {
				if k, ok := sema.FunctionTypeKindOf(t.ClassId()); ok && (k == sema.SuspendFunctionKind || k == sema.KSuspendFunctionKind) {
					invoked = t
				}
			}
		}
	}
	if invoked != 0 {
		attrs := invoked.Attrs()
		n := 0
		isExtension := false
		if attrs != nil {
			n, isExtension = int(attrs.ContextFunctionTypeParams), attrs.Flags&sema.AttrExtensionFunctionType != 0
		}
		var mapped []sema.ExprId
		if resolved.HasArgumentMapping {
			for _, m := range resolved.ArgumentMapping {
				mapped = append(mapped, m.Expr)
			}
		} else {
			for _, a := range call.Arguments {
				mapped = append(mapped, a.Expr)
			}
		}
		var receiverApart []sema.ExprId
		if resolved.ExtensionReceiver != 0 && resolved.ExtensionReceiver != dispatch {
			receiverApart = []sema.ExprId{resolved.ExtensionReceiver}
		}
		var contextsApart []sema.ExprId
		if n != 0 && len(mapped)+len(receiverApart)+n == max(len(invoked.TypeArguments())-1, 0) {
			contextsApart = resolved.ContextArguments
		}
		all := append(append(append([]sema.ExprId{}, contextsApart...), receiverApart...), mapped...)
		explicitIsExtension := false
		if call.ExplicitReceiver != 0 {
			if t := e.Arena.Expr(call.ExplicitReceiver).Ty; t != 0 {
				if a := fullyExpanded(ctx, t).Attrs(); a != nil && a.Flags&sema.AttrExtensionFunctionType != 0 {
					explicitIsExtension = true
				}
			}
		}
		if explicitIsExtension && !e.Expr.Source.Src.IsNone() && ctx.Tree != nil {
			if list, ok := ctx.Tree.FindChild(syntax.NodeID(e.Expr.Source.Src), syntax.VALUE_ARGUMENT_LIST); ok {
				visual := 0
				for c, ok := ctx.Tree.FirstChild(list); ok; c, ok = ctx.Tree.NextSibling(c) {
					if ctx.Tree.Kind(c) == syntax.VALUE_ARGUMENT {
						visual++
					}
				}
				if visual+1 != len(all)-len(contextsApart) {
					return true, true
				}
			}
		}
		dispatch, extensionReceiver, extensionType = 0, 0, 0
		if n != 0 || isExtension {
			args := invoked.TypeArguments()
			extra := 0
			if isExtension {
				extra = 1
			}
			if len(all) < n+extra {
				return false, false
			}
			for i := 0; i < n; i++ {
				if i >= len(args) {
					return false, false
				}
				x, ok := args[i].TypeOrNone()
				if !ok {
					return false, false
				}
				contextReceivers = append(contextReceivers, contextReceiver{all[i], x})
			}
			if isExtension {
				extensionReceiver = all[n]
				if n < len(args) {
					extensionType, _ = args[n].TypeOrNone()
				}
			}
		}
	} else {
		if len(resolved.ContextArguments) != len(calledSig.ContextParameters) {
			return false, false
		}
		for i, a := range resolved.ContextArguments {
			contextReceivers = append(contextReceivers, contextReceiver{a, calledSig.ContextParameters[i].Type})
		}
	}
	var receivers []sema.ExprId
	if dispatch != 0 {
		receivers = append(receivers, dispatch)
	}
	if extensionReceiver != 0 {
		receivers = append(receivers, extensionReceiver)
	}
	for _, c := range contextReceivers {
		receivers = append(receivers, c.expr)
	}
	for _, rcv := range receivers {
		t := e.Arena.Expr(rcv).Ty
		if t == 0 {
			return false, false
		}
		switch isRestricted(ctx, t) {
		case restrictedUnknown:
			return false, false
		case restrictedYes:
			matched := false
			for _, o := range owners {
				matched = matched || sameReceiver(e.at(rcv), o)
			}
			if !matched {
				return false, true
			}
		}
	}
	switch len(restrictedOwners) {
	case 0:
		return true, true
	case 1:
	default:
		return false, true
	}
	owner := restrictedOwners[0]
	if dispatch != 0 && sameReceiver(e.at(dispatch), owner) {
		return true, true
	}
	if extensionReceiver != 0 && extensionType != 0 && sameReceiver(e.at(extensionReceiver), owner) {
		switch isRestricted(ctx, extensionType) {
		case restrictedUnknown:
			return false, false
		case restrictedYes:
			return true, true
		}
	}
	for _, c := range contextReceivers {
		if sameReceiver(e.at(c.expr), owner) {
			switch isRestricted(ctx, c.ty) {
			case restrictedUnknown:
				return false, false
			case restrictedYes:
				return true, true
			}
		}
	}
	return false, true
}

func isCoroutineContext(s sema.CallableSymbol) bool {
	return s.Kind() == sema.CallableProperty && s.Data().Id.Class == 0 && s.Data().Id.Package == sema.StandardClassIDs().BaseCoroutinesPackage && s.Name().String() == "coroutineContext"
}

// suspendCallChecker is FirSuspendCallChecker.
func suspendCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	checkSuspendModifierForm(ctx, e, r)
	if ref, ok := e.Expr.Kind.(*hir.CallableReference); ok {
		if ref.Callee.Kind == hir.RefResolvedNamed && ref.Callee.ResolvedSymbol.Kind == hir.SymCallable && isCoroutineContext(ref.Callee.ResolvedSymbol.Callable) {
			r.Report(ref.Callee.Source, "UNSUPPORTED", "Callable reference to suspend property is unsupported.")
		}
		return
	}
	symbol := resolvedCallable(*e)
	if symbol == 0 {
		return
	}
	var factory string
	switch symbol.Kind() {
	case sema.CallableFunction:
		if st, ok := symbol.Data().Status.Get(); ok && st.Has(sema.StatusSuspend) {
			factory = "ILLEGAL_SUSPEND_FUNCTION_CALL"
		}
	case sema.CallableProperty:
		if isCoroutineContext(symbol) {
			factory = "ILLEGAL_SUSPEND_PROPERTY_ACCESS"
		}
	}
	if factory == "" {
		return
	}
	stack := ctx.ContainingDeclarations
	enclosing := -1
	for i := len(stack) - 1; i >= 0 && enclosing < 0; i-- {
		d := stack[i]
		isSuspend := false
		switch f := d.Decl.Kind.(type) {
		case *hir.AnonymousFunctionDecl:
			if f.IsLambda {
				if f.Resolved == nil {
					return
				}
				t := fullyExpanded(ctx, f.Resolved.FunctionType)
				if t.IsError() {
					return
				}
				if t.Kind() == sema.KClass {
					k, ok := sema.FunctionTypeKindOf(t.ClassId())
					isSuspend = ok && (k == sema.SuspendFunctionKind || k == sema.KSuspendFunctionKind)
				}
			} else {
				isSuspend = d.Decl.Modifiers.Has(hir.ModSuspend)
			}
		case *hir.FunctionDecl:
			isSuspend = d.Decl.Modifiers.Has(hir.ModSuspend)
		}
		if isSuspend {
			enclosing = i
		}
	}
	if enclosing < 0 {
		r.Report(e.Expr.Source, factory, resolver.RenderCallableSymbol(ctx.R, ctx.Session, symbol))
		return
	}
	for i := len(stack) - 1; i > enclosing; i-- {
		d := stack[i]
		ok := false
		switch k := d.Decl.Kind.(type) {
		case *hir.PropertyDecl:
			ok = k.IsLocal
		case *hir.AnonymousFunctionDecl:
			ok = isInlineLambda(d.Decl)
		case *hir.ValueParameterDecl:
			ok = true
		}
		if !ok {
			r.Report(e.Expr.Source, "NON_LOCAL_SUSPENSION_POINT")
			break
		}
	}
	for i := len(stack) - 1; i > enclosing; i-- {
		d := stack[i]
		if p, ok := d.Decl.Kind.(*hir.ValueParameterDecl); ok && i == enclosing+1 && p.DefaultValue != nil {
			r.Report(e.Expr.Source, "UNSUPPORTED", "Suspend function call in default parameter value is unsupported.")
			break
		}
		if isInlineLambda(d.Decl) {
			continue
		}
		stop := false
		switch d.Decl.Kind.(type) {
		case *hir.AnonymousFunctionDecl, *hir.FunctionDecl, *hir.AccessorDecl, *hir.ConstructorDecl:
			stop = !d.Decl.Modifiers.Has(hir.ModInline)
		}
		if stop {
			break
		}
	}
	if allowed, known := suspensionAllowed(ctx, e, stack[enclosing], symbol); known && !allowed {
		r.Report(e.Expr.Source, "ILLEGAL_RESTRICTED_SUSPENDING_FUNCTION_CALL")
	}
}

type suspendForm uint8

const (
	suspendFormNone suspendForm = iota
	suspendFormFun
	suspendFormLambda
)

func checkSuspendModifierForm(ctx *Context, e *ExprNode, r *Reporter) {
	var callee *hir.Reference
	var explicit sema.ExprId
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		callee, explicit = &k.Callee, k.ExplicitReceiver
	case *hir.Call:
		callee, explicit = &k.Callee, k.ExplicitReceiver
	case *hir.CallableReference:
		callee, explicit = &k.Callee, k.ExplicitReceiver
	case *hir.ComponentCall:
		callee = &k.Callee
	default:
		return
	}
	var name string
	var symbol sema.CallableSymbol
	switch callee.Kind {
	case hir.RefResolvedNamed:
		if callee.ResolvedSymbol.Kind != hir.SymCallable {
			return
		}
		name, symbol = callee.Name.String(), callee.ResolvedSymbol.Callable
	case hir.RefResolvedError:
		if callee.ResolvedError == nil || callee.ResolvedError.Symbol.Kind != hir.SymCallable || callee.ResolvedError.Symbol.Callable == 0 {
			return
		}
		name, symbol = callee.ResolvedError.Name.String(), callee.ResolvedError.Symbol.Callable
	default:
		return
	}
	isBuiltin := symbol.Data().Id.Class == 0 && symbol.Data().Id.Package.String() == "kotlin" && symbol.Name().String() == "suspend"
	named := name == "suspend"
	if !named && !(symbol.Kind() == sema.CallableFunction && symbol.Name().String() == "suspend") {
		return
	}
	if isBuiltin {
		if !named || explicit != 0 || formOfSuspendModifier(ctx, e) == suspendFormNone {
			r.Report(e.Expr.Source, "NON_MODIFIER_FORM_FOR_BUILT_IN_SUSPEND")
		}
		return
	}
	if named {
		switch formOfSuspendModifier(ctx, e) {
		case suspendFormFun:
			r.Report(e.Expr.Source, "MODIFIER_FORM_FOR_NON_BUILT_IN_SUSPEND_FUN_ERROR")
		case suspendFormLambda:
			r.Report(e.Expr.Source, "MODIFIER_FORM_FOR_NON_BUILT_IN_SUSPEND")
		}
	}
}

func formOfSuspendModifier(ctx *Context, e *ExprNode) suspendForm {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok || len(k.TypeArguments) > 0 || e.Expr.Source.Src.IsNone() || ctx.Tree == nil {
		return suspendFormNone
	}
	tree := ctx.Tree
	node := syntax.NodeID(e.Expr.Source.Src)
	if len(k.Arguments) == 1 && k.Arguments[0].Kind == hir.ArgTrailingLambda {
		if _, ok := e.Arena.Expr(k.Arguments[0].Expr).Kind.(*hir.AnonymousFunctionExpr); ok {
			call, hasCall := node, true
			if k.ExplicitReceiver != 0 {
				hasCall = false
				n := 0
				for c, ok := tree.FirstChild(node); ok; c, ok = tree.NextSibling(c) {
					if !tree.Kind(c).IsTrivia() && tree.Kind(c) == syntax.CALL_EXPRESSION {
						if n == 1 {
							call, hasCall = c, true
							break
						}
						n++
					}
				}
			}
			if !hasCall {
				return suspendFormLambda
			}
			if _, ok := tree.FindChild(call, syntax.VALUE_ARGUMENT_LIST); !ok {
				return suspendFormLambda
			}
		}
	}
	if k.Origin == hir.OriginInfix && len(k.Arguments) > 0 {
		last := k.Arguments[len(k.Arguments)-1]
		if af, ok := e.Arena.Expr(last.Expr).Kind.(*hir.AnonymousFunctionExpr); ok {
			if _, paren := tree.FindChild(node, syntax.PARENTHESIZED); !paren {
				if f, ok := e.Arena.Decl(af.Decl).Kind.(*hir.AnonymousFunctionDecl); ok && f.IsLambda {
					return suspendFormLambda
				}
				return suspendFormFun
			}
		}
	}
	return suspendFormNone
}
