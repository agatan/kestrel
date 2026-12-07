package harness

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

type result struct {
	code           int
	stdout, stderr string
}

// jvmRoots: KESTREL_JVM_ROOTS (colon-separated jars, class directories or lib/modules), else the
// Kotlin stdlib jars of the local Gradle distributions and the JDK image of JAVA_HOME (or the
// Homebrew JDK 21). Missing ones are skipped.
func jvmRoots(t testing.TB) []string {
	if env := os.Getenv("KESTREL_JVM_ROOTS"); env != "" {
		return strings.Split(env, ":")
	}
	repo, err := RepoRoot()
	if err != nil {
		t.Fatal(err)
	}
	// The compiled JVM fixtures of testdata/jvm (directory roots), then a stdlib jar and the JDK.
	roots := []string{filepath.Join(repo, "testdata/jvm/kotlin"), filepath.Join(repo, "testdata/jvm/java")}
	home, err := os.UserHomeDir()
	if err != nil {
		t.Fatal(err)
	}
	jars, err := filepath.Glob(filepath.Join(home, ".gradle/wrapper/dists/*/*/*/lib/kotlin-stdlib-2.4.21.jar"))
	if err != nil {
		t.Fatal(err)
	}
	if len(jars) > 0 {
		roots = append(roots, jars[0])
	}
	for _, c := range []string{os.Getenv("JAVA_HOME"), "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"} {
		if c == "" {
			continue
		}
		if p := filepath.Join(c, "lib/modules"); fileExists(p) {
			roots = append(roots, p)
			break
		}
	}
	return roots
}
