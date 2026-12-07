package harness

// The everyday-error corpus (testdata/everyday, see its README.md): self-written Kotlin files
// with one everyday mistake each, and valid look-alikes, with the diagnostics of released
// kotlinc 2.4.21 next to each case (scripts/everyday_expectations.sh). This test runs kestrel on
// every case and measures how many of kotlinc's rejections and diagnostics kestrel reproduces.
//
// It is a ratchet: testdata/everyday/KNOWN_GAPS.txt lists every current difference. The test
// fails when a difference is not on the list (a regression, or a new case) and when a listed
// difference is gone (the list must be shortened), so the numbers can only improve.
//
// Differences, per case:
//   - missed: kotlinc reports it, kestrel does not (same factory at the same line:column).
//   - extra: kestrel reports an error kotlinc does not report, in a case kotlinc rejects (the
//     verdict is right, the diagnostic is not kotlinc's); or a warning in a valid case.
//   - false-alarm: kestrel reports an error in a case kotlinc accepts.
//   - message: same factory and position, another first line of the message.
//   - crash: kestrel fails with an internal error (the diagnostics of the case are not compared).
//
// kotlinc prints no warnings for a module with errors, so warnings are compared in valid cases
// only.
//
// Environment:
//   - KESTREL_EVERYDAY_REPORT=1 prints the report (totals, per-kind table, missed factories ranked by
//     number of cases); KESTREL_EVERYDAY_OUT=<file> writes it to a file.
//   - KESTREL_EVERYDAY_FILTER=<substring of kind/name> runs a subset.
//   - KESTREL_EVERYDAY_DIR=<corpus root> measures another corpus of the same layout: the report is
//     produced, nothing is compared with a list.
//   - KESTREL_EVERYDAY_DIFFS=<file> writes every current difference, one per line in the format of
//     KNOWN_GAPS.txt (to compare two runs).
//   - KESTREL_EVERYDAY_BLESS=1 rewrites KNOWN_GAPS.txt from the current differences. It never adds a
//     false-alarm or a crash: those are added by hand, after a look at the case.

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strconv"
	"strings"
	"testing"
	"unicode/utf8"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/checkers"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

const knownGaps = "KNOWN_GAPS.txt"

// everydayKey is a diagnostic position and factory; file is empty in single-file cases.
type everydayKey struct {
	file         string
	line, column int
	error        bool
	factory      string
}

func (k everydayKey) String() string {
	severity := "warning"
	if k.error {
		severity = "error"
	}
	file := ""
	if k.file != "" {
		file = k.file + ":"
	}
	return fmt.Sprintf("%s: %s%d:%d [%s]", severity, file, k.line, k.column, k.factory)
}

func (k everydayKey) less(o everydayKey) bool {
	if k.file != o.file {
		return k.file < o.file
	}
	if k.line != o.line {
		return k.line < o.line
	}
	if k.column != o.column {
		return k.column < o.column
	}
	if k.error != o.error {
		return !k.error
	}
	return k.factory < o.factory
}

// everydayDiagnostics are the diagnostics of one case: key -> first line of the message. Several
// diagnostics of one factory at one position are one entry with their messages sorted and joined
// by " // ", so the comparison does not depend on the order they were reported in.
type everydayDiagnostics map[everydayKey]string

func groupDiagnostics(keys []everydayKey, messages []string) everydayDiagnostics {
	grouped := map[everydayKey][]string{}
	for i, k := range keys {
		grouped[k] = append(grouped[k], messages[i])
	}
	out := everydayDiagnostics{}
	for k, ms := range grouped {
		sort.Strings(ms)
		out[k] = strings.Join(slices.Compact(ms), " // ")
	}
	return out
}

func (d everydayDiagnostics) sortedKeys() []everydayKey {
	keys := make([]everydayKey, 0, len(d))
	for k := range d {
		keys = append(keys, k)
	}
	sort.Slice(keys, func(i, j int) bool { return keys[i].less(keys[j]) })
	return keys
}

