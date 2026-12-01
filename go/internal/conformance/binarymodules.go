package conformance

// Binary module dependencies. kotlinc's runner of these tests (setupJvmPipelineSteps-
// WithoutCompilationErrorHandlers) has `dependencyKind = DependencyKind.Binary`: every module
// another module depends on is compiled through FIR, Fir2Ir and the JVM backend, and its
// dependents see the class files, not the sources (only their direct dependencies' class files).
// The harness compiles such modules with kotlinc 2.4.21 (scripts/kotlinc-raw.sh; javac for their
// Java files) into a cache keyed by everything the compilation reads, and gives the dependents
// the compiled classes on their classpath. The modules are still analyzed from their sources for
// their own diagnostics.

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"

	"github.com/agatan/ktrs/go/internal/resolve/resolver"
)

const kotlincVersion = "2.4.21"

// binaryModule is a dependency module compiled by kotlinc.
type binaryModule struct {
	name        string
	files       []resolver.MemoryFile
	args        []string // compiler arguments of the module's directives
	classpath   []string // the test's classpath (the JDK image of a full JDK is jdkHome)
	jdkHome     string   // FULL_JDK: -jdk-home (else -no-jdk with the mock JDK on the classpath)
	javaRelease string
	deps        []*binaryModule
	key         string
}

// classes is the output directory of the module in the cache.
func (m *binaryModule) dir(cache string) string { return filepath.Join(cache, m.key) }

func (m *binaryModule) computeKey() {
	h := sha256.New()
	fmt.Fprintf(h, "kotlinc %s\njdk %s\nrelease %s\n", kotlincVersion, m.jdkHome, m.javaRelease)
	for _, a := range m.args {
		fmt.Fprintf(h, "arg %s\n", a)
	}
	for _, c := range m.classpath {
		fmt.Fprintf(h, "cp %s\n", c)
	}
	for _, d := range m.deps {
		fmt.Fprintf(h, "dep %s\n", d.key)
	}
	for _, f := range m.files {
		fmt.Fprintf(h, "file %s %d\n%s\n", f.Name, len(f.Text), f.Text)
	}
	m.key = hex.EncodeToString(h.Sum(nil))[:32]
}

// moduleDirectives are the directives of each module section of a test (those before the first
// `// MODULE:` line apply to every module), in order.
func moduleDirectives(text string, names []string) map[string][][2]string {
	out := map[string][][2]string{}
	var global [][2]string
	current := ""
	for _, l := range strings.Split(text, "\n") {
		if spec, ok := strings.CutPrefix(l, "// MODULE:"); ok {
			spec = strings.TrimSpace(spec)
			n := spec
			if i := strings.IndexFunc(spec, func(r rune) bool { return r == '(' || r == ' ' || r == '\t' }); i >= 0 {
				n = spec[:i]
			}
			current = n
			out[current] = slices.Clone(global)
			continue
		}
		rest, ok := strings.CutPrefix(l, "// ")
		if !ok || strings.HasPrefix(rest, "FILE:") {
			continue
		}
		name, value, _ := strings.Cut(rest, ":")
		if name == "" || strings.ToUpper(name) != name || strings.ContainsAny(name, " \t!<>") {
			continue
		}
		d := [2]string{name, strings.TrimSpace(value)}
		if current == "" {
			global = append(global, d)
		} else {
			out[current] = append(out[current], d)
		}
	}
	for _, n := range names {
		if _, ok := out[n]; !ok {
			out[n] = slices.Clone(global)
		}
	}
	return out
}

