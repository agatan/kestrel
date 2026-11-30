package oracle

// stripMarkup removes the diagnostic markers of compiler test data (`<!A, B("x")!>...<!>`),
// as crates/ktrs_conformance strip_markup; false for malformed markup.

import (
	"os"
	"path/filepath"
	"strings"
)

func stripMarkup(text string) (string, bool) {
	var b strings.Builder
	depth := 0
	for i := 0; i < len(text); {
		if text[i] == '<' && i+1 < len(text) && text[i+1] == '!' {
			if i+2 < len(text) && text[i+2] == '>' {
				if depth == 0 {
					return "", false
				}
				depth--
				i += 3
				continue
			}
			j, inStr := i+2, false
			for ; j+1 < len(text); j++ {
				c := text[j]
				switch {
				case c == '"':
					inStr = !inStr
				case c == '\\' && inStr:
					j++
				case c == '!' && !inStr && text[j+1] == '>':
					goto closed
				}
			}
			return "", false
		closed:
			depth++
			i = j + 2
			continue
		}
		b.WriteByte(text[i])
		i++
	}
	return b.String(), depth == 0
}

// strippedCopies writes the files without diagnostic markup under dir (same relative
// layout, files with malformed markup copied as they are); the new paths.
func strippedCopies(dir string, files []string) ([]string, error) {
	out := make([]string, len(files))
	for i, f := range files {
		text, err := os.ReadFile(f)
		if err != nil {
			return nil, err
		}
		s, ok := stripMarkup(string(text))
		if !ok {
			s = string(text)
		}
		p := filepath.Join(dir, "stripped", f)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			return nil, err
		}
		if err := os.WriteFile(p, []byte(s), 0o644); err != nil {
			return nil, err
		}
		out[i] = p
	}
	return out, nil
}
