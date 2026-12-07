package checkers

// Port of the small checkers of crates/kestrel_resolve/src/checkers:
// declaration/published_api, expression/{receiver_access_before_super_call,when_subject,
// large_arity,polymorphic_signature,spread_of_nullable} (kotlinc 2.4.21 checkers of the same
// names).

import (
	"fmt"
	"strconv"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// publishedApiChecker is FirPublishedApiChecker.
func publishedApiChecker(ctx *Context, d *DeclNode, r *Reporter) {
	targets := []hir.AnnotationUseSiteTarget{hir.TargetNone}
	switch d.Decl.Kind.(type) {
	case *hir.PropertyDecl:
		targets = append(targets, hir.TargetProperty)
	case *hir.ClassDecl, *hir.TypeAliasDecl, *hir.FunctionDecl, *hir.ConstructorDecl, *hir.AccessorDecl, *hir.EnumEntryDecl, *hir.AnonymousFunctionDecl:
	default:
		return
	}
	var visibility sema.Visibility
	switch d.Symbol.Kind {
	case resolver.DeclClass:
		visibility = ctx.R.ClassStatus(d.Symbol.Class).Visibility
	case resolver.DeclCallable:
		s, ok := d.Symbol.Callable.Data().Status.Get()
		if !ok {
			return
		}
		visibility = s.Visibility
	default:
		return
	}
	if visibility == sema.Internal {
		return
	}
	publishedApi := sema.StandardClassIDs().Annotations.PublishedApi
	for _, a := range d.Decl.Annotations {
		call, ok := d.Arena.Expr(a).Kind.(*hir.AnnotationCall)
		if !ok {
			continue
		}
		match := false
		for _, t := range targets {
			match = match || call.UseSiteTarget == t
		}
		if !match {
			continue
		}
		if t := AnnotationClass(ctx, d.Arena, a); t != 0 {
			if x := fullyExpanded(ctx, t); x.Kind() == sema.KClass && x.ClassId() == publishedApi {
				r.Report(d.Arena.Expr(a).Source, "NON_INTERNAL_PUBLISHED_API")
				return
			}
		}
	}
}

// receiverAccessBeforeSuperCallChecker is FirReceiverAccessBeforeSuperCallChecker.
func receiverAccessBeforeSuperCallChecker(ctx *Context, e *ExprNode, r *Reporter) {
	ir, ok := e.Expr.Kind.(*hir.InaccessibleReceiver)
	if !ok || ir.Kind != hir.InaccessibleSecondaryConstructor {
		return
	}
	n := len(ctx.callsOrAssignments)
	if n == 0 || ctx.callsOrAssignments[n-1].Body != e.Arena.Body {
		return
	}
	call := ctx.callsOrAssignments[n-1].Expr
	var callee *hir.Reference
	var resolved *hir.ResolvedAccess
	isInvokeArgument := false
	switch k := e.Arena.Expr(call).Kind.(type) {
	case *hir.QualifiedAccess:
		callee, resolved = &k.Callee, k.Resolved
	case *hir.Call:
		callee, resolved = &k.Callee, k.Resolved
		if k.IsImplicitInvoke {
			for _, a := range k.Arguments {
				isInvokeArgument = isInvokeArgument || a.Expr == e.Id
			}
		}
	default:
		panic(fmt.Sprintf("checkers: inaccessible receiver inside %T", k))
	}
	isReceiver := false
	if resolved != nil {
		isReceiver = resolved.DispatchReceiver == e.Id || resolved.ExtensionReceiver == e.Id
		for _, c := range resolved.ContextArguments {
			isReceiver = isReceiver || c == e.Id
		}
		if resolved.HasArgumentMapping {
			for _, m := range resolved.ArgumentMapping {
				isInvokeArgument = isInvokeArgument || m.Expr == e.Id
			}
		}
	}
	if !isReceiver && !isInvokeArgument {
		panic(fmt.Sprintf("checkers: inaccessible receiver %v is not a receiver of its access %v", e.Id, call))
	}
	var source sema.Source
	switch callee.Kind {
	case hir.RefNamed, hir.RefResolvedNamed, hir.RefWithCandidate, hir.RefConeError:
		source = callee.Source
	case hir.RefResolvedError:
		if callee.ResolvedError == nil {
			return
		}
		source = callee.ResolvedError.Source
	default:
		return
	}
	r.Report(source, "INSTANCE_ACCESS_BEFORE_SUPER_CALL", "<this>")
}

// whenSubjectChecker is FirWhenSubjectChecker.
func whenSubjectChecker(ctx *Context, e *ExprNode, r *Reporter) {
	w, ok := e.Expr.Kind.(*hir.When)
	if !ok || w.SubjectVariable == 0 || ctx.Tree == nil {
		return
	}
	variable := e.Arena.Decl(w.SubjectVariable)
	p, ok := variable.Kind.(*hir.PropertyDecl)
	if !ok || variable.Source.Src.IsNone() {
		return
	}
	tree := ctx.Tree
	// The variable's source: a PROPERTY, or the DESTRUCTURING_DECLARATION of `val (a) = x`.
	node := syntax.NodeID(variable.Source.Src)
	hasChild := func(k syntax.Kind) bool { _, ok := tree.FindChild(node, k); return ok }
	isDestructuring := false
	if p.Initializer != nil {
		if s := e.Arena.Expr(p.Initializer.Root).Source; !s.Src.IsNone() {
			isDestructuring = tree.Kind(syntax.NodeID(s.Src)) == syntax.DESTRUCTURING_DECLARATION
		}
	}
	var what string
	switch {
	case isDestructuring:
		what = "destructuring declaration"
	case hasChild(syntax.VAR_KEYWORD):
		what = "var"
	case hasChild(syntax.PROPERTY_DELEGATE):
		what = "delegated property"
	case p.Initializer == nil:
		what = "variable without initializer"
	default:
		return
	}
	r.Report(variable.Source, "ILLEGAL_DECLARATION_IN_WHEN_SUBJECT", what)
}

const safestKSuspendMaxArity = 21

func checkAndReportArityOf(classId sema.ClassId, source sema.Source, r *Reporter) {
	kind, ok := sema.FunctionTypeKindOf(classId)
	if !ok {
		return
	}
	name := classId.ShortName().String()
	fq := classId.FqName().String()
	arity, err := strconv.Atoi(name[len(kind.ClassNamePrefix()):])
	if err != nil || arity > kind.MaxArity() {
		r.Report(source, "FUNCTION_TYPE_OF_TOO_LARGE_ARITY", fq, strconv.Itoa(kind.MaxArity()))
		return
	}
	if kind == sema.KSuspendFunctionKind && arity > safestKSuspendMaxArity {
		r.Report(source, "K_SUSPEND_FUNCTION_TYPE_OF_DANGEROUSLY_LARGE_ARITY", fq, strconv.Itoa(safestKSuspendMaxArity))
	}
}

// tooLargeFunctionImportChecker is FirTooLargeFunctionImportChecker.
func tooLargeFunctionImportChecker(ctx *Context, r *Reporter) {
	session, fileIdx := ctx.R.FileLoc(ctx.File.Id)
	imports := resolver.FileImportsOf(ctx.R, session, fileIdx)
	for i := range imports.Imports {
		im := &imports.Imports[i]
		name, ok := im.ImportedName()
		if !ok {
			continue
		}
		checkAndReportArityOf(sema.TopLevelClassId(im.PackageFqName, name), im.Source, r)
	}
}

// largeArityFunctionCallableReferenceChecker is FirLargeArityFunctionCallableReferenceChecker.
func largeArityFunctionCallableReferenceChecker(_ *Context, e *ExprNode, r *Reporter) {
	if _, ok := e.Expr.Kind.(*hir.CallableReference); !ok || e.Expr.Ty == 0 || e.Expr.Ty.Kind() != sema.KClass {
		return
	}
	checkAndReportArityOf(e.Expr.Ty.ClassId(), e.Expr.Source, r)
}

var polymorphicContainers = []string{"java/lang/invoke/MethodHandle", "java/lang/invoke/VarHandle"}

func isPolymorphicCall(s sema.CallableSymbol) bool {
	if s.Kind() != sema.CallableFunction {
		return false
	}
	if st, ok := s.Data().Status.Get(); !ok || !st.Has(sema.StatusExternal) {
		return false
	}
	dc := s.Data().DispatchClass
	found := false
	for _, c := range polymorphicContainers {
		found = found || (dc != 0 && dc == sema.ParseClassId(c))
	}
	if !found {
		return false
	}
	sig := SignatureOfCallable(s)
	if sig == nil || len(sig.ValueParameters) != 1 || sig.ValueParameters[0].VarargElement == 0 {
		return false
	}
	el := sig.ValueParameters[0].VarargElement.LowerBoundIfFlexible()
	return ts.IsAny(el) || ts.IsNullableAny(el)
}

// SignatureOfCallable is the resolved signature of a callable (nil while not resolved).
func SignatureOfCallable(c sema.CallableSymbol) *sema.Signature {
	s, _ := c.Data().Signature.Get()
	return s
}

func isSpread(k hir.ArgumentKind) bool { return k == hir.ArgSpread || k == hir.ArgNamedSpread }

// polymorphicSignatureCallChecker is FirJvmPolymorphicSignatureCallChecker.
func polymorphicSignatureCallChecker(_ *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok {
		return
	}
	callee := resolvedCallable(*e)
	if callee == 0 || !isPolymorphicCall(callee) || k.Resolved == nil || !k.Resolved.HasArgumentMapping {
		return
	}
	for _, m := range k.Resolved.ArgumentMapping {
		for _, a := range k.Arguments {
			if a.Expr == m.Expr {
				if isSpread(a.Kind) {
					r.Report(a.Source, "SPREAD_ON_SIGNATURE_POLYMORPHIC_CALL_ERROR")
				}
				break
			}
		}
	}
}

// spreadOfNullableChecker is FirSpreadOfNullableChecker.
func spreadOfNullableChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Call)
	if !ok || k.Resolved == nil || !k.Resolved.HasArgumentMapping {
		return
	}
	callee := resolvedCallable(*e)
	if callee == 0 {
		return
	}
	sig := SignatureOfCallable(callee)
	if sig == nil {
		return
	}
	type varargSource struct {
		parameter uint32
		source    sema.Source
	}
	var varargSources []varargSource
	for _, m := range k.Resolved.ArgumentMapping {
		var argument *hir.Argument
		for i := range k.Arguments {
			if k.Arguments[i].Expr == m.Expr {
				argument = &k.Arguments[i]
				break
			}
		}
		if argument == nil {
			continue
		}
		source := argument.Source
		if int(m.Parameter) < len(sig.ValueParameters) && sig.ValueParameters[m.Parameter].VarargElement != 0 {
			found := false
			for _, v := range varargSources {
				if v.parameter == m.Parameter {
					source, found = v.source, true
					break
				}
			}
			if !found {
				varargSources = append(varargSources, varargSource{m.Parameter, argument.Source})
			}
		}
		if !isSpread(argument.Kind) {
			continue
		}
		t := e.Arena.Expr(m.Expr).Ty
		if t == 0 {
			continue
		}
		if t.Kind() != sema.KFlexible && ctx.Types().CanBeNull(t, false) {
			r.Report(source, "SPREAD_OF_NULLABLE")
		}
	}
}
