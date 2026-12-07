// Package classpath is an ordered classpath with JVM first-wins lookup: the port of
// crates/kestrel_jvm/src/classpath.rs. Construction does no I/O; each root is opened at most once.
// The first query that needs the package index opens every root in parallel and builds a
// package -> [root] map (kotlinc's JvmDependenciesIndex); afterwards a lookup is a map probe
// plus a per-root probe and binary search, without locks.
//
// A root that cannot be opened (missing path, corrupt jar) contributes nothing, like a kotlinc
// classpath warning; the failure is kept and reported by RootErrors.
package classpath

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"unicode/utf8"
	"unsafe"

	"github.com/agatan/kestrel/internal/jvm/jimage"
	"github.com/agatan/kestrel/internal/jvm/zip"
)

// Options configures how roots are read.
type Options struct {
	// Release is the JDK release multi-release jars are read for.
	Release uint32
}

func DefaultOptions() Options { return Options{Release: zip.DefaultRelease} }

// RootKind tells which kind of root a Root is.
type RootKind uint8

const (
	JarRoot RootKind = iota
	DirectoryRoot
	JImageRoot
)

// Root is one opened classpath entry.
type Root struct {
	Kind  RootKind
	Jar   *zip.Archive
	Image *jimage.Image
	dir   string
	index *zip.NameIndex
}

// OpenRoot opens a directory, a jimage or a jar.
func OpenRoot(path string, o Options) (*Root, error) {
	st, err := os.Stat(path)
	if err != nil {
		return nil, err
	}
	if st.IsDir() {
		var b zip.NameIndexBuilder
		if err := walk(path, "", 0, &b); err != nil {
			return nil, err
		}
		return &Root{Kind: DirectoryRoot, dir: path, index: b.Build()}, nil
	}
	isImage, err := jimage.IsJImage(path)
	if err != nil {
		return nil, err
	}
	if isImage {
		im, err := jimage.Open(path)
		if err != nil {
			return nil, err
		}
		return &Root{Kind: JImageRoot, Image: im, index: im.Index()}, nil
	}
	j, err := zip.Open(path, o.Release)
	if err != nil {
		return nil, err
	}
	return &Root{Kind: JarRoot, Jar: j, index: j.Index()}, nil
}

const maxDirDepth = 256

