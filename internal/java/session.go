package java

// Port of crates/kestrel_java/src/session.rs: finding Java classes by ClassId across Java
// sources, the classpath and Kotlin sources, with lazy, cached model construction (upstream's
// JavaClassFinderImpl / BinaryJavaClassReader.kt and java-direct's JavaClassFinderOverAstImpl /
// JavaPackageIndexer, Kotlin project, Apache License 2.0).
//
// Lookup order (first wins), as in java-direct's tryResolve: Java sources of the module, then
// the ExternalClassProvider (Kotlin sources), then the classpath.

import (
	"cmp"
	"slices"
	"strings"
	"sync"

	"github.com/agatan/kestrel/internal/flight"
	cf "github.com/agatan/kestrel/internal/jvm/classfile"
	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/jvm/zip"
	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/sema"
)

// ExternalClassProvider supplies classes visible to Java code that are neither Java sources
// nor class files: Kotlin sources of the module (seen by Java through light classes).
type ExternalClassProvider interface {
	ClassExists(id sema.ClassId) bool
	ClassShape(id sema.ClassId) *ClassShape
	// Supertypes are the direct supertypes as Java sees them (ok false: unknown).
	Supertypes(id sema.ClassId) ([]ClassifierType, bool)
	// IsTypeUseAnnotation: @Target(AnnotationTarget.TYPE).
	IsTypeUseAnnotation(id sema.ClassId) bool
	// ConstantValue is a const val (member or companion) of class id, or of a file facade.
	ConstantValue(id sema.ClassId, name sema.Name) *Constant
	ModulePackages(module string) []sema.FqName
}

// sharedEntry is what a binary class entry derives from class files alone (the class's own,
// and for a nested class its outer class's in the same root): shared by every session.
type sharedEntry struct {
	header   *binaryClassHeader
	path     string
	hasOuter bool
}

// binaryEntry is a binary class of a session's classpath: the shared header and the root
// (a per-classpath index) it was found in.
type binaryEntry struct {
	shared *sharedEntry
	root   int
}

type rootClass struct {
	root classpath.RootKey
	id   sema.ClassId
}

const shards = 64

// maxShardEntries bounds a shard of a rootClassMap. Root keys are never reused, so the entries
// of classpaths that are gone would otherwise stay for the life of the process; a full shard
// is dropped (its values are caches: sessions memoize what they got, and anything else is
// read again on demand). 64 shards of 16Ki entries hold a large classpath several times over.
const maxShardEntries = 1 << 14

// rootClassMap is a process-wide map from located classes, sharded by key.
type rootClassMap[V any] struct {
	shards [shards]rootClassShard[V]
}

type rootClassShard[V any] struct {
	sync.RWMutex
	m map[rootClass]V
}

// put stores v at k; the caller holds the lock.
func (s *rootClassShard[V]) put(k rootClass, v V) {
	if _, ok := s.m[k]; !ok && len(s.m) >= maxShardEntries {
		s.m = nil
	}
	if s.m == nil {
		s.m = map[rootClass]V{}
	}
	s.m[k] = v
}

func (m *rootClassMap[V]) shard(k rootClass) int {
	h := (uint64(k.root)*0x9E3779B97F4A7C15 ^ uint64(k.id)) * 0xff51afd7ed558ccd
	return int(h >> 58)
}

func (m *rootClassMap[V]) get(k rootClass) (V, bool) {
	s := &m.shards[m.shard(k)]
	s.RLock()
	v, ok := s.m[k]
	s.RUnlock()
	return v, ok
}

// insert stores v unless k is present, and returns the stored value.
func (m *rootClassMap[V]) insert(k rootClass, v V) V {
	s := &m.shards[m.shard(k)]
	s.Lock()
	defer s.Unlock()
	if old, ok := s.m[k]; ok {
		return old
	}
	s.put(k, v)
	return v
}

// headers are the class file headers by located class (nil: not a class there). Sessions of
// different classpaths read the same roots (shared through a RootCache), so a header is read
// once per process, not per session.
var headers rootClassMap[*sharedEntry]

