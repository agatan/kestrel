package syntax

import (
	"strings"
	"testing"
	"time"
)

func kinds(s string) []TokenKind {
	var out []TokenKind
	for _, t := range Lex(s).Tokens {
		out = append(out, t.Kind)
	}
	return out
}

func TestBasicTokens(t *testing.T) {
	got := kinds(`a.b(1L, 2.0f, 0x1p3, 'c', "s\"") -> x::y ... >>= @`)
	want := []TokenKind{TIdentifier, TDot, TIdentifier, TLParen, TLongLiteral, TComma, TFloatLiteral, TComma, TDoubleLiteral, TComma,
		TCharLiteral, TComma, TStringLiteral, TRParen, TArrow, TIdentifier, TColonColon, TIdentifier, TEllipsis, TGt, TGt, TEq, TAt, TEof}
	if len(got) != len(want) {
		t.Fatalf("%v", got)
	}
	for i := range got {
		if got[i] != want[i] {
			t.Fatalf("token %d: %v, want %v", i, got[i], want[i])
		}
	}
}

func TestTextBlocksAndComments(t *testing.T) {
	l := Lex("/** @Deprecated use x */ class /* } */ A { String s = \"\"\"\n  }\"\n  \"\"\"; // }\n}")
	if len(l.Errors) > 0 || !l.Tokens[0].DeprecatedDoc || l.Tokens[1].DeprecatedDoc {
		t.Fatalf("%+v", l)
	}
	n := 0
	for _, tk := range l.Tokens {
		if tk.Kind == TRBrace {
			n++
		}
	}
	if n != 1 {
		t.Errorf("%d closing braces", n)
	}
}

func TestUnicodeEscapes(t *testing.T) {
	for in, want := range map[string]string{"a\\u0041b": "aAb", "\\\\u0041": "\\\\u0041", "\\uuuu0041": "A", "\\uD83D\\uDE00": "\U0001F600", "\\uD83D": "\\ud83d"} {
		if got, errs, ok := TranslateUnicodeEscapes(in); !ok || got != want || len(errs) > 0 {
			t.Errorf("%q: %q %v %v", in, got, errs, ok)
		}
	}
	// What javac 21 reads (checked by compiling each): an escaped backslash counts in the
	// run of backslashes but does not stop the next `\u` from being an escape.
	for in, want := range map[string]string{
		`\u005c\u005a`:   `\Z`,
		`\u005c\\u0041`:  `\\A`,
		`\\\u005c\u0041`: `\\\A`,
		`\u005c\u005c`:   `\\`,
	} {
		if got, errs, ok := TranslateUnicodeEscapes(in); !ok || got != want || len(errs) > 0 {
			t.Errorf("%s: %s %v %v", in, got, errs, ok)
		}
	}
	for _, in := range []string{"// \\uZZZZ\n", "/* \\u12 */", "\\u"} {
		if _, errs, _ := TranslateUnicodeEscapes(in); len(errs) != 1 {
			t.Errorf("%q: malformed escape not reported: %v", in, errs)
		}
	}
	if _, _, ok := TranslateUnicodeEscapes("plain"); ok {
		t.Error("plain text translated")
	}
}

func TestAdjacency(t *testing.T) {
	var gts []Token
	for _, tk := range Lex("a >> b > >c").Tokens {
		if tk.Kind == TGt {
			gts = append(gts, tk)
		}
	}
	if !gts[0].AdjacentToNext || gts[2].AdjacentToNext {
		t.Errorf("%+v", gts)
	}
}

func TestLexerNeverPanicsOnGarbage(t *testing.T) {
	for _, s := range []string{"'", "\"", "\"\"\"", "/*", "0x", "1e", "1.e+", "\x00\x7fé€", "\\u12", "'\\", "0b_"} {
		Lex(s)
	}
}

func parseOK(t *testing.T, src string) *CompilationUnit {
	t.Helper()
	u := ParseCompilationUnit(src)
	if len(u.Errors) > 0 {
		t.Fatalf("%v", u.Errors)
	}
	return u
}

func TestModuleDeclaration(t *testing.T) {
	u := parseOK(t, "@Deprecated open module com.example.app {\n  requires transitive java.naming;\n  requires static transitive;\n  requires kotlin.stdlib;\n  exports com.example.api;\n  exports com.example.impl to com.example.test, other;\n  opens com.example.impl;\n  uses com.example.Spi;\n  provides com.example.Spi with com.example.impl.SpiImpl;\n}\n")
	m := u.Module
	if m == nil || m.Name != "com.example.app" || !m.IsOpen || len(u.Types) != 0 {
		t.Fatalf("%+v", m)
	}
	want := []ModuleRequires{{"java.naming", true, false}, {"transitive", false, true}, {"kotlin.stdlib", false, false}}
	if len(m.Requires) != 3 || m.Requires[0] != want[0] || m.Requires[1] != want[1] || m.Requires[2] != want[2] {
		t.Errorf("%+v", m.Requires)
	}
	if len(m.Exports) != 2 || m.Exports[0].Package != "com.example.api" || len(m.Exports[1].To) != 2 || m.Exports[1].To[1] != "other" {
		t.Errorf("%+v", m.Exports)
	}
}

