package check

import "testing"

func TestBaselineReadsBothIssueListsAndUnescapes(t *testing.T) {
	ids, err := parseBaseline("<?xml version='1.0' encoding='utf-8'?>\n<SmellBaseline>\n  <ManuallySuppressedIssues>\n    <ID>A:F.kt:x</ID>\n  </ManuallySuppressedIssues>\n  <CurrentIssues>\n    <ID>B:F.kt:C$fun f: List&lt;Int&gt; &amp; &quot;s&quot; &#39;</ID>\n  </CurrentIssues>\n</SmellBaseline>\n")
	if err != nil {
		t.Fatal(err)
	}
	if !ids["A:F.kt:x"] || !ids["B:F.kt:C$fun f: List<Int> & \"s\" '"] || len(ids) != 2 {
		t.Errorf("%v", ids)
	}
	if _, err := parseBaseline("<checkstyle/>"); err == nil {
		t.Error("accepted a non-baseline")
	}
}
