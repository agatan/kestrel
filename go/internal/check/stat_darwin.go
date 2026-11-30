package check

import (
	"os"
	"syscall"
	"time"
)

// fileMetadata is the metadata key of a file (device, inode, size, modification and change
// times) and its latest change.
func fileMetadata(path string) (Key, time.Time, error) {
	info, err := os.Stat(path)
	if err != nil {
		return Key{}, time.Time{}, err
	}
	st, ok := info.Sys().(*syscall.Stat_t)
	if !ok {
		return newHasher("file metadata").u64(uint64(info.Size())).u64(uint64(info.ModTime().UnixNano())).finish(), info.ModTime(), nil
	}
	mtime := time.Unix(st.Mtimespec.Sec, st.Mtimespec.Nsec)
	ctime := time.Unix(st.Ctimespec.Sec, st.Ctimespec.Nsec)
	k := newHasher("file metadata").u64(uint64(st.Dev)).u64(st.Ino).u64(uint64(st.Size)).u64(uint64(mtime.UnixNano())).u64(uint64(ctime.UnixNano())).finish()
	return k, latest(mtime, ctime), nil
}

func latest(a, b time.Time) time.Time {
	if a.After(b) {
		return a
	}
	return b
}
