package lint

import (
	"os"
	"path/filepath"
	"slices"
	"testing"
)

func TestCustomRulesFiles(t *testing.T) {
	root := t.TempDir()
	touch := func(names ...string) {
		t.Helper()
		for _, n := range names {
			p := filepath.Join(root, n)
			if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(p, nil, 0o644); err != nil {
				t.Fatal(err)
			}
		}
	}
	rootConfig, nested := filepath.Join(root, "detekt.yml"), filepath.Join(root, "config/detekt.yml")
	check := func(configs []string, want ...string) {
		t.Helper()
		for i := range want {
			want[i] = filepath.Join(root, want[i])
		}
		if got := CustomRulesFiles(root, configs); !slices.Equal(got, want) {
			t.Errorf("CustomRulesFiles(%v) = %v, want %v", configs, got, want)
		}
	}
	touch("kestrel-rules.yml", "config/kestrel-rules.yml")
	check([]string{rootConfig}, "kestrel-rules.yml")
	check([]string{nested}, "config/kestrel-rules.yml")
	touch(".kestrel/rules.yml")
	check([]string{rootConfig}, ".kestrel/rules.yml")
	check([]string{nested, rootConfig}, ".kestrel/rules.yml", "config/kestrel-rules.yml")
}

func TestProjectConfigAndDefaultBaseline(t *testing.T) {
	root := t.TempDir()
	if got, want := ProjectConfig(root), filepath.Join(root, ".kestrel/config.yml"); got != want {
		t.Errorf("no config: %s, want %s", got, want)
	}
	if got := DefaultBaseline(root); got != "" {
		t.Errorf("no baseline: %q", got)
	}
	if err := os.WriteFile(filepath.Join(root, "kestrel.yml"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	if got, want := ProjectConfig(root), filepath.Join(root, "kestrel.yml"); got != want {
		t.Errorf("legacy config: %s, want %s", got, want)
	}
	if err := os.MkdirAll(filepath.Join(root, ".kestrel"), 0o755); err != nil {
		t.Fatal(err)
	}
	for _, f := range []string{"config.yml", "baseline.json"} {
		if err := os.WriteFile(filepath.Join(root, ".kestrel", f), nil, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	if got, want := ProjectConfig(root), filepath.Join(root, ".kestrel/config.yml"); got != want {
		t.Errorf("both configs: %s, want %s", got, want)
	}
	if got, want := DefaultBaseline(root), filepath.Join(root, ".kestrel/baseline.json"); got != want {
		t.Errorf("baseline: %s, want %s", got, want)
	}
}
