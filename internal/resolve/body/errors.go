package body

// Diagnostics of resolved bodies: the error-node part of ErrorNodeDiagnosticCollectorComponent.kt
// and the body-resolution ConeDiagnostics of coneDiagnosticToFirDiagnostic.kt from the Kotlin
// project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
// Apache License 2.0). Modified: translated to Go.
//
// Error references, error resolved qualifiers, this references with a diagnostic and error type
// refs of resolved bodies are reported. Diagnostics of call resolution arrive as ConeCall with
// their factory computed by the calls package.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// simpleFactory is ConeSimpleDiagnostic.getFactory.
func simpleFactory(kind DiagnosticKind) string {
	switch kind {
	case DkReturnNotAllowed:
		return "RETURN_NOT_ALLOWED"
	case DkNotAFunctionLabel:
		return "NOT_A_FUNCTION_LABEL"
	case DkUnresolvedLabel:
		return "UNRESOLVED_LABEL"
	case DkAmbiguousLabel:
		return "AMBIGUOUS_LABEL"
	case DkLabelNameClash:
		return "LABEL_NAME_CLASH"
	case DkNoThis:
		return "NO_THIS"
	case DkIllegalConstExpression:
		return "ILLEGAL_CONST_EXPRESSION"
	case DkIllegalUnderscore:
		return "ILLEGAL_UNDERSCORE"
	case DkDeserializationError:
		return "DESERIALIZATION_ERROR"
	case DkInferenceError:
		return "INFERENCE_ERROR"
	case DkRecursionInImplicitTypes:
		return "RECURSION_IN_IMPLICIT_TYPES"
	case DkJava:
		return "ERROR_FROM_JAVA_RESOLUTION"
	case DkSuperNotAllowed:
		return "SUPER_IS_NOT_AN_EXPRESSION"
	case DkExpressionExpected:
		return "EXPRESSION_EXPECTED"
	case DkJumpOutsideLoop:
		return "BREAK_OR_CONTINUE_OUTSIDE_A_LOOP"
	case DkNotLoopLabel:
		return "NOT_A_LOOP_LABEL"
	case DkVariableExpected:
		return "VARIABLE_EXPECTED"
	case DkValueParameterWithNoTypeAnnotation:
		return "VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE"
	case DkIllegalProjectionUsage:
		return "ILLEGAL_PROJECTION_USAGE"
	case DkMissingStdlibClass:
		return "MISSING_STDLIB_CLASS"
	case DkLoopInSupertype:
		return "CYCLIC_INHERITANCE_HIERARCHY"
	case DkIllegalSelector:
		return "ILLEGAL_SELECTOR"
	case DkNoReceiverAllowed:
		return "NO_RECEIVER_ALLOWED"
	case DkIsEnumEntry:
		return "IS_ENUM_ENTRY"
	case DkEnumEntryAsType:
		return "ENUM_ENTRY_AS_TYPE"
	case DkNotASupertype:
		return "NOT_A_SUPERTYPE"
	case DkSuperNotAvailable:
		return "SUPER_NOT_AVAILABLE"
	}
	// UnresolvedSupertype, UnresolvedExpandedType, Other.
	return "OTHER_ERROR"
}

