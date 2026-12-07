package check

import (
	"bytes"
	"cmp"
	"slices"
	"strings"

	"encoding/json"
	"fmt"
	"github.com/agatan/kestrel/internal/lint"
	"io"
)

// Format is the output format of `kestrel check`.
type Format int

const (
	FormatText Format = iota
	FormatCheckstyle
	FormatJSON
)

// document is the JSON document (--format json). Field names are the contract of the format
// (crates/kestrel/src/check_output.rs): add fields, do not rename or remove them.
type document struct {
	Version string `json:"version"`
	// ExitCode is the process exit code: 0 passed, 1 diagnostics or lint failures, 2 kestrel could
	// not check (the reason is on stderr; the lists are then what was found until then).
	ExitCode int     `json:"exitCode"`
	Summary  summary `json:"summary"`
	// Diagnostics are kotlinc-compatible diagnostics, sorted by file and position.
	Diagnostics []jsonDiagnostic `json:"diagnostics"`
	// Lint are detekt/ktlint findings (after baselines), sorted by file and position.
	Lint []jsonLintIssue `json:"lint"`
	// InternalErrors are the files whose analysis crashed (a kestrel failure, never a pass).
	InternalErrors []string `json:"internalErrors"`
	// StaleBaseline are the baseline entries that suppressed no finding
	// (--fail-on-stale-baseline; they fail the lint).
	StaleBaseline []jsonStaleEntry `json:"staleBaseline"`
}

type jsonStaleEntry struct {
	// Baseline is the baseline file.
	Baseline string `json:"baseline"`
	// Entry is detekt's id, or the quoted rule, file and signature of kestrel's format.
	Entry string `json:"entry"`
}

type summary struct {
	// Errors are the diagnostics that fail the compilation, plus internal errors.
	Errors     int `json:"errors"`
	Warnings   int `json:"warnings"`
	LintIssues int `json:"lintIssues"`
	LintErrors int `json:"lintErrors"`
}

type jsonDiagnostic struct {
	Source string `json:"source"`
	File   string `json:"file"`
	Line   uint32 `json:"line"`
	Column uint32 `json:"column"`
	// Severity is "error" or "warning", as kotlinc reports it.
	Severity string `json:"severity"`
	// Factory is kotlinc's diagnostic factory name, e.g. TYPE_MISMATCH.
	Factory string `json:"factory"`
	Message string `json:"message"`
	// FailsCompilation: the diagnostic fails the compilation (-Werror makes warnings fail).
	FailsCompilation bool `json:"failsCompilation"`
}

type jsonLintIssue struct {
	Source    string `json:"source"`
	File      string `json:"file"`
	Line      uint32 `json:"line"`
	Column    uint32 `json:"column"`
	EndLine   uint32 `json:"endLine"`
	EndColumn uint32 `json:"endColumn"`
	// Severity is "error", "warning" or "info".
	Severity      string `json:"severity"`
	Rule          string `json:"rule"`
	RuleSet       string `json:"ruleSet"`
	Message       string `json:"message"`
	AutoCorrected bool   `json:"autoCorrected"`
}

// Output collects (JSON) or prints (text, checkstyle) what the check reports.
type Output struct {
	format Format
	// w is stdout: the report.
	w io.Writer
	// lines receives the rendered kotlinc diagnostics and internal errors of the text and
	// checkstyle formats: stdout in text, stderr in checkstyle, whose stdout is the XML alone
	// (reviewdog -f=checkstyle parses all of it).
	lines io.Writer
	doc   document
	// err is the first error writing to w or lines.
	err error
}

// Err is the first error writing the report.
func (o *Output) Err() error { return o.err }

func (o *Output) println(line string) {
	if o.err == nil {
		_, o.err = fmt.Fprintln(o.lines, line)
	}
}

