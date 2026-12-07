package library

// Port of JvmClassFileBasedSymbolProvider.kt, AbstractFirDeserializedSymbolProvider.kt and the
// package part lookup of JvmPackagePartProviderBase.kt via
// crates/kestrel_resolve/src/library/jvm_provider.rs. Caches are process-wide per classpath root
// (see the package documentation).

import (
	"cmp"
	"fmt"
	"slices"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/jvm/classfile"
	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/jvm/zip"
	"github.com/agatan/kestrel/internal/sema"
)

// JavaClassFinder is the binary Java half of JvmClassFileBasedSymbolProvider
// (FirJavaFacade.findClass + convertJavaClassToFir): it is asked for class files without Kotlin
// metadata, in the same classpath position as Kotlin classes. Nested classes are only asked
// for when their outermost class is a Java class.
type JavaClassFinder interface {
	FindJavaClassAnnotations(cp *classpath.Classpath, id sema.ClassId) ([]sema.AnnotationValue, bool)
	FindJavaClass(cp *classpath.Classpath, id sema.ClassId) (sema.ClassSymbol, bool)
}

// InternalName is the JVM internal name of a class id: a/b/Outer$Inner.
func InternalName(id sema.ClassId) string {
	pkg := id.Package().SlashString()
	relative := strings.ReplaceAll(id.Relative().String(), ".", "$")
	if pkg == "" {
		return relative
	}
	return pkg + "/" + relative
}

func rootFile(root classpath.RootKey, path string) string {
	return fmt.Sprintf("root#%d!/%s", root, path)
}

// loadedClass is a top-level (or standalone-loaded nested) Kotlin class with the nested
// classifiers that were deserialized with it.
type loadedClass struct {
	symbol sema.ClassSymbol
	nested map[sema.ClassId]sema.ClassSymbol
}

type classFileKind uint8

const (
	// classFileNotAClass: a Kotlin class file that is not a class (facade, synthetic class,
	// ...) or whose metadata names another class id, or no file at all.
	classFileNotAClass classFileKind = iota
	classFileKotlin
	// classFileJava: no usable Kotlin header, a Java class.
	classFileJava
)

type classFileLoad struct {
	kind   classFileKind
	loaded loadedClass
	err    *Error
}

type rootPath struct {
	root    classpath.RootKey
	path    string
	options Options
}

type packagePartKey struct {
	rootPath
	pkg sema.FqName
}

type packagePartLoad struct {
	part *packagePart
	err  *Error
}

type moduleLoad struct {
	mapping *metadata.ModuleMapping
	err     *Error
}

var (
	classFiles   onceMap[rootPath, classFileLoad]
	packageParts onceMap[packagePartKey, packagePartLoad]
	modules      onceMap[rootPath, moduleLoad]
)

// readFile reads a file whose bytes are kept (package parts resolve names lazily).
func readFile(root *classpath.Root, path string) ([]byte, bool, error) {
	return root.Read(path, nil)
}

// ClassFileSupertypes are the JVM internal names of the superclass and interfaces in the class
// file of internalName, the first on the classpath, read without building the class (found
// false: no class file), with every class its generic Signature attribute refers to
// (supertypes, their type arguments, type parameter bounds; a malformed signature is an
// error), and whether the class carries Kotlin metadata (then its Kotlin supertypes come from
// the metadata, not from these).
func (p *JvmLibraryProvider) ClassFileSupertypes(internalName string) (supers []string, kotlin, found bool, err error) {
	buf := readBuffers.Get().(*zip.Buffer)
	defer readBuffers.Put(buf)
	res, err := p.classpath.FindClass(internalName, buf)
	if err != nil || res == nil {
		return nil, false, false, err
	}
	class, err := classfile.Parse(res.Bytes)
	if err != nil {
		return nil, false, true, err
	}
	if class.SuperClass.Set {
		supers = append(supers, strings.Clone(class.SuperClass.V))
	}
	for _, i := range class.Interfaces {
		supers = append(supers, strings.Clone(i))
	}
	// The generic signature's supertypes, their type arguments and the type parameters'
	// bounds: classes the Kotlin view of the class refers to besides the raw supertypes.
	if class.Signature.Set {
		sig, err := classfile.ParseClassSignature(class.Signature.V)
		if err != nil {
			return nil, false, true, err
		}
		seen := map[string]bool{}
		for _, s := range supers {
			seen[s] = true
		}
		var addClass func(c *classfile.ClassTypeSignature)
		var addType func(t *classfile.JavaType)
		addClass = func(c *classfile.ClassTypeSignature) {
			if n := c.InternalName(); !seen[n] {
				seen[n] = true
				supers = append(supers, strings.Clone(n))
			}
			for _, seg := range c.Segments {
				for i := range seg.TypeArguments {
					if seg.TypeArguments[i].Kind != classfile.Star {
						addType(&seg.TypeArguments[i].Type)
					}
				}
			}
		}
		addType = func(t *classfile.JavaType) {
			switch {
			case t.Class != nil:
				addClass(t.Class)
			case t.Elem != nil:
				addType(t.Elem)
			}
		}
		addClass(&sig.Superclass)
		for i := range sig.Interfaces {
			addClass(&sig.Interfaces[i])
		}
		for _, tp := range sig.TypeParameters {
			if tp.ClassBound.Set {
				addType(&tp.ClassBound.V)
			}
			for i := range tp.InterfaceBounds {
				addType(&tp.InterfaceBounds[i])
			}
		}
	}
	if a := class.Annotations; a != nil {
		for _, x := range append(slices.Clip(a.Visible), a.Invisible...) {
			if x.TypeDescriptor == "Lkotlin/Metadata;" {
				kotlin = true
			}
		}
	}
	return supers, kotlin, true, nil
}

