package firjava

import "testing"

// NameUtils.getPackagePartClassNamePrefix (the file facade name without its Kt suffix).
func TestPackagePartClassNamePrefix(t *testing.T) {
	for in, want := range map[string]string{
		"main":     "Main",
		"fileName": "FileName",
		"1foo":     "_1foo",
		"1":        "_1",
		"":         "_",
		"my-file":  "My_file",
		"a.b":      "A_b",
		"_x":       "_x",
		"ölçü":     "Ölçü",
		"x١":       "X_",
	} {
		if got := PackagePartClassNamePrefix(in); got != want {
			t.Errorf("%q: %q, want %q", in, got, want)
		}
	}
}
