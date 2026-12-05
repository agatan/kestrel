package lint

import (
	"strings"
	"testing"
)

func TestJavaRegexUsesRE2WhenItCompiles(t *testing.T) {
	r, err := NewJavaRegex(`[a-z]+\d`)
	if err != nil {
		t.Fatal(err)
	}
	if r.find == nil || r.findBT != nil {
		t.Fatalf("not compiled with RE2: %+v", r)
	}
	if s, e, ok := r.Find("AB abc1"); !ok || s != 3 || e != 7 {
		t.Errorf("Find: %d %d %v", s, e, ok)
	}
	if !r.Matches("abc1") || r.Matches("abc1x") || !r.ContainsMatchIn("x abc1x") {
		t.Error("Matches/ContainsMatchIn")
	}
}

func TestJavaRegexFallsBackForLookaround(t *testing.T) {
	// A TODO not followed by a ticket reference, and a word preceded by '@'.
	r, err := NewJavaRegex(`TODO(?!\(#\d+\))`)
	if err != nil {
		t.Fatal(err)
	}
	if r.findBT == nil {
		t.Fatal("lookahead compiled with RE2")
	}
	if r.ContainsMatchIn("// TODO(#12) later") || !r.ContainsMatchIn("// TODO later") {
		t.Error("negative lookahead")
	}
	pos, err := NewJavaRegex(`foo(?=bar)`)
	if err != nil {
		t.Fatal(err)
	}
	// Byte offsets after a multi-byte character.
	if s, e, ok := pos.Find("é foobar"); !ok || s != 3 || e != 6 {
		t.Errorf("lookahead Find: %d %d %v", s, e, ok)
	}
	if pos.Matches("foobar") || pos.ContainsMatchIn("foobaz") {
		t.Error("lookahead Matches/ContainsMatchIn")
	}
	behind, err := NewJavaRegex(`(?<=@)\w+`)
	if err != nil {
		t.Fatal(err)
	}
	if s, e, ok := behind.Find("a @b"); !ok || s != 3 || e != 4 {
		t.Errorf("lookbehind Find: %d %d %v", s, e, ok)
	}
}

func TestJavaRegexPossessiveQuantifiers(t *testing.T) {
	// Possessive: a++ never gives back, so "a++a" cannot match a run of a's.
	r, err := NewJavaRegex(`a++a`)
	if err != nil {
		t.Fatal(err)
	}
	if r.ContainsMatchIn("aaaa") {
		t.Error("a++a matched")
	}
	star, err := NewJavaRegex(`"[^"]*+"`)
	if err != nil {
		t.Fatal(err)
	}
	if !star.Matches(`"quoted"`) || star.Matches(`"open`) {
		t.Error("*+")
	}
	opt, err := NewJavaRegex(`x?+y`)
	if err != nil {
		t.Fatal(err)
	}
	if !opt.Matches("xy") || !opt.Matches("y") {
		t.Error("?+")
	}
}

func TestJavaRegexInvalidPatternIsATypedError(t *testing.T) {
	_, err := NewJavaRegex(`(unclosed`)
	if _, ok := err.(*InvalidRegexError); !ok {
		t.Fatalf("%T %v", err, err)
	}
}

// ForbiddenComment with a lookahead (a common detekt configuration) runs instead of failing,
// and a pattern no engine compiles skips the rule with a warning.
func TestForbiddenCommentJavaRegexes(t *testing.T) {
	settings := "    comments:\n      - value: 'TODO(?!\\(#\\d+\\))'\n        reason: 'reference a ticket'\n"
	code := "// TODO(#1) fine\n// TODO missing\nval x = 1\n"
	got := lintCode(t, "ForbiddenComment", settings, code)
	if len(got) != 1 || got[0].Line != 2 || got[0].Message != "reference a ticket" {
		t.Errorf("%+v", got)
	}
	possessive := "    comments:\n      - 'FIXME:++'\n"
	if got := lintCode(t, "ForbiddenComment", possessive, "// FIXME: x\n"); len(got) != 1 {
		t.Errorf("possessive: %+v", got)
	}
	cfg, err := ParseConfig("style:\n  ForbiddenComment:\n    active: true\n    comments:\n      - '(?<x'\n")
	if err != nil {
		t.Fatal(err)
	}
	e, err := NewEngine(Providers(), cfg, "")
	if err != nil {
		t.Fatal(err)
	}
	if len(e.Warnings) != 1 || !strings.Contains(e.Warnings[0], "ForbiddenComment") || !strings.Contains(e.Warnings[0], "skipped") {
		t.Errorf("warnings: %v", e.Warnings)
	}
	issues, err := e.LintFiles([]Source{{Path: "A.kt", Text: []byte("// TODO: x\n")}})
	if err != nil {
		t.Fatal(err)
	}
	for _, i := range issues {
		if i.Rule == "ForbiddenComment" {
			t.Errorf("skipped rule reported: %+v", i)
		}
	}
}

// The backtracking engine reads \w, \d and \s as Java's default ASCII classes (also inside
// character classes), not as .NET's Unicode ones; lookaround and possessive syntax still work
// with inline flags.
func TestJavaRegexFallbackUsesJavaASCIIClasses(t *testing.T) {
	for _, c := range []struct {
		pattern, input string
		matches        bool
	}{
		{`\w+(?=!)`, "é!", false},
		{`\w+(?=!)`, "e!", true},
		{`[\w]++(?=!)`, "é!", false},
		{`\d(?=x)`, "٣x", false}, // ARABIC-INDIC DIGIT THREE
		{`\d(?=x)`, "3x", true},
		{`a\s(?=b)`, "a b", false},
		{`a\s(?=b)`, "a b", true},
		{`(?i)foo(?=BAR)`, "FOObar", true},
		{`(?u)foo(?=bar)`, "foobar", true},
	} {
		r, err := NewJavaRegex(c.pattern)
		if err != nil {
			t.Fatalf("%s: %v", c.pattern, err)
		}
		if r.findBT == nil {
			t.Fatalf("%s: not on the backtracking path", c.pattern)
		}
		if got := r.ContainsMatchIn(c.input); got != c.matches {
			t.Errorf("%s on %q: %v", c.pattern, c.input, got)
		}
	}
}

// A catastrophic backtracking match is aborted at the bounds, counts as no match and is
// reported instead of hanging or panicking.
func TestJavaRegexAbortedMatchIsNoMatchAndReported(t *testing.T) {
	TakeRegexMatchFailures()
	r, err := NewJavaRegex(`(a+)+(?=b)c`)
	if err != nil {
		t.Fatal(err)
	}
	if r.ContainsMatchIn(strings.Repeat("a", 5000) + "!") {
		t.Error("matched")
	}
	got := TakeRegexMatchFailures()
	if len(got) != 1 || !strings.Contains(got[0], "(a+)+(?=b)c") {
		t.Errorf("failures: %v", got)
	}
	if again := TakeRegexMatchFailures(); len(again) != 0 {
		t.Errorf("not drained: %v", again)
	}
}