var readBuffers = sync.Pool{New: func() any { return new(zip.Buffer) }}

// readTransient reads a file into a pooled buffer, valid until release: what a class load
// keeps from it is copied (names are interned, strings cloned).
func readTransient(root *classpath.Root, path string) (data []byte, ok bool, release func(), err error) {
	buf := readBuffers.Get().(*zip.Buffer)
	data, ok, err = root.Read(path, buf)
	return data, ok, func() { readBuffers.Put(buf) }, err
}

// isAnnotatedWithContainerMeta is SpecialJvmAnnotations.isAnnotatedWithContainerMetaAnnotation
// for a class in root.
func isAnnotatedWithContainerMeta(root *classpath.Root, o Options, id sema.ClassId) (bool, error) {
	bytes, ok, release, err := readTransient(root, InternalName(id)+".class")
	defer release()
	if err != nil || !ok {
		return false, err
	}
	class, err := classfile.Parse(bytes)
	if err != nil {
		return false, err
	}
	if _, ok := o.Compiler.ReadHeader(class); !ok {
		return false, nil
	}
	_, found := class.Annotations.Find(repeatableContainerMetaAnnotationDesc)
	return found, nil
}

func binaryAnnotations(root *classpath.Root, o Options, class *classfile.ClassFile) (*binaryClassAnnotations, error) {
	return readBinaryClassAnnotations(class, func(id sema.ClassId) (bool, error) { return isAnnotatedWithContainerMeta(root, o, id) })
}

func newContainerSource(root classpath.RootKey, internal, facade string, h *metadata.KotlinClassHeader, classVersion uint16, o Options) *ContainerSource {
	return &ContainerSource{Root: root, InternalName: internal, FacadeInternalName: facade, MetadataVersion: h.MetadataVersion, ClassVersion: classVersion,
		IsIncompatible: !o.Compiler.IsCompatible(h.MetadataVersion, o.metadataVersion()), IsPreRelease: h.IsPreRelease(),
		IsUnstableJvmIrBinary: h.IsUnstableJvmIrBinary()}
}

// kotlinClassData is a parsed Kotlin class (KotlinClassFinder.findKotlinClassOrContent +
// readClassDataFrom).
type kotlinClassData struct {
	header       *metadata.KotlinClassHeader
	nameResolver *metadata.JvmNameResolver
	class        *proto.Class
	annotations  *binaryClassAnnotations
	classVersion uint16
}

// parseClassFile reads a class file that must be a Kotlin CLASS with this id
// (extractClassMetadata): kind classFileKotlin with its data, or what else it is.
func parseClassFile(root *classpath.Root, bytes []byte, id sema.ClassId, o Options) (classFileKind, *kotlinClassData, error) {
	class, err := classfile.Parse(bytes)
	if err != nil {
		return 0, nil, err
	}
	h, ok := o.Compiler.ReadHeaderWith(class, o.metadataVersion())
	if !ok {
		return classFileJava, nil, nil
	}
	if h.Kind != metadata.KindClass {
		return classFileNotAClass, nil, nil
	}
	if newInnerClassesInfo(class.InnerClasses).resolveNameByInternalName(class.ThisClass) != id || !h.Strings.Set {
		return classFileNotAClass, nil, nil
	}
	md, err := h.Decode()
	if err != nil {
		return 0, nil, err
	}
	if md.Kind != metadata.KindClass || md.Class == nil {
		return 0, nil, fail("CLASS header decoded to another kind")
	}
	annotations, err := binaryAnnotations(root, o, class)
	if err != nil {
		return 0, nil, err
	}
	return classFileKotlin, &kotlinClassData{header: h, nameResolver: md.NameResolver, class: md.Class, annotations: annotations, classVersion: class.MajorVersion}, nil
}

