package resolver

// Compiler plugin support: the FIR extension points the emulated plugins use and their
// registration per session. Port of crates/kestrel_resolve/src/plugins/{mod, predicates, allopen,
// noarg}.rs (kotlinc 2.4.21's FirExtensionRegistrar, FirExtensionService,
// FirDeclarationGenerationExtension, FirStatusTransformerExtension,
// FirRegisteredPluginAnnotations, DeclarationPredicate, FirPredicateBasedProviderImpl,
// AbstractFirSpecificAnnotationResolveTransformer, FirAllOpenStatusTransformer,
// AbstractSimpleClassPredicateMatchingService, AllOpenPluginNames, NoArgPluginNames; Kotlin
// project, Apache License 2.0); only the parts the emulated plugins need.
//
// - kotlinx.serialization: declaration generation (plugins_serialization.go);
// - all-open (incl. the spring/jpa/quarkus/micronaut presets): a status transformer;
// - no-arg: only the predicate service (its constructor is hidden from Kotlin code).
//
// Phases: annotation types of source classes are resolved on demand with the file's importing
// scopes (COMPILER_REQUIRED_ANNOTATIONS), cached per declaring session; the generation phase
// (plugins_generation.go) runs after IMPORTS and before SUPERTYPES; the STATUS phase applies the
// status transformers to the raw modality of source declarations.

import (
	"fmt"
	"slices"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
)

// Plugin ids of the `plugin:<id>:<option>=<value>` options.
const (
	allOpenPluginId = "org.jetbrains.kotlin.allopen"
	noArgPluginId   = "org.jetbrains.kotlin.noarg"
)

// pluginKeySerialization is SerializationPluginKey: the Plugin of OriginPlugin.
const pluginKeySerialization = 1

// PluginConfig is the compiler plugin configuration of a compilation.
type PluginConfig struct {
	// Serialization: kotlinx.serialization is on the plugin classpath.
	Serialization bool
	// AllOpenAnnotations are the all-open annotations (the plugin is registered only when
	// non-empty, AllOpenComponentRegistrar).
	AllOpenAnnotations []sema.FqName
	// NoArgAnnotations are the no-arg annotations, likewise.
	NoArgAnnotations []sema.FqName
}

// PluginConfigOf parses the plugin options of a compilation (`plugin:<pluginId>:<name>=<value>`,
// as the Kotlin Gradle plugin passes them) for the plugins on the plugin classpath.
func PluginConfigOf(serialization, allOpen, noArg bool, options []string) (PluginConfig, error) {
	c := PluginConfig{Serialization: serialization}
	for _, option := range options {
		rest, ok := strings.CutPrefix(option, "plugin:")
		if !ok {
			return c, fmt.Errorf("malformed compiler plugin option %q", option)
		}
		pluginId, assignment, ok := strings.Cut(rest, ":")
		if !ok {
			return c, fmt.Errorf("malformed compiler plugin option %q", option)
		}
		name, value, ok := strings.Cut(assignment, "=")
		if !ok {
			return c, fmt.Errorf("malformed compiler plugin option %q", option)
		}
		switch {
		case pluginId == allOpenPluginId && allOpen:
			// AllOpenCommandLineProcessor: ANNOTATION_OPTION, PRESET_OPTION.
			switch name {
			case "annotation":
				c.AllOpenAnnotations = append(c.AllOpenAnnotations, sema.ParseFqName(value))
			case "preset":
				for _, a := range allOpenPreset(value) {
					c.AllOpenAnnotations = append(c.AllOpenAnnotations, sema.ParseFqName(a))
				}
			default:
				return c, fmt.Errorf("unknown option %q of %s", name, allOpenPluginId)
			}
		case pluginId == noArgPluginId && noArg:
			// NoArgCommandLineProcessor: ANNOTATION_OPTION, PRESET_OPTION, INVOKE_INITIALIZERS_OPTION.
			switch name {
			case "annotation":
				c.NoArgAnnotations = append(c.NoArgAnnotations, sema.ParseFqName(value))
			case "preset":
				for _, a := range noArgPreset(value) {
					c.NoArgAnnotations = append(c.NoArgAnnotations, sema.ParseFqName(a))
				}
			case "invokeInitializers":
			default:
				return c, fmt.Errorf("unknown option %q of %s", name, noArgPluginId)
			}
		}
		// Options of plugins that are not emulated (or not on the classpath) are ignored.
	}
	return c, nil
}

