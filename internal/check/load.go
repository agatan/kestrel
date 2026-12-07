// Package check is `kestrel check` (crates/kestrel/src/check.rs): the type check of an exported Gradle
// model with kotlinc's diagnostics, per-compilation reports, the text and JSON output and the
// check cache, and its lint stage (lint.go).
package check

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/hir/rawbuilder"
	"github.com/agatan/kestrel/internal/java"
	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/project"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/library"
	"github.com/agatan/kestrel/internal/resolve/providers"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// JdkImage is the JDK runtime image ($JAVA_HOME/lib/modules, or the default JDK of
// /usr/libexec/java_home on macOS, of `java -XshowSettings:properties` elsewhere): the platform
// classes kotlinc puts on every JVM classpath. "" when there is none.
func JdkImage() string {
	home := os.Getenv("JAVA_HOME")
	if home == "" {
		if runtime.GOOS == "darwin" {
			out, err := exec.Command("/usr/libexec/java_home").Output()
			if err != nil {
				return ""
			}
			home = strings.TrimSpace(string(out))
		} else {
			out, err := exec.Command("java", "-XshowSettings:properties", "-version").CombinedOutput()
			if err != nil {
				return ""
			}
			for _, line := range strings.Split(string(out), "\n") {
				if h, ok := strings.CutPrefix(strings.TrimSpace(line), "java.home = "); ok {
					home = h
				}
			}
		}
	}
	if home == "" {
		return ""
	}
	modules := filepath.Join(home, "lib", "modules")
	if jdkImageAt(modules) != nil {
		return ""
	}
	return modules
}

// jdkImageAt checks that modules is a JDK runtime image: a regular file.
func jdkImageAt(modules string) error {
	info, err := os.Stat(modules)
	if err != nil {
		return err
	}
	if !info.Mode().IsRegular() {
		return fmt.Errorf("%s is not a regular file", modules)
	}
	return nil
}

// findJdk is the JDK runtime image of the check: the one of home (--jdk-home) when given,
// else JdkImage's. Type resolution cannot do without one.
func findJdk(home string) (string, error) {
	if home != "" {
		modules := filepath.Join(home, "lib", "modules")
		if err := jdkImageAt(modules); err != nil {
			return "", fmt.Errorf("--jdk-home %s is not a JDK (no runtime image lib/modules): %w", home, err)
		}
		return modules, nil
	}
	if jdk := JdkImage(); jdk != "" {
		return jdk, nil
	}
	if env := os.Getenv("JAVA_HOME"); env != "" {
		return "", fmt.Errorf("JAVA_HOME=%s is not a JDK (no runtime image lib/modules): set JAVA_HOME to a JDK or pass --jdk-home DIR", env)
	}
	return "", errors.New("no JDK found: kestrel check needs the JDK's classes to resolve types; set JAVA_HOME or pass --jdk-home DIR")
}

// SourceFile is a Kotlin source of an analysis.
type SourceFile struct {
	Id      sema.FileId
	Session int
	Path    string
	Tree    *syntax.Tree
	Hir     *hir.File
}

// Analysis is the loaded project: its files and the resolver over its sessions.
type Analysis struct {
	Project  *project.Project
	Files    []*SourceFile
	Resolver *resolver.Resolver
	// ParseAndBuild and Index are the load timings.
	ParseAndBuild, Index time.Duration
	// Changed are the files read here whose content is not the content their fingerprint was
	// computed of (changed during the run): results of this analysis must not be cached.
	Changed []string
}

var parsers = sync.Pool{New: func() any { return new(syntax.Parser) }}

func parse(path string, text []byte) (*syntax.Tree, error) {
	entry := syntax.EntryFile
	if strings.HasSuffix(path, ".kts") {
		entry = syntax.EntryScript
	}
	tree := new(syntax.Tree)
	p := parsers.Get().(*syntax.Parser)
	err := p.ParseInto(tree, text, entry)
	parsers.Put(p)
	if err != nil {
		return nil, fmt.Errorf("%s: %w", path, err)
	}
	return tree, nil
}