// rootClassLoader deserializes the Kotlin classes of one root, nested classes included.
type rootClassLoader struct {
	root     *classpath.Root
	rootKey  classpath.RootKey
	options  Options
	env      env
	registry map[sema.ClassId]sema.ClassSymbol
}

func (l *rootClassLoader) deserialize(internal string, id sema.ClassId, data *kotlinClassData, parent *context) (sema.ClassSymbol, error) {
	kind, kindOK := metadata.ClassKindOf(data.class.FlagsOrDefault())
	var defaultImpls *binaryClassAnnotations
	if kindOK && kind == proto.ClassKindInterface {
		bytes, ok, release, err := readTransient(l.root, internal+"$"+defaultImplsClassName+".class")
		defer release()
		if err != nil {
			return 0, err
		}
		if ok {
			class, err := classfile.Parse(bytes)
			if err != nil {
				return 0, err
			}
			if _, ok := l.options.Compiler.ReadHeaderWith(class, l.options.metadataVersion()); ok {
				if defaultImpls, err = binaryAnnotations(l.root, l.options, class); err != nil {
					return 0, err
				}
			}
		}
	}
	var inherited *binaryClassAnnotations
	if kindOK && kind == proto.ClassKindCompanionObject && parent != nil {
		inherited = parent.annotations.inheritableMemberAnnotations()
	}
	annotations := &jvmBinaryAnnotationDeserializer{info: data.annotations, inherited: inherited, defaultImpls: defaultImpls,
		annotationsInMetadata: l.options.annotationsInMetadata()}
	src := &classSource{classID: id, proto: data.class, names: newNames(data.nameResolver), annotations: annotations,
		consts: &jvmConstDeserializer{fields: data.annotations.fieldConstants}, isPlatformConst: true, flexible: flexibleJavaAware,
		container: newContainerSource(l.rootKey, internal, "", data.header, data.classVersion, l.options),
		// FirJvmDeserializationExtension.isMaybeFullValueClass: metadata >= 2.4.0.
		maybeFullValueClass: data.header.MetadataVersion.Version.IsAtLeast(2, 4, 0)}
	return deserializeClass(&l.env, src, parent, l)
}

func (l *rootClassLoader) nestedClass(id sema.ClassId, parent *context) (sema.ClassSymbol, bool, error) {
	internal := InternalName(id)
	bytes, ok, release, err := readTransient(l.root, internal+".class")
	defer release()
	if err != nil || !ok {
		return 0, false, err
	}
	// A nested class of a Kotlin class must be a Kotlin class (parentContext != null).
	kind, data, err := parseClassFile(l.root, bytes, id, l.options)
	if err != nil || kind != classFileKotlin {
		return 0, false, err
	}
	s, err := l.deserialize(internal, id, data, parent)
	if err != nil {
		return 0, false, err
	}
	l.registry[id] = s
	return s, true, nil
}

func (l *rootClassLoader) registerNestedTypeAlias(id sema.ClassId, s sema.ClassSymbol) {
	l.registry[id] = s
}

func loadClassFile(root *classpath.Root, rootKey classpath.RootKey, internal string, id sema.ClassId, o Options) (classFileKind, loadedClass, error) {
	bytes, ok, release, err := readTransient(root, internal+".class")
	defer release()
	if err != nil || !ok {
		return classFileNotAClass, loadedClass{}, err
	}
	kind, data, err := parseClassFile(root, bytes, id, o)
	if err != nil || kind != classFileKotlin {
		return kind, loadedClass{}, err
	}
	l := &rootClassLoader{root: root, rootKey: rootKey, options: o,
		env: env{origin: sema.Origin{Kind: sema.OriginLibrary, Root: uint32(rootKey)}}, registry: map[sema.ClassId]sema.ClassSymbol{}}
	s, err := l.deserialize(internal, id, data, nil)
	if err != nil {
		return 0, loadedClass{}, err
	}
	return classFileKotlin, loadedClass{symbol: s, nested: l.registry}, nil
}

// lazyCallables are the declarations of one name of a package part, deserialized on first
// request.
type lazyCallables struct {
	indices []int
	once    sync.Once
	symbols []sema.CallableSymbol
	err     error
}

