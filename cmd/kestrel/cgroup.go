package main

import (
	"errors"
	"fmt"
	"io/fs"
	"path"
	"strconv"
	"strings"
)

// cgroupMemoryLimit is the smallest finite memory limit that applies to the process: the limit
// files of its cgroup and of every ancestor up to the hierarchy's root, in the v2 hierarchy
// (memory.max) and in the v1 memory hierarchy (memory.limit_in_bytes). A limit set on a parent
// cgroup binds its children, so the leaf alone is not enough.
//
// selfCgroup is /proc/self/cgroup, mountinfo /proc/self/mountinfo (they map the cgroup paths to
// directories); read reads a file. limited: some finite limit was found (a valid upper bound
// even when another level or hierarchy could not be read). ok=false: the limit is unknown and
// none was found: no memory hierarchy is listed, a listed one is not mounted, or a limit file
// was unreadable or garbled. A broken hierarchy does not stop the other one from being read.
func cgroupMemoryLimit(selfCgroup, mountinfo string, read func(string) ([]byte, error)) (limit uint64, limited, ok bool) {
	hierarchies, complete := cgroupHierarchies(selfCgroup, mountinfo)
	ok = complete && len(hierarchies) > 0
	for _, h := range hierarchies {
		l, lim, err := h.limit(read)
		if err != nil {
			ok = false
		}
		if lim && (!limited || l < limit) {
			limit, limited = l, true
		}
	}
	if limited {
		ok = true
	}
	return limit, limited, ok
}

// cgroupHierarchy is the process's cgroup in one hierarchy: the directory of the hierarchy's
// root as mounted, the cgroup's directory below it, and the name of the limit file.
type cgroupHierarchy struct {
	mount, dir, file string
}

// limit walks from the cgroup's directory up to the mount and takes the smallest finite limit.
// A missing file is no limit at that level (the root cgroup has none). An unreadable or
// garbled file ends the walk with an error, keeping the limits read below it.
func (h cgroupHierarchy) limit(read func(string) ([]byte, error)) (uint64, bool, error) {
	var limit uint64
	limited := false
	for dir := h.dir; ; dir = path.Dir(dir) {
		p := path.Join(dir, h.file)
		b, err := read(p)
		switch {
		case errors.Is(err, fs.ErrNotExist):
		case err != nil:
			return limit, limited, err
		default:
			l, lim, err := parseCgroupLimit(string(b))
			if err != nil {
				return limit, limited, fmt.Errorf("%s: %w", p, err)
			}
			if lim && (!limited || l < limit) {
				limit, limited = l, true
			}
		}
		if dir == h.mount || !underDir(dir, h.mount) {
			return limit, limited, nil
		}
	}
}

// underDir: dir is strictly below parent (any directory is below `/`).
func underDir(dir, parent string) bool {
	if parent == "/" {
		return dir != "/" && strings.HasPrefix(dir, "/")
	}
	return strings.HasPrefix(dir, parent+"/")
}

// cgroupMount is a mount of a cgroup hierarchy: the hierarchy directory mounted (root) and
// where.
type cgroupMount struct{ root, point string }