type everydayCase struct {
	// id is <kind>/<name> or <kind>/valid/<name>.
	id, kind string
	valid    bool
	// files are (file name, text), Kotlin and Java.
	files [][2]string
	// directory: several source files, diagnostics carry their file name.
	directory bool
	expected  everydayDiagnostics
}

// parseExpectation parses `<severity>: [<file>:]<line>:<col> [FACTORY] <message>` (written by
// scripts/everyday/EverydayKotlinc.java).
func parseExpectation(line string) (everydayKey, string, bool) {
	severity, rest, ok := strings.Cut(line, ": ")
	if !ok || (severity != "error" && severity != "warning") {
		return everydayKey{}, "", false
	}
	position, rest, ok := strings.Cut(rest, " [")
	if !ok {
		return everydayKey{}, "", false
	}
	factory, message, ok := strings.Cut(rest, "] ")
	if !ok {
		return everydayKey{}, "", false
	}
	parts := strings.Split(position, ":")
	if len(parts) < 2 || len(parts) > 3 {
		return everydayKey{}, "", false
	}
	column, err1 := strconv.Atoi(parts[len(parts)-1])
	lineNo, err2 := strconv.Atoi(parts[len(parts)-2])
	if err1 != nil || err2 != nil {
		return everydayKey{}, "", false
	}
	file := ""
	if len(parts) == 3 {
		file = parts[0]
	}
	return everydayKey{file: file, line: lineNo, column: column, error: severity == "error", factory: factory}, message, true
}

func sortedEntries(t *testing.T, dir string) []string {
	t.Helper()
	entries, err := os.ReadDir(dir)
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, e := range entries {
		out = append(out, filepath.Join(dir, e.Name()))
	}
	sort.Strings(out)
	return out
}

func isDir(p string) bool {
	info, err := os.Stat(p)
	return err == nil && info.IsDir()
}