// errorExpressionFactory is ErrorNodeDiagnosticCollectorComponent.visitErrorExpression for the
// diagnostics of raw FIR error expressions (ConeSyntaxDiagnostic is reported by the parser). Not
// reported: kinds whose error expressions kestrel creates elsewhere or whose factory depends on the
// element type (ExpressionExpected), ConeNotAnnotationContainer (FirAnnotationExpressionChecker)
// and kestrel-internal Other nodes ("": none).
func errorExpressionFactory(kind hir.DiagnosticKind) string {
	switch kind {
	case hir.DiagUnderscoreIsReserved:
		return "UNDERSCORE_IS_RESERVED"
	case hir.DiagMultipleLabelsAreForbidden:
		return "MULTIPLE_LABELS_ARE_FORBIDDEN"
	case hir.DiagIntLiteralOutOfRange:
		return "INT_LITERAL_OUT_OF_RANGE"
	case hir.DiagIntLiteralWithLeadingZeros:
		return "INT_LITERAL_WITH_LEADING_ZEROS"
	case hir.DiagFloatLiteralOutOfRange:
		return "FLOAT_LITERAL_OUT_OF_RANGE"
	case hir.DiagWrongLongSuffix:
		return "WRONG_LONG_SUFFIX"
	case hir.DiagUnsignedNumbersAreNotPresent:
		return "UNSIGNED_LITERAL_WITHOUT_DECLARATIONS_ON_CLASSPATH"
	case hir.DiagIllegalConstExpression:
		return "ILLEGAL_CONST_EXPRESSION"
	case hir.DiagIllegalUnderscore:
		return "ILLEGAL_UNDERSCORE"
	case hir.DiagIncorrectCharacterLiteral:
		return "INCORRECT_CHARACTER_LITERAL"
	case hir.DiagEmptyCharacterLiteral:
		return "EMPTY_CHARACTER_LITERAL"
	case hir.DiagTooManyCharactersInCharacterLiteral:
		return "TOO_MANY_CHARACTERS_IN_CHARACTER_LITERAL"
	case hir.DiagIllegalEscape:
		return "ILLEGAL_ESCAPE"
	case hir.DiagUnsupportedClassLiteralsWithEmptyLhs:
		return "UNSUPPORTED_CLASS_LITERALS_WITH_EMPTY_LHS"
	case hir.DiagIllegalSelector:
		// checkSelectorInvariant: a selector that is neither a name nor a call.
		return "ILLEGAL_SELECTOR"
	case hir.DiagNoReceiverAllowed:
		return "NO_RECEIVER_ALLOWED"
	}
	return ""
}

// withFactoryPositioning: the positioning strategy of a factory
// (KtDiagnosticFactory.positioningStrategy) when the diagnostic was created with the default one.
func withFactoryPositioning(d resolver.Diagnostic) resolver.Diagnostic {
	if d.Positioning.Kind == resolver.PositionDefault {
		if f, ok := resolver.FindFactory(d.Factory); ok {
			d.Positioning = f.Positioning
		}
	}
	return d
}

func errorAt(file sema.FileId, source sema.Source, factory string, args ...string) resolver.Diagnostic {
	return withFactoryPositioning(resolver.Diagnostic{File: file, Source: source, Factory: factory, Args: args, Severity: resolver.SeverityError})
}

// ConeToDiagnostic is ConeDiagnostic.toFirDiagnostics(session, source) for the diagnostics body
// resolution creates (false: not reported, or reported by checkers).
func ConeToDiagnostic(file sema.FileId, source sema.Source, d *ConeDiagnostic) (resolver.Diagnostic, bool) {
	// reportFirDiagnostic: nothing on the implicit super() call of a secondary constructor
	// (FirCommonConstructorDelegationIssuesChecker reports EXPLICIT_DELEGATION_CALL_REQUIRED).
	if source.IsDesugared(sema.DImplicitConstructor) {
		return resolver.Diagnostic{}, false
	}
	x, ok := coneToDiagnosticDefaultPositioning(file, source, d)
	if !ok {
		return x, false
	}
	return withFactoryPositioning(x), true
}

// ConeToDiagnostics appends ConeToDiagnostic and the extra diagnostics of a call's diagnostic:
// everything toFirDiagnostics reports for an error node.
func ConeToDiagnostics(file sema.FileId, source sema.Source, d *ConeDiagnostic, out []resolver.Diagnostic) []resolver.Diagnostic {
	if x, ok := ConeToDiagnostic(file, source, d); ok {
		out = append(out, x)
	}
	if d.Kind == ConeCall {
		out = append(out, d.Call.ExtraDiagnostics...)
	}
	return out
}

