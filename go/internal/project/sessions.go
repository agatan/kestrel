package project

import (
	"os"
	"slices"
	"strings"
)

// RestrictSessions keeps the sessions selected by roots and their source dependencies and
// friends (transitively), with indices remapped; also the original index of every kept session
// (typed.rs restrict_sessions).
func RestrictSessions(p *Project, roots []bool) (*Project, []int) {
	n := len(p.Sessions)
	needed := make([]bool, n)
	var stack []int
	for i := range n {
		if roots[i] {
			stack = append(stack, i)
		}
	}
	for len(stack) > 0 {
		i := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if needed[i] {
			continue
		}
		needed[i] = true
		s := p.Sessions[i]
		stack = append(stack, s.SourceDependencies...)
		stack = append(stack, s.Friends...)
	}
	newIndex := make([]int, n)
	var original []int
	for i := range n {
		newIndex[i] = -1
		if needed[i] {
			newIndex[i] = len(original)
			original = append(original, i)
		}
	}
	remap := func(v []int) []int {
		var out []int
		for _, s := range v {
			if newIndex[s] >= 0 {
				out = append(out, newIndex[s])
			}
		}
		return out
	}
	out := &Project{RootDir: p.RootDir, Failed: p.Failed}
	for _, i := range original {
		s := *p.Sessions[i]
		s.Idx = newIndex[i]
		s.SourceDependencies = remap(s.SourceDependencies)
		s.Friends = remap(s.Friends)
		out.Sessions = append(out.Sessions, &s)
	}
	return out, original
}

// isMissingBuildOutput: a classpath entry that a build would produce (Kotlin classes of a
// compilation that was not exported, or a jar of a project) and that does not exist.
func isMissingBuildOutput(p string) bool {
	// The path test first: `exists` is a file system call, asked for every classpath entry.
	if !strings.Contains(p, "/build/classes/kotlin/") && !strings.Contains(p, "/build/libs/") {
		return false
	}
	_, err := os.Stat(p)
	return err != nil
}

// MissingBuildOutputs are the distinct missing build outputs on the classpaths of sessions,
// sorted.
func MissingBuildOutputs(sessions []*Session) []string {
	var out []string
	for _, s := range sessions {
		for _, p := range s.BinaryClasspath {
			if isMissingBuildOutput(p) {
				out = append(out, p)
			}
		}
	}
	slices.Sort(out)
	return slices.Compact(out)
}

// IncompleteSessions are the sessions whose classpath lacks the output of a compilation that
// was not exported (its sources are not analyzed and its classes were never built), and the
// sessions depending on them.
func IncompleteSessions(sessions []*Session) []bool {
	incomplete := make([]bool, len(sessions))
	for i, s := range sessions {
		incomplete[i] = slices.ContainsFunc(s.BinaryClasspath, isMissingBuildOutput)
	}
	for changed := true; changed; {
		changed = false
		for i, s := range sessions {
			if incomplete[i] {
				continue
			}
			for _, d := range s.SourceDependencies {
				if incomplete[d] {
					incomplete[i], changed = true, true
					break
				}
			}
		}
	}
	return incomplete
}
