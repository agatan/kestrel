package project

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestFeatureTableIsTheCratesCopy(t *testing.T) {
	crate, err := os.ReadFile("../../../crates/ktrs_project/data/kotlinc-2.4.21-language-features.tsv")
	if err != nil {
		t.Skipf("no crate copy: %v", err)
	}
	if string(crate) != KotlincLanguageFeatures {
		t.Fatal("go/internal/project/data/kotlinc-2.4.21-language-features.tsv differs from the ktrs_project copy: copy it again")
	}
}

func TestParsesWarningLevels(t *testing.T) {
	jvm := "21"
	c := Compilation{Project: ":a", ProjectDir: "/p/a", Task: "compileKotlin", Destination: "/p/a/build/classes/kotlin/main",
		JvmTarget: &jvm, OptIn: []string{"kotlin.RequiresOptIn"},
		FreeCompilerArgs: []string{"-Xwarning-level=USELESS_CAST:error", "-Xannotation-default-target=param-property"},
		PluginClasspath:  []string{"/c/kotlin-stdlib-2.3.21.jar", "/c/kotlin-stdlib-jdk8-2.3.21.jar"}}
	s := SettingsOf(&c)
	if s.LanguageVersion == nil || *s.LanguageVersion != "2.3" || s.CompilerVersion == nil || *s.CompilerVersion != "2.3.21" {
		t.Errorf("versions: %v %v", s.LanguageVersion, s.CompilerVersion)
	}
	if s.WarningLevels["USELESS_CAST"] != WarningLevelError {
		t.Errorf("warning levels: %v", s.WarningLevels)
	}
	if !slices.Equal(s.FlagFeatures, []FeatureToggle{{"PropertyParamAnnotationDefaultTargetMode", true}}) {
		t.Errorf("flag features: %v", s.FlagFeatures)
	}
	if len(s.UnknownArgs) != 0 {
		t.Errorf("unknown args: %v", s.UnknownArgs)
	}
}

func TestIgnoredArgsSkipCodegenOnlyOptions(t *testing.T) {
	s := LanguageSettings{UnknownArgs: []string{"-Xno-param-assertions", "-Xbackend-threads=4", "-Xsome-future-flag"}}
	if got := s.IgnoredArgs(); !slices.Equal(got, []string{"-Xsome-future-flag"}) {
		t.Errorf("IgnoredArgs = %v", got)
	}
}