func coneToDiagnosticDefaultPositioning(file sema.FileId, source sema.Source, d *ConeDiagnostic) (resolver.Diagnostic, bool) {
	mk := func(factory string, args []string, severity resolver.Severity) (resolver.Diagnostic, bool) {
		return resolver.Diagnostic{File: file, Source: source, Factory: factory, Args: args, Severity: severity}, true
	}
	switch d.Kind {
	case ConeSimple:
		severity := resolver.SeverityError
		if d.Simple == DkLabelNameClash {
			severity = resolver.SeverityWarning
		}
		return mk(simpleFactory(d.Simple), nil, severity)
	case ConeAmbiguousSuper:
		args := make([]string, len(d.Types))
		for i, t := range d.Types {
			args[i] = sema.RenderType(t)
		}
		return mk("AMBIGUOUS_SUPER", args, resolver.SeverityError)
	case ConeInstanceAccessBeforeSuperCall:
		return mk("INSTANCE_ACCESS_BEFORE_SUPER_CALL", []string{d.Reason}, resolver.SeverityError)
	case ConeInaccessibleOuterClass:
		return mk("INACCESSIBLE_OUTER_CLASS_RECEIVER", []string{d.ClassSym.ClassId().String()}, resolver.SeverityError)
	case ConeLocalVariableNoTypeOrInitializer:
		if d.Callable.Kind() == sema.CallableLocalVariable {
			return mk("VARIABLE_WITH_NO_TYPE_NO_INITIALIZER", nil, resolver.SeverityError)
		}
	case ConeCall:
		c := d.Call
		s := source
		if c.HasSource {
			s = c.Source
		}
		return resolver.Diagnostic{File: file, Source: s, Positioning: c.Positioning, Factory: c.Factory, Args: append([]string(nil), c.Args...), Severity: c.Severity, Repeat: c.Repeat}, true
	case ConeNoTypeArgumentsOnRhs:
		return mk("NO_TYPE_ARGUMENTS_ON_RHS", []string{itoa(d.Expected), d.Reason}, resolver.SeverityError)
	case ConeCannotInferValueParameterTypeKind:
		// The only sources of these cone diagnostics are this references (THIS_EXPRESSION).
		if d.TopLevelLambda {
			return mk("VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE", nil, resolver.SeverityError)
		}
		return mk("CANNOT_INFER_RECEIVER_PARAMETER_TYPE", nil, resolver.SeverityError)
	case ConeCannotInferReceiverParameterTypeKind:
		return mk("CANNOT_INFER_RECEIVER_PARAMETER_TYPE", nil, resolver.SeverityError)
	case ConeCannotInferTypeParameterTypeKind:
		return mk("CANNOT_INFER_PARAMETER_TYPE", []string{d.Param.Name().String()}, resolver.SeverityError)
	}
	// ConeUnsupported created by kestrel for constructs whose resolution is not ported, and the
	// diagnostics reported by checkers.
	return resolver.Diagnostic{}, false
}

func itoa(n int) string {
	if n == 0 {
		return "0"
	}
	neg := n < 0
	if neg {
		n = -n
	}
	var buf [20]byte
	i := len(buf)
	for n > 0 {
		i--
		buf[i] = byte('0' + n%10)
		n /= 10
	}
	if neg {
		i--
		buf[i] = '-'
	}
	return string(buf[i:])
}

func srcOr(s sema.Source, fallback sema.Source) sema.Source {
	if s.Src.IsNone() {
		return fallback
	}
	return s
}

