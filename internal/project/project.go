// Package project is the Go port of crates/kestrel_project: the Kotlin compilations exported from
// Gradle by the `dev.kestrel` Gradle plugin (`gradle-plugin/`), turned into analysis sessions.
//
// kotlinc sees other modules of the same build as compiled class directories on the classpath.
// kestrel analyzes the whole project from source instead: classpath entries that are an output of
// another compilation (Compilation.Outputs, decided by the Gradle plugin from Gradle's task
// model) become a source dependency on that compilation's session. They need not exist. Every
// other entry is a binary: a jar or directory that has to exist to be read.
package project

import (
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// GradleModel is build/kestrel/model.json.
type GradleModel struct {
	RootDir       string
	GradleVersion string
	Compilations  []Compilation
	// Failed are the compilation entries that are the error Gradle raised while computing
	// their inputs (e.g. an unresolvable classpath).
	Failed []FailedCompilation
	// Detekt are the detekt Gradle tasks.
	Detekt []DetektTask
	// DetektOmitted: the export left the detekt tasks out (no detektTasks configured,
	// -Pkestrel.typesOnly), so Detekt being empty does not mean the project has no detekt.
	DetektOmitted bool
}

// DetektTask is a detekt Gradle task (dev.detekt.gradle.Detekt) and its inputs.
type DetektTask struct {
	Project                string   `json:"project"`
	Task                   string   `json:"task"`
	Sources                []string `json:"sources"`
	Config                 []string `json:"config"`
	Baseline               *string  `json:"baseline"`
	BuildUponDefaultConfig *bool    `json:"buildUponDefaultConfig"`
	AllRules               *bool    `json:"allRules"`
	AutoCorrect            *bool    `json:"autoCorrect"`
	BasePath               *string  `json:"basePath"`
	Classpath              Resolved[[]string]
	// PluginClasspath are the detektPlugins jars (third-party rule sets kestrel cannot run).
	PluginClasspath Resolved[[]string]
	// DetektVersion is the version of detekt-cli on the task's detekt classpath; nil in models
	// of older plugins and when the classpath has no detekt-cli jar.
	DetektVersion *Resolved[string]
	// SourceRoots are the task's verified source directories, listed again at load time
	// (ListSources); empty in models of older plugins.
	SourceRoots []SourceRoot `json:"sourceRoots"`
}

// Resolved is a value Gradle may have failed to resolve (recorded as {"error": "..."}).
type Resolved[T any] struct {
	Value T
	// Error is Gradle's error ("" when resolved).
	Error  string
	Failed bool
}

func (r *Resolved[T]) UnmarshalJSON(b []byte) error {
	var failed struct {
		Error *string `json:"error"`
	}
	if len(b) > 0 && b[0] == '{' && json.Unmarshal(b, &failed) == nil && failed.Error != nil {
		r.Failed, r.Error = true, *failed.Error
		return nil
	}
	return json.Unmarshal(b, &r.Value)
}

func (t *DetektTask) UnmarshalJSON(b []byte) error {
	type plain DetektTask
	var raw struct {
		plain
		Sources         *[]string           `json:"sources"`
		Classpath       *Resolved[[]string] `json:"classpath"`
		PluginClasspath *Resolved[[]string] `json:"pluginClasspath"`
		DetektVersion   *Resolved[string]   `json:"detektVersion"`
	}
	if err := json.Unmarshal(b, &raw); err != nil {
		return err
	}
	if raw.Project == "" || raw.Task == "" || raw.Sources == nil {
		return errors.New("detekt task: missing field `project`, `task` or `sources`")
	}
	*t = DetektTask(raw.plain)
	t.Sources = *raw.Sources
	if raw.Classpath != nil {
		t.Classpath = *raw.Classpath
	}
	if raw.PluginClasspath != nil {
		t.PluginClasspath = *raw.PluginClasspath
	}
	t.DetektVersion = raw.DetektVersion
	return nil
}

// FailedCompilation is a compilation Gradle could not export.
type FailedCompilation struct {
	Project string `json:"project"`
	Task    string `json:"task"`
	Error   string `json:"error"`
}

// Compilation is a Kotlin compile task of the model.
type Compilation struct {
	Project     string   `json:"project"`
	ProjectDir  string   `json:"projectDir"`
	Task        string   `json:"task"`
	ModuleName  *string  `json:"moduleName"`
	Sources     []string `json:"sources"`
	Libraries   []string `json:"libraries"`
	FriendPaths []string `json:"friendPaths"`
	Destination string   `json:"destination"`
	// Outputs are the files that stand for this compilation on other compilations' classpaths:
	// its destination and the other outputs of its source set (Java classes, resources, the
	// source set's jar). A model of a whole build without them is rejected (FromModel).
	Outputs          []string `json:"outputs"`
	LanguageVersion  *string  `json:"languageVersion"`
	ApiVersion       *string  `json:"apiVersion"`
	JvmTarget        *string  `json:"jvmTarget"`
	OptIn            []string `json:"optIn"`
	FreeCompilerArgs []string `json:"freeCompilerArgs"`
	JavaParameters   bool     `json:"javaParameters"`
	PluginClasspath  []string `json:"pluginClasspath"`
	PluginOptions    []string `json:"pluginOptions"`
	// KspOutputDirs are the KSP output directories of the compilation's source set: the compile
	// task sees their files only after `ksp<SourceSet>Kotlin` ran, so they are listed at load
	// time instead of being taken from Sources.
	KspOutputDirs []string `json:"kspOutputDirs"`
	// SourceRoots are the compilation's verified source directories (Kotlin and Java), listed
	// again at load time (ListSources): Sources is the list at export time.
	SourceRoots []SourceRoot `json:"sourceRoots"`
}

// LoadModel reads and decodes a model file, and lists the sources of the compilations' source
// roots (files added or removed since the export). The detekt tasks' roots are listed by
// ListDetektSources, only when the lint runs.
func LoadModel(path string) (*GradleModel, error) {
	text, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	m, err := ParseModel(text)
	if err != nil {
		return nil, fmt.Errorf("%s: %w", path, err)
	}
	if err := m.listCompilationSources(); err != nil {
		return nil, fmt.Errorf("%s: listing the source roots: %w", path, err)
	}
	return m, nil
}

// ParseModel decodes the JSON of a model. A compilation entry is either a complete compilation
// or a failed one (`{"project", "task", "error"}`), like the untagged enum of the Rust port.
func ParseModel(text []byte) (*GradleModel, error) {
	var raw struct {
		RootDir       *string           `json:"rootDir"`
		GradleVersion *string           `json:"gradleVersion"`
		Compilations  []json.RawMessage `json:"compilations"`
		Detekt        []DetektTask      `json:"detekt"`
		DetektOmitted bool              `json:"detektOmitted"`
	}
	if err := json.Unmarshal(text, &raw); err != nil {
		return nil, err
	}
	if raw.RootDir == nil || raw.GradleVersion == nil || raw.Compilations == nil {
		return nil, errors.New("missing field `rootDir`, `gradleVersion` or `compilations`")
	}
	m := &GradleModel{RootDir: *raw.RootDir, GradleVersion: *raw.GradleVersion, Detekt: raw.Detekt, DetektOmitted: raw.DetektOmitted}
	for i, entry := range raw.Compilations {
		var fields map[string]json.RawMessage
		if err := json.Unmarshal(entry, &fields); err != nil {
			return nil, fmt.Errorf("compilation %d: %w", i, err)
		}
		complete := true
		for _, f := range []string{"project", "projectDir", "task", "sources", "libraries", "friendPaths", "destination"} {
			if _, ok := fields[f]; !ok {
				complete = false
			}
		}
		if complete {
			var c Compilation
			if err := json.Unmarshal(entry, &c); err != nil {
				return nil, fmt.Errorf("compilation %d: %w", i, err)
			}
			m.Compilations = append(m.Compilations, c)
			continue
		}
		_, hasError := fields["error"]
		if !hasError {
			return nil, fmt.Errorf("compilation %d: neither a compilation nor a failed compilation", i)
		}
		var f FailedCompilation
		if err := json.Unmarshal(entry, &f); err != nil {
			return nil, fmt.Errorf("compilation %d: %w", i, err)
		}
		m.Failed = append(m.Failed, f)
	}
	return m, nil
}

// WarningLevel is a severity override of -Xwarning-level=NAME:level.
type WarningLevel string

const (
	WarningLevelError    WarningLevel = "error"
	WarningLevelWarning  WarningLevel = "warning"
	WarningLevelDisabled WarningLevel = "disabled"
)

// FeatureToggle is a language feature switched on or off by an argument.
type FeatureToggle struct {
	Name string `json:"name"`
	On   bool   `json:"on"`
}

// LanguageSettings are the language and diagnostic settings parsed from compiler options.
type LanguageSettings struct {
	// LanguageVersion is the explicit languageVersion, or the default of the compiler that
	// compiles the module (its major.minor), as kotlinc uses when the option is not set.
	LanguageVersion *string `json:"languageVersion"`
	// CompilerVersion is the version of the Kotlin compiler of the Gradle build (from its
	// classpath jars).
	CompilerVersion     *string                 `json:"compilerVersion"`
	ApiVersion          *string                 `json:"apiVersion"`
	JvmTarget           *string                 `json:"jvmTarget"`
	OptIn               []string                `json:"optIn"`
	WarningLevels       map[string]WarningLevel `json:"warningLevels"`
	AllWarningsAsErrors bool                    `json:"allWarningsAsErrors"`
	SuppressWarnings    bool                    `json:"suppressWarnings"`
	// ReportAllWarnings is -Xreport-all-warnings: warnings are reported even when the
	// compilation has errors.
	ReportAllWarnings bool `json:"reportAllWarnings"`
	// FlagFeatures are the features toggled by -X flags and -progressive (FlagLanguageFeatures),
	// in argument order.
	FlagFeatures []FeatureToggle `json:"flagFeatures"`
	// LanguageFeatures are -XXLanguage:+Feature / -XXLanguage:-Feature (applied after
	// FlagFeatures, as configureLanguageFeatures).
	LanguageFeatures   []FeatureToggle `json:"languageFeatures"`
	ExplicitApi        *string         `json:"explicitApi"`
	ReturnValueChecker *string         `json:"returnValueChecker"`
	JvmDefault         *string         `json:"jvmDefault"`
	Jsr305             []string        `json:"jsr305"`
	// UnknownArgs are the arguments kestrel does not interpret (IgnoredArgs: the ones that may
	// change diagnostics).
	UnknownArgs []string `json:"unknownArgs"`
}

// IsCodegenOnlyArg: a compiler argument that only changes code generation, so ignoring it
// cannot change a diagnostic.
func IsCodegenOnlyArg(arg string) bool {
	switch arg {
	case "-Xheader-mode", "-Xjvm-default=enable", "-Xno-param-assertions", "-Xno-call-assertions", "-Xno-receiver-assertions", "-Xno-source-debug-extension":
		return true
	}
	return strings.HasPrefix(arg, "-Xbackend-threads=")
}

// IgnoredArgs are the arguments kestrel ignores although they may change kotlinc's diagnostics.
func (s *LanguageSettings) IgnoredArgs() []string {
	var out []string
	for _, a := range s.UnknownArgs {
		if !IsCodegenOnlyArg(a) {
			out = append(out, a)
		}
	}
	return out
}

// SettingsOf parses the settings of a compilation.
func SettingsOf(c *Compilation) LanguageSettings {
	s := LanguageSettings{CompilerVersion: detectCompilerVersion(c), ApiVersion: c.ApiVersion, JvmTarget: c.JvmTarget,
		OptIn: slices.Clone(c.OptIn), WarningLevels: map[string]WarningLevel{}}
	s.LanguageVersion = c.LanguageVersion
	if s.LanguageVersion == nil && s.CompilerVersion != nil {
		parts := strings.SplitN(*s.CompilerVersion, ".", 3)
		if len(parts) >= 2 {
			v := parts[0] + "." + parts[1]
			s.LanguageVersion = &v
		}
	}
	str := func(v string) *string { return &v }
	for _, arg := range c.FreeCompilerArgs {
		if rest, ok := strings.CutPrefix(arg, "-Xwarning-level="); ok {
			if i := strings.LastIndexByte(rest, ':'); i >= 0 {
				switch l := WarningLevel(rest[i+1:]); l {
				case WarningLevelError, WarningLevelWarning, WarningLevelDisabled:
					s.WarningLevels[rest[:i]] = l
				default:
					s.UnknownArgs = append(s.UnknownArgs, arg)
				}
				continue
			}
		}
		switch {
		case strings.HasPrefix(arg, "-opt-in="):
			s.OptIn = append(s.OptIn, strings.Split(strings.TrimPrefix(arg, "-opt-in="), ",")...)
		case strings.HasPrefix(arg, "-XXLanguage:"):
			rest := strings.TrimPrefix(arg, "-XXLanguage:")
			on, name := true, rest
			if rest != "" && (rest[0] == '+' || rest[0] == '-') {
				on, name = rest[0] == '+', rest[1:]
			}
			s.LanguageFeatures = append(s.LanguageFeatures, FeatureToggle{name, on})
		case strings.HasPrefix(arg, "-Xexplicit-api="):
			s.ExplicitApi = str(strings.TrimPrefix(arg, "-Xexplicit-api="))
		case strings.HasPrefix(arg, "-jvm-default="):
			s.JvmDefault = str(strings.TrimPrefix(arg, "-jvm-default="))
		case strings.HasPrefix(arg, "-Xjvm-default="):
			s.JvmDefault = str(strings.TrimPrefix(arg, "-Xjvm-default="))
		case strings.HasPrefix(arg, "-Xreturn-value-checker="):
			s.ReturnValueChecker = str(strings.TrimPrefix(arg, "-Xreturn-value-checker="))
		case strings.HasPrefix(arg, "-Xjsr305="):
			s.Jsr305 = append(s.Jsr305, strings.TrimPrefix(arg, "-Xjsr305="))
		default:
			if toggles, ok := FlagLanguageFeatures(arg); ok {
				s.FlagFeatures = append(s.FlagFeatures, toggles...)
				continue
			}
			switch arg {
			case "-Werror", "-Xwarnings-as-errors", "-Xall-warnings-as-errors":
				s.AllWarningsAsErrors = true
			case "-nowarn", "-Xsuppress-warnings":
				s.SuppressWarnings = true
			case "-Xreport-all-warnings":
				s.ReportAllWarnings = true
			default:
				s.UnknownArgs = append(s.UnknownArgs, arg)
			}
		}
	}
	return s
}

// KotlincLanguageFeatures are the language feature facts of kotlinc 2.4.21, dumped by
// scripts/language_features/dump.sh (a copy of crates/kestrel_project/data; a test keeps them
// equal).
//
//go:embed data/kotlinc-2.4.21-language-features.tsv
var KotlincLanguageFeatures string

// FlagLanguageFeatures are the features a compiler flag toggles in kotlinc
// (configureLanguageFeatures: boolean -X flags, -progressive, -Xannotation-default-target=...);
// false when it toggles none.
func FlagLanguageFeatures(arg string) ([]FeatureToggle, bool) {
	for _, line := range strings.Split(KotlincLanguageFeatures, "\n") {
		rest, ok := strings.CutPrefix(line, "flag\t")
		if !ok {
			continue
		}
		flag, toggles, ok := strings.Cut(rest, "\t")
		if !ok {
			panic("project: malformed flag row in the kotlinc language feature dump: " + line)
		}
		if flag != arg {
			continue
		}
		var out []FeatureToggle
		for _, t := range strings.Split(toggles, " ") {
			switch {
			case strings.HasPrefix(t, "+"):
				out = append(out, FeatureToggle{t[1:], true})
			case strings.HasPrefix(t, "-"):
				out = append(out, FeatureToggle{t[1:], false})
			default:
				panic(fmt.Sprintf("project: malformed toggle %q in the kotlinc language feature dump", t))
			}
		}
		return out, true
	}
	return nil, false
}

// detectCompilerVersion is the Kotlin compiler version of a compilation: the version of the
// kotlin-stdlib jar on the compiler plugin classpath (KGP puts the compiler's own stdlib
// there), falling back to the kotlin-stdlib on the compile classpath.
func detectCompilerVersion(c *Compilation) *string {
	stdlib := func(paths []string) *string {
		for _, p := range paths {
			name := filepath.Base(p)
			v, ok := strings.CutPrefix(name, "kotlin-stdlib-")
			if !ok {
				continue
			}
			v, ok = strings.CutSuffix(v, ".jar")
			if !ok || v == "" || v[0] < '0' || v[0] > '9' {
				continue
			}
			return &v
		}
		return nil
	}
	if v := stdlib(c.PluginClasspath); v != nil {
		return v
	}
	return stdlib(c.Libraries)
}

// KnownPlugin is a compiler plugin kestrel recognizes on the plugin classpath.
type KnownPlugin string

const (
	PluginKotlinxSerialization KnownPlugin = "kotlinx-serialization"
	PluginAllOpen              KnownPlugin = "all-open"
	PluginNoArg                KnownPlugin = "no-arg"
	PluginParcelize            KnownPlugin = "parcelize"
	PluginCompose              KnownPlugin = "compose"
	PluginPowerAssert          KnownPlugin = "power-assert"
	PluginLombok               KnownPlugin = "lombok"
	PluginAssignment           KnownPlugin = "assignment"
	PluginSamWithReceiver      KnownPlugin = "sam-with-receiver"
)

// IsEmulated: kestrel emulates the plugin's effect on declarations (resolver/plugins*.go). The
// others are detected but not implemented: code that depends on what they generate or rewrite is
// checked as if the plugin were absent, and `kestrel check` warns about it.
func (p KnownPlugin) IsEmulated() bool {
	return p == PluginKotlinxSerialization || p == PluginAllOpen || p == PluginNoArg
}

var pluginJarPrefixes = []struct {
	prefix string
	plugin KnownPlugin
}{
	{"kotlin-serialization-compiler-plugin", PluginKotlinxSerialization},
	{"kotlinx-serialization-compiler-plugin", PluginKotlinxSerialization},
	{"kotlin-allopen-compiler-plugin", PluginAllOpen},
	{"kotlin-noarg-compiler-plugin", PluginNoArg},
	{"kotlin-parcelize-compiler", PluginParcelize},
	{"kotlin-compose-compiler-plugin", PluginCompose},
	{"kotlin-power-assert-compiler-plugin", PluginPowerAssert},
	{"kotlin-lombok-compiler-plugin", PluginLombok},
	{"kotlin-assignment-compiler-plugin", PluginAssignment},
	{"kotlin-sam-with-receiver-compiler-plugin", PluginSamWithReceiver},
}

// pluginClasspathInfrastructure are the jars the Kotlin Gradle plugin puts on the compiler
// plugin classpath besides compiler plugins (the compiler's stdlib and annotations, scripting
// support, the kapt and KSP front ends): they change no diagnostic.
var pluginClasspathInfrastructure = []string{"kotlin-stdlib", "annotations-", "kotlin-script-runtime-", "kotlin-scripting-",
	"kotlin-annotation-processing", "symbol-processing-"}

// detectPlugins are the known compiler plugins on the plugin classpath, and the jars that are
// neither known plugins nor infrastructure (unknown compiler plugins: `kestrel check` warns that
// they are checked as if absent).
func detectPlugins(c *Compilation) (known []KnownPlugin, unknown []string) {
jars:
	for _, p := range c.PluginClasspath {
		name := filepath.Base(p)
		for _, x := range pluginJarPrefixes {
			if strings.HasPrefix(name, x.prefix) {
				if !slices.Contains(known, x.plugin) {
					known = append(known, x.plugin)
				}
				continue jars
			}
		}
		for _, prefix := range pluginClasspathInfrastructure {
			if strings.HasPrefix(name, prefix) {
				continue jars
			}
		}
		if !slices.Contains(unknown, name) {
			unknown = append(unknown, name)
		}
	}
	return known, unknown
}

// Session is a compilation as an analysis session.
type Session struct {
	Idx int
	// Name is `:project:compileKotlin`.
	Name          string
	Compilation   Compilation
	KotlinSources []string
	JavaSources   []string
	// BinaryClasspath are the jars and class directories not produced by this build, in order.
	BinaryClasspath []string
	// SourceDependencies are the other compilations whose outputs are on the classpath, in
	// classpath order.
	SourceDependencies []int
	// Friends are the sessions whose internal declarations are visible (friend paths).
	Friends  []int
	Settings LanguageSettings
	Plugins  []KnownPlugin
	// UnknownPluginJars are the compiler plugin jars kestrel does not know (checked as if absent).
	UnknownPluginJars []string
}

// Project are the sessions of a model.
type Project struct {
	RootDir  string
	Sessions []*Session
	// Failed are the compilations that could not be exported; their results are missing.
	Failed []FailedCompilation
}

// FromModel turns the compilations of a model into sessions.
func FromModel(m *GradleModel) (*Project, error) {
	// Which compilation a classpath entry stands for. Only the model says so: a jar in a
	// project's build/libs may as well be a repackaged one that has to be read as it is.
	byOutput := map[string]int{}
	for i := range m.Compilations {
		c := &m.Compilations[i]
		if !slices.Contains(c.Outputs, c.Destination) {
			return nil, fmt.Errorf("%s:%s: the model does not list the outputs of this compilation; it was exported by an older dev.kestrel Gradle plugin: export it again with the plugin of this kestrel version",
				strings.TrimRight(c.Project, ":"), c.Task)
		}
		for _, o := range c.Outputs {
			if _, ok := byOutput[o]; !ok {
				byOutput[o] = i
			}
		}
	}
	p := &Project{RootDir: m.RootDir, Failed: m.Failed}
	for i := range m.Compilations {
		c := &m.Compilations[i]
		s := &Session{Idx: i, Name: strings.TrimRight(c.Project, ":") + ":" + c.Task, Compilation: *c, Settings: SettingsOf(c)}
		s.Plugins, s.UnknownPluginJars = detectPlugins(c)
		for _, lib := range c.Libraries {
			producer, ok := byOutput[lib]
			switch {
			case !ok:
				s.BinaryClasspath = append(s.BinaryClasspath, lib)
			case producer != i && !slices.Contains(s.SourceDependencies, producer):
				s.SourceDependencies = append(s.SourceDependencies, producer)
			}
		}
		for _, f := range c.FriendPaths {
			if producer, ok := byOutput[f]; ok && producer != i && !slices.Contains(s.Friends, producer) {
				s.Friends = append(s.Friends, producer)
			}
		}
		sources := slices.Clone(c.Sources)
		for _, dir := range c.KspOutputDirs {
			var generated []string
			if err := collectSourceFiles(dir, &generated); err != nil {
				return nil, err
			}
			slices.Sort(generated)
			for _, f := range generated {
				if !slices.Contains(sources, f) {
					sources = append(sources, f)
				}
			}
		}
		for _, f := range sources {
			if strings.HasSuffix(f, ".java") {
				s.JavaSources = append(s.JavaSources, f)
			} else {
				s.KotlinSources = append(s.KotlinSources, f)
			}
		}
		p.Sessions = append(p.Sessions, s)
	}
	return p, nil
}

// collectSourceFiles appends the .kt/.java files under dir (nothing when it does not exist: KSP
// has not run).
func collectSourceFiles(dir string, out *[]string) error {
	err := filepath.WalkDir(dir, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if !d.IsDir() && (strings.HasSuffix(path, ".kt") || strings.HasSuffix(path, ".java")) {
			*out = append(*out, path)
		}
		return nil
	})
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	return err
}