func readText(t *testing.T, p string) string {
	t.Helper()
	b, err := os.ReadFile(p)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func loadEverydayCase(t *testing.T, root, source string) everydayCase {
	t.Helper()
	directory := isDir(source)
	rel, err := filepath.Rel(root, strings.TrimSuffix(source, ".kt"))
	if err != nil {
		t.Fatal(err)
	}
	id := filepath.ToSlash(rel)
	var files [][2]string
	if directory {
		for _, p := range sortedEntries(t, source) {
			if strings.HasSuffix(p, ".kt") || strings.HasSuffix(p, ".java") {
				files = append(files, [2]string{filepath.Base(p), readText(t, p)})
			}
		}
	} else {
		files = [][2]string{{filepath.Base(source), readText(t, source)}}
	}
	if !slices.ContainsFunc(files, func(f [2]string) bool { return strings.HasSuffix(f[0], ".kt") }) {
		t.Fatalf("%s: no Kotlin file", id)
	}
	expectation := filepath.Join(root, id+".txt")
	if _, err := os.Stat(expectation); err != nil {
		t.Fatalf("%s: no expectation file; run scripts/everyday_expectations.sh", id)
	}
	var keys []everydayKey
	var messages []string
	for _, line := range strings.Split(strings.TrimSuffix(readText(t, expectation), "\n"), "\n") {
		if line == "" {
			continue
		}
		k, m, ok := parseExpectation(line)
		if !ok {
			t.Fatalf("%s: malformed expectation line: %s", expectation, line)
		}
		keys = append(keys, k)
		messages = append(messages, m)
	}
	expected := groupDiagnostics(keys, messages)
	valid := strings.Contains(id, "/valid/")
	rejected := false
	for k := range expected {
		rejected = rejected || k.error
	}
	if valid == rejected {
		t.Fatalf("%s: a case under valid/ must have no kotlinc error, any other case at least one", id)
	}
	kind, _, _ := strings.Cut(id, "/")
	return everydayCase{id: id, kind: kind, valid: valid, files: files, directory: directory, expected: expected}
}

// loadEverydayCases lists <kind>/<name>.kt, <kind>/<name>/, and the same under <kind>/valid/.
func loadEverydayCases(t *testing.T, root string) []everydayCase {
	t.Helper()
	isCase := func(p string) bool { return isDir(p) || strings.HasSuffix(p, ".kt") }
	var cases []everydayCase
	for _, kind := range sortedEntries(t, root) {
		if !isDir(kind) {
			continue
		}
		for _, entry := range sortedEntries(t, kind) {
			if filepath.Base(entry) == "valid" {
				for _, p := range sortedEntries(t, entry) {
					if isCase(p) {
						cases = append(cases, loadEverydayCase(t, root, p))
					}
				}
			} else if isCase(entry) {
				cases = append(cases, loadEverydayCase(t, root, entry))
			}
		}
	}
	return cases
}

// everydaySettings: kestrel runs as the kotlinc release the expectations come from (baseline 2.4.21
// of scripts/everyday_expectations.sh: language version, positions and checker behavior).
var everydaySettings = &checkers.DiagnosticSettings{CompilerVersion: checkers.CompilerVersion{Major: 2, Minor: 4, Patch: 21}, HasCompilerVersion: true}

// runEveryday is the diagnostics of kestrel for a case (one module over kotlin-stdlib and the JDK;
// diagnostics without a range are not reported), or the internal error.
func runEveryday(c everydayCase, classpath []string) (out everydayDiagnostics, err error) {
	defer func() {
		if v := recover(); v != nil {
			out, err = nil, fmt.Errorf("panic: %v", v)
		}
	}()
	// Kotlin files first: they get the FileIds, in this order.
	var kotlin, files []resolver.MemoryFile
	for _, f := range c.files {
		if strings.HasSuffix(f[0], ".kt") {
			kotlin = append(kotlin, resolver.MemoryFile{Name: f[0], Text: f[1]})
		}
	}
	files = append(files, kotlin...)
	for _, f := range c.files {
		if strings.HasSuffix(f[0], ".java") {
			files = append(files, resolver.MemoryFile{Name: f[0], Text: f[1]})
		}
	}
	m := resolver.MemoryModule{Name: "everyday", Files: files, Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.Kotlinc2421})
	if err != nil {
		return nil, err
	}
	// As `kestrel check`: header phases, then the bodies with each file's checkers run as soon as
	// its bodies are resolved.
	resolver.RunHeaderPhases(p.Resolver)
	phase := body.CreatePhase(p.Resolver)
	var ids []sema.FileId
	for _, f := range p.Resolver.Sessions[0].Sources.Files {
		ids = append(ids, f.Id)
	}
	tree := func(f sema.FileId) *syntax.Tree { return p.Trees[f.Idx()] }
	var pipeline *checkers.FilePipeline
	r := body.RunPipelined(phase, func(sema.SessionId) bool { return true }, func() {
		pipeline = checkers.NewFilePipeline(phase, tree, ids, func(sema.SessionId) *checkers.DiagnosticSettings { return everydaySettings }, p.Resolver.Sink.TakeSorted())
	}, func(f sema.FileId) { pipeline.Check(f) })
	if len(r.Failures) > 0 {
		f := r.Failures[0]
		return nil, fmt.Errorf("internal error in %s: %v", kotlin[f.File.Idx()].Name, f.Value)
	}
	if late := p.Resolver.Sink.TakeSorted(); len(late) > 0 {
		return nil, fmt.Errorf("%s reported on the resolver's sink during body resolution", late[0].Factory)
	}
	checked := pipeline.Result()
	var keys []everydayKey
	var messages []string
	for _, d := range checked {
		var isError bool
		switch d.Severity {
		case resolver.SeverityError:
			isError = true
		case resolver.SeverityWarning:
		default:
			continue
		}
		name, text := kotlin[d.File.Idx()].Name, kotlin[d.File.Idx()].Text
		start, _, ok := everydaySettings.Range(d, p.Trees[d.File.Idx()], resolver.ViewLightTree)
		if !ok {
			continue
		}
		before := text[:start]
		lineStart := strings.LastIndexByte(before, '\n') + 1
		k := everydayKey{line: strings.Count(before, "\n") + 1, column: utf8.RuneCountInString(before[lineStart:]) + 1, error: isError, factory: d.Factory}
		if c.directory {
			k.file = name
		}
		message, _, _ := strings.Cut(resolver.RenderMessageOrRaw(d.Factory, d.Args), "\n")
		keys = append(keys, k)
		messages = append(messages, message)
	}
	return groupDiagnostics(keys, messages), nil
}

