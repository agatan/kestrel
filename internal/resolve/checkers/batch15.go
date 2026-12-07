package checkers

// Ports of crates/kestrel_resolve/src/checkers/{declaration/operator_modifier,
// declaration/companion_extension, expression/collection_literal} (kotlinc 2.4.21
// FirOperatorModifierChecker, FirCompanionExtensionChecker,
// FirUnsupportedCollectionLiteralWithArrayLiteralResolutionChecker).

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/operators"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// containingClassScope is operators.ClassScope over the unsubstituted scope of the class.
type containingClassScope struct {
	class          sema.ClassId
	isRegularClass bool
	scope          memberscope.TypeScope
}

func (c *containingClassScope) Class() sema.ClassId  { return c.class }
func (c *containingClassScope) IsRegularClass() bool { return c.isRegularClass }
func (c *containingClassScope) OverridesEqualsOfAny(f sema.CallableSymbol) bool {
	any := sema.StandardClassIDs().Any
	memberscope.Prewarm(c.scope, memberscope.OverriddenFunction, f.Name())
	return memberscope.AnyOverriddenOf(c.scope, memberscope.OverriddenFunction, f, func(o sema.CallableSymbol) bool {
		return memberscope.ContainingClassLookupTag(o) == any
	})
}

// operatorModifierChecker is FirOperatorModifierChecker.
func operatorModifierChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if !d.Decl.Modifiers.Has(hir.ModOperator) {
		return
	}
	var result operators.Result
	var diagnostic *operators.Diagnostic
	switch d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		f, ok := d.Callable()
		if !ok {
			return
		}
		dispatchClass := f.Data().DispatchClass
		class, hasClass := ctx.ContainingClass()
		if hasClass && class.Symbol.Class.Data().ClassId != dispatchClass {
			hasClass = false
		}
		var scope operators.ClassScope
		var dispatchReceiver sema.TypeId
		if hasClass {
			s := class.Symbol.Class
			k, isClass := class.Decl.Kind.(*hir.ClassDecl)
			isRegular := isClass && !k.IsAnonymousObject
			if isRegular || !ctx.Settings.CompilerBefore(2, 4, 20) {
				if phase := ctx.Bodies.Phase(); phase != nil {
					scope = &containingClassScope{s.Data().ClassId, isRegular, phase.ScopeSession(ctx.Session).UnsubstitutedScope(s)}
				}
			}
			dispatchReceiver = f.Data().DispatchReceiverType
			if dispatchReceiver == 0 {
				dispatchReceiver = memberscope.DefaultType(s)
			}
		}
		result, diagnostic = operators.Check(ctx.Types(), f, dispatchReceiver, scope)
	case *hir.AnonymousFunctionDecl:
		r.Report(d.Decl.Source, "INAPPLICABLE_OPERATOR_MODIFIER", "anonymous function")
		return
	default:
		return
	}
	switch result {
	case operators.IllegalFunctionName:
		r.Report(d.Decl.Source, "INAPPLICABLE_OPERATOR_MODIFIER", "illegal function name")
	case operators.IllegalSignature:
		reportOperatorDiagnostic(ctx, d, diagnostic, r)
	}
}

// reportOperatorDiagnostic is mapOperatorDiagnostic.
func reportOperatorDiagnostic(ctx *Context, d *DeclNode, e *operators.Diagnostic, r *Reporter) {
	source := d.Decl.Source
	switch e.Kind {
	case operators.IllegalOperatorDiagnostic:
		if e.HasDeprecatingFeature && !ctx.Language().Supports(e.DeprecatingFeature) {
			r.Report(source, "INAPPLICABLE_OPERATOR_MODIFIER_WARNING", e.Message, deprecationWarningSuffix(e.DeprecatingFeature))
			return
		}
		r.Report(source, "INAPPLICABLE_OPERATOR_MODIFIER", e.Message)
	case operators.Unsupported:
		if modifier, ok := modifierKeyword(ctx, d.Decl.Source, syntax.OPERATOR_KEYWORD); ok {
			r.Report(modifier, "UNSUPPORTED_FEATURE", unsupportedFeatureMessage(e.Feature))
		}
	case operators.ReturnTypeMismatchWithOuterClass:
		switch {
		case e.DueToNullability:
			r.Report(source, "NULLABLE_RETURN_TYPE_OF_OPERATOR_OF")
		case e.DueToFlexibility:
			r.Report(source, "POTENTIALLY_NULLABLE_RETURN_TYPE_OF_OPERATOR_OF")
		default:
			r.Report(source, "RETURN_TYPE_MISMATCH_OF_OPERATOR_OF", e.Outer.ShortName().String())
		}
	}
}

