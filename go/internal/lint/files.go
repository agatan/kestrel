package lint

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strings"
	"sync"
)

// CollectFiles is collect_files of the Rust CLI (the `ignore` crate's WalkBuilder): the
// .kt/.kts files of paths (files are taken as they are), skipping hidden entries, `build`
// and `.gradle` directories, and what .gitignore (inside a git repository, including the
// parents' and .git/info/exclude), .ignore and the global git ignore file
// ($XDG_CONFIG_HOME/git/ignore) exclude. Walk errors are warnings, like the Rust CLI's.
// Paths are the argument joined with the relative path, sorted.
func CollectFiles(paths []string, warn func(string)) []string {
	var out []string
	var warnMu sync.Mutex
	locked := func(s string) {
		warnMu.Lock()
		defer warnMu.Unlock()
		warn(s)
	}
	global := globalIgnore()
	for _, p := range paths {
		if info, err := os.Stat(p); err == nil && info.Mode().IsRegular() {
			out = append(out, p)
			continue
		}
		w := &walker{warn: locked, global: global, sem: make(chan struct{}, 2*runtime.GOMAXPROCS(0))}
		w.init(p)
		w.wg.Add(1)
		w.walk(p, w.rootStack)
		w.wg.Wait()
		out = append(out, w.files...)
	}
	slices.SortFunc(out, comparePaths)
	return out
}

// comparePaths orders like Rust's PathBuf: component-wise (components as pathComponents splits
// them, compared without allocating).
func comparePaths(a, b string) int {
	ia, ib := 0, 0
	for first := true; ; first = false {
		ca, oka := nextPathComponent(a, &ia, first)
		cb, okb := nextPathComponent(b, &ib, first)
		switch {
		case !oka && !okb:
			return 0
		case !oka:
			return -1
		case !okb:
			return 1
		}
		if c := strings.Compare(ca, cb); c != 0 {
			return c
		}
	}
}

// nextPathComponent returns the component of p at *i and advances *i: "/"-separated, empty and
// "." components skipped except the first.
func nextPathComponent(p string, i *int, first bool) (string, bool) {
	for *i <= len(p) {
		rest := p[*i:]
		c := rest
		if j := strings.IndexByte(rest, '/'); j >= 0 {
			c = rest[:j]
			*i += j + 1
		} else {
			*i = len(p) + 1
		}
		if first || (c != "" && c != ".") {
			return c, true
		}
	}
	return "", false
}

// ignoreFile is the patterns of one ignore file, relative to dir.
type ignoreFile struct {
	dir      string // absolute directory the patterns are relative to
	patterns []ignorePattern
}

type ignorePattern struct {
	re      *regexp.Regexp
	negate  bool
	dirOnly bool
}

// match is the verdict of the last matching pattern (0: none, 1: ignore, -1: whitelist).
func (f *ignoreFile) match(abs string, isDir bool) int {
	rel, err := filepath.Rel(f.dir, abs)
	if err != nil || rel == "." || strings.HasPrefix(rel, "..") {
		return 0
	}
	for i := len(f.patterns) - 1; i >= 0; i-- {
		p := f.patterns[i]
		if p.dirOnly && !isDir {
			continue
		}
		if p.re.MatchString(rel) {
			if p.negate {
				return -1
			}
			return 1
		}
	}
	return 0
}

// level is the ignore files of one directory, highest precedence first (.ignore, .gitignore).
type level []*ignoreFile

type walker struct {
	warn   func(string)
	global *ignoreFile
	// exclude is .git/info/exclude of the enclosing repository.
	exclude   *ignoreFile
	inGit     bool
	rootStack []level
	// Directories are read in parallel (like the ignore crate's parallel walker).
	wg    sync.WaitGroup
	sem   chan struct{}
	mu    sync.Mutex
	files []string
}

// init finds the git repository of root and the ignore files of root's parents.
func (w *walker) init(root string) {
	abs, err := filepath.Abs(root)
	if err != nil {
		w.warn(err.Error())
		return
	}
	var dirs []string
	for d := filepath.Dir(abs); ; d = filepath.Dir(d) {
		dirs = append(dirs, d)
		if _, err := os.Stat(filepath.Join(d, ".git")); err == nil {
			w.inGit = true
			w.exclude = w.load(d, filepath.Join(d, ".git/info/exclude"))
			break
		}
		if filepath.Dir(d) == d {
			dirs = nil // not in a repository: parents' .gitignore files do not apply
			break
		}
	}
	if _, err := os.Stat(filepath.Join(abs, ".git")); err == nil {
		w.inGit = true
		w.exclude = w.load(abs, filepath.Join(abs, ".git/info/exclude"))
		dirs = nil
	}
	for i := len(dirs) - 1; i >= 0; i-- {
		w.rootStack = append(w.rootStack, w.levelOf(dirs[i]))
	}
}

func (w *walker) levelOf(dir string) level {
	var l level
	if f := w.load(dir, filepath.Join(dir, ".ignore")); f != nil {
		l = append(l, f)
	}
	if w.inGit {
		if f := w.load(dir, filepath.Join(dir, ".gitignore")); f != nil {
			l = append(l, f)
		}
	}
	return l
}

func (w *walker) load(dir, path string) *ignoreFile {
	data, err := os.ReadFile(path)
	if err != nil {
		if !errors.Is(err, fs.ErrNotExist) {
			w.warn(err.Error())
		}
		return nil
	}
	f := &ignoreFile{dir: dir}
	for _, line := range strings.Split(string(data), "\n") {
		p, ok, err := parseIgnoreLine(strings.TrimSuffix(line, "\r"))
		if err != nil {
			w.warn(fmt.Sprintf("%s: %v", path, err))
			continue
		}
		if ok {
			f.patterns = append(f.patterns, p)
		}
	}
	return f
}

