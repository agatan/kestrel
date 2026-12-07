package resolver

// Port of harness.rs (the plain-classpath part): in-memory projects of Kotlin (and Java)
// modules over a binary classpath, for tests and the differential oracle. Java module paths
// (module-info.java) are not ported yet.

import (
	"fmt"
	"slices"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/hir/rawbuilder"
	"github.com/agatan/kestrel/internal/java"
	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/library"
	"github.com/agatan/kestrel/internal/resolve/providers"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// MemoryFile is a named source text.
type MemoryFile struct {
	Name, Text string
}

// MemoryModule is a compilation of in-memory files.
type MemoryModule struct {
	Name         string
	Files        []MemoryFile
	Dependencies []int
	Friends      []int
	Language     LanguageVersionSettings
	// Classpath are binary roots of this module only (compiled dependency modules), after the
	// shared classpath.
	Classpath []string
}

// MemoryProject is a built in-memory project: the syntax trees and names of its Kotlin files
// (by FileId) and the resolver.
type MemoryProject struct {
	Trees     []*syntax.Tree
	FileNames []string
	Resolver  *Resolver
}

// HarnessOptions are the binary metadata rules of a harness build.
type HarnessOptions struct {
	// Compiler gives the metadata reading rules (metadata.Kotlinc2421; metadata.RustOracle for
	// the differential tests, R5).
	Compiler metadata.Compiler
	// ParserRustOracleCompat parses with syntax.Parser.RustOracleCompat (the differential tests
	// of phases whose dumps carry node ids, R2).
	ParserRustOracleCompat bool
}

var rootCache = classpath.NewRootCache(classpath.DefaultOptions())

// parsers keep their buffers between files.
var parsers = sync.Pool{New: func() any { return new(syntax.Parser) }}

type libraryKey struct {
	classpath string
	version   [2]int32
	compiler  metadata.Compiler
}

var sharedLibraries sync.Map // libraryKey -> LibraryProviders

// sharedLibraryProviders are the library providers of a classpath and language version,
// shared by the builds of a process.
func sharedLibraryProviders(cp []string, language *LanguageVersionSettings, o HarnessOptions) LibraryProviders {
	key := libraryKey{strings.Join(cp, "\x00"), [2]int32{int32(language.LanguageVersion.Major), int32(language.LanguageVersion.Minor)}, o.Compiler}
	if v, ok := sharedLibraries.Load(key); ok {
		return v.(LibraryProviders)
	}
	lib := firjava.NewLibraryProviders(rootCache.Classpath(cp), nil, library.Options{LanguageVersion: key.version, Compiler: o.Compiler},
		firjava.NewLanguageSettings(language.LanguageVersion))
	p := LibraryProviders{Library: lib.Library, Builtins: providers.Composite{lib.Builtins, lib.OptionalAnnotations}}
	v, _ := sharedLibraries.LoadOrStore(key, p)
	return v.(LibraryProviders)
}

// BuildMemoryProject builds the sessions of in-memory modules over a binary classpath.
func BuildMemoryProject(modules []MemoryModule, cp []string, o HarnessOptions) (*MemoryProject, error) {
	p := &MemoryProject{}
	var sessions []*ResolveSession
	var moduleSources []*SourceProvider
	// The file facade classes of each module's Kotlin files (for its and its dependents' Java),
	// computed only when some module has Java sources.
	facades := make([]map[sema.ClassId][]sema.FileId, len(modules))
	hasJava := slices.ContainsFunc(modules, func(m MemoryModule) bool {
		return slices.ContainsFunc(m.Files, func(f MemoryFile) bool { return strings.HasSuffix(f.Name, ".java") })
	})
	for mi, m := range modules {
		var hirs []*hir.File
		var javaFiles []java.SourceFile
		for _, f := range m.Files {
			if strings.HasSuffix(f.Name, ".java") {
				if strings.HasSuffix(f.Name, "module-info.java") {
					return nil, fmt.Errorf("%s: Java modules are not ported yet", f.Name)
				}
				text := f.Text
				javaFiles = append(javaFiles, java.SourceFile{Path: f.Name, Text: &text})
				continue
			}
			id := sema.FileIdOf(len(p.Trees))
			entry := syntax.EntryFile
			if strings.HasSuffix(f.Name, ".kts") {
				entry = syntax.EntryScript
			}
			tree := new(syntax.Tree)
			parser := parsers.Get().(*syntax.Parser)
			parser.RustOracleCompat = o.ParserRustOracleCompat
			err := parser.ParseInto(tree, []byte(f.Text), entry)
			parser.RustOracleCompat = false
			parsers.Put(parser)
			if err != nil {
				return nil, fmt.Errorf("%s: %w", f.Name, err)
			}
			hf := rawbuilder.BuildFile(tree, id)
			hirs = append(hirs, hf)
			if hasJava {
				if facades[mi] == nil {
					facades[mi] = map[sema.ClassId][]sema.FileId{}
				}
				fc := firjava.FileFacadeClassId(tree, hf.Package, f.Name)
				facades[mi][fc] = append(facades[mi][fc], id)
			}
			p.Trees = append(p.Trees, tree)
			p.FileNames = append(p.FileNames, f.Name)
		}
		id := sema.SessionId(mi)
		sources := NewSourceProvider(id, hirs)
		moduleCp := cp
		if len(m.Classpath) > 0 {
			moduleCp = append(slices.Clone(cp), m.Classpath...)
		}
		lp := sharedLibraryProviders(moduleCp, &m.Language, o)
		if len(javaFiles) > 0 {
			kotlin := providers.Composite{sources}
			for _, d := range m.Dependencies {
				kotlin = append(kotlin, moduleSources[d])
			}
			var lib providers.Composite
			if lp.Library != nil {
				lib = append(lib, lp.Library)
			}
			if lp.Builtins != nil {
				lib = append(lib, lp.Builtins)
			}
			visible := map[sema.ClassId][]sema.FileId{}
			for _, x := range append([]int{mi}, m.Dependencies...) {
				for c, fs := range facades[x] {
					visible[c] = append(visible[c], fs...)
				}
			}
			lp.JavaSources = firjava.NewJavaSourceProvider(id, rootCache.Classpath(moduleCp), javaFiles, kotlin, lib, firjava.NewLanguageSettings(m.Language.LanguageVersion), visible)
		}
		moduleSources = append(moduleSources, sources)
		deps := make([]sema.SessionId, len(m.Dependencies))
		for i, d := range m.Dependencies {
			deps[i] = sema.SessionId(d)
		}
		friends := make([]sema.SessionId, len(m.Friends))
		for i, d := range m.Friends {
			friends[i] = sema.SessionId(d)
		}
		sessions = append(sessions, NewResolveSession(id, m.Name, sources, deps, friends, m.Language, lp))
	}
	p.Resolver = NewResolver(sessions)
	return p, nil
}

// RangedDiagnostic is a diagnostic with its text range (HasRange false without source).
type RangedDiagnostic struct {
	Diagnostic
	Start, End uint32
	HasRange   bool
}

// RunHeaderPhases runs the header phases sequentially; diagnostics with their text ranges.
func (p *MemoryProject) RunHeaderPhases() []RangedDiagnostic {
	RunHeaderPhasesSequential(p.Resolver)
	var out []RangedDiagnostic
	for _, d := range p.Resolver.Sink.TakeSorted() {
		s, e, ok := d.Range(p.Trees[d.File.Idx()])
		out = append(out, RangedDiagnostic{d, s, e, ok})
	}
	return out
}
