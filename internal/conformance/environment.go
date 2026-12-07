package conformance

// The classpath upstream's test infrastructure gives a diagnostic test (the port of
// crates/kestrel_resolve/tests/common/environment.rs; sources of truth: Kotlin v2.4.21
// JvmEnvironmentConfigurator.kt and BaseDiagnosticConfiguration.kt).
//
//	| test                                  | Kotlin runtime                                        | JDK                |
//	| default (ConfigurationKind.JDK_ONLY)  | kotlin-stdlib-jvm-minimal-for-test, script-runtime    | mock JDK rt.jar    |
//	| WITH_STDLIB (NO_KOTLIN_REFLECT)       | kotlin-stdlib, kotlin-script-runtime, kotlin-test     | mock JDK           |
//	| WITH_REFLECT (ALL)                    | as WITH_STDLIB plus kotlin-reflect                    | mock JDK           |
//	| FULL_JDK, JDK_KIND: FULL_JDK, _8, _11 | unchanged                                             | JAVA_HOME's JDK    |
//	| testsWithJava17/21, FULL_JDK_17/_21   | unchanged (17/21 suites: with reflect)                | JDK 17 / JDK 21    |
//	| JDK_KIND: MODIFIED_MOCK_JDK           | unchanged                                             | modified mock JDK  |
//
// Always the mock JDK's annotations.jar; STDLIB_JDK8 adds kotlin-stdlib-jdk8,
// WITH_KOTLIN_JVM_ANNOTATIONS kotlin-annotations-jvm. A missing file is an error naming its
// provider.

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

const kotlinVersion = "2.4.21"

type runtimeKind uint8

const (
	runtimeMinimal runtimeKind = iota
	runtimeStdlib
	runtimeStdlibAndReflect
)

type jdkKind uint8

const (
	jdkMock jdkKind = iota
	jdkModifiedMock
	// jdkFull is the JDK of JAVA_HOME (FULL_JDK, FULL_JDK_8, FULL_JDK_11).
	jdkFull
	// jdkFull17 and jdkFull21: the JDK of that release (FULL_JDK_17, FULL_JDK_21 and the
	// testsWithJava17/21 suites): List.getFirst exists from 21 on, for example.
	jdkFull17
	jdkFull21
)

// Environment are the files the tests' classpaths are made of.
type Environment struct {
	stdlib, minimalStdlib, scriptRuntime, kotlinTest, reflect, stdlibJdk8, annotationsJvm string
	mockJdk, modifiedMockJdk, mockJdkAnnotations, fullJdk                                 string
	// fullJdks are the lib/modules of JDK 17 and 21 (KESTREL_JDK17_HOME, KESTREL_JDK21_HOME, else
	// Homebrew's openjdk@17/@21).
	fullJdks           map[jdkKind]string
	foreignAnnotations []string
	// modulesCache holds the dependency modules of multi-module tests compiled by kotlinc
	// (binarymodules.go).
	modulesCache string
}

// gradleCacheJar is a jar of the local Gradle cache.
func gradleCacheJar(group, artifact, version string) (string, error) {
	home, err := os.UserHomeDir()
	if err != nil {
		return "", err
	}
	found, _ := filepath.Glob(filepath.Join(home, ".gradle/caches/modules-2/files-2.1", group, artifact, version, "*", artifact+"-"+version+".jar"))
	if len(found) == 0 {
		return "", fmt.Errorf("%s:%s:%s is not in the Gradle cache: run scripts/ci/fetch_test_jars.sh", group, artifact, version)
	}
	return found[0], nil
}

func existing(path, provider string) (string, error) {
	if info, err := os.Stat(path); err != nil || !info.Mode().IsRegular() {
		return "", fmt.Errorf("%s is missing: %s", path, provider)
	}
	return path, nil
}