var jpaAnnotations = []string{
	"javax.persistence.Entity", "javax.persistence.Embeddable", "javax.persistence.MappedSuperclass",
	"jakarta.persistence.Entity", "jakarta.persistence.Embeddable", "jakarta.persistence.MappedSuperclass",
}

// allOpenPreset is AllOpenPluginNames.SUPPORTED_PRESETS (unknown presets add nothing).
func allOpenPreset(name string) []string {
	switch name {
	case "spring":
		return []string{"org.springframework.stereotype.Component", "org.springframework.transaction.annotation.Transactional",
			"org.springframework.scheduling.annotation.Async", "org.springframework.cache.annotation.Cacheable",
			"org.springframework.boot.test.context.SpringBootTest", "org.springframework.validation.annotation.Validated"}
	case "quarkus":
		return []string{"javax.enterprise.context.ApplicationScoped", "javax.enterprise.context.RequestScoped"}
	case "micronaut":
		return []string{"io.micronaut.aop.Around", "io.micronaut.aop.Introduction", "io.micronaut.aop.InterceptorBinding", "io.micronaut.aop.InterceptorBindingDefinitions"}
	case "jpa":
		return jpaAnnotations
	}
	return nil
}

// noArgPreset is NoArgPluginNames.SUPPORTED_PRESETS.
func noArgPreset(name string) []string {
	if name == "jpa" {
		return jpaAnnotations
	}
	return nil
}

// ----------------------------------------------------------------------------- predicates

type predicateKind uint8

const (
	predAnnotatedWith predicateKind = iota
	predMetaAnnotatedWith
	predOr
)

// DeclarationPredicate is DeclarationPredicate (the forms the emulated plugins use).
type DeclarationPredicate struct {
	kind          predicateKind
	annotations   []sema.FqName
	includeItself bool
	left, right   *DeclarationPredicate
}

func annotatedPredicate(annotations []sema.FqName) *DeclarationPredicate {
	return &DeclarationPredicate{kind: predAnnotatedWith, annotations: annotations}
}

func metaAnnotatedPredicate(meta []sema.FqName, includeItself bool) *DeclarationPredicate {
	return &DeclarationPredicate{kind: predMetaAnnotatedWith, annotations: meta, includeItself: includeItself}
}

func (p *DeclarationPredicate) or(o *DeclarationPredicate) *DeclarationPredicate {
	return &DeclarationPredicate{kind: predOr, left: p, right: o}
}

// collect is predicate.annotations / predicate.metaAnnotations.
func (p *DeclarationPredicate) collect(annotations, meta *[]sema.FqName) {
	add := func(dst *[]sema.FqName, items []sema.FqName) {
		for _, i := range items {
			if !slices.Contains(*dst, i) {
				*dst = append(*dst, i)
			}
		}
	}
	switch p.kind {
	case predAnnotatedWith:
		add(annotations, p.annotations)
	case predMetaAnnotatedWith:
		add(meta, p.annotations)
	case predOr:
		p.left.collect(annotations, meta)
		p.right.collect(annotations, meta)
	}
}

// CompilerRequiredAnnotation is a resolved annotation of a source declaration (its class and
// whether the call has arguments).
type CompilerRequiredAnnotation struct {
	ClassId      sema.ClassId
	HasArguments bool
}

// resolvedAnnotations are the annotation classes of a source class-like declaration, resolved
// as at COMPILER_REQUIRED_ANNOTATIONS (importing scopes of the file, type aliases not
// expanded); unresolved annotations are left out. Empty for non-source classes. Cached in the
// declaring session.
func (r *Resolver) resolvedAnnotations(sym sema.ClassSymbol) []CompilerRequiredAnnotation {
	o := sym.Data().Origin
	if o.Kind != sema.OriginSource {
		return nil
	}
	cache := &r.Session(o.Session).Plugins.annotations
	if v, ok := cache.Load(sym); ok {
		return v.([]CompilerRequiredAnnotation)
	}
	v, _ := cache.LoadOrStore(sym, r.resolveAnnotations(sym))
	return v.([]CompilerRequiredAnnotation)
}

