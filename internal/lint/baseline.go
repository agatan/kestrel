package lint

// Baselines: findings a baseline lists are not reported. Two formats are read, chosen by the
// content: kestrel's own (JSON, written by --write-baseline: entries of rule, file relative to
// the project and detekt's entity signature, so they survive edits that move lines), and
// detekt's baseline.xml, a port of crates/kestrel/src/baseline.rs, itself of
// detekt-core/src/main/kotlin/dev/detekt/core/baseline (DefaultBaseline, BaselineFormat;
// Copyright detekt contributors, Apache License 2.0; modified: translated to Rust, then to Go).
// kestrel additions: writing baselines and the entries that suppressed nothing (Stale,
// --fail-on-stale-baseline).

import (
	"bytes"
	"cmp"
	"encoding/json"
	"encoding/xml"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
)

// Baseline is a loaded baseline file. A listed finding is never reported, however often it
// occurs (detekt's DefaultBaseline.contains); for the stale check each entry is used by one
// finding, so an entry listed n times (count n) needs n findings to be fully used.
type Baseline struct {
	Path string
	// detekt: detekt's XML format, keyed by Issue.BaselineID; else kestrel's, keyed by entryOf.
	detekt bool
	// base is the directory the files of kestrel's format are relative to.
	base string
	// entries are the number of entries of each key.
	entries map[string]int
	// manual are the ids of detekt's <ManuallySuppressedIssues> (kept by WriteBaseline).
	manual []string
	mu     sync.Mutex
	// matched are the findings each key suppressed so far.
	matched map[string]int
	// counted are the findings already matched: the same finding reported again (two detekt
	// tasks linting one file share the baseline) uses no second entry.
	counted map[findingID]bool
}

// findingID identifies a finding by file, rule and range.
type findingID struct {
	path, ruleSet, rule              string
	line, column, endLine, endColumn uint32
}

// LoadBaseline reads a baseline: detekt's XML when the file starts with `<`, else kestrel's
// format, whose files are relative to base (the project directory).
func LoadBaseline(path, base string) (*Baseline, error) {
	text, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var b *Baseline
	utf8BOM := []byte{0xEF, 0xBB, 0xBF}
	if bytes.HasPrefix(bytes.TrimPrefix(bytes.TrimSpace(text), utf8BOM), []byte("<")) {
		b, err = parseBaseline(string(text))
	} else {
		b, err = parseNativeBaseline(text)
	}
	if err != nil {
		return nil, fmt.Errorf("%s: %w", path, err)
	}
	b.Path, b.base, b.matched, b.counted = path, base, map[string]int{}, map[findingID]bool{}
	return b, nil
}

// nativeBaselineVersion is the version of kestrel's baseline format.
const nativeBaselineVersion = 1

// nativeBaseline is kestrel's baseline document.
type nativeBaseline struct {
	Version *int          `json:"kestrelBaseline"`
	Issues  []nativeEntry `json:"issues"`
}

// nativeEntry is one baselined finding: the rule as reports print it (`ruleSet:RuleId`), the
// file relative to the project directory with `/` separators, detekt's entity signature of the
// element (the declaration path, independent of line numbers) and how many findings it covers.
type nativeEntry struct {
	Rule      string `json:"rule"`
	File      string `json:"file"`
	Signature string `json:"signature"`
	Count     int    `json:"count,omitempty"`
}

// key is the entry's key in Baseline.entries, also how Stale shows it.
func (e nativeEntry) key() string { return fmt.Sprintf("%q %q %q", e.Rule, e.File, e.Signature) }

func parseNativeBaseline(text []byte) (*Baseline, error) {
	var doc nativeBaseline
	d := json.NewDecoder(bytes.NewReader(text))
	d.DisallowUnknownFields()
	if err := d.Decode(&doc); err != nil {
		return nil, fmt.Errorf("not a kestrel baseline (JSON) or a detekt baseline (XML): %w", err)
	}
	if _, err := d.Token(); err != io.EOF {
		return nil, errors.New("malformed kestrel baseline: content after the document")
	}
	if doc.Version == nil || *doc.Version != nativeBaselineVersion {
		return nil, fmt.Errorf(`not a kestrel baseline of version %d ("kestrelBaseline": %d)`, nativeBaselineVersion, nativeBaselineVersion)
	}
	b := &Baseline{entries: map[string]int{}}
	for _, e := range doc.Issues {
		if e.Rule == "" || e.File == "" || e.Count < 0 {
			return nil, fmt.Errorf("malformed kestrel baseline entry %+v: rule and file are required, count is positive", e)
		}
		b.entries[e.key()] += max(e.Count, 1)
	}
	return b, nil
}

