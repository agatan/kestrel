package zip

import (
	"bytes"
	"compress/flate"
	"encoding/binary"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

type testEntry struct {
	name    string
	data    []byte // nil: a directory
	deflate bool
}

// buildZip is a minimal zip writer (port of the Rust test helper build_zip).
func buildZip(t testing.TB, entries []testEntry, prefix []byte) []byte {
	out := slices.Clone(prefix)
	var cen []byte
	le16 := func(b []byte, v int) []byte { return binary.LittleEndian.AppendUint16(b, uint16(v)) }
	le32 := func(b []byte, v int) []byte { return binary.LittleEndian.AppendUint32(b, uint32(v)) }
	for _, e := range entries {
		method, payload := 0, e.data
		if e.deflate {
			method = 8
			var b bytes.Buffer
			w, err := flate.NewWriter(&b, flate.DefaultCompression)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := w.Write(e.data); err != nil {
				t.Fatal(err)
			}
			if err := w.Close(); err != nil {
				t.Fatal(err)
			}
			payload = b.Bytes()
		}
		loc := len(out) - len(prefix)
		out = le32(out, locSig)
		out = append(out, 20, 0, 0, 0)
		out = le16(out, method)
		out = append(out, make([]byte, 8)...) // time, date, crc
		out = le32(out, len(payload))
		out = le32(out, len(e.data))
		out = le16(out, len(e.name))
		out = le16(out, 0)
		out = append(out, e.name...)
		out = append(out, payload...)

		cen = le32(cen, cenSig)
		cen = append(cen, 20, 0, 20, 0, 0, 0)
		cen = le16(cen, method)
		cen = append(cen, make([]byte, 8)...)
		cen = le32(cen, len(payload))
		cen = le32(cen, len(e.data))
		cen = le16(cen, len(e.name))
		cen = append(cen, make([]byte, 12)...) // extra, comment, disk, iattr, eattr
		cen = le32(cen, loc)
		cen = append(cen, e.name...)
	}
	cdOffset := len(out) - len(prefix)
	out = append(out, cen...)
	out = le32(out, eocdSig)
	out = append(out, 0, 0, 0, 0)
	out = le16(out, len(entries))
	out = le16(out, len(entries))
	out = le32(out, len(cen))
	out = le32(out, cdOffset)
	return le16(out, 0)
}

func mustRead(t *testing.T, a *Archive, name string) []byte {
	t.Helper()
	data, ok, err := a.Read(name, nil)
	if err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	if !ok {
		t.Fatalf("%s: not found", name)
	}
	return data
}

func TestReadsStoredAndDeflatedEntries(t *testing.T) {
	big := bytes.Repeat([]byte{7}, 5000)
	data := buildZip(t, []testEntry{{"a/", nil, false}, {"a/B.class", []byte("stored-bytes"), false}, {"a/C.class", big, true}}, nil)
	// Through a real file and mmap, as the classpath opens jars.
	path := filepath.Join(t.TempDir(), "basic.jar")
	if err := os.WriteFile(path, data, 0o644); err != nil {
		t.Fatal(err)
	}
	a, err := Open(path, DefaultRelease)
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if err := a.Close(); err != nil {
			t.Fatal(err)
		}
	}()
	if a.Len() != 2 {
		t.Fatalf("len %d", a.Len())
	}
	if got := mustRead(t, a, "a/B.class"); string(got) != "stored-bytes" {
		t.Fatalf("%q", got)
	}
	if got := mustRead(t, a, "a/C.class"); !bytes.Equal(got, big) {
		t.Fatal("deflated entry differs")
	}
	if _, ok, err := a.Read("a/D.class", nil); ok || err != nil {
		t.Fatalf("missing entry: ok=%v err=%v", ok, err)
	}
	if !a.Index().HasPackage("a") {
		t.Fatal("package a")
	}
}

