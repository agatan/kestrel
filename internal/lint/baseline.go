package lint

// detekt baselines (baseline.xml): findings whose baseline id is listed are not reported. Port
// of crates/ktrs/src/baseline.rs, itself of detekt-core/src/main/kotlin/dev/detekt/core/baseline
// (DefaultBaseline, BaselineFormat reading; Copyright detekt contributors, Apache License 2.0;
// modified: translated to Rust, then to Go). Creating or updating baselines is not supported.

import (
	"encoding/xml"
	"errors"
	"fmt"
	"io"
	"os"
	"slices"
	"strings"
)

// LoadBaseline reads the ids of <ManuallySuppressedIssues> and <CurrentIssues>
// (DefaultBaseline.contains).
func LoadBaseline(path string) (map[string]bool, error) {
	text, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	ids, err := parseBaseline(string(text))
	if err != nil {
		return nil, fmt.Errorf("%s: %w", path, err)
	}
	return ids, nil
}

// smellBaseline is detekt's BaselineFormat document.
type smellBaseline struct {
	XMLName xml.Name `xml:"SmellBaseline"`
	Manual  []string `xml:"ManuallySuppressedIssues>ID"`
	Current []string `xml:"CurrentIssues>ID"`
}

// parseBaseline reads a baseline with an XML parser: IDs in comments or outside the two lists
// do not count, and a malformed document is an error (it never hides findings by accident).
func parseBaseline(text string) (map[string]bool, error) {
	var doc smellBaseline
	d := xml.NewDecoder(strings.NewReader(text))
	if err := d.Decode(&doc); err != nil {
		var se *xml.UnmarshalError
		if errors.As(err, &se) || strings.Contains(err.Error(), "expected element type <SmellBaseline>") {
			return nil, errors.New("not a detekt baseline (no <SmellBaseline> element)")
		}
		return nil, fmt.Errorf("malformed baseline: %w", err)
	}
	// Nothing but whitespace, comments and processing instructions may follow the root.
	for {
		tok, err := d.Token()
		if err == io.EOF {
			break
		}
		if err != nil {
			return nil, fmt.Errorf("malformed baseline: %w", err)
		}
		switch t := tok.(type) {
		case xml.CharData:
			if len(strings.TrimSpace(string(t))) > 0 {
				return nil, errors.New("malformed baseline: text after the root element")
			}
		case xml.Comment, xml.ProcInst:
		default:
			return nil, errors.New("malformed baseline: content after the root element")
		}
	}
	ids := map[string]bool{}
	for _, id := range append(doc.Manual, doc.Current...) {
		ids[id] = true
	}
	return ids, nil
}

// WithoutBaselined are issues without those whose baseline id (Issue.BaselineID: the engine
// needs Signatures) is in ids (detekt BaselineResultMapping.filterByBaseline).
func WithoutBaselined(issues []Issue, ids map[string]bool) []Issue {
	return slices.DeleteFunc(issues, func(i Issue) bool { return ids[i.BaselineID()] })
}