// NewOutput writes the report to stdout; checkstyle prints the kotlinc diagnostics on stderr.
func NewOutput(format Format, version string, stdout, stderr io.Writer) *Output {
	lines := stdout
	if format == FormatCheckstyle {
		lines = stderr
	}
	return &Output{format: format, w: stdout, lines: lines, doc: document{Version: version, Diagnostics: []jsonDiagnostic{}, Lint: []jsonLintIssue{}, InternalErrors: []string{},
		StaleBaseline: []jsonStaleEntry{}}}
}

// StaleBaselineEntry is a baseline entry that suppressed no finding (reported on stderr; the
// JSON document lists it too).
func (o *Output) StaleBaselineEntry(baseline, entry string) {
	o.doc.StaleBaseline = append(o.doc.StaleBaseline, jsonStaleEntry{Baseline: baseline, Entry: entry})
}

// TypeDiagnostic is a type-check diagnostic, in report order.
func (o *Output) TypeDiagnostic(d *ReportedDiagnostic) {
	if o.format != FormatJSON {
		o.println(d.Line)
		return
	}
	if d.Fails {
		o.doc.Summary.Errors++
	}
	if !d.Error {
		o.doc.Summary.Warnings++
	}
	severity := "warning"
	if d.Error {
		severity = "error"
	}
	o.doc.Diagnostics = append(o.doc.Diagnostics, jsonDiagnostic{Source: "kotlinc", File: d.Path, Line: d.Position[0], Column: d.Position[1],
		Severity: severity, Factory: d.Factory, Message: d.Message, FailsCompilation: d.Fails})
}

// InternalError is a file whose type check crashed (the rendered line).
func (o *Output) InternalError(line string) {
	if o.format != FormatJSON {
		o.println(line)
		return
	}
	o.doc.Summary.Errors++
	o.doc.InternalErrors = append(o.doc.InternalErrors, line)
}

// Lint are the lint issues of the run (after baselines), in report order.
func (o *Output) Lint(issues []lint.Issue) {
	switch o.format {
	case FormatText:
		o.print(lint.Text(issues))
	case FormatCheckstyle:
		o.print(lint.Checkstyle(issues))
	default:
		for _, i := range issues {
			if i.Severity == lint.SeverityError && !i.AutoCorrected {
				o.doc.Summary.LintErrors++
			}
			o.doc.Lint = append(o.doc.Lint, jsonLintIssue{Source: "detekt", File: i.Path, Line: i.Line, Column: i.Column, EndLine: i.EndLine, EndColumn: i.EndColumn,
				Severity: i.Severity.String(), Rule: i.Rule, RuleSet: i.RuleSet, Message: i.Message, AutoCorrected: i.AutoCorrected})
		}
		o.doc.Summary.LintIssues += len(issues)
	}
}

func (o *Output) print(text string) {
	if o.err == nil {
		_, o.err = io.WriteString(o.w, text)
	}
}

// Finish writes the JSON document (nothing in the other formats).
func (o *Output) Finish(exitCode int, stderr io.Writer) {
	if o.format != FormatJSON {
		return
	}
	// detekt task groups are linted one after another: order the whole list like diagnostics.
	slices.SortStableFunc(o.doc.Lint, func(a, b jsonLintIssue) int {
		return cmp.Or(comparePaths(a.File, b.File), cmp.Compare(a.Line, b.Line), cmp.Compare(a.Column, b.Column), cmp.Compare(a.EndLine, b.EndLine),
			cmp.Compare(a.EndColumn, b.EndColumn), strings.Compare(a.RuleSet, b.RuleSet), strings.Compare(a.Rule, b.Rule), strings.Compare(a.Message, b.Message))
	})
	o.doc.ExitCode = exitCode
	var b bytes.Buffer
	enc := json.NewEncoder(&b)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	if err := enc.Encode(o.doc); err != nil {
		o.err = fmt.Errorf("JSON: %w", err)
		return
	}
	if o.err == nil {
		_, o.err = o.w.Write(b.Bytes())
	}
}