// cgroupHierarchies: the v2 hierarchy and the v1 memory hierarchy the process is in, with the
// mount of each. complete=false: a hierarchy listed in /proc/self/cgroup has no usable mount.
func cgroupHierarchies(selfCgroup, mountinfo string) (out []cgroupHierarchy, complete bool) {
	var v2Path, v1Path string
	hasV2, hasV1 := false, false
	for _, line := range strings.Split(selfCgroup, "\n") {
		// hierarchy-ID:controller-list:cgroup-path
		id, rest, ok1 := strings.Cut(line, ":")
		controllers, p, ok2 := strings.Cut(rest, ":")
		if !ok1 || !ok2 {
			continue
		}
		if id == "0" && controllers == "" {
			v2Path, hasV2 = p, true
		} else if hasOption(controllers, "memory") {
			v1Path, hasV1 = p, true
		}
	}
	var v2Mounts, v1Mounts []cgroupMount
	for _, line := range strings.Split(mountinfo, "\n") {
		// id parent major:minor root mount-point options [optional...] - fstype source super-options
		pre, post, ok := strings.Cut(line, " - ")
		if !ok {
			continue
		}
		f, g := strings.Fields(pre), strings.Fields(post)
		if len(f) < 5 || len(g) < 1 {
			continue
		}
		m := cgroupMount{unescapeMountinfo(f[3]), unescapeMountinfo(f[4])}
		switch {
		case g[0] == "cgroup2":
			v2Mounts = append(v2Mounts, m)
		case g[0] == "cgroup" && len(g) >= 3 && hasOption(g[2], "memory"):
			v1Mounts = append(v1Mounts, m)
		}
	}
	complete = true
	add := func(listed bool, p string, mounts []cgroupMount, file string) {
		if !listed {
			return
		}
		m, dir, ok := chooseCgroupMount(mounts, p)
		if !ok {
			complete = false
			return
		}
		out = append(out, cgroupHierarchy{m.point, dir, file})
	}
	add(hasV2, v2Path, v2Mounts, "memory.max")
	add(hasV1, v1Path, v1Mounts, "memory.limit_in_bytes")
	return out, complete
}

// chooseCgroupMount picks the mount through which the cgroup path p is reached with the most
// ancestors visible: among the mounts whose root contains p, the one with the shortest root (the
// hierarchy root `/` when it is mounted). The cgroup's directory is p's part below that root,
// cleaned first, so `..` cannot leave the mount. A mount whose root lies outside the cgroup
// namespace (`/..`) is skipped. false: no usable mount contains p (the limit is unknown).
func chooseCgroupMount(mounts []cgroupMount, p string) (cgroupMount, string, bool) {
	p = path.Clean("/" + p)
	var best cgroupMount
	bestRoot, bestDir, found := "", "", false
	for _, m := range mounts {
		if hasDotDot(m.root) {
			// A root outside the reader's cgroup namespace (`/..`, `/../..`): which ancestor it
			// is cannot be told, so the mount is not usable.
			continue
		}
		root := path.Clean("/" + m.root)
		var rel string
		switch {
		case root == "/":
			rel = p
		case p == root:
			rel = "/"
		case strings.HasPrefix(p, root+"/"):
			rel = p[len(root):]
		default:
			continue
		}
		if !found || len(root) < len(bestRoot) {
			best, bestRoot, bestDir, found = m, root, path.Join(m.point, rel), true
		}
	}
	return best, bestDir, found
}

// hasDotDot: some element of the slash-separated path p is `..`.
func hasDotDot(p string) bool {
	for _, e := range strings.Split(p, "/") {
		if e == ".." {
			return true
		}
	}
	return false
}

// unescapeMountinfo decodes the octal escapes (\040 space, \011 tab, \012 newline, \134
// backslash) of a mountinfo path field.
func unescapeMountinfo(s string) string {
	if !strings.Contains(s, `\`) {
		return s
	}
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		if s[i] == '\\' && i+4 <= len(s) {
			if v, err := strconv.ParseUint(s[i+1:i+4], 8, 8); err == nil {
				b.WriteByte(byte(v))
				i += 3
				continue
			}
		}
		b.WriteByte(s[i])
	}
	return b.String()
}

func hasOption(list, name string) bool {
	for _, o := range strings.Split(list, ",") {
		if o == name {
			return true
		}
	}
	return false
}

// parseCgroupLimit reads a cgroup memory limit file: v2 memory.max is a byte count or "max", v1
// memory.limit_in_bytes a byte count where a value near 2^63 means none. limited=false: no
// limit. 0 is a finite limit (v2 allows it). Anything else is an error.
func parseCgroupLimit(content string) (uint64, bool, error) {
	s := strings.TrimSpace(content)
	if s == "max" {
		return 0, false, nil
	}
	v, err := strconv.ParseUint(s, 10, 64)
	if err != nil {
		return 0, false, fmt.Errorf("cgroup memory limit %q: %w", s, err)
	}
	if v >= 1<<62 {
		return 0, false, nil
	}
	return v, true, nil
}
