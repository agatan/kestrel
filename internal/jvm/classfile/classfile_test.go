package classfile

import (
	"math/rand/v2"
	"runtime"
	"strings"
	"testing"
	"unicode/utf16"
)

// referenceModifiedUTF8 is the decoding by UTF-16 units (what a JVM String holds), with lone
// surrogates replaced as utf16.Decode does.
func referenceModifiedUTF8(b []byte) (string, bool) {
	units, ok := DecodeModifiedUTF8Units(b)
	if !ok {
		return "", false
	}
	return string(utf16.Decode(units)), true
}

func TestDecodeModifiedUTF8(t *testing.T) {
	for _, c := range []struct {
		in   []byte
		want string
		ok   bool
	}{
		{nil, "", true},
		{[]byte("plain/Name"), "plain/Name", true},
		{[]byte{0xC0, 0x80}, "\x00", true},                                         // NUL, two bytes
		{[]byte{0xC3, 0xA9}, "é", true},                                            // two bytes
		{[]byte{0xE2, 0x82, 0xAC}, "€", true},                                      // three bytes
		{[]byte{0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80}, "😀", true},                    // surrogate pair
		{[]byte{0xED, 0xA0, 0xBD, 'x'}, "�x", true},                                // lone high surrogate
		{[]byte{0xED, 0xB8, 0x80}, "�", true},                                      // lone low surrogate
		{[]byte{0xED, 0xB8, 0x80, 0xED, 0xA0, 0xBD}, "��", true},                   // reversed pair
		{[]byte{0x00}, "", false},                                                  // raw NUL
		{[]byte{0xF0, 0x9F, 0x98, 0x80}, "", false},                                // four-byte form
		{[]byte{0xC3}, "", false},                                                  // truncated
		{[]byte{0xE2, 0x82}, "", false},                                            // truncated
		{[]byte{0x80}, "", false},                                                  // continuation byte
		{[]byte{0xC1, 0x81}, "A", true},                                            // overlong, accepted like DataInput.readUTF
		{[]byte{0xED, 0xA0, 0xBD, 0xED, 0xB8}, "", false},                          // truncated low half
		{[]byte{'a', 0xC0, 0x80, 'b', 0xE2, 0x82, 0xAC}, "a\x00b€", true},          // mixed
		{[]byte{0xED, 0xA0, 0x80, 0xED, 0xB0, 0x80}, string(rune(0x10000)), true},  // lowest pair
		{[]byte{0xED, 0xAF, 0xBF, 0xED, 0xBF, 0xBF}, string(rune(0x10FFFF)), true}, // highest pair
	} {
		got, ok := DecodeModifiedUTF8(c.in)
		if got != c.want || ok != c.ok {
			t.Errorf("%x: %q %v, want %q %v", c.in, got, ok, c.want, c.ok)
		}
		if ref, rok := referenceModifiedUTF8(c.in); ref != got || rok != ok {
			t.Errorf("%x: reference %q %v", c.in, ref, rok)
		}
	}
	// Random sequences built from every kind of unit agree with the reference.
	r := rand.New(rand.NewPCG(3, 4))
	pieces := [][]byte{{'a'}, {0xC0, 0x80}, {0xC3, 0xA9}, {0xE2, 0x82, 0xAC}, {0xED, 0xA0, 0xBD}, {0xED, 0xB8, 0x80}, {0xED, 0xBF, 0xBF}, {0x80}, {0xC3}, {0xF5}}
	for range 20000 {
		var b []byte
		for range r.IntN(8) {
			b = append(b, pieces[r.IntN(len(pieces))]...)
		}
		got, ok := DecodeModifiedUTF8(b)
		if ref, rok := referenceModifiedUTF8(b); ref != got || rok != ok {
			t.Fatalf("%x: %q %v, reference %q %v", b, got, ok, ref, rok)
		}
	}
}

func TestSignatures(t *testing.T) {
	ms, err := ParseMethodSignature("<T:Ljava/lang/Object;>(TT;[ILjava/util/List<+TT;>;)Ljava/util/Map<TT;*>;^Ljava/io/IOException;")
	if err != nil {
		t.Fatal(err)
	}
	if len(ms.TypeParameters) != 1 || len(ms.Parameters) != 3 || !ms.ReturnType.Set || len(ms.Throws) != 1 {
		t.Fatalf("%+v", ms)
	}
	if ms.Parameters[0].Kind != JTTypeVariable || ms.Parameters[1].Kind != JTArray || ms.Parameters[2].Kind != JTClass {
		t.Fatalf("parameter kinds %+v", ms.Parameters)
	}
	if ms, err := ParseMethodSignature("()V"); err != nil || ms.ReturnType.Set {
		t.Fatalf("void: %+v %v", ms, err)
	}
	cs, err := ParseClassSignature("<K:Ljava/lang/Object;V::Ljava/lang/Comparable<TV;>;>Ljava/lang/Object;Ljava/util/Map<TK;TV;>;")
	if err != nil || len(cs.TypeParameters) != 2 {
		t.Fatalf("%+v %v", cs, err)
	}
	at, err := ParseFieldSignature("[[I")
	if err != nil || at.Kind != JTArray || at.Elem.Kind != JTArray || at.Elem.Elem.Kind != JTBase {
		t.Fatalf("[[I: %+v %v", at, err)
	}
	if _, err := ParseFieldSignature(strings.Repeat("[", 255) + "I"); err != nil {
		t.Errorf("255 dimensions: %v", err)
	}
	if _, err := ParseFieldSignature(strings.Repeat("[", 256) + "I"); err == nil {
		t.Error("256 array dimensions parsed")
	}
	for _, bad := range []string{"", "(", "(I", "()", "(Q)V", "()Ljava/lang/Object", "<>()V", "()V^"} {
		if _, err := ParseMethodSignature(bad); err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
}

// A forged element count allocates no more than the data could hold.
func TestForgedCountsDoNotAllocate(t *testing.T) {
	var cp ConstantPool
	var m0, m1 runtime.MemStats
	runtime.GC()
	runtime.ReadMemStats(&m0)
	r := reader{data: []byte{'[', 0xFF, 0xFF}}
	if _, err := parseElementValue(&r, &cp, 0); err == nil {
		t.Fatal("truncated array accepted")
	}
	runtime.ReadMemStats(&m1)
	if d := m1.TotalAlloc - m0.TotalAlloc; d > 64<<10 {
		t.Fatalf("allocated %d bytes for a 3-byte input", d)
	}
}
