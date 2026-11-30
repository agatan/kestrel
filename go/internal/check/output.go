package check

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
)

// Format is the output format of `ktrs check`.
type Format int

const (
	FormatText Format = iota
	FormatCheckstyle
	FormatJSON
)

// document is the JSON document (--format json). Field names are the contract of the format
// (crates/ktrs/src/check_output.rs): add fields, do not rename or remove them.
type document struct {
	Version string `json:"version"`
	// ExitCode is the process exit code: 0 passed, 1 diagnostics or lint failures, 2 ktrs could
	// not check (the reason is on stderr; the lists are then what was found until then).
	ExitCode int     `json:"exitCode"`
	Summary  summary `json:"summary"`
	// Diagnostics are kotlinc-compatible diagnostics, sorted by file and position.
	Diagnostics []jsonDiagnostic `json:"diagnostics"`
	// Lint are detekt/ktlint findings (the lint is not ported to Go: always empty).
	Lint []struct{} `json:"lint"`
	// InternalErrors are the files whose analysis crashed (a ktrs failure, never a pass).
	InternalErrors []string `json:"internalErrors"`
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

// Output collects (JSON) or prints (text, checkstyle) what the check reports.
type Output struct {
	format Format
	w      io.Writer
	doc    document
	// err is the first error writing to w.
	err error
}

// Err is the first error writing the report.
func (o *Output) Err() error { return o.err }

func (o *Output) println(line string) {
	if o.err == nil {
		_, o.err = fmt.Fprintln(o.w, line)
	}
}

// NewOutput writes to w (stdout).
func NewOutput(format Format, version string, w io.Writer) *Output {
	return &Output{format: format, w: w, doc: document{Version: version, Diagnostics: []jsonDiagnostic{}, Lint: []struct{}{}, InternalErrors: []string{}}}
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

// Finish writes the JSON document (nothing in the other formats).
func (o *Output) Finish(exitCode int, stderr io.Writer) {
	if o.format != FormatJSON {
		return
	}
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