func TestHonoursPrependedData(t *testing.T) {
	a, err := FromBytes("prefixed.jar", buildZip(t, []testEntry{{"x.txt", []byte("hi"), true}}, []byte("#!/bin/sh\nexec java -jar $0\n")), DefaultRelease)
	if err != nil {
		t.Fatal(err)
	}
	if got := mustRead(t, a, "x.txt"); string(got) != "hi" {
		t.Fatalf("%q", got)
	}
}

func TestMultiReleaseOverlay(t *testing.T) {
	data := buildZip(t, []testEntry{
		{"META-INF/MANIFEST.MF", []byte("Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n"), true},
		{"p/A.class", []byte("base"), false},
		{"META-INF/versions/9/p/A.class", []byte("v9"), false},
		{"META-INF/versions/11/p/A.class", []byte("v11"), false},
		{"META-INF/versions/25/p/A.class", []byte("v25"), false},
		{"META-INF/versions/9/module-info.class", []byte("mod"), false},
	}, nil)
	a, err := FromBytes("mr.jar", data, 21)
	if err != nil {
		t.Fatal(err)
	}
	if !a.IsMultiRelease() {
		t.Fatal("not multi-release")
	}
	for name, want := range map[string]string{"p/A.class": "v11", "module-info.class": "mod", "META-INF/versions/25/p/A.class": "v25"} {
		if got := mustRead(t, a, name); string(got) != want {
			t.Fatalf("%s: %q, want %q", name, got, want)
		}
	}
	a8, err := FromBytes("mr.jar", data, 8)
	if err != nil {
		t.Fatal(err)
	}
	if got := mustRead(t, a8, "p/A.class"); string(got) != "base" {
		t.Fatalf("release 8: %q", got)
	}
	if _, ok, _ := a8.Read("module-info.class", nil); ok {
		t.Fatal("release 8 sees module-info.class")
	}
}

func TestVersionsIgnoredWithoutManifestFlag(t *testing.T) {
	a, err := FromBytes("not-mr.jar", buildZip(t, []testEntry{{"p/A.class", []byte("base"), false}, {"META-INF/versions/11/p/A.class", []byte("v11"), false}}, nil), 21)
	if err != nil {
		t.Fatal(err)
	}
	if a.IsMultiRelease() {
		t.Fatal("multi-release")
	}
	if got := mustRead(t, a, "p/A.class"); string(got) != "base" {
		t.Fatalf("%q", got)
	}
}

func TestDuplicateNamesLastWins(t *testing.T) {
	a, err := FromBytes("dup.jar", buildZip(t, []testEntry{{"d.txt", []byte("first"), false}, {"d.txt", []byte("second"), false}}, nil), 21)
	if err != nil {
		t.Fatal(err)
	}
	if got := mustRead(t, a, "d.txt"); string(got) != "second" {
		t.Fatalf("%q", got)
	}
}

func TestRejectsGarbageWithoutPanicking(t *testing.T) {
	for _, b := range [][]byte{nil, make([]byte, 100), []byte("PK\x05\x06")} {
		if _, err := FromBytes("garbage.jar", b, 21); err == nil {
			t.Fatalf("%q accepted", b)
		}
	}
	data := buildZip(t, []testEntry{{"a.txt", []byte("abc"), true}}, nil)
	// Corrupt every byte in turn: opening and reading must never panic.
	for i := range data {
		orig := data[i]
		data[i] = orig + 0x55
		if a, err := FromBytes("fuzz.jar", data, 21); err == nil {
			a.Index().Files(func(name string, payload uint32) bool {
				_, _ = a.ReadEntry(payload, name, nil)
				return true
			})
		}
		data[i] = orig
	}
}

func TestManifestParsing(t *testing.T) {
	for manifest, want := range map[string]bool{
		"Manifest-Version: 1.0\nmulti-release:  TRUE \n": true,
		"Manifest-Version: 1.0\n\nMulti-Release: true\n": false,
		"Multi-Rel\r\n ease: true\r\n":                   true,
	} {
		if got := manifestIsMultiRelease([]byte(manifest)); got != want {
			t.Errorf("%q: %v", manifest, got)
		}
	}
}