func (w *walker) ignored(abs string, isDir bool, stack []level) bool {
	for i := len(stack) - 1; i >= 0; i-- {
		for _, f := range stack[i] {
			if v := f.match(abs, isDir); v != 0 {
				return v > 0
			}
		}
	}
	for _, f := range []*ignoreFile{w.exclude, w.global} {
		if f != nil && w.inGit {
			if v := f.match(abs, isDir); v != 0 {
				return v > 0
			}
		}
	}
	return false
}

// walk lists dir (w.wg counts it) and starts the walks of its subdirectories.
func (w *walker) walk(dir string, stack []level) {
	defer w.wg.Done()
	w.sem <- struct{}{}
	defer func() { <-w.sem }()
	abs, err := filepath.Abs(dir)
	if err != nil {
		w.warn(err.Error())
		return
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		w.warn(err.Error())
		return
	}
	stack = append(stack[:len(stack):len(stack)], w.levelOf(abs))
	for _, e := range entries {
		n := e.Name()
		// Hidden entries (.gradle among them) and build directories.
		if strings.HasPrefix(n, ".") || (n == "build" && e.IsDir()) {
			continue
		}
		path := joinPath(dir, n)
		isDir := e.IsDir()
		if e.Type()&fs.ModeSymlink != 0 {
			// The ignore crate does not follow links: a link is neither a file nor a directory.
			continue
		}
		if w.ignored(filepath.Join(abs, n), isDir, stack) {
			continue
		}
		if isDir {
			w.wg.Add(1)
			go w.walk(path, stack)
		} else if e.Type().IsRegular() && (strings.HasSuffix(n, ".kt") || strings.HasSuffix(n, ".kts")) && n != ".kt" && n != ".kts" {
			w.mu.Lock()
			w.files = append(w.files, path)
			w.mu.Unlock()
		}
	}
}

// joinPath is Path::join without cleaning.
func joinPath(dir, name string) string {
	if strings.HasSuffix(dir, "/") {
		return dir + name
	}
	return dir + "/" + name
}

func globalIgnore() *ignoreFile {
	base := os.Getenv("XDG_CONFIG_HOME")
	if base == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return nil
		}
		base = filepath.Join(home, ".config")
	}
	w := &walker{warn: func(string) {}}
	f := w.load("/", filepath.Join(base, "git/ignore"))
	if f == nil {
		return nil
	}
	// Global patterns apply relative to the repository being walked: match anywhere.
	for i := range f.patterns {
		f.patterns[i].re = regexp.MustCompile(`(?:^|/)` + strings.TrimPrefix(f.patterns[i].re.String(), "^"))
	}
	return f
}

// parseIgnoreLine parses one gitignore line (ok false: blank or comment).
func parseIgnoreLine(line string) (ignorePattern, bool, error) {
	var p ignorePattern
	if line == "" || strings.HasPrefix(line, "#") {
		return p, false, nil
	}
	// Trailing spaces are ignored unless escaped.
	for strings.HasSuffix(line, " ") && !strings.HasSuffix(line, `\ `) {
		line = line[:len(line)-1]
	}
	if strings.HasPrefix(line, "!") {
		p.negate = true
		line = line[1:]
	} else if strings.HasPrefix(line, `\!`) || strings.HasPrefix(line, `\#`) {
		line = line[1:]
	}
	if strings.HasSuffix(line, "/") {
		p.dirOnly = true
		line = strings.TrimSuffix(line, "/")
	}
	if line == "" {
		return p, false, nil
	}
	// A pattern with a slash (not at the end) is relative to the file's directory; otherwise
	// it matches at any depth.
	anchored := strings.Contains(line, "/")
	line = strings.TrimPrefix(line, "/")
	var re strings.Builder
	re.WriteString("^")
	if !anchored {
		re.WriteString("(?:.*/)?")
	}
	for i := 0; i < len(line); {
		switch {
		case strings.HasPrefix(line[i:], "**/"):
			re.WriteString("(?:.*/)?")
			i += 3
		case line[i:] == "/**":
			re.WriteString("/.*")
			i += 3
		case strings.HasPrefix(line[i:], "**"):
			re.WriteString(".*")
			i += 2
		case line[i] == '*':
			re.WriteString("[^/]*")
			i++
		case line[i] == '?':
			re.WriteString("[^/]")
			i++
		case line[i] == '\\' && i+1 < len(line):
			re.WriteString(regexp.QuoteMeta(line[i+1 : i+2]))
			i += 2
		case line[i] == '[':
			end := strings.IndexByte(line[i+1:], ']')
			if end < 0 {
				re.WriteString(`\[`)
				i++
				continue
			}
			class := line[i+1 : i+1+end]
			if strings.HasPrefix(class, "!") {
				class = "^" + class[1:]
			}
			re.WriteString("[" + strings.ReplaceAll(class, `\`, `\\`) + "]")
			i += end + 2
		default:
			re.WriteString(regexp.QuoteMeta(line[i : i+1]))
			i++
		}
	}
	// A matched directory ignores everything below it.
	re.WriteString("(?:/.*)?$")
	compiled, err := regexp.Compile(re.String())
	if err != nil {
		return p, false, fmt.Errorf("invalid ignore pattern %q: %v", line, err)
	}
	p.re = compiled
	return p, true, nil
}
