package lint

import (
	"fmt"
	"strings"
)

// Text is one issue per line: `path:line:column: message [RuleSet:RuleId]`.
func Text(issues []Issue) string {
	var b strings.Builder
	for _, i := range issues {
		suffix := ""
		if i.AutoCorrected {
			suffix = " (auto-corrected)"
		}
		fmt.Fprintf(&b, "%s:%d:%d: %s [%s:%s]%s\n", i.Path, i.Line, i.Column, i.Message, i.RuleSet, i.Rule, suffix)
	}
	return b.String()
}

var xmlEscaper = strings.NewReplacer("&", "&amp;", "<", "&lt;", ">", "&gt;", `"`, "&quot;", "'", "&apos;")

// Checkstyle is the XML of detekt's CheckstyleOutputReport.
func Checkstyle(issues []Issue) string {
	var b strings.Builder
	b.WriteString("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<checkstyle version=\"4.3\">\n")
	for i := 0; i < len(issues); {
		path := issues[i].Path
		fmt.Fprintf(&b, "<file name=\"%s\">\n", xmlEscaper.Replace(path))
		for ; i < len(issues) && issues[i].Path == path; i++ {
			x := issues[i]
			fmt.Fprintf(&b, "\t<error line=\"%d\" column=\"%d\" severity=\"%s\" message=\"%s\" source=\"detekt.%s\" />\n",
				x.Line, x.Column, x.Severity, xmlEscaper.Replace(x.Message), x.Rule)
		}
		b.WriteString("</file>\n")
	}
	b.WriteString("</checkstyle>\n")
	return b.String()
}
