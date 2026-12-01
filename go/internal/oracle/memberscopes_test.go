package oracle

import (
	"os"
	"slices"
	"strings"
	"testing"
)

// builtinScopeQueries are the built-in classes (from .kotlin_builtins, not class files) whose
// scopes are also compared: mapped JDK members, renamed and erased built-ins.
var builtinScopeQueries = []string{"class kotlin/Any", "class kotlin/String", "class kotlin/CharSequence", "class kotlin/Number",
	"class kotlin/Int", "class kotlin/Enum", "class kotlin/Throwable", "class kotlin/Array", "class kotlin/collections/Collection",
	"class kotlin/collections/List", "class kotlin/collections/MutableList", "class kotlin/collections/Map",
	"class kotlin/collections/MutableMap", "class kotlin/collections/Set", "class kotlin/collections/MutableCollection",
	"class kotlin/collections/Iterable", "class kotlin/collections/Map.Entry", "class kotlin/Comparable"}

// The use-site member scopes (members by name with their direct overridden members,
// constructors, Java static scopes) of the classes of Java and Kotlin jars render like the Rust
// ktrs_resolve::member_scopes. KTRS_MEMBER_SCOPE_ROOTS (colon-separated) replaces the roots
// (the Java symbol roots by default); KTRS_MEMBER_SCOPE_FILTER keeps the queries containing it.
func TestMemberScopesMatchRust(t *testing.T) {
	bin := requireBinary(t, "KTRS_ORACLE", "ktrs-oracle")
	var roots []string
	if env := os.Getenv("KTRS_MEMBER_SCOPE_ROOTS"); env != "" {
		roots = strings.Split(env, ":")
	} else {
		roots = javaSymbolRoots(t)
	}
	queries, err := JavaSymbolQueries(roots)
	if err != nil {
		t.Fatal(err)
	}
	queries = append(builtinScopeQueries, queries...)
	if f := os.Getenv("KTRS_MEMBER_SCOPE_FILTER"); f != "" {
		queries = slices.DeleteFunc(queries, func(q string) bool { return !strings.Contains(q, f) })
	}
	n, bad, err := CompareMemberScopes(bin, t.TempDir(), roots, queries)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("%d/%d blocks identical (%d queries)", n-len(bad), n, len(queries))
	// Differences where Go follows kotlinc (docs/GO_REWRITE.md).
	applyPinnedDiffs(t, loadPinnedDiffs(t, "pinned_member_scope_diffs.txt"), queries, bad)
	reportBlocks(t, bad, "KTRS_MEMBER_SCOPE_DIFF")
}

// BenchmarkMemberScopeLoadAll builds the member scopes of every class of KTRS_MEMBER_SCOPE_ROOTS
// (fresh session per iteration), for profiling.
func BenchmarkMemberScopeLoadAll(b *testing.B) {
	env := os.Getenv("KTRS_MEMBER_SCOPE_ROOTS")
	if env == "" {
		b.Skip("KTRS_MEMBER_SCOPE_ROOTS not set")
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