func TestDeclarations(t *testing.T) {
	u := parseOK(t, `
            @Deprecated package a.b;
            import java.util.*;
            import static java.lang.Math.max;
            /** @deprecated */
            public sealed interface Shape<T extends Comparable<? super T> & java.io.Serializable> permits Circle, Square {
                int X = 1 << 2 + 3, Y[] = {1, 2};
                default <U> java.util.Map.Entry<U, T>[] m(final @A int @B ... xs) throws Exception { return null; }
            }
            record Circle(int r, String... names) implements Shape<Integer> {
                Circle { if (r < 0) throw new IllegalArgumentException("}"); }
                static String s = """
                    text } block
                    """;
            }
            enum E { A(1) { void f() {} }, @Deprecated B; E(int x) {} E() {} }
            @interface Anno { int[] value() default {1, 2}; Class<?> k() default int[].class; E e() default E.A; }
            non-sealed class Square implements Shape<Integer> { class Inner {} static { int x = 1; } }
            `)
	if len(u.Types) != 5 {
		t.Fatalf("%d types", len(u.Types))
	}
	shape := u.Types[0]
	if !shape.Modifiers.DeprecatedDoc || !shape.Modifiers.Has(ModSealed) || len(shape.Permits) != 2 || len(shape.TypeParameters[0].Bounds) != 2 {
		t.Errorf("shape %+v", shape)
	}
	fields := 0
	for _, m := range shape.Members {
		if m.Field != nil {
			fields++
		}
	}
	if m := shape.Members[2].Method; fields != 2 || m == nil || !m.Modifiers.Has(ModDefault) || !m.Parameters[0].IsVarargs {
		t.Errorf("shape members %+v", shape.Members)
	}
	circle := u.Types[1]
	if circle.Kind != DeclRecord || len(circle.RecordComponents) != 2 || circle.Members[0].Method == nil || !circle.Members[0].Method.IsCompactConstructor {
		t.Errorf("circle %+v", circle)
	}
	constants := 0
	for _, m := range u.Types[2].Members {
		if m.EnumConstant != nil {
			constants++
		}
	}
	if constants != 2 {
		t.Errorf("%d enum constants", constants)
	}
	anno := u.Types[3]
	for _, m := range anno.Members {
		if anno.Kind != DeclAnnotation || m.Method == nil || m.Method.DefaultValue == nil {
			t.Errorf("annotation member %+v", m)
		}
	}
	if !u.Types[4].Modifiers.Has(ModNonSealed) {
		t.Error("non-sealed")
	}
}

func TestExpressions(t *testing.T) {
	u := parseOK(t, "class A { int a = (int) 1L + (short) -2; Object o = (Runnable) () -> {}; boolean b = x instanceof String s && y > z >> 1; "+
		"int c = a < b ? 1 : 2; String s = A.class.getName() + new int[]{1}.length; Object l = x -> x + 1; Comparable<String> q = String::compareTo; "+
		"int[][] arr = {{1}, {}}; int sw = switch (a) { case 1 -> 2; default -> { yield 3; } }; Object g = Foo.<T>bar(); }")
	if len(u.Types[0].Members) != 10 || u.Types[0].Members[0].Field.Initializer.Kind != EBinary {
		t.Fatalf("%+v", u.Types[0].Members)
	}
}

func TestRecoversFromErrors(t *testing.T) {
	for _, src := range []string{"class A { int x = ; void f() { } }", "class A { void f( { } int y; }", "class A { @ }", "class { }",
		"class A extends { }", "class A { int[] x = {1, 2; }", "}}}} class A {}", "class A { ) ( ] [ }", "enum E { A, B C; }", "import ;",
		"class A { int a = ((((((1)))))); }"} {
		ParseCompilationUnit(src)
	}
	deep := "class A { int a = "
	for range 5000 {
		deep += "("
	}
	deep += "1"
	for range 5000 {
		deep += ")"
	}
	if u := ParseCompilationUnit(deep + "; }"); len(u.Errors) == 0 {
		t.Error("deep nesting accepted")
	}
}

func TestDeepTypesAndClassesAreBounded(t *testing.T) {
	const n = 100000
	types := "class A { " + strings.Repeat("List<", n) + "X" + strings.Repeat(">", n) + " f; }"
	classes := strings.Repeat("class A { ", n) + strings.Repeat("}", n)
	for name, src := range map[string]string{"types": types, "classes": classes} {
		u := ParseCompilationUnit(src)
		if len(u.Errors) == 0 || !strings.Contains(u.Errors[0].Message, "nesting too deep") {
			t.Errorf("%s: %d levels accepted: %v", name, n, u.Errors)
		}
	}
}

// Every `(` scanned for a lambda arrow walked the stack of openers at each stray closer.
func TestStrayClosersAreLinear(t *testing.T) {
	src := "class A { int x = (" + strings.Repeat("[", 200000) + strings.Repeat("}", 200000)
	start := time.Now()
	ParseCompilationUnit(src)
	if d := time.Since(start); d > time.Second {
		t.Errorf("stray closers took %v", d)
	}
}
