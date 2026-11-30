package rsdebug

import (
	"math"
	"testing"
)

// The expected texts are rustc 1.95's `{:?}` output.
func TestQuotedMatchesRust(t *testing.T) {
	var s []rune
	for c := rune(0x80); c < 0x100; c++ {
		s = append(s, c)
	}
	s = append(s, 0x300, 0x200b, 0x2028, 0xfeff, 0xfffd, 0xffff, 0x378, 0x1f600, 0xe000, 0x3000, 0x2000, 0x180e)
	want := `"\u{80}\u{81}\u{82}\u{83}\u{84}\u{85}\u{86}\u{87}\u{88}\u{89}\u{8a}\u{8b}\u{8c}\u{8d}\u{8e}\u{8f}\u{90}\u{91}\u{92}\u{93}\u{94}\u{95}\u{96}\u{97}\u{98}\u{99}\u{9a}\u{9b}\u{9c}\u{9d}\u{9e}\u{9f}\u{a0}¡¢£¤¥¦§¨©ª«¬\u{ad}®¯°±²³´µ¶·¸¹º»¼½¾¿ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖ×ØÙÚÛÜÝÞßàáâãäåæçèéêëìíîïðñòóôõö÷øùúûüýþÿ\u{300}\u{200b}\u{2028}\u{feff}�\u{ffff}\u{378}😀\u{e000}\u{3000}\u{2000}\u{180e}"`
	if got := string(AppendQuoted(nil, string(s))); got != want {
		t.Fatalf("got  %s\nwant %s", got, want)
	}
	if got := string(AppendQuoted(nil, "a\"b\\c\n\t\r\x00\x1b'")); got != `"a\"b\\c\n\t\r\0\u{1b}'"` {
		t.Fatalf("got %s", got)
	}
}

func TestFloatsMatchRust(t *testing.T) {
	cases := []struct {
		f    float64
		bits int
		want string
	}{{1, 32, "1.0"}, {1e16, 64, "1e16"}, {1e-5, 64, "1e-5"}, {0.1, 32, "0.1"}, {123456789, 64, "123456789.0"},
		{math.Copysign(0, -1), 64, "-0.0"}, {float64(float32(3.4028235e38)), 32, "3.4028235e38"}, {1e15, 64, "1000000000000000.0"}, {0.0001, 64, "0.0001"}}
	for _, c := range cases {
		if got := string(AppendFloat(nil, c.f, c.bits)); got != c.want {
			t.Errorf("%v: got %s, want %s", c.f, got, c.want)
		}
	}
}

type inner struct {
	A Opt[int32] `rs:"a"`
	B []string
}

type outer struct {
	X  *inner
	Y  inner `rs:"y"`
	Hd int   `rs:"-"`
}

func TestStructs(t *testing.T) {
	got := Sprint(outer{X: &inner{A: Some[int32](3)}, Y: inner{B: []string{"q"}}})
	want := `outer { x: Some(inner { a: Some(3), b: [] }), y: inner { a: None, b: ["q"] } }`
	if got != want {
		t.Fatalf("got  %s\nwant %s", got, want)
	}
}
