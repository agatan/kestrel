// Package zip reads jars through a read-only memory mapping (port of crates/kestrel_jvm/src/zip.rs).
// Opening parses only the end-of-central-directory record and the central directory into a
// NameIndex; entry data is located and inflated on demand.
//
// Behaviour follows java.util.zip.ZipFile / java.util.jar.JarFile:
//   - entry names are decoded as UTF-8 regardless of the language-encoding flag; a malformed
//     name rejects the archive (ZipException: invalid CEN header (bad entry name)),
//   - the central directory is walked by size, not by the (possibly overflowed) entry count,
//   - data prepended before the archive (self-extracting jars) is honoured,
//   - duplicate names: the last central directory record wins,
//   - CRCs are not verified (as with ZipFile's inflater streams),
//   - multi-release jars (Multi-Release: true in the main manifest section) expose
//     META-INF/versions/N/x as x for 9 <= N <= release, the highest N winning; the versioned
//     paths stay addressable under their own names, like JarFile.getEntry.
package zip

import (
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
	"syscall"
	"unicode/utf8"
	"unsafe"
)

// DefaultRelease is the JDK release multi-release jars are read for.
const DefaultRelease = 21

const (
	eocdSig         = 0x06054b50
	eocdLen         = 22
	zip64LocatorSig = 0x07064b50
	zip64LocatorLen = 20
	zip64EOCDSig    = 0x06064b50
	cenSig          = 0x02014b50
	cenLen          = 46
	locSig          = 0x04034b50
	locLen          = 30
	maxComment      = 0xFFFF
	methodStored    = 0
	methodDeflated  = 8
	// MaxEntrySize is the largest entry read: kotlinc reads entries into a ByteArray, whose
	// length is an int. A larger declared size is an error, not an allocation.
	MaxEntrySize    = 1<<31 - 1
	maxDeflateRatio = 1100
	versionsPrefix  = "META-INF/versions/"
)

// Error is a malformed or unreadable archive or entry.
type Error struct {
	Path   string
	Entry  string
	Reason string
}

func (e *Error) Error() string {
	if e.Entry != "" {
		return fmt.Sprintf("zip entry %s in %s: %s", e.Entry, e.Path, e.Reason)
	}
	return fmt.Sprintf("malformed zip %s: %s", e.Path, e.Reason)
}

type rawEntry struct {
	localHeader      uint64
	compressedSize   uint64
	uncompressedSize uint64
	method           uint16
	flags            uint16
}

// Archive is an open jar. It is safe for concurrent use.
type Archive struct {
	path         string
	data         []byte
	entries      []rawEntry
	index        *NameIndex
	multiRelease bool
	// mapped: data is an mmap of the file, released by Close.
	mapped bool
}

func le16(d []byte, at int) uint16 { return binary.LittleEndian.Uint16(d[at:]) }
func le32(d []byte, at int) uint32 { return binary.LittleEndian.Uint32(d[at:]) }
func le64(d []byte, at int) uint64 { return binary.LittleEndian.Uint64(d[at:]) }

func (a *Archive) malformed(reason string) error { return &Error{Path: a.path, Reason: reason} }

// Open maps and indexes the jar at path for JDK release (multi-release jars).
func Open(path string, release uint32) (*Archive, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil {
		return nil, err
	}
	if st.Size() < eocdLen {
		return nil, &Error{Path: path, Reason: "file too small to be a zip"}
	}
	data, err := syscall.Mmap(int(f.Fd()), 0, int(st.Size()), syscall.PROT_READ, syscall.MAP_SHARED)
	if err != nil {
		return nil, fmt.Errorf("mmap %s: %w", path, err)
	}
	a, err := FromBytes(path, data, release)
	if err != nil {
		return nil, errors.Join(err, syscall.Munmap(data))
	}
	a.mapped = true
	return a, nil
}

// Close unmaps an archive opened by Open; slices returned by Read of stored entries become
// invalid. It does nothing for an archive made by FromBytes.
func (a *Archive) Close() error {
	if !a.mapped {
		return nil
	}
	a.mapped = false
	return syscall.Munmap(a.data)
}

