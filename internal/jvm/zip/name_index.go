package zip

// Package-grouped index of the file names inside one classpath root (a jar or a directory):
// the port of crates/kestrel_jvm/src/name_index.rs. Names live in one buffer; files are sorted by
// (package, file name), so a package is a contiguous range and a lookup is a map probe plus a
// binary search.

import (
	"errors"
	"math"
	"slices"
	"sort"
	"strings"
)

type slot struct {
	nameStart, nameLen, dirLen uint32
	payload                    uint32
}

// NameIndex maps paths to payloads (entry numbers).
type NameIndex struct {
	names    string
	slots    []slot
	packages map[string][2]uint32
}

// NameIndexBuilder collects names; Build sorts and deduplicates them.
type NameIndexBuilder struct {
	names        strings.Builder
	slots        []rankedSlot
	explicitDirs []string
}

type rankedSlot struct {
	s    slot
	rank uint32
	seq  int
}

// MaxNameBytes bounds the total length of the names of one index (offsets are uint32).
const MaxNameBytes = math.MaxUint32

// AddFile adds a file; it fails when the names would exceed MaxNameBytes.
// Grow reserves room for files more files whose names total nameBytes bytes.
func (b *NameIndexBuilder) Grow(nameBytes, files int) {
	b.names.Grow(nameBytes)
	b.slots = slices.Grow(b.slots, files)
}

// AddFile adds a file; name is copied (it may be a view of the archive's bytes).
func (b *NameIndexBuilder) AddFile(name string, payload, rank uint32) error {
	if uint64(b.names.Len())+uint64(len(name)) > MaxNameBytes {
		return errors.New("name index: names exceed 4 GiB")
	}
	start := uint32(b.names.Len())
	b.names.WriteString(name)
	dirLen := uint32(0)
	if i := strings.LastIndexByte(name, '/'); i >= 0 {
		dirLen = uint32(i)
	}
	b.slots = append(b.slots, rankedSlot{slot{start, uint32(len(name)), dirLen, payload}, rank, len(b.slots)})
	return nil
}

func (b *NameIndexBuilder) AddDir(dir string) {
	if dir = strings.TrimRight(dir, "/"); dir != "" {
		b.explicitDirs = append(b.explicitDirs, dir)
	}
}

func splitDir(full string, dirLen uint32) (string, string) {
	if dirLen == 0 && !strings.HasPrefix(full, "/") {
		return "", full
	}
	return full[:dirLen], full[dirLen+1:]
}

func (b *NameIndexBuilder) Build() *NameIndex {
	names := b.names.String()
	key := func(s *slot) (string, string) {
		return splitDir(names[s.nameStart:s.nameStart+s.nameLen], s.dirLen)
	}
	// Equal names: the higher rank wins, then the later insertion ("last wins").
	slices.SortFunc(b.slots, func(x, y rankedSlot) int {
		xd, xf := key(&x.s)
		yd, yf := key(&y.s)
		if c := strings.Compare(xd, yd); c != 0 {
			return c
		}
		if c := strings.Compare(xf, yf); c != 0 {
			return c
		}
		if x.rank != y.rank {
			if x.rank < y.rank {
				return -1
			}
			return 1
		}
		return x.seq - y.seq
	})
	deduped := make([]slot, 0, len(b.slots))
	for _, r := range b.slots {
		if n := len(deduped); n > 0 {
			ld, lf := key(&deduped[n-1])
			rd, rf := key(&r.s)
			if ld == rd && lf == rf {
				deduped[n-1] = r.s
				continue
			}
		}
		deduped = append(deduped, r.s)
	}
	packages := map[string][2]uint32{}
	for i := 0; i < len(deduped); {
		dir, _ := key(&deduped[i])
		start := i
		for i < len(deduped) {
			if d, _ := key(&deduped[i]); d != dir {
				break
			}
			i++
		}
		packages[dir] = [2]uint32{uint32(start), uint32(i)}
	}
	pending := make([]string, 0, len(packages)+len(b.explicitDirs))
	for d := range packages {
		pending = append(pending, d)
	}
	pending = append(pending, b.explicitDirs...)
	for _, d := range pending {
		for {
			if _, ok := packages[d]; !ok {
				packages[d] = [2]uint32{}
			}
			i := strings.LastIndexByte(d, '/')
			if i < 0 {
				break
			}
			d = d[:i]
		}
	}
	if _, ok := packages[""]; !ok {
		packages[""] = [2]uint32{}
	}
	return &NameIndex{names: names, slots: deduped, packages: packages}
}

func (x *NameIndex) fullName(s *slot) string { return x.names[s.nameStart : s.nameStart+s.nameLen] }

func (x *NameIndex) fileName(s *slot) string {
	_, f := splitDir(x.fullName(s), s.dirLen)
	return f
}

// Find is the payload of path.
func (x *NameIndex) Find(path string) (uint32, bool) {
	dir, file := "", path
	if i := strings.LastIndexByte(path, '/'); i >= 0 {
		dir, file = path[:i], path[i+1:]
	}
	r, ok := x.packages[dir]
	if !ok {
		return 0, false
	}
	slots := x.slots[r[0]:r[1]]
	i := sort.Search(len(slots), func(k int) bool { return x.fileName(&slots[k]) >= file })
	if i < len(slots) && x.fileName(&slots[i]) == file {
		return slots[i].payload, true
	}
	return 0, false
}

func (x *NameIndex) HasPackage(pkg string) bool {
	_, ok := x.packages[pkg]
	return ok
}

// FilesInPackage calls f with the file names (without the directory) of pkg and their payloads.
func (x *NameIndex) FilesInPackage(pkg string, f func(name string, payload uint32) bool) {
	r := x.packages[pkg]
	for i := r[0]; i < r[1]; i++ {
		if !f(x.fileName(&x.slots[i]), x.slots[i].payload) {
			return
		}
	}
}

// Packages calls f with every package (directory) name.
func (x *NameIndex) Packages(f func(string) bool) {
	for p := range x.packages {
		if !f(p) {
			return
		}
	}
}

// Files calls f with every full path and its payload, sorted by (package, file name).
func (x *NameIndex) Files(f func(name string, payload uint32) bool) {
	for i := range x.slots {
		if !f(x.fullName(&x.slots[i]), x.slots[i].payload) {
			return
		}
	}
}

func (x *NameIndex) Len() int { return len(x.slots) }