// LocateEnvironment finds every file a test may need (repo: the repository root).
func LocateEnvironment(repo string) (*Environment, error) {
	commit, err := os.ReadFile(filepath.Join(repo, "third_party/kotlin/COMMIT"))
	if err != nil {
		return nil, err
	}
	base := os.Getenv("KESTREL_KOTLIN_TEST_ENV")
	if base == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return nil, err
		}
		base = filepath.Join(home, ".cache/kestrel/kotlin-test-env")
	}
	fetched := filepath.Join(base, strings.TrimSpace(string(commit)), "third-party/mockJDKs")
	const fetch = "run scripts/ci/fetch_kotlin_test_env.sh"
	javaHome := os.Getenv("JAVA_HOME")
	if javaHome == "" {
		return nil, fmt.Errorf("JAVA_HOME must point at a JDK (its lib/modules is the FULL_JDK of the tests)")
	}
	e := &Environment{modulesCache: filepath.Join(base, strings.TrimSpace(string(commit)), "modules")}
	for _, x := range []struct {
		dst      *string
		artifact string
	}{{&e.stdlib, "kotlin-stdlib"}, {&e.scriptRuntime, "kotlin-script-runtime"}, {&e.kotlinTest, "kotlin-test"}, {&e.reflect, "kotlin-reflect"},
		{&e.stdlibJdk8, "kotlin-stdlib-jdk8"}, {&e.annotationsJvm, "kotlin-annotations-jvm"}} {
		if *x.dst, err = gradleCacheJar("org.jetbrains.kotlin", x.artifact, kotlinVersion); err != nil {
			return nil, err
		}
	}
	for _, x := range []struct {
		dst            *string
		path, provider string
	}{
		{&e.minimalStdlib, filepath.Join(repo, "third_party/kotlin_test_env/kotlin-stdlib-jvm-minimal-for-test-"+kotlinVersion+".jar"), "scripts/build_minimal_stdlib.sh builds it"},
		{&e.mockJdk, filepath.Join(fetched, "mockJDK/jre/lib/rt.jar"), fetch},
		{&e.modifiedMockJdk, filepath.Join(fetched, "mockJDKModified/rt.jar"), fetch},
		{&e.mockJdkAnnotations, filepath.Join(fetched, "mockJDK/jre/lib/annotations.jar"), fetch},
		{&e.fullJdk, filepath.Join(javaHome, "lib/modules"), "JAVA_HOME must be a JDK 9+"},
	} {
		if *x.dst, err = existing(x.path, x.provider); err != nil {
			return nil, err
		}
	}
	e.fullJdks = map[jdkKind]string{}
	for kind, v := range map[jdkKind]string{jdkFull17: "17", jdkFull21: "21"} {
		home := os.Getenv("KESTREL_JDK" + v + "_HOME")
		if home == "" {
			home = "/opt/homebrew/opt/openjdk@" + v + "/libexec/openjdk.jdk/Contents/Home"
		}
		if e.fullJdks[kind], err = existing(filepath.Join(home, "lib/modules"), "KESTREL_JDK"+v+"_HOME must point at a JDK "+v); err != nil {
			return nil, err
		}
	}
	// ENABLE_FOREIGN_ANNOTATIONS (JvmForeignAnnotationsConfigurator): the default ANNOTATIONS_PATH,
	// third-party/java8-annotations, and the jsr305 jar it is compiled against.
	for _, j := range []string{"foreign-annotations-java8.jar", "jsr305.jar"} {
		path, err := existing(filepath.Join(filepath.Dir(fetched), j), fetch)
		if err != nil {
			return nil, err
		}
		e.foreignAnnotations = append(e.foreignAnnotations, path)
	}
	return e, nil
}

func below(path, root, dir string) bool {
	d := filepath.Join(root, dir)
	return path == d || strings.HasPrefix(path, d+string(filepath.Separator))
}

