package check

// detekt baselines (baseline.xml): findings whose baseline id is listed are not reported. Port
// of crates/ktrs/src/baseline.rs, itself of detekt-core/src/main/kotlin/dev/detekt/core/baseline
// (DefaultBaseline, BaselineFormat reading; Copyright detekt contributors, Apache License 2.0;
// modified: translated to Rust, then to Go). Creating or updating baselines is not supported.

import (
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
)

// loadBaseline reads the ids of <ManuallySuppressedIssues> and <CurrentIssues>
// (DefaultBaseline.contains).
func loadBaseline(path string) (map[string]bool, error) {
	text, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	ids, err := parseBaseline(string(text))
	if err != nil {
		return nil, fmt.Errorf("%s: %w", path, err)
	}
	return ids, nil
}

func parseBaseline(text string) (map[string]bool, error) {
	if !strings.Contains(text, "<SmellBaseline") {
		return nil, errors.New("not a detekt baseline (no <SmellBaseline> element)")
	}
	ids := map[string]bool{}
	rest := text
	for {
		open := strings.Index(rest, "<ID>")
		if open < 0 {
			return ids, nil
		}
		after := rest[open+4:]
		end := strings.Index(after, "</ID>")
		if end < 0 {
			return nil, errors.New("unterminated <ID>")
		}
		id, err := unescapeXML(after[:end])
		if err != nil {
			return nil, err
		}
		ids[id] = true
		rest = after[end+5:]
	}
}

// unescapeXML decodes XML character data: predefined entities and character references.
func unescapeXML(s string) (string, error) {
	var out strings.Builder
	rest := s
	for {
		amp := strings.IndexByte(rest, '&')
		if amp < 0 {
			out.WriteString(rest)
			return out.String(), nil
		}
		out.WriteString(rest[:amp])
		after := rest[amp+1:]
		semi := strings.IndexByte(after, ';')
		if semi < 0 {
			return "", fmt.Errorf("unterminated entity in `%s`", s)
		}
		entity := after[:semi]
		switch entity {
		case "lt":
			out.WriteByte('<')
		case "gt":
			out.WriteByte('>')
		case "amp":
			out.WriteByte('&')
		case "quot":
			out.WriteByte('"')
		case "apos":
			out.WriteByte('\'')
		default:
			var code uint64
			var err error
			switch {
			case strings.HasPrefix(entity, "#x"), strings.HasPrefix(entity, "#X"):
				code, err = strconv.ParseUint(entity[2:], 16, 32)
			case strings.HasPrefix(entity, "#"):
				code, err = strconv.ParseUint(entity[1:], 10, 32)
			default:
				return "", fmt.Errorf("unknown entity &%s;", entity)
			}
			if err != nil || code > 0x10FFFF || (code >= 0xD800 && code <= 0xDFFF) {
				return "", fmt.Errorf("invalid character reference &%s;", entity)
			}
			out.WriteRune(rune(code))
		}
		rest = after[semi+1:]
	}
}
