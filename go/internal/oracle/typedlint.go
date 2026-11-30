package oracle

// Lint with type resolution, one file per module: the Go form of `ktrs-oracle typed-lint`
// (crates/ktrs_oracle/src/semantic_dump.rs).

import (
	"cmp"
	"os"
	"slices"
	"strings"

	"github.com/agatan/ktrs/go/internal/lint"
)

// TypedLintOf resolves each file on its own and lints it with every rule, type resolution on,
// under configText layered over the default config (as `ktrs lint --config`).
// rules is a custom rules file ("": none).
func TypedLintOf(configText string, classpath, files []string, rules string) (string, error) {
	user, err := lint.ParseConfig(configText)
	if err != nil {
		return "", err
	}
	providers := lint.Providers()
	config := lint.EffectiveConfig(user, true, providers)
	engine, err := lint.NewEngineWithTypes(providers, config, "/")
	if err != nil {
		return "", err
	}
	if rules != "" {
		custom, err := lint.LoadCustomRules(rules)
		if err != nil {
			return "", err
		}
		if err := engine.AddCustomRules(custom, config); err != nil {
			return "", err
		}
	}
	var b strings.Builder
	for _, f := range files {
		text, err := os.ReadFile(f)
		if err != nil {
			return "", err
		}
		b.WriteString("== " + f + "\n")
		b.WriteString(typedLintFile(engine, classpath, f, string(text)))
	}
	return b.String(), nil
}

func typedLintFile(engine *lint.Engine, classpath []string, f, text string) (out string) {
	defer func() {
		if v := recover(); v != nil {
			out = "panic\n"
		}
	}()
	tree, s, _, err := resolvedSingleFile(classpath, f, text)
	if err != nil {
		return "error: " + err.Error() + "\n"
	}
	issues, err := engine.LintWithSemantic(f, tree, s)
	if err != nil {
		// A rule failure (a script error): the Rust ktrs panics there.
		return "panic\n"
	}
	slices.SortStableFunc(issues, func(a, b lint.Issue) int {
		return cmp.Or(cmp.Compare(a.Start, b.Start), cmp.Compare(a.Rule, b.Rule), cmp.Compare(a.Message, b.Message))
	})
	return lint.Text(issues)
}