func TestKspOutputDirsAreListedAtLoadTime(t *testing.T) {
	dir := t.TempDir()
	kotlin := filepath.Join(dir, "build/generated/ksp/main/kotlin")
	if err := os.MkdirAll(filepath.Join(kotlin, "org/koin/ksp/generated"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(kotlin, "org/koin/ksp/generated/Module.kt"), []byte("package org.koin.ksp.generated\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	src := filepath.Join(dir, "src/main/kotlin/A.kt")
	json := fmt.Sprintf(`{"rootDir":%q,"gradleVersion":"9","compilations":[{"project":":","projectDir":%q,"task":"compileKotlin","sources":[%q],"libraries":[],"friendPaths":[],"destination":"%s/build/classes/kotlin/main","outputs":["%s/build/classes/kotlin/main"],"kspOutputDirs":[%q,"%s/build/generated/ksp/main/java"]}],"detekt":[]}`,
		dir, dir, src, dir, dir, kotlin, dir)
	m, err := ParseModel([]byte(json))
	if err != nil {
		t.Fatal(err)
	}
	p, err := FromModel(m)
	if err != nil {
		t.Fatal(err)
	}
	want := []string{src, filepath.Join(kotlin, "org/koin/ksp/generated/Module.kt")}
	if !slices.Equal(p.Sessions[0].KotlinSources, want) {
		t.Errorf("sources = %v, want %v", p.Sessions[0].KotlinSources, want)
	}
}

// compilation is a compilation entry of a project in /p/<project>: outputs relative to its build
// directory, libraries absolute.
func compilation(project, set string, outputs, libraries []string) string {
	build := "/p/" + project + "/build"
	quoted := func(paths []string) string {
		q := make([]string, len(paths))
		for i, p := range paths {
			q[i] = fmt.Sprintf("%q", p)
		}
		return strings.Join(q, ",")
	}
	all := []string{build + "/classes/kotlin/" + set}
	for _, o := range outputs {
		all = append(all, build+"/"+o)
	}
	return fmt.Sprintf(`{"project":":%s","projectDir":"/p/%s","task":"compile%sKotlin","sources":[],"libraries":[%s],"friendPaths":[],"destination":"%s/classes/kotlin/%s","outputs":[%s]}`,
		project, project, set, quoted(libraries), build, set, quoted(all))
}

func projectOf(t *testing.T, compilations ...string) (*Project, error) {
	t.Helper()
	m, err := ParseModel([]byte(`{"rootDir":"/p","gradleVersion":"9","compilations":[` + strings.Join(compilations, ",") + `],"detekt":[]}`))
	if err != nil {
		t.Fatal(err)
	}
	return FromModel(m)
}

func TestOutputsOfACompilationBecomeSourceDependencies(t *testing.T) {
	p, err := projectOf(t,
		compilation("lib", "main", []string{"classes/java/main", "resources/main", "libs/lib.jar"}, nil),
		compilation("lib", "testFixtures", []string{"libs/lib-test-fixtures.jar"}, []string{"/p/lib/build/libs/lib.jar"}),
		compilation("app", "main", nil, []string{"/p/lib/build/classes/kotlin/main", "/p/lib/build/classes/java/main", "/p/lib/build/libs/lib-test-fixtures.jar", "/m/other.jar"}))
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(p.Sessions[1].SourceDependencies, []int{0}) || !slices.Equal(p.Sessions[2].SourceDependencies, []int{0, 1}) ||
		!slices.Equal(p.Sessions[2].BinaryClasspath, []string{"/m/other.jar"}) {
		t.Errorf("sessions: %+v %+v", p.Sessions[1], p.Sessions[2])
	}
}

func TestAProjectJarThatIsNotAnOutputIsABinary(t *testing.T) {
	p, err := projectOf(t,
		compilation("lib", "main", []string{"libs/lib-plain.jar"}, nil),
		compilation("app", "main", nil, []string{"/p/lib/build/libs/lib.jar", "/p/lib/build/libs/lib-plain.jar"}))
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(p.Sessions[1].SourceDependencies, []int{0}) || !slices.Equal(p.Sessions[1].BinaryClasspath, []string{"/p/lib/build/libs/lib.jar"}) {
		t.Errorf("session: %+v", p.Sessions[1])
	}
}

func TestAModelWithoutOutputsIsRejected(t *testing.T) {
	m, err := ParseModel([]byte(`{"rootDir":"/p","gradleVersion":"9","compilations":[{"project":":lib","projectDir":"/p/lib","task":"compileKotlin","sources":[],"libraries":[],"friendPaths":[],"destination":"/p/lib/build/classes/kotlin/main"}],"detekt":[]}`))
	if err != nil {
		t.Fatal(err)
	}
	_, err = FromModel(m)
	if err == nil || !strings.HasPrefix(err.Error(), ":lib:compileKotlin: the model does not list the outputs") {
		t.Errorf("error = %v", err)
	}
}

func TestFailedCompilationsAreKept(t *testing.T) {
	m, err := ParseModel([]byte(`{"rootDir":"/p","gradleVersion":"9","compilations":[{"project":":x","task":"compileKotlin","error":"no classpath"}]}`))
	if err != nil {
		t.Fatal(err)
	}
	if len(m.Failed) != 1 || m.Failed[0].Error != "no classpath" || len(m.Compilations) != 0 {
		t.Errorf("model: %+v", m)
	}
}

func TestRestrictSessionsKeepsDependencies(t *testing.T) {
	p := &Project{Sessions: []*Session{{Idx: 0}, {Idx: 1, SourceDependencies: []int{0}}, {Idx: 2, SourceDependencies: []int{1}}, {Idx: 3}}}
	r, original := RestrictSessions(p, []bool{false, true, false, false})
	if !slices.Equal(original, []int{0, 1}) || !slices.Equal(r.Sessions[1].SourceDependencies, []int{0}) {
		t.Errorf("restricted: %v %+v", original, r.Sessions)
	}
}