// LanguageVersionSettingsOf is LanguageVersionSettings::from_project.
func LanguageVersionSettingsOf(s *project.LanguageSettings) (resolver.LanguageVersionSettings, error) {
	r := resolver.DefaultLanguageVersionSettings()
	var err error
	if s.ExplicitApi != nil {
		if r.ExplicitApiMode, err = resolver.ExplicitApiModeFromCompilerValue(*s.ExplicitApi); err != nil {
			return r, err
		}
	}
	if s.JvmDefault != nil {
		if r.JvmDefaultMode, err = resolver.JvmDefaultModeFromCompilerValue(*s.JvmDefault); err != nil {
			return r, err
		}
	}
	if s.ReturnValueChecker != nil {
		switch *s.ReturnValueChecker {
		case "check", "full":
			r.ReturnValueChecker = true
			// CommonCompilerArgumentsConfigurator: a return value checker that is not disabled
			// enables UnnamedLocalVariables (`val _ = f()`), before the -XXLanguage arguments.
			if r.ExplicitFeatures == nil {
				r.ExplicitFeatures = map[string]bool{}
			}
			r.ExplicitFeatures["UnnamedLocalVariables"] = true
		case "disable":
			r.ReturnValueChecker = false
		default:
			return r, fmt.Errorf("unsupported return value checker mode %q", *s.ReturnValueChecker)
		}
	}
	if s.JvmTarget != nil {
		// The Gradle model gives JvmTarget enum names (JVM_1_8, JVM_21).
		target := *s.JvmTarget
		if rest, ok := strings.CutPrefix(target, "JVM_"); ok {
			target = strings.ReplaceAll(rest, "_", ".")
		}
		if r.JvmTargetMajor, err = resolver.ParseJvmTarget(target); err != nil {
			return r, err
		}
	}
	if s.LanguageVersion != nil {
		if r.LanguageVersion, err = resolver.ParseLanguageVersion(*s.LanguageVersion); err != nil {
			return r, err
		}
	}
	for _, f := range append(append([]project.FeatureToggle(nil), s.FlagFeatures...), s.LanguageFeatures...) {
		if r.ExplicitFeatures == nil {
			r.ExplicitFeatures = map[string]bool{}
		}
		r.ExplicitFeatures[f.Name] = f.On
	}
	return r, nil
}

type providersKey struct {
	classpath string
	version   [2]uint8
}