// Session finds Java classes and builds their models. It is safe for concurrent use.
type Session struct {
	classpath *classpath.Classpath
	external  ExternalClassProvider
	src       *sourceSet

	mu sync.RWMutex
	// binaryEntries and located are read without locks (a nil entry: absent).
	binaryEntries sema.DenseTable[sema.ClassId, *binaryEntry]
	classes       map[sema.ClassId]*Class
	supertypeIds  map[sema.ClassId][]sema.ClassId
	// sourceRefs memoizes sourceClass (nil value: not a source class).
	sourceRefs map[sema.ClassId]*sourceClassRef
	// located memoizes where the classpath finds top-level classes (locatedRoot).
	located sema.DenseTable[sema.ClassId, locatedClass]
	// sourceSupertypes are the computed supertypes of source classes (complete answers only).
	sourceSupertypes map[sema.ClassId][]ClassifierType
	typeUse          map[sema.ClassId]bool
	// sourceConstants are the folded values of source fields (nil value: not a constant).
	sourceConstants map[constantKey]*Constant
}

var buffers = sync.Pool{New: func() any { return new(zip.Buffer) }}

// NewSession is a session over a classpath, Java sources of the module and the classes of
// Kotlin sources (external may be nil).
func NewSession(cp *classpath.Classpath, sources []SourceFile, external ExternalClassProvider) *Session {
	return &Session{
		classpath:        cp,
		external:         external,
		src:              newSourceSet(sources),
		classes:          map[sema.ClassId]*Class{},
		supertypeIds:     map[sema.ClassId][]sema.ClassId{},
		sourceSupertypes: map[sema.ClassId][]ClassifierType{},
		sourceRefs:       map[sema.ClassId]*sourceClassRef{},
		typeUse:          map[sema.ClassId]bool{},
		sourceConstants:  map[constantKey]*Constant{},
	}
}

func (s *Session) Classpath() *classpath.Classpath { return s.classpath }

// FindClass is JavaClassFinder.findClass: the model of a Java class (source or binary), built
// on first request; nil when there is no such Java class (Kotlin source classes are not Java
// classes, only visible through Env queries).
func (s *Session) FindClass(id sema.ClassId) (*Class, error) { return (&resolver{s: s}).findClass(id) }

// readRoot reads path of a root into buf.
func (s *Session) readRoot(root int, path string, buf *zip.Buffer) ([]byte, bool, error) {
	r, err := s.classpath.Root(root)
	if err != nil {
		return nil, false, &InconsistentClassFileError{Class: path, Reason: err.Error()}
	}
	return r.Read(path, buf)
}

// isBinaryOnly: every Env answer of the session is a function of where its classpath locates
// classes (no Java sources, no Kotlin classes), so binary models can be shared.
func (s *Session) isBinaryOnly() bool { return len(s.src.files) == 0 && s.external == nil }

// resolution is how a class id resolved in the classpath a binary model was built with.
type resolution struct {
	id    sema.ClassId
	root  classpath.RootKey
	found bool
}

// sharedModel is a binary class model and the resolutions of every class its build asked
// about: valid in any binary-only session resolving those classes to the same roots.
type sharedModel struct {
	resolutions []resolution
	class       *Class
}

// binaryModelRace counts the binary models built and those dropped for an equal model another
// goroutine stored first (KESTREL_PERF_COUNTERS).
var binaryModelRace = perfcount.NewRace("java.binaryModel")

// models are the binary class models by located class, one per distinct resolution of the
// classes they refer to (usually one).
var models rootClassMap[[]*sharedModel]

// maxModelsPerClass bounds the models kept for one located class.
const maxModelsPerClass = 8

// binaryModel is the model of binary class id of a binary-only session, shared with every
// other such session that resolves the classes the model refers to the same way. A binary
// build asks its environment only ClassExists, ClassShape and BinaryClassMapsInternalName
// (see recorder); their answers are functions of the class files at the roots the classpath
// locates the asked classes in, so equal resolutions give an equal model.
func (s *Session) binaryModel(id sema.ClassId, e *binaryEntry) (*Class, error) {
	k := rootClass{s.classpath.RootKey(e.root), id}
	for {
		known, _ := models.get(k)
		for _, m := range known {
			ok, err := s.resolvesAs(m.resolutions)
			if err != nil {
				return nil, err
			}
			if ok {
				return m.class, nil
			}
		}
		// One build per located class at a time: a session meeting a build in progress waits
		// for it and takes its model if the classpath resolves its classes the same way.
		var c *Class
		var err error
		if modelBuilds.Do(k, func() { c, err = s.buildBinaryModel(k, e) }) {
			return c, err
		}
	}
}

// modelBuilds deduplicates concurrent builds of the binary model of a located class.
var modelBuilds flight.Group[rootClass]

