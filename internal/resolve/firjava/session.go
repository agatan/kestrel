package firjava

// The session a Java class is converted and enhanced in (FirSession as FirJavaFacade and
// FirSignatureEnhancement see it), and the type environment Java code runs the type system
// with (port of crates/kestrel_resolve/src/java/session.rs).
//
//   - Binary Java classes belong to the library session of the classpath that loaded them
//     (LibrarySession: the classpath's JvmClassFileBasedSymbolProvider, the built-ins and the
//     synthetic function interfaces, as FirJvmSessionFactory.createLibrarySession).
//   - Java source classes belong to the source session of their module.
//
// javaAwareEnv wraps a session's Env: while a Java class header is being computed on the
// current goroutine, its type parameters only have their first-round bounds and the class has
// no published supertypes yet; the wrapper serves those partial values (upstream observes the
// same states through FirJavaTypeParameter.boundsEnhancementState).

import (
	"sync/atomic"

	"github.com/agatan/kestrel/internal/resolve/providers"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// JavaFeature is a LanguageFeature the Java facade and enhancement branch on.
type JavaFeature uint8

const (
	// SupportJavaErrorEnhancementOfArgumentsOfWarningLevelEnhanced (javaTypeUtils).
	SupportJavaErrorEnhancementOfArgumentsOfWarningLevelEnhanced JavaFeature = iota
	// CheckPackageInfoNullnessAnnotations (extractDefaultQualifiers of package-info).
	CheckPackageInfoNullnessAnnotations
	ForbidSyntheticPropertiesWithoutBaseJavaGetter
	// JavaSamConversionEqualsHashCode (off by default).
	JavaSamConversionEqualsHashCode
	DontCreateSyntheticPropertiesWithoutBaseJavaGetter
)

var javaFeatureNames = [...]string{"SupportJavaErrorEnhancementOfArgumentsOfWarningLevelEnhanced", "CheckPackageInfoNullnessAnnotations",
	"ForbidSyntheticPropertiesWithoutBaseJavaGetter", "JavaSamConversionEqualsHashCode", "DontCreateSyntheticPropertiesWithoutBaseJavaGetter"}

func (f JavaFeature) Name() string { return javaFeatureNames[f] }

// sinceVersion is sinceVersion (false: not enabled by default).
func (f JavaFeature) sinceVersion() (ts.LanguageVersion, bool) {
	switch f {
	case SupportJavaErrorEnhancementOfArgumentsOfWarningLevelEnhanced:
		return ts.Kotlin21, true
	case CheckPackageInfoNullnessAnnotations, DontCreateSyntheticPropertiesWithoutBaseJavaGetter:
		return ts.Kotlin24, true
	case ForbidSyntheticPropertiesWithoutBaseJavaGetter:
		return ts.Kotlin22, true
	}
	return ts.LanguageVersion{}, false
}

// LanguageSettings are the language settings Java loading depends on (languageVersionSettings
// and the javaTypeEnhancementState analysis flag).
type LanguageSettings struct {
	LanguageVersion ts.LanguageVersion
	// ExplicitFeatures are -XXLanguage:±Feature flags by upstream name; type system features
	// by value in ExplicitTypeSystemFeatures.
	ExplicitFeatures           map[string]bool
	ExplicitTypeSystemFeatures map[ts.LanguageFeature]bool
	EnhancementState           EnhancementState
}

// NewLanguageSettings are the defaults of a language version
// (JavaTypeEnhancementState.getDefault(languageVersion)).
func NewLanguageSettings(v ts.LanguageVersion) *LanguageSettings {
	return &LanguageSettings{LanguageVersion: v, EnhancementState: DefaultEnhancementState(v)}
}

func (s *LanguageSettings) Supports(f JavaFeature) bool {
	if on, ok := s.ExplicitFeatures[f.Name()]; ok {
		return on
	}
	v, ok := f.sinceVersion()
	return ok && v.AtMost(s.LanguageVersion)
}

func (s *LanguageSettings) SupportsTypeSystemFeature(f ts.LanguageFeature) bool {
	if on, ok := s.ExplicitTypeSystemFeatures[f]; ok {
		return on
	}
	return f.IsEnabledByDefault(s.LanguageVersion)
}

// Session is the FirSession Java declarations are loaded and enhanced in.
type Session interface {
	// ClassSymbol is symbolProvider.getClassLikeSymbolByClassId.
	ClassSymbol(id sema.ClassId) (sema.ClassSymbol, bool)
	// ClassAnnotations look up declaration annotations independently of the class's enhanced
	// header.
	ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool)
	// TypeEnv is session.typeContext's environment; Java code uses it through javaAwareEnv.
	TypeEnv() ts.Env
	Settings() *LanguageSettings
}