// FromBytes indexes an archive held in memory.
func FromBytes(path string, data []byte, release uint32) (*Archive, error) {
	a := &Archive{path: path, data: data}
	if len(data) < eocdLen {
		return nil, a.malformed("file too small to be a zip")
	}
	cd, err := a.locateCentralDirectory()
	if err != nil {
		return nil, err
	}
	type nameRange struct {
		start, end int
		isDir      bool
	}
	var names []nameRange
	for pos, end := cd.start, cd.start+cd.size; pos < end; {
		e, ns, ne, isDir, next, err := a.parseCEN(pos, end, cd.base)
		if err != nil {
			return nil, err
		}
		a.entries = append(a.entries, e)
		names = append(names, nameRange{ns, ne, isDir})
		pos = next
	}
	hasVersioned := false
	for _, r := range names {
		if !utf8.Valid(data[r.start:r.end]) {
			return nil, a.malformed("invalid CEN header (bad entry name)")
		}
		if bytes.HasPrefix(data[r.start:r.end], []byte(versionsPrefix)) {
			hasVersioned = true
		}
	}
	if hasVersioned {
		// Last record wins, consistent with the index.
		for i := len(names) - 1; i >= 0; i-- {
			r := names[i]
			if !r.isDir && string(data[r.start:r.end]) == "META-INF/MANIFEST.MF" {
				m, err := a.readRaw(uint32(i), "META-INF/MANIFEST.MF", nil)
				if err != nil {
					return nil, err
				}
				a.multiRelease = manifestIsMultiRelease(m)
				break
			}
		}
	}
	var b NameIndexBuilder
	var nameBytes uint64
	for _, r := range names {
		nameBytes += uint64(r.end - r.start)
	}
	// Reserve only within the index's limit (a malformed archive must not size the buffer).
	if nameBytes > MaxNameBytes {
		return nil, a.malformed("name index: names exceed 4 GiB")
	}
	b.Grow(int(nameBytes), len(names))
	for i, r := range names {
		if r.isDir {
			b.AddDir(string(data[r.start:r.end])) // kept: a copy
			continue
		}
		// A view of the archive's bytes: AddFile copies it and nothing else keeps it.
		name := unsafe.String(unsafe.SliceData(data[r.start:r.end]), r.end-r.start)
		if err := b.AddFile(name, uint32(i), 0); err != nil {
			return nil, a.malformed(err.Error())
		}
		if a.multiRelease {
			if v, rest, ok := splitVersioned(name); ok && v >= 9 && v <= release && rest != "" {
				if err := b.AddFile(rest, uint32(i), v); err != nil {
					return nil, a.malformed(err.Error())
				}
			}
		}
	}
	a.index = b.Build()
	return a, nil
}

func (a *Archive) Path() string         { return a.path }
func (a *Archive) IsMultiRelease() bool { return a.multiRelease }
func (a *Archive) Len() int             { return a.index.Len() }
func (a *Archive) Index() *NameIndex    { return a.index }

// Buffer is a reader's inflate buffer. Deflated entries are inflated into it (it grows as
// needed and keeps its capacity across reads); stored entries are returned as slices of the
// read-only mapping and never become part of it. Data inflated into a Buffer is valid until
// the next read into the same Buffer. A nil *Buffer inflates into a new allocation.
type Buffer struct{ b []byte }

// Read returns the content of name: stored entries share the mapping, deflated ones are
// inflated into buf. ok is false when the archive has no such file.
func (a *Archive) Read(name string, buf *Buffer) (data []byte, ok bool, err error) {
	e, found := a.index.Find(name)
	if !found {
		return nil, false, nil
	}
	data, err = a.readRaw(e, name, buf)
	return data, true, err
}

// ReadEntry reads the entry with the given payload (from the index).
func (a *Archive) ReadEntry(entry uint32, name string, buf *Buffer) ([]byte, error) {
	return a.readRaw(entry, name, buf)
}

func (a *Archive) readRaw(entry uint32, name string, buf *Buffer) ([]byte, error) {
	raw, e, err := a.compressed(entry, name)
	if err != nil {
		return nil, err
	}
	switch e.method {
	case methodStored:
		if e.compressedSize != e.uncompressedSize {
			return nil, &Error{Path: a.path, Reason: "entry " + name + ": stored entry with differing sizes"}
		}
		return raw, nil
	case methodDeflated:
		return a.inflate(raw, e.uncompressedSize, name, buf)
	}
	return nil, &Error{Path: a.path, Entry: name, Reason: "unsupported compression method " + strconv.Itoa(int(e.method))}
}

