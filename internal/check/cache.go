package check

import (
	"archive/zip"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"hash"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/agatan/kestrel/internal/project"
	"github.com/agatan/kestrel/internal/syntax"
)

// The persistent cache of `kestrel check` (`<project>/build/kestrel/cache/`). A session's
// type-check report is reused only when its inputs are unchanged: the kestrel executable, the JDK
// image, the compilation's settings, the contents of its Kotlin and Java sources and of its
// binary classpath, and the declaration-level text (abiKey; Java sources: their content) of the
// sources of the sessions it depends on, transitively. Every key is of contents, never of file
// metadata nor of where the executable, the JDK or a jar is: a cache restored on another machine
// with the same checkout path, where every file has a new modification time, still hits. File metadata only memoizes contents (files.json): a file
// whose metadata is the one recorded is not read again.

// cacheFormat is bumped when the meaning of cached values changes without a change of the
// executable.
const cacheFormat = "kestrel-go-check-cache-2"

// Key is a 128-bit hash (SHA-256, truncated).
type Key [16]byte

func (k Key) String() string { return hex.EncodeToString(k[:]) }

func (k Key) MarshalText() ([]byte, error) { return []byte(k.String()), nil }

func (k *Key) UnmarshalText(b []byte) error {
	var err error
	*k, err = parseKey(string(b))
	return err
}

func parseKey(s string) (Key, error) {
	var k Key
	b, err := hex.DecodeString(s)
	if err != nil || len(b) != len(k) {
		return k, fmt.Errorf("invalid key %q", s)
	}
	copy(k[:], b)
	return k, nil
}

// hasher writes length-prefixed fields; n is the scratch of the prefixes and buf the scratch of
// strings (a local array, or io.WriteString on a digest that is no io.StringWriter, would allocate
// through the hash.Hash interface on every write).
type hasher struct {
	h   hash.Hash
	n   [8]byte
	buf []byte
}

func newHasher(domain string) *hasher {
	h := &hasher{h: sha256.New()}
	h.str(domain)
	return h
}

func (h *hasher) bytes(b []byte) *hasher {
	h.u64(uint64(len(b)))
	h.h.Write(b)
	return h
}

// str is bytes of s, copied through the reused buf.
func (h *hasher) str(s string) *hasher {
	h.u64(uint64(len(s)))
	h.buf = append(h.buf[:0], s...)
	h.h.Write(h.buf)
	return h
}

func (h *hasher) u64(v uint64) *hasher {
	binary.LittleEndian.PutUint64(h.n[:], v)
	h.h.Write(h.n[:])
	return h
}
func (h *hasher) key(k Key) *hasher { h.h.Write(k[:]); return h }
func (h *hasher) finish() Key {
	var k Key
	copy(k[:], h.h.Sum(nil))
	return k
}

// treeMetadata is the size and modification time of every file below a path by relative path
// (missing: none) and the latest of those times: the memo key of treeContent. Only size and
// modification time, which archive tools and actions/cache restore, so a restored Gradle cache
// is not hashed again.
func treeMetadata(path string) (Key, time.Time, error) {
	h := newHasher("tree metadata")
	var latest time.Time
	err := walkTree(path, h, map[[2]uint64]bool{}, func(p string) error {
		info, err := os.Stat(p)
		if err != nil {
			return err
		}
		h.u64(uint64(info.Size())).u64(uint64(info.ModTime().UnixNano()))
		if info.ModTime().After(latest) {
			latest = info.ModTime()
		}
		return nil
	})
	return h.finish(), latest, err
}

// treeContent is the content key of a jar, class directory or executable: missing, or the
// contents of the files below it by relative path (not of where it is, nor its metadata).
func treeContent(path string) (Key, error) {
	h := newHasher("tree content")
	err := walkTree(path, h, map[[2]uint64]bool{}, func(p string) error {
		k, err := fileContent(p)
		h.key(k)
		return err
	})
	return h.finish(), err
}

