package check

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/harness"
)

// serializationJar is a kotlinx-serialization-core jar of the local Gradle cache ("": none).
func serializationJar() string {
	for _, v := range []string{"1.9.0", "1.8.1", "1.11.0", "1.6.0"} {
		matches, _ := filepath.Glob(filepath.Join(os.Getenv("HOME"), ".gradle/caches/modules-2/files-2.1/org.jetbrains.kotlinx/kotlinx-serialization-core-jvm", v, "*", "kotlinx-serialization-core-jvm-"+v+".jar"))
		if len(matches) > 0 {
			return matches[0]
		}
	}
	return ""
}

// checkModule runs `kestrel check --types-only` on one compilation with the given source, extra
// libraries, compiler plugin jars (only their names matter) and plugin options; the printed
// diagnostic lines.
func checkModule(t *testing.T, source string, libraries, pluginJars, pluginOptions []string) string {
	t.Helper()
	requireJdk(t)
	jars := harness.KotlinLibraryJars()
	if len(jars) == 0 {
		skipEnv(t, "no kotlin-stdlib jar")
	}
	dir := t.TempDir()
	file := filepath.Join(dir, "src/A.kt")
	if err := os.MkdirAll(filepath.Dir(file), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(file, []byte(source), 0o644); err != nil {
		t.Fatal(err)
	}
	out := filepath.Join(dir, "build/classes/kotlin/main")
	model := map[string]any{"rootDir": dir, "gradleVersion": "9", "detekt": []any{}, "compilations": []any{map[string]any{
		"project": ":", "projectDir": dir, "task": "compileKotlin", "sources": []string{file}, "libraries": append(append([]string{}, jars...), libraries...),
		"friendPaths": []string{}, "destination": out, "outputs": []string{out}, "pluginClasspath": pluginJars, "pluginOptions": pluginOptions,
	}}}
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(dir, "build/kestrel"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "build/kestrel/model.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	_, stdout, stderr := runCheck(t, dir, FormatText)
	if strings.Contains(stderr, "internal error") || strings.Contains(stdout, "internal error") {
		t.Fatalf("internal error:\n%s\n%s", stdout, stderr)
	}
	return stdout
}

const allOpenSource = `package p

annotation class Open

@Open
annotation class MetaOpen

@Open
class A {
    fun f() = 1
}

@MetaOpen
class M

class B : A() {
    override fun f() = 2
}

class N : M()
`

// all-open makes annotated classes (directly or through a meta-annotation) and their members
// open; without the plugin they are final.
func TestAllOpen(t *testing.T) {
	without := checkModule(t, allOpenSource, nil, nil, nil)
	for _, want := range []string{"This type is final, so it cannot be extended.", "'f' in 'A' is final and cannot be overridden."} {
		if !strings.Contains(without, want) {
			t.Errorf("without all-open: missing %q in\n%s", want, without)
		}
	}
	with := checkModule(t, allOpenSource, nil, []string{"/c/kotlin-allopen-compiler-plugin-embeddable-2.4.21.jar"}, []string{"plugin:org.jetbrains.kotlin.allopen:annotation=p.Open"})
	if with != "" {
		t.Errorf("with all-open: diagnostics\n%s", with)
	}
}

// The jpa preset of no-arg and all-open (kotlin-jpa, kotlin-spring) is understood; no-arg
// generates nothing visible to Kotlin code.
func TestPluginOptionsAndPresets(t *testing.T) {
	src := "package p\n\nclass A(val x: Int)\n\nfun f() = A()\n"
	with := checkModule(t, src, nil, []string{"/c/kotlin-noarg-compiler-plugin-embeddable-2.4.21.jar"}, []string{"plugin:org.jetbrains.kotlin.noarg:preset=jpa"})
	if !strings.Contains(with, "No value passed for parameter 'x'") {
		t.Errorf("no-arg must not make the constructor visible to Kotlin:\n%s", with)
	}
}

const serializationSource = `package p

import kotlinx.serialization.KSerializer
import kotlinx.serialization.Serializable

@Serializable
class A(val x: Int)

@Serializable
class Box<T>(val t: T)

@Serializable
object O

@Serializable
enum class E { X }

fun f(): KSerializer<A> = A.serializer()
fun g(s: KSerializer<Int>): KSerializer<Box<Int>> = Box.serializer(s)
fun h(): KSerializer<O> = O.serializer()
fun i(): KSerializer<E> = E.serializer()
val d = A.serializer().descriptor
`

// kotlinx.serialization generates the companions, serializer() and the $serializer classes.
func TestSerialization(t *testing.T) {
	jar := serializationJar()
	if jar == "" {
		skipEnv(t, "no kotlinx-serialization-core jar in the Gradle cache")
	}
	without := checkModule(t, serializationSource, []string{jar}, nil, nil)
	if !strings.Contains(without, "Unresolved reference 'serializer'") {
		t.Errorf("without the plugin serializer() must be unresolved:\n%s", without)
	}
	with := checkModule(t, serializationSource, []string{jar}, []string{"/c/kotlin-serialization-compiler-plugin-embeddable-2.4.21.jar"}, nil)
	if with != "" {
		t.Errorf("with kotlinx.serialization: diagnostics\n%s", with)
	}
}

// FirNoArgDeclarationChecker: an annotated class whose superclass has no zero-argument
// constructor (and is not annotated itself) is an error (DECLARATION_NAME of a class starts at
// its `class` keyword).
func TestNoArgChecker(t *testing.T) {
	src := `package p

annotation class NoArg

open class Base(val x: Int)

@NoArg
class A(val y: Int) : Base(y)

@NoArg
open class C(val z: Int)

@NoArg
class D(val w: Int) : C(w)

class Outer {
    @NoArg
    inner class I(val v: Int)
}
`
	options := []string{"plugin:org.jetbrains.kotlin.noarg:annotation=p.NoArg"}
	out := checkModule(t, src, nil, []string{"/c/kotlin-noarg-compiler-plugin-embeddable-2.4.21.jar"}, options)
	if strings.Count(out, "Zero-argument constructor was not found in the superclass.") != 1 || !strings.Contains(out, "A.kt:8:1 ") {
		t.Errorf("NO_NOARG_CONSTRUCTOR_IN_SUPERCLASS expected on A only:\n%s", out)
	}
	if !strings.Contains(out, "Noarg constructor generation is not possible for inner classes.") {
		t.Errorf("NOARG_ON_INNER_CLASS_ERROR expected:\n%s", out)
	}
	if without := checkModule(t, src, nil, nil, nil); without != "" {
		t.Errorf("without no-arg: diagnostics\n%s", without)
	}
}