func (r *Resolver) resolveAnnotations(sym sema.ClassSymbol) []CompilerRequiredAnnotation {
	s, info, ok := r.SourceClass(sym)
	if !ok {
		return nil
	}
	file := s.File(info.FileIdx)
	decl := file.Arena.Decl(info.Decl)
	if len(decl.Annotations) == 0 {
		return nil
	}
	// classDeclarationsStack of the transformer: the outer classes and the class itself.
	containing := []sema.ClassSymbol{sym}
	for c := sym; ; {
		outer, ok := r.ContainingClass(s.Id, c)
		if !ok {
			break
		}
		containing = append(containing, outer)
		c = outer
	}
	slices.Reverse(containing)
	cfg := &TypeResolutionConfiguration{Scopes: FileScopesOf(r, s.Id, info.FileIdx).Scopes, ContainingClasses: containing}
	// expandTypeAliases = false: COMPILER_REQUIRED_ANNOTATIONS precedes SUPER_TYPES. Error type
	// refs are reported by the TYPES phase, which resolves the same refs again.
	tr := NewTypeResolver(r, s.Id, info.FileIdx, false)
	var out []CompilerRequiredAnnotation
	for _, a := range decl.Annotations {
		classId, ok := tr.ResolveAnnotationType(cfg, a)
		if !ok {
			continue
		}
		call, ok := file.Arena.Expr(a).Kind.(*hir.AnnotationCall)
		if !ok {
			panic(fmt.Sprintf("resolver: annotation %v of %v is %T", a, sym.ClassId(), file.Arena.Expr(a).Kind))
		}
		out = append(out, CompilerRequiredAnnotation{ClassId: classId, HasArguments: len(call.Arguments) > 0})
	}
	return out
}

// annotationClassIds are the annotation classes of any class-like symbol: resolved
// compiler-required annotations of sources, deserialized annotations of binaries.
func (r *Resolver) annotationClassIds(sym sema.ClassSymbol) []sema.ClassId {
	if sym.Data().Origin.Kind == sema.OriginSource {
		var out []sema.ClassId
		for _, a := range r.resolvedAnnotations(sym) {
			out = append(out, a.ClassId)
		}
		return out
	}
	as, _ := sym.Data().Annotations.Get()
	out := make([]sema.ClassId, len(as))
	for i, a := range as {
		out[i] = a.ClassId
	}
	return out
}

// predicateMatches is FirPredicateBasedProvider.matches(predicate, declaration) for a
// class-like symbol, from the point of view of session. Source declarations of a session are
// matched against the annotations their own session registered; binaries against all their
// annotations; plugin-generated declarations match nothing.
func (r *Resolver) predicateMatches(session sema.SessionId, p *DeclarationPredicate, sym sema.ClassSymbol) bool {
	o := sym.Data().Origin
	switch p.kind {
	case predOr:
		return r.predicateMatches(session, p.left, sym) || r.predicateMatches(session, p.right, sym)
	case predAnnotatedWith:
		switch o.Kind {
		case sema.OriginSource:
			registered := r.Session(o.Session).Plugins.registered.annotations
			for _, a := range r.resolvedAnnotations(sym) {
				fq := a.ClassId.FqName()
				if slices.Contains(p.annotations, fq) && slices.Contains(registered, fq) {
					return true
				}
			}
			return false
		case sema.OriginLocal, sema.OriginSynthetic, sema.OriginPlugin:
			return false
		}
		for _, c := range r.annotationClassIds(sym) {
			if slices.Contains(p.annotations, c.FqName()) {
				return true
			}
		}
		return false
	}
	// predMetaAnnotatedWith.
	lookup, meta := session, p.annotations
	switch o.Kind {
	case sema.OriginSource:
		registered := r.Session(o.Session).Plugins.registered.metaAnnotations
		lookup, meta = o.Session, nil
		for _, m := range p.annotations {
			if slices.Contains(registered, m) {
				meta = append(meta, m)
			}
		}
	case sema.OriginLocal, sema.OriginSynthetic, sema.OriginPlugin:
		return false
	}
	if len(meta) == 0 {
		return false
	}
	for _, a := range r.annotationClassIds(sym) {
		if r.markedWithMetaAnnotation(lookup, a, meta, p.includeItself, map[sema.ClassSymbol]bool{}) {
			return true
		}
	}
	return false
}