func TestNameIndexGroupsByPackageAndRegistersAncestors(t *testing.T) {
	var b NameIndexBuilder
	b.AddFile("a/b/C.class", 1, 0)
	b.AddFile("a/b/c/D.class", 2, 0)
	b.AddFile("a/b/E.class", 3, 0)
	b.AddFile("Top.class", 4, 0)
	b.AddDir("empty/dir/")
	x := b.Build()
	for name, want := range map[string]uint32{"a/b/C.class": 1, "a/b/c/D.class": 2, "a/b/E.class": 3, "Top.class": 4} {
		if got, ok := x.Find(name); !ok || got != want {
			t.Errorf("%s: %d %v", name, got, ok)
		}
	}
	if _, ok := x.Find("a/b/X.class"); ok {
		t.Error("a/b/X.class found")
	}
	for pkg, want := range map[string]bool{"a": true, "a/b/c": true, "empty": true, "empty/dir": true, "": true, "a/b/C.class": false} {
		if x.HasPackage(pkg) != want {
			t.Errorf("HasPackage(%q) != %v", pkg, want)
		}
	}
	var names []string
	x.FilesInPackage("a/b", func(name string, _ uint32) bool {
		names = append(names, name)
		return true
	})
	if !slices.Equal(names, []string{"C.class", "E.class"}) {
		t.Errorf("files in a/b: %v", names)
	}
}

func TestNameIndexDuplicatesResolveByRankThenLastInsertion(t *testing.T) {
	var b NameIndexBuilder
	b.AddFile("x/A.class", 1, 0)
	b.AddFile("x/A.class", 2, 0)
	b.AddFile("x/B.class", 3, 11)
	b.AddFile("x/B.class", 4, 9)
	b.AddFile("x/B.class", 5, 0)
	x := b.Build()
	if got, _ := x.Find("x/A.class"); got != 2 {
		t.Errorf("A: %d", got)
	}
	if got, _ := x.Find("x/B.class"); got != 3 {
		t.Errorf("B: %d", got)
	}
	if x.Len() != 2 {
		t.Errorf("len %d", x.Len())
	}
}

// A declared size above MaxEntrySize is refused before anything is allocated.
func TestEntrySizeLimit(t *testing.T) {
	a := &Archive{path: "big.jar"}
	if _, err := a.inflate(make([]byte, 4<<20), 1<<32, "e", nil); err == nil || !strings.Contains(err.Error(), "limit") {
		t.Fatalf("err = %v", err)
	}
}

// An end-of-central-directory signature inside the archive comment does not hide the real
// record (java.util.zip.ZipFile keeps searching backwards).
func TestFakeEOCDInComment(t *testing.T) {
	data := buildZip(t, []testEntry{{"a.txt", []byte("abc"), true}}, nil)
	comment := append([]byte("note PK\x05\x06"), make([]byte, 30)...)
	binary.LittleEndian.PutUint16(data[len(data)-2:], uint16(len(comment)))
	data = append(data, comment...)
	a, err := FromBytes("comment.jar", data, 21)
	if err != nil {
		t.Fatal(err)
	}
	if got := mustRead(t, a, "a.txt"); string(got) != "abc" {
		t.Fatalf("%q", got)
	}
}

// Continuation lines are joined in linear time.
func TestManifestLongContinuation(t *testing.T) {
	var b strings.Builder
	b.WriteString("Class-Path: a\r\n")
	for range 200_000 {
		b.WriteString(" more-path-segments.jar\r\n")
	}
	b.WriteString("Multi-Release: true\r\n")
	start := time.Now()
	if !manifestIsMultiRelease([]byte(b.String())) {
		t.Fatal("Multi-Release not found")
	}
	if d := time.Since(start); d > 2*time.Second {
		t.Fatalf("took %v", d)
	}
}