// javaAwareEnv is a session's Env that knows about Java class headers in progress.
type javaAwareEnv struct{ s Session }

// javaContext is the type context of Java code in s: the one s keeps (JavaContextHolder), or a
// new one (boxing the env allocates).
func javaContext(s Session) ts.Context {
	if h, ok := s.(JavaContextHolder); ok {
		return h.JavaContext()
	}
	return NewJavaContext(s)
}

// NewJavaContext is the type context of Java code in s.
func NewJavaContext(s Session) ts.Context { return ts.NewContext(javaAwareEnv{s}) }

// JavaContextHolder is a session that keeps its Java type context (NewJavaContext, built once).
type JavaContextHolder interface{ JavaContext() ts.Context }

func (e javaAwareEnv) ClassInfo(c sema.ClassId) (ts.ClassInfo, bool) {
	return e.s.TypeEnv().ClassInfo(c)
}
func (e javaAwareEnv) ClassTypeParameters(c sema.ClassId) []sema.TypeParamId {
	return e.s.TypeEnv().ClassTypeParameters(c)
}
func (e javaAwareEnv) ClassSupertypes(c sema.ClassId) ([]sema.TypeId, bool) {
	if sym, ok := e.s.ClassSymbol(c); ok {
		if d := sym.Data(); d.Origin.IsJava() {
			if _, done := d.Supertypes.Get(); !done {
				return supertypesOrPartial(sym), true
			}
		}
	}
	return e.s.TypeEnv().ClassSupertypes(c)
}
func (e javaAwareEnv) ExpandTypeAlias(t sema.TypeId) (sema.TypeId, bool) {
	return e.s.TypeEnv().ExpandTypeAlias(t)
}
func (e javaAwareEnv) TypeParameterBounds(p sema.TypeParamId) []sema.TypeId {
	if b, ok := p.Data().Bounds.Get(); ok {
		return b
	}
	return typeParameterBoundsOrPartial(p)
}
func (e javaAwareEnv) SupportsFeature(f ts.LanguageFeature) bool {
	return e.s.TypeEnv().SupportsFeature(f)
}
func (e javaAwareEnv) CorrespondingSupertypesCache() *ts.CorrespondingSupertypesCache {
	return e.s.TypeEnv().CorrespondingSupertypesCache()
}

// LibrarySession is the library session of one classpath
// (FirJvmSessionFactory.createLibrarySession): whatever providers are bound, in that order.
// Providers are bound after construction because the class file provider itself calls back
// into the Java facade of this session.
type LibrarySession struct {
	providers atomic.Pointer[providers.Composite]
	settings  *LanguageSettings
	cache     *ts.CorrespondingSupertypesCache
	javaCtx   ts.Context
}

func NewLibrarySession(settings *LanguageSettings) *LibrarySession {
	s := &LibrarySession{settings: settings, cache: ts.NewCorrespondingSupertypesCache()}
	s.javaCtx = NewJavaContext(s)
	return s
}

func (s *LibrarySession) JavaContext() ts.Context { return s.javaCtx }

// Bind binds the providers in lookup order. It panics when called twice.
func (s *LibrarySession) Bind(ps providers.Composite) {
	if !s.providers.CompareAndSwap(nil, &ps) {
		panic("firjava: library Java session bound twice")
	}
}

func (s *LibrarySession) bound() providers.Composite {
	p := s.providers.Load()
	if p == nil {
		panic("firjava: library Java session used before its providers were bound")
	}
	return *p
}

func (s *LibrarySession) ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool) {
	return s.bound().ClassAnnotations(id)
}
func (s *LibrarySession) ClassSymbol(id sema.ClassId) (sema.ClassSymbol, bool) {
	return s.bound().ClassLike(id)
}
func (s *LibrarySession) TypeEnv() ts.Env             { return s }
func (s *LibrarySession) Settings() *LanguageSettings { return s.settings }

func (s *LibrarySession) ClassInfo(c sema.ClassId) (ts.ClassInfo, bool) {
	sym, ok := s.ClassSymbol(c)
	if !ok {
		return ts.ClassInfo{}, false
	}
	st, ok := sym.Data().Status.Get()
	if !ok {
		return ts.ClassInfo{}, false
	}
	return ts.ClassInfo{Like: sym.Data().Like, Status: st}, true
}