// compressed is the stored data of an entry, as it is in the archive.
func (a *Archive) compressed(entry uint32, name string) ([]byte, rawEntry, error) {
	e := a.entries[entry]
	fail := func(reason string) error {
		return &Error{Path: a.path, Reason: "entry " + name + ": " + reason}
	}
	if e.flags&1 != 0 {
		return nil, e, &Error{Path: a.path, Entry: name, Reason: "is encrypted"}
	}
	if e.localHeader > uint64(len(a.data)) || uint64(len(a.data))-e.localHeader < locLen {
		return nil, e, fail("local header out of bounds")
	}
	loc := int(e.localHeader)
	header := a.data[loc : loc+locLen]
	if le32(header, 0) != locSig {
		return nil, e, fail("bad local header signature")
	}
	start := loc + locLen + int(le16(header, 26)) + int(le16(header, 28))
	if e.compressedSize > uint64(len(a.data)) || start > len(a.data) || uint64(len(a.data)-start) < e.compressedSize {
		return nil, e, fail("entry data out of bounds")
	}
	return a.data[start : start+int(e.compressedSize)], e, nil
}

func (a *Archive) inflate(raw []byte, size uint64, name string, into *Buffer) ([]byte, error) {
	fail := func(reason string) error {
		return &Error{Path: a.path, Entry: name, Reason: "inflate failed: " + reason}
	}
	if size > MaxEntrySize {
		return nil, fail(fmt.Sprintf("declared size %d exceeds the %d-byte limit", size, MaxEntrySize))
	}
	if size > uint64(len(raw))*maxDeflateRatio+1024 {
		return nil, fail(fmt.Sprintf("declared size %d impossible for %d compressed bytes", size, len(raw)))
	}
	n := int(size)
	var buf []byte
	if into != nil {
		buf = into.b
	}
	if cap(buf) < n {
		buf = make([]byte, n)
		if into != nil {
			into.b = buf
		}
	}
	buf = buf[:n]
	got, err := inflate(buf, raw)
	switch {
	case err == nil:
		return buf, nil
	case errors.Is(err, errShort), errors.Is(err, errTruncated) && got < n:
		return nil, fail(fmt.Sprintf("inflated %d bytes, expected %d", got, n))
	}
	return nil, fail(err.Error())
}

func splitVersioned(name string) (uint32, string, bool) {
	rest, ok := strings.CutPrefix(name, versionsPrefix)
	if !ok {
		return 0, "", false
	}
	slash := strings.IndexByte(rest, '/')
	if slash <= 0 {
		return 0, "", false
	}
	digits := rest[:slash]
	for i := 0; i < len(digits); i++ {
		if digits[i] < '0' || digits[i] > '9' {
			return 0, "", false
		}
	}
	v, err := strconv.ParseUint(digits, 10, 32)
	if err != nil {
		return 0, "", false
	}
	return uint32(v), rest[slash+1:], true
}

func manifestIsMultiRelease(manifest []byte) bool {
	text := strings.ToValidUTF8(string(manifest), "�")
	// Continuation lines are joined into the header in a builder: linear in the manifest.
	var header strings.Builder
	have := false
	check := func() bool {
		k, v, ok := strings.Cut(header.String(), ":")
		return have && ok && strings.EqualFold(k, "Multi-Release") && strings.EqualFold(strings.TrimSpace(v), "true")
	}
	for line := range strings.SplitSeq(text, "\n") {
		line = strings.TrimSuffix(line, "\r")
		if line == "" {
			break // end of the main section
		}
		if cont, ok := strings.CutPrefix(line, " "); ok && have {
			header.WriteString(cont)
			continue
		}
		if check() {
			return true
		}
		header.Reset()
		header.WriteString(line)
		have = true
	}
	return check()
}

type centralDirectory struct {
	start, size int
	base        uint64
}