type lazyTypeAlias struct {
	indices []int
	once    sync.Once
	symbol  sema.ClassSymbol
	err     error
}

// packagePart is a decoded file facade or multifile class part (PackagePartsCacheData), whose
// callables and type aliases are deserialized per name on first request.
type packagePart struct {
	rootKey      classpath.RootKey
	pkg          sema.FqName
	nameResolver *metadata.JvmNameResolver
	proto        *proto.Package
	table        *metadata.TypeTable
	annotations  *jvmBinaryAnnotationDeserializer
	consts       *jvmConstDeserializer
	container    *ContainerSource
	functions    map[sema.Name]*lazyCallables
	properties   map[sema.Name]*lazyCallables
	typeAliases  map[sema.Name]*lazyTypeAlias
	// names are the callable names in metadata order (functions, then properties).
	names []sema.Name
}

func readPackagePart(root *classpath.Root, rootKey classpath.RootKey, internal string, pkg sema.FqName, o Options) (*packagePart, error) {
	bytes, ok, err := readFile(root, internal+".class")
	if err != nil || !ok {
		return nil, err
	}
	class, err := classfile.Parse(bytes)
	if err != nil {
		return nil, err
	}
	h, ok := o.Compiler.ReadHeaderWith(class, o.metadataVersion())
	if !ok {
		return nil, nil
	}
	// Only file facades and multifile class parts carry package metadata.
	if (h.Kind != metadata.KindFileFacade && h.Kind != metadata.KindMultifileClassPart) || !h.Strings.Set {
		return nil, nil
	}
	md, err := h.Decode()
	if err != nil {
		return nil, err
	}
	if md.Package == nil {
		return nil, fail("package part header decoded to another kind")
	}
	facade, _ := h.MultifileClassName()
	annotations, err := binaryAnnotations(root, o, class)
	if err != nil {
		return nil, err
	}
	// FirJvmConstDeserializer(facadeBinaryClass ?: kotlinClass).
	fieldConstants := annotations.fieldConstants
	if facade != "" {
		facadeBytes, ok, release, err := readTransient(root, facade+".class")
		defer release()
		if err != nil {
			return nil, err
		}
		if ok {
			facadeClass, err := classfile.Parse(facadeBytes)
			if err != nil {
				return nil, err
			}
			if _, ok := o.Compiler.ReadHeaderWith(facadeClass, o.metadataVersion()); ok {
				fa, err := binaryAnnotations(root, o, facadeClass)
				if err != nil {
					return nil, err
				}
				fieldConstants = fa.fieldConstants
			}
		}
	}
	p := md.Package
	part := &packagePart{rootKey: rootKey, pkg: pkg, nameResolver: md.NameResolver, proto: p, table: metadata.NewTypeTable(p.TypeTable),
		annotations: &jvmBinaryAnnotationDeserializer{info: annotations, annotationsInMetadata: o.annotationsInMetadata()},
		consts:      &jvmConstDeserializer{fields: fieldConstants},
		container:   newContainerSource(rootKey, internal, facade, h, class.MajorVersion, o),
		functions:   map[sema.Name]*lazyCallables{}, properties: map[sema.Name]*lazyCallables{}, typeAliases: map[sema.Name]*lazyTypeAlias{}}
	nameOf := func(i int32) (sema.Name, error) {
		s, err := md.NameResolver.String(i)
		if err != nil {
			return 0, err
		}
		return sema.NewName(s), nil
	}
	for i := range p.Function {
		n, err := nameOf(p.Function[i].Name)
		if err != nil {
			return nil, err
		}
		if part.functions[n] == nil {
			part.functions[n] = &lazyCallables{}
			part.names = append(part.names, n)
		}
		part.functions[n].indices = append(part.functions[n].indices, i)
	}
	for i := range p.Property {
		n, err := nameOf(p.Property[i].Name)
		if err != nil {
			return nil, err
		}
		if part.properties[n] == nil {
			part.properties[n] = &lazyCallables{}
			part.names = append(part.names, n)
		}
		part.properties[n].indices = append(part.properties[n].indices, i)
	}
	for i := range p.TypeAlias {
		n, err := nameOf(p.TypeAlias[i].Name)
		if err != nil {
			return nil, err
		}
		if part.typeAliases[n] == nil {
			part.typeAliases[n] = &lazyTypeAlias{}
		}
		part.typeAliases[n].indices = append(part.typeAliases[n].indices, i)
	}
	return part, nil
}

