package main

import (
	"io/fs"
	"testing"
)

// The memory size read on this platform, if any, is one the policy can judge.
func TestPhysicalMemory(t *testing.T) {
	total, ok := physicalMemory()
	if !ok {
		t.Skip("physical memory unknown on this platform")
	}
	if total == 0 {
		t.Fatal("physical memory read as 0")
	}
	t.Logf("%d bytes, policy applies: %v", total, plausibleMemory(total))
}

func TestPlausibleMemory(t *testing.T) {
	for _, c := range []struct {
		total uint64
		want  bool
	}{{0, false}, {100 << 20, false}, {512 << 20, true}, {32 << 30, true}, {1 << 46, true}, {1<<46 + 1, false}, {1 << 47, false}} {
		if got := plausibleMemory(c.total); got != c.want {
			t.Errorf("plausibleMemory(%d) = %v, want %v", c.total, got, c.want)
		}
	}
}

func TestParseCgroupLimit(t *testing.T) {
	for _, c := range []struct {
		in      string
		want    uint64
		limited bool
		err     bool
	}{
		{"max\n", 0, false, false},
		{"2147483648\n", 2 << 30, true, false},
		{"9223372036854771712\n", 0, false, false}, // v1 without a limit
		{"0\n", 0, true, false},                    // v2 allows a finite 0
		{"", 0, false, true},
		{"garbage", 0, false, true},
	} {
		got, limited, err := parseCgroupLimit(c.in)
		if got != c.want || limited != c.limited || (err != nil) != c.err {
			t.Errorf("parseCgroupLimit(%q) = %d, %v, %v; want %d, %v, error %v", c.in, got, limited, err, c.want, c.limited, c.err)
		}
	}
}

const (
	v2Mount = "30 23 0:26 / /sys/fs/cgroup rw,nosuid shared:4 - cgroup2 cgroup2 rw,nsdelegate\n"
	v1Mount = "31 23 0:27 / /sys/fs/cgroup/memory rw,nosuid shared:5 - cgroup cgroup rw,memory\n" +
		"32 23 0:28 / /sys/fs/cgroup/cpu rw,nosuid shared:6 - cgroup cgroup rw,cpu,cpuacct\n"
)

