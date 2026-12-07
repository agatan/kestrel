package lint

import (
	"fmt"
	"strings"
	"unicode/utf8"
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

// xmlAttr is s as an XML 1.0 attribute value: characters XML 1.0 forbids (C0 controls but tab,
// newline and carriage return; U+FFFE, U+FFFF; invalid UTF-8) become U+FFFD, which an XML parser
// such as reviewdog's would otherwise reject with the whole report.
func xmlAttr(s string) string {
	return xmlEscaper.Replace(strings.Map(func(r rune) rune {
		if (r < 0x20 && r != '\t' && r != '\n' && r != '\r') || r == 0xFFFE || r == 0xFFFF {
			return utf8.RuneError
		}
		return r
	}, s))
}

// Checkstyle is the XML of detekt's CheckstyleOutputReport.
func Checkstyle(issues []Issue) string {
	var b strings.Builder
	b.WriteString("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<checkstyle version=\"4.3\">\n")
	for i := 0; i < len(issues); {
		path := issues[i].Path
		fmt.Fprintf(&b, "<file name=\"%s\">\n", xmlAttr(path))
		for ; i < len(issues) && issues[i].Path == path; i++ {
			x := issues[i]
			fmt.Fprintf(&b, "\t<error line=\"%d\" column=\"%d\" severity=\"%s\" message=\"%s\" source=\"detekt.%s\" />\n",
				x.Line, x.Column, x.Severity, xmlAttr(x.Message), xmlAttr(x.Rule))
		}
		b.WriteString("</file>\n")
	}
	b.WriteString("</checkstyle>\n")
	return b.String()
}