// modifierKeyword is the keyword of kind in the declaration's modifier list.
func modifierKeyword(ctx *Context, source hir.Source, kind syntax.Kind) (hir.Source, bool) {
	if source.Src.IsNone() || ctx.Tree == nil {
		return hir.Source{}, false
	}
	list, ok := firstChildNode(ctx.Tree, syntax.NodeID(source.Src), func(k syntax.Kind) bool { return k == syntax.MODIFIER_LIST })
	if !ok {
		return hir.Source{}, false
	}
	keyword, ok := firstChildNode(ctx.Tree, list, func(k syntax.Kind) bool { return k == kind })
	if !ok {
		return hir.Source{}, false
	}
	return sema.RealSource(sema.Src(keyword)), true
}

type featureInfo struct {
	name, since, issue string
}

// featureInfoOf is the LanguageFeature metadata used by the renderers of the features the
// checkers report.
func featureInfoOf(f ts.LanguageFeature) featureInfo {
	switch f {
	case ts.ForbidGetSetValueWithTooManyParameters:
		return featureInfo{"ForbidGetSetValueWithTooManyParameters", "2.4", "KTLC-289"}
	case ts.ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects:
		return featureInfo{"ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects", "2.5", "KT-86143"}
	case ts.CollectionLiterals:
		return featureInfo{"CollectionLiterals", "", "KT-80489"}
	case ts.CompanionBlocksAndExtensions:
		return featureInfo{"CompanionBlocksAndExtensions", "", "KT-11968"}
	case ts.NameBasedDestructuring:
		return featureInfo{"NameBasedDestructuring", "2.5", "KT-19627"}
	case ts.ExplicitContextArguments:
		return featureInfo{"ExplicitContextArguments", "2.5", "KT-81684"}
	case ts.DontMakeExplicitNullableJavaTypeArgumentsFlexible:
		return featureInfo{"DontMakeExplicitNullableJavaTypeArgumentsFlexible", "2.4", "KTLC-284"}
	}
	panic(fmt.Sprintf("checkers: no renderer metadata for %v", f))
}

func enablingArgument(f ts.LanguageFeature) string {
	switch f {
	case ts.CollectionLiterals:
		return "-Xcollection-literals"
	case ts.CompanionBlocksAndExtensions:
		return "-Xcompanion-blocks-and-extensions"
	}
	return ""
}

// deprecationWarningSuffix is FirDiagnosticRenderers.DEPRECATING_FEATURE.
func deprecationWarningSuffix(f ts.LanguageFeature) string {
	info := featureInfoOf(f)
	version := "in a future release"
	if info.since != "" {
		version = "in language version " + info.since
	}
	return fmt.Sprintf("This will become an error %s. See https://youtrack.jetbrains.com/issue/%s.", version, info.issue)
}

// unsupportedFeatureMessage is LanguageFeatureMessageRenderer(UNSUPPORTED).
func unsupportedFeatureMessage(f ts.LanguageFeature) string {
	info := featureInfoOf(f)
	return unsupportedFeatureMessageOf(info.name, info.since, enablingArgument(f))
}

// unsupportedFeatureMessageOf renders the message of an upstream feature by name, sinceVersion
// ("" none) and its own compiler argument ("" none).
func unsupportedFeatureMessageOf(name, since, argument string) string {
	var presentable strings.Builder
	for _, c := range name {
		if c >= 'A' && c <= 'Z' {
			if presentable.Len() > 0 {
				presentable.WriteByte(' ')
			}
			c += 'a' - 'A'
		}
		presentable.WriteRune(c)
	}
	if since != "" {
		return fmt.Sprintf("The feature \"%s\" is only available since language version %s", presentable.String(), since)
	}
	if argument == "" {
		argument = "-XXLanguage:+" + name
	}
	return fmt.Sprintf("The feature \"%s\" is experimental and should be enabled explicitly. This can be done by supplying the compiler argument '%s', but note that no stability guarantees are provided.", presentable.String(), argument)
}