// everydayDifferences are the differences of a case in the form of KNOWN_GAPS.txt lines (without
// the case id).
func everydayDifferences(c everydayCase, actual everydayDiagnostics, err error) []string {
	if err != nil {
		return []string{"crash"}
	}
	var out []string
	for _, k := range c.expected.sortedKeys() {
		switch m, ok := actual[k]; {
		case !ok:
			out = append(out, "missed "+k.String())
		case m != c.expected[k]:
			out = append(out, "message "+k.String())
		}
	}
	for _, k := range actual.sortedKeys() {
		if _, ok := c.expected[k]; ok {
			continue
		}
		if c.valid && k.error {
			out = append(out, "false-alarm "+k.String())
		} else if c.valid || k.error {
			out = append(out, "extra "+k.String())
		}
	}
	return out
}

type everydayCounts struct {
	errorCases, rejected, rejectedMatching, expectedErrors, matchedErrors, sameMessage, extraErrors int
	validCases, falseAlarmCases, expectedWarnings, matchedWarnings, extraWarnings, crashes          int
}

func percent(part, whole int) string {
	if whole == 0 {
		return "-"
	}
	return fmt.Sprintf("%.1f%%", float64(part)*100/float64(whole))
}

type factoryTally struct {
	cases       map[string]bool
	occurrences int
}

