package syntax

import "testing"

// IsTrivia and IsComment are range checks over the kind order of kind.rs.
func TestTriviaKindsAreContiguous(t *testing.T) {
	trivia := map[Kind]bool{WHITE_SPACE: true, EOL_COMMENT: true, BLOCK_COMMENT: true, SHEBANG_COMMENT: true, DOC_COMMENT: true}
	for k := Kind(0); k < LAST; k++ {
		if k.IsTrivia() != trivia[k] {
			t.Errorf("%v: IsTrivia %v", k, k.IsTrivia())
		}
		if k.IsComment() != (trivia[k] && k != WHITE_SPACE) {
			t.Errorf("%v: IsComment %v", k, k.IsComment())
		}
	}
}