func (p *packagePart) context() (*context, error) {
	e := &env{origin: sema.Origin{Kind: sema.OriginLibrary, Root: uint32(p.rootKey)}}
	return rootContext(e, newNames(p.nameResolver), p.table, p.annotations, flexibleJavaAware, p.consts, p.pkg, sema.FqRoot, false, nil)
}

func (p *packagePart) file() string { return rootFile(p.rootKey, p.container.InternalName+".class") }

func (p *packagePart) libraryError(err error) *Error {
	return &Error{File: p.file(), Message: err.Error()}
}

func (p *packagePart) loadFunctions(name sema.Name) ([]sema.CallableSymbol, *Error) {
	l := p.functions[name]
	if l == nil {
		return nil, nil
	}
	l.once.Do(func() {
		ctx, err := p.context()
		if err != nil {
			l.err = err
			return
		}
		for _, i := range l.indices {
			s, err := ctx.loadFunction(&p.proto.Function[i], nil, p.container)
			if err != nil {
				l.symbols, l.err = nil, err
				return
			}
			l.symbols = append(l.symbols, s)
		}
	})
	if l.err != nil {
		return nil, p.libraryError(l.err)
	}
	return l.symbols, nil
}

func (p *packagePart) loadProperties(name sema.Name) ([]sema.CallableSymbol, *Error) {
	l := p.properties[name]
	if l == nil {
		return nil, nil
	}
	l.once.Do(func() {
		ctx, err := p.context()
		if err != nil {
			l.err = err
			return
		}
		for _, i := range l.indices {
			s, _, err := ctx.loadProperty(&p.proto.Property[i], nil, p.container)
			if err != nil {
				l.symbols, l.err = nil, err
				return
			}
			l.symbols = append(l.symbols, s)
		}
	})
	if l.err != nil {
		return nil, p.libraryError(l.err)
	}
	return l.symbols, nil
}

// typeAlias is findAndDeserializeTypeAlias for this part (ids.single()); ok false when the
// part has no such alias.
func (p *packagePart) typeAlias(id sema.ClassId) (sema.ClassSymbol, bool, *Error) {
	l := p.typeAliases[id.ShortName()]
	if l == nil {
		return 0, false, nil
	}
	l.once.Do(func() {
		if len(l.indices) != 1 {
			l.err = fail("%d type aliases named %s", len(l.indices), id.ShortName())
			return
		}
		ctx, err := p.context()
		if err != nil {
			l.err = err
			return
		}
		l.symbol, l.err = ctx.loadTypeAlias(&p.proto.TypeAlias[l.indices[0]], id)
	})
	if l.err != nil {
		return 0, true, p.libraryError(l.err)
	}
	return l.symbol, true, nil
}

type moduleEntry struct {
	root    classpath.RootKey
	mapping *metadata.ModuleMapping
}

type callableKey struct {
	pkg  sema.FqName
	name sema.Name
}

// JvmLibraryProvider is JvmClassFileBasedSymbolProvider for one classpath. It is safe for
// concurrent use.
type JvmLibraryProvider struct {
	classpath *classpath.Classpath
	options   Options
	java      JavaClassFinder

	modulesOnce sync.Once
	// modules are every .kotlin_module of the classpath, in classpath order (loadedModules).
	modules []moduleEntry
	// modulePackages is computePackageSetWithNonClassDeclarations.
	modulePackagesOnce sync.Once
	modulePackages     map[sema.FqName]bool

	classes   memoMap[sema.ClassId, sema.ClassSymbol]
	parts     memoMap[sema.FqName, []*packagePart]
	callables memoMap[callableKey, []sema.CallableSymbol]

	errorsMu sync.Mutex
	errors   []Error
}

// NewJvmLibraryProvider is the provider of a classpath; java (nil: none) builds the Java
// classes it meets.
func NewJvmLibraryProvider(cp *classpath.Classpath, o Options, java JavaClassFinder) *JvmLibraryProvider {
	return &JvmLibraryProvider{classpath: cp, options: o, java: java}
}

func (p *JvmLibraryProvider) Classpath() *classpath.Classpath { return p.classpath }

// Errors are every error met by lookups of this provider so far (unreadable roots included).
func (p *JvmLibraryProvider) Errors() []Error {
	var out []Error
	roots, err := p.classpath.RootErrors()
	if err != nil {
		out = append(out, Error{File: "<classpath>", Message: err.Error()})
	}
	for _, r := range roots {
		out = append(out, Error{File: p.classpath.RootPath(r.Root), Message: r.Err.Error()})
	}
	p.errorsMu.Lock()
	reported := slices.Clone(p.errors)
	p.errorsMu.Unlock()
	// Errors are reported by whichever goroutine loads the data first (resolution workers, the
	// background prefetch): sorted, the list does not depend on that order.
	slices.SortStableFunc(reported, func(a, b Error) int {
		return cmp.Or(strings.Compare(a.File, b.File), strings.Compare(a.Message, b.Message))
	})
	return append(out, reported...)
}