// BodyDiagnostics appends the diagnostics of one resolved body (error nodes reachable from its
// root).
func BodyDiagnostics(file sema.FileId, b *ResolvedBody, out []resolver.Diagnostic) []resolver.Diagnostic {
	start := len(out)
	defer func() {
		if b.DiagnosticRepeat != 0 {
			for i := start; i < len(out); i++ {
				out[i].Repeat += b.DiagnosticRepeat
			}
		}
	}()
	out = append(out, b.Diagnostics...)
	report := func(source sema.Source, id hir.ConeDiagnosticId) {
		out = ConeToDiagnostics(file, source, b.Cone(id), out)
	}
	for _, e := range b.TypeRefErrors {
		report(b.Arena.TypeRef(e.TypeRef).Source, e.Diagnostic)
	}
	visit := func(e sema.ExprId) {
		expr := b.Arena.Expr(e)
		var callee *hir.Reference
		switch k := expr.Kind.(type) {
		case *hir.QualifiedAccess:
			callee = &k.Callee
		case *hir.Call:
			callee = &k.Callee
		case *hir.CallableReference:
			callee = &k.Callee
		case *hir.ComponentCall:
			callee = &k.Callee
		case *hir.DelegatedConstructorCall:
			callee = &k.Callee
		case *hir.AnnotationCall:
			if k.Resolved != nil {
				callee = &k.Resolved.Callee
			}
		case *hir.ResolvedQualifierExpr:
			if k.Q.Error != 0 {
				report(expr.Source, k.Q.Error)
			}
			for _, d := range k.Q.NonFatalDiagnostics {
				report(expr.Source, d)
			}
		default:
			if r, ok := b.SyntheticCallees[e]; ok {
				callee = &r
			}
		}
		// If the receiver cannot be resolved, no further problems are reported for the call.
		if callee != nil {
			for _, r := range receiversOf(expr.Kind) {
				if cannotBeResolved(b, r) {
					callee = nil
					break
				}
			}
		}
		if callee != nil {
			switch callee.Kind {
			case hir.RefConeError, hir.RefWithCandidate:
				if callee.Kind == hir.RefConeError || callee.ConeDiagnostic != 0 {
					if !reportedByChecker(b.Cone(callee.ConeDiagnostic), callee.Source) {
						report(srcOr(callee.Source, expr.Source), callee.ConeDiagnostic)
					}
				}
			case hir.RefResolvedError:
				r := callee.ResolvedError
				if !reportedByChecker(b.Cone(r.Diagnostic), r.Source) {
					report(srcOr(r.Source, expr.Source), r.Diagnostic)
				}
			case hir.RefError:
				// visitErrorNamedReference on the raw builder's error callees.
				switch d := callee.Diagnostic; {
				case d == nil:
				case d.Kind == hir.DiagSuperNotAllowed:
					out = append(out, errorAt(file, srcOr(callee.Source, expr.Source), "SUPER_IS_NOT_AN_EXPRESSION"))
				case d.Kind == hir.DiagSyntax:
					// ConeSyntaxDiagnostic: SYNTAX on the call of the reference
					// (callOrAssignmentSource ?: source).
					arg := ""
					if d.Message != "" {
						arg = ": " + d.Message
					}
					out = append(out, resolver.ErrorDiagnostic(file, expr.Source, resolver.Position(resolver.PositionSyntaxError), "SYNTAX", arg))
				}
			case hir.RefBoundThis:
				if t := callee.BoundThis; t.Diagnostic != 0 {
					report(srcOr(t.Source, expr.Source), t.Diagnostic)
				}
			}
		}
		switch k := expr.Kind.(type) {
		case *hir.AnonymousFunctionExpr:
			out = lambdaParameterTypes(file, b, k.Decl, out)
		case *hir.Try:
			for _, c := range k.Catches {
				out = catchParameterType(file, b, c.Parameter, out)
			}
		case *hir.ErrorExpr:
			// reportFirDiagnostic: nothing on a desugared for (FirForLoopChecker), so labels of a
			// for loop are not checked.
			if factory := errorExpressionFactory(k.Diagnostic.Kind); factory != "" && !expr.Source.IsDesugared(sema.DDesugaredForLoop) {
				// ConeDiagnosticWithSource is reported on its own source.
				out = append(out, errorAt(file, srcOr(k.Diagnostic.Source, expr.Source), factory))
			}
		case *hir.QualifiedAccess:
			if k.Resolved != nil {
				for _, d := range k.Resolved.NonFatalDiagnostics {
					report(expr.Source, d)
				}
				out = uninferredTypeArguments(file, k.Callee, k.TypeArguments, k.Resolved, out)
			}
		case *hir.Call:
			if k.Resolved != nil {
				for _, d := range k.Resolved.NonFatalDiagnostics {
					report(expr.Source, d)
				}
				out = uninferredTypeArguments(file, k.Callee, k.TypeArguments, k.Resolved, out)
			}
		case *hir.CallableReference:
			// FirCallableReferenceAccess is a qualified access: its uninferred type arguments too.
			if k.Resolved != nil {
				out = uninferredTypeArguments(file, k.Callee, k.TypeArguments, k.Resolved, out)
			}
		}
	}
	Walk(&b.Arena, b.Root, visit)
	// The annotation calls of this arena (annotations of local declarations, of expressions and of
	// type refs) and their arguments: Walk stops at an annotation call.
	for i := range b.Arena.Exprs {
		id := sema.ExprIdOf(i)
		k, ok := b.Arena.Exprs[i].Kind.(*hir.AnnotationCall)
		if !ok || k.ArgumentsBody != b.Body || k.Resolved == nil || b.AnnotationCall == id {
			continue
		}
		visit(id)
		for _, a := range k.Arguments {
			Walk(&b.Arena, a.Expr, visit)
		}
	}
	// The resolved copy of an annotation call and its arguments after the first (the root).
	if call := b.AnnotationCall; call != 0 {
		visit(call)
		if k, ok := b.Arena.Expr(call).Kind.(*hir.AnnotationCall); ok {
			for i, a := range k.Arguments {
				if i > 0 {
					Walk(&b.Arena, a.Expr, visit)
				}
			}
		}
	}
	return out
}

