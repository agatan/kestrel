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
// directories); read reads a file. limited: some finite limit was found. ok=false: no
// hierarchy could be read (a limit file was unreadable or garbled) and none gave a limit, so
// the limit is unknown. A broken hierarchy does not stop the other one from being read.
func cgroupMemoryLimit(selfCgroup, mountinfo string, read func(string) ([]byte, error)) (limit uint64, limited, ok bool) {
	ok = true
	for _, h := range cgroupHierarchies(selfCgroup, mountinfo) {
		l, lim, err := h.limit(read)
		if err != nil {
			ok = false
			continue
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
// A missing file is no limit at that level (the root cgroup has none).
func (h cgroupHierarchy) limit(read func(string) ([]byte, error)) (uint64, bool, error) {
	var limit uint64
	limited := false
	for dir := h.dir; ; dir = path.Dir(dir) {
		p := path.Join(dir, h.file)
		b, err := read(p)
		switch {
		case errors.Is(err, fs.ErrNotExist):
		case err != nil:
			return 0, false, err
		default:
			l, lim, err := parseCgroupLimit(string(b))
			if err != nil {
				return 0, false, fmt.Errorf("%s: %w", p, err)
			}
			if lim && (!limited || l < limit) {
				limit, limited = l, true
			}
		}
		if dir == h.mount || dir == "/" || dir == "." {
			return limit, limited, nil
		}
	}
}

// cgroupHierarchies: the v2 hierarchy and the v1 memory hierarchy the process is in, as far as
// both /proc/self/cgroup and a mount of the hierarchy exist.
func cgroupHierarchies(selfCgroup, mountinfo string) []cgroupHierarchy {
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
	var out []cgroupHierarchy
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
		root, mount := f[3], f[4]
		switch {
		case hasV2 && g[0] == "cgroup2":
			out = append(out, cgroupHierarchy{mount, cgroupDir(mount, root, v2Path), "memory.max"})
			hasV2 = false
		case hasV1 && g[0] == "cgroup" && len(g) >= 3 && hasOption(g[2], "memory"):
			out = append(out, cgroupHierarchy{mount, cgroupDir(mount, root, v1Path), "memory.limit_in_bytes"})
			hasV1 = false
		}
	}
	return out
}

// cgroupDir is the directory of cgroup path p in a hierarchy whose root directory root is
// mounted at mount. A path outside the mounted root (a cgroup namespace boundary) maps to the
// mount itself.
func cgroupDir(mount, root, p string) string {
	switch {
	case root == "/":
		return path.Join(mount, p)
	case p == root:
		return mount
	case strings.HasPrefix(p, root+"/"):
		return path.Join(mount, p[len(root):])
	}
	return mount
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
