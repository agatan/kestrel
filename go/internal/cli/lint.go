package cli

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/agatan/ktrs/go/internal/lint"
)

// lintCommand is cmd_lint of the Rust CLI. Rules and features without a Go implementation
// yet (see internal/lint's Engine.Unsupported) still lint everything else, then exit 2 with
// the list (C5): the result is never a silent pass.
func lintCommand(env Env, args []string) int {
	var configPath, base, detektVersion *string
	format := "text"
	buildUpon := true
	autoCorrect := false
	var rulesFiles, paths []string
	next := func(i *int) *string {
		if *i+1 >= len(args) {
			return nil
		}
		*i++
		return &args[*i]
	}
	for i := 0; i < len(args); i++ {
		switch a := args[i]; a {
		case "--config":
			configPath = next(&i)
		case "--rules":
			r := next(&i)
			if r == nil {
				return usage(env)
			}
			rulesFiles = append(rulesFiles, *r)
		case "--build-upon-default-config", "--build-upon-default-config=true":
			buildUpon = true
		case "--build-upon-default-config=false":
			buildUpon = false
		case "--base":
			base = next(&i)
		case "--detekt-version":
			if detektVersion = next(&i); detektVersion == nil {
				return usage(env)
			}
		case "--auto-correct":
			autoCorrect = true
		case "--format":
			format = ""
			if f := next(&i); f != nil {
				format = *f
			}
		default:
			paths = append(paths, a)
		}
	}
	var user *lint.Config
	if configPath != nil {
		text, err := os.ReadFile(*configPath)
		if err == nil {
			user, err = lint.ParseConfig(string(text))
		}
		if err != nil {
			fmt.Fprintf(env.Stderr, "error: %s: %v\n", *configPath, err)
			return 2
		}
	}
	if detektVersion != nil && strings.Split(*detektVersion, ".")[0] == "1" {
		fmt.Fprintln(env.Stderr, "error: --detekt-version 1.x (the detekt 1.x config dialect) is not ported to Go yet (docs/GO_REWRITE.md); use the Rust ktrs")
		return 2
	}
	providers := lint.Providers()
	config := lint.EffectiveConfig(user, buildUpon, providers)
	baseDir := ""
	if base != nil {
		baseDir = *base
	} else {
		wd, err := os.Getwd()
		if err != nil {
			fmt.Fprintf(env.Stderr, "error: %v\n", err)
			return 2
		}
		baseDir = wd
	}
	if c, err := canonicalize(baseDir); err == nil {
		baseDir = c
	}
	engine, err := lint.NewEngine(providers, config, baseDir)
	if err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	// Custom rules (ktrs-rules.yml next to the detekt config, or in the base directory).
	anchor := joinPath(baseDir, "detekt.yml")
	if configPath != nil {
		anchor = *configPath
	}
	if f := filepath.Join(filepath.Dir(anchor), "ktrs-rules.yml"); fileExists(f) {
		rulesFiles = append(rulesFiles, f)
	}
	if len(rulesFiles) > 0 {
		fmt.Fprintf(env.Stderr, "error: custom rules (%s) are not ported to Go yet (docs/GO_REWRITE.md); use the Rust ktrs\n", strings.Join(rulesFiles, ", "))
		return 2
	}
	files := lint.CollectFiles(paths, func(w string) { fmt.Fprintf(env.Stderr, "warning: %s\n", w) })
	sources, err := readAll(files)
	if err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	engine.Autocorrect = autoCorrect
	// Test-only: the differential lint tests compare with the Rust ktrs, whose parser deviates
	// from kotlinc in error recovery (docs/GO_REWRITE.md, deviations R1-R3).
	engine.ParserRustOracleCompat = os.Getenv("KTRS_PARSER_RUST_ORACLE_COMPAT") == "1"
	start := time.Now()
	issues, err := engine.LintFiles(sources)
	if err != nil {
		fmt.Fprintf(env.Stderr, "error: %v\n", err)
		return 2
	}
	if autoCorrect {
		if err := writeFixes(sources, issues); err != nil {
			fmt.Fprintf(env.Stderr, "error: %v\n", err)
			return 2
		}
	}
	out := lint.Text(issues)
	if format == "checkstyle" {
		out = lint.Checkstyle(issues)
	}
	if _, err := env.Stdout.Write([]byte(out)); err != nil {
		fmt.Fprintf(env.Stderr, "error: writing the report: %v\n", err)
		return 2
	}
	fmt.Fprintf(env.Stderr, "%d files, %d rules, %d issues in %v\n", len(files), engine.RuleCount(), len(issues), time.Since(start))
	if len(engine.Unsupported) > 0 {
		fmt.Fprintf(env.Stderr, "error: %d active rules or settings are not ported to Go yet (docs/GO_REWRITE.md), their findings are missing; use the Rust ktrs: %s\n",
			len(engine.Unsupported), strings.Join(engine.Unsupported, ", "))
		return 2
	}
	return lintExitCode(issues)
}

// lintExitCode is detekt's build failure: an error-severity issue that was not auto-corrected.
func lintExitCode(issues []lint.Issue) int {
	for _, i := range issues {
		if i.Severity == lint.SeverityError && !i.AutoCorrected {
			return 1
		}
	}
	return 0
}

// canonicalize is std::fs::canonicalize: absolute, symlinks resolved.
func canonicalize(p string) (string, error) {
	abs, err := filepath.Abs(p)
	if err != nil {
		return "", err
	}
	return filepath.EvalSymlinks(abs)
}

func fileExists(p string) bool {
	info, err := os.Stat(p)
	return err == nil && info.Mode().IsRegular()
}

func readAll(files []string) ([]lint.Source, error) {
	sources := make([]lint.Source, len(files))
	errs := make([]error, len(files))
	var wg sync.WaitGroup
	sem := make(chan struct{}, 16)
	for i, f := range files {
		wg.Add(1)
		sem <- struct{}{}
		go func() {
			defer func() { <-sem; wg.Done() }()
			text, err := os.ReadFile(f)
			sources[i], errs[i] = lint.Source{Path: f, Text: text}, err
		}()
	}
	wg.Wait()
	for _, err := range errs {
		if err != nil {
			return nil, err
		}
	}
	return sources, nil
}

// writeFixes applies the autocorrect edits of issues to the files.
func writeFixes(sources []lint.Source, issues []lint.Issue) error {
	byPath := map[string][]*lint.Issue{}
	for i := range issues {
		if len(issues[i].Edits) > 0 {
			byPath[issues[i].Path] = append(byPath[issues[i].Path], &issues[i])
		}
	}
	for _, s := range sources {
		fileIssues := byPath[s.Path]
		if len(fileIssues) == 0 {
			continue
		}
		fixed := lint.ApplyEdits(lint.NormalizeLineSeparators(s.Text), fileIssues)
		if fixed == nil {
			continue
		}
		info, err := os.Stat(s.Path)
		if err != nil {
			return err
		}
		if err := os.WriteFile(s.Path, lint.RestoreLineSeparators(s.Text, fixed), info.Mode().Perm()); err != nil {
			return err
		}
	}
	return nil
}
