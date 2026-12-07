package check

import (
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"hash"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/agatan/kestrel/internal/project"
	"github.com/agatan/kestrel/internal/syntax"
)

// The persistent cache of `kestrel check` (`<project>/build/kestrel/go-cache/`; the name kept the
// caches of the former Rust kestrel, build/kestrel/cache, apart). A session's type-check report is reused only when
// its fingerprint is unchanged: the fingerprint covers the kestrel executable, the JDK image, the
// compilation's settings, the contents of its Kotlin and Java sources, the metadata of its
// binary classpath, and the declaration-level text (abiKey; Java sources: their content) of
// the sources of the sessions it depends on, transitively. File metadata (device, inode, size,
// modification and change times) stands for the contents of jars, class directories and the
// executable, as in Gradle's up-to-date checks.

// cacheFormat is bumped when the meaning of cached values changes without a change of the
// executable.
const cacheFormat = "kestrel-go-check-cache-1"

// Key is a 128-bit hash (SHA-256, truncated).
type Key [16]byte

func (k Key) String() string { return hex.EncodeToString(k[:]) }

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

// statKey is a path's metadata: missing, or size and modification time (directories: of every
// entry below them).
func statKey(path string) (Key, error) {
	h := newHasher("stat")
	err := statInto(path, h, map[[2]uint64]bool{})
	return h.finish(), err
}

// statInto hashes the metadata of path; directories reached again through a symbolic link loop
// (by device and inode) are hashed as such instead of being walked forever.
func statInto(path string, h *hasher, visiting map[[2]uint64]bool) error {
	info, err := os.Stat(path)
	if errors.Is(err, fs.ErrNotExist) {
		h.str("missing")
		return nil
	}
	if err != nil {
		return err
	}
	if !info.IsDir() {
		h.str("file").u64(uint64(info.Size())).u64(uint64(info.ModTime().UnixNano()))
		return nil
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
	for _, e := range entries { // sorted by name
		p := filepath.Join(path, e.Name())
		h.str(p)
		if err := statInto(p, h, visiting); err != nil {
			return err
		}
	}
	return nil
}

// environmentKey covers the inputs outside the project's files: the kestrel executable and the JDK
// image.
func environmentKey(jdk string) (Key, error) {
	exe, err := os.Executable()
	if err != nil {
		return Key{}, fmt.Errorf("the kestrel executable: %w", err)
	}
	h := newHasher(cacheFormat)
	k, err := statKey(exe)
	if err != nil {
		return Key{}, err
	}
	h.str(exe).key(k)
	if jdk == "" {
		h.str("no jdk")
	} else {
		k, err := statKey(jdk)
		if err != nil {
			return Key{}, err
		}
		h.str("jdk").str(jdk).key(k)
	}
	return h.finish(), nil
}

// knownFile is a file whose content key is reused while its metadata stays the same.
type knownFile struct{ stat, content Key }

// contents are the content and declaration-level keys of the source files.
type contents struct {
	keys map[string]Key
	abi  map[string]Key
	// known are the files whose metadata had settled when they were read.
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
		if r.settled {
			c.known[p] = knownFile{r.stat, r.content}
		}
		if r.read {
			c.read++
		}
		if r.tree != nil {
			c.trees[p] = r.tree
		}
	}
	return c, nil
}

// sessionKeys are the fingerprints of the sessions (by index).
func sessionKeys(p *project.Project, environment Key, c *contents) ([]Key, error) {
	var classpath []string
	for _, s := range p.Sessions {
		classpath = append(classpath, s.BinaryClasspath...)
	}
	slices.Sort(classpath)
	classpath = slices.Compact(classpath)
	stats := make([]Key, len(classpath))
	errs := make([]error, len(classpath))
	parallelFor(len(classpath), func(i int) { stats[i], errs[i] = statKey(classpath[i]) })
	statOf := map[string]Key{}
	for i, p := range classpath {
		if errs[i] != nil {
			return nil, errs[i]
		}
		statOf[p] = stats[i]
	}
	n := len(p.Sessions)
	// own: everything of a session; config: its compilation, settings, plugins, dependencies
	// and classpath, which dependents also see (a dependency's language settings or plugins
	// change the declarations it exports, its classpath the types they refer to); visible: the
	// declaration-level keys of its sources.
	own := make([]Key, n)
	config := make([]Key, n)
	visible := make([]Key, n)
	errs = make([]error, n)
	parallelFor(n, func(i int) {
		s := p.Sessions[i]
		h := newHasher("session config")
		h.key(environment).str(s.Name)
		for _, v := range []any{s.Compilation, s.Settings, s.Plugins} {
			b, err := json.Marshal(v)
			if err != nil {
				errs[i] = err
				return
			}
			h.bytes(b)
		}
		h.str("dependencies")
		for _, d := range s.SourceDependencies {
			h.str(p.Sessions[d].Name)
		}
		h.str("friends")
		for _, d := range s.Friends {
			h.str(p.Sessions[d].Name)
		}
		h.str("classpath")
		for _, cp := range s.BinaryClasspath {
			h.str(cp).key(statOf[cp])
		}
		config[i] = h.finish()
		o := newHasher("session").key(config[i])
		v := newHasher("visible")
		for _, f := range append(slices.Clone(s.KotlinSources), s.JavaSources...) {
			o.str(f).key(c.keys[f])
			v.str(f).key(c.abi[f])
		}
		own[i], visible[i] = o.finish(), v.finish()
	})
	for _, err := range errs {
		if err != nil {
			return nil, err
		}
	}
	keys := make([]Key, n)
	parallelFor(n, func(i int) {
		seen := make([]bool, n)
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
		h := newHasher("closure").key(own[i])
		for j := range n {
			if seen[j] && j != i {
				h.str(p.Sessions[j].Name).key(config[j]).key(visible[j])
			}
		}
		keys[i] = h.finish()
	})
	return keys, nil
}

