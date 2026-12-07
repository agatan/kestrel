package library

// Port of OptionalAnnotationClassesProvider over the .kotlin_module files of a library
// provider's classpath (packagePartProvider.getAllOptionalAnnotationClasses()) via
// crates/kestrel_resolve/src/library/optional_annotations.rs: the first module that has a class
// id wins.

import (
	"fmt"
	"sync"

	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/sema"
)

// moduleClasses are the optional annotation classes of one .kotlin_module, deserialized once
// per process.
type moduleClasses struct {
	root   classpath.RootKey
	module *metadata.ModuleMapping
	// index is class id -> index in module.Module.OptionalAnnotationClass.
	index   map[sema.ClassId]int
	classes onceMap[sema.ClassId, classResult]
}

type classResult struct {
	symbol sema.ClassSymbol
	err    error
}

type moduleClassesLoad struct {
	classes *moduleClasses
	err     *Error
}

var allModuleClasses onceMap[*metadata.ModuleMapping, moduleClassesLoad]

func moduleFile(root classpath.RootKey) string {
	return fmt.Sprintf("root#%d!/META-INF/*.kotlin_module", root)
}

func readModuleClasses(root classpath.RootKey, m *metadata.ModuleMapping) (*moduleClasses, *Error) {
	mc := &moduleClasses{root: root, module: m, index: map[sema.ClassId]int{}}
	for i := range m.Module.OptionalAnnotationClass {
		c := &m.Module.OptionalAnnotationClass[i]
		name, err := m.NameResolver.QualifiedClassName(c.FqName)
		if err == nil {
			var local bool
			if local, err = m.NameResolver.IsLocalClassName(c.FqName); err == nil {
				mc.index[sema.ParseClassIdLocal(name, local)] = i
				continue
			}
		}
		return nil, &Error{File: moduleFile(root), Message: "optional annotation class: " + err.Error()}
	}
	return mc, nil
}

// class is extractClassMetadata + deserializeClassToSymbol; ok false without such class.
func (m *moduleClasses) class(id sema.ClassId, parent *context) (sema.ClassSymbol, bool, error) {
	i, ok := m.index[id]
	if !ok {
		return 0, false, nil
	}
	r := m.classes.getOrInit(id, func() classResult {
		src := &classSource{classID: id, proto: &m.module.Module.OptionalAnnotationClass[i], names: newNames(m.module.NameResolver),
			annotations: optionalAnnotationsAnnotations, consts: builtinConstDeserializer{}, flexible: flexibleDefault, maybeFullValueClass: true}
		e := &env{origin: sema.Origin{Kind: sema.OriginLibrary, Root: uint32(m.root)}}
		s, err := deserializeClass(e, src, parent, m)
		return classResult{s, err}
	})
	return r.symbol, true, r.err
}

func (m *moduleClasses) nestedClass(id sema.ClassId, parent *context) (sema.ClassSymbol, bool, error) {
	return m.class(id, parent)
}

func (m *moduleClasses) registerNestedTypeAlias(sema.ClassId, sema.ClassSymbol) {}

// OptionalAnnotationClassesProvider is OptionalAnnotationClassesProvider.
type OptionalAnnotationClassesProvider struct {
	library  *JvmLibraryProvider
	once     sync.Once
	modules  []*moduleClasses
	packages map[sema.FqName]bool
}

func NewOptionalAnnotationClassesProvider(library *JvmLibraryProvider) *OptionalAnnotationClassesProvider {
	return &OptionalAnnotationClassesProvider{library: library}
}

func (p *OptionalAnnotationClassesProvider) load() {
	p.once.Do(func() {
		p.packages = map[sema.FqName]bool{}
		for _, m := range p.library.loadedModules() {
			if m.mapping.Module == nil || len(m.mapping.Module.OptionalAnnotationClass) == 0 {
				continue
			}
			loaded := allModuleClasses.getOrInit(m.mapping, func() moduleClassesLoad {
				mc, err := readModuleClasses(m.root, m.mapping)
				return moduleClassesLoad{mc, err}
			})
			if loaded.err != nil {
				p.library.report(loaded.err)
				continue
			}
			p.modules = append(p.modules, loaded.classes)
			// optionalAnnotationClassesAndPackages.second.
			for id := range loaded.classes.index {
				p.packages[id.Package()] = true
			}
		}
	})
}

func (p *OptionalAnnotationClassesProvider) ClassLike(id sema.ClassId) (sema.ClassSymbol, bool) {
	p.load()
	for _, m := range p.modules {
		s, found, err := m.class(id, nil)
		if !found {
			continue
		}
		if err != nil {
			p.library.report(&Error{File: moduleFile(m.root), Message: fmt.Sprintf("optional annotation class %s: %v", id, err)})
			return 0, false
		}
		return s, true
	}
	return 0, false
}

func (p *OptionalAnnotationClassesProvider) ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool) {
	return classAnnotationsOf(p, id)
}

func (p *OptionalAnnotationClassesProvider) TopLevelCallables(dst []sema.CallableSymbol, _ sema.FqName, _ sema.Name) []sema.CallableSymbol {
	return dst
}

func (p *OptionalAnnotationClassesProvider) HasPackage(pkg sema.FqName) bool {
	p.load()
	return p.packages[pkg]
}

func (p *OptionalAnnotationClassesProvider) JdkModuleOfPackage(uint32, string) (string, bool, bool) {
	return "", false, false
}
