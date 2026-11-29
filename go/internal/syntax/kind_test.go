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

// The keyword tables extracted from kind.rs agree with the kinds: every soft keyword's debug name
// is its text, every hard keyword (KEYWORDS) resolves by its debug name, and the modifier
// keywords are keywords.
func TestKeywordTablesAgreeWithKinds(t *testing.T) {
	for k := FILE_KEYWORD; k <= ACTUAL_KEYWORD; k++ {
		if got, ok := SoftKeywordFromText([]byte(k.DebugName())); !ok || got != k {
			t.Errorf("SoftKeywordFromText(%q) = %v, %v", k.DebugName(), got, ok)
		}
	}
	for k := Kind(0); k < LAST_TOKEN; k++ {
		if KEYWORDS.Contains(k) {
			if got, ok := KeywordFromDebugName([]byte(k.DebugName())); !ok || got != k {
				t.Errorf("KeywordFromDebugName(%q) = %v, %v", k.DebugName(), got, ok)
			}
		}
		if MODIFIER_KEYWORDS.Contains(k) && !KEYWORDS.Contains(k) && !k.IsSoftKeyword() {
			t.Errorf("modifier %v is not a keyword", k)
		}
		if _, ok := SoftKeywordFromText([]byte(k.DebugName())); ok != k.IsSoftKeyword() && k.IsToken() && k != IDENTIFIER {
			t.Errorf("%v: soft keyword table and range disagree", k)
		}
	}
}