// store is the cache directory's contents.
type store struct {
	dir string
	// sessions by name: fingerprint and report.
	sessions map[string]cachedSession
	files    map[string]knownFile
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
	key    Key
	report *SessionReport
}

type typesFile struct {
	Format   string         `json:"format"`
	Sessions []typesSession `json:"sessions"`
}

type typesSession struct {
	Name   string         `json:"name"`
	Key    string         `json:"key"`
	Report *SessionReport `json:"report"`
}

type filesFile struct {
	Format string      `json:"format"`
	Files  [][3]string `json:"files"`
	// Abi are (content key, abi key) of the current contents.
	Abi [][2]string `json:"abi"`
}

// loadStore loads the cache of a project directory. An unreadable cache file is reported and
// treated as empty (the results are recomputed).
func loadStore(projectDir string, warn func(string)) *store {
	s := &store{dir: filepath.Join(projectDir, "build", "kestrel", "go-cache"), sessions: map[string]cachedSession{}, files: map[string]knownFile{}, abi: map[Key]Key{}, lint: map[Key]*fileLint{}}
	var types typesFile
	if ok, err := readJSON(filepath.Join(s.dir, "types.json"), &types); err != nil {
		warn("ignoring the type-check cache: " + err.Error())
	} else if ok && types.Format == cacheFormat {
		for _, e := range types.Sessions {
			k, err := parseKey(e.Key)
			if err != nil {
				warn("ignoring the type-check cache: " + err.Error())
				s.sessions = map[string]cachedSession{}
				break
			}
			if e.Report == nil {
				// A damaged entry (`"report": null`): not a result, the session is analyzed again.
				continue
			}
			s.sessions[e.Name] = cachedSession{k, e.Report}
		}
	}
	var lf lintCacheFile
	if ok, err := readJSON(filepath.Join(s.dir, "lint.json"), &lf); err != nil {
		warn("ignoring the lint cache: " + err.Error())
	} else if ok && lf.Format == cacheFormat {
		for _, e := range lf.Files {
			k, err := parseKey(e.Key)
			if err != nil {
				warn("ignoring the lint cache: " + err.Error())
				s.lint = map[Key]*fileLint{}
				break
			}
			if e.Lint == nil {
				// A damaged entry: the file is linted again.
				continue
			}
			s.lint[k] = e.Lint
		}
	}
	var files filesFile
	if ok, err := readJSON(filepath.Join(s.dir, "files.json"), &files); err != nil {
		warn("ignoring the file hash cache: " + err.Error())
	} else if ok && files.Format == cacheFormat {
		err := func() error {
			for _, f := range files.Files {
				st, err1 := parseKey(f[1])
				c, err2 := parseKey(f[2])
				if err := errors.Join(err1, err2); err != nil {
					return err
				}
				s.files[f[0]] = knownFile{st, c}
			}
			for _, a := range files.Abi {
				c, err1 := parseKey(a[0])
				k, err2 := parseKey(a[1])
				if err := errors.Join(err1, err2); err != nil {
					return err
				}
				s.abi[c] = k
			}
			return nil
		}()
		if err != nil {
			warn("ignoring the file hash cache: " + err.Error())
			s.files, s.abi = map[string]knownFile{}, map[Key]Key{}
		}
	}
	return s
}

func readJSON(path string, v any) (bool, error) {
	b, err := os.ReadFile(path)
	if errors.Is(err, fs.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, err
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

func (s *store) saveFiles(c *contents) error {
	f := filesFile{Format: cacheFormat}
	for p, k := range c.known {
		f.Files = append(f.Files, [3]string{p, k.stat.String(), k.content.String()})
	}
	slices.SortFunc(f.Files, func(a, b [3]string) int { return strings.Compare(a[0], b[0]) })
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
