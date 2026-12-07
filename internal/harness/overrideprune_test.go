package harness

import (
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/resolve/checkers"
	"github.com/agatan/kestrel/internal/resolve/resolver"
)

// notImplementedOverrideChecker looks only at the names a supertype can make reportable (Wave 3
// E3); with VerifyOverridePrune every pruned class is also checked over every name, and a
// difference panics. The fixture has what the pruning must keep: an intersection override in
// a supertype (an abstract class member and an interface default), Java package-private
// abstract members (invisible from another package), and members whose parameter types come
// from a type argument substituted through a generic middle class.
func TestOverridePruneMatchesFullScan(t *testing.T) {
	defer func(v bool) { checkers.VerifyOverridePrune = v }(checkers.VerifyOverridePrune)
	checkers.VerifyOverridePrune = true
	files := []resolver.MemoryFile{
		{Name: "p/a.kt", Text: `package p
abstract class ALeft { abstract fun foo() }
interface IRight { fun foo() {} }
abstract class CAbstract : ALeft(), IRight
class CDerived : CAbstract()
class CDerivedOk : CAbstract() { override fun foo() {} }

interface Gen<T> { fun take(t: T); fun keep(t: T) {} }
abstract class Mid<U> : Gen<U>
class Leaf : Mid<String>()
class LeafOk : Mid<Int>() { override fun take(t: Int) {} }
interface Twice<A, B> { fun pair(a: A, b: B) }
abstract class Half<X> : Twice<X, Int>
class Full : Half<String>()

class FromJava : j.JBase()
class FromJavaOk : j.JBase() { override fun open() {} }
`},
		{Name: "j/JBase.java", Text: `package j;
public abstract class JBase {
    abstract void hidden();
    public abstract void open();
}
`},
	}
	cp := callClasspath(t)
	for _, parallel := range []bool{false, true} {
		p, err := buildModule(cp, files)
		if err != nil {
			t.Fatal(err)
		}
		ds, err := analyzeModule(p, parallel)
		if err != nil {
			t.Fatal(err)
		}
		var got []string
		for _, d := range ds {
			got = append(got, d.Factory+" "+strings.Join(d.Args, " | "))
		}
		all := strings.Join(got, "\n")
		for _, want := range []string{
			"ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED Class 'CDerived'",
			"ABSTRACT_MEMBER_NOT_IMPLEMENTED Class 'Leaf'",
			"ABSTRACT_MEMBER_NOT_IMPLEMENTED Class 'Full'",
			"ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED Class 'FromJava'",
			"INVISIBLE_ABSTRACT_MEMBER_FROM_SUPER_ERROR FromJava",
		} {
			if !strings.Contains(all, want) {
				t.Errorf("parallel %v: no %q in\n%s", parallel, want, all)
			}
		}
		for _, ok := range []string{"'CDerivedOk'", "'LeafOk'", "'FromJavaOk'"} {
			if strings.Contains(all, "NOT_IMPLEMENTED Class "+ok) {
				t.Errorf("parallel %v: %s reported in\n%s", parallel, ok, all)
			}
		}
	}
}