// uninferredName: toFirResolvedTypeRef makes a type an error type ref by its lower bound; the
// name of the type parameter that could not be inferred ("" with false: none).
func uninferredName(t sema.TypeId) (string, bool) {
	l := t.LowerBoundIfFlexible()
	if l.Kind() != sema.KError {
		return "", false
	}
	e := l.Data().Error()
	if (e.Tag == sema.ErrUninferred || e.Tag == sema.ErrCannotInferTypeParameterType) && e.Param != 0 {
		return e.Param.Name().String(), true
	}
	return "", false
}

// lambdaParameterTypes is visitErrorTypeRef on the implicit type refs of a lambda's receiver and
// value parameters: types that could not be inferred before the lambda was analyzed
// (ConeCannotInferValueParameterType) and variables of type parameters fixed without information
// (ConeCannotInferTypeParameterType), converted by toFirDiagnostics.
func lambdaParameterTypes(file sema.FileId, b *ResolvedBody, lambda sema.DeclId, out []resolver.Diagnostic) []resolver.Diagnostic {
	decl := b.Arena.Decl(lambda)
	f, ok := decl.Kind.(*hir.AnonymousFunctionDecl)
	if !ok {
		return out
	}
	for _, p := range f.ValueParameters {
		parameter := b.Arena.Decl(p)
		vp, ok := parameter.Kind.(*hir.ValueParameterDecl)
		if !ok {
			continue
		}
		// A declared type is reported where it is resolved.
		switch b.Arena.TypeRef(vp.TypeRef).Kind.(type) {
		case *hir.ImplicitTypeRef, *hir.ResolvedTypeRef:
		default:
			continue
		}
		i := p.Idx()
		if i >= len(b.DeclSymbols) || b.DeclSymbols[i].Kind != LocalCallable {
			continue
		}
		t, ok := b.DeclSymbols[i].Callable.Data().ReturnType.Get()
		if !ok {
			continue
		}
		if name, ok := uninferredName(t); ok {
			out = append(out, errorAt(file, parameter.Source, "CANNOT_INFER_PARAMETER_TYPE", name))
			continue
		}
		l := t.LowerBoundIfFlexible()
		if l.Kind() != sema.KError {
			continue
		}
		e := l.Data().Error()
		if e.Tag == sema.ErrSyntax {
			out = syntaxErrorOfType(file, parameter.Source, t, out)
			continue
		}
		if e.Tag != sema.ErrCannotInferValueParameterType {
			continue
		}
		if e.TopLevelLambda {
			out = append(out, errorAt(file, parameter.Source, "VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE"))
			continue
		}
		// this.valueParameter ?: valueParameter?.symbol: the parameter of the diagnostic, else
		// the one that has the type.
		n := e.Name
		if n == 0 {
			n = parameter.Name
		}
		if n.IsSpecial() {
			out = append(out, errorAt(file, parameter.Source, "CANNOT_INFER_IT_PARAMETER_TYPE"))
		} else {
			out = append(out, errorAt(file, parameter.Source, "CANNOT_INFER_VALUE_PARAMETER_TYPE", n.String()))
		}
	}
	return out
}