// fileContent is the content key of a file; of a jar or zip, of its entries' names and
// uncompressed contents in name order, so a jar repacked with new entry timestamps (Gradle's jar
// task keeps the files' times) has the same key.
func fileContent(path string) (Key, error) {
	if ext := filepath.Ext(path); ext == ".jar" || ext == ".zip" {
		z, err := zip.OpenReader(path)
		if z != nil {
			// Also with an error (zip.ErrInsecurePath): the reader holds the file open.
			k, contentErr := zipContent(&z.Reader)
			if err := errors.Join(err, contentErr, z.Close()); err == nil {
				return k, nil
			}
		}
		// Not a readable archive: its bytes stand for it.
	}
	f, err := os.Open(path)
	if err != nil {
		return Key{}, err
	}
	d := sha256.New()
	_, err = io.Copy(d, f)
	if err := errors.Join(err, f.Close()); err != nil {
		return Key{}, err
	}
	return newHasher("file content").bytes(d.Sum(nil)).finish(), nil
}

func zipContent(z *zip.Reader) (Key, error) {
	entries := slices.Clone(z.File)
	slices.SortStableFunc(entries, func(a, b *zip.File) int { return strings.Compare(a.Name, b.Name) })
	h := newHasher("zip content").u64(uint64(len(entries)))
	d := sha256.New()
	for _, e := range entries {
		r, err := e.Open()
		if err != nil {
			return Key{}, fmt.Errorf("%s: %w", e.Name, err)
		}
		d.Reset()
		_, err = io.Copy(d, r)
		if err := errors.Join(err, r.Close()); err != nil {
			return Key{}, fmt.Errorf("%s: %w", e.Name, err)
		}
		h.str(e.Name).u64(uint64(e.Flags & 0x1)).bytes(d.Sum(nil))
	}
	return h.finish(), nil
}

// walkTree hashes the structure of path into h, calling file for every file in name order;
// directories reached again through a symbolic link loop (by device and inode) are hashed as
// such instead of being walked forever.
func walkTree(path string, h *hasher, visiting map[[2]uint64]bool, file func(string) error) error {
	info, err := os.Stat(path)
	if errors.Is(err, fs.ErrNotExist) {
		h.str("missing")
		return nil
	}
	if err != nil {
		return err
	}
	if !info.Mode().IsRegular() && !info.IsDir() {
		// A FIFO, socket or device: never read (a FIFO blocks), only its kind is hashed.
		h.str("other").u64(uint64(info.Mode().Type()))
		return nil
	}
	if !info.IsDir() {
		h.str("file")
		return file(path)
	}
	h.str("dir")
	if id, ok := fileIdentity(info); ok {
		if visiting[id] {
			h.str("cycle")
			return nil
		}
		visiting[id] = true
		defer delete(visiting, id)
	}
	entries, err := os.ReadDir(path)
	if err != nil {
		return err
	}
	h.u64(uint64(len(entries)))
	for _, e := range entries { // sorted by name
		h.str(e.Name())
		if err := walkTree(filepath.Join(path, e.Name()), h, visiting, file); err != nil {
			return err
		}
	}
	return nil
}

// binaries are the content keys of the executable, the JDK image and the binary classpath.
type binaries struct {
	keys map[string]Key
	// known are the paths' metadata (zero: not settled when they were hashed) and content keys.
	known map[string]knownFile
	// hashed counts the paths hashed in this run.
	hashed int
}

