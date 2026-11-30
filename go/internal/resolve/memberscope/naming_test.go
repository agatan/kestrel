package memberscope

import (
	"slices"
	"testing"

	"github.com/agatan/ktrs/go/internal/sema"
)

func names(ns []sema.Name) []string {
	out := make([]string, len(ns))
	for i, n := range ns {
		out[i] = n.String()
	}
	return out
}

// The accessor naming conventions of propertiesConventionUtil.kt and JvmAbi.kt.
func TestAccessorNames(t *testing.T) {
	for _, c := range [][3]string{{"foo", "getFoo", "setFoo"}, {"isOpen", "isOpen", "setOpen"}, {"island", "getIsland", "setIsland"}, {"URL", "getURL", "setURL"}} {
		if g := GetterName(sema.NewName(c[0])); g != c[1] {
			t.Errorf("GetterName(%s) = %s, want %s", c[0], g, c[1])
		}
		if s := SetterName(sema.NewName(c[0])); s != c[2] {
			t.Errorf("SetterName(%s) = %s, want %s", c[0], s, c[2])
		}
	}
	for _, c := range [][2]string{{"URL", "url"}, {"URLs", "urLs"}, {"Foo", "foo"}, {"FOOBar", "fooBar"}, {"foo", "foo"}} {
		if d := DecapitalizeSmart(c[0]); d != c[1] {
			t.Errorf("DecapitalizeSmart(%s) = %s, want %s", c[0], d, c[1])
		}
	}
	if got := names(PossibleGetMethodNames(sema.NewName("isOpen"))); !slices.Equal(got, []string{"isOpen", "getIsOpen", "getISOpen"}) {
		t.Errorf("PossibleGetMethodNames(isOpen) = %v", got)
	}
	if got := names(PropertyNamesBySetMethodName(sema.NewName("setOpen"))); !slices.Equal(got, []string{"open", "isOpen"}) {
		t.Errorf("PropertyNamesBySetMethodName(setOpen) = %v", got)
	}
	if got := names(PropertyNamesCandidatesByAccessorName(sema.NewName("keySet"))); !slices.Equal(got, []string{"keys"}) {
		t.Errorf("PropertyNamesCandidatesByAccessorName(keySet) = %v", got)
	}
}