// lambdaReceiverTypeDiagnostic is visitErrorTypeRef on the implicit receiver type ref of a lambda
// (its source is the lambda's): the receiver type the lambda was analyzed with, which the results
// writer only substitutes (FirCallCompletionResultsWriterTransformer.transformAnonymousFunction),
// so an error type stays the one of the analysis.
func lambdaReceiverTypeDiagnostic(file sema.FileId, source sema.Source, t sema.TypeId) (resolver.Diagnostic, bool) {
	if name, ok := uninferredName(t); ok {
		return errorAt(file, source, "CANNOT_INFER_PARAMETER_TYPE", name), true
	}
	l := t.LowerBoundIfFlexible()
	if l.Kind() != sema.KError {
		return resolver.Diagnostic{}, false
	}
	switch e := l.Data().Error(); {
	case e.Tag == sema.ErrOther && e.Text == calls.CannotInferReceiverParameterType:
		return errorAt(file, source, "CANNOT_INFER_RECEIVER_PARAMETER_TYPE"), true
	case e.Tag == sema.ErrCannotInferValueParameterType:
		// ConeCannotInferValueParameterType of a receiver type variable fixed without
		// information: the type ref has no value parameter.
		switch {
		case e.TopLevelLambda:
			return errorAt(file, source, "VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE"), true
		case e.Name == 0 || e.Name.IsSpecial():
			return errorAt(file, source, "CANNOT_INFER_IT_PARAMETER_TYPE"), true
		default:
			return errorAt(file, source, "CANNOT_INFER_VALUE_PARAMETER_TYPE", e.Name.String()), true
		}
	}
	return resolver.Diagnostic{}, false
}

// syntaxErrorOfType is visitErrorTypeRef on the implicit type ref of a lambda parameter resolved to
// an error type with a ConeSyntaxDiagnostic (toFirResolvedTypeRef keeps the diagnostic).
func syntaxErrorOfType(file sema.FileId, source sema.Source, t sema.TypeId, out []resolver.Diagnostic) []resolver.Diagnostic {
	if d, ok := syntaxErrorDiagnostic(file, source, t); ok {
		return append(out, d)
	}
	return out
}

func syntaxErrorDiagnostic(file sema.FileId, source sema.Source, t sema.TypeId) (resolver.Diagnostic, bool) {
	l := t.LowerBoundIfFlexible()
	if l.Kind() != sema.KError {
		return resolver.Diagnostic{}, false
	}
	e := l.Data().Error()
	if e.Tag != sema.ErrSyntax {
		return resolver.Diagnostic{}, false
	}
	arg := ""
	if e.Text != "" {
		arg = ": " + e.Text
	}
	return resolver.ErrorDiagnostic(file, source, resolver.Position(resolver.PositionSyntaxError), "SYNTAX", arg), true
}

