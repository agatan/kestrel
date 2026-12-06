package check

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// A two-phase script rule under `ktrs check`: Finish runs over the facts of the whole group,
// with the Gradle projects as modules, and the facts of unchanged files come from the lint
// cache (an incremental run re-collects only the changed file).
func TestCheckTwoPhaseRuleUsesCachedFacts(t *testing.T) {
	requireJdk(t)
	dir := t.TempDir()
	users := filepath.Join(dir, "module-a/src/main/kotlin/com/example/a/Users.kt")
	fake := filepath.Join(dir, "module-b/src/test/kotlin/com/example/b/FakeUsers.kt")
	cfg := filepath.Join(dir, "config/detekt.yml")
	write := func(p, text string) {
		t.Helper()
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	write(users, "package com.example.a\n\nobject Users : Table(\"users\")\n")
	write(fake, "package com.example.b\n\nobject FakeUsers : Table(\"users\")\n")
	write(cfg, "style:\n  active: false\ncomments:\n  active: false\n")
	write(filepath.Join(dir, "config/ktrs-rules.yml"), "ruleSet: project\nscripts: ['*.js']\n")
	write(filepath.Join(dir, "config/duplicateTableName.js"), `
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
`)
	task := func(project, src string) map[string]any {
		return map[string]any{"project": project, "task": "detekt", "sources": []string{src}, "config": []string{cfg},
			"buildUponDefaultConfig": false, "basePath": dir, "classpath": []string{}}
	}
	model := map[string]any{"rootDir": dir, "gradleVersion": "9", "compilations": []any{},
		"detekt": []any{task(":module-a", users), task(":module-b", fake)}}
	b, err := json.Marshal(model)
	if err != nil {
		t.Fatal(err)
	}
	write(filepath.Join(dir, "build/ktrs/model.json"), string(b))
	run := func() string {
		t.Helper()
		var out, errOut bytes.Buffer
		if code := Run(dir, Options{Format: FormatText, Version: "test"}, &out, &errOut); code == 2 {
			t.Fatalf("exit 2\n%s", errOut.String())
		}
		return strings.ReplaceAll(out.String(), dir, "$DIR")
	}
	const finding = "users is already defined by Users in :module-a"
	cold := run()
	if !strings.Contains(cold, "FakeUsers.kt:3:1") || !strings.Contains(cold, finding) || strings.Count(cold, "DuplicateTableName") != 1 {
		t.Fatalf("cold run:\n%s", cold)
	}
	cache, err := os.ReadFile(filepath.Join(dir, "build/ktrs/go-cache/lint.json"))
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(cache), `"facts"`) {
		t.Errorf("the lint cache holds no facts:\n%s", cache)
	}
	if cached := run(); cached != cold {
		t.Errorf("cached run differs:\n--- cold\n%s\n--- cached\n%s", cold, cached)
	}
	// Only FakeUsers.kt changes: Users.kt's fact comes from the cache (marked there to tell).
	marked := strings.Replace(string(cache), `"Data":"\"Users\""`, `"Data":"\"CachedUsers\""`, 1)
	if marked == string(cache) {
		t.Fatalf("no fact of Users.kt in the lint cache:\n%s", cache)
	}
	write(filepath.Join(dir, "build/ktrs/go-cache/lint.json"), marked)
	write(fake, "package com.example.b\n\nimport com.example.a.Users\n\nobject FakeUsers : Table(\"users\")\n")
	if got := run(); !strings.Contains(got, "FakeUsers.kt:5:1") || !strings.Contains(got, "users is already defined by CachedUsers in :module-a") {
		t.Errorf("incremental run did not finish over the cached fact of Users.kt:\n%s", got)
	}
	write(fake, "package com.example.b\n\nobject FakeUsers : Table(\"fake_users\")\n")
	if got := run(); strings.Contains(got, "DuplicateTableName") {
		t.Errorf("renamed table still reported:\n%s", got)
	}
}
