package lint

import (
	"fmt"
	"regexp"
	"strconv"
	"strings"
)

// FormatYAML writes doc in block style that ParseYAML reads back as doc (YAMLEqual): strings are
// plain only when they read back as the same string, else single-quoted (backslashes, `#`, `: `
// kept as written), or double-quoted with escapes when they hold line breaks or control
// characters.
func FormatYAML(doc *YAML) string {
	var b strings.Builder
	switch {
	case doc == nil || doc.Kind == YNull:
	case doc.Kind == YMap && len(doc.Keys) > 0:
		writeYAMLMap(&b, doc, 0)
	default:
		b.WriteString(inlineYAML(doc))
		b.WriteByte('\n')
	}
	return b.String()
}

func writeYAMLMap(b *strings.Builder, m *YAML, indent int) {
	for i, k := range m.Keys {
		b.WriteString(strings.Repeat(" ", indent))
		b.WriteString(yamlScalar(k))
		b.WriteByte(':')
		writeYAMLValue(b, m.Values[i], indent)
	}
}

// writeYAMLValue writes the value after `key:` or `-`, a collection on the lines below indented by 2.
func writeYAMLValue(b *strings.Builder, v *YAML, indent int) {
	switch {
	case v.Kind == YMap && len(v.Keys) > 0:
		b.WriteByte('\n')
		writeYAMLMap(b, v, indent+2)
	case v.Kind == YSeq && len(v.Seq) > 0:
		b.WriteByte('\n')
		for _, item := range v.Seq {
			b.WriteString(strings.Repeat(" ", indent+2))
			if item.Kind == YMap && len(item.Keys) > 0 {
				// `- key: value`, the other keys aligned with the first.
				var m strings.Builder
				writeYAMLMap(&m, item, indent+4)
				b.WriteString("- ")
				b.WriteString(m.String()[indent+4:])
				continue
			}
			b.WriteByte('-')
			writeYAMLValue(b, item, indent+2)
		}
	default:
		b.WriteByte(' ')
		b.WriteString(inlineYAML(v))
		b.WriteByte('\n')
	}
}

// inlineYAML is a scalar or an empty collection.
func inlineYAML(v *YAML) string {
	switch v.Kind {
	case YMap:
		return "{}"
	case YSeq:
		return "[]"
	}
	return yamlScalar(v)
}

var plainYAMLString = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_.\-/]*$`)

func yamlScalar(v *YAML) string {
	switch v.Kind {
	case YNull:
		return "null"
	case YBool:
		return strconv.FormatBool(v.Bool)
	case YInt:
		return strconv.FormatInt(v.Int, 10)
	case YReal:
		return v.Str
	case YString:
		s := v.Str
		if plainYAMLString.MatchString(s) && resolvePlain(s).Kind == YString {
			return s
		}
		if !strings.ContainsFunc(s, func(r rune) bool { return r < 0x20 || r == 0x7f }) {
			return "'" + strings.ReplaceAll(s, "'", "''") + "'"
		}
		var b strings.Builder
		b.WriteByte('"')
		for _, r := range s {
			switch {
			case r == '"' || r == '\\':
				b.WriteByte('\\')
				b.WriteRune(r)
			case r == '\n':
				b.WriteString(`\n`)
			case r == '\t':
				b.WriteString(`\t`)
			case r == '\r':
				b.WriteString(`\r`)
			case r < 0x20 || r == 0x7f:
				fmt.Fprintf(&b, `\u%04x`, r)
			default:
				b.WriteRune(r)
			}
		}
		b.WriteByte('"')
		return b.String()
	}
	panic(fmt.Sprintf("yamlScalar: kind %d", v.Kind))
}

// YAMLEqual: a and b are the same document (mapping keys in the same order).
func YAMLEqual(a, b *YAML) bool {
	if a == nil || b == nil {
		return a == b
	}
	if a.Kind != b.Kind {
		return false
	}
	switch a.Kind {
	case YNull:
		return true
	case YString, YReal:
		return a.Str == b.Str
	case YInt:
		return a.Int == b.Int
	case YBool:
		return a.Bool == b.Bool
	case YSeq:
		if len(a.Seq) != len(b.Seq) {
			return false
		}
		for i := range a.Seq {
			if !YAMLEqual(a.Seq[i], b.Seq[i]) {
				return false
			}
		}
		return true
	}
	if len(a.Keys) != len(b.Keys) {
		return false
	}
	for i := range a.Keys {
		if !YAMLEqual(a.Keys[i], b.Keys[i]) || !YAMLEqual(a.Values[i], b.Values[i]) {
			return false
		}
	}
	return true
}
