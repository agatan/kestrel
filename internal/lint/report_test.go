package lint

import (
	"encoding/xml"
	"testing"
)

// A message with characters XML 1.0 forbids (a NUL, a form feed, invalid UTF-8) still yields a
// checkstyle document an XML parser reads; tabs and newlines survive.
func TestCheckstyleReplacesCharactersXMLForbids(t *testing.T) {
	report := Checkstyle([]Issue{{Rule: "NoFoo", Path: "src/A\x01.kt", Line: 1, Column: 2,
		Message: "a\x00b\x0cc\xffd\te\n<&\"'>", Severity: SeverityError}})
	var doc struct {
		Files []struct {
			Name   string `xml:"name,attr"`
			Errors []struct {
				Message string `xml:"message,attr"`
			} `xml:"error"`
		} `xml:"file"`
	}
	if err := xml.Unmarshal([]byte(report), &doc); err != nil {
		t.Fatalf("not XML: %v\n%q", err, report)
	}
	if len(doc.Files) != 1 || len(doc.Files[0].Errors) != 1 {
		t.Fatalf("want one file with one error: %+v", doc)
	}
	if got, want := doc.Files[0].Errors[0].Message, "a�b�c�d\te\n<&\"'>"; got != want {
		t.Errorf("message %q, want %q", got, want)
	}
	if got := doc.Files[0].Name; got != "src/A�.kt" {
		t.Errorf("file name %q", got)
	}
}
