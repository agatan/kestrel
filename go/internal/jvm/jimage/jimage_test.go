package jimage

import (
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/agatan/ktrs/go/internal/jvm/classfile"
)

// localJDKModules is the image of JAVA_HOME or the Homebrew JDK 21; tests skip without one.
func localJDKModules(t testing.TB) string {
	for _, home := range []string{os.Getenv("JAVA_HOME"), "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"} {
		if home == "" {
			continue
		}
		p := filepath.Join(home, "lib/modules")
		if _, err := os.Stat(p); err == nil {
			return p
		}
	}
	t.Skip("no JDK image found (set JAVA_HOME)")
	return ""
}

func TestHashIsFNVLike(t *testing.T) {
	if got := hash("", hashMultiplier); got != hashMultiplier&0x7FFFFFFF {
		t.Errorf("empty: %x", got)
	}
	if got := hash("a", hashMultiplier); got != (hashMultiplier*hashMultiplier^0x61)&0x7FFFFFFF {
		t.Errorf("a: %x", got)
	}
}

// The hash is over modified UTF-8 per UTF-16 char, like ImageStringsReader.unmaskedHash.
func TestHashModifiedUTF8(t *testing.T) {
	ref := func(bs ...byte) uint32 {
		h := uint32(hashMultiplier)
		for _, b := range bs {
			h = h*hashMultiplier ^ uint32(b)
		}
		return h & 0x7FFFFFFF
	}
	if got, want := hash("a\x00", hashMultiplier), ref('a', 0xC0, 0x80); got != want {
		t.Errorf("NUL: %x, want %x", got, want)
	}
	// U+1F600 is D83D DE00 in UTF-16: two 3-byte sequences, not the 4-byte UTF-8 form.
	if got, want := hash("\U0001F600", hashMultiplier), ref(0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80); got != want {
		t.Errorf("supplementary: %x, want %x", got, want)
	}
	if got, want := hash("é", hashMultiplier), ref(0xC3, 0xA9); got != want {
		t.Errorf("BMP: %x, want %x", got, want)
	}
}

func TestReadsLocalJDK(t *testing.T) {
	im, err := Open(localJDKModules(t))
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if err := im.Close(); err != nil {
			t.Fatal(err)
		}
	}()
	if !slices.Contains(im.Modules(), "java.base") {
		t.Fatal("no java.base")
	}
	for pkg, want := range map[string]string{"java/lang": "java.base", "java/sql": "java.sql"} {
		if got, ok := im.PackageModule(pkg); !ok || got != want {
			t.Errorf("%s: %q %v", pkg, got, ok)
		}
	}
	loc, ok, err := im.FindLocation("/java.base/java/lang/String.class")
	if err != nil || !ok {
		t.Fatal(ok, err)
	}
	data, err := im.ReadLocation(loc)
	if err != nil {
		t.Fatal(err)
	}
	class, err := classfile.Parse(data)
	if err != nil || class.ThisClass != "java/lang/String" {
		t.Fatalf("%v %v", class.ThisClass, err)
	}
	if _, ok, err := im.FindLocation("/java.base/java/lang/Nope.class"); ok || err != nil {
		t.Fatal(ok, err)
	}
	if _, ok := im.Index().Find("java/lang/Object.class"); !ok {
		t.Fatal("index misses java/lang/Object.class")
	}
	base, err := im.ModuleDescriptor("java.base")
	if err != nil || base == nil || base.Name != "java.base" {
		t.Fatal(base, err)
	}
	if !base.ExportsPackage("java/lang", "") || base.ExportsPackage("jdk/internal/misc", "") {
		t.Error("java.base exports")
	}
	if !base.ExportsPackage("jdk/internal/misc", "java.logging") && !base.ExportsPackage("jdk/internal/misc", "jdk.unsupported") {
		t.Error("qualified export of jdk/internal/misc")
	}
	for pkg, want := range map[string][2]bool{"java/util": {true, true}, "sun/nio/ch": {false, true}, "no/such": {false, false}} {
		exported, ok, err := im.IsPackageExported(pkg, "")
		if err != nil || exported != want[0] || ok != want[1] {
			t.Errorf("%s: %v %v %v", pkg, exported, ok, err)
		}
	}
	sql, err := im.ModuleDescriptor("java.sql")
	if err != nil || sql == nil || !slices.ContainsFunc(sql.Requires, func(r classfile.ModuleRequires) bool { return r.Module == "java.base" }) {
		t.Fatal(sql, err)
	}
}

// Arbitrary bytes never panic the image reader.
func FuzzImage(f *testing.F) {
	if p := os.Getenv("JAVA_HOME"); p != "" {
		if data, err := os.ReadFile(filepath.Join(p, "lib/modules")); err == nil {
			f.Add(data[:min(len(data), 1<<16)])
		}
	}
	f.Add([]byte{0xDA, 0xDA, 0xFE, 0xCA, 0, 0, 1, 0})
	f.Fuzz(func(t *testing.T, data []byte) {
		im := &Image{path: "fuzz"}
		if err := im.init(data); err != nil {
			return
		}
		im.Index().Files(func(name string, payload uint32) bool {
			_, _ = im.ReadLocation(payload)
			return true
		})
	})
}
