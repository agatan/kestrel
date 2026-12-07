// Package operators is OperatorFunctionChecks (OperatorFunctionChecks.kt of kotlinc 2.4.21,
// Kotlin project, Apache License 2.0) via crates/kestrel_resolve/src/operator_checks.rs.
package operators

import (
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// Diagnostic is OperatorDiagnostic.
type Diagnostic struct {
	Kind DiagnosticKind
	// Message and DeprecatingFeature (HasDeprecatingFeature) of IllegalOperatorDiagnostic.
	Message               string
	DeprecatingFeature    ts.LanguageFeature
	HasDeprecatingFeature bool
	// Feature of Unsupported.
	Feature ts.LanguageFeature
	// Outer, DueToNullability, DueToFlexibility of ReturnTypeMismatchWithOuterClass.
	Outer                              sema.ClassId
	DueToNullability, DueToFlexibility bool
}

type DiagnosticKind uint8

const (
	IllegalOperatorDiagnostic DiagnosticKind = iota
	Unsupported
	ReturnTypeMismatchWithOuterClass
)

// Result is CheckResult of a named function.
type Result uint8

const (
	SuccessCheck Result = iota
	IllegalFunctionName
	IllegalSignature
)

// ClassScope is the scope session part of isOperator(function, session, scopeSession): the
// containing class of a member and whether the function overrides Any.equals in its
// unsubstituted scope (EqualsOverridesEqualsOfAny).
type ClassScope interface {
	Class() sema.ClassId
	// IsRegularClass: containingClassSymbol is FirRegularClassSymbol.
	IsRegularClass() bool
	// OverridesEqualsOfAny: an overridden function of f is a member of kotlin.Any.
	OverridesEqualsOfAny(f sema.CallableSymbol) bool
}

type check uint8

const (
	memberOrExtension check = iota
	memberOrExtensionOrCompanionBlockMember
	member
	notExtension
	noContextParameters
	nonSuspend
	atLeast
	exactly
	atMost
	single
	none
	returnsBoolean
	returnsInt
	returnsUnit
	outerOfCompanionWhereDefined
	noDefaults
	onlyLastVararg
	noDefaultAndVarargs
	isKProperty
	lastParameterNotDefaultOrVararg
	receiverIsSupertypeOfReturnType
	equalsOverridesEqualsOfAny
	featureIsSupported
)

type checkSpec struct {
	c       check
	n       int
	feature ts.LanguageFeature
}

func c(k check) checkSpec { return checkSpec{c: k} }

const getSetValue = ts.ForbidGetSetValueWithTooManyParameters

// checksFor is checksByName / regexChecks.
func checksFor(name string) []checkSpec {
	switch name {
	case "get":
		return []checkSpec{c(memberOrExtension), {c: atLeast, n: 1}}
	case "set":
		return []checkSpec{c(memberOrExtension), {c: atLeast, n: 2}, c(lastParameterNotDefaultOrVararg)}
	case "getValue":
		return []checkSpec{c(memberOrExtension), c(noDefaultAndVarargs), {c: atLeast, n: 2}, {c: atMost, n: 2, feature: getSetValue}, c(isKProperty), c(nonSuspend)}
	case "setValue":
		return []checkSpec{c(memberOrExtension), c(noDefaultAndVarargs), {c: atLeast, n: 3}, {c: atMost, n: 3, feature: getSetValue}, c(isKProperty), c(nonSuspend)}
	case "provideDelegate":
		return []checkSpec{c(memberOrExtension), c(noDefaultAndVarargs), {c: exactly, n: 2}, c(isKProperty), c(nonSuspend)}
	case "invoke":
		return []checkSpec{c(memberOrExtensionOrCompanionBlockMember)}
	case "contains":
		return []checkSpec{c(memberOrExtension), c(single), c(noDefaultAndVarargs), c(returnsBoolean)}
	case "iterator", "next":
		return []checkSpec{c(memberOrExtension), c(none)}
	case "hasNext":
		return []checkSpec{c(memberOrExtension), c(none), c(returnsBoolean)}
	case "equals":
		return []checkSpec{c(member), c(equalsOverridesEqualsOfAny)}
	case "compareTo":
		return []checkSpec{c(memberOrExtension), c(returnsInt), c(single), c(noDefaultAndVarargs)}
	case "times", "plus", "minus", "div", "rem", "rangeTo", "rangeUntil":
		return []checkSpec{c(memberOrExtension), c(single), c(noDefaultAndVarargs)}
	case "unaryPlus", "unaryMinus", "not", "inv":
		return []checkSpec{c(memberOrExtension), c(none)}
	case "inc", "dec":
		return []checkSpec{c(memberOrExtension), c(receiverIsSupertypeOfReturnType)}
	case "timesAssign", "divAssign", "remAssign", "plusAssign", "minusAssign":
		return []checkSpec{c(memberOrExtension), c(returnsUnit), c(single), c(noDefaultAndVarargs)}
	case "of":
		return []checkSpec{{c: featureIsSupported, feature: ts.CollectionLiterals}, c(notExtension), c(noContextParameters), c(noDefaults),
			c(onlyLastVararg), c(outerOfCompanionWhereDefined)}
	}
	// COMPONENT_REGEX component\d+.
	if d, ok := strings.CutPrefix(name, "component"); ok && d != "" && strings.Trim(d, "0123456789") == "" {
		return []checkSpec{c(memberOrExtension), c(none)}
	}
	return nil
}

func illegal(message string) *Diagnostic {
	return &Diagnostic{Kind: IllegalOperatorDiagnostic, Message: message}
}

func plural(n int) string {
	if n > 1 {
		return "s"
	}
	return ""
}

func isClass(ctx ts.Context, t sema.TypeId, id sema.ClassId) bool {
	t = ctx.FullyExpandedType(t)
	return !t.IsFlexible() && t.Kind() == sema.KClass && t.ClassId() == id && !t.IsMarkedNullable()
}

// Check is OperatorFunctionChecks.isOperator of a named function whose dispatch receiver type is
// dispatchReceiver (0 for top-level, local and static functions). scope is nil where upstream
// has no scope session. The diagnostic is set for IllegalSignature.
func Check(ctx ts.Context, f sema.CallableSymbol, dispatchReceiver sema.TypeId, scope ClassScope) (Result, *Diagnostic) {
	returnType, ok := f.Data().ReturnType.Get()
	if !ok {
		panic("operators: operator check of " + f.Data().Id.Name.String() + " before its return type is resolved")
	}
	return checkWithReturnType(ctx, f, dispatchReceiver, scope, returnType)
}

func checkWithReturnType(ctx ts.Context, f sema.CallableSymbol, dispatchReceiver sema.TypeId, scope ClassScope, returnType sema.TypeId) (Result, *Diagnostic) {
	d := f.Data()
	checks := checksFor(d.Id.Name.String())
	if checks == nil {
		return IllegalFunctionName, nil
	}
	sig, ok := d.Signature.Get()
	if !ok || sig == nil {
		panic("operators: operator check of " + d.Id.Name.String() + " before its signature is resolved")
	}
	params := sig.ValueParameters
	ids := sema.StandardClassIDs()
	st, _ := d.Status.Get()
	isSuspend := st.Has(sema.StatusSuspend)
	noReceiver := dispatchReceiver == 0 && sig.Receiver == 0
	for _, k := range checks {
		var failure *Diagnostic
		switch k.c {
		case memberOrExtension:
			if noReceiver {
				failure = illegal("must be a member or an extension function")
			}
		case memberOrExtensionOrCompanionBlockMember:
			if noReceiver {
				failure = illegal("must be a member, an extension function or companion block member")
			}
		case member:
			if dispatchReceiver == 0 {
				failure = illegal("must be a member function")
			}
		case notExtension:
			if sig.Receiver != 0 {
				failure = illegal("must not have an extension receiver")
			}
		case noContextParameters:
			if len(sig.ContextParameters) > 0 {
				failure = illegal("must not have context parameters")
			}
		case nonSuspend:
			if isSuspend {
				failure = illegal("must not be suspend")
			}
		case atLeast:
			if len(params) < k.n {
				failure = illegal("must have at least " + strconv.Itoa(k.n) + " value parameter" + plural(k.n))
			}
		case exactly:
			if len(params) != k.n {
				failure = illegal("must have exactly " + strconv.Itoa(k.n) + " value parameters")
			}
		case atMost:
			if len(params) > k.n {
				failure = &Diagnostic{Kind: IllegalOperatorDiagnostic, Message: "must have at most " + strconv.Itoa(k.n) + " value parameter" + plural(k.n),
					DeprecatingFeature: k.feature, HasDeprecatingFeature: true}
			}
		case single:
			if len(params) != 1 {
				failure = illegal("must have a single value parameter")
			}
		case none:
			if len(params) > 0 {
				failure = illegal("must have no value parameters")
			}
		case returnsBoolean:
			if !isClass(ctx, returnType, ids.Boolean) {
				failure = illegal("must return 'Boolean'")
			}
		case returnsInt:
			if !isClass(ctx, returnType, ids.Int) {
				failure = illegal("must return 'Int'")
			}
		case returnsUnit:
			if !isClass(ctx, returnType, ids.Unit) {
				failure = illegal("must return 'Unit'")
			}
		case outerOfCompanionWhereDefined:
			failure = outerOfCompanion(ctx, f, returnType)
		case noDefaults:
			for _, p := range params {
				if p.HasDefault {
					failure = illegal("must not have parameters with default values")
					break
				}
			}
		case onlyLastVararg:
			for i := 0; i < len(params)-1; i++ {
				if params[i].VarargElement != 0 {
					failure = illegal("must not have vararg parameters other than the last one")
					break
				}
			}
		case noDefaultAndVarargs:
			for _, p := range params {
				if p.HasDefault {
					failure = illegal("must not have parameters with default values")
					break
				}
				if p.VarargElement != 0 {
					failure = illegal("must not have varargs")
					break
				}
			}
		case isKProperty:
			ok := false
			if len(params) > 1 {
				kproperty := sema.ClassType(ids.KProperty, []sema.Projection{sema.StarProjection}, false)
				// errorTypesEqualToAnything = true.
				ok = params[1].Type.IsError() || ts.IsSubtypeOfCtx(ctx, kproperty, params[1].Type, false)
			}
			if !ok {
				failure = illegal("second parameter must be of type KProperty<*> or its supertype")
			}
		case lastParameterNotDefaultOrVararg:
			if len(params) == 0 || params[len(params)-1].HasDefault || params[len(params)-1].VarargElement != 0 {
				failure = illegal("last parameter must not have a default value or be a vararg")
			}
		case receiverIsSupertypeOfReturnType:
			r := sig.Receiver
			if r == 0 {
				r = dispatchReceiver
			}
			if r == 0 || !ts.IsSubtypeOfCtx(ctx, returnType, r, false) {
				failure = illegal("receiver must be a supertype of the return type")
			}
		case equalsOverridesEqualsOfAny:
			if scope != nil {
				failure = equalsOverridesEqualsOfAnyCheck(f, scope)
			}
		case featureIsSupported:
			if !ctx.Env.SupportsFeature(k.feature) {
				failure = &Diagnostic{Kind: Unsupported, Feature: k.feature}
			}
		}
		if failure != nil {
			return IllegalSignature, failure
		}
	}
	return SuccessCheck, nil
}

// IsOperatorWithReturnType is IsOperator of a function whose return type is deferred, checked
// with returnType (kotlinc's check reads the implicit type ref of such a function and throws).
func IsOperatorWithReturnType(ctx ts.Context, f sema.CallableSymbol, dispatchReceiver, returnType sema.TypeId) bool {
	if f.Kind() != sema.CallableFunction {
		return false
	}
	r, _ := checkWithReturnType(ctx, f, dispatchReceiver, nil, returnType)
	return r == SuccessCheck
}

// IsOperator is OperatorFunctionChecks.isOperator(function).isSuccess without scope session.
func IsOperator(ctx ts.Context, f sema.CallableSymbol, dispatchReceiver sema.TypeId) bool {
	if f.Kind() != sema.CallableFunction {
		return false
	}
	r, _ := Check(ctx, f, dispatchReceiver, nil)
	return r == SuccessCheck
}

// equalsOverridesEqualsOfAnyCheck is Checks.EqualsOverridesEqualsOfAny (CustomEqualsInValueClasses
// is not enabled in any released language version and not modeled).
func equalsOverridesEqualsOfAnyCheck(f sema.CallableSymbol, s ClassScope) *Diagnostic {
	if s.OverridesEqualsOfAny(f) || s.Class() == sema.StandardClassIDs().Any {
		return nil
	}
	d := illegal("must override 'equals()' in Any")
	if !s.IsRegularClass() {
		d.DeprecatingFeature, d.HasDeprecatingFeature = ts.ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects, true
	}
	return d
}

// outerOfCompanion is Checks.Returns.outerOfCompanionWhereDefined (companion block members are
// not modeled).
func outerOfCompanion(ctx ts.Context, f sema.CallableSymbol, returnType sema.TypeId) *Diagnostic {
	dc := f.Data().DispatchClass
	var outer sema.ClassId
	hasOuter := false
	if dc != 0 {
		if info, ok := ctx.Env.ClassInfo(dc); ok && info.Status.Has(sema.StatusCompanion) {
			outer, hasOuter = dc.Outer()
		}
	}
	if !hasOuter {
		return illegal("must be a member of companion")
	}
	returnType = ctx.FullyExpandedType(returnType)
	lower := returnType.LowerBoundIfFlexible()
	if lower.IsError() {
		return nil
	}
	mismatch := func(n, fl bool) *Diagnostic {
		return &Diagnostic{Kind: ReturnTypeMismatchWithOuterClass, Outer: outer, DueToNullability: n, DueToFlexibility: fl}
	}
	switch {
	case lower.Kind() != sema.KClass || lower.ClassId() != outer:
		return mismatch(false, false)
	case lower.IsMarkedNullable():
		return mismatch(true, false)
	case returnType.IsFlexible():
		return mismatch(false, true)
	}
	return nil
}
