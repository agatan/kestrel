package check

import (
	"fmt"
	"io"
	"path/filepath"
	"strings"

	"github.com/agatan/kestrel/internal/project"
)

// explainCache prints why each analyzed session missed the type-check cache (--explain-cache):
// sessions that missed for the same reasons are printed as one group.
func explainCache(p *project.Project, st *store, fp *fingerprintSet, analyze []bool, w io.Writer) {
	const maxGroups, maxNames = 20, 5
	var order []string
	groups := map[string][]string{}
	hits := 0
	for i, s := range p.Sessions {
		if !analyze[i] {
			hits++
			continue
		}
		reason := strings.Join(missReasons(p, st, fp, i), "; ")
		if groups[reason] == nil {
			order = append(order, reason)
		}
		groups[reason] = append(groups[reason], s.Name)
	}
	fmt.Fprintf(w, "cache: %d hits, %d misses of %d sessions\n", hits, len(p.Sessions)-hits, len(p.Sessions))
	for gi, reason := range order {
		if gi == maxGroups {
			fmt.Fprintf(w, "cache: ... and %d more groups of misses\n", len(order)-maxGroups)
			break
		}
		names := groups[reason]
		if len(names) == 1 {
			fmt.Fprintf(w, "cache: session %s: miss (%s)\n", names[0], reason)
			continue
		}
		fmt.Fprintf(w, "cache: %d sessions: miss (%s): %s\n", len(names), reason, capped(names, maxNames))
	}
}

// missReasons are the inputs of session i that differ from its cached entry, the changed files
// and upstream sessions named.
func missReasons(p *project.Project, st *store, fp *fingerprintSet, i int) []string {
	s := p.Sessions[i]
	cached, ok := st.sessions[s.Name]
	if !ok {
		return []string{"no cached entry"}
	}
	old, now := &cached.inputs, &fp.sessions[i]
	var reasons []string
	if old.Environment != now.Environment {
		reasons = append(reasons, "environment changed: kestrel executable or JDK")
	}
	if old.Settings != now.Settings {
		reasons = append(reasons, "settings changed")
	}
	if old.Classpath != now.Classpath {
		reasons = append(reasons, changedFiles(p.RootDir, "classpath", s.BinaryClasspath, st.binaries, fp.binaries.keys))
	}
	if old.Sources != now.Sources {
		reasons = append(reasons, changedFiles(p.RootDir, "source", append(append([]string(nil), s.KotlinSources...), s.JavaSources...), st.files, fp.contents.keys))
	}
	if old.Upstream != now.Upstream {
		var changed []string
		for _, j := range upstreamOf(p, i) {
			// Without a cached entry (not checked last time) there is nothing to compare with.
			up, ok := st.sessions[p.Sessions[j].Name]
			in := &fp.sessions[j]
			if ok && (up.inputs.Settings != in.Settings || up.inputs.Classpath != in.Classpath || up.inputs.Exports != in.Exports) {
				changed = append(changed, p.Sessions[j].Name)
			}
		}
		if len(changed) == 0 {
			reasons = append(reasons, "upstream changed")
		} else {
			reasons = append(reasons, "upstream export changed: "+capped(changed, 3))
		}
	}
	if len(reasons) == 0 {
		// The fingerprint hit; the session is analyzed for the type-resolution lint.
		reasons = append(reasons, "typed lint results not cached")
	}
	return reasons
}

// changedFiles names the paths whose content key is not the one the previous run recorded (a
// path it did not record counts as changed); none: the set or order of the paths changed.
func changedFiles(root, kind string, paths []string, known map[string]knownFile, keys map[string]Key) string {
	var changed []string
	for _, f := range paths {
		if k, ok := known[f]; !ok || k.content != keys[f] {
			changed = append(changed, displayPath(root, f))
		}
	}
	if len(changed) == 0 {
		return kind + " set changed"
	}
	return kind + " changed: " + capped(changed, 3)
}

// displayPath is path relative to the project root, or its base name outside it (a jar of the
// Gradle cache).
func displayPath(root, path string) string {
	if rel, err := filepath.Rel(root, path); err == nil && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return rel
	}
	return filepath.Base(path)
}

func capped(names []string, max int) string {
	if len(names) <= max {
		return strings.Join(names, ", ")
	}
	return fmt.Sprintf("%s and %d more", strings.Join(names[:max], ", "), len(names)-max)
}