// binaryKeys hashes the paths in parallel, reusing the known content key of a path while its
// metadata is unchanged.
func binaryKeys(paths []string, known map[string]knownFile) (*binaries, error) {
	now := time.Now()
	type result struct {
		meta, content   Key
		settled, hashed bool
		err             error
	}
	results := make([]result, len(paths))
	parallelFor(len(paths), func(i int) {
		r := &results[i]
		// Metadata before contents: a write in between changes the metadata seen next time.
		meta, changed, err := treeMetadata(paths[i])
		if err != nil {
			r.err = err
			return
		}
		r.meta = meta
		if k, ok := known[paths[i]]; ok && k.stat == meta {
			r.content, r.settled = k.content, true
			return
		}
		r.content, r.err = treeContent(paths[i])
		r.hashed = true
		r.settled = changed.Before(now.Add(-settle))
	})
	b := &binaries{keys: make(map[string]Key, len(paths)), known: make(map[string]knownFile, len(paths))}
	for i, r := range results {
		if r.err != nil {
			return nil, fmt.Errorf("%s: %w", paths[i], r.err)
		}
		b.keys[paths[i]] = r.content
		if !r.settled {
			r.meta = Key{}
		}
		b.known[paths[i]] = knownFile{r.meta, r.content}
		if r.hashed {
			b.hashed++
		}
	}
	return b, nil
}

// environmentKey covers the inputs outside the project's files: the kestrel executable and the JDK
// image ("": none).
func environmentKey(exe, jdk string, b *binaries) Key {
	h := newHasher(cacheFormat).key(b.keys[exe])
	if jdk == "" {
		h.str("no jdk")
	} else {
		h.str("jdk").key(b.keys[jdk])
	}
	return h.finish()
}

// knownFile is a file's content key, reused while its metadata stays the same. The zero stat
// (metadata that had not settled when the file was read) matches no metadata: the content key
// then only tells --explain-cache what the file was.
type knownFile struct{ stat, content Key }

// contents are the content and declaration-level keys of the source files.
type contents struct {
	keys map[string]Key
	abi  map[string]Key
	// known are the files' metadata (zero: not settled when they were read) and content keys.
	known map[string]knownFile
	// read counts the files read in this run.
	read int
	// trees are the syntax trees of the .kt files read in this run (the analysis takes them).
	trees map[string]*syntax.Tree
}

// settle: a file is read again unless its metadata is older than this when it was read; within
// a file system's timestamp granularity a later write could keep the size and times.
const settle = 2 * time.Second

// contentKeys hashes the files (reusing the known content key of a file, and the abi key of its
// content, while its metadata is unchanged).
func contentKeys(paths []string, known map[string]knownFile, abis map[Key]Key) (*contents, error) {
	now := time.Now()
	type result struct {
		content, abi  Key
		stat          Key
		settled, read bool
		tree          *syntax.Tree
		err           error
	}
	results := make([]result, len(paths))
	parallelFor(len(paths), func(i int) {
		p := paths[i]
		r := &results[i]
		// Metadata before contents: a write in between changes the metadata seen next time.
		stat, changed, err := fileMetadata(p)
		if err != nil {
			r.err = err
			return
		}
		r.stat = stat
		if k, ok := known[p]; ok && k.stat == stat {
			if a, ok := abis[k.content]; ok {
				r.content, r.abi, r.settled = k.content, a, true
				return
			}
		}
		text, err := os.ReadFile(p)
		if err != nil {
			r.err = err
			return
		}
		r.read = true
		r.settled = changed.Before(now.Add(-settle))
		r.content = newHasher("content").bytes(text).finish()
		switch {
		case strings.HasSuffix(p, ".kt"):
			tree, err := parse(p, text)
			if err != nil {
				r.err = err
				return
			}
			r.tree, r.abi = tree, abiKey(tree)
		default:
			r.abi = r.content
		}
	})
	c := &contents{keys: map[string]Key{}, abi: map[string]Key{}, known: map[string]knownFile{}, trees: map[string]*syntax.Tree{}}
	for i, r := range results {
		if r.err != nil {
			return nil, fmt.Errorf("%s: %w", paths[i], r.err)
		}
		p := paths[i]
		c.keys[p], c.abi[p] = r.content, r.abi
		if !r.settled {
			r.stat = Key{}
		}
		c.known[p] = knownFile{r.stat, r.content}
		if r.read {
			c.read++
		}
		if r.tree != nil {
			c.trees[p] = r.tree
		}
	}
	return c, nil
}