// entryOf is the entry of an issue in kestrel's format.
func entryOf(base string, i *Issue) nativeEntry {
	return nativeEntry{Rule: i.RuleSet + ":" + i.Rule, File: relativeFile(base, i.Path), Signature: i.Signature}
}

// relativeFile is path relative to base with `/` separators; a path outside base stays
// absolute. Symbolic links are resolved when the plain paths do not nest (a base given
// canonical, files given through a link).
func relativeFile(base, path string) string {
	abs, err := filepath.Abs(path)
	if err != nil {
		return filepath.ToSlash(path)
	}
	rel := func(base, abs string) (string, bool) {
		r, err := filepath.Rel(base, abs)
		if err != nil || r == ".." || strings.HasPrefix(r, "../") {
			return "", false
		}
		return filepath.ToSlash(r), true
	}
	if r, ok := rel(base, abs); ok {
		return r
	}
	if cb, err := filepath.EvalSymlinks(base); err == nil {
		if ca, err := filepath.EvalSymlinks(abs); err == nil {
			if r, ok := rel(cb, ca); ok {
				return r
			}
		}
	}
	return filepath.ToSlash(abs)
}

// smellBaseline is detekt's BaselineFormat document.
type smellBaseline struct {
	XMLName xml.Name `xml:"SmellBaseline"`
	Manual  []string `xml:"ManuallySuppressedIssues>ID"`
	Current []string `xml:"CurrentIssues>ID"`
}

// parseBaseline reads a baseline with an XML parser: IDs in comments or outside the two lists
// do not count, and a malformed document is an error (it never hides findings by accident).
func parseBaseline(text string) (*Baseline, error) {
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
	b := &Baseline{detekt: true, entries: map[string]int{}, manual: doc.Manual}
	for _, id := range append(slices.Clone(doc.Manual), doc.Current...) {
		b.entries[id]++
	}
	return b, nil
}

// key is the issue's key in the baseline's format.
func (b *Baseline) key(i *Issue) string {
	if b.detekt {
		return i.BaselineID()
	}
	return entryOf(b.base, i).key()
}

// Contains: the baseline lists the issue.
func (b *Baseline) Contains(i *Issue) bool { return b.entries[b.key(i)] > 0 }

// Suppresses is whether the baseline lists the issue (detekt BaselineResultMapping
// .filterByBaseline), recording the match for Stale. A finding whose auto-correction was
// written to the file (fixed) is gone after this run: it uses no entry, so the entry of a
// violation --auto-correct removed is stale.
func (b *Baseline) Suppresses(i *Issue, fixed bool) bool {
	key := b.key(i)
	if b.entries[key] == 0 {
		return false
	}
	if !(fixed && i.AutoCorrected) {
		id := findingID{i.Path, i.RuleSet, i.Rule, i.Line, i.Column, i.EndLine, i.EndColumn}
		b.mu.Lock()
		if !b.counted[id] {
			b.counted[id] = true
			b.matched[key]++
		}
		b.mu.Unlock()
	}
	return true
}

// Stale are the entries no finding of the run used, sorted: detekt's ids, or the quoted rule,
// file and signature of kestrel's format (an entry of count n that m < n findings matched is in
// the list n-m times). Meaningful only after a run over every file the baseline covers.
func (b *Baseline) Stale() []string {
	b.mu.Lock()
	defer b.mu.Unlock()
	var out []string
	for key, n := range b.entries {
		for range n - min(n, b.matched[key]) {
			out = append(out, key)
		}
	}
	slices.Sort(out)
	return out
}

// WithoutBaselined are issues without those the baseline suppresses (fixed: see Suppresses).
func WithoutBaselined(issues []Issue, b *Baseline, fixed bool) []Issue {
	return slices.DeleteFunc(issues, func(i Issue) bool { return b.Suppresses(&i, fixed) })
}

// WriteBaseline writes the issues to a baseline (--write-baseline): detekt's XML when path ends
// in `.xml`, else kestrel's format (files relative to base). Findings whose auto-correction was
// written (fixed) are left out, as they are gone; @Suppress-ed findings are never issues. The
// issues need Signatures. The result is sorted, so the same findings write the same file. It
// returns the number of findings written. An existing detekt baseline keeps its
// <ManuallySuppressedIssues>, as detekt's createBaseline does; an existing file that is not a
// baseline of the format is an error and stays as it is.
func WriteBaseline(path, base string, issues []Issue, fixed bool) (int, error) {
	var kept []*Issue
	for i := range issues {
		if !(fixed && issues[i].AutoCorrected) {
			kept = append(kept, &issues[i])
		}
	}
	var text []byte
	var err error
	if strings.EqualFold(filepath.Ext(path), ".xml") {
		text, err = detektBaselineText(path, kept)
	} else {
		text, err = nativeBaselineText(path, base, kept)
	}
	if err != nil {
		return 0, err
	}
	return len(kept), writeFileAtomic(path, text)
}