func (p *JvmLibraryProvider) report(e *Error) {
	p.errorsMu.Lock()
	p.errors = append(p.errors, *e)
	p.errorsMu.Unlock()
}

func (p *JvmLibraryProvider) loadedModules() []moduleEntry {
	p.modulesOnce.Do(func() {
		mv := p.options.metadataVersion()
		for _, f := range p.classpath.KotlinModules() {
			loaded := modules.getOrInit(rootPath{f.RootKey, f.Path, p.options}, func() moduleLoad {
				file := rootFile(f.RootKey, f.Path)
				bytes, err := f.Read(nil)
				if err != nil {
					return moduleLoad{err: &Error{File: file, Message: err.Error()}}
				}
				m, err := metadata.LoadModuleMapping(bytes, metadata.ModuleMappingOptions{IsJvmPackageNameSupported: true,
					MetadataVersionFromLanguageVersion: &mv, Compiler: p.options.Compiler})
				if err != nil {
					return moduleLoad{err: &Error{File: file, Message: err.Error()}}
				}
				// loadModuleMapping: an incompatible module is reported and treated as empty.
				if m.Status == metadata.ModuleEmpty {
					return moduleLoad{err: &Error{File: file, Message: fmt.Sprintf(
						"Module was compiled with an incompatible version of Kotlin. The binary version of its metadata is %s, expected version is %s.",
						m.Version, mv)}}
				}
				return moduleLoad{mapping: m}
			})
			if loaded.err != nil {
				p.report(loaded.err)
				continue
			}
			p.modules = append(p.modules, moduleEntry{f.RootKey, loaded.mapping})
		}
	})
	return p.modules
}

func (p *JvmLibraryProvider) hasModulePackage(pkg sema.FqName) bool {
	p.modulePackagesOnce.Do(func() {
		p.modulePackages = map[sema.FqName]bool{}
		for _, m := range p.loadedModules() {
			for _, pp := range m.mapping.Packages {
				p.modulePackages[sema.ParseFqName(pp.PackageFqName)] = true
			}
		}
	})
	return p.modulePackages[pkg]
}

// ModulePackages are the packages of the .kotlin_module files of the classpath, sorted.
func (p *JvmLibraryProvider) ModulePackages() []sema.FqName {
	p.hasModulePackage(sema.FqRoot)
	out := make([]sema.FqName, 0, len(p.modulePackages))
	for pkg := range p.modulePackages {
		out = append(out, pkg)
	}
	slices.SortFunc(out, func(a, b sema.FqName) int { return strings.Compare(a.String(), b.String()) })
	return out
}

type partFacadeName struct {
	part, facade string
	hasFacade    bool
}

// FindPackageParts is JvmPackagePartProviderBase.findPackageParts: the internal names of the
// file facades and multifile parts of a package, parts of a multifile facade seen in an
// earlier root skipped.
func (p *JvmLibraryProvider) FindPackageParts(pkg sema.FqName) []string {
	if !p.hasModulePackage(pkg) {
		return nil
	}
	pkgString := pkg.String()
	// getPackageParts: parts merged per root, roots in first-appearance order.
	type group struct {
		root  classpath.RootKey
		parts []partFacadeName
	}
	var groups []group
	for _, m := range p.loadedModules() {
		parts, ok := m.mapping.FindPackageParts(pkgString)
		if !ok {
			continue
		}
		gi := -1
		for i := range groups {
			if groups[i].root == m.root {
				gi = i
				break
			}
		}
		if gi < 0 {
			groups = append(groups, group{root: m.root})
			gi = len(groups) - 1
		}
		g := &groups[gi]
		for _, part := range parts.Parts() {
			facade, has := parts.MultifileFacadeName(part)
			found := false
			for i := range g.parts {
				if g.parts[i].part == part {
					g.parts[i].facade, g.parts[i].hasFacade, found = facade, has, true
					break
				}
			}
			if !found {
				g.parts = append(g.parts, partFacadeName{part, facade, has})
			}
		}
	}
	var result []string
	seen := map[string]bool{}
	visitedFacades := map[string]bool{}
	for _, g := range groups {
		for _, pf := range g.parts {
			if (!pf.hasFacade || !visitedFacades[pf.facade]) && !seen[pf.part] {
				seen[pf.part] = true
				result = append(result, pf.part)
			}
		}
		for _, pf := range g.parts {
			if pf.hasFacade {
				visitedFacades[pf.facade] = true
			}
		}
	}
	return result
}