// sessionInputs are the inputs of a session's type check, each a key, so a cache miss can be
// explained by the inputs that changed.
type sessionInputs struct {
	// Environment: the kestrel executable and the JDK image.
	Environment Key `json:"environment"`
	// Settings: the compilation, its language settings and plugins, and the names of its source
	// dependencies and friends.
	Settings Key `json:"settings"`
	// Classpath: the contents of the binary classpath, in order.
	Classpath Key `json:"classpath"`
	// Sources: the paths and contents of its sources.
	Sources Key `json:"sources"`
	// Exports: the paths and declaration-level keys of its sources (what dependents see).
	Exports Key `json:"exports"`
	// Upstream: the settings, classpath and exports of the sessions it depends on, transitively.
	Upstream Key `json:"upstream"`
}

// key is the session's fingerprint (Exports is derived from Sources).
func (in *sessionInputs) key() Key {
	return newHasher("session").key(in.Environment).key(in.Settings).key(in.Classpath).key(in.Sources).key(in.Upstream).finish()
}

// sessionKeys are the inputs of the sessions (by index).
func sessionKeys(p *project.Project, environment Key, c *contents, b *binaries) ([]sessionInputs, error) {
	n := len(p.Sessions)
	inputs := make([]sessionInputs, n)
	errs := make([]error, n)
	parallelFor(n, func(i int) {
		s := p.Sessions[i]
		in := &inputs[i]
		in.Environment = environment
		h := newHasher("session settings").str(s.Name)
		for _, v := range []any{s.Compilation, s.Settings, s.Plugins} {
			j, err := json.Marshal(v)
			if err != nil {
				errs[i] = err
				return
			}
			h.bytes(j)
		}
		h.str("dependencies")
		for _, d := range s.SourceDependencies {
			h.str(p.Sessions[d].Name)
		}
		h.str("friends")
		for _, d := range s.Friends {
			h.str(p.Sessions[d].Name)
		}
		in.Settings = h.finish()
		cp := newHasher("classpath").u64(uint64(len(s.BinaryClasspath)))
		for _, e := range s.BinaryClasspath {
			cp.key(b.keys[e])
		}
		in.Classpath = cp.finish()
		o := newHasher("sources")
		v := newHasher("exports")
		for _, f := range append(slices.Clone(s.KotlinSources), s.JavaSources...) {
			o.str(f).key(c.keys[f])
			v.str(f).key(c.abi[f])
		}
		in.Sources, in.Exports = o.finish(), v.finish()
	})
	if err := errors.Join(errs...); err != nil {
		return nil, err
	}
	// A dependency's settings and classpath change the declarations it exports (language
	// settings, plugins) and the types they refer to.
	parallelFor(n, func(i int) {
		h := newHasher("upstream")
		for _, j := range upstreamOf(p, i) {
			in := &inputs[j]
			h.str(p.Sessions[j].Name).key(in.Settings).key(in.Classpath).key(in.Exports)
		}
		inputs[i].Upstream = h.finish()
	})
	return inputs, nil
}

// upstreamOf are the sessions session i depends on (source dependencies and friends),
// transitively, in index order.
func upstreamOf(p *project.Project, i int) []int {
	seen := make([]bool, len(p.Sessions))
	stack := []int{i}
	for len(stack) > 0 {
		j := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if seen[j] {
			continue
		}
		seen[j] = true
		stack = append(stack, p.Sessions[j].SourceDependencies...)
		stack = append(stack, p.Sessions[j].Friends...)
	}
	var out []int
	for j, ok := range seen {
		if ok && j != i {
			out = append(out, j)
		}
	}
	return out
}

// store is the cache directory's contents.
type store struct {
	dir string
	// sessions by name: fingerprint and report.
	sessions map[string]cachedSession
	files    map[string]knownFile
	// binaries are the memoized content keys of jars, class directories, the executable and the
	// JDK image.
	binaries map[string]knownFile
	// abi keys by content key.
	abi map[Key]Key
	// lint results by lint key.
	lint map[Key]*fileLint
}

type lintCacheFile struct {
	Format string          `json:"format"`
	Files  []lintFileEntry `json:"files"`
}