func everydayReport(cases []everydayCase, results []everydayDiagnostics, errs []error) string {
	var total everydayCounts
	kinds := map[string]*everydayCounts{}
	missed, missedWarnings, extra := map[string]*factoryTally{}, map[string]*factoryTally{}, map[string]*factoryTally{}
	tally := func(m map[string]*factoryTally, factory, id string) {
		t := m[factory]
		if t == nil {
			t = &factoryTally{cases: map[string]bool{}}
			m[factory] = t
		}
		t.cases[id] = true
		t.occurrences++
	}
	var messages, notRejected, falseAlarms, crashes []string
	for i, c := range cases {
		actual := results[i]
		if errs[i] != nil {
			crashes = append(crashes, fmt.Sprintf("%s: %v", c.id, errs[i]))
			actual = everydayDiagnostics{}
		}
		if kinds[c.kind] == nil {
			kinds[c.kind] = &everydayCounts{}
		}
		hasError := false
		for k := range actual {
			hasError = hasError || k.error
		}
		matched := func(isError bool) int {
			n := 0
			for k := range c.expected {
				if _, ok := actual[k]; ok && k.error == isError {
					n++
				}
			}
			return n
		}
		extraOf := func(isError bool) int {
			n := 0
			for k := range actual {
				if _, ok := c.expected[k]; !ok && k.error == isError {
					n++
				}
			}
			return n
		}
		for _, counts := range []*everydayCounts{&total, kinds[c.kind]} {
			if errs[i] != nil {
				counts.crashes++
			}
			if c.valid {
				counts.validCases++
				if hasError {
					counts.falseAlarmCases++
				}
				counts.expectedWarnings += len(c.expected)
				counts.matchedWarnings += matched(false)
				counts.extraWarnings += extraOf(false)
			} else {
				counts.errorCases++
				if hasError {
					counts.rejected++
				}
				if matched(true) > 0 {
					counts.rejectedMatching++
				}
				counts.expectedErrors += len(c.expected)
				counts.matchedErrors += matched(true)
				for k, m := range c.expected {
					if a, ok := actual[k]; ok && a == m {
						counts.sameMessage++
					}
				}
				counts.extraErrors += extraOf(true)
			}
		}
		for _, k := range c.expected.sortedKeys() {
			if _, ok := actual[k]; ok {
				continue
			}
			if k.error {
				tally(missed, k.factory, c.id)
			} else {
				tally(missedWarnings, k.factory, c.id)
			}
		}
		if !c.valid {
			for _, k := range actual.sortedKeys() {
				if !k.error {
					continue
				}
				switch expected, ok := c.expected[k]; {
				case !ok:
					tally(extra, k.factory, c.id)
				case expected != actual[k]:
					messages = append(messages, fmt.Sprintf("%s: %s\n    kotlinc: %s\n    kestrel:    %s", c.id, k, expected, actual[k]))
				}
			}
		}
		if c.valid {
			for _, k := range actual.sortedKeys() {
				if k.error {
					falseAlarms = append(falseAlarms, fmt.Sprintf("%s: %s %s", c.id, k, actual[k]))
				}
			}
		} else if !hasError {
			factories := map[string]bool{}
			for k := range c.expected {
				factories[k.factory] = true
			}
			var fs []string
			for f := range factories {
				fs = append(fs, f)
			}
			sort.Strings(fs)
			notRejected = append(notRejected, fmt.Sprintf("%s: %s", c.id, strings.Join(fs, ", ")))
		}
	}

	var b strings.Builder
	t := total
	fmt.Fprintf(&b, "everyday corpus: %d cases kotlinc rejects, %d cases kotlinc accepts\n", t.errorCases, t.validCases)
	fmt.Fprintf(&b, "verdict recall (kotlinc rejects, kestrel reports an error): %d/%d = %s\n", t.rejected, t.errorCases, percent(t.rejected, t.errorCases))
	fmt.Fprintf(&b, "  with at least one of kotlinc's errors: %d/%d = %s\n", t.rejectedMatching, t.errorCases, percent(t.rejectedMatching, t.errorCases))
	fmt.Fprintf(&b, "diagnostic recall (same factory at the same line:column): %d/%d = %s\n", t.matchedErrors, t.expectedErrors, percent(t.matchedErrors, t.expectedErrors))
	fmt.Fprintf(&b, "  with the same message: %d/%d = %s\n", t.sameMessage, t.matchedErrors, percent(t.sameMessage, t.matchedErrors))
	fmt.Fprintf(&b, "extra errors in rejected cases: %d\n", t.extraErrors)
	fmt.Fprintf(&b, "valid cases with a false alarm: %d/%d\n", t.falseAlarmCases, t.validCases)
	fmt.Fprintf(&b, "warnings in valid cases: %d/%d reported, %d extra\n", t.matchedWarnings, t.expectedWarnings, t.extraWarnings)
	fmt.Fprintf(&b, "crashes: %d\n", t.crashes)

	row := "%-24s %5v %8v %7v %6v %7v %7v %7v %5v %5v %6v\n"
	fmt.Fprintf(&b, "\n"+row, "kind", "cases", "rejected", "verdict", "errors", "matched", "recall", "message", "extra", "valid", "alarms")
	names := make([]string, 0, len(kinds))
	for k := range kinds {
		names = append(names, k)
	}
	sort.Strings(names)
	for _, name := range append(names, "total") {
		c := kinds[name]
		if name == "total" {
			c = &total
		}
		fmt.Fprintf(&b, row, name, c.errorCases, c.rejected, percent(c.rejected, c.errorCases), c.expectedErrors, c.matchedErrors,
			percent(c.matchedErrors, c.expectedErrors), c.sameMessage, c.extraErrors, c.validCases, c.falseAlarmCases)
	}
	for _, table := range []struct {
		title string
		m     map[string]*factoryTally
	}{{"missed error factories", missed}, {"missed warning factories (valid cases)", missedWarnings}, {"extra error factories (cases kotlinc rejects)", extra}} {
		type ranked struct {
			factory            string
			cases, occurrences int
			first              string
		}
		var rs []ranked
		for f, tl := range table.m {
			var ids []string
			for id := range tl.cases {
				ids = append(ids, id)
			}
			sort.Strings(ids)
			rs = append(rs, ranked{f, len(tl.cases), tl.occurrences, ids[0]})
		}
		sort.Slice(rs, func(i, j int) bool {
			if rs[i].cases != rs[j].cases {
				return rs[i].cases > rs[j].cases
			}
			if rs[i].occurrences != rs[j].occurrences {
				return rs[i].occurrences > rs[j].occurrences
			}
			return rs[i].factory < rs[j].factory
		})
		fmt.Fprintf(&b, "\n%s, by number of cases (%d):\n", table.title, len(rs))
		fmt.Fprintf(&b, "%5s %5s  %-60s %s\n", "cases", "diags", "factory", "first case")
		for _, r := range rs {
			fmt.Fprintf(&b, "%5d %5d  %-60s %s\n", r.cases, r.occurrences, r.factory, r.first)
		}
	}
	for _, section := range []struct {
		title string
		lines []string
	}{{"cases kotlinc rejects and kestrel accepts", notRejected}, {"errors with another message", messages}, {"false alarms (errors in valid cases)", falseAlarms}, {"crashes", crashes}} {
		fmt.Fprintf(&b, "\n%s (%d):\n", section.title, len(section.lines))
		for _, l := range section.lines {
			fmt.Fprintf(&b, "  %s\n", l)
		}
	}
	return b.String()
}