// Load reads, parses and builds the HIR of the Kotlin sources of every session (taking the
// trees of parsed by path instead of parsing those files again), indexes them and builds the
// resolver with the binary classpath of every session plus the JDK image (jdk "": none).
// Load builds the analysis of p: the files of parsed are taken as they are, the others are
// read and, when keys has their fingerprinted content key, checked against it (Changed).
func Load(p *project.Project, parsed map[string]*syntax.Tree, keys map[string]Key, jdk string) (*Analysis, error) {
	t0 := time.Now()
	a := &Analysis{Project: p}
	// The library providers of each distinct classpath exist before the sources are parsed, so
	// that the shared library data every analysis reads first (the classpath's package index,
	// the parts of the default-import packages) is loaded in the background meanwhile instead
	// of by waiting resolution workers later.
	cache := classpath.NewRootCache(classpath.DefaultOptions())
	shared := map[providersKey]resolver.LibraryProviders{}
	sessionKeys := make([]providersKey, len(p.Sessions))
	var prefetch []*firjava.LibraryProviders
	for i, s := range p.Sessions {
		language, err := LanguageVersionSettingsOf(&s.Settings)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", s.Name, err)
		}
		cp := append([]string(nil), s.BinaryClasspath...)
		if jdk != "" {
			cp = append(cp, jdk)
		}
		key := providersKey{strings.Join(cp, "\x00"), [2]uint8{language.LanguageVersion.Major, language.LanguageVersion.Minor}}
		sessionKeys[i] = key
		if _, ok := shared[key]; !ok {
			lib := firjava.NewLibraryProviders(cache.Classpath(cp), nil,
				library.Options{LanguageVersion: [2]int32{int32(language.LanguageVersion.Major), int32(language.LanguageVersion.Minor)}, Compiler: metadata.Kotlinc2421},
				firjava.NewLanguageSettings(language.LanguageVersion))
			shared[key] = resolver.LibraryProviders{Library: lib.Library, Builtins: providers.Composite{lib.Builtins, lib.OptionalAnnotations}}
			if len(s.KotlinSources) > 0 {
				prefetch = append(prefetch, lib)
			}
		}
	}
	// Every prefetch is joined before Load returns, on success or error.
	var background sync.WaitGroup
	defer background.Wait()
	background.Go(func() { prefetchLibraries(prefetch) })
	for si, s := range p.Sessions {
		for _, path := range s.KotlinSources {
			a.Files = append(a.Files, &SourceFile{Id: sema.FileIdOf(len(a.Files)), Session: si, Path: path, Tree: parsed[path]})
		}
	}
	errs := make([]error, len(a.Files))
	changed := make([]bool, len(a.Files))
	parallelFor(len(a.Files), func(i int) {
		f := a.Files[i]
		if f.Tree == nil {
			text, err := os.ReadFile(f.Path)
			if err != nil {
				errs[i] = err
				return
			}
			changed[i] = contentChanged(keys, f.Path, text)
			if f.Tree, err = parse(f.Path, text); err != nil {
				errs[i] = err
				return
			}
		}
		f.Hir = rawbuilder.BuildFile(f.Tree, f.Id)
	})
	for _, err := range errs {
		if err != nil {
			return nil, err
		}
	}
	for i, c := range changed {
		if c {
			a.Changed = append(a.Changed, a.Files[i].Path)
		}
	}
	t1 := time.Now()
	perSession := make([][]*hir.File, len(p.Sessions))
	for _, f := range a.Files {
		perSession[f.Session] = append(perSession[f.Session], f.Hir)
	}
	sources := make([]*resolver.SourceProvider, len(p.Sessions))
	parallelFor(len(p.Sessions), func(i int) { sources[i] = resolver.NewSourceProvider(sema.SessionId(i), perSession[i]) })
	a.Index = time.Since(t1)
	a.ParseAndBuild = t1.Sub(t0)

	var sessions []*resolver.ResolveSession
	for i, s := range p.Sessions {
		language, err := LanguageVersionSettingsOf(&s.Settings)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", s.Name, err)
		}
		cp := append([]string(nil), s.BinaryClasspath...)
		if jdk != "" {
			cp = append(cp, jdk)
		}
		for _, j := range s.JavaSources {
			if filepath.Base(j) == "module-info.java" {
				// C5: never a silent difference from kotlinc.
				return nil, fmt.Errorf("%s: %s: Java modules (module-info.java) are not ported to Go yet", s.Name, j)
			}
		}
		lp := shared[sessionKeys[i]]
		lp.FriendRoots = nil
		for _, f := range s.Compilation.FriendPaths {
			for _, b := range s.BinaryClasspath {
				if b == f {
					lp.FriendRoots = append(lp.FriendRoots, uint32(cache.Get(f).Key))
					break
				}
			}
		}
		if len(s.JavaSources) > 0 {
			// JavaSymbolProvider over the module's Java sources; they see the module's and its
			// dependencies' Kotlin sources.
			kotlin := providers.Composite{sources[i]}
			for _, d := range s.SourceDependencies {
				kotlin = append(kotlin, sources[d])
			}
			var lib providers.Composite
			if lp.Library != nil {
				lib = append(lib, lp.Library)
			}
			if lp.Builtins != nil {
				lib = append(lib, lp.Builtins)
			}
			files := make([]java.SourceFile, len(s.JavaSources))
			for j, path := range s.JavaSources {
				files[j] = java.SourceFile{Path: path}
			}
			// The file facades of those Kotlin sources (their top-level constants for Java).
			facades := map[sema.ClassId][]sema.FileId{}
			for _, f := range a.Files {
				if f.Session == i || slices.Contains(s.SourceDependencies, f.Session) {
					c := firjava.FileFacadeClassId(f.Tree, f.Hir.Package, f.Path)
					facades[c] = append(facades[c], f.Id)
				}
			}
			javaSources := firjava.NewJavaSourceProvider(sema.SessionId(i), cache.Classpath(cp), files, kotlin, lib, firjava.NewLanguageSettings(language.LanguageVersion), facades)
			background.Go(javaSources.Prefetch)
			lp.JavaSources = javaSources
		}
		deps := make([]sema.SessionId, len(s.SourceDependencies))
		for j, d := range s.SourceDependencies {
			deps[j] = sema.SessionId(d)
		}
		friends := make([]sema.SessionId, len(s.Friends))
		for j, d := range s.Friends {
			friends[j] = sema.SessionId(d)
		}
		session := resolver.NewResolveSession(sema.SessionId(i), s.Name, sources[i], deps, friends, language, lp)
		config, err := resolver.PluginConfigOf(slices.Contains(s.Plugins, project.PluginKotlinxSerialization),
			slices.Contains(s.Plugins, project.PluginAllOpen), slices.Contains(s.Plugins, project.PluginNoArg), s.Compilation.PluginOptions)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", s.Name, err)
		}
		session.Plugins = resolver.NewSessionPlugins(config)
		sessions = append(sessions, session)
	}
	a.Resolver = resolver.NewResolver(sessions)
	return a, nil
}

// prefetchLibraries loads the package index of each library classpath and the parts of the
// default-import packages into the process-wide caches (load errors are reported by the
// accesses that need the data, as without it).
func prefetchLibraries(libs []*firjava.LibraryProviders) {
	pkgs := make([]sema.FqName, len(resolver.DefaultStarImportsHigh))
	for i, p := range resolver.DefaultStarImportsHigh {
		pkgs[i] = sema.ParseFqName(p)
	}
	var wg sync.WaitGroup
	for _, lib := range libs {
		wg.Go(func() { lib.Library.Prefetch(pkgs) })
	}
	wg.Wait()
}

// parallelFor runs f(0..n-1) on GOMAXPROCS goroutines.
func parallelFor(n int, f func(int)) {
	var wg sync.WaitGroup
	next := make(chan int, n)
	for i := range n {
		next <- i
	}
	close(next)
	for range min(runtime.GOMAXPROCS(0), max(n, 1)) {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for i := range next {
				f(i)
			}
		}()
	}
	wg.Wait()
}

// contentChanged reports whether text is not the content keys has the fingerprint of for path
// (false without a fingerprint).
func contentChanged(keys map[string]Key, path string, text []byte) bool {
	k, ok := keys[path]
	return ok && newHasher("content").bytes(text).finish() != k
}