// buildBinaryModel builds and stores the model of a located class for this session's
// resolutions, or returns an equal model stored meanwhile.
func (s *Session) buildBinaryModel(k rootClass, e *binaryEntry) (*Class, error) {
	rec := &recorder{s: s}
	start := perfcount.Now()
	c, err := s.buildBinary(rec, e)
	if err != nil {
		return nil, err
	}
	rs := rec.resolutions
	slices.SortFunc(rs, func(a, b resolution) int {
		return cmp.Or(cmp.Compare(a.id, b.id), cmp.Compare(a.root, b.root), cmp.Compare(b2i(a.found), b2i(b.found)))
	})
	rs = slices.Compact(rs)
	model := &sharedModel{resolutions: rs, class: c}
	sh := &models.shards[models.shard(k)]
	sh.Lock()
	defer sh.Unlock()
	list := sh.m[k]
	for _, m := range list {
		if slices.Equal(m.resolutions, rs) {
			// An equal model built meanwhile (by a goroutine that did not wait): use it, and
			// drop this one.
			if perfcount.On {
				binaryModelRace.Build(start, true)
			}
			return m.class, nil
		}
	}
	if perfcount.On {
		binaryModelRace.Build(start, false)
	}
	// A new slice: readers may hold the old one. Past maxModelsPerClass resolutions (classpaths
	// that keep changing around the class) the oldest is forgotten.
	if len(list) >= maxModelsPerClass {
		list = list[len(list)-maxModelsPerClass+1:]
	}
	sh.put(k, append(list[:len(list):len(list)], model))
	return c, nil
}

func b2i(b bool) int {
	if b {
		return 1
	}
	return 0
}

// resolvesAs: this session resolves every recorded class as recorded.
func (s *Session) resolvesAs(rs []resolution) (bool, error) {
	for _, r := range rs {
		root, found, err := s.locatedRoot(r.id)
		if err != nil {
			return false, err
		}
		if found != r.found || (found && root != r.root) {
			return false, nil
		}
	}
	return true, nil
}

// recorder is the environment of a shared binary build: a binary-only session's answers,
// recording how the classpath resolves every class asked about. A build runs on one
// goroutine, so the recording needs no lock.
type recorder struct {
	s           *Session
	resolutions []resolution
}

func (r *recorder) record(id sema.ClassId) error {
	root, found, err := r.s.locatedRoot(id)
	if err != nil {
		return err
	}
	if !found {
		root = 0
	}
	r.resolutions = append(r.resolutions, resolution{id, root, found})
	return nil
}

func (r *recorder) ClassExists(id sema.ClassId) (bool, error) {
	if err := r.record(id); err != nil {
		return false, err
	}
	return r.s.ClassExists(id)
}

func (r *recorder) ClassShape(id sema.ClassId) (*ClassShape, error) {
	if err := r.record(id); err != nil {
		return nil, err
	}
	return r.s.ClassShape(id)
}

func (r *recorder) BinaryClassMapsInternalName(id sema.ClassId, internalName string) (bool, error) {
	if err := r.record(id); err != nil {
		return false, err
	}
	return r.s.BinaryClassMapsInternalName(id, internalName)
}

func (s *Session) buildBinary(env BinaryEnv, e *binaryEntry) (*Class, error) {
	buf := buffers.Get().(*zip.Buffer)
	defer buffers.Put(buf)
	data, ok, err := s.readRoot(e.root, e.shared.path, buf)
	if err != nil {
		return nil, err
	}
	if !ok {
		return nil, &InconsistentClassFileError{Class: e.shared.path, Reason: "class file disappeared"}
	}
	c, err := cf.Parse(data)
	if err != nil {
		return nil, err
	}
	origin := Origin{Root: s.classpath.RootKey(e.root), Path: e.shared.path}
	return buildBinaryClass(env, c, e.shared.header, origin, e.shared.hasOuter)
}

// HasPackage is JavaClassFinder.findPackage != nil: the package has Java sources (or is an
// ancestor of one) or classpath entries.
// PrefetchSourceIndex builds the index of the Java sources (an error is reported by the
// queries that need the index, as without the prefetch).
func (s *Session) PrefetchSourceIndex() { _, _ = s.src.index() }

func (s *Session) HasPackage(fq sema.FqName) (bool, error) {
	idx, err := s.src.index()
	if err != nil {
		return false, err
	}
	if _, ok := idx.packages[fq]; ok {
		return true, nil
	}
	return s.classpath.HasPackage(fq.SlashString()), nil
}

