package oracle

import (
	"bufio"
	"os"
	"slices"
	"strings"
	"testing"
)

// pinnedDiff is an expected difference of the dump of one file from the Rust port where Go
// follows kotlinc (testdata/pinned_check_diffs.txt for `checks`, testdata/pinned_body_diffs.txt
// for `bodies`): the lines only Go prints and the lines only Rust prints. Everything else of the
// block must stay identical.
type pinnedDiff struct {
	deviation        string
	suffix           string
	goOnly, rustOnly []string
}

// loadPinnedDiffs reads a pin file of testdata:
//
//	# comment
//	=== R23 path/suffix.kt
//	+a line only Go prints
//	-a line only Rust prints
//
// A suffix may have several entries (the same file with and without diagnostics markup).
func loadPinnedDiffs(t *testing.T, name string) []pinnedDiff {
	t.Helper()
	f, err := os.Open("testdata/" + name)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	var out []pinnedDiff
	sc := bufio.NewScanner(f)
	sc.Buffer(make([]byte, 1<<20), 1<<20)
	for n := 1; sc.Scan(); n++ {
		l := sc.Text()
		switch {
		case l == "" || strings.HasPrefix(l, "#"):
		case strings.HasPrefix(l, "=== "):
			dev, suffix, ok := strings.Cut(strings.TrimPrefix(l, "=== "), " ")
			if !ok {
				t.Fatalf("%s:%d: want `=== <deviation> <path suffix>`", name, n)
			}
			out = append(out, pinnedDiff{deviation: dev, suffix: suffix})
		case len(out) > 0 && strings.HasPrefix(l, "+"):
			out[len(out)-1].goOnly = append(out[len(out)-1].goOnly, l[1:])
		case len(out) > 0 && strings.HasPrefix(l, "-"):
			out[len(out)-1].rustOnly = append(out[len(out)-1].rustOnly, l[1:])
		default:
			t.Fatalf("%s:%d: unexpected line %q", name, n, l)
		}
	}
	if err := sc.Err(); err != nil {
		t.Fatal(err)
	}
	return out
}

// blockLines are the lines of a dump block, header excluded.
func blockLines(s string) []string {
	var out []string
	for _, l := range strings.Split(s, "\n") {
		if l != "" && !strings.HasPrefix(l, "== ") {
			out = append(out, l)
		}
	}
	return out
}

// blockDifference is the multiset difference of the lines of two dump blocks (header excluded):
// the lines only in a, and the lines only in b, each sorted.
func blockDifference(a, b string) (onlyA, onlyB []string) {
	count := map[string]int{}
	for _, l := range blockLines(a) {
		count[l]++
	}
	for _, l := range blockLines(b) {
		count[l]--
	}
	for l, c := range count {
		for ; c > 0; c-- {
			onlyA = append(onlyA, l)
		}
		for ; c < 0; c++ {
			onlyB = append(onlyB, l)
		}
	}
	slices.Sort(onlyA)
	slices.Sort(onlyB)
	return onlyA, onlyB
}

// withoutLines is block's lines in order minus one occurrence of each of remove (the last ones).
func withoutLines(block string, remove []string) []string {
	count := map[string]int{}
	for _, l := range remove {
		count[l]++
	}
	lines := blockLines(block)
	out := make([]string, 0, len(lines))
	for i := len(lines) - 1; i >= 0; i-- {
		if count[lines[i]] > 0 {
			count[lines[i]]--
			continue
		}
		out = append(out, lines[i])
	}
	slices.Reverse(out)
	return out
}

// applyPinnedDiffs removes from bad the blocks whose difference is exactly a pinned one, and
// fails for the pins of compared files that are identical to Rust now (the deviation is gone:
// update the pin file).
func applyPinnedDiffs(t *testing.T, pins []pinnedDiff, files []string, bad map[string][2]string) {
	t.Helper()
	differed := map[string]bool{}
	for k, blocks := range bad {
		goOnly, rustOnly := blockDifference(blocks[0], blocks[1])
		for _, p := range pins {
			if !strings.HasSuffix(k, p.suffix) {
				continue
			}
			differed[p.suffix] = true
			// The shared lines must also be in the same order: a pin names extra lines, not a
			// reordering.
			if slices.Equal(goOnly, sortedCopy(p.goOnly)) && slices.Equal(rustOnly, sortedCopy(p.rustOnly)) &&
				slices.Equal(withoutLines(blocks[0], goOnly), withoutLines(blocks[1], rustOnly)) {
				t.Logf("difference from Rust %s: %s (%d Go-only, %d Rust-only lines, as pinned)", p.suffix, p.deviation, len(goOnly), len(rustOnly))
				delete(bad, k)
				break
			}
		}
	}
	for _, p := range pins {
		if differed[p.suffix] {
			continue
		}
		for _, f := range files {
			if strings.HasSuffix(f, p.suffix) {
				t.Errorf("stale pin %s (%s): the file is identical to Rust now", p.suffix, p.deviation)
				break
			}
		}
	}
}

func sortedCopy(s []string) []string {
	s = slices.Clone(s)
	slices.Sort(s)
	return s
}

// A pinned block is accepted only with exactly the pinned extra lines.
func TestApplyPinnedDiffs(t *testing.T) {
	rust := "== /x/a.kt\nA 1 2 Error []\n"
	pins := []pinnedDiff{{deviation: "R0", suffix: "x/a.kt", goOnly: []string{"B - - Error []"}}}
	bad := map[string][2]string{"/x/a.kt": {"== /x/a.kt\nA 1 2 Error []\nB - - Error []\n", rust}}
	applyPinnedDiffs(t, pins, []string{"/x/a.kt"}, bad)
	if len(bad) != 0 {
		t.Errorf("the pinned difference was not accepted")
	}
	bad = map[string][2]string{"/x/a.kt": {"== /x/a.kt\nA 1 2 Error []\nB - - Error []\nC 3 4 Error []\n", rust}}
	applyPinnedDiffs(t, pins, []string{"/x/a.kt"}, bad)
	if len(bad) != 1 {
		t.Errorf("a difference beyond the pin was accepted")
	}
	// Same lines as pinned, but the shared ones in another order.
	rust2 := "== /x/a.kt\nA 1 2 Error []\nC 3 4 Error []\n"
	bad = map[string][2]string{"/x/a.kt": {"== /x/a.kt\nC 3 4 Error []\nB - - Error []\nA 1 2 Error []\n", rust2}}
	applyPinnedDiffs(t, pins, []string{"/x/a.kt"}, bad)
	if len(bad) != 1 {
		t.Errorf("a reordering of the shared lines was accepted")
	}
	bad = map[string][2]string{"/x/a.kt": {"== /x/a.kt\nA 1 2 Error []\nB - - Error []\nC 3 4 Error []\n", rust2}}
	applyPinnedDiffs(t, pins, []string{"/x/a.kt"}, bad)
	if len(bad) != 0 {
		t.Errorf("the pinned difference with the shared lines in order was not accepted")
	}
}
