package java

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/sema"
)

func TestInnerClassArgumentGroupsAreInnermostFirst(t *testing.T) {
	ty, err := parseFieldType("Lcom/x/Outer<TT;>.Inner<*+Ljava/lang/Number;>;")
	if err != nil {
		t.Fatal(err)
	}
	if ty.Kind != rawClass || ty.Name != "com/x/Outer$Inner" || len(ty.Args) != 3 {
		t.Fatalf("%+v", ty)
	}
	if a := ty.Args[0]; a.Kind != rawWildcard || a.Elem != nil || !a.IsExtends {
		t.Errorf("star: %+v", a)
	}
	if a := ty.Args[1]; a.Kind != rawWildcard || a.Elem.Name != "java/lang/Number" || !a.IsExtends {
		t.Errorf("extends: %+v", a)
	}
	if a := ty.Args[2]; a.Kind != rawTypeVariable || a.Name != "T" {
		t.Errorf("outer argument: %+v", a)
	}
}

func TestTypeParametersAndImplicitObjectBound(t *testing.T) {
	s, err := parseClassSignature("<K:Ljava/lang/Object;V::Ljava/lang/Comparable<-TV;>;>Ljava/lang/Object;Ljava/util/Map<TK;TV;>;")
	if err != nil {
		t.Fatal(err)
	}
	if len(s.TypeParameters) != 2 || s.TypeParameters[0].HasImplicitObjectClassBound || !s.TypeParameters[1].HasImplicitObjectClassBound ||
		len(s.TypeParameters[1].Bounds) != 1 || len(s.Supertypes) != 2 {
		t.Fatalf("%+v", s)
	}
}

func TestMethodSignatureIgnoresThrows(t *testing.T) {
	m, err := parseMethodSignature("<T:Ljava/lang/Exception;>([[ITT;)V^TT;")
	if err != nil {
		t.Fatal(err)
	}
	if len(m.Parameters) != 2 || m.ReturnType.Kind != rawPrimitive || m.ReturnType.Prim != PrimVoid {
		t.Fatalf("%+v", m)
	}
}

func TestMalformedSignatureIsError(t *testing.T) {
	for _, s := range []string{"", "L", "Ljava/", "<T", "(I", "Lx<", "Lx<I"} {
		_, e1 := parseFieldType(s)
		_, e2 := parseMethodSignature(s)
		if e1 == nil && e2 == nil {
			t.Errorf("%q parsed", s)
		}
	}
	if _, err := parseClassSignature("Ljava/lang/Object;I"); err == nil {
		t.Error("trailing garbage parsed")
	}
	if _, err := parseFieldType(strings.Repeat("[", 10) + strings.Repeat("Lx<", 1000)); err == nil {
		t.Error("deep nesting parsed")
	}
	if _, err := parseFieldType(strings.Repeat("[", 255) + "I"); err != nil {
		t.Errorf("255 dimensions: %v", err)
	}
	if _, err := parseFieldType(strings.Repeat("[", 256) + "I"); err == nil {
		t.Error("256 array dimensions parsed")
	}
}

func TestHeuristicSplit(t *testing.T) {
	for in, want := range map[string]string{"a/b/Api$Status": "a/b/Api.Status", "A$B$$C": "A.B$.C"} {
		id, ok := convertNestedClassInternalNameWithSimpleHeuristic(in)
		if !ok || id.String() != want {
			t.Errorf("%s: %v %v", in, id, ok)
		}
	}
	for _, in := range []string{"a/$Foo", "a/Foo$"} {
		if _, ok := convertNestedClassInternalNameWithSimpleHeuristic(in); ok {
			t.Errorf("%s split", in)
		}
	}
}

func TestMappingUsesInnerClasses(t *testing.T) {
	var ctx resolutionContext
	ctx.addInnerClass("p/O$I", "p/O", "I")
	ctx.addInnerClass("p/O$I$J", "p/O$I", "J")
	for in, want := range map[string]string{"p/O$I$J": "p/O.I.J", "p/X$Y": "p/X$Y", "Top": "Top"} {
		if got := ctx.mapInternalNameToClassId(in).String(); got != want {
			t.Errorf("%s: %s", in, got)
		}
	}
	// A copy grows without affecting the original.
	c := ctx.copy()
	c.addInnerClass("p/O$K", "p/O", "K")
	if ctx.mapInternalNameToClassId("p/O$K").String() != "p/O$K" {
		t.Error("copy wrote to the original")
	}
}