func (p *JvmLibraryProvider) locate(path string) (*classpath.Root, classpath.RootKey, bool) {
	id, ok := p.classpath.Locate(path)
	if !ok {
		return nil, 0, false
	}
	root, err := p.classpath.Root(id)
	if err != nil {
		return nil, 0, false
	}
	return root, p.classpath.RootKey(id), true
}

// packageParts is getPackageParts (computePackagePartsInfos).
func (p *JvmLibraryProvider) packageParts(pkg sema.FqName) []*packagePart {
	return p.parts.getOrCompute(pkg, func() []*packagePart {
		var out []*packagePart
		for _, part := range p.FindPackageParts(pkg) {
			path := part + ".class"
			root, key, ok := p.locate(path)
			if !ok {
				continue
			}
			loaded := packageParts.getOrInit(packagePartKey{rootPath{key, part, p.options}, pkg}, func() packagePartLoad {
				pp, err := readPackagePart(root, key, part, pkg, p.options)
				if err != nil {
					return packagePartLoad{err: &Error{File: rootFile(key, path), Message: err.Error()}}
				}
				return packagePartLoad{part: pp}
			})
			switch {
			case loaded.err != nil:
				p.report(loaded.err)
			case loaded.part != nil:
				out = append(out, loaded.part)
			}
		}
		return out
	})
}

// Prefetch loads the package parts of pkgs into the process-wide cache (the parts a later
// packageParts reads; nothing is reported or memoized per provider here: a load error is
// reported by the access that needs the part, as without the prefetch).
func (p *JvmLibraryProvider) Prefetch(pkgs []sema.FqName) {
	for _, pkg := range pkgs {
		for _, part := range p.FindPackageParts(pkg) {
			root, key, ok := p.locate(part + ".class")
			if !ok {
				continue
			}
			packageParts.getOrInit(packagePartKey{rootPath{key, part, p.options}, pkg}, func() packagePartLoad {
				pp, err := readPackagePart(root, key, part, pkg, p.options)
				if err != nil {
					return packagePartLoad{err: &Error{File: rootFile(key, part+".class"), Message: err.Error()}}
				}
				return packagePartLoad{part: pp}
			})
		}
	}
}

// classFile loads the class file internal of the first root that has it (ok false: none, or
// it could not be read).
func (p *JvmLibraryProvider) classFile(internal string, id sema.ClassId) (*classFileLoad, bool) {
	path := internal + ".class"
	root, key, ok := p.locate(path)
	if !ok {
		return nil, false
	}
	o := p.options
	loaded := classFiles.getOrInit(rootPath{key, internal, o}, func() classFileLoad {
		kind, l, err := loadClassFile(root, key, internal, id, o)
		if err != nil {
			return classFileLoad{err: &Error{File: rootFile(key, path), Message: err.Error()}}
		}
		return classFileLoad{kind: kind, loaded: l}
	})
	if loaded.err != nil {
		p.report(loaded.err)
		return nil, false
	}
	return &loaded, true
}

func isTypeAlias(s sema.ClassSymbol) bool { return s.Data().Like.Tag == sema.LikeTypeAlias }

// getClass is getClass.
func (p *JvmLibraryProvider) getClass(id sema.ClassId) (sema.ClassSymbol, bool) {
	if id.IsLocal() {
		return 0, false
	}
	outermost := id.Outermost()
	if outermost != id {
		// Load the outermost class first: nested classes are deserialized with it.
		l, ok := p.classFile(InternalName(outermost), outermost)
		if !ok {
			return 0, false
		}
		switch l.kind {
		case classFileKotlin:
			if s, ok := l.loaded.nested[id]; ok {
				return s, !isTypeAlias(s)
			}
		case classFileJava:
			if p.java == nil {
				return 0, false
			}
			return p.java.FindJavaClass(p.classpath, id)
		default:
			return 0, false
		}
	}
	l, ok := p.classFile(InternalName(id), id)
	if !ok {
		return 0, false
	}
	switch {
	case l.kind == classFileKotlin:
		return l.loaded.symbol, true
	case l.kind == classFileJava && outermost == id && p.java != nil:
		return p.java.FindJavaClass(p.classpath, id)
	}
	return 0, false
}