// companionExtensionChecker is FirCompanionExtensionChecker.
func companionExtensionChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if !isCompanionExtension(d.Decl) {
		return
	}
	if !ctx.Language().Supports(ts.CompanionBlocksAndExtensions) {
		if keyword, ok := modifierKeyword(ctx, d.Decl.Source, syntax.COMPANION_KEYWORD); ok {
			r.Report(keyword, "UNSUPPORTED_FEATURE", unsupportedFeatureMessage(ts.CompanionBlocksAndExtensions))
		}
	}
	if d.Decl.Modifiers.Has(hir.ModOperator) && d.Decl.Name.String() != "invoke" {
		r.Report(d.Decl.Source, "INAPPLICABLE_OPERATOR_MODIFIER", "companion extension")
	}
	var receiver *hir.ReceiverParameter
	switch k := d.Decl.Kind.(type) {
	case *hir.FunctionDecl:
		receiver = k.Receiver
	case *hir.PropertyDecl:
		receiver = k.Receiver
	}
	if receiver == nil {
		return
	}
	typeRef := d.Arena.TypeRef(receiver.TypeRef)
	for _, a := range receiver.Annotations {
		r.Report(d.Arena.Expr(a).Source, "COMPANION_EXTENSION_RECEIVER_ANNOTATED")
	}
	for _, a := range typeRef.Annotations {
		r.Report(d.Arena.Expr(a).Source, "COMPANION_EXTENSION_RECEIVER_ANNOTATED")
	}
	s := ctx.SymbolOf(d.Arena, d.Id)
	if s.Kind != resolver.DeclCallable {
		return
	}
	sig, ok := s.Callable.Data().Signature.Get()
	if !ok || sig == nil || sig.Receiver == 0 {
		return
	}
	receiverType := sig.Receiver
	if len(receiverType.TypeArguments()) > 0 {
		r.Report(typeRef.Source, "COMPANION_EXTENSION_RECEIVER_WITH_TYPE_ARGUMENTS", renderType(receiverType))
	}
	if receiverType.IsMarkedNullable() {
		r.Report(typeRef.Source, "COMPANION_EXTENSION_NULLABLE_RECEIVER")
	}
	expanded := fullyExpanded(ctx, receiverType.LowerBoundIfFlexible())
	if expanded.Kind() == sema.KTypeParameter {
		r.Report(typeRef.Source, "COMPANION_EXTENSION_RECEIVER_IS_TYPE_PARAMETER", renderType(receiverType))
	} else if id := expanded.ClassId(); id != 0 {
		if c, ok := ctx.classLike(id); ok {
			if k, ok := ctx.R.ClassKind(c); ok && k == sema.KindObject {
				r.Report(typeRef.Source, "COMPANION_EXTENSION_RECEIVER_IS_OBJECT", renderType(receiverType))
			}
		}
	}
}

type containingCallKind uint8

const (
	callKindNotFound containingCallKind = iota
	callKindFunctionReturningAnnotation
	callKindAnnotation
)

// unsupportedCollectionLiteralChecker is FirUnsupportedCollectionLiteralWithArrayLiteralResolutionChecker.
func unsupportedCollectionLiteralChecker(ctx *Context, e *ExprNode, r *Reporter) {
	if _, ok := e.Expr.Kind.(*hir.CollectionLiteral); !ok {
		return
	}
	if ctx.Language().Supports(ts.CollectionLiterals) || supports(ctx, FeatureCollectionLiteralsBasedAnnotationResolution) {
		return
	}
	if isInsideAnnotationConstructor(ctx) {
		return
	}
	factory := resolver.ChooseDeprecationFactory("UNSUPPORTED_ARRAY_LITERAL_OUTSIDE_OF_ANNOTATION", ctx.Language())
	forbidden := strings.HasSuffix(factory.Name, "_ERROR")
	forceError := false
	switch collectionLiteralCallKind(ctx, e) {
	case callKindAnnotation:
		return
	case callKindFunctionReturningAnnotation:
		if !forbidden {
			return
		}
	case callKindNotFound:
		forceError = true
	}
	name := factory.Name
	if forceError {
		name = "UNSUPPORTED_ARRAY_LITERAL_OUTSIDE_OF_ANNOTATION_ERROR"
	}
	r.Report(e.Expr.Source, name)
	r.Report(e.Expr.Source, "UNSUPPORTED_FEATURE", unsupportedFeatureMessage(ts.CollectionLiterals))
}

// collectionLiteralCallKind is containingCallKind (KT-81141).
func collectionLiteralCallKind(ctx *Context, e *ExprNode) containingCallKind {
	found := callKindNotFound
	for i := len(ctx.callsOrAssignments) - 1; i >= 0; i-- {
		c := ctx.callsOrAssignments[i]
		var arena Arena
		switch {
		case c.Body == e.Arena.Body:
			arena = e.Arena
		case c.Body == 0:
			arena = Arena{A: &ctx.File.Arena}
		default:
			a, _, ok := ctx.Bodies.Resolved(c.Body)
			if !ok {
				continue
			}
			arena = Arena{A: a, Body: c.Body}
		}
		call := arena.Expr(c.Expr)
		switch call.Kind.(type) {
		case *hir.AnnotationCall:
			return callKindAnnotation
		case *hir.Call:
			if call.Ty != 0 && isAnnotationClassType(ctx, call.Ty) {
				found = callKindFunctionReturningAnnotation
			}
		}
	}
	return found
}