// jdkImage is $JAVA_HOME/lib/modules, or the Homebrew JDK 21's ("": none).
func jdkImage() string {
	for _, c := range []string{os.Getenv("JAVA_HOME"), "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"} {
		if c == "" {
			continue
		}
		if p := filepath.Join(c, "lib/modules"); fileExists(p) {
			return p
		}
	}
	return ""
}

func TestEverydayCorpus(t *testing.T) {
	root := os.Getenv("KESTREL_EVERYDAY_DIR")
	if root == "" {
		repo, err := RepoRoot()
		if err != nil {
			t.Fatal(err)
		}
		root = filepath.Join(repo, "testdata", "everyday")
	}
	filter := os.Getenv("KESTREL_EVERYDAY_FILTER")
	bless := os.Getenv("KESTREL_EVERYDAY_BLESS") != ""
	if bless && filter != "" {
		t.Fatal("KESTREL_EVERYDAY_BLESS rewrites the whole list: do not combine it with KESTREL_EVERYDAY_FILTER")
	}
	selected := func(id string) bool { return filter == "" || strings.Contains(id, filter) }

	jars, jdk := KotlinLibraryJars(), jdkImage()
	if len(jars) == 0 || jdk == "" {
		if os.Getenv("KESTREL_REQUIRE_ENV") == "1" {
			t.Fatal("the everyday corpus needs kotlin-stdlib 2.4.21 in the Gradle cache and a JDK (JAVA_HOME)")
		}
		t.Skip("no kotlin-stdlib 2.4.21 in the Gradle cache or no JDK (JAVA_HOME)")
	}
	classpath := []string{jars[0], jdk}

	var cases []everydayCase
	for _, c := range loadEverydayCases(t, root) {
		if selected(c.id) {
			cases = append(cases, c)
		}
	}
	if len(cases) == 0 {
		t.Fatal("no case selected")
	}
	results := make([]everydayDiagnostics, len(cases))
	errs := make([]error, len(cases))
	for i, c := range cases {
		results[i], errs[i] = runEveryday(c, classpath)
	}

	text := everydayReport(cases, results, errs)
	if os.Getenv("KESTREL_EVERYDAY_REPORT") != "" {
		fmt.Println(text)
	}
	if out := os.Getenv("KESTREL_EVERYDAY_OUT"); out != "" {
		if err := os.WriteFile(out, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}

	current := map[string]bool{}
	for i, c := range cases {
		for _, d := range everydayDifferences(c, results[i], errs[i]) {
			current[c.id+": "+d] = true
		}
	}
	sortedSet := func(m map[string]bool) []string {
		out := make([]string, 0, len(m))
		for k := range m {
			out = append(out, k)
		}
		sort.Strings(out)
		return out
	}
	if out := os.Getenv("KESTREL_EVERYDAY_DIFFS"); out != "" {
		var b strings.Builder
		for _, l := range sortedSet(current) {
			b.WriteString(l + "\n")
		}
		if err := os.WriteFile(out, []byte(b.String()), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	if os.Getenv("KESTREL_EVERYDAY_DIR") != "" {
		return
	}

	knownPath := filepath.Join(root, knownGaps)
	caseOf := func(line string) string {
		id, _, ok := strings.Cut(line, ": ")
		if !ok {
			t.Fatalf("%s: malformed line: %s", knownGaps, line)
		}
		return id
	}
	readKnown := func() map[string]bool {
		known := map[string]bool{}
		for _, l := range strings.Split(readText(t, knownPath), "\n") {
			if l != "" && !strings.HasPrefix(l, "#") && selected(caseOf(l)) {
				known[l] = true
			}
		}
		return known
	}
	if bless {
		before := readKnown()
		byHand := func(l string) bool { return strings.Contains(l, ": false-alarm ") || strings.HasSuffix(l, ": crash") }
		var b strings.Builder
		for _, l := range strings.Split(readText(t, knownPath), "\n") {
			if !strings.HasPrefix(l, "#") {
				break
			}
			b.WriteString(l + "\n")
		}
		var added []string
		n := 0
		for _, l := range sortedSet(current) {
			if byHand(l) && !before[l] {
				continue
			}
			b.WriteString(l + "\n")
			n++
			if !before[l] {
				added = append(added, l)
			}
		}
		if err := os.WriteFile(knownPath, []byte(b.String()), 0o644); err != nil {
			t.Fatal(err)
		}
		removed := 0
		for l := range before {
			if !current[l] {
				removed++
			}
		}
		t.Logf("%s: %d entries, %d removed, %d added", knownGaps, n, removed, len(added))
		for _, l := range added {
			t.Logf("  added: %s", l)
		}
	}
	known := readKnown()
	ids := map[string]bool{}
	for _, c := range cases {
		ids[c.id] = true
	}
	var newLines, fixed, stale []string
	for _, l := range sortedSet(current) {
		if !known[l] {
			newLines = append(newLines, l)
		}
	}
	for _, l := range sortedSet(known) {
		if current[l] {
			continue
		}
		if ids[caseOf(l)] {
			fixed = append(fixed, l)
		} else {
			stale = append(stale, l)
		}
	}
	var failure strings.Builder
	if len(newLines) > 0 {
		fmt.Fprintf(&failure, "%d differences from kotlinc that are not in %s (a regression, or a new case):\n", len(newLines), knownGaps)
		for _, l := range newLines {
			fmt.Fprintf(&failure, "  %s\n", l)
		}
		for i, c := range cases {
			if errs[i] != nil && slices.Contains(newLines, c.id+": crash") {
				fmt.Fprintf(&failure, "  (%s: %v)\n", c.id, errs[i])
			}
		}
	}
	if len(fixed) > 0 {
		fmt.Fprintf(&failure, "%d entries of %s no longer occur (remove them: the ratchet only tightens):\n", len(fixed), knownGaps)
		for _, l := range fixed {
			fmt.Fprintf(&failure, "  %s\n", l)
		}
	}
	if len(stale) > 0 {
		fmt.Fprintf(&failure, "%d entries of %s name a case that does not exist:\n", len(stale), knownGaps)
		for _, l := range stale {
			fmt.Fprintf(&failure, "  %s\n", l)
		}
	}
	if failure.Len() > 0 {
		t.Fatalf("%s\nSee testdata/everyday/README.md (KESTREL_EVERYDAY_BLESS=1 rewrites the list, except false alarms and crashes).", failure.String())
	}
}