func (s *LibrarySession) ClassTypeParameters(c sema.ClassId) []sema.TypeParamId {
	if sym, ok := s.ClassSymbol(c); ok {
		return sym.Data().TypeParameters
	}
	return nil
}

func (s *LibrarySession) ClassSupertypes(c sema.ClassId) ([]sema.TypeId, bool) {
	sym, ok := s.ClassSymbol(c)
	if !ok {
		return nil, false
	}
	d := sym.Data()
	if d.Like.Tag == sema.LikeTypeAlias {
		e, ok := d.AliasExpansion.Get()
		if !ok {
			return nil, false
		}
		return []sema.TypeId{e}, true
	}
	if st, ok := d.Supertypes.Get(); ok {
		return st, true
	}
	if d.Origin.IsJava() {
		return supertypesOrPartial(sym), true
	}
	// A Kotlin source class seen from Java sources before its SUPERTYPES phase: unknown.
	return nil, false
}

func (s *LibrarySession) ExpandTypeAlias(t sema.TypeId) (sema.TypeId, bool) {
	return ExpandTypeAlias(s, s.ClassSymbol, t)
}

func (s *LibrarySession) TypeParameterBounds(p sema.TypeParamId) []sema.TypeId {
	if b, ok := p.Data().Bounds.Get(); ok {
		return b
	}
	return typeParameterBoundsOrPartial(p)
}

func (s *LibrarySession) SupportsFeature(f ts.LanguageFeature) bool {
	return s.settings.SupportsTypeSystemFeature(f)
}
func (s *LibrarySession) CorrespondingSupertypesCache() *ts.CorrespondingSupertypesCache {
	return s.cache
}

// ExpandTypeAlias is fullyExpandedType for binary type aliases (whose expansions are
// deserialized): the recursive expansion with the alias arguments substituted, the use-site
// nullability applied and the abbreviation recorded.
func ExpandTypeAlias(env ts.Env, lookup func(sema.ClassId) (sema.ClassSymbol, bool), t sema.TypeId) (sema.TypeId, bool) {
	if t.Kind() != sema.KClass {
		return 0, false
	}
	sym, ok := lookup(t.ClassId())
	if !ok || sym.Data().Like.Tag != sema.LikeTypeAlias {
		return 0, false
	}
	expansion, ok := sym.Data().AliasExpansion.Get()
	if !ok {
		return 0, false
	}
	ctx := ts.NewContext(env)
	params := sym.Data().TypeParameters
	args := t.TypeArguments()
	result := substituteProjections(ctx, params, args, expansion)
	if t.Data().Nullable {
		result = ctx.WithNullability(result, true)
	}
	if deeper, ok := ExpandTypeAlias(env, lookup, result); ok {
		result = deeper
	}
	a := *result.Attrs()
	a.Abbreviation = t
	return result.WithAttrs(&a), true
}

func substituteProjections(ctx ts.Context, params []sema.TypeParamId, args []sema.Projection, t sema.TypeId) sema.TypeId {
	d := t.Data()
	switch d.Kind {
	case sema.KTypeParameter:
		for i, p := range params {
			if p != d.Param || i >= len(args) {
				continue
			}
			a, ok := args[i].TypeOrNone()
			if !ok {
				return ctx.NullableAnyType()
			}
			if d.Nullable {
				return ctx.WithNullability(a, true)
			}
			return a
		}
		return t
	case sema.KClass:
		as := d.Args()
		if len(as) == 0 {
			return t
		}
		out := make([]sema.Projection, len(as))
		for i, a := range as {
			if x, ok := a.TypeOrNone(); ok {
				out[i] = ts.ReplaceProjectionType(a, substituteProjections(ctx, params, args, x))
			} else {
				out[i] = a
			}
		}
		return ts.WithArguments(t, out)
	case sema.KFlexible:
		return ctx.MapTypesOrSelf(t, false, func(b sema.TypeId) (sema.TypeId, bool) { return substituteProjections(ctx, params, args, b), true })
	}
	return t
}

// isJavaTypeParameter: the type parameter belongs to a Java class or Java member.
func isJavaTypeParameter(p sema.TypeParamId) bool {
	o, ok := p.Data().Owner.Get()
	if !ok {
		return false
	}
	switch o.Kind {
	case sema.OwnerClass:
		return o.Class.Data().Origin.IsJava()
	case sema.OwnerCallable:
		return o.Callable.Data().Origin.IsJava()
	}
	return false
}