// writeFileAtomic replaces path with text through a temporary file in the same directory: an
// interrupted or failed write leaves the old file as it was.
func writeFileAtomic(path string, text []byte) (err error) {
	tmp, err := os.CreateTemp(filepath.Dir(path), "."+filepath.Base(path)+".*.tmp")
	if err != nil {
		return err
	}
	defer func() {
		if err != nil {
			if rmErr := os.Remove(tmp.Name()); rmErr != nil && !errors.Is(rmErr, os.ErrNotExist) {
				err = errors.Join(err, rmErr)
			}
		}
	}()
	if _, err = tmp.Write(text); err != nil {
		return errors.Join(err, tmp.Close())
	}
	if err = tmp.Chmod(0o644); err != nil {
		return errors.Join(err, tmp.Close())
	}
	if err = tmp.Close(); err != nil {
		return err
	}
	return os.Rename(tmp.Name(), path)
}

func nativeBaselineText(path, base string, issues []*Issue) ([]byte, error) {
	switch old, err := LoadBaseline(path, base); {
	case err == nil && old.detekt:
		return nil, fmt.Errorf("%s is a detekt baseline: write it with a .xml path (not overwritten)", path)
	case err != nil && !errors.Is(err, os.ErrNotExist):
		return nil, fmt.Errorf("%w (not overwritten)", err)
	}
	counts := map[nativeEntry]int{}
	for _, i := range issues {
		counts[entryOf(base, i)]++
	}
	entries := make([]nativeEntry, 0, len(counts))
	for e, n := range counts {
		if n > 1 {
			e.Count = n
		}
		entries = append(entries, e)
	}
	slices.SortFunc(entries, func(a, b nativeEntry) int {
		return cmp.Or(strings.Compare(a.File, b.File), strings.Compare(a.Rule, b.Rule), strings.Compare(a.Signature, b.Signature))
	})
	// One entry per line: a diff shows the findings added and removed.
	var out bytes.Buffer
	fmt.Fprintf(&out, `{
  "kestrelBaseline": %d,
  "issues": [`, nativeBaselineVersion)
	for i, e := range entries {
		var line bytes.Buffer
		enc := json.NewEncoder(&line)
		enc.SetEscapeHTML(false)
		if err := enc.Encode(e); err != nil {
			return nil, err
		}
		sep := ","
		if i == len(entries)-1 {
			sep = ""
		}
		fmt.Fprintf(&out, `
    %s%s`, bytes.TrimSpace(line.Bytes()), sep)
	}
	if len(entries) > 0 {
		out.WriteString(`
  `)
	}
	out.WriteString(`]
}
`)
	return out.Bytes(), nil
}

func detektBaselineText(path string, issues []*Issue) ([]byte, error) {
	var manual []string
	switch old, err := LoadBaseline(path, ""); {
	case err == nil && !old.detekt:
		return nil, fmt.Errorf("%s is a kestrel baseline: write it with a path not ending in .xml (not overwritten)", path)
	case err == nil:
		manual = old.manual
	case !errors.Is(err, os.ErrNotExist):
		return nil, fmt.Errorf("%w (not overwritten)", err)
	}
	ids := make([]string, len(issues))
	for i, issue := range issues {
		ids[i] = issue.BaselineID()
	}
	slices.Sort(ids)
	// detekt's baseline lists each id once.
	ids = slices.Compact(ids)
	var b bytes.Buffer
	fmt.Fprintln(&b, `<?xml version="1.0" ?>`)
	fmt.Fprintln(&b, "<SmellBaseline>")
	list := func(name string, ids []string) error {
		if len(ids) == 0 {
			fmt.Fprintln(&b, "  <"+name+"/>")
			return nil
		}
		fmt.Fprintln(&b, "  <"+name+">")
		for _, id := range ids {
			b.WriteString("    <ID>")
			if err := xml.EscapeText(&b, []byte(id)); err != nil {
				return err
			}
			fmt.Fprintln(&b, "</ID>")
		}
		fmt.Fprintln(&b, "  </"+name+">")
		return nil
	}
	if err := list("ManuallySuppressedIssues", manual); err != nil {
		return nil, err
	}
	if err := list("CurrentIssues", ids); err != nil {
		return nil, err
	}
	fmt.Fprintln(&b, "</SmellBaseline>")
	return b.Bytes(), nil
}