// kinds are the runtime and JDK of a test: its directives plus the default directives of its
// directory (configureCommonDiagnosticTestPaths).
func kinds(path, root string, c *TestCase) (runtimeKind, jdkKind, error) {
	java1721 := below(path, root, "tests/testsWithJava17") || below(path, root, "tests/testsWithJava21")
	withStdlib := c.HasDirective("WITH_STDLIB") || below(path, root, "testsWithStdLib") || below(path, root, "tests/unsignedTypes") ||
		below(path, root, "tests/collectionLiterals/stdlibTypes") || below(path, root, "tests/jvm") || java1721
	withReflect := c.HasDirective("WITH_REFLECT") || java1721
	rt := runtimeMinimal
	switch {
	case withReflect:
		rt = runtimeStdlibAndReflect
	case withStdlib:
		rt = runtimeStdlib
	}
	if c.HasDirective("FULL_JDK") {
		return rt, jdkFull, nil
	}
	kind, ok := c.Directive("JDK_KIND")
	switch strings.TrimSpace(kind) {
	case "":
		switch {
		case ok:
		case below(path, root, "tests/testsWithJava17"):
			return rt, jdkFull17, nil
		case below(path, root, "tests/testsWithJava21"):
			return rt, jdkFull21, nil
		}
		return rt, jdkMock, nil
	case "MOCK_JDK":
		return rt, jdkMock, nil
	case "MODIFIED_MOCK_JDK":
		return rt, jdkModifiedMock, nil
	case "FULL_JDK", "FULL_JDK_8", "FULL_JDK_11":
		return rt, jdkFull, nil
	case "FULL_JDK_17":
		return rt, jdkFull17, nil
	case "FULL_JDK_21":
		return rt, jdkFull21, nil
	}
	return 0, 0, fmt.Errorf("%s: unknown JDK_KIND %s", path, kind)
}

// Classpath is the classpath of a test (path below the test data root root), in upstream's
// order: Kotlin runtime, JDK, test libraries.
func (e *Environment) Classpath(path, root string, c *TestCase) ([]string, error) {
	rt, jdk, err := kinds(path, root, c)
	if err != nil {
		return nil, err
	}
	var cp []string
	if rt == runtimeMinimal {
		cp = append(cp, e.minimalStdlib, e.scriptRuntime)
	} else {
		cp = append(cp, e.stdlib, e.scriptRuntime)
	}
	cp = append(cp, map[jdkKind]string{jdkMock: e.mockJdk, jdkModifiedMock: e.modifiedMockJdk, jdkFull: e.fullJdk, jdkFull17: e.fullJdks[jdkFull17], jdkFull21: e.fullJdks[jdkFull21]}[jdk])
	if rt != runtimeMinimal {
		cp = append(cp, e.kotlinTest)
	}
	if rt == runtimeStdlibAndReflect {
		cp = append(cp, e.reflect)
	}
	if c.HasDirective("ENABLE_FOREIGN_ANNOTATIONS") {
		cp = append(cp, e.foreignAnnotations...)
	}
	cp = append(cp, e.mockJdkAnnotations)
	if c.HasDirective("STDLIB_JDK8") {
		cp = append(cp, e.stdlibJdk8)
	}
	if c.HasDirective("WITH_KOTLIN_JVM_ANNOTATIONS") || c.HasDirective("ENABLE_FOREIGN_ANNOTATIONS") {
		cp = append(cp, e.annotationsJvm)
	}
	return cp, nil
}

// defaultDirectives are the default directives of a test's directory that the suite interprets
// as directives, put before the test's own.
func defaultDirectives(path, root string) [][2]string {
	var d [][2]string
	if below(path, root, "tests/withAllowedKotlinPackage") {
		d = append(d, [2]string{"ALLOW_KOTLIN_PACKAGE", ""})
	}
	if below(path, root, "tests/strictEquals/enabled") {
		d = append(d, [2]string{"LANGUAGE", "+StrictEquals"}, [2]string{"API_VERSION", "2.5"})
	}
	return d
}