type lintFileEntry struct {
	Key  string    `json:"key"`
	Lint *fileLint `json:"lint"`
}

type cachedSession struct {
	inputs sessionInputs
	report *SessionReport
}

type typesFile struct {
	Format   string         `json:"format"`
	Sessions []typesSession `json:"sessions"`
}

type typesSession struct {
	Name   string         `json:"name"`
	Inputs sessionInputs  `json:"inputs"`
	Report *SessionReport `json:"report"`
}

// UnmarshalJSON reads an entry of types.json: every field this format writes must be present, so
// that `{}` or a truncated object is never taken for a clean report.
func (e *typesSession) UnmarshalJSON(b []byte) error {
	if err := requireKeys(b, "session", "name", "inputs", "report"); err != nil {
		return err
	}
	type plain typesSession
	var raw struct {
		Inputs json.RawMessage `json:"inputs"`
		Report json.RawMessage `json:"report"`
	}
	if err := json.Unmarshal(b, &raw); err != nil {
		return err
	}
	if err := requireKeys(raw.Inputs, "session inputs", "environment", "settings", "classpath", "sources", "exports", "upstream"); err != nil {
		return err
	}
	if string(raw.Report) != "null" {
		if err := requireKeys(raw.Report, "session report", "diagnostics", "skipped", "failures", "incomplete"); err != nil {
			return err
		}
	}
	return json.Unmarshal(b, (*plain)(e))
}

// UnmarshalJSON reads an entry of lint.json: its key and a result with its issues must be present.
func (e *lintFileEntry) UnmarshalJSON(b []byte) error {
	if err := requireKeys(b, "lint entry", "key", "lint"); err != nil {
		return err
	}
	var raw struct {
		Lint json.RawMessage `json:"lint"`
	}
	if err := json.Unmarshal(b, &raw); err != nil {
		return err
	}
	if string(raw.Lint) != "null" {
		if err := requireKeys(raw.Lint, "lint result", "issues"); err != nil {
			return err
		}
	}
	type plain lintFileEntry
	return json.Unmarshal(b, (*plain)(e))
}

// requireKeys fails unless b is a JSON object with every key.
func requireKeys(b []byte, what string, keys ...string) error {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(b, &fields); err != nil {
		return fmt.Errorf("%s: %w", what, err)
	}
	if fields == nil {
		return fmt.Errorf("%s is not an object", what)
	}
	for _, k := range keys {
		if _, ok := fields[k]; !ok {
			return fmt.Errorf("%s has no %q", what, k)
		}
	}
	return nil
}

type filesFile struct {
	Format string      `json:"format"`
	Files  [][3]string `json:"files"`
	// Binaries are (path, metadata key, content key) of jars, class directories, the executable
	// and the JDK image.
	Binaries [][3]string `json:"binaries"`
	// Abi are (content key, abi key) of the current contents.
	Abi [][2]string `json:"abi"`
}

// loadStore loads the cache of a project directory. A cache file of another format is a miss;
// one that cannot be read, or whose contents are not what this format writes (missing fields,
// malformed keys, entries without a result), is reported and treated as empty: its results are
// recomputed, never reused in part.
func loadStore(projectDir string, warn func(string)) *store {
	s := &store{dir: filepath.Join(projectDir, "build", "kestrel", "cache"), sessions: map[string]cachedSession{}, files: map[string]knownFile{}, binaries: map[string]knownFile{}, abi: map[Key]Key{}, lint: map[Key]*fileLint{}}
	var types typesFile
	if ok, err := readCache(filepath.Join(s.dir, "types.json"), &types); err != nil {
		warn("ignoring the type-check cache: " + err.Error())
	} else if ok {
		if sessions, err := types.parse(); err != nil {
			warn("ignoring the type-check cache: types.json: " + err.Error())
		} else {
			s.sessions = sessions
		}
	}
	var lf lintCacheFile
	if ok, err := readCache(filepath.Join(s.dir, "lint.json"), &lf); err != nil {
		warn("ignoring the lint cache: " + err.Error())
	} else if ok {
		if results, err := lf.parse(); err != nil {
			warn("ignoring the lint cache: lint.json: " + err.Error())
		} else {
			s.lint = results
		}
	}
	var files filesFile
	if ok, err := readCache(filepath.Join(s.dir, "files.json"), &files); err != nil {
		warn("ignoring the file hash cache: " + err.Error())
	} else if ok {
		if err := files.parse(s); err != nil {
			warn("ignoring the file hash cache: files.json: " + err.Error())
			s.files, s.binaries, s.abi = map[string]knownFile{}, map[string]knownFile{}, map[Key]Key{}
		}
	}
	return s
}

