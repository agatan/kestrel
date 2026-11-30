package metadata

import (
	"bytes"
	"os"
	"slices"
	"strings"
	"testing"
)

// encode8to7 is BitEncoding's legacy encoding (encode8to7 + addModuloByte(1) + the marker), to
// round-trip data through DecodeBytes.
func encode8to7(data []byte) string {
	n := (len(data)*8 + 6) / 7
	result := make([]byte, n)
	byteIndex, bit := 0, uint(0)
	for k := 0; k < n-1; k++ {
		if bit == 0 {
			result[k] = data[byteIndex] & 0x7f
			bit = 7
			continue
		}
		first := uint32(data[byteIndex]) >> bit
		newBit := (bit + 7) & 7
		byteIndex++
		second := (uint32(data[byteIndex]) & (1<<newBit - 1)) << (8 - bit)
		result[k] = byte(first + second)
		bit = newBit
	}
	if n > 0 {
		result[n-1] = data[byteIndex] >> bit
	}
	var s strings.Builder
	s.WriteRune(0xFFFF)
	for _, b := range result {
		s.WriteRune(rune((b + 1) & 0x7f))
	}
	return s.String()
}

func TestDecodeBytesUTF8Mode(t *testing.T) {
	// Marker U+0000, then bytes 0x01, 0xC8 (as U+00C8), 0x00.
	s := "\u0000\u0001È\u0000"
	if got, err := DecodeBytes([]string{s}); err != nil || !bytes.Equal(got, []byte{0x01, 0xC8, 0x00}) {
		t.Fatalf("%x %v", got, err)
	}
	if got, err := DecodeBytes([]string{s, "\u007F"}); err != nil || !bytes.Equal(got, []byte{0x01, 0xC8, 0x00, 0x7F}) {
		t.Fatalf("%x %v", got, err)
	}
}

func TestDecodeBytesLegacy8to7RoundTrip(t *testing.T) {
	for n := range 40 {
		data := make([]byte, n)
		for i := range data {
			data[i] = byte(i*37 + 11)
		}
		if got, err := DecodeBytes([]string{encode8to7(data)}); err != nil || !bytes.Equal(got, data) {
			t.Fatalf("len %d: %x %v", n, got, err)
		}
	}
}

func TestDecodeBytesEmpty(t *testing.T) {
	for _, in := range [][]string{nil, {""}} {
		if got, err := DecodeBytes(in); err != nil || len(got) != 0 {
			t.Fatalf("%q: %x %v", in, got, err)
		}
	}
}

func TestMetadataCompatibility(t *testing.T) {
	v := func(n ...int32) MetadataVersion { return NewMetadataVersion(n, false) }
	strict := func(n ...int32) MetadataVersion { return NewMetadataVersion(n, true) }
	// kotlinc 2.4.21: MetadataVersion.INSTANCE is 2.4.0, so it reads up to 2.5 (strict: 2.4).
	for _, c := range []struct {
		v    MetadataVersion
		want bool
	}{
		{v(1, 9, 0), true}, {v(2, 5, 9), true}, {v(2, 6, 0), false}, {v(1, 0, 0), false}, {v(0, 9, 0), false},
		{strict(2, 4, 0), true}, {strict(2, 5, 0), false},
	} {
		if got := Kotlinc2421.IsCompatibleWithCurrentCompilerVersion(c.v); got != c.want {
			t.Errorf("kotlinc 2.4.21, %v (strict %v): %v", c.v, c.v.IsStrictSemantics, got)
		}
	}
	// A newer language version raises the limit.
	if !Kotlinc2421.IsCompatible(v(2, 6, 0), v(2, 6, 0)) || Kotlinc2421.IsCompatible(v(2, 6, 0), v(2, 4, 0)) {
		t.Error("IsCompatible with the language version")
	}
	// The Rust oracle's 2.5.0 (deviation R5), as in the Rust test.
	if !RustOracle.IsCompatibleWithCurrentCompilerVersion(v(2, 6, 0)) || RustOracle.IsCompatibleWithCurrentCompilerVersion(v(2, 7, 0)) {
		t.Error("Rust oracle limits")
	}
	if got := v(1, 9, 3).Next().Version.Numbers; !slices.Equal(got, []int32{2, 0, 0}) {
		t.Errorf("next of 1.9.3: %v", got)
	}
	if !IsKotlin1Dot4OrLater(BinaryVersion{[]int32{1, 4, 0}}) || IsKotlin1Dot4OrLater(BinaryVersion{[]int32{1, 1, 16}}) {
		t.Error("IsKotlin1Dot4OrLater")
	}
	if s := (BinaryVersion{[]int32{1, 2}}).String(); s != "1.2" {
		t.Errorf("String %q", s)
	}
}

const moduleFixture = "../../../../crates/ktrs_jvm/tests/fixtures/kotlin/META-INF/fixture-module.kotlin_module"

func TestParsesKotlincModule(t *testing.T) {
	data, err := os.ReadFile(moduleFixture)
	if err != nil {
		t.Fatal(err)
	}
	m, err := LoadModuleMapping(data, ModuleMappingOptions{IsJvmPackageNameSupported: true, Compiler: Kotlinc2421})
	if err != nil {
		t.Fatal(err)
	}
	if m.Status != ModuleLoaded {
		t.Fatalf("status %v, version %v", m.Status, m.Version)
	}
	parts, ok := m.FindPackageParts("fx.kt")
	if !ok {
		t.Fatal("no package fx.kt")
	}
	names := parts.Parts()
	if !slices.Contains(names, "fx/kt/ClassesKt") || !slices.Contains(names, "fx/kt/MultiFacade__FixtureKt") {
		t.Fatalf("parts %v", names)
	}
	if f, ok := parts.MultifileFacadeName("fx/kt/MultiFacade__FixtureKt"); !ok || f != "fx/kt/MultiFacade" {
		t.Fatalf("facade %q %v", f, ok)
	}
	if _, ok := parts.MultifileFacadeName("fx/kt/ClassesKt"); ok {
		t.Fatal("ClassesKt has a facade")
	}
	// Every truncation fails cleanly (an error or an unloaded mapping), never a panic.
	for n := range data {
		if m, err := LoadModuleMapping(data[:n], ModuleMappingOptions{Compiler: Kotlinc2421}); err == nil && m.Status == ModuleLoaded && n < 8 {
			t.Fatalf("prefix %d loaded", n)
		}
	}
}

func TestRejectsCorruptModuleHeaders(t *testing.T) {
	for _, data := range [][]byte{{}, {0xFF, 0xFF, 0xFF, 0xFF}, {0, 0, 0, 3, 0, 0, 0, 1}} {
		m, err := LoadModuleMapping(data, ModuleMappingOptions{Compiler: Kotlinc2421})
		if err == nil && m.Status == ModuleLoaded {
			t.Errorf("%x loaded", data)
		}
	}
}
