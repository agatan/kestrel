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

func TestBaselineIgnoresCommentsAndRejectsMalformedXML(t *testing.T) {
	ids, err := parseBaseline("<SmellBaseline>\n  <!-- <ID>Hidden:F.kt:x</ID> -->\n  <CurrentIssues>\n    <ID>A:F.kt:x</ID>\n  </CurrentIssues>\n  <Other><ID>B:F.kt:y</ID></Other>\n</SmellBaseline>\n")
	if err != nil {
		t.Fatal(err)
	}
	if len(ids) != 1 || !ids["A:F.kt:x"] {
		t.Errorf("%v", ids)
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