// catchParameterType is visitErrorTypeRef on the type ref of a catch parameter without a type
// (the raw builder's createNoTypeForParameterTypeRef).
func catchParameterType(file sema.FileId, b *ResolvedBody, parameter sema.DeclId, out []resolver.Diagnostic) []resolver.Diagnostic {
	p, ok := b.Arena.Decl(parameter).Kind.(*hir.PropertyDecl)
	if !ok {
		return out
	}
	typeRef := b.Arena.TypeRef(p.ReturnType)
	if k, ok := typeRef.Kind.(*hir.ErrorTypeRef); ok && k.Diagnostic.Kind == hir.DiagValueParameterWithNoTypeAnnotation {
		out = append(out, errorAt(file, typeRef.Source, "VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE"))
	}
	return out
}

// reportedByChecker: a checker reports the diagnostic of an erroneous callee reference on
// source instead of the error-node collector (processErrorReference / reportFirDiagnostic).
func reportedByChecker(d *ConeDiagnostic, source sema.Source) bool {
	if d.Kind != ConeCall {
		return false
	}
	c := d.Call
	switch {
	case c.Delegate != nil && IsDelegatedPropertyAccessor(source):
		// FirDelegatedPropertyChecker.
		return true
	case IsConventionCallSource(source):
		// FirForLoopChecker, FirDestructuringDeclarationChecker.
		return true
	case source.IsDesugared(sema.DArrayAccessNameReference):
		// Already reported in FirConventionFunctionCallChecker (NO_GET_METHOD / NO_SET_METHOD).
		return c.IsUnresolvedName
	case source.Kind == sema.SrcDesugared && source.D.Base() == sema.DDesugaredIncrementOrDecrement:
		// Prefix inc/dec on an array access has two calls to get: nothing for the second one.
		_, _, element := source.D.IncDecParts()
		return element == sema.IncDecSecondGetReference
	}
	return false
}

// receiversOf are the explicit, dispatch and extension receivers of a qualified access.
func receiversOf(kind hir.ExprKind) []sema.ExprId {
	var explicit sema.ExprId
	var resolved *hir.ResolvedAccess
	switch k := kind.(type) {
	case *hir.QualifiedAccess:
		explicit, resolved = k.ExplicitReceiver, k.Resolved
	case *hir.Call:
		explicit, resolved = k.ExplicitReceiver, k.Resolved
	case *hir.CallableReference:
		// FirCallableReferenceAccess is a FirQualifiedAccessExpression (Unresolved::foo).
		explicit = k.ExplicitReceiver
	}
	var out []sema.ExprId
	if explicit != 0 {
		out = append(out, explicit)
	}
	if resolved != nil {
		if resolved.DispatchReceiver != 0 {
			out = append(out, resolved.DispatchReceiver)
		}
		if resolved.ExtensionReceiver != 0 {
			out = append(out, resolved.ExtensionReceiver)
		}
	}
	return out
}

// cannotBeResolved is ErrorNodeDiagnosticCollectorComponent.cannotBeResolved: the receiver has
// an error type whose diagnostic is an unresolved name, an access before the super call, an
// ambiguous or unavailable super, or an unresolved label. The type carries it (ErrCannotBeResolved,
// also through the variables it initializes); the error types of this, super and the subject of a
// safe call do not, so the receiver's own reference is looked at for them.
func cannotBeResolved(b *ResolvedBody, receiver sema.ExprId) bool {
	e := b.Arena.Expr(receiver)
	if e.Ty == 0 {
		return false
	}
	ty := e.Ty.LowerBoundIfFlexible()
	if ty.Kind() != sema.KError {
		return false
	}
	if ty.Data().Error().Tag == sema.ErrCannotBeResolved {
		return true
	}
	makes := func(d hir.ConeDiagnosticId) bool { return d != 0 && b.Cone(d).MakesReceiverUnresolvable() }
	switch k := e.Kind.(type) {
	case *hir.CheckedSafeCallSubject:
		// The subject of a?.b has the type of a made not-null, which keeps its diagnostic.
		return cannotBeResolved(b, k.OriginalReceiver)
	case *hir.QualifiedAccess:
		return calleeMakesReceiverUnresolvable(b, &k.Callee, makes)
	case *hir.Call:
		return calleeMakesReceiverUnresolvable(b, &k.Callee, makes)
	}
	return false
}

