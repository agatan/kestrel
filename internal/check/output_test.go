package check

import (
	"bytes"
	"encoding/xml"
	"strings"
	"testing"

	"github.com/agatan/kestrel/internal/lint"
)

type checkstyleReport struct {
	XMLName xml.Name `xml:"checkstyle"`
	Files   []struct {
		Name   string `xml:"name,attr"`
		Errors []struct {
			Source string `xml:"source,attr"`
		} `xml:"error"`
	} `xml:"file"`
}

// parseCheckstyle fails unless stdout is one checkstyle document and nothing else, as
// reviewdog -f=checkstyle reads it.
func parseCheckstyle(t *testing.T, stdout string) checkstyleReport {
	t.Helper()
	if !strings.HasPrefix(stdout, "<?xml") || !strings.HasSuffix(stdout, "</checkstyle>\n") {
		t.Fatalf("stdout is not the checkstyle document alone:\n%s", stdout)
	}
	var r checkstyleReport
	if err := xml.Unmarshal([]byte(stdout), &r); err != nil {
		t.Fatalf("stdout is not checkstyle XML: %v\n%s", err, stdout)
	}
	return r
}

func TestCheckstyleOutputPrintsDiagnosticsOnStderr(t *testing.T) {
	var stdout, stderr bytes.Buffer
	out := NewOutput(FormatCheckstyle, "test", &stdout, &stderr)
	line := "w: file:///p/src/A.kt:3:5 'fun old(): Unit' is deprecated. Use new."
	out.TypeDiagnostic(&ReportedDiagnostic{Path: "src/A.kt", Line: line, Factory: "DEPRECATION", Position: [2]uint32{3, 5}})
	out.InternalError("error: src/B.kt: internal error")
	out.Lint([]lint.Issue{{Rule: "MagicNumber", RuleSet: "style", Path: "src/A.kt", Line: 4, Column: 9, Message: "42 is a magic number.", Severity: lint.SeverityError}})
	out.Finish(1, &stderr)
	if err := out.Err(); err != nil {
		t.Fatal(err)
	}
	if r := parseCheckstyle(t, stdout.String()); len(r.Files) != 1 || len(r.Files[0].Errors) != 1 {
		t.Errorf("want the one lint issue: %+v", r)
	}
	if !strings.Contains(stderr.String(), line) || !strings.Contains(stderr.String(), "internal error") {
		t.Errorf("the diagnostics are not on stderr:\n%s", stderr.String())
	}
}

func TestTextOutputPrintsDiagnosticsOnStdout(t *testing.T) {
	var stdout, stderr bytes.Buffer
	out := NewOutput(FormatText, "test", &stdout, &stderr)
	out.TypeDiagnostic(&ReportedDiagnostic{Line: "w: file:///p/src/A.kt:3:5 deprecated"})
	if stdout.String() != "w: file:///p/src/A.kt:3:5 deprecated\n" || stderr.Len() != 0 {
		t.Errorf("stdout %q, stderr %q", stdout.String(), stderr.String())
	}
}
