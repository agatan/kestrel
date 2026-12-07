package resolver

// Port of session.rs: the FIR session runtime of one compilation (FirSession with its
// composite symbol provider, language settings and session components) and the
// typesystem.Env implementation backed by symbols.
//
// Provider order (FirCompositeSymbolProvider of a JVM source session, FirJvmSessionFactory):
// the module's Kotlin sources, its Java sources, then the source sessions it depends on (other
// compilations of the build, in classpath order), then the library session (the class-file
// provider, then the built-ins), then the synthetic FunctionN/SuspendFunctionN/KFunctionN
// provider. The first provider knowing a class wins; top-level callables are concatenated.
//
// Lazy phases and concurrency: header phases run per file in parallel; the SUPERTYPES phase of
// a class may be forced from any goroutine. Lazily computed results are published into Onces
// with Set (never GetOrInit): two goroutines racing on the same declaration both compute and
// the first publication wins, so mutually dependent computations can never block each other.

import (
	"fmt"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/providers"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// ----------------------------------------------------------------------------- settings

// JvmDefaultMode is JvmDefaultMode.
type JvmDefaultMode uint8

const (
	JvmDefaultDisable JvmDefaultMode = iota
	JvmDefaultEnable
	JvmDefaultNoCompatibility
)

// JvmDefaultModeFromCompilerValue is the value of -jvm-default= (JvmDefaultMode.fromStringOrNull)
// or of the older -Xjvm-default=.
func JvmDefaultModeFromCompilerValue(v string) (JvmDefaultMode, error) {
	switch v {
	case "disable":
		return JvmDefaultDisable, nil
	case "enable", "all-compatibility":
		return JvmDefaultEnable, nil
	case "no-compatibility", "all":
		return JvmDefaultNoCompatibility, nil
	}
	return 0, fmt.Errorf("unsupported JVM default mode %q", v)
}

// ExplicitApiMode is ExplicitApiMode.
type ExplicitApiMode uint8

const (
	ExplicitApiDisabled ExplicitApiMode = iota
	ExplicitApiStrict
	ExplicitApiWarning
)

// ExplicitApiModeFromCompilerValue is the value of -Xexplicit-api= (ExplicitApiMode.fromString).
func ExplicitApiModeFromCompilerValue(v string) (ExplicitApiMode, error) {
	switch v {
	case "strict":
		return ExplicitApiStrict, nil
	case "warning":
		return ExplicitApiWarning, nil
	case "disable":
		return ExplicitApiDisabled, nil
	}
	return 0, fmt.Errorf("unsupported explicit API mode %q", v)
}

// LanguageVersionSettings is LanguageVersionSettings: the language version plus explicit
// -XXLanguage:+-Feature flags.
type LanguageVersionSettings struct {
	LanguageVersion ts.LanguageVersion
	// ExplicitFeatures are the explicitly enabled/disabled features by upstream name.
	ExplicitFeatures map[string]bool
	// ExplicitApiMode is AnalysisFlags.explicitApiMode (-Xexplicit-api).
	ExplicitApiMode ExplicitApiMode
	// ExplicitReturnTypes is AnalysisFlags.explicitReturnTypes (-XXexplicit-return-types).
	ExplicitReturnTypes ExplicitApiMode
	// ReturnValueChecker: AnalysisFlags.returnValueCheckerMode (-Xreturn-value-checker) is not
	// DISABLED.
	ReturnValueChecker bool
	// JvmDefaultMode is JvmAnalysisFlags.jvmDefaultMode (-jvm-default).
	JvmDefaultMode JvmDefaultMode
	// JvmTargetMajor is the class file major version of -jvm-target (JvmTarget.majorVersion; 0:
	// not known, no check needs it).
	JvmTargetMajor uint16
}

// ParseJvmTarget is JvmTarget.fromString: the major version of a -jvm-target value.
func ParseJvmTarget(v string) (uint16, error) {
	if v == "1.8" {
		return 52, nil
	}
	n, err := strconv.Atoi(v)
	if err != nil || n < 9 || n > 30 {
		return 0, fmt.Errorf("unknown JVM target %q", v)
	}
	return uint16(44 + n), nil
}

// JvmTargetDescription is JvmTarget.getDescription(majorVersion).
func JvmTargetDescription(major uint16) string {
	if major == 52 {
		return "1.8"
	}
	return strconv.Itoa(int(major) - 44)
}

// DefaultLanguageVersionSettings: LanguageVersion.LATEST_STABLE of the ported compiler.
func DefaultLanguageVersionSettings() LanguageVersionSettings {
	return LanguageVersionSettings{LanguageVersion: ts.LatestStable, JvmDefaultMode: JvmDefaultEnable}
}

// ExplicitApiModeActive: AnalysisFlags.explicitApiMode is strict or warning.
func (s *LanguageVersionSettings) ExplicitApiModeActive() bool {
	return s.ExplicitApiMode != ExplicitApiDisabled
}

// Supports is supportsFeature.
func (s *LanguageVersionSettings) Supports(f ts.LanguageFeature) bool {
	if on, ok := s.ExplicitFeatures[f.String()]; ok {
		return on
	}
	return f.IsEnabledByDefault(s.LanguageVersion)
}

// ParseLanguageVersion parses -language-version.
func ParseLanguageVersion(v string) (ts.LanguageVersion, error) {
	var major, minor string
	for i := 0; i < len(v); i++ {
		if v[i] == '.' {
			major, minor = v[:i], v[i+1:]
			for j := 0; j < len(minor); j++ {
				if minor[j] == '.' {
					minor = minor[:j]
					break
				}
			}
			break
		}
	}
	a, err1 := strconv.ParseUint(major, 10, 8)
	b, err2 := strconv.ParseUint(minor, 10, 8)
	if err1 != nil || err2 != nil {
		return ts.LanguageVersion{}, fmt.Errorf("unsupported -language-version %q", v)
	}
	return ts.LanguageVersion{Major: uint8(a), Minor: uint8(b)}, nil
}

// ----------------------------------------------------------------------------- providers

// LibraryProviders are the binary dependency providers of a session
// (FirJvmSessionFactory.createLibrarySession).
type LibraryProviders struct {
	// Library is JvmClassFileBasedSymbolProvider over the binary classpath (nil: none).
	Library providers.SymbolProvider
	// Builtins is FirJvmBuiltinsSymbolProvider (nil: none).
	Builtins providers.SymbolProvider
	// JavaSources is the JavaSymbolProvider over the module's Java sources (nil: none).
	JavaSources providers.SymbolProvider
	// FriendRoots are the root keys of binary classpath entries that are friend paths: their
	// internal declarations are visible.
	FriendRoots []uint32
	// JavaModulePath are the explicit Java modules of the dependencies on the module path
	// (-Xmodule-path): access to their packages is checked against their exports.
	JavaModulePath []ModulePathModule
}

// ModulePathModule is a dependency session on the module path with its module-info.java.
type ModulePathModule struct {
	Session sema.SessionId
	Name    string
	// ExportedPackages are the packages exported to every module (dotted names).
	ExportedPackages []string
}

// SourceClassInfo is the location of a source class-like declaration and its SUPERTYPES side
// table.
type SourceClassInfo struct {
	FileIdx uint32
	Decl    sema.DeclId
	// RawSupertypes are the supertype refs resolved but not yet checked for loops
	// (SupertypeComputationStatus.Computed).
	RawSupertypes sema.Once[*RawSupertypes]
}

// ResolveSession is one FIR source session (a Kotlin compilation).
type ResolveSession struct {
	// fixedHierarchies and libraryClassFiles memoize libraryHierarchyFixed and
	// libraryClassFileOf by JVM internal name.
	fixedHierarchies, libraryClassFiles sync.Map
	Id                                  sema.SessionId
	Name                                string
	Sources                             *SourceProvider
	// Dependencies are the source sessions on the classpath, in classpath order.
	Dependencies []sema.SessionId
	// Friends are the sessions whose internal declarations are visible.
	Friends   []sema.SessionId
	Language  LanguageVersionSettings
	Providers LibraryProviders
	// Plugins are the compiler plugin extensions registered for this compilation
	// (FirExtensionService).
	Plugins *SessionPlugins

	supertypesCache *ts.CorrespondingSupertypesCache
	typeContext     atomic.Pointer[ts.Context]
	classMemo       denseIdMemo[sema.ClassId, sema.ClassSymbol]
	// aliases mirror classMemo for ExpandTypeAlias (aliasbits.go).
	aliases     aliasBits
	packageMemo idMemo[sema.FqName, uint32]
	// callableMemo are the top-level callables by (package, name): the session's sources, Java
	// sources, source dependencies, libraries and built-ins (cleared with classMemo).
	callableMemo memo[packageAndName, []sema.CallableSymbol]
	classes      map[sema.ClassSymbol]*SourceClassInfo
	// parents are, per file (session file index), the containing class declaration of each
	// non-local declaration.
	parents       [][]sema.DeclId
	imports       []sema.Once[*FileImports]
	fileScopes    []sema.Once[*FileScopes]
	defaultScopes sema.Once[*DefaultImportingScopes]
	// annotationClasses are, per file, the classes of the annotation calls of non-local
	// declarations (TYPES phase).
	annotationClasses []sema.Once[map[sema.ExprId]sema.ClassId]
	// aliasedAnnotationTypes are, per file, the resolved types (with the alias as abbreviation)
	// of the annotation calls whose type ref names a type alias (TYPES phase).
	aliasedAnnotationTypes []sema.Once[map[sema.ExprId]sema.TypeId]
	// cyclicTypeParameterBounds are, by file, the declared bounds of the type parameters whose
	// bounds are cyclic (their symbols have an error bound instead; ConeCyclicTypeBound.bounds).
	cyclicTypeParameterBounds []sema.Once[map[sema.TypeParamId][]sema.TypeId]
}

func NewResolveSession(id sema.SessionId, name string, sources *SourceProvider, dependencies, friends []sema.SessionId, language LanguageVersionSettings,
	providers LibraryProviders) *ResolveSession {
	s := &ResolveSession{Id: id, Name: name, Sources: sources, Dependencies: dependencies, Friends: friends, Language: language, Providers: providers, Plugins: NewSessionPlugins(PluginConfig{}),
		supertypesCache: ts.NewCorrespondingSupertypesCache(), classes: map[sema.ClassSymbol]*SourceClassInfo{}}
	for fi, file := range sources.Files {
		p := make([]sema.DeclId, len(file.Arena.Decls))
		var walk func(d, parent sema.DeclId)
		walk = func(d, parent sema.DeclId) {
			p[d.Idx()] = parent
			if c, ok := file.Arena.Decl(d).Kind.(*hir.ClassDecl); ok {
				for _, m := range c.Declarations {
					walk(m, d)
				}
			}
		}
		for _, d := range file.Declarations {
			walk(d, 0)
		}
		s.parents = append(s.parents, p)
		for di, sym := range sources.FileSymbols[fi].DeclSymbols {
			if sym.Kind == DeclClass {
				s.classes[sym.Class] = &SourceClassInfo{FileIdx: uint32(fi), Decl: sema.DeclIdOf(di)}
			}
		}
	}
	n := len(sources.Files)
	s.imports = make([]sema.Once[*FileImports], n)
	s.fileScopes = make([]sema.Once[*FileScopes], n)
	s.annotationClasses = make([]sema.Once[map[sema.ExprId]sema.ClassId], n)
	s.aliasedAnnotationTypes = make([]sema.Once[map[sema.ExprId]sema.TypeId], n)
	s.cyclicTypeParameterBounds = make([]sema.Once[map[sema.TypeParamId][]sema.TypeId], n)
	return s
}

func (s *ResolveSession) File(idx uint32) *hir.File { return s.Sources.Files[idx] }

// ----------------------------------------------------------------------------- resolver

type fileLoc struct {
	session sema.SessionId
	idx     uint32
}

var noFileLoc = fileLoc{session: ^sema.SessionId(0), idx: ^uint32(0)}

// Resolver is all sessions of the analysis plus shared state (FirProjectSessionProvider +
// reporting).
type Resolver struct {
	Sessions []*ResolveSession
	// fileLocs are FileId -> (session, index in the session's files).
	fileLocs []fileLoc
	Sink     *DiagnosticSink
	scopes   scopeSessions
	// implicitReturnTypes is the body phase's implicit return type computation (nil: none).
	implicitReturnTypes atomic.Pointer[func(sema.CallableSymbol) sema.TypeId]
}

func NewResolver(sessions []*ResolveSession) *Resolver {
	max := 0
	for _, s := range sessions {
		for _, f := range s.Sources.Files {
			if i := f.Id.Idx() + 1; i > max {
				max = i
			}
		}
	}
	locs := make([]fileLoc, max)
	for i := range locs {
		locs[i] = noFileLoc
	}
	for i, s := range sessions {
		if int(s.Id) != i {
			panic("resolver: sessions must be indexed by id")
		}
		for fi, f := range s.Sources.Files {
			locs[f.Id.Idx()] = fileLoc{s.Id, uint32(fi)}
		}
	}
	r := &Resolver{Sessions: sessions, fileLocs: locs}
	r.Sink = &DiagnosticSink{r: r}
	return r
}

func (r *Resolver) Session(id sema.SessionId) *ResolveSession { return r.Sessions[id] }

// FileLoc is the session and session-local index of a source file.
func (r *Resolver) FileLoc(file sema.FileId) (sema.SessionId, uint32) {
	l := r.fileLocs[file.Idx()]
	if l == noFileLoc {
		panic(fmt.Sprintf("resolver: unknown file %v", file))
	}
	return l.session, l.idx
}

func (r *Resolver) HirFile(file sema.FileId) *hir.File {
	s, i := r.FileLoc(file)
	return r.Session(s).File(i)
}

// Env is session.typeContext's view of the symbol layer for one session.
func (r *Resolver) Env(session sema.SessionId) SessionEnv { return SessionEnv{r, session} }

// TypeContext is ts.NewContext(r.Env(session)), made once per session (an environment boxed in
// the context's interface is an allocation; type contexts are made in hot paths).
func (r *Resolver) TypeContext(session sema.SessionId) ts.Context {
	s := r.Session(session)
	if c := s.typeContext.Load(); c != nil {
		return *c
	}
	c := ts.NewContext(r.Env(session))
	s.typeContext.CompareAndSwap(nil, &c)
	return *s.typeContext.Load()
}

// ---------------------------------------------------------------- composite provider

// ClassLike is session.symbolProvider.getClassLikeSymbolByClassId(id).
func (r *Resolver) ClassLike(session sema.SessionId, id sema.ClassId) (sema.ClassSymbol, bool) {
	s := r.Session(session)
	c := s.classMemo.getOrCompute(id, func() sema.ClassSymbol {
		c, _ := r.classLikeUncached(s, id)
		return c
	})
	return c, c != 0
}

// ClassOfType is ConeClassLikeLookupTag.toSymbol(session) of a class type: the class its lookup
// tag is bound to (a redeclared class the type resolver resolved), else the provider's class
// of its ClassId.
func (r *Resolver) ClassOfType(session sema.SessionId, t sema.TypeId) (sema.ClassSymbol, bool) {
	if a := t.Attrs(); a != nil && a.BoundClass != 0 {
		return a.BoundClass, true
	}
	return r.ClassLike(session, t.ClassId())
}

// TypeAlias is the type alias id names in session, if it names one.
func (r *Resolver) TypeAlias(session sema.SessionId, id sema.ClassId) (sema.ClassSymbol, bool) {
	c, ok := r.ClassLike(session, id)
	if ok && c.Data().Like.Tag == sema.LikeTypeAlias {
		return c, true
	}
	return 0, false
}

func (r *Resolver) classLikeUncached(s *ResolveSession, id sema.ClassId) (sema.ClassSymbol, bool) {
	if id.IsLocal() {
		// Local classes are registered by body resolution (fixed-symbol lookup tags).
		return localClass(id)
	}
	if c, ok := s.Sources.ClassLike(id); ok {
		return c, true
	}
	if c, ok := r.generatedNestedClass(s.Id, id); ok {
		return c, true
	}
	if p := s.Providers.JavaSources; p != nil {
		if c, ok := p.ClassLike(id); ok {
			return c, true
		}
	}
	for _, d := range s.Dependencies {
		if c, ok := r.Session(d).Sources.ClassLike(id); ok {
			return c, true
		}
	}
	if p := s.Providers.Library; p != nil {
		if c, ok := p.ClassLike(id); ok {
			return c, true
		}
	}
	// Java sources of dependency modules: kotlinc sees them as classes on the classpath, after
	// the JDK and the binaries (a dependency's java.util.Date does not shadow the JDK's).
	for _, d := range s.Dependencies {
		if p := r.Session(d).Providers.JavaSources; p != nil {
			if c, ok := p.ClassLike(id); ok {
				return c, true
			}
		}
	}
	if p := s.Providers.Builtins; p != nil {
		if c, ok := p.ClassLike(id); ok {
			return c, true
		}
	}
	return SyntheticFunctionInterface(id)
}

// generatedNestedClass is FirExtensionDeclarationsSymbolProvider.generateClassLikeDeclaration
// for nested class ids (right after the sources): the class a compiler plugin generated into
// the outer class.
func (r *Resolver) generatedNestedClass(session sema.SessionId, id sema.ClassId) (sema.ClassSymbol, bool) {
	outerId, ok := id.Outer()
	if !ok {
		return 0, false
	}
	outer, ok := r.ClassLike(session, outerId)
	if !ok {
		return 0, false
	}
	g, ok := outer.Data().Generated.Get()
	if !ok || g == nil {
		return 0, false
	}
	return g.Class(id.ShortName())
}

// ClearClassMemos forgets the memoized class lookups of every session: classes generated by
// compiler plugins become visible after the plugin generation phase.
func (r *Resolver) ClearClassMemos() {
	for _, s := range r.Sessions {
		s.classMemo.clear()
		s.aliases.clear()
		s.callableMemo.clear()
	}
}

// TopLevelCallables is getTopLevelCallableSymbolsTo.
func (r *Resolver) TopLevelCallables(dst []sema.CallableSymbol, session sema.SessionId, pkg sema.FqName, name sema.Name) []sema.CallableSymbol {
	s := r.Session(session)
	found := s.callableMemo.getOrCompute(packageAndName{pkg, name}, func() []sema.CallableSymbol {
		var all []sema.CallableSymbol
		all = s.Sources.TopLevelCallables(all, pkg, name)
		if p := s.Providers.JavaSources; p != nil {
			all = p.TopLevelCallables(all, pkg, name)
		}
		for _, d := range s.Dependencies {
			all = r.Session(d).Sources.TopLevelCallables(all, pkg, name)
		}
		if p := s.Providers.Library; p != nil {
			all = p.TopLevelCallables(all, pkg, name)
		}
		if p := s.Providers.Builtins; p != nil {
			all = p.TopLevelCallables(all, pkg, name)
		}
		return all
	})
	return append(dst, found...)
}

// sourceClassLikeExists: id names a class-like of the project's sources visible from session
// (Kotlin or Java, of the session or a dependency, or plugin-generated); local ids count.
func (r *Resolver) sourceClassLikeExists(session sema.SessionId, id sema.ClassId) bool {
	if id.IsLocal() {
		return true
	}
	s := r.Session(session)
	if _, ok := s.Sources.ClassLike(id); ok {
		return true
	}
	if _, ok := r.generatedNestedClass(s.Id, id); ok {
		return true
	}
	if p := s.Providers.JavaSources; p != nil {
		if _, ok := p.ClassLike(id); ok {
			return true
		}
	}
	for _, d := range s.Dependencies {
		dep := r.Session(d)
		if _, ok := dep.Sources.ClassLike(id); ok {
			return true
		}
		if p := dep.Providers.JavaSources; p != nil {
			if _, ok := p.ClassLike(id); ok {
				return true
			}
		}
	}
	return false
}

// classFileSupertypes reads the direct supertypes of a library class file
// (library.JvmLibraryProvider).
type classFileSupertypes interface {
	ClassFileSupertypes(internalName string) (supers []string, kotlin, found bool, err error)
}

// libraryClassFile is what libraryHierarchyFixed needs of one class file: its direct
// supertypes, or plain false when it cannot vouch for the class (no class file, an unreadable
// one, Kotlin metadata, or a class of the project's sources by that name).
type libraryClassFile struct {
	supers []string
	plain  bool
}

// libraryHierarchyFixed: the class of the JVM internal name has a class file on the session's
// library classpath, and so has each of its supertypes, transitively, none of them a class of
// the project's sources nor a Kotlin class (whose supertypes are those of its metadata, which
// the header does not give: it stays on the safe side), all read from the class files without
// building the classes. Then the class's members, statuses and renderings are the library's
// and do not change during the analysis. The answer depends on the class graph only (a walk
// over all of it, memoized per root, cycles included), never on the order of the queries.
// A missing or unreadable class file answers false: the import check stays in the header
// phases, where the error surfaces as before.
func (r *Resolver) libraryHierarchyFixed(session sema.SessionId, internalName string) bool {
	s := r.Session(session)
	if v, ok := s.fixedHierarchies.Load(internalName); ok {
		return v.(bool)
	}
	fixed := true
	seen := map[string]bool{internalName: true}
	for queue := []string{internalName}; len(queue) > 0 && fixed; {
		name := queue[0]
		queue = queue[1:]
		f := r.libraryClassFileOf(session, name)
		if !f.plain {
			fixed = false
			break
		}
		for _, super := range f.supers {
			if !seen[super] {
				seen[super] = true
				queue = append(queue, super)
			}
		}
	}
	v, _ := s.fixedHierarchies.LoadOrStore(internalName, fixed)
	return v.(bool)
}

// libraryClassFileOf reads one class file for libraryHierarchyFixed (memoized per session).
func (r *Resolver) libraryClassFileOf(session sema.SessionId, internalName string) libraryClassFile {
	s := r.Session(session)
	if v, ok := s.libraryClassFiles.Load(internalName); ok {
		return v.(libraryClassFile)
	}
	f := libraryClassFile{}
	source := false
	for _, id := range classIdsOfInternalName(internalName) {
		source = source || r.sourceClassLikeExists(session, id)
	}
	if reader, ok := s.Providers.Library.(classFileSupertypes); ok && !source {
		supers, kotlin, found, err := reader.ClassFileSupertypes(internalName)
		f = libraryClassFile{supers: supers, plain: err == nil && found && !kotlin}
	}
	v, _ := s.libraryClassFiles.LoadOrStore(internalName, f)
	return v.(libraryClassFile)
}

// classIdsOfInternalName are the class ids a JVM internal name can stand for: with '$' as the
// nested class separator, and as one name.
func classIdsOfInternalName(name string) []sema.ClassId {
	nested := sema.ParseClassId(strings.ReplaceAll(name, "$", "."))
	if !strings.Contains(name, "$") {
		return []sema.ClassId{nested}
	}
	return []sema.ClassId{nested, sema.ParseClassId(name)}
}

// sourceTopLevelCallablesExist: the project's sources visible from session declare a top-level
// callable pkg.name.
func (r *Resolver) sourceTopLevelCallablesExist(session sema.SessionId, pkg sema.FqName, name sema.Name) bool {
	s := r.Session(session)
	if len(s.Sources.TopLevelCallables(nil, pkg, name)) != 0 {
		return true
	}
	if p := s.Providers.JavaSources; p != nil && len(p.TopLevelCallables(nil, pkg, name)) != 0 {
		return true
	}
	for _, d := range s.Dependencies {
		if len(r.Session(d).Sources.TopLevelCallables(nil, pkg, name)) != 0 {
			return true
		}
	}
	return false
}

// HasPackage is hasPackage.
func (r *Resolver) HasPackage(session sema.SessionId, pkg sema.FqName) bool {
	s := r.Session(session)
	return s.packageMemo.getOrCompute(pkg, func() uint32 {
		if r.hasPackageUncached(s, pkg) {
			return 1
		}
		return 0
	}) == 1
}

func (r *Resolver) hasPackageUncached(s *ResolveSession, pkg sema.FqName) bool {
	if s.Sources.HasPackage(pkg) || (s.Providers.JavaSources != nil && s.Providers.JavaSources.HasPackage(pkg)) {
		return true
	}
	for _, d := range s.Dependencies {
		dep := r.Session(d)
		if dep.Sources.HasPackage(pkg) || (dep.Providers.JavaSources != nil && dep.Providers.JavaSources.HasPackage(pkg)) {
			return true
		}
	}
	return (s.Providers.Library != nil && s.Providers.Library.HasPackage(pkg)) || (s.Providers.Builtins != nil && s.Providers.Builtins.HasPackage(pkg)) ||
		syntheticFunctionPackage(pkg)
}

// ---------------------------------------------------------------- source declarations

// SourceClass is the source location of a class-like symbol declared in Kotlin sources.
func (r *Resolver) SourceClass(sym sema.ClassSymbol) (*ResolveSession, *SourceClassInfo, bool) {
	o := sym.Data().Origin
	if o.Kind != sema.OriginSource {
		return nil, nil, false
	}
	s := r.Session(o.Session)
	i, ok := s.classes[sym]
	return s, i, ok
}

// SourceClassDecl is the HIR declaration of a source class-like symbol.
func (r *Resolver) SourceClassDecl(sym sema.ClassSymbol) (*hir.File, sema.DeclId, bool) {
	s, i, ok := r.SourceClass(sym)
	if !ok {
		return nil, 0, false
	}
	return s.File(i.FileIdx), i.Decl, true
}

func (r *Resolver) sourceModifiers(sym sema.ClassSymbol) (hir.Modifiers, bool) {
	f, d, ok := r.SourceClassDecl(sym)
	if !ok {
		return 0, false
	}
	return f.Arena.Decl(d).Modifiers, true
}

// IsInner is FirRegularClass.isInner (declared modifier before the STATUS phase).
func (r *Resolver) IsInner(sym sema.ClassSymbol) bool {
	if st, ok := sym.Data().Status.Get(); ok {
		return st.Has(sema.StatusInner)
	}
	m, ok := r.sourceModifiers(sym)
	return ok && m.Has(hir.ModInner)
}

func (r *Resolver) IsCompanion(sym sema.ClassSymbol) bool {
	if st, ok := sym.Data().Status.Get(); ok {
		return st.Has(sema.StatusCompanion)
	}
	m, ok := r.sourceModifiers(sym)
	return ok && m.Has(hir.ModCompanion)
}

// ClassKind is the class kind (false: an anonymous object or a type alias).
func (r *Resolver) ClassKind(sym sema.ClassSymbol) (sema.ClassKind, bool) {
	l := sym.Data().Like
	return l.Class, l.Tag == sema.LikeClass
}

// Modality is the modality (resolved status, or the provisional status of a source class).
func (r *Resolver) Modality(sym sema.ClassSymbol) sema.Modality { return r.ClassStatus(sym).Modality }

// ClassStatus is the resolved status, or for source classes before the STATUS phase the status
// computed from declared modifiers with FIR's defaults (FirStatusResolver for classes).
func (r *Resolver) ClassStatus(sym sema.ClassSymbol) sema.Status {
	if st, ok := sym.Data().Status.Get(); ok {
		return st
	}
	f, d, ok := r.SourceClassDecl(sym)
	if !ok {
		panic(fmt.Sprintf("resolver: class %v of origin %v has no status", sym.ClassId(), sym.Data().Origin.Kind))
	}
	return ProvisionalClassStatus(f, d)
}

// OwnTypeParameterCount is the number of own type parameters (excluding the
// FirOuterClassTypeParameterRefs of inner classes).
func (r *Resolver) OwnTypeParameterCount(sym sema.ClassSymbol) int {
	n := 0
	for _, p := range sym.Data().TypeParameters {
		if IsOwnTypeParameter(p, sym) {
			n++
		}
	}
	return n
}

// ContainingClass is FirClassLikeSymbol.getContainingDeclaration: the outer class of a nested
// class-like.
func (r *Resolver) ContainingClass(session sema.SessionId, sym sema.ClassSymbol) (sema.ClassSymbol, bool) {
	outer, ok := sym.ClassId().Outer()
	if !ok {
		return 0, false
	}
	if s, info, ok := r.SourceClass(sym); ok {
		parent := s.parents[info.FileIdx][info.Decl.Idx()]
		if parent == 0 {
			return 0, false
		}
		ps := s.Sources.FileSymbols[info.FileIdx].Get(parent)
		if ps.Kind != DeclClass {
			panic(fmt.Sprintf("resolver: parent of %v is %+v", sym.ClassId(), ps))
		}
		return ps.Class, true
	}
	return r.ClassLike(session, outer)
}

// IsDeprecationLevelHidden is isDeprecationLevelHidden for classifiers whose annotations are
// known.
func (r *Resolver) IsDeprecationLevelHidden(sym sema.ClassSymbol) bool {
	as, ok := sym.Data().Annotations.Get()
	if !ok {
		as = earlyDeprecations(r, sym)
	}
	ids := sema.StandardClassIDs()
	for _, a := range as {
		if a.ClassId != ids.Annotations.Deprecated {
			continue
		}
		for _, arg := range a.Arguments {
			if arg.Name.String() == "level" && arg.Value.Kind == sema.ConstEnum && arg.Value.Class == ids.DeprecationLevel && arg.Value.Name.String() == "HIDDEN" {
				return true
			}
		}
	}
	return false
}

// PublishedSupertypes are the supertypes of a class available without forcing anything
// (superConeTypes after SUPERTYPES).
func (r *Resolver) PublishedSupertypes(sym sema.ClassSymbol) ([]sema.TypeId, bool) {
	return sym.Data().Supertypes.Get()
}

// Supertypes are the supertypes of a class, forcing the SUPERTYPES phase for source classes.
func (r *Resolver) Supertypes(sym sema.ClassSymbol) []sema.TypeId {
	if s, ok := r.PublishedSupertypes(sym); ok {
		return s
	}
	if _, _, ok := r.SourceClass(sym); ok {
		ensureSupertypes(r, sym)
		if s, ok := r.PublishedSupertypes(sym); ok {
			return s
		}
		// Re-entered while this goroutine publishes sym (a loop through type aliases): the
		// supertypes resolved so far.
		return unpublishedSupertypes(r, sym)
	}
	// Re-entered while resolving the supertypes of a local class (a supertype loop): none yet.
	if isResolvingLocalSupertypes(sym) {
		return nil
	}
	panic(fmt.Sprintf("resolver: class %v of origin %v has no supertypes", sym.ClassId(), sym.Data().Origin.Kind))
}

// AliasExpansion is the expanded type of a type alias (expandedConeType), forcing SUPERTYPES
// for sources; false when the expansion is not a class-like type.
func (r *Resolver) AliasExpansion(sym sema.ClassSymbol) (sema.TypeId, bool) {
	if t, ok := sym.Data().AliasExpansion.Get(); ok {
		return t, true
	}
	if _, _, ok := r.SourceClass(sym); ok {
		ensureSupertypes(r, sym)
		return sym.Data().AliasExpansion.Get()
	}
	panic(fmt.Sprintf("resolver: type alias %v of origin %v has no expansion", sym.ClassId(), sym.Data().Origin.Kind))
}

// FullyExpandedType is ConeClassLikeType.fullyExpandedType(session, expandedConeType): the
// recursive expansion with the abbreviation attribute, or t itself when its classifier is not
// a type alias. expansion provides expandedConeType of an alias.
func (r *Resolver) FullyExpandedType(session sema.SessionId, t sema.TypeId, expansion func(sema.ClassSymbol) (sema.TypeId, bool)) sema.TypeId {
	ctx := r.TypeContext(session)
	var seen []sema.ClassSymbol
	return r.fullyExpandedRec(ctx, session, t, expansion, &seen)
}

func (r *Resolver) fullyExpandedRec(ctx ts.Context, session sema.SessionId, t sema.TypeId, expansion func(sema.ClassSymbol) (sema.TypeId, bool), seen *[]sema.ClassSymbol) sema.TypeId {
	switch t.Kind() {
	case sema.KFlexible:
		return ctx.MapTypesOrSelf(t, true, func(b sema.TypeId) (sema.TypeId, bool) {
			return r.fullyExpandedRec(ctx, session, b, expansion, seen), true
		})
	case sema.KClass:
		sym, ok := r.TypeAlias(session, t.ClassId())
		if !ok {
			return t
		}
		for _, x := range *seen {
			if x == sym {
				return t
			}
		}
		direct, ok := r.directExpansionType(ctx, sym, t, expansion)
		if !ok {
			return t
		}
		*seen = append(*seen, sym)
		expanded := r.fullyExpandedRec(ctx, session, direct, expansion, seen)
		*seen = (*seen)[:len(*seen)-1]
		attrs := *expanded.Attrs()
		attrs.Abbreviation = t
		return expanded.WithAttrs(&attrs)
	}
	return t
}

// directExpansionType is directExpansionType.
func (r *Resolver) directExpansionType(ctx ts.Context, alias sema.ClassSymbol, t sema.TypeId, expansion func(sema.ClassSymbol) (sema.TypeId, bool)) (sema.TypeId, bool) {
	expanded, ok := expansion(alias)
	if !ok {
		return 0, false
	}
	if k := expanded.Kind(); k != sema.KClass && k != sema.KError {
		return 0, false
	}
	// applyNullabilityFrom
	result := expanded
	if t.IsMarkedNullable() {
		result = ctx.WithNullability(expanded, true)
	}
	// applyAttributesFrom
	combined := ts.AddAttrs(result.Attrs(), t.Attrs())
	result = ts.WithAttributes(result, combined)
	if len(result.TypeArguments()) == 0 {
		return result, true
	}
	// mapTypeAliasArguments
	params := alias.Data().TypeParameters
	args := t.TypeArguments()
	if len(params) > 0 && len(args) == 0 {
		if result.Kind() != sema.KClass {
			return result, true
		}
		return sema.ClassType(result.ClassId(), nil, result.Data().Nullable), true
	}
	n := min(len(params), len(args))
	m := make([]aliasArgument, n)
	for i := range n {
		m[i] = aliasArgument{params[i], args[i]}
	}
	if s, ok := SubstituteAliasArguments(ctx, m, result); ok {
		return s, true
	}
	return result, true
}

// Language are the language version settings of a session.
func (r *Resolver) Language(session sema.SessionId) *LanguageVersionSettings {
	return &r.Session(session).Language
}

type aliasArgument struct {
	param sema.TypeParamId
	arg   sema.Projection
}

// SubstituteAliasArguments is createParametersSubstitutor(...).substituteOrSelf(type)
// restricted to the types that can appear in a type alias expansion (false: unchanged).
func SubstituteAliasArguments(ctx ts.Context, m []aliasArgument, t sema.TypeId) (sema.TypeId, bool) {
	switch t.Kind() {
	case sema.KClass, sema.KError:
		args := t.TypeArguments()
		var newArgs []sema.Projection
		for i, a := range args {
			if n, ok := substituteAliasArgument(ctx, m, a); ok {
				if newArgs == nil {
					newArgs = append([]sema.Projection(nil), args...)
				}
				newArgs[i] = n
			}
		}
		if newArgs == nil {
			return 0, false
		}
		return ts.WithArguments(t, newArgs), true
	case sema.KFlexible:
		return ctx.MapTypesOrNull(t, false, func(b sema.TypeId) (sema.TypeId, bool) { return SubstituteAliasArguments(ctx, m, b) })
	case sema.KDefinitelyNotNull:
		o, ok := SubstituteAliasArguments(ctx, m, t.Data().Original())
		if !ok {
			return 0, false
		}
		if d, ok := ctx.CreateDefinitelyNotNull(o, true); ok {
			return d, true
		}
		return o, true
	}
	return 0, false
}

func substituteAliasArgument(ctx ts.Context, m []aliasArgument, p sema.Projection) (sema.Projection, bool) {
	ty, ok := p.TypeOrNone()
	if !ok {
		return sema.Projection{}, false
	}
	simple := ts.UnwrapToSimpleTypeUsingLowerBound(ty)
	var mapped sema.Projection
	found := false
	if simple.Kind() == sema.KTypeParameter {
		for _, a := range m {
			if a.param == simple.Data().Param {
				mapped, found = a.arg, true
				break
			}
		}
	}
	if !found {
		n, ok := SubstituteAliasArguments(ctx, m, ty)
		if !ok {
			return sema.Projection{}, false
		}
		return ts.ReplaceProjectionType(p, n), true
	}
	mty, ok := mapped.TypeOrNone()
	if !ok {
		return sema.StarProjection, true
	}
	mt := ts.UpdateNullabilityIfNeeded(ctx, mty, ty)
	combined := ts.AddAttrs(ty.Attrs(), mt.Attrs())
	mt = ts.WithAttributes(mt, combined)
	convert := func(v sema.Variance, ok bool) sema.Projection {
		if !ok {
			return sema.StarProjection
		}
		switch v {
		case sema.In:
			return sema.InOf(mt)
		case sema.Out:
			return sema.OutOf(mt)
		}
		return sema.InvariantOf(mt)
	}
	mk, mok := mapped.Variance()
	pk, pok := p.Variance()
	switch {
	case mok == pok && (!mok || mk == pk):
		return convert(mk, mok), true
	case !mok || !pok:
		return sema.StarProjection, true
	case mk == sema.Invariant:
		return convert(pk, true), true
	case pk == sema.Invariant:
		return convert(mk, true), true
	}
	return sema.ConflictingOf(mt), true
}

// IsOwnTypeParameter: p is declared by owner itself (not a FirOuterClassTypeParameterRef).
func IsOwnTypeParameter(p sema.TypeParamId, owner sema.ClassSymbol) bool {
	o, ok := p.Data().Owner.Get()
	return ok && (o.Kind == sema.OwnerClass || o.Kind == sema.OwnerTypeAlias) && o.Class == owner
}

// ProvisionalClassStatus is the status of a source class from its declared modifiers
// (FirStatusResolver.resolveStatus for a class without inherited information).
func ProvisionalClassStatus(file *hir.File, decl sema.DeclId) sema.Status {
	d := file.Arena.Decl(decl)
	m := d.Modifiers
	interfaceKind := false
	if c, ok := d.Kind.(*hir.ClassDecl); ok && c.ClassKind == sema.KindInterface {
		interfaceKind = true
	}
	var st sema.Status
	switch {
	case m.Has(hir.ModPrivate):
		st.Visibility = sema.Private
	case m.Has(hir.ModProtected):
		st.Visibility = sema.Protected
	case m.Has(hir.ModInternal):
		st.Visibility = sema.Internal
	case m.Has(hir.ModLocal):
		st.Visibility = sema.LocalVisibility
	default:
		st.Visibility = sema.Public
	}
	switch {
	case m.Has(hir.ModSealed):
		st.Modality = sema.Sealed
	case m.Has(hir.ModAbstract):
		st.Modality = sema.Abstract
	case m.Has(hir.ModOpen):
		st.Modality = sema.Open
	case m.Has(hir.ModFinal):
		st.Modality = sema.Final
	case interfaceKind:
		st.Modality = sema.Abstract
	default:
		st.Modality = sema.Final
	}
	for _, x := range [...]struct {
		bit  hir.Modifiers
		flag uint32
	}{{hir.ModExpect, sema.StatusExpect}, {hir.ModActual, sema.StatusActual}, {hir.ModInner, sema.StatusInner}, {hir.ModCompanion, sema.StatusCompanion},
		{hir.ModData, sema.StatusData}, {hir.ModExternal, sema.StatusExternal}, {hir.ModFun, sema.StatusFunInterface}, {hir.ModValue, sema.StatusValueClass},
		{hir.ModInline, sema.StatusValueClass}} {
		if m.Has(x.bit) {
			st.Flags |= x.flag
		}
	}
	return st
}

// ProvisionalCallableStatus is the status of a source callable before the STATUS phase
// (header-phase diagnostics render symbols): declared modifiers with FIR's defaults.
func ProvisionalCallableStatus(file *hir.File, decl sema.DeclId) sema.Status {
	d := file.Arena.Decl(decl)
	m := d.Modifiers
	st := sema.Status{Visibility: sema.Public, Modality: sema.Final}
	if v, ok := memberscope.VisibilityOfModifiers(m); ok {
		st.Visibility = v
	}
	if x, ok := memberscope.ModalityOfModifiers(m); ok {
		st.Modality = x
	}
	for _, x := range [...]struct {
		bit  hir.Modifiers
		flag uint32
	}{{hir.ModExpect, sema.StatusExpect}, {hir.ModActual, sema.StatusActual}, {hir.ModOverride, sema.StatusOverride}, {hir.ModOperator, sema.StatusOperator},
		{hir.ModInfix, sema.StatusInfix}, {hir.ModInline, sema.StatusInline}, {hir.ModTailrec, sema.StatusTailrec}, {hir.ModExternal, sema.StatusExternal},
		{hir.ModConst, sema.StatusConst}, {hir.ModLateinit, sema.StatusLateinit}, {hir.ModSuspend, sema.StatusSuspend}} {
		if m.Has(x.bit) {
			st.Flags |= x.flag
		}
	}
	if p, ok := d.Kind.(*hir.PropertyDecl); ok && p.IsVar {
		st.Flags |= sema.StatusIsVar
	}
	return st
}

// ----------------------------------------------------------------------------- environment

// SessionEnv is session.typeContext's view of the symbol layer for one session.
type SessionEnv struct {
	R *Resolver
	S sema.SessionId
}

func (e SessionEnv) ClassInfo(class sema.ClassId) (ts.ClassInfo, bool) {
	sym, ok := e.R.ClassLike(e.S, class)
	if !ok {
		return ts.ClassInfo{}, false
	}
	return ts.ClassInfo{Like: sym.Data().Like, Status: e.R.ClassStatus(sym)}, true
}

func (e SessionEnv) ClassTypeParameters(class sema.ClassId) []sema.TypeParamId {
	if sym, ok := e.R.ClassLike(e.S, class); ok {
		return sym.Data().TypeParameters
	}
	return nil
}

func (e SessionEnv) ClassSupertypes(class sema.ClassId) ([]sema.TypeId, bool) {
	sym, ok := e.R.ClassLike(e.S, class)
	if !ok {
		return nil, false
	}
	if sym.Data().Like.Tag == sema.LikeTypeAlias {
		if s, ok := sym.Data().Supertypes.Get(); ok {
			return s, true
		}
		x, ok := e.R.AliasExpansion(sym)
		if !ok {
			return nil, false
		}
		return []sema.TypeId{x}, true
	}
	return e.R.Supertypes(sym), true
}

func (e SessionEnv) ExpandTypeAlias(t sema.TypeId) (sema.TypeId, bool) {
	if t.Kind() != sema.KClass {
		return 0, false
	}
	id := t.Data().Class
	s := e.R.Session(e.S)
	state := s.aliases.get(id)
	if perfcount.On {
		countAliasLookup(state)
	}
	switch state {
	case aliasNot:
		return 0, false
	case aliasUnknown:
		// The lookup is memoized (classMemo): its answer stands until ClearClassMemos.
		state = aliasNot
		if _, ok := e.R.TypeAlias(e.S, id); ok {
			state = aliasIs
		}
		s.aliases.set(id, state)
		if state == aliasNot {
			return 0, false
		}
	}
	return e.R.FullyExpandedType(e.S, t, e.R.AliasExpansion), true
}

func (e SessionEnv) TypeParameterBounds(p sema.TypeParamId) []sema.TypeId {
	b, ok := p.Data().Bounds.Get()
	if !ok {
		o, _ := p.Data().Owner.Get()
		panic(fmt.Sprintf("resolver: bounds of type parameter %v (%+v) requested before the TYPES phase", p.Name(), o))
	}
	return b
}

func (e SessionEnv) SupportsFeature(f ts.LanguageFeature) bool {
	return e.R.Session(e.S).Language.Supports(f)
}

func (e SessionEnv) CorrespondingSupertypesCache() *ts.CorrespondingSupertypesCache {
	return e.R.Session(e.S).supertypesCache
}

// ----------------------------------------------------------------------------- FunctionN

var syntheticFunctions struct {
	mu sync.Mutex
	m  map[sema.ClassId]sema.ClassSymbol
}

func syntheticFunctionPackage(pkg sema.FqName) bool {
	ids := sema.StandardClassIDs()
	return pkg == ids.BaseKotlinPackage || pkg == ids.BaseCoroutinesPackage || pkg == ids.BaseReflectPackage
}

// SyntheticFunctionInterface is FirBuiltinSyntheticFunctionInterfaceProvider.getClassLikeSymbolByClassId:
// kotlin.FunctionN, kotlin.coroutines.SuspendFunctionN, kotlin.reflect.KFunctionN,
// KSuspendFunctionN. Symbols are process-wide (one provider per compiled set of modules
// upstream).
func SyntheticFunctionInterface(id sema.ClassId) (sema.ClassSymbol, bool) {
	kind, ok := sema.FunctionTypeKindOf(id)
	if !ok {
		return 0, false
	}
	arity, err := strconv.Atoi(id.ShortName().String()[len(kind.ClassNamePrefix()):])
	if err != nil {
		return 0, false
	}
	// getArityIfAllowedOrNull(kind) ?: 0: a too large arity still has a class, with the type
	// parameters of arity 0 (FUNCTION_TYPE_OF_TOO_LARGE_ARITY is reported on its uses).
	if arity > kind.MaxArity() {
		arity = 0
	}
	syntheticFunctions.mu.Lock()
	defer syntheticFunctions.mu.Unlock()
	if s, ok := syntheticFunctions.m[id]; ok {
		return s, true
	}
	if syntheticFunctions.m == nil {
		syntheticFunctions.m = map[sema.ClassId]sema.ClassSymbol{}
	}
	s := createSyntheticFunctionInterface(id, kind, arity)
	syntheticFunctions.m[id] = s
	return s, true
}

func createSyntheticFunctionInterface(id sema.ClassId, kind sema.FunctionTypeKind, arity int) sema.ClassSymbol {
	nullableAny := ts.Standard().NullableAny
	tp := func(name string, v sema.Variance) sema.TypeParamId {
		p := sema.AllocTypeParam(sema.NewName(name), v, false)
		p.Data().Bounds.Set([]sema.TypeId{nullableAny})
		return p
	}
	params := make([]sema.TypeParamId, 0, arity+1)
	for i := 1; i <= arity; i++ {
		params = append(params, tp("P"+strconv.Itoa(i), sema.In))
	}
	params = append(params, tp("R", sema.Out))
	typeArgs := make([]sema.TypeId, len(params))
	for i, p := range params {
		typeArgs[i] = sema.TypeParameterType(p, false)
	}
	r := typeArgs[len(typeArgs)-1]
	ids := sema.StandardClassIDs()
	var supertypes []sema.TypeId
	if kind.IsReflectType() {
		supertypes = append(supertypes, sema.ClassType(ids.KFunction, []sema.Projection{sema.InvariantOf(r)}, false))
		args := make([]sema.Projection, len(typeArgs))
		for i, t := range typeArgs {
			args[i] = sema.InvariantOf(t)
		}
		supertypes = append(supertypes, sema.ClassType(kind.NonReflectKind().NumberedClassId(arity), args, false))
	} else {
		supertypes = append(supertypes, sema.ClassType(ids.Function, []sema.Projection{sema.InvariantOf(r)}, false))
	}
	members := &sema.ClassMembers{Callables: map[sema.Name][]sema.CallableSymbol{}, Classifiers: map[sema.Name]sema.ClassId{}}
	if !kind.IsReflectType() {
		flags := sema.StatusOperator | sema.StatusReturnValueMustUse
		if kind == sema.SuspendFunctionKind || kind == sema.KSuspendFunctionKind {
			flags |= sema.StatusSuspend
		}
		vps := make([]sema.ValueParam, arity)
		for i := range arity {
			vps[i] = sema.ValueParam{Name: sema.NewName("p" + strconv.Itoa(i+1)), Type: typeArgs[i]}
		}
		f := sema.AllocCallable(sema.CallableFunction, sema.MemberCallableId(id, sema.KnownInvoke), sema.Origin{Kind: sema.OriginBuiltIns}, func(d *sema.CallableData) {
			d.Status.Set(sema.Status{Visibility: sema.Public, Modality: sema.Abstract, Flags: flags})
			d.Signature.Set(&sema.Signature{ValueParameters: vps})
			d.ReturnType.Set(r)
			d.Annotations.Set(nil)
		})
		members.Callables[sema.KnownInvoke] = []sema.CallableSymbol{f}
	}
	sym := sema.AllocClass(id, sema.Origin{Kind: sema.OriginBuiltIns}, sema.ClassLikeKind{Tag: sema.LikeClass, Class: sema.KindInterface}, params, func(d *sema.ClassData) {
		d.Status.Set(sema.Status{Visibility: sema.Public, Modality: sema.Abstract})
		d.Supertypes.Set(supertypes)
		d.Annotations.Set(nil)
		d.Members.Set(members)
	})
	for _, p := range params {
		p.Data().Owner.Set(sema.TypeParamOwner{Kind: sema.OwnerClass, Class: sym})
	}
	return sym
}

// Parent is the containing class declaration of a non-local declaration of a file (0: none).
func (s *ResolveSession) Parent(fileIdx uint32, d sema.DeclId) sema.DeclId {
	return s.parents[fileIdx][d.Idx()]
}

// AliasSubstitution is a type alias parameter substitution (parameter -> written argument).
type AliasSubstitution struct {
	Params []sema.TypeParamId
	Args   []sema.Projection
}

func (s AliasSubstitution) arguments() []aliasArgument {
	m := make([]aliasArgument, len(s.Params))
	for i := range s.Params {
		m[i] = aliasArgument{s.Params[i], s.Args[i]}
	}
	return m
}

// SubstituteAliasType is SubstituteAliasArguments of an AliasSubstitution.
func SubstituteAliasType(ctx ts.Context, s AliasSubstitution, t sema.TypeId) (sema.TypeId, bool) {
	return SubstituteAliasArguments(ctx, s.arguments(), t)
}

// SubstituteAliasProjection is substituteAliasArgument of an AliasSubstitution.
func SubstituteAliasProjection(ctx ts.Context, s AliasSubstitution, p sema.Projection) (sema.Projection, bool) {
	return substituteAliasArgument(ctx, s.arguments(), p)
}