// markedWithMetaAnnotation is ConeKotlinType.markedWithMetaAnnotationImpl for the annotation
// class annotation.
func (r *Resolver) markedWithMetaAnnotation(session sema.SessionId, annotation sema.ClassId, meta []sema.FqName, includeItself bool, visited map[sema.ClassSymbol]bool) bool {
	symbol, ok := r.ClassLike(session, annotation)
	if !ok || symbol.Data().Like.Tag != sema.LikeClass || visited[symbol] {
		return false
	}
	visited[symbol] = true
	if slices.Contains(meta, symbol.ClassId().FqName()) {
		return includeItself
	}
	for _, a := range r.annotationClassIds(symbol) {
		if r.markedWithMetaAnnotation(session, a, meta, true, visited) {
			return true
		}
	}
	return false
}

// compilerRequiredAnnotation is getAnnotationByClassId over the compiler-required annotations
// of a source class.
func (r *Resolver) compilerRequiredAnnotation(sym sema.ClassSymbol, classId sema.ClassId) (CompilerRequiredAnnotation, bool) {
	for _, a := range r.resolvedAnnotations(sym) {
		if a.ClassId == classId {
			return a, true
		}
	}
	return CompilerRequiredAnnotation{}, false
}

// ----------------------------------------------------------------------------- session

// SessionPlugins are the compiler plugin extensions of one session (FirExtensionService) and
// the plugin caches of its source declarations.
type SessionPlugins struct {
	Config     PluginConfig
	generators []declarationGenerator
	allOpen    *allOpenTransformer
	noArg      *classPredicateMatcher
	registered struct{ annotations, metaAnnotations []sema.FqName }
	// annotations are the compiler-required annotations of this session's source classes.
	annotations sync.Map // sema.ClassSymbol -> []CompilerRequiredAnnotation
}

// NewSessionPlugins is FirExtensionRegistrar.configurePlugin of each configured plugin, then
// FirRegisteredPluginAnnotations.initialize.
func NewSessionPlugins(c PluginConfig) *SessionPlugins {
	p := &SessionPlugins{Config: c}
	var predicates []*DeclarationPredicate
	if c.Serialization {
		g := &serializationExtension{}
		p.generators = append(p.generators, g)
		predicates = append(predicates, g.predicates()...)
	}
	if len(c.AllOpenAnnotations) > 0 {
		p.allOpen = newAllOpenTransformer(c.AllOpenAnnotations)
		predicates = append(predicates, p.allOpen.predicate)
	}
	if len(c.NoArgAnnotations) > 0 {
		// FirNoArgPredicateMatcher: the no-arg constructor is hidden from Kotlin code
		// (@Deprecated(HIDDEN)), so only the predicate (and FirNoArgDeclarationChecker) remain.
		p.noArg = &classPredicateMatcher{predicate: annotatedOrMetaAnnotated(c.NoArgAnnotations)}
		predicates = append(predicates, p.noArg.predicate)
	}
	for _, pr := range predicates {
		pr.collect(&p.registered.annotations, &p.registered.metaAnnotations)
	}
	return p
}

// Enabled: some plugin is configured.
func (p *SessionPlugins) Enabled() bool {
	return p != nil && (len(p.generators) > 0 || p.allOpen != nil || len(p.registered.annotations) > 0 || len(p.registered.metaAnnotations) > 0)
}

// ----------------------------------------------------------------------------- status

// statusTarget is the declaration a status transformer is asked about.
type statusTarget struct {
	kind declStatusKind
	// class: the class of a regular class or type alias.
	class sema.ClassSymbol
	// containingClass of a callable (0: top level).
	containingClass sema.ClassSymbol
	isStatic        bool
	// accessorPropertyModality is the modality of the property of an accessor (its status is
	// resolved before the accessors).
	accessorPropertyModality sema.Modality
}

// transformRawModality is FirStatusResolver.applyExtensionTransformers on the raw modality
// (has false: not declared).
func (r *Resolver) transformRawModality(session sema.SessionId, t statusTarget, modality sema.Modality, has bool) (sema.Modality, bool) {
	p := r.Session(session).Plugins
	if p == nil || p.allOpen == nil || !p.allOpen.needTransformStatus(r, session, t) {
		return modality, has
	}
	explicit := has
	if t.kind == statusPropertyAccessor {
		explicit = true // the property's resolved modality
	}
	if !explicit {
		return sema.Open, true
	}
	return modality, has
}

