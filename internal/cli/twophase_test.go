package cli

import (
	"bytes"
	"html"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/lint"
)

const duplicateTableNameJS = `
const TABLE = new RegExp('^Table\\(\\s*"([^"]*)"\\s*\\)$');
export default {
  id: "DuplicateTableName",
  collect: {
    SUPER_TYPE_CALL_ENTRY(node, ctx) {
      const m = TABLE.exec(node.text);
      if (m) ctx.emit(m[1], node.parent.parent.name, node.parent.parent);
    },
  },
  finish(index, ctx) {
    for (const key of index.keys()) {
      const [first, ...rest] = index.get(key);
      for (const e of rest) if (e.module !== first.module) ctx.reportAt(e, key + " is already defined by " + first.data + " in " + first.module);
    }
  },
};
`

// kestrel lint with a two-phase script rule: the finding spans files (modules are the top-level
// directories under --base), and a baseline entry of the anchored declaration drops it.
func TestLintTwoPhaseRule(t *testing.T) {
	dir := t.TempDir()
	files := map[string]string{
		"module-a/src/main/kotlin/com/example/a/Users.kt":     "package com.example.a\n\nobject Users : Table(\"users\")\n",
		"module-b/src/test/kotlin/com/example/b/FakeUsers.kt": "package com.example.b\n\nobject FakeUsers : Table(\"users\")\n",
		"rules/duplicateTableName.js":                         duplicateTableNameJS,
	}
	for name, text := range files {
		p := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	base, err := canonicalize(dir)
	if err != nil {
		t.Fatal(err)
	}
	rules := filepath.Join(base, "rules/duplicateTableName.js")
	run := func(extra ...string) (int, string, string) {
		var out, errOut bytes.Buffer
		args := append([]string{"lint", "--base", base, "--rules", rules}, extra...)
		code := Run(Env{Args: append(args, filepath.Join(base, "module-a"), filepath.Join(base, "module-b")), Stdout: &out, Stderr: &errOut})
		return code, out.String(), errOut.String()
	}
	code, out, stderr := run()
	if code != 1 || !strings.Contains(out, "FakeUsers.kt:3:1: users is already defined by Users in module-a [custom:DuplicateTableName]") || strings.Count(out, "DuplicateTableName") != 1 {
		t.Fatalf("exit %d\n%s\n%s", code, out, stderr)
	}
	// The baseline id of the finding.
	custom, err := lint.LoadCustomRules(rules)
	if err != nil {
		t.Fatal(err)
	}
	cfg := lint.DefaultConfig(lint.Providers())
	e, err := lint.NewEngine(nil, cfg, base)
	if err != nil {
		t.Fatal(err)
	}
	if err := e.AddCustomRules(custom, cfg); err != nil {
		t.Fatal(err)
	}
	e.Signatures = true
	var sources []lint.Source
	for _, name := range []string{"module-a/src/main/kotlin/com/example/a/Users.kt", "module-b/src/test/kotlin/com/example/b/FakeUsers.kt"} {
		sources = append(sources, lint.Source{Path: filepath.Join(base, name), Text: []byte(files[name])})
	}
	issues, err := e.LintFiles(sources)
	if err != nil {
		t.Fatal(err)
	}
	if len(issues) != 1 || issues[0].Signature == "" {
		t.Fatalf("issues %+v", issues)
	}
	baseline := filepath.Join(base, "baseline.xml")
	if err := os.WriteFile(baseline, []byte("<SmellBaseline>\n  <CurrentIssues>\n    <ID>"+html.EscapeString(issues[0].BaselineID())+"</ID>\n  </CurrentIssues>\n</SmellBaseline>\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, out, stderr := run("--baseline", baseline); strings.Contains(out, "DuplicateTableName") {
		t.Errorf("baselined two-phase finding reported:\n%s\n%s", out, stderr)
	}
}