// calleeMakesReceiverUnresolvable: the type of an erroneous access is the error type of its
// reference's diagnostic.
func calleeMakesReceiverUnresolvable(b *ResolvedBody, callee *hir.Reference, makes func(hir.ConeDiagnosticId) bool) bool {
	switch callee.Kind {
	case hir.RefConeError, hir.RefWithCandidate:
		return makes(callee.ConeDiagnostic)
	case hir.RefResolvedError:
		return makes(callee.ResolvedError.Diagnostic)
	case hir.RefBoundThis:
		return makes(callee.BoundThis.Diagnostic)
	case hir.RefSuper:
		// The type of super carries the diagnostic of its super type ref.
		for _, e := range b.TypeRefErrors {
			if e.TypeRef == callee.SuperType && makes(e.Diagnostic) {
				return true
			}
		}
	}
	return false
}

// uninferredTypeArguments is CANNOT_INFER_PARAMETER_TYPE on the type arguments the completion
// results writer stored as error types (computeTypeArguments: ConeCannotInferTypeParameterType
// of type variables fixed without information), on the explicit type argument or the callee (the
// fake ImplicitTypeArgument source).
func uninferredTypeArguments(file sema.FileId, callee hir.Reference, explicit []hir.TypeProjectionRef, access *hir.ResolvedAccess, out []resolver.Diagnostic) []resolver.Diagnostic {
	// computeTypeArguments keeps the explicit type arguments past those of the candidate: a
	// placeholder among them is an error type ref ("Unmapped placeholder type argument").
	for i := len(access.TypeArguments); i < len(explicit); i++ {
		if explicit[i].Kind == hir.ProjPlaceholder && !explicit[i].Source.Src.IsNone() {
			out = append(out, errorAt(file, explicit[i].Source, "OTHER_ERROR"))
		}
	}
	var calleeSource sema.Source
	var symbol sema.CallableSymbol
	switch callee.Kind {
	case hir.RefResolvedNamed:
		calleeSource = callee.Source
		if callee.ResolvedSymbol.Kind == hir.SymCallable {
			symbol = callee.ResolvedSymbol.Callable
		}
	case hir.RefResolvedError:
		calleeSource = callee.ResolvedError.Source
		if callee.ResolvedError.Symbol.Kind == hir.SymCallable {
			symbol = callee.ResolvedError.Symbol.Callable
		}
	case hir.RefWithCandidate:
		calleeSource = callee.Source
	default:
		return out
	}
	for i, projection := range access.TypeArguments {
		if projection.Kind == sema.ProjStar {
			continue
		}
		t := projection.Type.LowerBoundIfFlexible()
		if t.Kind() != sema.KError || t.Data().Error().Tag != sema.ErrUninferred {
			continue
		}
		source := calleeSource
		if i < len(explicit) {
			source = explicit[i].Source
		}
		name := ""
		if symbol != 0 {
			if tps := symbol.Data().TypeParameters; i < len(tps) {
				name = tps[i].Name().String()
			}
		}
		out = append(out, resolver.Diagnostic{File: file, Source: source, Factory: "CANNOT_INFER_PARAMETER_TYPE", Args: []string{name}, Severity: resolver.SeverityError})
	}
	return out
}