// binaryEntry is readBinaryJavaClass up to the header, memoized (nil: no such class).
func (s *Session) binaryEntry(id sema.ClassId) (*binaryEntry, error) {
	if p := s.binaryEntries.Get(id); p != nil {
		return *p, nil
	}
	e, err := s.readBinaryEntry(id)
	if err != nil {
		return nil, err
	}
	// A racing read of the same class is equivalent; the first stored is kept.
	if !s.binaryEntries.CompareAndSwap(id, nil, &e) {
		return *s.binaryEntries.Get(id), nil
	}
	return e, nil
}

// readBinaryEntry: nested classes are found next to their outer class file, through the outer
// class's own InnerClasses entries.
func (s *Session) readBinaryEntry(id sema.ClassId) (*binaryEntry, error) {
	if id.IsLocal() {
		return nil, nil
	}
	if outer, ok := id.Outer(); ok {
		oe, err := s.binaryEntry(outer)
		if err != nil || oe == nil {
			return nil, err
		}
		root := oe.root
		shared, err := s.sharedEntry(root, id, func() (*sharedEntry, error) {
			oh := oe.shared.header
			access, ok := oh.ownInnerClassAccess(id.ShortName())
			if !ok {
				return nil, nil
			}
			path := oh.internalName + "$" + id.ShortName().String() + ".class"
			r, err := s.classpath.Root(root)
			if err != nil {
				// A root that cannot be opened has no classes (as Rust's `.ok()`).
				return nil, nil
			}
			buf := buffers.Get().(*zip.Buffer)
			defer buffers.Put(buf)
			data, ok, err := r.Read(path, buf)
			if err != nil || !ok {
				return nil, err
			}
			c, err := cf.Parse(data)
			if err != nil {
				return nil, err
			}
			h, err := readHeader(c, id, oh, access)
			if err != nil {
				return nil, err
			}
			return &sharedEntry{header: h, path: path, hasOuter: true}, nil
		})
		if err != nil || shared == nil {
			return nil, err
		}
		return &binaryEntry{shared, root}, nil
	}
	path := topLevelClassPath(id)
	root, ok := s.classpath.Locate(path)
	if !ok {
		return nil, nil
	}
	shared, err := s.sharedEntry(root, id, func() (*sharedEntry, error) {
		buf := buffers.Get().(*zip.Buffer)
		defer buffers.Put(buf)
		data, ok, err := s.readRoot(root, path, buf)
		if err != nil {
			return nil, err
		}
		if !ok {
			return nil, &InconsistentClassFileError{Class: path, Reason: "class file disappeared"}
		}
		c, err := cf.Parse(data)
		if err != nil {
			return nil, err
		}
		// A '$' in the file name may come from a nested class rather than a top-level one.
		if strings.IndexByte(id.ShortName().String(), '$') >= 0 && isNotTopLevelClass(c) {
			return nil, nil
		}
		h, err := readHeader(c, id, nil, 0)
		if err != nil {
			return nil, err
		}
		return &sharedEntry{header: h, path: path}, nil
	})
	if err != nil || shared == nil {
		return nil, err
	}
	return &binaryEntry{shared, root}, nil
}

// sharedEntry is the headers entry of id in root, read with read on first request.
func (s *Session) sharedEntry(root int, id sema.ClassId, read func() (*sharedEntry, error)) (*sharedEntry, error) {
	k := rootClass{s.classpath.RootKey(root), id}
	if e, ok := headers.get(k); ok {
		return e, nil
	}
	e, err := read()
	if err != nil {
		return nil, err
	}
	return headers.insert(k, e), nil
}

// locatedRoot is the root this session's classpath finds class id in (ok false: not a binary
// class here), as ClassExists probes it.
func (s *Session) locatedRoot(id sema.ClassId) (classpath.RootKey, bool, error) {
	if _, nested := id.Outer(); !nested && strings.IndexByte(id.ShortName().String(), '$') < 0 {
		if p := s.located.Get(id); p != nil {
			return p.root, p.found, nil
		}
		var l locatedClass
		if r, found := s.classpath.Locate(topLevelClassPath(id)); found {
			l = locatedClass{s.classpath.RootKey(r), true}
		}
		s.located.CompareAndSwap(id, nil, &l)
		return l.root, l.found, nil
	}
	e, err := s.binaryEntry(id)
	if err != nil || e == nil {
		return 0, false, err
	}
	return s.classpath.RootKey(e.root), true, nil
}

type locatedClass struct {
	root  classpath.RootKey
	found bool
}

