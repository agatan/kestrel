package lint

import (
	"slices"
	"strings"
	"testing"
)

// comparePaths orders like Rust's PathBuf: by the components of the path, where empty and "."
// components after the first do not count.
func TestComparePathsIsComponentWise(t *testing.T) {
	components := func(p string) []string {
		var out []string
		for i, c := range strings.Split(p, "/") {
			if i > 0 && (c == "" || c == ".") {
				continue
			}
			out = append(out, c)
		}
		return out
	}
	paths := []string{"", ".", "/", "a", "a/", "a//b", "a/./b", "a/b", "a/b/", "a-b", "a.b/c", "./a", "/a", "b", "ab", "a/b/c", "a/bc", "./", "..", "../a"}
	for _, a := range paths {
		for _, b := range paths {
			want := slices.Compare(components(a), components(b))
			if got := comparePaths(a, b); (got > 0) != (want > 0) || (got < 0) != (want < 0) {
				t.Errorf("comparePaths(%q, %q) = %d, want sign of %d", a, b, got, want)
			}
		}
	}
}
