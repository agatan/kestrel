package lint

import "testing"

// has: the baseline lists id (its key).
func (b *Baseline) has(id string) bool { return b.entries[id] > 0 }

func TestBaselineReadsBothIssueListsAndUnescapes(t *testing.T) {
	ids, err := parseBaseline("<?xml version='1.0' encoding='utf-8'?>\n<SmellBaseline>\n  <ManuallySuppressedIssues>\n    <ID>A:F.kt:x</ID>\n  </ManuallySuppressedIssues>\n  <CurrentIssues>\n    <ID>B:F.kt:C$fun f: List&lt;Int&gt; &amp; &quot;s&quot; &#39;</ID>\n  </CurrentIssues>\n</SmellBaseline>\n")
	if err != nil {
		t.Fatal(err)
	}
	if !ids.has("A:F.kt:x") || !ids.has("B:F.kt:C$fun f: List<Int> & \"s\" '") || len(ids.entries) != 2 {
		t.Errorf("%v", ids.entries)
	}
	if _, err := parseBaseline("<checkstyle/>"); err == nil {
		t.Error("accepted a non-baseline")
	}
}

func TestBaselineIgnoresCommentsAndRejectsMalformedXML(t *testing.T) {
	ids, err := parseBaseline("<SmellBaseline>\n  <!-- <ID>Hidden:F.kt:x</ID> -->\n  <CurrentIssues>\n    <ID>A:F.kt:x</ID>\n  </CurrentIssues>\n  <Other><ID>B:F.kt:y</ID></Other>\n</SmellBaseline>\n")
	if err != nil {
		t.Fatal(err)
	}
	if len(ids.entries) != 1 || !ids.has("A:F.kt:x") {
		t.Errorf("%v", ids.entries)
	}
	for _, bad := range []string{
		"<SmellBaseline><CurrentIssues><ID>A</ID></CurrentIssues>",
		"<SmellBaseline><CurrentIssues><ID>A&bogus;</ID></CurrentIssues></SmellBaseline>",
		"<SmellBaseline></SmellBaseline><Extra/>",
		"<checkstyle/>",
	} {
		if _, err := parseBaseline(bad); err == nil {
			t.Errorf("accepted %q", bad)
		}
	}
}
