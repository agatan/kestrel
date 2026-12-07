package calls

// Port of crates/kestrel_resolve/src/calls/symbol_utils.rs: accessors of symbol data used by call
// resolution.

import (
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

var emptySignature = &sema.Signature{}

// typeParametersOf is fir.typeParameters of a callable: constructors use the own type
// parameters of the constructed class (constructorTypeParametersFromConstructedClass); the
// outer class type parameters an inner or local class captures stay the outer declaration's.
func typeParametersOf(s sema.CallableSymbol, classOf func(sema.ClassId) (sema.ClassSymbol, bool)) []sema.TypeParamId {
	d := s.Data()
	isTypeAliasConstructor := d.Origin.Kind == sema.OriginSynthetic && d.Origin.Synthetic == sema.SynTypeAliasConstructor
	if d.Kind == sema.CallableConstructor && len(d.TypeParameters) == 0 && !isTypeAliasConstructor && d.DispatchClass != 0 {
		if c, ok := classOf(d.DispatchClass); ok {
			all := c.Data().TypeParameters
			own := 0
			for own < len(all) && resolver.IsOwnTypeParameter(all[own], c) {
				own++
			}
			return all[:own]
		}
	}
	return d.TypeParameters
}

// signatureOf is the signature of a callable (empty for symbols without one).
func signatureOf(s sema.CallableSymbol) *sema.Signature {
	if sig, ok := s.Data().Signature.Get(); ok && sig != nil {
		return sig
	}
	return emptySignature
}

// receiverTypeOf is resolvedReceiverType (0: none).
func receiverTypeOf(s sema.CallableSymbol) sema.TypeId { return signatureOf(s).Receiver }

// statusOf is the resolved status (callables reach resolution after STATUS).
func statusOf(s sema.CallableSymbol) sema.Status { return memberscope.Status(s) }

func statusOpt(s sema.CallableSymbol) (sema.Status, bool) { return s.Data().Status.Get() }

func hasFlag(s sema.CallableSymbol, flag uint32) bool {
	st, ok := statusOpt(s)
	return ok && st.Has(flag)
}

func isStatic(s sema.CallableSymbol) bool { return hasFlag(s, sema.StatusStatic) }

func visibilityOf(s sema.CallableSymbol) sema.Visibility {
	if st, ok := statusOpt(s); ok {
		return st.Visibility
	}
	return sema.Public
}

func annotationsOf(s sema.CallableSymbol) []sema.AnnotationValue {
	as, _ := s.Data().Annotations.Get()
	return as
}

func classAnnotationsOf(c sema.ClassSymbol) []sema.AnnotationValue {
	as, _ := c.Data().Annotations.Get()
	return as
}

func hasAnnotation(s sema.CallableSymbol, id sema.ClassId) bool {
	for _, a := range annotationsOf(s) {
		if a.ClassId == id {
			return true
		}
	}
	return false
}

// hasLowPriorityAnnotation is hasLowPriorityAnnotation(annotations).
func hasLowPriorityAnnotation(s sema.CallableSymbol) bool {
	return hasAnnotation(s, sema.StandardClassIDs().Annotations.LowPriorityInOverloadResolution)
}

// isCompanionExtension (companion extensions are not supported: language feature disabled).
func isCompanionExtension(sema.CallableSymbol) bool { return false }

func parseVersion(s string) (ts.LanguageVersion, bool) {
	major, minor, ok := strings.Cut(s, ".")
	if !ok {
		return ts.LanguageVersion{}, false
	}
	minor, _, _ = strings.Cut(minor, ".")
	a, err1 := strconv.ParseUint(major, 10, 8)
	b, err2 := strconv.ParseUint(minor, 10, 8)
	if err1 != nil || err2 != nil {
		return ts.LanguageVersion{}, false
	}
	return ts.LanguageVersion{Major: uint8(a), Minor: uint8(b)}, true
}

// isDeprecatedHiddenAnnotations is getDeprecation(...)?.deprecationLevel == HIDDEN over
// resolved annotations: @Deprecated(level = HIDDEN) or @DeprecatedSinceKotlin(hiddenSince = v)
// with v <= apiVersion.
func isDeprecatedHiddenAnnotations(as []sema.AnnotationValue, api ts.LanguageVersion) bool {
	ids := sema.StandardClassIDs()
	for _, a := range as {
		switch a.ClassId {
		case ids.Annotations.Deprecated:
			for _, arg := range a.Arguments {
				if arg.Name.String() == "level" && arg.Value.Kind == sema.ConstEnum && arg.Value.Class == ids.DeprecationLevel && arg.Value.Name.String() == "HIDDEN" {
					return true
				}
			}
		case ids.Annotations.DeprecatedSinceKotlin:
			for _, arg := range a.Arguments {
				if arg.Name.String() == "hiddenSince" && arg.Value.Kind == sema.ConstString {
					if v, ok := parseVersion(arg.Value.S); ok && v.AtMost(api) {
						return true
					}
				}
			}
		}
	}
	return false
}

func isDeprecatedHidden(s sema.CallableSymbol, api ts.LanguageVersion) bool {
	return isDeprecatedHiddenAnnotations(annotationsOf(s), api)
}

func isClassDeprecatedHidden(c sema.ClassSymbol, api ts.LanguageVersion) bool {
	return isDeprecatedHiddenAnnotations(classAnnotationsOf(c), api)
}

// classKindOf is the classKind of a class-like symbol (false: a type alias).
func classKindOf(c sema.ClassSymbol) (sema.ClassKind, bool) {
	l := c.Data().Like
	return l.Class, l.Tag == sema.LikeClass
}

// isSingleton is classKind.isSingleton (objects and enum entries).
func isSingleton(c sema.ClassSymbol) bool {
	k, ok := classKindOf(c)
	return ok && (k == sema.KindObject || k == sema.KindEnumEntry)
}

func isInnerClass(c sema.ClassSymbol) bool {
	st, ok := c.Data().Status.Get()
	return ok && st.Has(sema.StatusInner)
}

// isInnerConstructor: the constructed class is inner.
func isInnerConstructor(s sema.CallableSymbol, classOf func(sema.ClassId) (sema.ClassSymbol, bool)) bool {
	d := s.Data().DispatchClass
	if d == 0 {
		return false
	}
	c, ok := classOf(d)
	return ok && isInnerClass(c)
}

func isOperator(s sema.CallableSymbol) bool { return hasFlag(s, sema.StatusOperator) }
func isInfix(s sema.CallableSymbol) bool    { return hasFlag(s, sema.StatusInfix) }

// isJavaOrEnhancement is isJavaOrEnhancement.
func isJavaOrEnhancement(s sema.CallableSymbol) bool {
	return memberscope.OriginalOrSelf(s).Data().Origin.IsJava()
}

// isLocalSymbol is symbol.isLocal.
func isLocalSymbol(s sema.CallableSymbol) bool {
	if s.Data().Origin.Kind == sema.OriginLocal {
		return true
	}
	switch s.Kind() {
	case sema.CallableLocalVariable, sema.CallableValueParameter, sema.CallableAnonymousFunction:
		return true
	}
	return false
}
