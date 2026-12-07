package harness

import (
	"github.com/agatan/kestrel/internal/sema"
)

// javaBuildAll builds every listed class in a fresh session: the numbers found and failed.
func javaBuildAll(roots, sources []string, ids []sema.ClassId) (found, failed int) {
	s := JavaSession(roots, sources)
	for _, id := range ids {
		c, err := s.FindClass(id)
		switch {
		case err != nil:
			failed++
		case c != nil:
			found++
		}
	}
	return found, failed
}