// compilerArguments are the kotlinc arguments of a module's directives and of the suite
// directory (the configurators of the runner: JvmEnvironmentConfigurator,
// CommonEnvironmentConfigurator).
func compilerArguments(path, root string, directives [][2]string) (args []string, javaRelease string) {
	javaRelease = "8"
	has := func(n string) bool {
		return slices.ContainsFunc(directives, func(d [2]string) bool { return d[0] == n })
	}
	for _, d := range directives {
		switch d[0] {
		case "JVM_TARGET":
			args = append(args, "-jvm-target", d[1])
			if d[1] != "1.8" {
				javaRelease = d[1]
			}
		case "LANGUAGE":
			for _, t := range strings.FieldsFunc(d[1], func(r rune) bool { return r == ' ' || r == '\t' || r == ',' }) {
				args = append(args, "-XXLanguage:"+t)
			}
		case "LANGUAGE_FEATURE_TOGGLED":
			args = append(args, "-XXLanguage:+"+d[1])
		case "API_VERSION":
			args = append(args, "-api-version", d[1])
		case "LANGUAGE_VERSION":
			args = append(args, "-language-version", d[1])
		case "OPT_IN":
			for _, o := range strings.FieldsFunc(d[1], func(r rune) bool { return r == ' ' || r == '\t' || r == ',' }) {
				args = append(args, "-opt-in="+o)
			}
		case "JVM_DEFAULT_MODE":
			args = append(args, "-jvm-default="+d[1])
		case "EXPLICIT_API_MODE":
			args = append(args, "-Xexplicit-api="+strings.ToLower(d[1]))
		case "PROGRESSIVE_MODE":
			args = append(args, "-progressive")
		case "ALLOW_KOTLIN_PACKAGE":
			args = append(args, "-Xallow-kotlin-package")
		case "RETURN_VALUE_CHECKER_MODE":
			args = append(args, "-Xreturn-value-checker="+strings.ToLower(map[string]string{"CHECKER": "check"}[d[1]]+map[string]string{"FULL": "full", "DISABLED": "disable"}[d[1]]))
		}
	}
	switch {
	case has("RETURN_VALUE_CHECKER_MODE"):
	case below(path, root, "tests/crvFull"):
		args = append(args, "-Xreturn-value-checker=full", "-XXLanguage:+UnnamedLocalVariables")
	case below(path, root, "tests/crv"):
		args = append(args, "-Xreturn-value-checker=check", "-XXLanguage:+UnnamedLocalVariables")
	}
	if below(path, root, "tests/crvFull/contracts") {
		args = append(args, "-XXLanguage:+AllowReturnsResultOfContract")
	}
	if below(path, root, "tests/withAllowedKotlinPackage") {
		args = append(args, "-Xallow-kotlin-package")
	}
	return args, javaRelease
}

// planBinaryModules makes the modules other modules depend on binary: their dependents get the
// compiled classes of their direct dependencies on their classpath instead of the sources.
// Friends keep their source dependency (internal declarations of a binary friend module are
// not modeled).
func (s *Suite) planBinaryModules(path, text string, modules []resolver.MemoryModule, cp []string) ([]*binaryModule, error) {
	names := make([]string, len(modules))
	for i, m := range modules {
		names[i] = m.Name
	}
	directives := moduleDirectives(text, names)
	// The source dependencies as written (the loop below replaces them).
	dependencies := make([][]int, len(modules))
	for i, m := range modules {
		dependencies[i] = slices.Clone(m.Dependencies)
	}
	bin := make([]*binaryModule, len(modules))
	var build func(i int) *binaryModule
	build = func(i int) *binaryModule {
		if bin[i] != nil {
			return bin[i]
		}
		m := &binaryModule{name: modules[i].Name, files: modules[i].Files}
		m.args, m.javaRelease = compilerArguments(path, s.Root, directives[m.name])
		for _, c := range cp {
			if strings.HasSuffix(c, string(filepath.Separator)+filepath.Join("lib", "modules")) {
				m.jdkHome = filepath.Dir(filepath.Dir(c))
				continue
			}
			m.classpath = append(m.classpath, c)
		}
		for _, d := range dependencies[i] {
			m.deps = append(m.deps, build(d))
		}
		m.computeKey()
		bin[i] = m
		return m
	}
	var out []*binaryModule
	for mi := range modules {
		var keep []int
		for _, d := range modules[mi].Dependencies {
			if slices.Contains(modules[mi].Friends, d) {
				keep = append(keep, d)
				continue
			}
			b := build(d)
			if !slices.Contains(out, b) {
				out = append(out, b)
			}
			modules[mi].Classpath = append(modules[mi].Classpath, filepath.Join(b.dir(s.env.modulesCache), "classes"))
		}
		modules[mi].Dependencies = keep
	}
	return out, nil
}

// errModuleNotCompilable is a dependency module kotlinc does not compile.
var errModuleNotCompilable = errors.New("dependency module does not compile")

// ensureCompiled checks (or, with BuildModules, creates) the cache entries of the modules.
func (s *Suite) ensureCompiled(ms []*binaryModule) error {
	for _, m := range ms {
		if err := s.ensureModule(m); err != nil {
			return err
		}
	}
	return nil
}