func walk(dir, rel string, depth int, b *zip.NameIndexBuilder) error {
	if depth > maxDirDepth {
		return fmt.Errorf("I/O error on %s: directory nesting too deep (symlink loop?)", dir)
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	for _, e := range entries {
		name := e.Name()
		path := filepath.Join(dir, name)
		if !utf8.ValidString(name) {
			return fmt.Errorf("I/O error on %s: non-UTF-8 file name on classpath", path)
		}
		childRel := name
		if rel != "" {
			childRel = rel + "/" + name
		}
		// Follows symlinks, like the JVM's directory class loader.
		st, err := os.Stat(path)
		if err != nil {
			return err
		}
		if st.IsDir() {
			b.AddDir(childRel)
			if err := walk(path, childRel, depth+1, b); err != nil {
				return err
			}
		} else {
			if err := b.AddFile(childRel, 0, 0); err != nil {
				return fmt.Errorf("I/O error on %s: %w", path, err)
			}
		}
	}
	return nil
}

func (r *Root) Index() *zip.NameIndex { return r.index }

// Close releases the mapping of a jar or jimage root (for a caller that owns the root, not one
// shared through a RootCache); data read from it without a copy becomes invalid.
func (r *Root) Close() error {
	switch r.Kind {
	case JarRoot:
		return r.Jar.Close()
	case JImageRoot:
		return r.Image.Close()
	}
	return nil
}

func (r *Root) readPayload(payload uint32, path string, buf *zip.Buffer) ([]byte, error) {
	switch r.Kind {
	case JarRoot:
		return r.Jar.ReadEntry(payload, path, buf)
	case JImageRoot:
		return r.Image.ReadLocation(payload)
	}
	return os.ReadFile(filepath.Join(r.dir, filepath.FromSlash(path)))
}

// Read is the content of path (deflated jar entries are inflated into buf; see zip.Read). The
// data must not be changed (stored entries are the mapping itself, recent jar entries shared).
func (r *Root) Read(path string, buf *zip.Buffer) (data []byte, ok bool, err error) {
	p, found := r.index.Find(path)
	if !found {
		return nil, false, nil
	}
	if r.Kind != JarRoot {
		data, err = r.readPayload(p, path, buf)
		return data, true, err
	}
	slot := &recentEntries[(uintptr(unsafe.Pointer(r))>>4^uintptr(p)*0x9E3779B1)&(recentSlots-1)]
	if e := slot.Load(); e != nil && e.root == r && e.payload == p {
		return e.data, true, nil
	}
	data, err = r.readPayload(p, path, buf)
	if err != nil {
		return nil, true, err
	}
	if len(data) > recentEntryMaxBytes {
		return data, true, nil // not kept: the caller's buffer (or the mapping) as without the table
	}
	data = slices.Clone(data)
	e := &recentEntry{root: r, payload: p, data: data}
	if recentBytes.Add(int64(len(data))) > recentMaxBytes {
		// Over the total bound (only reachable with many entries near the per-entry bound):
		// not kept.
		recentBytes.Add(-int64(len(data)))
		return data, true, nil
	}
	if old := slot.Swap(e); old != nil {
		recentBytes.Add(-int64(len(old.data)))
	}
	return data, true, nil
}

// recentEntries are the jar entries read last, by root and entry (a class file is read by
// the library provider to tell Kotlin from Java, then by the Java model for its header and its
// members: inflated once). Entries over recentEntryMaxBytes are not kept, and the kept ones
// total at most recentMaxBytes (recentBytes).
var (
	recentEntries [recentSlots]atomic.Pointer[recentEntry]
	recentBytes   atomic.Int64
	// The bounds are variables for the tests.
	recentEntryMaxBytes = 256 << 10
	recentMaxBytes      = int64(32 << 20)
)

const recentSlots = 1024

type recentEntry struct {
	root    *Root
	payload uint32
	data    []byte
}

func (r *Root) HasPackage(pkg string) bool { return r.index.HasPackage(pkg) }

// Files calls f with every file of the root, sorted by (package, name).
func (r *Root) Files(f func(string) bool) {
	r.index.Files(func(n string, _ uint32) bool { return f(n) })
}

// RootKey identifies a root across classpaths sharing a RootCache.
type RootKey uint32

var nextRootKey atomic.Uint32

// RootHandle opens its root on first use.
type RootHandle struct {
	Key     RootKey
	Path    string
	options Options
	once    sync.Once
	root    *Root
	err     error
}

func NewRootHandle(path string, o Options) *RootHandle {
	return &RootHandle{Key: RootKey(nextRootKey.Add(1) - 1), Path: path, options: o}
}

func (h *RootHandle) Get() (*Root, error) {
	h.once.Do(func() { h.root, h.err = OpenRoot(h.Path, h.options) })
	return h.root, h.err
}

// RootCache shares opened roots between classpaths.
type RootCache struct {
	options Options
	mu      sync.Mutex
	roots   map[string]*RootHandle
}

func NewRootCache(o Options) *RootCache {
	return &RootCache{options: o, roots: map[string]*RootHandle{}}
}

func (c *RootCache) Get(path string) *RootHandle {
	c.mu.Lock()
	defer c.mu.Unlock()
	h, ok := c.roots[path]
	if !ok {
		h = NewRootHandle(path, c.options)
		c.roots[path] = h
	}
	return h
}

func (c *RootCache) Classpath(paths []string) *Classpath {
	hs := make([]*RootHandle, len(paths))
	for i, p := range paths {
		hs[i] = c.Get(p)
	}
	return FromShared(hs)
}

// Resource is a file found on the classpath.
type Resource struct {
	Root    int
	RootKey RootKey
	Path    string
	Bytes   []byte
}

// Classpath is an ordered list of roots. It is safe for concurrent use.
type Classpath struct {
	roots               []*RootHandle
	once                sync.Once
	packages            map[string][]int
	indexErr            error
	namedModuleRequires []string
	named               bool
}

func New(paths []string, o Options) *Classpath {
	hs := make([]*RootHandle, len(paths))
	for i, p := range paths {
		hs[i] = NewRootHandle(p, o)
	}
	return FromShared(hs)
}

func FromShared(roots []*RootHandle) *Classpath { return &Classpath{roots: roots} }

// ForNamedModule is the view from a named source module requiring the given modules: a JDK
// image contributes only the packages of its module graph (and their parents).
func (cp *Classpath) ForNamedModule(requires []string) *Classpath {
	return &Classpath{roots: cp.roots, namedModuleRequires: requires, named: true}
}

func (cp *Classpath) Len() int                   { return len(cp.roots) }
func (cp *Classpath) RootPath(id int) string     { return cp.roots[id].Path }
func (cp *Classpath) RootKey(id int) RootKey     { return cp.roots[id].Key }
func (cp *Classpath) Root(id int) (*Root, error) { return cp.roots[id].Get() }

// RootError is a root that could not be opened.
type RootError struct {
	Root int
	Err  error
}

// RootErrors opens every root and lists the failures. The error is that of a JDK image whose
// module descriptors are unreadable, for a named-module view.
func (cp *Classpath) RootErrors() ([]RootError, error) {
	if _, err := cp.packageIndex(); err != nil {
		return nil, err
	}
	var out []RootError
	for id := range cp.roots {
		if _, err := cp.Root(id); err != nil {
			out = append(out, RootError{id, err})
		}
	}
	return out, nil
}

func (cp *Classpath) packageIndex() (map[string][]int, error) {
	cp.once.Do(func() {
		n := len(cp.roots)
		workers := min(runtime.GOMAXPROCS(0), max(n, 1))
		var next atomic.Int64
		var wg sync.WaitGroup
		for range workers {
			wg.Go(func() {
				for {
					id := int(next.Add(1) - 1)
					if id >= n {
						return
					}
					cp.Root(id) // the outcome is cached and surfaced by RootErrors
				}
			})
		}
		wg.Wait()
		m := map[string][]int{}
		for id := range cp.roots {
			root, err := cp.Root(id)
			if err != nil {
				continue
			}
			var visible map[string]bool
			if root.Kind == JImageRoot && cp.named {
				modules, err := root.Image.ModuleGraphOfSourceModule(cp.namedModuleRequires)
				if err != nil {
					cp.indexErr = fmt.Errorf("%s: module descriptors of the JDK image: %w", cp.RootPath(id), err)
					return
				}
				visible = map[string]bool{}
				root.index.Packages(func(pkg string) bool {
					if mod, ok := root.Image.PackageModule(pkg); ok && modules[mod] {
						for p := pkg; !visible[p]; {
							visible[p] = true
							i := strings.LastIndexByte(p, '/')
							if i < 0 {
								break
							}
							p = p[:i]
						}
					}
					return true
				})
			}
			root.index.Packages(func(pkg string) bool {
				if visible == nil || visible[pkg] {
					m[pkg] = append(m[pkg], id)
				}
				return true
			})
		}
		cp.packages = m
	})
	return cp.packages, cp.indexErr
}

func (cp *Classpath) rootsWithPackage(pkg string) []int {
	m, _ := cp.packageIndex()
	return m[pkg]
}

func (cp *Classpath) findInRoots(path string) (int, *Root, uint32, bool) {
	pkg := ""
	if i := strings.LastIndexByte(path, '/'); i >= 0 {
		pkg = path[:i]
	}
	for _, id := range cp.rootsWithPackage(pkg) {
		root, err := cp.Root(id)
		if err != nil {
			continue
		}
		if p, ok := root.index.Find(path); ok {
			return id, root, p, true
		}
	}
	return 0, nil, 0, false
}

// FindResource is the first root's copy of path.
func (cp *Classpath) FindResource(path string, buf *zip.Buffer) (*Resource, error) {
	id, root, p, ok := cp.findInRoots(path)
	if !ok {
		return nil, nil
	}
	b, err := root.readPayload(p, path, buf)
	if err != nil {
		return nil, err
	}
	return &Resource{Root: id, RootKey: cp.RootKey(id), Path: path, Bytes: b}, nil
}

// Locate is the root that has path.
func (cp *Classpath) Locate(path string) (int, bool) {
	id, _, _, ok := cp.findInRoots(path)
	return id, ok
}

func (cp *Classpath) FindClass(internalName string, buf *zip.Buffer) (*Resource, error) {
	return cp.FindResource(internalName+".class", buf)
}

func (cp *Classpath) HasPackage(pkg string) bool {
	m, _ := cp.packageIndex()
	_, ok := m[pkg]
	return ok
}

// PackageModule is the JDK module of pkg when its first root is a JDK image.
func (cp *Classpath) PackageModule(pkg string) (int, *jimage.Image, string, bool) {
	ids := cp.rootsWithPackage(pkg)
	if len(ids) == 0 {
		return 0, nil, "", false
	}
	root, err := cp.Root(ids[0])
	if err != nil || root.Kind != JImageRoot {
		return 0, nil, "", false
	}
	mod, ok := root.Image.PackageModule(pkg)
	return ids[0], root.Image, mod, ok
}

// FileInPackage is a file name of a package and the root it comes from.
type FileInPackage struct {
	Name string
	Root int
}

// FilesInPackage lists the files of pkg, first root winning.
func (cp *Classpath) FilesInPackage(pkg string) []FileInPackage {
	seen := map[string]bool{}
	var out []FileInPackage
	for _, id := range cp.rootsWithPackage(pkg) {
		root, err := cp.Root(id)
		if err != nil {
			continue
		}
		root.index.FilesInPackage(pkg, func(name string, _ uint32) bool {
			if !seen[name] {
				seen[name] = true
				out = append(out, FileInPackage{name, id})
			}
			return true
		})
	}
	return out
}

// ClassesInPackage is the simple class names of pkg.
func (cp *Classpath) ClassesInPackage(pkg string) []string {
	var out []string
	for _, f := range cp.FilesInPackage(pkg) {
		if n, ok := strings.CutSuffix(f.Name, ".class"); ok {
			out = append(out, n)
		}
	}
	return out
}

// ModuleFile is a .kotlin_module of the classpath.
type ModuleFile struct {
	RootKey RootKey
	Path    string
	root    *Root
	payload uint32
}

func (m *ModuleFile) Read(buf *zip.Buffer) ([]byte, error) {
	return m.root.readPayload(m.payload, m.Path, buf)
}

// KotlinModules lists the META-INF/*.kotlin_module files of every root, in classpath order.
func (cp *Classpath) KotlinModules() []ModuleFile {
	var out []ModuleFile
	for _, id := range cp.rootsWithPackage("META-INF") {
		root, err := cp.Root(id)
		if err != nil {
			continue
		}
		root.index.FilesInPackage("META-INF", func(name string, p uint32) bool {
			if strings.HasSuffix(name, ".kotlin_module") {
				out = append(out, ModuleFile{cp.RootKey(id), "META-INF/" + name, root, p})
			}
			return true
		})
	}
	return out
}

// FindKotlinBuiltins is the .kotlin_builtins file of a package (kotlin/collections ->
// kotlin/collections/collections.kotlin_builtins).
func (cp *Classpath) FindKotlinBuiltins(pkg string, buf *zip.Buffer) (*Resource, error) {
	short := pkg
	if i := strings.LastIndexByte(pkg, '/'); i >= 0 {
		short = pkg[i+1:]
	}
	return cp.FindResource(pkg+"/"+short+".kotlin_builtins", buf)
}