// isInsideAnnotationConstructor: the closest containing constructor constructs an annotation class.
func isInsideAnnotationConstructor(ctx *Context) bool {
	for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		if _, ok := ctx.ContainingDeclarations[i].Decl.Kind.(*hir.ConstructorDecl); ok {
			if i == 0 {
				return false
			}
			k, ok := ctx.ContainingDeclarations[i-1].Decl.Kind.(*hir.ClassDecl)
			return ok && k.ClassKind == sema.KindAnnotationClass
		}
	}
	return false
}

func isAnnotationClassType(ctx *Context, t sema.TypeId) bool {
	id := t.ClassId()
	if id == 0 {
		return false
	}
	c, ok := ctx.classLike(id)
	if !ok {
		return false
	}
	k, ok := ctx.R.ClassKind(c)
	return ok && k == sema.KindAnnotationClass
}

// constPropertyChecker is FirConstPropertyChecker.
func constPropertyChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || !d.Decl.Modifiers.Has(hir.ModConst) {
		return
	}
	if p.IsVar {
		if m, ok := modifierKeyword(ctx, d.Decl.Source, syntax.CONST_KEYWORD); ok {
			r.Report(m, "WRONG_MODIFIER_TARGET", "const", "vars")
		}
	}
	proper := true
	if n := len(ctx.ContainingDeclarations); n > 0 {
		c := ctx.ContainingDeclarations[n-1]
		k, isClass := c.Decl.Kind.(*hir.ClassDecl)
		proper = isClass && !k.IsAnonymousObject && (k.ClassKind == sema.KindObject || c.Decl.Modifiers.Has(hir.ModCompanion))
	}
	if !proper {
		r.Report(d.Decl.Source, "CONST_VAL_NOT_TOP_LEVEL_OR_OBJECT")
		return
	}
	if p.Getter != 0 {
		if gs := d.Arena.Decl(p.Getter).Source; gs.IsReal() {
			r.Report(gs, "CONST_VAL_WITH_GETTER")
			return
		}
	}
	if p.Delegate != nil {
		if e, ok := codeRoot(ctx, d.Arena, *p.Delegate); ok {
			r.Report(e.Expr.Source, "CONST_VAL_WITH_DELEGATE")
		}
		return
	}
	if p.Initializer == nil {
		factory := "CONST_VAL_WITHOUT_INITIALIZER"
		if p.BackingField != 0 {
			if f, ok := d.Arena.Decl(p.BackingField).Kind.(*hir.BackingFieldDecl); ok && !f.IsDefault {
				factory = "CONST_VAL_WITH_EBF"
			}
		}
		r.Report(d.Decl.Source, factory)
		return
	}
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	ty, ok := symbol.Data().ReturnType.Get()
	if !ok {
		return
	}
	expanded := fullyExpanded(ctx, ty)
	if !expanded.IsError() && !canBeUsedForConstVal(expanded) {
		r.Report(d.Decl.Source, "TYPE_CANT_BE_USED_FOR_CONST_VAL", renderType(ty))
		return
	}
	root, ok := codeRoot(ctx, d.Arena, *p.Initializer)
	if !ok || !d.Arena.IsFile() {
		return
	}
	result, ok := evaluateExpression(ctx, root)
	if !ok || result.Evaluated {
		return
	}
	source := result.Source
	if ctx.Settings.CompilerBefore(2, 5, 0) {
		source = root.Expr.Source
	}
	factory := "CONST_VAL_WITH_NON_CONST_INITIALIZER"
	switch result.Failure {
	case failResolutionError:
		return
	case failDivisionByZero:
		r.Report(source, "DIVISION_BY_ZERO")
	case failNotConstValInConstExpression:
		factory = "NON_CONST_VAL_USED_IN_CONSTANT_EXPRESSION"
	case failControlFlowNotSupported:
		factory = "CONST_VAL_WITH_CONTROL_FLOW_IN_INITIALIZER"
	}
	r.Report(source, factory)
}

// canBeUsedForConstVal: non-null primitives, unsigned types and String.
func canBeUsedForConstVal(t sema.TypeId) bool {
	t = t.LowerBoundIfFlexible()
	if t.IsMarkedNullable() {
		return false
	}
	c := t.ClassId()
	return c != 0 && isConstType(c)
}