func TestCgroupMemoryLimit(t *testing.T) {
	for _, c := range []struct {
		name, self, mounts string
		files              map[string]string
		limit              uint64
		limited, ok        bool
	}{
		{
			name: "v2 parent limit binds the leaf", self: "0::/user.slice/app.scope\n", mounts: v2Mount,
			files: map[string]string{
				"/sys/fs/cgroup/user.slice/app.scope/memory.max": "max\n",
				"/sys/fs/cgroup/user.slice/memory.max":           "4294967296\n",
			},
			limit: 4 << 30, limited: true, ok: true,
		},
		{
			name: "v2 leaf smaller than parent", self: "0::/a/b\n", mounts: v2Mount,
			files: map[string]string{"/sys/fs/cgroup/a/b/memory.max": "1073741824", "/sys/fs/cgroup/a/memory.max": "4294967296"},
			limit: 1 << 30, limited: true, ok: true,
		},
		{
			name: "v2 namespace root", self: "0::/\n", mounts: v2Mount,
			files: map[string]string{"/sys/fs/cgroup/memory.max": "2147483648"},
			limit: 2 << 30, limited: true, ok: true,
		},
		{
			name: "v2 mount of a sub-tree", self: "0::/docker/abc/sub\n",
			mounts: "30 23 0:26 /docker/abc /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n",
			files:  map[string]string{"/sys/fs/cgroup/memory.max": "3221225472", "/sys/fs/cgroup/sub/memory.max": "max"},
			limit:  3 << 30, limited: true, ok: true,
		},
		{
			name: "v2 finite 0", self: "0::/a\n", mounts: v2Mount,
			files: map[string]string{"/sys/fs/cgroup/a/memory.max": "0"},
			limit: 0, limited: true, ok: true,
		},
		{
			name: "garbled v2 falls back to v1", self: "0::/a\n4:memory:/a\n", mounts: v2Mount + v1Mount,
			files: map[string]string{
				"/sys/fs/cgroup/a/memory.max":                   "garbage",
				"/sys/fs/cgroup/memory/a/memory.limit_in_bytes": "9223372036854771712",
				"/sys/fs/cgroup/memory/memory.limit_in_bytes":   "1073741824",
			},
			limit: 1 << 30, limited: true, ok: true,
		},
		{
			name: "garbled v2 without another limit is unknown", self: "0::/a\n", mounts: v2Mount,
			files: map[string]string{"/sys/fs/cgroup/a/memory.max": "garbage"},
			ok:    false,
		},
		{
			name: "v1 only", self: "5:cpu,cpuacct:/x\n4:memory:/x\n", mounts: v1Mount,
			files: map[string]string{"/sys/fs/cgroup/memory/x/memory.limit_in_bytes": "536870912"},
			limit: 512 << 20, limited: true, ok: true,
		},
		{
			name: "no limit files", self: "0::/a\n", mounts: v2Mount,
			ok: true,
		},
		{
			name: "dot-dot stays inside the mount", self: "0::/../sibling\n", mounts: v2Mount,
			files: map[string]string{
				"/sys/fs/sibling/memory.max":        "1073741824", // outside the mount: never read
				"/sys/fs/cgroup/sibling/memory.max": "2147483648",
			},
			limit: 2 << 30, limited: true, ok: true,
		},
		{
			name: "escaped mount point", self: "0::/a\n",
			mounts: "30 23 0:26 / /mnt/cg\\040root rw - cgroup2 cgroup2 rw\n",
			files:  map[string]string{"/mnt/cg root/a/memory.max": "1073741824"},
			limit:  1 << 30, limited: true, ok: true,
		},
		{
			name: "the hierarchy root mount wins over a sub-tree mount", self: "0::/x/y\n",
			mounts: "30 23 0:26 /x /mnt/sub rw - cgroup2 cgroup2 rw\n" + v2Mount,
			files: map[string]string{
				"/sys/fs/cgroup/memory.max":   "max",
				"/sys/fs/cgroup/x/memory.max": "1073741824", // invisible through /mnt/sub
				"/mnt/sub/y/memory.max":       "max",
			},
			limit: 1 << 30, limited: true, ok: true,
		},
		{
			name: "an unreadable ancestor keeps the limit below it", self: "0::/a/b\n", mounts: v2Mount,
			files: map[string]string{"/sys/fs/cgroup/a/b/memory.max": "1073741824", "/sys/fs/cgroup/a/memory.max": "garbage"},
			limit: 1 << 30, limited: true, ok: true,
		},
		{
			name: "listed but not mounted is unknown", self: "0::/a\n", mounts: v1Mount,
			ok: false,
		},
		{
			name: "no memory hierarchy is unknown", self: "5:cpu,cpuacct:/x\n", mounts: v2Mount + v1Mount,
			ok: false,
		},
		{
			name: "a hierarchy mounted at / is walked to its root", self: "0::/a/b\n",
			mounts: "30 23 0:26 / / rw - cgroup2 cgroup2 rw\n",
			files:  map[string]string{"/a/b/memory.max": "max", "/a/memory.max": "1073741824", "/memory.max": "max"},
			limit:  1 << 30, limited: true, ok: true,
		},
		{
			name: "a root outside the namespace is unknown", self: "0::/\n",
			mounts: "30 23 0:26 /.. /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n",
			files:  map[string]string{"/sys/fs/cgroup/memory.max": "1073741824"},
			ok:     false,
		},
		{
			name: "a path outside every mounted root is unknown", self: "0::/other\n",
			mounts: "30 23 0:26 /docker/abc /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n",
			files:  map[string]string{"/sys/fs/cgroup/memory.max": "1073741824"},
			ok:     false,
		},
	} {
		t.Run(c.name, func(t *testing.T) {
			read := func(p string) ([]byte, error) {
				if s, ok := c.files[p]; ok {
					return []byte(s), nil
				}
				return nil, fs.ErrNotExist
			}
			limit, limited, ok := cgroupMemoryLimit(c.self, c.mounts, read)
			if limit != c.limit || limited != c.limited || ok != c.ok {
				t.Errorf("= %d, %v, %v; want %d, %v, %v", limit, limited, ok, c.limit, c.limited, c.ok)
			}
		})
	}
}

func TestUnescapeMountinfo(t *testing.T) {
	for in, want := range map[string]string{
		`/plain`:             "/plain",
		`/a\040b`:            "/a b",
		`/t\011ab\012nl\134`: "/t\tab\nnl\\",
		`/short\04`:          `/short\04`,
		`/bad\999`:           `/bad\999`,
	} {
		if got := unescapeMountinfo(in); got != want {
			t.Errorf("unescapeMountinfo(%q) = %q, want %q", in, got, want)
		}
	}
}