var moduleLocks sync.Map // key -> *sync.Mutex

func (s *Suite) ensureModule(m *binaryModule) error {
	for _, d := range m.deps {
		if err := s.ensureModule(d); err != nil {
			return err
		}
	}
	l, _ := moduleLocks.LoadOrStore(m.key, &sync.Mutex{})
	mu := l.(*sync.Mutex)
	mu.Lock()
	defer mu.Unlock()
	dir := m.dir(s.env.modulesCache)
	if _, err := os.Stat(filepath.Join(dir, "ok")); err == nil {
		return nil
	} else if !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	if _, err := os.Stat(filepath.Join(dir, "error.txt")); err == nil {
		return fmt.Errorf("%w: %s (see %s)", errModuleNotCompilable, m.name, filepath.Join(dir, "error.txt"))
	} else if !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	if !s.BuildModules {
		return fmt.Errorf("module %s is not compiled: run scripts/ci/build_kotlin_test_modules.sh", m.name)
	}
	return s.compileModule(m, dir)
}

// compileModule runs kotlinc (and javac for the Java files) on the module into dir/classes; a
// compilation failure is recorded in dir/error.txt.
func (s *Suite) compileModule(m *binaryModule, dir string) error {
	tmp, err := os.MkdirTemp("", "ktrs-module-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(tmp)
	src, classes := filepath.Join(tmp, "src"), filepath.Join(tmp, "classes")
	var kotlin, java []string
	for _, f := range m.files {
		p := filepath.Join(src, filepath.FromSlash(f.Name))
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(p, []byte(f.Text), 0o644); err != nil {
			return err
		}
		if strings.HasSuffix(f.Name, ".java") {
			java = append(java, p)
		} else {
			kotlin = append(kotlin, p)
		}
	}
	if err := os.MkdirAll(classes, 0o755); err != nil {
		return err
	}
	cp := slices.Clone(m.classpath)
	for _, d := range m.deps {
		cp = append(cp, filepath.Join(d.dir(s.env.modulesCache), "classes"))
	}
	var log strings.Builder
	failed := false
	if len(kotlin) > 0 {
		args := []string{kotlincVersion, "-no-stdlib", "-no-reflect"}
		if m.jdkHome != "" {
			args = append(args, "-jdk-home", m.jdkHome)
		} else {
			args = append(args, "-no-jdk")
		}
		args = append(args, "-classpath", strings.Join(cp, string(os.PathListSeparator)), "-d", classes)
		args = append(args, m.args...)
		args = append(args, kotlin...)
		args = append(args, java...)
		cmd := exec.Command(filepath.Join(s.Repo, "scripts/kotlinc-raw.sh"), args...)
		out, err := cmd.CombinedOutput()
		log.Write(out)
		if err != nil {
			var exit *exec.ExitError
			if !errors.As(err, &exit) {
				return fmt.Errorf("running kotlinc on %s: %w", m.name, err)
			}
			failed = true
		}
	}
	if !failed && len(java) > 0 {
		javaHome := os.Getenv("JAVA_HOME")
		if javaHome == "" {
			return errors.New("JAVA_HOME must point at a JDK to compile the Java files of a module")
		}
		args := []string{"-nowarn", "-proc:none", "--release", m.javaRelease, "-d", classes,
			"-cp", strings.Join(append([]string{classes}, cp...), string(os.PathListSeparator))}
		args = append(args, java...)
		out, err := exec.Command(filepath.Join(javaHome, "bin/javac"), args...).CombinedOutput()
		log.Write(out)
		if err != nil {
			var exit *exec.ExitError
			if !errors.As(err, &exit) {
				return fmt.Errorf("running javac on %s: %w", m.name, err)
			}
			failed = true
		}
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	if failed {
		if err := os.WriteFile(filepath.Join(dir, "error.txt"), []byte(log.String()), 0o644); err != nil {
			return err
		}
		return fmt.Errorf("%w: %s (see %s)", errModuleNotCompilable, m.name, filepath.Join(dir, "error.txt"))
	}
	if err := os.RemoveAll(filepath.Join(dir, "classes")); err != nil {
		return err
	}
	if err := os.Rename(classes, filepath.Join(dir, "classes")); err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(dir, "ok"), nil, 0o644)
}