// javac compiles sources into a fresh class directory (skips without javac).
func javac(t *testing.T, files map[string]string) string {
	t.Helper()
	bin := javacBinary()
	if bin == "" {
		t.Skip("no working javac (JAVA_HOME, Homebrew openjdk@21, PATH)")
	}
	dir := t.TempDir()
	out := filepath.Join(dir, "out")
	args := []string{"-parameters", "-d", out}
	for name, text := range files {
		p := filepath.Join(dir, "src", name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
		args = append(args, p)
	}
	if b, err := exec.Command(bin, args...).CombinedOutput(); err != nil {
		t.Fatalf("javac: %v\n%s", err, b)
	}
	return out
}

// javacBinary is a javac that runs: JAVA_HOME's, Homebrew's JDK 21, or the PATH's.
func javacBinary() string {
	var cands []string
	if h := os.Getenv("JAVA_HOME"); h != "" {
		cands = append(cands, filepath.Join(h, "bin/javac"))
	}
	cands = append(cands, "/opt/homebrew/opt/openjdk@21/bin/javac")
	if p, err := exec.LookPath("javac"); err == nil {
		cands = append(cands, p)
	}
	for _, c := range cands {
		if exec.Command(c, "-version").Run() == nil {
			return c
		}
	}
	return ""
}

func returnClassifier(t *testing.T, s *Session, id sema.ClassId) (*Class, *ClassifierType) {
	t.Helper()
	c, err := s.FindClass(id)
	if err != nil || c == nil {
		t.Fatalf("%v: %v %v", id, c, err)
	}
	return c, c.Methods[0].ReturnType.Classifier
}

// A model is shared by sessions that resolve its references alike, and rebuilt where they
// resolve differently (here: a referenced generic class missing from the classpath).
func TestBinaryModelsAreSharedPerResolution(t *testing.T) {
	user := javac(t, map[string]string{"p/A.java": "package p; public class A { public B m() { return null; } }", "p/B.java": "package p; public class B<T> {}"})
	lib := filepath.Join(t.TempDir(), "lib")
	if err := os.MkdirAll(filepath.Join(lib, "p"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(filepath.Join(user, "p/B.class"), filepath.Join(lib, "p/B.class")); err != nil {
		t.Fatal(err)
	}
	cache := classpath.NewRootCache(classpath.DefaultOptions())
	withLib := func() *Session { return NewSession(cache.Classpath([]string{user, lib}), nil, nil) }
	withoutLib := NewSession(cache.Classpath([]string{user}), nil, nil)
	id, bID := sema.ParseClassId("p/A"), sema.ParseClassId("p/B")

	first, ct := returnClassifier(t, withLib(), id)
	if ct.Classifier.Kind != ClassifierClass || ct.Classifier.Class != bID || !ct.IsRaw {
		t.Fatalf("with lib: %s", RenderType(&first.Methods[0].ReturnType))
	}
	if second, _ := returnClassifier(t, withLib(), id); second != first {
		t.Error("same resolution: model not shared")
	}
	missing, ct := returnClassifier(t, withoutLib, id)
	if missing == first {
		t.Error("different resolution: model shared")
	}
	if ct.Classifier.Kind != ClassifierUnresolved || ct.Classifier.Unresolved != bID.FqName() || ct.IsRaw {
		t.Errorf("without lib: %s", RenderType(&missing.Methods[0].ReturnType))
	}
}

// Root keys of dropped classpaths are never asked again: a shard stays bounded instead of
// keeping their entries forever.
func TestRootClassMapShardsAreBounded(t *testing.T) {
	var m rootClassMap[int]
	k := func(i int) rootClass { return rootClass{classpath.RootKey(i), 1} }
	sh := 0
	n := 0
	for i := 0; n <= maxShardEntries; i++ {
		if m.shard(k(i)) == sh {
			m.insert(k(i), i)
			n++
		}
	}
	if got := len(m.shards[sh].m); got > maxShardEntries {
		t.Fatalf("shard holds %d entries", got)
	}
	if v, ok := m.get(k(0)); ok {
		t.Fatalf("oldest entry survived: %d", v)
	}
}
