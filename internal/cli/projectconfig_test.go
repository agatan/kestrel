package cli

import (
	"path/filepath"
	"strings"
	"testing"
)

// kestrel lint takes the rule configuration from .kestrel/config.yml without --config (over it
// with one), its detektVersion (under --detekt-version) and its excludes.
func TestLintReadsRuleConfigurationFromKestrelConfig(t *testing.T) {
	dir := t.TempDir()
	writeFiles(t, dir, map[string]string{
		"src/A.kt":     "package com.example\n\nfun greeting(): String = \"a rather long line\"\n",
		"src/gen/G.kt": "package com.example\n\nfun generated(): String = \"a rather long line\"\n",
		"src/R.kt":     "package com.example\n\nfun f() {\n    (1..3).forEach { println(it) }\n}\n",
	})
	src, file := filepath.Join(dir, "src"), filepath.Join(dir, "src/A.kt")
	config := func(text string) { writeFiles(t, dir, map[string]string{".kestrel/config.yml": text}) }
	const long = "A.kt:3:1: Line detected, which is longer than the defined maximum line length in the code style. [style:MaxLineLength]"

	config("builtinRules: [style:MaxLineLength]\nstyle:\n  MaxLineLength:\n    maxLineLength: 30\n")
	if code, report, stderr := lintIn(dir, file); code != 1 || strings.Count(report, "\n") != 1 || !strings.HasSuffix(report, "/src/"+long+"\n") {
		t.Fatalf("maxLineLength 30: exit %d\n%s\n%s", code, report, stderr)
	}
	config("builtinRules: [style:MaxLineLength]\nstyle:\n  MaxLineLength:\n    maxLineLength: 120\n")
	if code, report, stderr := lintIn(dir, file); code != 0 || report != "" {
		t.Fatalf("maxLineLength 120: exit %d\n%s\n%s", code, report, stderr)
	}
	// --config is the layer below .kestrel/config.yml.
	writeFiles(t, dir, map[string]string{"detekt.yml": "style:\n  MaxLineLength:\n    maxLineLength: 30\n    excludes: ['**/B.kt']\n"})
	if code, report, stderr := lintIn(dir, "--config", filepath.Join(dir, "detekt.yml"), file); code != 0 || report != "" {
		t.Fatalf("--config under .kestrel/config.yml: exit %d\n%s\n%s", code, report, stderr)
	}
	config("builtinRules: [style:MaxLineLength]\n")
	if code, report, stderr := lintIn(dir, "--config", filepath.Join(dir, "detekt.yml"), file); code != 1 || !strings.Contains(report, long) {
		t.Fatalf("--config: exit %d\n%s\n%s", code, report, stderr)
	}
	config("builtinRules: [style:MaxLineLength]\nexcludes: ['src/gen/**']\nstyle:\n  MaxLineLength:\n    maxLineLength: 30\n")
	if code, report, stderr := lintIn(dir, src); code != 1 || !strings.Contains(report, long) || strings.Contains(report, "G.kt") {
		t.Fatalf("excludes: exit %d\n%s\n%s", code, report, stderr)
	}
	// The rule set ForEachOnRange reports in is the dialect's.
	for _, tc := range []struct{ config, flag, want string }{
		{"builtinRules: [performance]\n", "", "[performance:ForEachOnRange]"},
		{"detektVersion: 2.0.0-alpha.7\nbuiltinRules: [standard-library]\n", "", "[standard-library:ForEachOnRange]"},
		{"detektVersion: 2.0.0-alpha.7\nbuiltinRules: [performance]\n", "2.0.0-alpha.6", "[performance:ForEachOnRange]"},
		{"detektVersion: 1.23.8\nbuiltinRules: [performance]\n", "", "[performance:ForEachOnRange]"},
	} {
		config(tc.config)
		args := []string{filepath.Join(dir, "src/R.kt")}
		if tc.flag != "" {
			args = append([]string{"--detekt-version", tc.flag}, args...)
		}
		if code, report, stderr := lintIn(dir, args...); code != 1 || !strings.Contains(report, tc.want) {
			t.Errorf("%s --detekt-version %q: exit %d\n%s\n%s", tc.config, tc.flag, code, report, stderr)
		}
	}
	config("detektVersion: latest\n")
	if code, _, stderr := lintIn(dir, file); code != 2 || !strings.Contains(stderr, "detektVersion") {
		t.Errorf("bad detektVersion: exit %d\n%s", code, stderr)
	}
}
