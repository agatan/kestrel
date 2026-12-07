package cli

import (
	"path/filepath"
	"strings"
	"testing"
)

// kestrel lint takes the rule configuration from .kestrel/config.yml without --config (over it
// with one), its dialect (a builtinRules preset or legacy detektVersion, under --detekt-version)
// and its excludes.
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
	// The rule set ForEachOnRange reports in is the dialect's: a dialect preset of builtinRules
	// (of .kestrel/config.yml or --builtin-rules), legacy detektVersion, --detekt-version.
	for _, tc := range []struct{ config, flags, want string }{
		{"builtinRules: [performance]\n", "", "[performance:ForEachOnRange]"},
		{"builtinRules: [detekt]\n", "", "[performance:ForEachOnRange]"},
		{"builtinRules: [detekt-2.0-alpha.7]\n", "", "[standard-library:ForEachOnRange]"},
		{"builtinRules: [detekt-2.0-alpha.6]\n", "", "[performance:ForEachOnRange]"},
		{"builtinRules: [detekt-1.x, ktlint]\n", "", "[performance:ForEachOnRange]"},
		{"builtinRules: [detekt-2.0-alpha.7]\n", "--detekt-version 2.0.0-alpha.6", "[performance:ForEachOnRange]"},
		{"builtinRules: [performance]\n", "--builtin-rules detekt-2.0-alpha.7", "[standard-library:ForEachOnRange]"},
		{"builtinRules: [detekt-2.0-alpha.7]\n", "--builtin-rules standard-library", "[standard-library:ForEachOnRange]"},
		{"detektVersion: 2.0.0-alpha.7\nbuiltinRules: [detekt-2.0-alpha.7]\n", "", "[standard-library:ForEachOnRange]"},
		{"detektVersion: 2.0.0-alpha.7\nbuiltinRules: [standard-library]\n", "", "[standard-library:ForEachOnRange]"},
		{"detektVersion: 2.0.0-alpha.7\nbuiltinRules: [performance]\n", "--detekt-version 2.0.0-alpha.6", "[performance:ForEachOnRange]"},
		{"detektVersion: 1.23.8\nbuiltinRules: [performance]\n", "", "[performance:ForEachOnRange]"},
	} {
		config(tc.config)
		args := append(strings.Fields(tc.flags), filepath.Join(dir, "src/R.kt"))
		if code, report, stderr := lintIn(dir, args...); code != 1 || !strings.Contains(report, tc.want) {
			t.Errorf("%s %s: exit %d\n%s\n%s", tc.config, tc.flags, code, report, stderr)
		}
	}
	// One dialect: conflicting presets, or a preset and a detektVersion of another dialect, exit 2.
	for _, tc := range []struct{ config, flags, want string }{
		{"detektVersion: latest\n", "", "detektVersion"},
		{"builtinRules: [detekt-1.x, detekt-2.0-alpha.7]\n", "", "builtinRules: built-in rule selection: detekt-1.x and detekt-2.0-alpha.7 select different detekt dialects"},
		{"detektVersion: 1.23.8\nbuiltinRules: [detekt-2.0-alpha.7]\n", "", "detektVersion: 1.23.8 selects a different dialect than detekt-2.0-alpha.7"},
		{"", "--builtin-rules detekt-2.0-alpha.6,detekt-2.0-alpha.7", "--builtin-rules: built-in rule selection: detekt-2.0-alpha.6 and detekt-2.0-alpha.7"},
	} {
		config(tc.config)
		args := append(strings.Fields(tc.flags), file)
		if code, _, stderr := lintIn(dir, args...); code != 2 || !strings.Contains(stderr, tc.want) {
			t.Errorf("%s %s: exit %d\n%s", tc.config, tc.flags, code, stderr)
		}
	}
}
