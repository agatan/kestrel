package java

// Port of crates/kestrel_java/tests/source_model.rs: source model behaviors that have no class-file
// counterpart (invalid code, java-direct specifics), checked on the rendered model.

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/sema"
)

func jdkModules() []string {
	bin := javacBinary()
	if bin == "" {
		return nil
	}
	m := filepath.Join(javaHome(bin), "lib/modules")
	if _, err := os.Stat(m); err != nil {
		return nil
	}
	return []string{m}
}

func sourceSession(files ...[2]string) *Session {
	var sources []SourceFile
	for _, f := range files {
		text := f[1]
		sources = append(sources, SourceFile{Path: f[0], Text: &text})
	}
	return NewSession(classpath.New(jdkModules(), classpath.DefaultOptions()), sources, nil)
}

func renderSource(t *testing.T, s *Session, id string) string {
	t.Helper()
	c, err := s.FindClass(sema.ParseClassId(id))
	if err != nil || c == nil {
		t.Fatalf("%s: %v %v", id, c, err)
	}
	return RenderClass(c)
}

func assertContains(t *testing.T, text string, parts ...string) {
	t.Helper()
	for _, p := range parts {
		if !strings.Contains(text, p) {
			t.Errorf("missing %q in\n%s", p, text)
		}
	}
}

func TestSourceCyclesTerminate(t *testing.T) {
	s := sourceSession([2]string{"c/Cycles.java", `package c;
class A extends B { static final int X = B.Y + 1; Inner i; }
class B extends A { static final int Y = A.X + 1; }
class Self extends Self {}
@Self2 @interface Self2 { @Self2 String value() default ""; }
interface I1 extends I2 { int K = I2.L; }
interface I2 extends I1 { int L = K; }
`})
	for _, id := range []string{"c/A", "c/B", "c/Self", "c/Self2", "c/I1", "c/I2"} {
		if renderSource(t, s, id) == "" {
			t.Errorf("%s renders empty", id)
		}
	}
	// A cyclic constant is not a constant.
	assertContains(t, renderSource(t, s, "c/A"), "field X: int\n")
}

func TestSourceJavaDirectResolutionRules(t *testing.T) {
	if jdkModules() == nil {
		t.Skip("no JDK image")
	}
	s := sourceSession([2]string{"r/Holder.java", `package r;
import java.util.*;
import static java.util.Map.Entry;
public class Holder<T> {
    class T {}                        // own type parameter wins over a same-named member class
    T own;
    Entry<String, String> staticImportedType;
    List raw;
    Map.Entry<String, Integer> qualified;
    static class S { T outerParamFromStatic; }  // low-priority outer T loses to member class T
    interface Consts { int A = 1; String S = "s" + A; }
    static class UsesConsts implements Consts { static final String T2 = S + A; }
    @interface Ann { int value(); }
    @Ann(Consts.A + 1) void m() {}
}
`}, [2]string{"r/Other.java", "package r; public class Other { public static final long BIG = 1L << 40; public static final char C = 'a' + 1; }"})
	assertContains(t, renderSource(t, s, "r/Holder"), "field own: ^T",
		"field staticImportedType: java/util/Map.Entry<java/lang/String, java/lang/String>",
		"field raw: java/util/List(raw)", "@r/Holder.Ann(2) package fun m(): void")
	// The member class Holder.T (inner, so raw from a static context) shadows the outer type
	// parameter, which static nested classes only see with low priority (PSI parity).
	assertContains(t, renderSource(t, s, "r/Holder.S"), "field outerParamFromStatic: r/Holder.T(raw)")
	assertContains(t, renderSource(t, s, "r/Holder.UsesConsts"), `field T2: java/lang/String = "s11"`)
	assertContains(t, renderSource(t, s, "r/Other"), "field BIG: long = 1099511627776L", "field C: char = '\\u0062'")
}

func TestSourceModifiersAndSpecialClasses(t *testing.T) {
	s := sourceSession([2]string{"m/M.java", `package m;
public interface M {
    int X = 1;
    void abs();
    default void def() {}
    private void priv() {}
    enum E { A { void f() {} }, B; E() {} }
    record R(int a, String... rest) { R {} }
    /** @deprecated */ @Deprecated class D {}
}
`})
	assertContains(t, renderSource(t, s, "m/M"), "public static final field X: int = 1", "public abstract fun abs(): void",
		"public fun def(): void", "private fun priv(): void")
	e := renderSource(t, s, "m/M.E")
	assertContains(t, e, "public static final class m/M.E", "private final constructor ()")
	if jdkModules() != nil {
		assertContains(t, e, "super java/lang/Enum<m/M.E>")
	}
	// java-direct: a compact canonical constructor has no parameter list.
	assertContains(t, renderSource(t, s, "m/M.R"), "component package  rest: java/lang/String[] vararg", "constructor ()")
	assertContains(t, renderSource(t, s, "m/M.D"), "deprecated-doc")
}

// The PSI parser takes a wildcard as the type of a parameter (not valid Java): the methods stay
// in the model with wildcard parameter types.
func TestSourceWildcardParameterTypes(t *testing.T) {
	s := sourceSession([2]string{"w/W.java", "package w; public class W { public void foo(? x) {} public void bar(? extends String y) {} }"})
	assertContains(t, renderSource(t, s, "w/W"), "foo", "bar", "? extends")
}

// Each constant reads its predecessor twice: unmemoized folding took 2^n steps.
func TestSourceConstantDagIsFoldedOncePerNode(t *testing.T) {
	var b strings.Builder
	b.WriteString("package c;\nclass D {\n  static final int C0 = 1;\n")
	const n = 400
	for i := 1; i < n; i++ {
		fmt.Fprintf(&b, "  static final int C%d = C%d + C%d;\n", i, i-1, i-1)
	}
	b.WriteString("}\n")
	s := sourceSession([2]string{"c/D.java", b.String()})
	v, err := s.ConstantValue(sema.ParseClassId("c/D"), sema.NewName(fmt.Sprintf("C%d", n-1)))
	if err != nil || v == nil {
		t.Fatalf("C%d: %v %v", n-1, v, err)
	}
	assertContains(t, renderSource(t, s, "c/D"), "field C1: int = 2\n")
}
