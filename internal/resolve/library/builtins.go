package library

// Port of FirJvmBuiltinsSymbolProvider (FirJvmClasspathBuiltinSymbolProvider, then
// FirFallbackBuiltinSymbolProvider) and AbstractFirBuiltinSymbolProvider's package fragments
// (BuiltInsPackageFragmentWrapper) via crates/kestrel_resolve/src/library/builtins.rs.

import (
	"fmt"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/sema"
)

// builtinsPackages is StandardClassIds.builtInsPackages.
var builtinsPackages = [...]string{"kotlin", "kotlin.collections", "kotlin.ranges", "kotlin.annotation", "kotlin.reflect",
	"kotlin.internal", "kotlin.coroutines", "kotlin.concurrent.atomics"}

type lazyClass struct {
	index  int
	once   sync.Once
	symbol sema.ClassSymbol
	err    error
}

// fragment is BuiltInsPackageFragmentWrapper.
type fragment struct {
	pkg          sema.FqName
	file         string
	nameResolver *metadata.NameResolverImpl
	fragment     *proto.PackageFragment
	packageProto *proto.Package
	// classes is classDataFinder: class id -> index in fragment.Class, with the symbol.
	classes   map[sema.ClassId]*lazyClass
	functions map[sema.Name]*lazyCallables
	// ClassIds and FunctionNames list the declarations in metadata order.
	classIDs      []sema.ClassId
	functionNames []sema.Name
}

type fragmentKey struct {
	root    classpath.RootKey
	pkg     sema.FqName
	options Options
}

type fragmentLoad struct {
	fragment *fragment
	err      *Error
}

var fragments onceMap[fragmentKey, fragmentLoad]

func readFragment(bytes []byte, pkg sema.FqName, file string) (*fragment, error) {
	f, err := metadata.ParseBuiltIns(bytes)
	if err != nil {
		return nil, err
	}
	if !f.BuiltInsVersionCompatible() {
		return nil, fail("Kotlin built-in definition format version is not supported: expected 1.0.7, actual %s. Please update Kotlin", f.Version)
	}
	nr := f.NameResolver()
	fr := &fragment{pkg: pkg, file: file, nameResolver: nr, fragment: f.Fragment, classes: map[sema.ClassId]*lazyClass{},
		functions: map[sema.Name]*lazyCallables{}}
	for i := range f.Fragment.Class {
		c := &f.Fragment.Class[i]
		s, err := nr.QualifiedClassName(c.FqName)
		if err != nil {
			return nil, err
		}
		local, err := nr.IsLocalClassName(c.FqName)
		if err != nil {
			return nil, err
		}
		id := sema.ParseClassIdLocal(s, local)
		if _, ok := fr.classes[id]; !ok {
			fr.classIDs = append(fr.classIDs, id)
		}
		fr.classes[id] = &lazyClass{index: i}
	}
	fr.packageProto = f.Fragment.Package
	if fr.packageProto == nil {
		fr.packageProto = &proto.Package{}
	}
	for i := range fr.packageProto.Function {
		s, err := nr.String(fr.packageProto.Function[i].Name)
		if err != nil {
			return nil, err
		}
		n := sema.NewName(s)
		if fr.functions[n] == nil {
			fr.functions[n] = &lazyCallables{}
			fr.functionNames = append(fr.functionNames, n)
		}
		fr.functions[n].indices = append(fr.functions[n].indices, i)
	}
	return fr, nil
}

var builtInsEnv = &env{origin: sema.Origin{Kind: sema.OriginBuiltIns}}

// class is findAndDeserializeClass(classId, parentContext); ok false when the fragment has
// no such class.
func (f *fragment) class(id sema.ClassId, parent *context) (sema.ClassSymbol, bool, error) {
	l := f.classes[id]
	if l == nil {
		return 0, false, nil
	}
	l.once.Do(func() {
		src := &classSource{classID: id, proto: &f.fragment.Class[l.index], names: newNames(f.nameResolver), annotations: builtinsAnnotations,
			consts: builtinConstDeserializer{}, flexible: flexibleDefault, maybeFullValueClass: true}
		l.symbol, l.err = deserializeClass(builtInsEnv, src, parent, f)
	})
	return l.symbol, true, l.err
}

func (f *fragment) loadFunctions(name sema.Name) ([]sema.CallableSymbol, bool, error) {
	l := f.functions[name]
	if l == nil {
		return nil, false, nil
	}
	l.once.Do(func() {
		ctx, err := rootContext(builtInsEnv, newNames(f.nameResolver), metadata.NewTypeTable(f.packageProto.TypeTable), builtinsAnnotations,
			flexibleDefault, builtinConstDeserializer{}, f.pkg, sema.FqRoot, false, nil)
		if err != nil {
			l.err = err
			return
		}
		for _, i := range l.indices {
			s, err := ctx.loadFunction(&f.packageProto.Function[i], nil, nil)
			if err != nil {
				l.symbols, l.err = nil, err
				return
			}
			l.symbols = append(l.symbols, s)
		}
	})
	return l.symbols, true, l.err
}

func (f *fragment) nestedClass(id sema.ClassId, parent *context) (sema.ClassSymbol, bool, error) {
	return f.class(id, parent)
}

// registerNestedTypeAlias: nested type aliases of built-ins are not exposed by the provider
// upstream either.
func (f *fragment) registerNestedTypeAlias(sema.ClassId, sema.ClassSymbol) {}

