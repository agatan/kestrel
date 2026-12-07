package library

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/resolve/providers"
	"github.com/agatan/kestrel/internal/sema"
)

// stdlib is kotlin-stdlib 2.4.21 from the Gradle cache (KESTREL_STDLIB overrides).
func stdlib(t *testing.T) string {
	if p := os.Getenv("KESTREL_STDLIB"); p != "" {
		return p
	}
	home, _ := os.UserHomeDir()
	found, _ := filepath.Glob(filepath.Join(home, ".gradle/caches/modules-2/files-2.1/org.jetbrains.kotlin/kotlin-stdlib/2.4.21/*/kotlin-stdlib-2.4.21.jar"))
	if len(found) == 0 {
		t.Skip("kotlin-stdlib 2.4.21 not in the Gradle cache (KESTREL_STDLIB)")
	}
	return found[0]
}

func stdlibProviders(t *testing.T) (*JvmLibraryProvider, providers.Composite) {
	cp := classpath.New([]string{stdlib(t)}, classpath.DefaultOptions())
	lib := NewJvmLibraryProvider(cp, DefaultOptions(), nil)
	return lib, providers.Composite{lib, NewBuiltinsProvider(cp, nil, DefaultOptions()), NewOptionalAnnotationClassesProvider(lib)}
}

func class(t *testing.T, p providers.SymbolProvider, id string) string {
	t.Helper()
	s, ok := p.ClassLike(sema.ParseClassId(id))
	if !ok {
		t.Fatalf("%s absent", id)
	}
	return RenderClass(s)
}

func contains(t *testing.T, text string, parts ...string) {
	t.Helper()
	for _, p := range parts {
		if !strings.Contains(text, p) {
			t.Errorf("missing %q in\n%s", p, text)
		}
	}
}

// Built-ins come from .kotlin_builtins (no class file), kotlin.Unit from its class file, and
// classes win over type aliases.
func TestProviderOrder(t *testing.T) {
	lib, all := stdlibProviders(t)
	if _, ok := lib.ClassLike(sema.ParseClassId("kotlin/collections/List")); ok {
		t.Error("kotlin.collections.List found in a class file")
	}
	contains(t, class(t, all, "kotlin/collections/List"),
		"public abstract interface kotlin/collections/List<out E> : R|kotlin/collections/Collection<E>| {\n",
		"public abstract operator fun get(index: R|kotlin/Int|): R|E|\n")
	unit, _ := all.ClassLike(sema.ParseClassId("kotlin/Unit"))
	if unit.Data().Origin.Kind != sema.OriginLibrary {
		t.Errorf("kotlin.Unit origin %v", unit.Data().Origin)
	}
	contains(t, class(t, all, "kotlin/collections/ArrayList"), "public final typealias kotlin/collections/ArrayList<E> = R|java/util/ArrayList<E>|\n")
}

// Enum classes get values/valueOf/entries, arrays get clone and Cloneable, Serializable is
// added to the classes Java sees as serializable.
func TestGeneratedMembers(t *testing.T) {
	_, all := stdlibProviders(t)
	contains(t, class(t, all, "kotlin/DeprecationLevel"),
		"public final static fun values(): R|kotlin/Array<kotlin/DeprecationLevel>|\n",
		"public final static fun valueOf(value: R|kotlin/String|): R|kotlin/DeprecationLevel|\n",
		"public final static val entries: R|kotlin/enums/EnumEntries<kotlin/DeprecationLevel>|\n")
	contains(t, class(t, all, "kotlin/IntArray"), "R|kotlin/Cloneable|", "public final override fun clone(): R|kotlin/IntArray|\n")
	contains(t, class(t, all, "kotlin/Pair"), "R|java/io/Serializable /* = kotlin/io/Serializable */|")
}

func TestContractsAndExtras(t *testing.T) {
	lib, _ := stdlibProviders(t)
	cs := lib.TopLevelCallables(nil, sema.ParseFqName("kotlin"), sema.NewName("require"))
	if len(cs) == 0 {
		t.Fatal("kotlin.require absent")
	}
	c := ContractOf(cs[0])
	if c == nil || c.Render() != "[returns(Wildcard) -> p0]" || c.Effects[0].Effect.Value != contract.Wildcard {
		t.Errorf("require contract: %+v", c)
	}
	e := CallableExtrasOf(cs[0])
	if e == nil || e.Container == nil || e.Container.FacadeInternalName != "kotlin/PreconditionsKt" || e.ReturnValueStatus != ReturnValueMustUse {
		t.Errorf("require extras: %+v", e)
	}
	result, ok := lib.ClassLike(sema.ParseClassId("kotlin/Result"))
	if !ok {
		t.Fatal("kotlin.Result absent")
	}
	if v := ClassExtrasOf(result).ValueClass; v == nil || v.Kind != ValueClassInline || v.UnderlyingPropertyName.String() != "value" {
		t.Errorf("Result value class: %+v", v)
	}
}

// Suspend function types are read with the continuation parameter folded back.
func TestSuspendFunctionTypes(t *testing.T) {
	_, all := stdlibProviders(t)
	contains(t, class(t, all, "kotlin/DeepRecursiveFunction"),
		"R|@ExtensionFunctionType kotlin/coroutines/SuspendFunction2<kotlin/DeepRecursiveScope<T, R>, T, R>|")
}

// A missing classpath entry is an error of the provider, not a panic or a silent success.
func TestUnreadableRootIsReported(t *testing.T) {
	cp := classpath.New([]string{filepath.Join(t.TempDir(), "missing.jar")}, classpath.DefaultOptions())
	lib := NewJvmLibraryProvider(cp, DefaultOptions(), nil)
	if _, ok := lib.ClassLike(sema.ParseClassId("a/B")); ok {
		t.Fatal("class found in a missing jar")
	}
	if len(lib.Errors()) == 0 {
		t.Error("missing root not reported")
	}
}