func (a *Archive) locateCentralDirectory() (centralDirectory, error) {
	d := a.data
	n := len(d)
	lowest := max(n-(eocdLen+maxComment), 0)
	// Like java.util.zip.ZipFile's findEND: the last record whose comment ends the file wins.
	// A record that does not (trailing bytes, or a signature inside a comment) counts only if
	// its central directory and first local header are where it says; else the search goes on.
	for pos := n - eocdLen; pos >= lowest; pos-- {
		if le32(d, pos) != eocdSig {
			continue
		}
		if pos+eocdLen+int(le16(d, pos+20)) == n {
			return a.resolveEOCD(pos)
		}
		c, err := a.resolveEOCD(pos)
		if err != nil || c.start+4 > n || le32(d, c.start) != cenSig || c.base+4 > uint64(n) || le32(d, int(c.base)) != locSig {
			continue
		}
		return c, nil
	}
	return centralDirectory{}, a.malformed("end of central directory record not found")
}

func (a *Archive) resolveEOCD(eocd int) (centralDirectory, error) {
	d := a.data
	cdSize := uint64(le32(d, eocd+12))
	cdOffset := uint64(le32(d, eocd+16))
	total := le16(d, eocd+10)
	endPos := uint64(eocd)
	needsZip64 := cdSize == 0xFFFFFFFF || cdOffset == 0xFFFFFFFF || total == 0xFFFF
	if eocd >= zip64LocatorLen && le32(d, eocd-zip64LocatorLen) == zip64LocatorSig {
		z64 := le64(d, eocd-zip64LocatorLen+8)
		if z64 <= uint64(len(d)) && uint64(len(d))-z64 >= 56 && le32(d, int(z64)) == zip64EOCDSig {
			p := int(z64)
			cdSize, cdOffset, endPos = le64(d, p+40), le64(d, p+48), z64
		} else if needsZip64 {
			return centralDirectory{}, a.malformed("invalid zip64 end of central directory")
		}
	} else if needsZip64 && (cdSize == 0xFFFFFFFF || cdOffset == 0xFFFFFFFF) {
		return centralDirectory{}, a.malformed("zip64 archive without zip64 locator")
	}
	if endPos < cdSize || endPos-cdSize < cdOffset {
		return centralDirectory{}, a.malformed("central directory offset out of bounds")
	}
	base := endPos - cdSize - cdOffset
	start := base + cdOffset
	if start > uint64(len(d)) || cdSize > uint64(len(d))-start {
		return centralDirectory{}, a.malformed("central directory out of bounds")
	}
	return centralDirectory{int(start), int(cdSize), base}, nil
}

func (a *Archive) parseCEN(pos, end int, base uint64) (rawEntry, int, int, bool, int, error) {
	d := a.data
	if pos+cenLen > end || le32(d, pos) != cenSig {
		return rawEntry{}, 0, 0, false, 0, a.malformed(fmt.Sprintf("invalid central directory header at %d", pos))
	}
	flags, method := le16(d, pos+8), le16(d, pos+10)
	csize, usize := uint64(le32(d, pos+20)), uint64(le32(d, pos+24))
	nameLen, extraLen, commentLen := int(le16(d, pos+28)), int(le16(d, pos+30)), int(le16(d, pos+32))
	loc := uint64(le32(d, pos+42))
	nameStart := pos + cenLen
	extraStart := nameStart + nameLen
	next := extraStart + extraLen + commentLen
	if next > end {
		return rawEntry{}, 0, 0, false, 0, a.malformed(fmt.Sprintf("central directory header at %d overflows", pos))
	}
	if usize == 0xFFFFFFFF || csize == 0xFFFFFFFF || loc == 0xFFFFFFFF {
		extra := d[extraStart : extraStart+extraLen]
		for len(extra) >= 4 {
			id, size := le16(extra, 0), int(le16(extra, 2))
			if 4+size > len(extra) {
				return rawEntry{}, 0, 0, false, 0, a.malformed("truncated extra field")
			}
			body := extra[4 : 4+size]
			if id == 0x0001 {
				off := 0
				for _, field := range []*uint64{&usize, &csize, &loc} {
					if *field == 0xFFFFFFFF {
						if off+8 > len(body) {
							return rawEntry{}, 0, 0, false, 0, a.malformed("truncated zip64 extra field")
						}
						*field = le64(body, off)
						off += 8
					}
				}
				break
			}
			extra = extra[4+size:]
		}
	}
	if loc > ^uint64(0)-base {
		return rawEntry{}, 0, 0, false, 0, a.malformed("local header offset overflow")
	}
	isDir := nameLen > 0 && d[nameStart+nameLen-1] == '/'
	return rawEntry{loc + base, csize, usize, method, flags}, nameStart, nameStart + nameLen, isDir, next, nil
}