// topLevelClassPath is pkg/Name.class of a top-level class.
func topLevelClassPath(id sema.ClassId) string {
	pkg := id.Package().SlashString()
	if pkg == "" {
		return id.ShortName().String() + ".class"
	}
	return pkg + "/" + id.ShortName().String() + ".class"
}

// ---------------------------------------------------------------------------- Env

func (s *Session) ClassExists(id sema.ClassId) (bool, error) {
	r, err := s.sourceClassIfIndexed(id)
	if err != nil || r != nil {
		return r != nil, err
	}
	if s.external != nil && s.external.ClassExists(id) {
		return true, nil
	}
	_, ok, err := s.locatedRoot(id)
	return ok, err
}

func (s *Session) ClassShape(id sema.ClassId) (*ClassShape, error) {
	r, err := s.sourceClassIfIndexed(id)
	if err != nil {
		return nil, err
	}
	if r != nil {
		s.mu.RLock()
		sh := r.shape
		s.mu.RUnlock()
		if sh == nil {
			sh = sourceClassShape(r)
			s.mu.Lock()
			if r.shape == nil {
				r.shape = sh
			}
			sh = r.shape
			s.mu.Unlock()
		}
		return sh, nil
	}
	if s.external != nil {
		if sh := s.external.ClassShape(id); sh != nil {
			return sh, nil
		}
	}
	e, err := s.binaryEntry(id)
	if err != nil || e == nil {
		return nil, err
	}
	return e.shared.header.shape, nil
}

func (s *Session) BinaryClassMapsInternalName(id sema.ClassId, internalName string) (bool, error) {
	e, err := s.binaryEntry(id)
	if err != nil || e == nil {
		return false, err
	}
	return e.shared.header.context.mapInternalNameToClassId(internalName) == id, nil
}

func (s *Session) Supertypes(id sema.ClassId) ([]ClassifierType, bool, error) {
	return (&resolver{s: s}).supertypes(id)
}

func (s *Session) IsTypeUseAnnotation(id sema.ClassId) (bool, error) {
	return (&resolver{s: s}).isTypeUseAnnotation(id)
}

func (s *Session) ConstantValue(id sema.ClassId, name sema.Name) (*Constant, error) {
	return (&resolver{s: s}).constantValue(id, name)
}

func (s *Session) DeclaresField(id sema.ClassId, name sema.Name) (bool, error) {
	r, err := s.sourceClassIfIndexed(id)
	if err != nil {
		return false, err
	}
	if r != nil {
		return sourceDeclaresField(r, name), nil
	}
	if s.external != nil && s.external.ClassExists(id) {
		return s.external.ConstantValue(id, name) != nil, nil
	}
	c, err := s.FindClass(id)
	if err != nil || c == nil {
		return false, err
	}
	for i := range c.Fields {
		if c.Fields[i].Name == name {
			return true, nil
		}
	}
	return false, nil
}

func (s *Session) ModulePackages(module string) []sema.FqName {
	if s.external == nil {
		return nil
	}
	return s.external.ModulePackages(module)
}

// DirectSupertypeIds is directSupertypeClassIds, memoized.
func (s *Session) DirectSupertypeIds(id sema.ClassId) ([]sema.ClassId, error) {
	return (&resolver{s: s}).directSupertypeIds(id)
}

var targetClassId = sema.ParseClassId("java/lang/annotation/Target")

// hasTypeUseTarget: @Target containing ElementType.TYPE_USE (java-direct
// computeIsTypeUseAnnotationClass).
func hasTypeUseTarget(as []Annotation) bool {
	for i := range as {
		if as[i].ClassId != targetClassId {
			continue
		}
		return len(as[i].Arguments) > 0 && isTypeUseValue(&as[i].Arguments[0].Value)
	}
	return false
}

func isTypeUseValue(v *AnnotationArgumentValue) bool {
	switch v.Kind {
	case ArgEnumValue:
		if v.EntryName == 0 {
			return false
		}
		// java-direct accepts an entry named TYPE of any enum (meant for Kotlin's
		// AnnotationTarget.TYPE), which also matches Java's ElementType.TYPE (class
		// declarations, e.g. @Deprecated); only the Kotlin enum's TYPE counts here.
		switch v.EntryName.String() {
		case "TYPE_USE":
			return true
		case "TYPE":
			return v.EnumClass != 0 && v.EnumClass.String() == "kotlin/annotation/AnnotationTarget"
		}
	case ArgArray:
		for i := range v.Elements {
			if isTypeUseValue(&v.Elements[i].Value) {
				return true
			}
		}
	}
	return false
}