// parse is the sessions of types.json by name; an entry without a name, an input key or a
// report is an error.
func (f *typesFile) parse() (map[string]cachedSession, error) {
	out := make(map[string]cachedSession, len(f.Sessions))
	for i, e := range f.Sessions {
		in := e.Inputs
		switch {
		case e.Name == "":
			return nil, fmt.Errorf("session %d has no name", i)
		case e.Report == nil:
			return nil, fmt.Errorf("session %s has no report", e.Name)
		case slices.Contains([]Key{in.Environment, in.Settings, in.Classpath, in.Sources, in.Exports, in.Upstream}, Key{}):
			return nil, fmt.Errorf("session %s lacks an input key", e.Name)
		}
		if _, dup := out[e.Name]; dup {
			return nil, fmt.Errorf("session %s is listed twice", e.Name)
		}
		for _, d := range e.Report.Diagnostics {
			if d.Path == "" || d.Range[0] > d.Range[1] {
				return nil, fmt.Errorf("session %s has a malformed diagnostic", e.Name)
			}
		}
		out[e.Name] = cachedSession{e.Inputs, e.Report}
	}
	return out, nil
}

// parse is the lint results of lint.json by key; an entry without a valid key or a result, or
// an issue or fact without its rule and file, is an error.
func (f *lintCacheFile) parse() (map[Key]*fileLint, error) {
	out := make(map[Key]*fileLint, len(f.Files))
	for _, e := range f.Files {
		k, err := parseKey(e.Key)
		if err != nil {
			return nil, err
		}
		if e.Lint == nil {
			return nil, fmt.Errorf("entry %s has no result", e.Key)
		}
		for _, i := range e.Lint.Issues {
			if i.Rule == "" || i.Path == "" {
				return nil, fmt.Errorf("entry %s has an issue without its rule or file", e.Key)
			}
			for _, ed := range i.Edits {
				if ed.Start > ed.End {
					return nil, fmt.Errorf("entry %s has a malformed edit", e.Key)
				}
			}
		}
		for _, fact := range e.Lint.Facts {
			if fact.Rule == "" || fact.Path == "" || fact.Start > fact.End {
				return nil, fmt.Errorf("entry %s has a malformed fact", e.Key)
			}
		}
		out[k] = e.Lint
	}
	return out, nil
}

// parse fills the file memo of s from files.json; a row with an empty path or a malformed key is
// an error.
func (f *filesFile) parse(s *store) error {
	for _, table := range []struct {
		rows [][3]string
		into map[string]knownFile
	}{{f.Files, s.files}, {f.Binaries, s.binaries}} {
		for _, row := range table.rows {
			st, err1 := parseKey(row[1])
			c, err2 := parseKey(row[2])
			if err := errors.Join(err1, err2); err != nil {
				return err
			}
			if row[0] == "" || c == (Key{}) {
				return fmt.Errorf("a row has no path or content key")
			}
			table.into[row[0]] = knownFile{st, c}
		}
	}
	for _, a := range f.Abi {
		c, err1 := parseKey(a[0])
		k, err2 := parseKey(a[1])
		if err := errors.Join(err1, err2); err != nil {
			return err
		}
		s.abi[c] = k
	}
	return nil
}