// getTypeAlias is getTypeAlias.
func (p *JvmLibraryProvider) getTypeAlias(id sema.ClassId) (sema.ClassSymbol, bool) {
	if _, nested := id.Outer(); nested {
		outermost := id.Outermost()
		l, ok := p.classFile(InternalName(outermost), outermost)
		if !ok || l.kind != classFileKotlin {
			return 0, false
		}
		s, ok := l.loaded.nested[id]
		return s, ok && isTypeAlias(s)
	}
	if !p.hasModulePackage(id.Package()) {
		return 0, false
	}
	for _, part := range p.packageParts(id.Package()) {
		s, found, err := part.typeAlias(id)
		if err != nil {
			p.report(err)
			return 0, false
		}
		if found {
			return s, true
		}
	}
	return 0, false
}

// TopLevelCallableNames are the names of the top-level callables of a package
// (computeTopLevelCallableNames), in metadata order of the parts.
func (p *JvmLibraryProvider) TopLevelCallableNames(pkg sema.FqName) []sema.Name {
	var out []sema.Name
	seen := map[sema.Name]bool{}
	for _, part := range p.packageParts(pkg) {
		for _, n := range part.names {
			if !seen[n] {
				seen[n] = true
				out = append(out, n)
			}
		}
	}
	return out
}

func (p *JvmLibraryProvider) JdkModuleOfPackage(root uint32, pkg string) (string, bool, bool) {
	id, image, module, ok := p.classpath.PackageModule(pkg)
	// root is the key of the root (Origin.Root), not its index in this classpath.
	if !ok || uint32(p.classpath.RootKey(id)) != root {
		return "", false, false
	}
	exported, known, err := image.IsPackageExported(pkg, "")
	if err != nil {
		panic(fmt.Sprintf("module descriptor of %s in the JDK image: %v", module, err))
	}
	return module, exported || !known, true
}

func (p *JvmLibraryProvider) ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool) {
	// The outermost-class gate of class lookup: nested Kotlin declarations are supplied by
	// metadata, even when a separate nested class file exists.
	outermost := id.Outermost()
	if !id.IsLocal() && p.java != nil {
		if l, ok := p.classFile(InternalName(outermost), outermost); ok && l.kind == classFileJava {
			if as, ok := p.java.FindJavaClassAnnotations(p.classpath, id); ok {
				return as, true
			}
		}
	}
	c, ok := p.ClassLike(id)
	if !ok {
		return nil, false
	}
	as, _ := c.Data().Annotations.Get()
	return as, true
}

func (p *JvmLibraryProvider) ClassLike(id sema.ClassId) (sema.ClassSymbol, bool) {
	found := p.classLikeCached(id)
	// The cache holds identities, and a recursive request made while a Java header is being
	// completed publishes the class before its header is: every lookup asks the finder again,
	// so the header is complete or in progress on this goroutine, never on another one.
	if found != 0 && p.java != nil {
		d := found.Data()
		if d.Origin.Kind == sema.OriginJava {
			if _, done := d.Supertypes.Get(); !done {
				if completed, _ := p.java.FindJavaClass(p.classpath, id); completed != found {
					panic("library: Java class " + id.String() + " changed identity")
				}
			}
		}
	}
	return found, found != 0
}

func (p *JvmLibraryProvider) classLikeCached(id sema.ClassId) sema.ClassSymbol {
	return p.classes.getOrCompute(id, func() sema.ClassSymbol {
		class, ok := p.getClass(id)
		// Classes win over type aliases, except an expect class (KT-65840).
		if ok {
			if st, _ := class.Data().Status.Get(); !st.Has(sema.StatusExpect) {
				return class
			}
		}
		if alias, ok := p.getTypeAlias(id); ok {
			return alias
		}
		return class
	})
}

func (p *JvmLibraryProvider) TopLevelCallables(dst []sema.CallableSymbol, pkg sema.FqName, name sema.Name) []sema.CallableSymbol {
	if !p.hasModulePackage(pkg) {
		return dst
	}
	found := p.callables.getOrCompute(callableKey{pkg, name}, func() []sema.CallableSymbol {
		parts := p.packageParts(pkg)
		var v []sema.CallableSymbol
		for _, part := range parts {
			s, err := part.loadFunctions(name)
			if err != nil {
				p.report(err)
			}
			v = append(v, s...)
		}
		for _, part := range parts {
			s, err := part.loadProperties(name)
			if err != nil {
				p.report(err)
			}
			v = append(v, s...)
		}
		return v
	})
	return append(dst, found...)
}

func (p *JvmLibraryProvider) HasPackage(pkg sema.FqName) bool {
	return p.classpath.HasPackage(pkg.SlashString()) || len(p.FindPackageParts(pkg)) > 0
}