// classPredicateMatcher is AbstractSimpleClassPredicateMatchingService: a class or one of its
// superclasses matches the predicate, cached per class.
type classPredicateMatcher struct {
	predicate *DeclarationPredicate
	cache     sync.Map // sema.ClassSymbol -> bool
	visiting  progressSet[sema.ClassSymbol]
}

// annotatedOrMetaAnnotated is `annotated(annotations) or metaAnnotated(annotations,
// includeItself = true)`.
func annotatedOrMetaAnnotated(annotations []sema.FqName) *DeclarationPredicate {
	return annotatedPredicate(annotations).or(metaAnnotatedPredicate(annotations, true))
}

// isAnnotated is isAnnotated(symbol); needs the resolved supertypes (STATUS phase and later).
func (m *classPredicateMatcher) isAnnotated(r *Resolver, session sema.SessionId, symbol sema.ClassSymbol) bool {
	if v, ok := m.cache.Load(symbol); ok {
		return v.(bool)
	}
	result := false
	// A class reaches itself through its supertypes only in erroneous cyclic hierarchies.
	if !m.visiting.guarded(symbol, func() {
		result = r.predicateMatches(session, m.predicate, symbol)
		for _, st := range r.Supertypes(symbol) {
			if result {
				break
			}
			// toRegularClassSymbol: type aliases are not followed.
			if st.Kind() != sema.KClass {
				continue
			}
			if s, ok := r.ClassLike(session, st.ClassId()); ok && s.Data().Like.Tag == sema.LikeClass && m.isAnnotated(r, session, s) {
				result = true
			}
		}
	}) {
		return false
	}
	v, _ := m.cache.LoadOrStore(symbol, result)
	return v.(bool)
}

// allOpenTransformer is FirAllOpenStatusTransformer with its FirAllOpenPredicateMatcher.
type allOpenTransformer struct {
	classPredicateMatcher
}

func newAllOpenTransformer(annotations []sema.FqName) *allOpenTransformer {
	return &allOpenTransformer{classPredicateMatcher{predicate: annotatedOrMetaAnnotated(annotations)}}
}

// NoArgAnnotated is session.noArgPredicateMatcher.isAnnotated(class): false without no-arg.
func (r *Resolver) NoArgAnnotated(session sema.SessionId, class sema.ClassSymbol) bool {
	p := r.Session(session).Plugins
	return p != nil && p.noArg != nil && p.noArg.isAnnotated(r, session, class)
}

var jvmRecord = sema.TopLevelClassId(sema.ParseFqName("kotlin.jvm"), sema.NewName("JvmRecord"))

// isValueClass: the raw (declared) status of a class has `value` or `inline`.
func (r *Resolver) isValueClass(class sema.ClassSymbol) bool {
	st := r.ClassStatus(class)
	return st.Has(sema.StatusValueClass) || st.Has(sema.StatusInline)
}

// rawModalityOf is rawStatus.modality of a class (has false: not declared).
func (r *Resolver) rawModalityOf(class sema.ClassSymbol) (sema.Modality, bool) {
	if f, d, ok := r.SourceClassDecl(class); ok {
		return memberscope.ModalityOfModifiers(f.Arena.Decl(d).Modifiers)
	}
	return r.ClassStatus(class).Modality, true
}

func (t *allOpenTransformer) needTransformStatus(r *Resolver, session sema.SessionId, target statusTarget) bool {
	switch target.kind {
	case statusRegularClass:
		k, ok := r.ClassKind(target.class)
		if !ok || k != sema.KindClass || r.isValueClass(target.class) || !t.isAnnotated(r, session, target.class) {
			return false
		}
		// hasAnnotationSafe(JVM_RECORD_ANNOTATION_CLASS_ID): a compiler-required annotation.
		_, record := r.compilerRequiredAnnotation(target.class, jvmRecord)
		return !record
	case statusTypeAlias:
		return false
	}
	parent := target.containingClass
	if parent == 0 || parent.Data().Like.Tag != sema.LikeClass || parent.ClassId().IsLocal() || target.isStatic {
		return false
	}
	// rawStatus.let { (it.isInline || it.isValue) && it.modality != ABSTRACT && it.modality != SEALED }.
	m, has := r.rawModalityOf(parent)
	if r.isValueClass(parent) && !(has && (m == sema.Abstract || m == sema.Sealed)) {
		return false
	}
	k, ok := r.ClassKind(parent)
	return ok && k == sema.KindClass && t.isAnnotated(r, session, parent)
}
