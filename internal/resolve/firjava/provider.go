package firjava

// Port of JavaSymbolProvider.kt and the FirJvmSessionFactory wiring via
// crates/kestrel_resolve/src/java/provider.rs.

import (
	"github.com/agatan/kestrel/internal/java"
	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/resolve/library"
	"github.com/agatan/kestrel/internal/resolve/providers"
	"github.com/agatan/kestrel/internal/sema"
)

// BinaryJavaClassFinder is the binary Java half of JvmClassFileBasedSymbolProvider
// (FirJavaFacade over class files).
type BinaryJavaClassFinder struct{ Facade *Facade }

func (b BinaryJavaClassFinder) FindJavaClassAnnotations(_ *classpath.Classpath, id sema.ClassId) ([]sema.AnnotationValue, bool) {
	return b.Facade.ClassAnnotations(id)
}

func (b BinaryJavaClassFinder) FindJavaClass(_ *classpath.Classpath, id sema.ClassId) (sema.ClassSymbol, bool) {
	return b.Facade.ClassSymbol(id)
}

// LibraryProviders is the library session of a classpath with Java support: the class file
// provider (Kotlin and Java classes), the built-ins, the optional annotation classes and the
// Java facade bound to them.
type LibraryProviders struct {
	Library             *library.JvmLibraryProvider
	Builtins            *library.BuiltinsProvider
	OptionalAnnotations *library.OptionalAnnotationClassesProvider
	Facade              *Facade
	Session             *LibrarySession
}

// NewLibraryProviders is FirJvmSessionFactory.createLibrarySession for one classpath; extra
// providers (the synthetic function interfaces) come after the built-ins.
func NewLibraryProviders(cp *classpath.Classpath, builtinsFallback *classpath.Classpath, o library.Options, settings *LanguageSettings,
	extra ...providers.SymbolProvider) *LibraryProviders {
	facade := NewFacade(java.NewSession(cp, nil, nil), FacadeKind{})
	lib := library.NewJvmLibraryProvider(cp, o, BinaryJavaClassFinder{facade})
	builtins := library.NewBuiltinsProvider(cp, builtinsFallback, o)
	session := NewLibrarySession(settings)
	ps := providers.Composite{lib, builtins}
	ps = append(ps, extra...)
	optional := library.NewOptionalAnnotationClassesProvider(lib)
	ps = append(ps, optional)
	session.Bind(ps)
	facade.Bind(session)
	return &LibraryProviders{Library: lib, Builtins: builtins, OptionalAnnotations: optional, Facade: facade, Session: session}
}

// SourceSymbolProvider is JavaSymbolProvider over the Java sources of a source session. The
// facade's model also sees the classpath (for resolving names in Java sources); only source
// classes are provided.
type SourceSymbolProvider struct{ Facade *Facade }

// NewSourceSymbolProvider creates the provider; bind the facade to the source session before
// use.
func NewSourceSymbolProvider(session sema.SessionId, cp *classpath.Classpath, sources []java.SourceFile, external java.ExternalClassProvider) *SourceSymbolProvider {
	model := java.NewSession(cp, sources, external).FindingSourceClassesByFileName()
	return &SourceSymbolProvider{Facade: NewFacade(model, FacadeKind{Source: true, Session: session})}
}

// Prefetch builds the index of the Java sources (callers run it in the background).
func (p *SourceSymbolProvider) Prefetch() { p.Facade.model.PrefetchSourceIndex() }

// hasTopLevelClassOf is hasTopLevelClassOf.
func (p *SourceSymbolProvider) hasTopLevelClassOf(id sema.ClassId) bool {
	names, err := p.Facade.model.SourceClassNamesInPackage(id.Package())
	if err != nil {
		p.Facade.report("Java source index: " + err.Error())
		return false
	}
	return contains(names, id.Relative().FirstSegment())
}

func (p *SourceSymbolProvider) ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool) {
	if !p.hasTopLevelClassOf(id) {
		return nil, false
	}
	return p.Facade.ClassAnnotations(id)
}

func (p *SourceSymbolProvider) ClassLike(id sema.ClassId) (sema.ClassSymbol, bool) {
	if !p.hasTopLevelClassOf(id) {
		return 0, false
	}
	return p.Facade.ClassSymbol(id)
}

func (p *SourceSymbolProvider) TopLevelCallables(dst []sema.CallableSymbol, _ sema.FqName, _ sema.Name) []sema.CallableSymbol {
	return dst
}

func (p *SourceSymbolProvider) HasPackage(pkg sema.FqName) bool { return p.Facade.HasPackage(pkg) }

func (p *SourceSymbolProvider) JdkModuleOfPackage(uint32, string) (string, bool, bool) {
	return "", false, false
}

// providerKotlinClasses are the Kotlin classes Java sources of a module see: its Kotlin sources
// and those of the modules it depends on, through their providers.
type providerKotlinClasses struct{ providers providers.Composite }

func (k providerKotlinClasses) KotlinClass(id sema.ClassId) (sema.ClassSymbol, bool) {
	return k.providers.ClassLike(id)
}

func (k providerKotlinClasses) Status(c sema.ClassSymbol) sema.Status {
	if s, ok := c.Data().Status.Get(); ok {
		return s
	}
	// Before STATUS: public final (the declared modifiers are not known here).
	return sema.Status{Visibility: sema.Public, Modality: sema.Final}
}

func (k providerKotlinClasses) Supertypes(c sema.ClassSymbol) ([]sema.TypeId, bool) {
	return c.Data().Supertypes.Get()
}

func (k providerKotlinClasses) TopLevelCallables(pkg sema.FqName, name sema.Name) []sema.CallableSymbol {
	return k.providers.TopLevelCallables(nil, pkg, name)
}

// NewJavaSourceProvider is JavaSymbolProvider over the Java sources of a JVM source session
// (FirJvmSessionFactory.createSourceSession): the facade resolves names in the session's Kotlin
// sources (kotlin, own then dependencies'), the Java sources and the library providers.
// facades are the file facade classes of the Kotlin files kotlin provides (FileFacadeClassId).
func NewJavaSourceProvider(session sema.SessionId, cp *classpath.Classpath, files []java.SourceFile, kotlin, lib providers.Composite,
	settings *LanguageSettings, facades map[sema.ClassId][]sema.FileId) *SourceSymbolProvider {
	external := &KotlinClassesForJava{Source: providerKotlinClasses{append(providers.Composite(nil), kotlin...)}, Facades: facades}
	p := NewSourceSymbolProvider(session, cp, files, external)
	js := NewLibrarySession(settings)
	ps := append(providers.Composite(nil), kotlin...)
	at := min(1, len(ps))
	ps = append(ps[:at], append(providers.Composite{p}, ps[at:]...)...)
	ps = append(ps, lib...)
	js.Bind(ps)
	p.Facade.Bind(js)
	return p
}
