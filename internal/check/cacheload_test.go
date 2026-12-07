package check

import (
	"fmt"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/lint"
)

// Cache files that parse as JSON but are not what this format writes are a clean miss: the
// whole file is ignored with a warning (a corrupted value), or silently (another format), and
// a well-formed file loads.
func TestLoadStoreRejectsMalformedCacheFiles(t *testing.T) {
	k := func(b byte) string { return Key{b}.String() }
	inputs := fmt.Sprintf(`{"environment":%q,"settings":%q,"classpath":%q,"sources":%q,"exports":%q,"upstream":%q}`, k(1), k(2), k(3), k(4), k(5), k(6))
	session := func(name, in, report string) string {
		return fmt.Sprintf(`{"format":%q,"sessions":[{"name":%q,"inputs":%s,"report":%s}]}`, cacheFormat, name, in, report)
	}
	lintEntry := func(key, result string) string {
		return fmt.Sprintf(`{"format":%q,"files":[{"key":%q,"lint":%s}]}`, cacheFormat, key, result)
	}
	filesRows := func(rows string) string { return fmt.Sprintf(`{"format":%q,"files":%s}`, cacheFormat, rows) }
	const report = `{"diagnostics":[{"path":"A.kt","range":[1,2],"factory":"F"}],"skipped":0,"failures":null,"incomplete":false}`
	const issue = `{"issues":[{"Rule":"R","Path":"A.kt"}]}`
	cases := []struct {
		name, file, text string
		warns, loads     bool
	}{
		{"types ok", "types.json", session("s", inputs, report), false, true},
		{"types other format", "types.json", `{"format":"old","sessions":[{"name":"s"}]}`, false, false},
		{"types no format", "types.json", `{}`, false, false},
		{"types not an object", "types.json", `[1,2]`, true, false},
		{"types no name", "types.json", session("", inputs, report), true, false},
		{"types no report", "types.json", session("s", inputs, "null"), true, false},
		{"types no inputs", "types.json", session("s", "{}", report), true, false},
		{"types empty report", "types.json", session("s", inputs, "{}"), true, false},
		{"types partial report", "types.json", session("s", inputs, `{"diagnostics":[]}`), true, false},
		{"types empty session", "types.json", fmt.Sprintf(`{"format":%q,"sessions":[{}]}`, cacheFormat), true, false},
		{"types partial inputs", "types.json", session("s", fmt.Sprintf(`{"environment":%q}`, k(1)), report), true, false},
		{"types bad key", "types.json", session("s", `{"environment":"zz"}`, report), true, false},
		{"types bad range", "types.json", session("s", inputs, `{"diagnostics":[{"path":"A.kt","range":[5,2]}],"skipped":0,"failures":null,"incomplete":false}`), true, false},
		{"types sessions not a list", "types.json", fmt.Sprintf(`{"format":%q,"sessions":{"a":1}}`, cacheFormat), true, false},
		{"lint ok", "lint.json", lintEntry(k(1), issue), false, true},
		{"lint bad key", "lint.json", lintEntry("x", issue), true, false},
		{"lint no result", "lint.json", lintEntry(k(1), "null"), true, false},
		{"lint empty result", "lint.json", lintEntry(k(1), "{}"), true, false},
		{"lint entry without result", "lint.json", fmt.Sprintf(`{"format":%q,"files":[{"key":%q}]}`, cacheFormat, k(1)), true, false},
		{"lint empty entry", "lint.json", fmt.Sprintf(`{"format":%q,"files":[{}]}`, cacheFormat), true, false},
		{"lint issue without rule", "lint.json", lintEntry(k(1), `{"issues":[{"Path":"A.kt"}]}`), true, false},
		{"lint bad edit", "lint.json", lintEntry(k(1), `{"issues":[{"Rule":"R","Path":"A.kt","Edits":[{"Start":9,"End":1}]}]}`), true, false},
		{"lint bad fact", "lint.json", lintEntry(k(1), `{"issues":[],"facts":[{"Rule":"R"}]}`), true, false},
		{"files ok", "files.json", filesRows(fmt.Sprintf(`[["A.kt",%q,%q]]`, k(0), k(1))), false, true},
		{"files short row", "files.json", filesRows(`[["A.kt"]]`), true, false},
		{"files no path", "files.json", filesRows(fmt.Sprintf(`[["",%q,%q]]`, k(1), k(2))), true, false},
		{"files zero content", "files.json", filesRows(fmt.Sprintf(`[["A.kt",%q,%q]]`, k(1), k(0))), true, false},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			dir := t.TempDir()
			writeTree(t, dir, map[string]string{"build/kestrel/cache/" + c.file: c.text})
			var warnings []string
			s := loadStore(dir, func(w string) { warnings = append(warnings, w) })
			loaded := len(s.sessions) + len(s.lint) + len(s.files) + len(s.binaries) + len(s.abi)
			if (len(warnings) > 0) != c.warns || (loaded > 0) != c.loads {
				t.Fatalf("warnings %q, %d entries loaded; want warning %v, loaded %v", warnings, loaded, c.warns, c.loads)
			}
			for _, w := range warnings {
				if !strings.Contains(w, c.file) {
					t.Errorf("warning does not name %s: %s", c.file, w)
				}
			}
		})
	}
}

// What the store writes, it loads back.
func TestStoreRoundTrip(t *testing.T) {
	dir := t.TempDir()
	s := loadStore(dir, func(w string) { t.Errorf("warning: %s", w) })
	in := sessionInputs{Key{1}, Key{2}, Key{3}, Key{4}, Key{5}, Key{6}}
	if err := s.saveTypes([]typesSession{{Name: "s", Inputs: in, Report: &SessionReport{Diagnostics: []ReportedDiagnostic{{Path: "A.kt", Range: [2]uint32{1, 2}}}}}}); err != nil {
		t.Fatal(err)
	}
	if err := s.saveLint(map[Key]*fileLint{{7}: {Issues: []lint.Issue{{Rule: "R", Path: "A.kt"}}}}); err != nil {
		t.Fatal(err)
	}
	c := &contents{keys: map[string]Key{"A.kt": {8}}, abi: map[string]Key{"A.kt": {9}}, known: map[string]knownFile{"A.kt": {Key{}, Key{8}}}}
	if err := s.saveFiles(c, &binaries{known: map[string]knownFile{"a.jar": {Key{10}, Key{11}}}}, true); err != nil {
		t.Fatal(err)
	}
	r := loadStore(dir, func(w string) { t.Errorf("warning: %s", w) })
	if r.sessions["s"].inputs != in || r.lint[Key{7}] == nil || r.files["A.kt"].content != (Key{8}) || r.binaries["a.jar"].content != (Key{11}) || r.abi[Key{8}] != (Key{9}) {
		t.Fatalf("round trip lost entries: %+v", r)
	}
}
