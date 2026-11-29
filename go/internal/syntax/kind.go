// Package syntax is the Go port of crates/ktrs_syntax: the Kotlin lexer and parser.
package syntax

//go:generate go run ./kindgen ../../../crates/ktrs_syntax/src/kind.rs kind_gen.go

// Kind is a token or node kind. The values, names and order are those of the Rust SyntaxKind
// (generated into kind_gen.go), so dumps of both implementations compare byte for byte.
type Kind uint16

// String is the Rust variant name (unique per kind).
func (k Kind) String() string {
	if k < LAST {
		return kindNames[k]
	}
	return "<invalid>"
}

// DebugName is the PSI debug name (`KtTokens` / `KtNodeTypes`), as in tree dumps.
func (k Kind) DebugName() string {
	if k < LAST {
		return debugNames[k]
	}
	return "<invalid>"
}

func (k Kind) IsToken() bool { return k < LAST_TOKEN }

func (k Kind) IsTrivia() bool {
	switch k {
	case WHITE_SPACE, EOL_COMMENT, BLOCK_COMMENT, SHEBANG_COMMENT, DOC_COMMENT:
		return true
	}
	return false
}

func (k Kind) IsComment() bool {
	switch k {
	case EOL_COMMENT, BLOCK_COMMENT, SHEBANG_COMMENT, DOC_COMMENT:
		return true
	}
	return false
}

// IsHardKeyword reports `KtTokens.KEYWORDS` membership by kind range, as in Rust.
func (k Kind) IsHardKeyword() bool { return k >= PACKAGE_KEYWORD && k <= AS_SAFE }

// IsSoftKeyword includes the modifier keywords.
func (k Kind) IsSoftKeyword() bool { return k >= FILE_KEYWORD && k <= ACTUAL_KEYWORD }

func (k Kind) IsKeyword() bool { return k.IsHardKeyword() || k.IsSoftKeyword() }

// TokenSet is a bit set over token kinds (IntelliJ `TokenSet`).
type TokenSet [3]uint64

// NewTokenSet panics on a node kind: token sets are built from constants at init time.
func NewTokenSet(kinds ...Kind) TokenSet {
	var s TokenSet
	for _, k := range kinds {
		if k >= 192 || !k.IsToken() {
			panic("TokenSet only contains tokens: " + k.String())
		}
		s[k/64] |= 1 << (k % 64)
	}
	return s
}

func (s TokenSet) Contains(k Kind) bool {
	return k < 192 && s[k/64]&(1<<(k%64)) != 0
}

func (s TokenSet) Union(o TokenSet) TokenSet { return TokenSet{s[0] | o[0], s[1] | o[1], s[2] | o[2]} }
func (s TokenSet) Intersect(o TokenSet) TokenSet {
	return TokenSet{s[0] & o[0], s[1] & o[1], s[2] & o[2]}
}
func (s TokenSet) Minus(o TokenSet) TokenSet {
	return TokenSet{s[0] &^ o[0], s[1] &^ o[1], s[2] &^ o[2]}
}
func (s TokenSet) With(k Kind) TokenSet { return s.Union(NewTokenSet(k)) }