// builtinFragments is one AbstractFirBuiltinSymbolProvider: the .kotlin_builtins fragments of
// a classpath.
type builtinFragments struct {
	classpath *classpath.Classpath
	options   Options
	once      sync.Once
	fragments map[sema.FqName]*fragment
}

func (b *builtinFragments) load(report func(*Error)) map[sema.FqName]*fragment {
	b.once.Do(func() {
		b.fragments = map[sema.FqName]*fragment{}
		for _, pkg := range builtinsPackages {
			internal := strings.ReplaceAll(pkg, ".", "/")
			r, err := b.classpath.FindKotlinBuiltins(internal, nil)
			if err != nil {
				report(&Error{File: "<classpath>/" + internal, Message: err.Error()})
				continue
			}
			if r == nil {
				continue
			}
			fq := sema.ParseFqName(pkg)
			file := fmt.Sprintf("root#%d!/%s", r.RootKey, r.Path)
			loaded := fragments.getOrInit(fragmentKey{r.RootKey, fq, b.options}, func() fragmentLoad {
				f, err := readFragment(r.Bytes, fq, file)
				if err != nil {
					return fragmentLoad{err: &Error{File: file, Message: err.Error()}}
				}
				return fragmentLoad{fragment: f}
			})
			if loaded.err != nil {
				report(loaded.err)
				continue
			}
			b.fragments[fq] = loaded.fragment
		}
	})
	return b.fragments
}

// BuiltinsProvider is FirJvmBuiltinsSymbolProvider: built-ins from the .kotlin_builtins files
// of the classpath (FirJvmClasspathBuiltinSymbolProvider), then from the fallback built-ins
// (FirFallbackBuiltinSymbolProvider).
type BuiltinsProvider struct {
	classpath builtinFragments
	fallback  *builtinFragments
	errorsMu  sync.Mutex
	errors    []Error
}

// NewBuiltinsProvider: fallback (nil: none) is the classpath of the bundled built-ins.
func NewBuiltinsProvider(cp, fallback *classpath.Classpath, o Options) *BuiltinsProvider {
	p := &BuiltinsProvider{classpath: builtinFragments{classpath: cp, options: o}}
	if fallback != nil {
		p.fallback = &builtinFragments{classpath: fallback, options: o}
	}
	return p
}

func (p *BuiltinsProvider) Errors() []Error {
	p.errorsMu.Lock()
	defer p.errorsMu.Unlock()
	return append([]Error(nil), p.errors...)
}

func (p *BuiltinsProvider) report(e *Error) {
	p.errorsMu.Lock()
	p.errors = append(p.errors, *e)
	p.errorsMu.Unlock()
}

func (p *BuiltinsProvider) providers() []map[sema.FqName]*fragment {
	out := []map[sema.FqName]*fragment{p.classpath.load(p.report)}
	if p.fallback != nil {
		out = append(out, p.fallback.load(p.report))
	}
	return out
}

func (p *BuiltinsProvider) ClassLike(id sema.ClassId) (sema.ClassSymbol, bool) {
	for _, fs := range p.providers() {
		f := fs[id.Package()]
		if f == nil {
			continue
		}
		s, found, err := f.class(id, nil)
		if !found {
			continue
		}
		if err != nil {
			p.report(&Error{File: f.file, Message: err.Error()})
			return 0, false
		}
		return s, true
	}
	return 0, false
}

func (p *BuiltinsProvider) ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool) {
	return classAnnotationsOf(p, id)
}

func (p *BuiltinsProvider) TopLevelCallables(dst []sema.CallableSymbol, pkg sema.FqName, name sema.Name) []sema.CallableSymbol {
	// The fallback is only consulted when the classpath built-ins have nothing.
	for _, fs := range p.providers() {
		f := fs[pkg]
		if f == nil {
			continue
		}
		s, found, err := f.loadFunctions(name)
		if !found {
			continue
		}
		if err != nil {
			p.report(&Error{File: f.file, Message: err.Error()})
			continue
		}
		if len(s) > 0 {
			return append(dst, s...)
		}
	}
	return dst
}

func (p *BuiltinsProvider) HasPackage(pkg sema.FqName) bool {
	for _, fs := range p.providers() {
		if fs[pkg] != nil {
			return true
		}
	}
	return false
}

func (p *BuiltinsProvider) JdkModuleOfPackage(uint32, string) (string, bool, bool) {
	return "", false, false
}

// Declarations are the class ids and top-level function names of every built-ins package
// (the classpath's, then the fallback's), for listings.
func (p *BuiltinsProvider) Declarations() (classes []sema.ClassId, functions map[sema.FqName][]sema.Name) {
	functions = map[sema.FqName][]sema.Name{}
	for _, fs := range p.providers() {
		for _, pkg := range builtinsPackages {
			f := fs[sema.ParseFqName(pkg)]
			if f == nil {
				continue
			}
			classes = append(classes, f.classIDs...)
			functions[f.pkg] = append(functions[f.pkg], f.functionNames...)
		}
	}
	return classes, functions
}

// classAnnotationsOf is the default SymbolProvider.ClassAnnotations: those of the symbol.
func classAnnotationsOf(p interface {
	ClassLike(sema.ClassId) (sema.ClassSymbol, bool)
}, id sema.ClassId) ([]sema.AnnotationValue, bool) {
	c, ok := p.ClassLike(id)
	if !ok {
		return nil, false
	}
	as, _ := c.Data().Annotations.Get()
	return as, true
}
