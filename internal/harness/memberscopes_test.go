package harness

import (
	"os"
	"strings"
	"testing"
)

// BenchmarkMemberScopeLoadAll builds the member scopes of every class of KESTREL_MEMBER_SCOPE_ROOTS
// (fresh session per iteration), for profiling.
func BenchmarkMemberScopeLoadAll(b *testing.B) {
	env := os.Getenv("KESTREL_MEMBER_SCOPE_ROOTS")
	if env == "" {
		b.Skip("KESTREL_MEMBER_SCOPE_ROOTS not set")
	}
	roots := strings.Split(env, ":")
	queries, err := JavaSymbolQueries(roots)
	if err != nil {
		b.Fatal(err)
	}
	MemberScopeLoadAll(roots, queries)
	b.ResetTimer()
	for range b.N {
		MemberScopeLoadAll(roots, queries)
	}
}
