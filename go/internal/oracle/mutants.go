package oracle

import (
	"fmt"
	"math/rand/v2"
	"os"
	"path/filepath"
	"strings"

	"github.com/agatan/ktrs/go/internal/syntax"
)

// mutantInserts are fragments that break the grammar in ways error recovery must handle.
var mutantInserts = []string{"{", "}", "(", ")", "[", "]", "<", ">", ",", ":", ";", "=", "->", "\"", "\"\"\"", "${", "$", "@", "?", ".", "!!", "?:",
	"fun", "val", "var", "class", "object", "when", "if", "else", "in", "is", "as", "by", "get", "set", "where", "context", "enum",
	"\n", " ", "`", "/*", "*/", "//", "'", "#", "\\", "..", "::", "&", "|", "x", "1", "1.", "0x"}

// WriteMutants writes n mutants of randomly chosen corpus files into dir: each copy has one to
// three token-level edits (delete, duplicate, swap with the next token, insert a fragment).
// Edits are at token boundaries, so the mutants stay valid UTF-8. The same seed gives the same
// mutants.
func WriteMutants(dir string, files []string, n int, seed uint64) ([]string, error) {
	rng := rand.New(rand.NewPCG(seed, seed^0x9e3779b97f4a7c15))
	out := make([]string, 0, n)
	var lx syntax.Lexer
	for i := range n {
		f := files[rng.IntN(len(files))]
		src, err := os.ReadFile(f)
		if err != nil {
			return nil, err
		}
		if len(src) > 64<<10 {
			src = src[:0] // keep the run fast; still a valid (empty) input
		}
		text := string(src)
		for range 1 + rng.IntN(3) {
			t, err := lx.Tokenize([]byte(text))
			if err != nil {
				return nil, err
			}
			if t.Len() == 0 {
				text = mutantInserts[rng.IntN(len(mutantInserts))]
				continue
			}
			k := rng.IntN(t.Len())
			a, b := t.Range(k)
			tok := text[a:b]
			switch rng.IntN(4) {
			case 0:
				text = text[:a] + text[b:]
			case 1:
				text = text[:b] + tok + text[b:]
			case 2:
				if k+1 < t.Len() {
					_, c := t.Range(k + 1)
					text = text[:a] + text[b:c] + tok + text[c:]
				}
			default:
				text = text[:a] + mutantInserts[rng.IntN(len(mutantInserts))] + text[a:]
			}
		}
		ext := ".kt"
		if strings.HasSuffix(f, ".kts") {
			ext = ".kts"
		}
		p := filepath.Join(dir, fmt.Sprintf("m%05d%s", i, ext))
		if err := os.WriteFile(p, []byte(text), 0o644); err != nil {
			return nil, err
		}
		out = append(out, p)
	}
	return out, nil
}
