package calls

// ConeDiagnostic.toFirDiagnostics of call diagnostics (coneDiagnosticToFirDiagnostic.kt of
// kotlinc 2.4.21, Kotlin project, Apache License 2.0), via the FIR part of
// crates/ktrs_resolve/src/calls/diagnostics.rs.

import (
	"strconv"
	"strings"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/inference"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// CallFirDiagnostic is a FIR diagnostic produced from a call diagnostic.
type CallFirDiagnostic struct {
	Factory     string
	Args        []string
	Positioning resolver.Positioning
	// Source (HasSource false: the error node's).
	Source    sema.Source
	HasSource bool
	Severity  resolver.Severity
	// Repeat is resolver.Diagnostic.Repeat.
	Repeat uint8
	// identity: the symbol and types among the parameters: diagnostics are equal when their
	// parameters are (noneApplicable groups them), and two symbols or types can render alike.
	identitySymbol CandidateSymbol
	identityTypes  []sema.TypeId
}

func (d CallFirDiagnostic) of(s CandidateSymbol) CallFirDiagnostic { d.identitySymbol = s; return d }
func (d CallFirDiagnostic) ofTypes(ts []sema.TypeId) CallFirDiagnostic {
	d.identityTypes = ts
	return d
}

func fd(factory string, source sema.Source, args ...string) CallFirDiagnostic {
	if args == nil {
		args = []string{}
	}
	return CallFirDiagnostic{Factory: factory, Args: args, Source: source, HasSource: true, Severity: resolver.SeverityError}
}

func (d *CallFirDiagnostic) sameReported(o *CallFirDiagnostic) bool {
	return d.Factory == o.Factory && d.Source == o.Source && d.HasSource == o.HasSource && equalStrings(d.Args, o.Args)
}

func (d *CallFirDiagnostic) same(o *CallFirDiagnostic) bool {
	if !d.sameReported(o) || d.Positioning != o.Positioning || d.identitySymbol != o.identitySymbol || len(d.identityTypes) != len(o.identityTypes) {
		return false
	}
	for i := range d.identityTypes {
		if d.identityTypes[i] != o.identityTypes[i] {
			return false
		}
	}
	return true
}

func equalStrings(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

// pushRepeatedFir appends p, numbering it after the equal diagnostics already in ds.
func pushRepeatedFir(ds []CallFirDiagnostic, p CallFirDiagnostic) []CallFirDiagnostic {
	for i := range ds {
		if ds[i].sameReported(&p) {
			p.Repeat++
		}
	}
	return append(ds, p)
}

func pushUniqueFir(ds []CallFirDiagnostic, p CallFirDiagnostic) []CallFirDiagnostic {
	for i := range ds {
		if ds[i].sameReported(&p) {
			return ds
		}
	}
	return append(ds, p)
}

func renderType(t sema.TypeId) string { return resolver.RenderTypeArg(t) }

// RenderSymbol is FirDiagnosticRenderers.SYMBOL of a candidate.
func RenderSymbol(h Host, s CandidateSymbol) string {
	session := h.Session()
	var sym resolver.Sym
	switch s.Kind {
	case SymbolCallable:
		if _, ok := s.Callable.Data().ReturnType.Get(); !ok {
			// Rendered when the diagnostics are collected, with the final return type (R24).
			return resolver.DeferredCallableRendering(session.SessionId, s.Callable)
		}
		sym = resolver.CallableSym(s.Callable)
	case SymbolClass:
		sym = resolver.ClassSym(s.Class)
	case SymbolTypeParameter:
		sym = resolver.TypeParameterSym(s.Param)
	default:
		// Error candidates are FirErrorFunction / FirErrorProperty symbols.
		return "???"
	}
	return resolver.RenderSym(session.Resolver, session.SessionId, sym)
}

// RenderSymbolsOnNextLines is FirDiagnosticRenderers.SYMBOLS_ON_NEXT_LINES.
func RenderSymbolsOnNextLines(h Host, symbols []CandidateSymbol) string {
	var b strings.Builder
	for _, s := range symbols {
		b.WriteString("\n")
		b.WriteString(RenderSymbol(h, s))
	}
	return b.String()
}

// containsErrorTypeForSuppressingAmbiguityError is
// AbstractConeResolutionAtom.containsErrorTypeForSuppressingAmbiguityError.
func containsErrorTypeForSuppressingAmbiguityError(h Host, a *Atom) bool {
	if e, ok := a.Expr.BodyExpr(); ok && a.Wrapper == nil {
		switch h.ExprKind(e).Tag {
		case ExprCollectionLiteral, ExprCallableReference, ExprAnonymousFunction:
			return false
		}
		if _, ok := h.AnonymousFunctionValueParameters(e); ok {
			return false
		}
	}
	return ts.HasError(a.ResolvedType(h))
}

func isTrailingLambdaOnNewLine(h Host, a *Atom) bool {
	e, ok := a.Expr.BodyExpr()
	return ok && h.IsTrailingLambdaOnNewLine(e)
}

func atomSource(h Host, a *Atom, fallback sema.Source) sema.Source {
	if s := a.Source(h); !s.Src.IsNone() {
		return s
	}
	return fallback
}

// ToFirDiagnostics is ConeDiagnostic.toFirDiagnostics(session, source, callOrAssignmentSource)
// for call diagnostics (callSource: HasCallSource false for none).
func ToFirDiagnostics(h Host, d *ConeCallDiagnostic, source sema.Source, callSource sema.Source, hasCallSource bool) []CallFirDiagnostic {
	orSource := func() sema.Source {
		if hasCallSource {
			return callSource
		}
		return source
	}
	switch d.Kind {
	case ConeInapplicableCandidate:
		return mapInapplicableCandidateError(h, d.Candidate, source, callSource, hasCallSource)
	case ConeAmbiguity:
		// Don't report ambiguity when some non-lambda, non-callable-reference,
		// non-collection-literal argument has an error type.
		suppressed := true
		for _, c := range d.Candidates {
			if !c.ArgumentMappingInitialized() {
				suppressed = false
				break
			}
			errorAtom := func(a *Atom) bool { return containsErrorTypeForSuppressingAmbiguityError(h, a) }
			found := false
			for _, ap := range c.ArgumentMapping() {
				if errorAtom(ap.Argument) {
					found = true
					break
				}
			}
			if !found {
				if args, ok := c.ContextArguments(); ok {
					for _, a := range args {
						if errorAtom(a) {
							found = true
							break
						}
					}
				}
			}
			if !found {
				if r := c.ChosenExtensionReceiver(); r != nil && errorAtom(r) {
					found = true
				}
			}
			if !found {
				suppressed = false
				break
			}
		}
		symbols := make([]CandidateSymbol, len(d.Candidates))
		for i, c := range d.Candidates {
			symbols[i] = c.Symbol()
		}
		switch {
		case suppressed:
			return nil
		case d.Applicability.IsSuccess():
			return []CallFirDiagnostic{fd("OVERLOAD_RESOLUTION_AMBIGUITY", source, RenderSymbolsOnNextLines(h, symbols))}
		case d.Applicability == inference.UnsafeCall:
			// The unsafe call of the first candidate with a nullable receiver.
			for _, c := range d.Candidates {
				for _, x := range c.Diagnostics() {
					if x.Kind == DInapplicableUnsafeReceiver {
						return []CallFirDiagnostic{inapplicableNullableReceiver(c, x.ActualType, source, orSource())}
					}
				}
			}
			return noneApplicable(h, d, source)
		}
		return noneApplicable(h, d, source)
	case ConeFunctionCallExpected:
		// FUNCTION_PARAMETERS: ... when the function has value parameters.
		parameters := ""
		if d.HasValueParameters {
			parameters = "..."
		}
		out := []CallFirDiagnostic{fd("FUNCTION_CALL_EXPECTED", source, d.Name.String(), parameters)}
		if d.Original != nil {
			out = append(out, ToFirDiagnostics(h, d.Original, source, callSource, hasCallSource)...)
		}
		return out
	case ConeNoConstructor:
		return []CallFirDiagnostic{fd("NO_CONSTRUCTOR", orSource())}
	}
	if x, ok := mapOther(h, d, source); ok {
		return []CallFirDiagnostic{x}
	}
	return nil
}

// noneApplicable is noneApplicable: NONE_APPLICABLE with every candidate and its nested
// diagnostics except those shared by all candidates, followed by the shared diagnostics.
func noneApplicable(h Host, d *ConeCallDiagnostic, source sema.Source) []CallFirDiagnostic {
	type withDiagnostics struct {
		symbol CandidateSymbol
		nested []CallFirDiagnostic
	}
	ws := make([]withDiagnostics, len(d.Candidates))
	for i, c := range d.Candidates {
		var nested []CallFirDiagnostic
		if i < len(d.CandidateErrors) && d.CandidateErrors[i] != nil {
			e := d.CandidateErrors[i]
			if e.Kind == ConeTypeParameterInQualifiedAccess {
				// forNoneApplicable: a type parameter used as an expression.
				nested = []CallFirDiagnostic{fd("TYPE_PARAMETER_IS_NOT_AN_EXPRESSION", source, RenderSymbol(h, e.Candidate.Symbol())).of(e.Candidate.Symbol())}
			} else {
				nested = ToFirDiagnostics(h, e, source, sema.Source{}, false)
			}
		}
		ws[i] = withDiagnostics{c.Symbol(), nested}
	}
	// groupBy { diagnostic }.filter { it.value.size == candidates.size }.
	type group struct {
		d *CallFirDiagnostic
		n int
	}
	var groups []group
	for i := range ws {
		for j := range ws[i].nested {
			x := &ws[i].nested[j]
			found := false
			for k := range groups {
				if x.same(groups[k].d) {
					groups[k].n++
					found = true
					break
				}
			}
			if !found {
				groups = append(groups, group{x, 1})
			}
		}
	}
	var shared []*CallFirDiagnostic
	for _, g := range groups {
		if g.n == len(ws) {
			shared = append(shared, g.d)
		}
	}
	isShared := func(x *CallFirDiagnostic) bool {
		for _, y := range shared {
			if x.same(y) {
				return true
			}
		}
		return false
	}
	var message strings.Builder
	for i := range ws {
		message.WriteString(RenderSymbol(h, ws[i].symbol))
		var own []*CallFirDiagnostic
		for j := range ws[i].nested {
			if x := &ws[i].nested[j]; !isShared(x) {
				own = append(own, x)
			}
		}
		if len(own) > 0 {
			message.WriteString(":\n")
			for _, x := range own {
				message.WriteString("  ")
				message.WriteString(resolver.RenderMessageOrRaw(x.Factory, x.Args))
				message.WriteString("\n")
			}
		}
		message.WriteString("\n")
	}
	out := []CallFirDiagnostic{fd("NONE_APPLICABLE", source, strings.TrimSpace(message.String()))}
	for _, s := range shared {
		out = append(out, *s)
	}
	return out
}

// UnresolvedReferenceArgs are the UNRESOLVED_REFERENCE(name, operator, receiverType) arguments.
func UnresolvedReferenceArgs(name, operatorToken string, receiverType sema.TypeId) []string {
	return resolver.UnresolvedReferenceArgs(name, operatorToken, receiverType)
}

func mapOther(h Host, d *ConeCallDiagnostic, source sema.Source) (CallFirDiagnostic, bool) {
	session := h.Session()
	switch d.Kind {
	case ConeUnresolvedName:
		return fd("UNRESOLVED_REFERENCE", source, UnresolvedReferenceArgs(d.Name.String(), d.OperatorToken, d.ReceiverType)...), true
	case ConeHiddenCandidate:
		// Hidden callables look like unresolved references.
		name := "<no name provided>"
		if c := d.Candidate.Symbol().CallableOrZero(); c != 0 {
			name = c.Name().String()
		}
		return fd("UNRESOLVED_REFERENCE", source, UnresolvedReferenceArgs(name, "", 0)...), true
	case ConeVisibility:
		var sym resolver.Sym
		switch s := d.Candidate.Symbol(); s.Kind {
		case SymbolCallable:
			sym = resolver.SymOf(invisibleSymbol(h, s.Callable, d.Candidate))
		case SymbolClass:
			sym = resolver.ClassSym(s.Class)
		default:
			panic("calls: invisible candidate of kind " + strconv.Itoa(int(s.Kind)))
		}
		return fd("INVISIBLE_REFERENCE", source, resolver.InvisibleReferenceArgs(session.Resolver, session.SessionId, sym)...).of(d.Candidate.Symbol()), true
	case ConeInapplicableWrongReceiver:
		s := d.Candidates[0].Symbol()
		return fd("UNRESOLVED_REFERENCE_WRONG_RECEIVER", source, RenderSymbol(h, s)).of(s), true
	case ConeNoCompanionObject:
		s := d.Candidate.Symbol()
		return fd("NO_COMPANION_OBJECT", source, RenderSymbol(h, s)).of(s), true
	case ConeFunctionExpected:
		return fd("FUNCTION_EXPECTED", source, d.Expression, renderType(d.Type)), true
	case ConeResolutionToClassifier:
		st := session.Resolver.ClassStatus(d.Class)
		factory := "RESOLUTION_TO_CLASSIFIER"
		if l := d.Class.Data().Like; l.Tag == sema.LikeClass {
			switch {
			case l.Class == sema.KindInterface:
				factory = "INTERFACE_AS_FUNCTION"
			case l.Class == sema.KindClass && st.Has(sema.StatusInner):
				factory = "INNER_CLASS_CONSTRUCTOR_NO_RECEIVER"
			case l.Class == sema.KindClass && st.Has(sema.StatusExpect):
				factory = "EXPECT_CLASS_AS_FUNCTION"
			}
		}
		s := CandidateSymbol{Kind: SymbolClass, Class: d.Class}
		return fd(factory, source, RenderSymbol(h, s)).of(s), true
	case ConeUnsupported:
		return fd("UNSUPPORTED", source, d.Message), true
	case ConeIllegalAnnotation:
		return fd("NOT_AN_ANNOTATION_CLASS", source, d.Name.String()), true
	case ConeErroneousDelegatedConstructorCall, ConeTypeParameterInQualifiedAccess:
		// The latter is reported by checkers when not for NONE_APPLICABLE.
		return CallFirDiagnostic{}, false
	}
	panic("calls: unexpected diagnostic " + d.Kind.String())
}

// stabilityDescription is SmartcastStability.description.
func stabilityDescription(s hir.SmartcastStability) string {
	switch s {
	case hir.StableValue:
		return "stable val"
	case hir.ExpectProperty:
		return "expect property"
	}
	return s.Description()
}

// mapInapplicableCandidateError is ConeInapplicableCandidateError.mapInapplicableCandidateError.
func mapInapplicableCandidateError(h Host, candidate *Candidate, source sema.Source, qualifiedAccessSource sema.Source, hasQualified bool) []CallFirDiagnostic {
	generic := fd("INAPPLICABLE_CANDIDATE", source, RenderSymbol(h, candidate.Symbol())).of(candidate.Symbol())
	var diagnostics []CallFirDiagnostic
	qs := source
	if hasQualified {
		qs = qualifiedAccessSource
	}
	x := h.Session().Ctx
	substitute := func(t sema.TypeId) sema.TypeId {
		return ts.SubstituteOrSelf(candidate.System().BuildCurrentSubstitutor(), x, t)
	}
	session := h.Session()
	for _, root := range candidate.Diagnostics() {
		if root.Applicability().IsSuccess() {
			continue
		}
		var produced CallFirDiagnostic
		has := true
		switch root.Kind {
		case DVarargArgumentOutsideParentheses:
			produced = fd("VARARG_OUTSIDE_PARENTHESES", atomSource(h, root.Argument, qs))
		case DNamedArgumentNotAllowed:
			produced = fd("NAMED_ARGUMENTS_NOT_ALLOWED", atomSource(h, root.Argument, source), root.ForbiddenTarget.Description())
		case DMixingNamedAndPositionArguments:
			produced = fd("MIXING_NAMED_AND_POSITIONAL_ARGUMENTS", atomSource(h, root.Argument, source))
		case DArgumentTypeMismatch:
			if !candidate.UsedOuterCS() && root.SystemHadContradiction {
				continue
			}
			expected := substitute(root.ExpectedType)
			actual := substitute(root.ActualType)
			if e, ok := root.Argument.Expr.BodyExpr(); ok && h.ExprKind(e).Tag == ExprAnonymousFunction && !h.ResolvedType(e).IsError() {
				actual = h.ResolvedType(e)
			}
			src := atomSource(h, root.Argument, source)
			projectedOut, isProjectedOut := memberProjectedOut(h, candidate, expected)
			switch {
			case isProjectedOut && !root.HasAnonymousFunctionIfReturnExpression:
				produced = fd("MEMBER_PROJECTED_OUT", src, projectedOut...)
			case !root.HasAnonymousFunctionIfReturnExpression:
				var parameters []CallFirDiagnostic
				if e, ok := root.Argument.Expr.BodyExpr(); ok {
					parameters = expectedParameterTypeMismatches(h, e, expected, actual)
				}
				if len(parameters) == 0 {
					produced = argumentTypeMismatch(src, expected, actual, root.IsMismatchDueToNullability, false)
				} else {
					for _, p := range parameters {
						diagnostics = pushUniqueFir(diagnostics, p)
					}
					has = false
				}
			default:
				produced = argumentTypeMismatch(src, expected, actual, root.IsMismatchDueToNullability, true)
			}
		case DUnitReturnTypeLambdaContradictsExpectedType:
			r := resolver.RenderTypes(substitute(root.LambdaType), substitute(root.WholeLambdaExpectedType))
			produced = fd("ARGUMENT_TYPE_MISMATCH", h.ExprSource(root.Expr), r[0], r[1], "false")
		case DErrorTypeInArguments, DUnsuccessfulCallableReferenceArgument:
			has = false
		case DNoReceiverAllowed:
			produced = fd("NO_RECEIVER_ALLOWED", qs)
		case DNoContextArgument, DAmbiguousContextArgument:
			name := ""
			if sig := candidate.Signature(); sig != nil {
				name = resolver.RenderValueParameter(session.Resolver, session.SessionId, root.Parameter.Get(sig))
			}
			factory := "NO_CONTEXT_ARGUMENT"
			if root.Kind == DAmbiguousContextArgument {
				factory = "AMBIGUOUS_CONTEXT_ARGUMENT"
			}
			produced = fd(factory, qs, name)
		case DUnsupportedContextualDeclarationCall:
			produced = fd("UNSUPPORTED_CONTEXTUAL_DECLARATION_CALL", source)
		case DTypeVariableAsExplicitReceiver:
			produced = fd("BUILDER_INFERENCE_STUB_RECEIVER", h.ExprSource(root.Expr), root.TypeParameter.Name().String(), typeParameterOwnerName(root.TypeParameter))
		case DNullForNotNullType:
			produced = fd("NULL_FOR_NONNULL_TYPE", atomSource(h, root.Argument, source), renderType(substitute(root.ExpectedType)))
		case DNonVarargSpread:
			// argument.source.getChild(KtTokens.MUL, depth = 1): the * of the value argument.
			produced = fd("NON_VARARG_SPREAD", atomSource(h, root.Argument, source))
			produced.Positioning = resolver.Positioning{Kind: resolver.PositionStrategy, Strategy: resolver.StrategySpreadOperator}
		case DArgumentPassedTwice:
			produced = fd("ARGUMENT_PASSED_TWICE", atomSource(h, root.Argument, source))
		case DTooManyArguments, DManyLambdaExpressionArguments:
			switch {
			case isTrailingLambdaOnNewLine(h, root.Argument):
				produced = fd("UNEXPECTED_TRAILING_LAMBDA_ON_A_NEW_LINE", atomSource(h, root.Argument, source))
			case root.Kind == DTooManyArguments:
				s := CallableCandidate(root.Function)
				produced = fd("TOO_MANY_ARGUMENTS", atomSource(h, root.Argument, source), RenderSymbol(h, s)).of(s)
			default:
				produced = fd("MANY_LAMBDA_EXPRESSION_ARGUMENTS", atomSource(h, root.Argument, source))
			}
		case DNoValueForParameter:
			p := root.Parameter.Get(signatureOf(root.Function))
			name := p.Name
			if a := p.Type.Attrs(); a != nil && a.ParameterName != 0 {
				name = a.ParameterName
			}
			produced = fd("NO_VALUE_FOR_PARAMETER", qs, name.String())
		case DNameNotFound:
			var argumentName sema.Name
			if root.Argument.Wrapper != nil {
				argumentName = root.Argument.Wrapper.Name
			}
			isContextParameterName := false
			if argumentName != 0 && !session.Supports(ts.ExplicitContextArguments) {
				for _, p := range signatureOf(root.Function).ContextParameters {
					if p.Name == argumentName {
						isContextParameterName = true
						break
					}
				}
			}
			if isContextParameterName {
				// The name of a context parameter while explicit context arguments are off.
				produced = fd("UNSUPPORTED_FEATURE", atomSource(h, root.Argument, source), "The feature \"explicit context arguments\" is only available since language version 2.5")
			} else {
				name := ""
				if argumentName != 0 {
					name = argumentName.String()
				}
				produced = fd("NAMED_PARAMETER_NOT_FOUND", atomSource(h, root.Argument, source), name)
			}
		case DNameForAmbiguousParameter:
			produced = fd("NAME_FOR_AMBIGUOUS_PARAMETER", atomSource(h, root.Argument, source))
		case DInapplicableUnsafeReceiver:
			produced = inapplicableNullableReceiver(candidate, root.ActualType, source, qs)
		case DInfixCallOfNonInfixFunction:
			s := CallableCandidate(root.Function)
			produced = fd("INFIX_MODIFIER_REQUIRED", source, RenderSymbol(h, s)).of(s)
		case DOperatorCallOfNonOperatorFunction:
			s := CallableCandidate(root.Function)
			produced = fd("OPERATOR_MODIFIER_REQUIRED", source, resolver.RenderSymbolWithContainingDeclaration(session.Resolver, session.SessionId, resolver.CallableSym(root.Function))).of(s)
		case DOperatorCallOfConstructor:
			produced = fd("OPERATOR_CALL_ON_CONSTRUCTOR", source, root.Function.Name().String())
		case DUnstableSmartCast:
			// SMARTCAST_IMPOSSIBLE(targetType, argument, argument.smartcastStability.description,
			// isCastToNotNull).
			k := h.ExprKind(root.Expr)
			if k.Tag != ExprSmartCast {
				panic("calls: unstable smart cast argument is not a smart cast")
			}
			name := k.CalleeName
			if name == "" {
				name = "???"
			}
			factory := "SMARTCAST_IMPOSSIBLE"
			positioning := resolver.Position(resolver.PositionDefault)
			if root.IsImplicitInvokeReceiver {
				factory = "SMARTCAST_IMPOSSIBLE_ON_IMPLICIT_INVOKE_RECEIVER"
				positioning = resolver.Position(resolver.PositionReferencedNameByQualified)
			}
			produced = fd(factory, h.ExprSource(root.Expr), resolver.RenderTypeArg(root.TargetType), name, stabilityDescription(k.Stability), strconv.FormatBool(root.IsCastToNotNull))
			produced.Positioning = positioning
		case DDslScopeViolation:
			produced = fd("DSL_SCOPE_VIOLATION", source, RenderSymbol(h, root.Symbol)).of(root.Symbol)
		case DReceiverShadowedByContextParameter:
			produced = receiverShadowedByContextParameter(h, root, source)
		case DInferenceError:
			diagnostics = append(diagnostics, mapConstraintSystemError(h, root.InferenceError, candidate.CallInfo.CallSite.Expr, source, qualifiedAccessSource, hasQualified, substitute)...)
			continue
		case DInferredEmptyIntersection:
			produced = inferredIntoEmptyIntersection(source, root.TypeVariable, root.IncompatibleTypes, root.CausingTypes, root.EmptyKind, root.IsError)
		case DAdaptedCallableReferenceIsUsedWithReflection:
			// qualifiedAccessSource: the whole callable reference.
			produced = fd("ADAPTED_CALLABLE_REFERENCE_AGAINST_REFLECTION_TYPE", h.ExprSource(candidate.CallInfo.CallSite.Expr))
		case DWrongNumberOfTypeArguments:
			produced = fd("WRONG_NUMBER_OF_TYPE_ARGUMENTS", qs, strconv.Itoa(root.DesiredCount), RenderSymbol(h, root.Symbol)).of(root.Symbol)
		case DMissingInnerClassConstructorReceiver:
			produced = fd("INNER_CLASS_CONSTRUCTOR_NO_RECEIVER", qs, RenderSymbol(h, candidate.Symbol())).of(candidate.Symbol())
		case DInaccessibleOuterClassReceiver:
			s := CandidateSymbol{Kind: SymbolClass, Class: root.Class}
			produced = fd("INACCESSIBLE_OUTER_CLASS_RECEIVER", qs, RenderSymbol(h, s)).of(s)
		case DInaccessibleFromClassHeader:
			produced = fd("INSTANCE_ACCESS_BEFORE_SUPER_CALL", qs, "<this>")
		default:
			// genericDiagnostic.takeIf { candidate.symbol !is FirSyntheticFunctionSymbol }
			if c := candidate.Symbol().CallableOrZero(); c != 0 && IsFakeFunction(c) {
				has = false
			} else {
				produced = generic
			}
		}
		if has {
			diagnostics = pushUniqueFir(diagnostics, produced)
		}
	}
	// ConeConstraintSystemHasContradiction.mapSystemHasContradictionError of a candidate made
	// unsuccessful by its completion (or with hasAdditionalResolutionErrors).
	if candidate.LowestApplicability().IsSuccess() && candidate.SystemInitialized() {
		errors := append([]*inference.ConstraintSystemError(nil), candidate.System().Errors()...)
		for _, e := range errors {
			if e.Kind == inference.ErrOnlyInputTypesDiagnostic {
				diagnostics = append(diagnostics, mapConstraintSystemError(h, e, candidate.CallInfo.CallSite.Expr, source, qualifiedAccessSource, hasQualified, substitute)...)
			}
		}
		// An argument or receiver the completion found incompatible; a lambda's return expression
		// unless its expected type is a SAM type (the conversion reports it; KT-78942).
		for _, e := range errors {
			if e.Kind != inference.ErrNewConstraintError {
				continue
			}
			switch e.Position.From().Kind {
			case inference.PosRegularArgument, inference.PosReceiver:
			case inference.PosLambdaArgument:
				if _, isSam := session.Scopes.SamInfoForPossibleSamType(substitute(e.UpperType)); isSam {
					continue
				}
			default:
				continue
			}
			for _, p := range mapConstraintSystemError(h, e, candidate.CallInfo.CallSite.Expr, source, qualifiedAccessSource, hasQualified, substitute) {
				if e.Position.From().Kind == inference.PosLambdaArgument {
					// Each constraint error of a lambda's return argument is its own
					// RETURN_TYPE_MISMATCH (kotlinc reports both when incorporation repeats one).
					diagnostics = pushRepeatedFir(diagnostics, p)
				} else {
					diagnostics = pushUniqueFir(diagnostics, p)
				}
			}
		}
		// candidate.errors: those of the system and of a delegate inference session.
		allErrors := candidate.Errors()
		for _, e := range allErrors {
			if e.Kind != inference.ErrInferredEmptyIntersection {
				continue
			}
			for _, p := range mapConstraintSystemError(h, e, candidate.CallInfo.CallSite.Expr, source, qualifiedAccessSource, hasQualified, substitute) {
				diagnostics = pushUniqueFir(diagnostics, p)
			}
		}
		// The ifEmpty part of mapSystemHasContradictionError: when no error of the candidate
		// maps to a diagnostic of its own, the first constraint error is a TYPE_MISMATCH on the
		// call. Not for a call inside a PCLA lambda (usedOuterCs).
		hasOwnDiagnostic := func(e *inference.ConstraintSystemError) bool {
			switch e.Kind {
			case inference.ErrNewConstraintError:
				switch e.Position.From().Kind {
				case inference.PosRegularArgument, inference.PosLambdaArgument, inference.PosReceiver, inference.PosExpectedType:
					return true
				}
			case inference.ErrConstrainingTypeIsError, inference.ErrNotEnoughInformationForTypeParameter, inference.ErrOnlyInputTypesDiagnostic, inference.ErrInferredEmptyIntersection:
				return true
			}
			return false
		}
		anyOwn := false
		for _, e := range allErrors {
			if hasOwnDiagnostic(e) {
				anyOwn = true
				break
			}
		}
		if len(diagnostics) == 0 && !candidate.UsedOuterCS() && !anyOwn {
			isFixVariable := func(e *inference.ConstraintSystemError) bool {
				return e.Kind == inference.ErrNewConstraintError && e.Position.From().Kind == inference.PosFixVariable
			}
			morePreciseExists := false
			for _, e := range allErrors {
				if e.Kind == inference.ErrNewConstraintError && !isFixVariable(e) {
					morePreciseExists = true
					break
				}
			}
			for _, e := range allErrors {
				if e.Kind != inference.ErrNewConstraintError {
					break
				}
				if isFixVariable(e) && morePreciseExists {
					continue
				}
				r := resolver.RenderTypes(substitute(e.UpperType), substitute(e.LowerType))
				diagnostics = append(diagnostics, fd("TYPE_MISMATCH", qs, r[0], r[1], "false"))
				break
			}
		}
	}
	if len(diagnostics) > 1 {
		// More specific diagnostics replace the generic one.
		out := diagnostics[:0]
		for i := range diagnostics {
			if !diagnostics[i].sameReported(&generic) {
				out = append(out, diagnostics[i])
			}
		}
		return out
	}
	return diagnostics
}

func receiverShadowedByContextParameter(h Host, root *ResolutionDiagnostic, source sema.Source) CallFirDiagnostic {
	session := h.Session()
	// How to name the receiver or the context parameters explicitly (an unnamed one as
	// contextOf<Type>()).
	var names []string
	for _, p := range root.CompatibleContextParameters {
		name := p.Name().String()
		if p.Name().IsSpecial() || name == "_" {
			t, ok := p.Data().ReturnType.Get()
			rendered := ""
			if ok {
				rendered = resolver.RenderTypeArg(t)
			}
			name = "contextOf<" + rendered + ">()"
		}
		dup := false
		for _, n := range names {
			if n == name {
				dup = true
				break
			}
		}
		if !dup {
			names = append(names, name)
		}
	}
	var hint string
	if root.IsDispatchOfMemberExtension {
		options := make([]string, len(names))
		for i, n := range names {
			options[i] = "'with(" + n + ") { ... }'"
		}
		hint = "Disambiguate the receiver by wrapping the call in 'with(this) { ... }' or " + strings.Join(options, " / ") + "."
	} else {
		options := make([]string, len(names))
		for i, n := range names {
			options[i] = "'" + n + "'"
		}
		hint = "Make the receiver explicit using 'this' or " + strings.Join(options, " / ") + "."
	}
	var rendered string
	if root.Symbol.Kind == SymbolCallable {
		rendered = resolver.RenderSymbolWithContainingDeclaration(session.Resolver, session.SessionId, resolver.CallableSym(root.Symbol.Callable))
	} else {
		rendered = RenderSymbol(h, root.Symbol)
	}
	return fd("RECEIVER_SHADOWED_BY_CONTEXT_PARAMETER", source, rendered, hint, "").of(root.Symbol)
}

// inapplicableNullableReceiver is inapplicableNullableReceiver: UNSAFE_CALL /
// UNSAFE_CALLABLE_REFERENCE / UNSAFE_INFIX_CALL / UNSAFE_OPERATOR_CALL /
// UNSAFE_IMPLICIT_INVOKE_CALL.
func inapplicableNullableReceiver(candidate *Candidate, actualType sema.TypeId, source, qualifiedAccessSource sema.Source) CallFirDiagnostic {
	info := candidate.CallInfo
	if info.IsImplicitInvoke() {
		return fd("UNSAFE_IMPLICIT_INVOKE_CALL", source, renderType(actualType))
	}
	// A call written with a binary operator or as an augmented assignment with its single
	// argument, of an operator or infix function.
	function := candidate.Symbol().CallableOrZero()
	isOperatorOrInfix := function != 0 && function.Kind() == sema.CallableFunction && (hasFlag(function, sema.StatusOperator) || hasFlag(function, sema.StatusInfix))
	writtenAsBinaryOperation := !isSourceOfDesugaredConvention(source)
	binary := info.ExplicitReceiver != nil && len(info.Arguments) == 1 && writtenAsBinaryOperation && isOperatorOrInfix
	site := info.CallSite
	switch {
	case site.Kind == SiteFunctionCall && site.Origin == hir.OriginInfix && binary:
		return fd("UNSAFE_INFIX_CALL", source, renderType(actualType), "", info.Name.String(), "")
	case site.Kind == SiteFunctionCall && site.Origin == hir.OriginOperator && binary:
		return fd("UNSAFE_OPERATOR_CALL", source, renderType(actualType), "", info.Name.String(), "")
	case site.Kind == SiteCallableReference:
		return fd("UNSAFE_CALLABLE_REFERENCE", qualifiedAccessSource, renderType(actualType))
	case source.Kind == sema.SrcDesugared && source.D == sema.DArrayAccessNameReference:
		// On the array access itself.
		return fd("UNSAFE_CALL", source, renderType(actualType))
	}
	return fd("UNSAFE_CALL", qualifiedAccessSource, renderType(actualType))
}

// isSourceOfDesugaredConvention: source is the fake source of a desugared convention call that
// is not written with a binary operator.
func isSourceOfDesugaredConvention(s sema.Source) bool {
	if s.Kind != sema.SrcDesugared {
		return false
	}
	switch s.D.Base() {
	case sema.DArrayAccessNameReference, sema.DArrayIndexExpressionReference, sema.DDesugaredForLoop, sema.DDesugaredComponentFunctionCall,
		sema.DDesugaredIncrementOrDecrement, sema.DDelegatedPropertyGetter, sema.DDelegatedPropertySetter,
		sema.DDelegatedPropertySetterValueParameter, sema.DDelegatedPropertyDelegateExpression:
		return true
	}
	return false
}

// memberProjectedOut is the MEMBER_PROJECTED_OUT case of argumentTypeMismatch: the expected type
// is a type captured from an out / star projection of the candidate's receiver.
func memberProjectedOut(h Host, candidate *Candidate, expected sema.TypeId) ([]string, bool) {
	d := expected.Data()
	if d.Kind != sema.KCaptured {
		return nil, false
	}
	var kind string
	switch d.Constructor.Data().Projection.Kind {
	case sema.ProjOut:
		kind = "out"
	case sema.ProjStar:
		kind = "star"
	default:
		return nil, false
	}
	receiver := candidate.ChosenExtensionReceiver()
	if receiver == nil {
		receiver = candidate.DispatchReceiver()
	}
	if receiver == nil {
		return nil, false
	}
	var receiverType sema.TypeId
	switch receiver.Expr.Kind {
	case AtomExprBody:
		receiverType = h.ResolvedType(receiver.Expr.Expr)
	default:
		if receiver.Expr.Kind == AtomExprStub && receiver.Expr.Type == 0 {
			return nil, false
		}
		receiverType = receiver.Expr.Type
	}
	symbol := candidate.Symbol()
	if symbol.Kind == SymbolCallable {
		symbol = CallableCandidate(memberscope.OriginalOrSelf(symbol.Callable))
	}
	return []string{renderType(receiverType), kind, RenderSymbol(h, symbol)}, true
}

// expectedParameterTypeMismatches is the EXPECTED_PARAMETER_TYPE_MISMATCH refinement of
// argumentTypeMismatch for a lambda argument.
func expectedParameterTypeMismatches(h Host, lambda ExprRef, expected, actual sema.TypeId) []CallFirDiagnostic {
	x := h.Session().Ctx
	e, a := expected.LowerBoundIfFlexible(), actual.LowerBoundIfFlexible()
	if !x.IsSomeFunctionType(e) || !x.IsSomeFunctionType(a) || len(e.TypeArguments()) != len(a.TypeArguments()) {
		return nil
	}
	parameters, ok := h.AnonymousFunctionValueParameters(lambda)
	if !ok {
		return nil
	}
	var out []CallFirDiagnostic
	for i, p := range parameters {
		// An implicit parameter type is the expected one.
		if p.Type == 0 || i >= len(e.TypeArguments()) {
			continue
		}
		ea := e.TypeArguments()[i]
		if ea.Kind == sema.ProjStar {
			continue
		}
		if ts.IsSubtypeOfCtx(x, p.Type, ea.Type, true) {
			continue
		}
		r := resolver.RenderTypes(p.Type, ea.Type)
		out = append(out, fd("EXPECTED_PARAMETER_TYPE_MISMATCH", p.Source, r[0], r[1]))
	}
	return out
}

// argumentTypeMismatch is argumentTypeMismatch: RETURN_TYPE_MISMATCH for a lambda's return
// expression.
func argumentTypeMismatch(source sema.Source, expected, actual sema.TypeId, dueToNullability, isReturnExpression bool) CallFirDiagnostic {
	// One adaptive RENDER_TYPE context over both types.
	if isReturnExpression {
		r := resolver.RenderTypes(expected, actual)
		return fd("RETURN_TYPE_MISMATCH", source, r[0], r[1], "", strconv.FormatBool(dueToNullability)).ofTypes([]sema.TypeId{expected, actual})
	}
	r := resolver.RenderTypes(actual, expected)
	return fd("ARGUMENT_TYPE_MISMATCH", source, r[0], r[1], strconv.FormatBool(dueToNullability)).ofTypes([]sema.TypeId{actual, expected})
}

// mapConstraintSystemError is ConstraintSystemError.mapConstraintSystemError (subset).
func mapConstraintSystemError(h Host, e *inference.ConstraintSystemError, callSite ExprRef, source, qualifiedAccessSource sema.Source, hasQualified bool, substitute func(sema.TypeId) sema.TypeId) []CallFirDiagnostic {
	switch e.Kind {
	case inference.ErrNewConstraintError:
		elementSource := func(el inference.ElementRef) (sema.Source, bool) {
			x, ok := exprOfElement(el)
			if !ok {
				return sema.Source{}, false
			}
			return h.ExprSource(x), true
		}
		pos := e.Position.From()
		var argument, reportOn sema.Source
		var hasArgument, hasReportOn, isReturnExpression bool
		switch pos.Kind {
		case inference.PosRegularArgument:
			argument, hasArgument = elementSource(pos.Element)
		case inference.PosLambdaArgument:
			argument, hasArgument = elementSource(pos.Element)
			if pos.HasReturnExpression {
				reportOn, hasReportOn = elementSource(pos.ReturnExpression)
			}
			isReturnExpression = true
		case inference.PosReceiver:
			argument, hasArgument = elementSource(pos.Element)
			if hasArgument && argument.Kind == sema.SrcReal {
				reportOn, hasReportOn = argument, true
			} else {
				reportOn, hasReportOn = source, true
			}
		case inference.PosExpectedType:
			x := h.Session().Ctx
			inferred := e.LowerType
			if ts.IsNullableNothing(e.LowerType) {
				inferred = x.WithNullability(e.UpperType, true)
			}
			dueToNullability := isTypeMismatchDueToNullability(h, e.LowerType, e.UpperType)
			r := resolver.RenderTypes(substitute(e.UpperType), substitute(inferred))
			s := source
			if hasQualified {
				s = qualifiedAccessSource
			}
			return []CallFirDiagnostic{fd("TYPE_MISMATCH", s, r[0], r[1], strconv.FormatBool(dueToNullability))}
		default:
			return nil
		}
		if !hasArgument {
			return nil
		}
		if pos.Kind == inference.PosRegularArgument {
			if x, ok := exprOfElement(pos.Element); ok {
				if parameters := expectedParameterTypeMismatches(h, x, substitute(e.UpperType), substitute(e.LowerType)); len(parameters) > 0 {
					return parameters
				}
			}
		}
		dueToNullability := isTypeMismatchDueToNullability(h, e.LowerType, e.UpperType)
		at := argument
		if hasReportOn {
			at = reportOn
		}
		return []CallFirDiagnostic{argumentTypeMismatch(at, substitute(e.UpperType), substitute(e.LowerType), dueToNullability, isReturnExpression)}
	case inference.ErrOnlyInputTypesDiagnostic:
		p := e.TypeVariable.Data().OriginalTypeParameter
		if p == 0 {
			return nil
		}
		return []CallFirDiagnostic{fd("TYPE_INFERENCE_ONLY_INPUT_TYPES_ERROR", source, p.Name().String())}
	case inference.ErrNotEnoughInformationForTypeParameter:
		return []CallFirDiagnostic{fd("CANNOT_INFER_PARAMETER_TYPE", source, e.TypeVariable.Data().DebugName.String())}
	case inference.ErrInferredEmptyIntersection:
		// sourceOfCallToSymbolWith(typeVariable) (type-parameter-based variables only).
		s := source
		if p := e.TypeVariable.Data().OriginalTypeParameter; p != 0 {
			if narrowed, ok := h.CalleeSourceOfCallWith(callSite, p); ok {
				s = narrowed
			}
		}
		return []CallFirDiagnostic{inferredIntoEmptyIntersection(s, e.TypeVariable, e.IncompatibleTypes, e.CausingTypes, e.EmptyKind, e.IsError)}
	}
	return nil
}

// inferredIntoEmptyIntersection is inferredIntoEmptyIntersection.
func inferredIntoEmptyIntersection(source sema.Source, v sema.TypeVarId, incompatible, causing []sema.TypeId, kind ts.EmptyIntersectionTypeKind, isError bool) CallFirDiagnostic {
	factory := "INFERRED_TYPE_VARIABLE_INTO_POSSIBLE_EMPTY_INTERSECTION"
	if kind.IsDefinitelyEmpty() {
		factory = "INFERRED_TYPE_VARIABLE_INTO_EMPTY_INTERSECTION_WARNING"
		if isError {
			factory = "INFERRED_TYPE_VARIABLE_INTO_EMPTY_INTERSECTION_ERROR"
		}
	}
	data := v.Data()
	name := data.DebugName
	if data.OriginalTypeParameter != 0 {
		name = data.OriginalTypeParameter.Name()
	}
	// RENDER_COLLECTION_OF_TYPES: one adaptive context over the collection.
	renderer := resolver.NewTypeRenderer(incompatible)
	parts := make([]string, len(incompatible))
	for i, t := range incompatible {
		parts[i] = renderer.Render(t)
	}
	causingText := ""
	if !equalTypes(incompatible, causing) {
		cs := make([]string, len(causing))
		for i, t := range causing {
			cs[i] = sema.RenderType(t)
		}
		causingText = ": " + strings.Join(cs, ", ")
	}
	return fd(factory, source, name.String(), strings.Join(parts, ", "), kind.Description(), causingText)
}

func equalTypes(a, b []sema.TypeId) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

// typeParameterOwnerName is containingDeclarationSymbol.memberDeclarationNameOrNull of a type
// parameter.
func typeParameterOwnerName(p sema.TypeParamId) string {
	o, ok := p.Data().Owner.Get()
	if ok {
		switch o.Kind {
		case sema.OwnerClass, sema.OwnerTypeAlias:
			return o.Class.ClassId().ShortName().String()
		case sema.OwnerCallable:
			return o.Callable.Name().String()
		}
	}
	panic("calls: type parameter " + p.Name().String() + " without a member declaration")
}

// IsFakeFunction: s is a function of a synthetic call (FirDeclarationOrigin.Synthetic.FakeFunction).
func IsFakeFunction(s sema.CallableSymbol) bool {
	o := s.Data().Origin
	return o.Kind == sema.OriginSynthetic && o.Synthetic == sema.SynFakeFunction
}