// readCache reads a cache file of this format into v; ok is false for a missing file or one of
// another format (a miss, not an error). The fields are decoded only for this format.
func readCache(path string, v any) (ok bool, err error) {
	b, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	var head struct {
		Format string `json:"format"`
	}
	if err := json.Unmarshal(b, &head); err != nil {
		return false, fmt.Errorf("%s: %w", path, err)
	}
	if head.Format != cacheFormat {
		return false, nil
	}
	if err := json.Unmarshal(b, v); err != nil {
		return false, fmt.Errorf("%s: %w", path, err)
	}
	return true, nil
}

// writeJSON writes atomically (temporary file + rename): an interrupted run leaves the previous
// cache file or the new one.
func writeJSON(path string, v any) error {
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	b, err := json.Marshal(v)
	if err != nil {
		return err
	}
	// A fresh file of a unique name (O_EXCL): an existing file or symbolic link of a predictable
	// name is never written through.
	f, err := os.CreateTemp(filepath.Dir(path), filepath.Base(path)+".tmp*")
	if err != nil {
		return err
	}
	tmp := f.Name()
	if _, err := f.Write(b); err != nil {
		return errors.Join(err, f.Close(), os.Remove(tmp))
	}
	if err := f.Close(); err != nil {
		return errors.Join(err, os.Remove(tmp))
	}
	if err := os.Rename(tmp, path); err != nil {
		return errors.Join(err, os.Remove(tmp))
	}
	return nil
}

// saveFiles writes the file memo. typesCurrent: types.json describes this run's contents. When
// it does not (the type check failed, files changed during the run, or types.json was not
// written), the memo is pinned to the contents types.json was computed from, so
// --explain-cache attributes the next run's misses to the right files.
func (s *store) saveFiles(c *contents, b *binaries, typesCurrent bool) error {
	files, bins := c.known, b.known
	if !typesCurrent {
		files, bins = pinned(files, s.files), pinned(bins, s.binaries)
	}
	f := filesFile{Format: cacheFormat, Files: knownRows(files), Binaries: knownRows(bins)}
	seen := map[Key]bool{}
	for p, content := range c.keys {
		if !seen[content] {
			seen[content] = true
			f.Abi = append(f.Abi, [2]string{content.String(), c.abi[p].String()})
		}
	}
	slices.SortFunc(f.Abi, func(a, b [2]string) int { return strings.Compare(a[0], b[0]) })
	return writeJSON(filepath.Join(s.dir, "files.json"), f)
}

// pinned is known with the previous content of every path: a path whose content changed keeps
// its previous row, a path without one is left out. Its metadata then no longer matches, so the
// next run hashes it again.
func pinned(known, previous map[string]knownFile) map[string]knownFile {
	out := make(map[string]knownFile, len(known))
	for p, k := range known {
		if old, ok := previous[p]; ok {
			if old.content != k.content {
				k = old
			}
			out[p] = k
		}
	}
	return out
}

// knownRows are the rows of a files.json table, sorted by path.
func knownRows(known map[string]knownFile) [][3]string {
	rows := make([][3]string, 0, len(known))
	for p, k := range known {
		rows = append(rows, [3]string{p, k.stat.String(), k.content.String()})
	}
	slices.SortFunc(rows, func(a, b [3]string) int { return strings.Compare(a[0], b[0]) })
	return rows
}

func (s *store) saveTypes(entries []typesSession) error {
	return writeJSON(filepath.Join(s.dir, "types.json"), typesFile{Format: cacheFormat, Sessions: entries})
}

// saveLint replaces the lint cache with entries.
func (s *store) saveLint(entries map[Key]*fileLint) error {
	f := lintCacheFile{Format: cacheFormat, Files: make([]lintFileEntry, 0, len(entries))}
	for k, l := range entries {
		f.Files = append(f.Files, lintFileEntry{k.String(), l})
	}
	slices.SortFunc(f.Files, func(a, b lintFileEntry) int { return strings.Compare(a.Key, b.Key) })
	return writeJSON(filepath.Join(s.dir, "lint.json"), f)
}
