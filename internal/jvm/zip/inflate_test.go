package zip

import (
	"bufio"
	"bytes"
	"compress/flate"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"math/rand/v2"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func deflate(t testing.TB, data []byte, level int) []byte {
	var b bytes.Buffer
	w, err := flate.NewWriter(&b, level)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := w.Write(data); err != nil {
		t.Fatal(err)
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
	return b.Bytes()
}

// samples are inputs of every block kind: tiny (fixed codes), text and binary (dynamic codes),
// incompressible (stored at level 0 and as fallback), long runs (overlapping copies).
func samples() [][]byte {
	r := rand.New(rand.NewPCG(1, 2))
	random := make([]byte, 200_000)
	for i := range random {
		random[i] = byte(r.Uint32())
	}
	var text strings.Builder
	for i := range 20_000 {
		fmt.Fprintf(&text, "fun f%d(x: Int): Int = x * %d // %s\n", i%97, i, strings.Repeat("ab", i%7))
	}
	skewed := make([]byte, 100_000)
	for i := range skewed {
		// A geometric distribution gives long Huffman codes (subtables).
		v := 0
		for v < 255 && r.Uint32()&1 == 0 {
			v++
		}
		skewed[i] = byte(v)
	}
	return [][]byte{
		{}, {0}, []byte("a"), []byte("hello, hello, hello"),
		bytes.Repeat([]byte{'x'}, 100_000), bytes.Repeat([]byte("abc"), 50_000),
		random[:1000], random, []byte(text.String()), skewed,
	}
}

var levels = []int{flate.HuffmanOnly, flate.NoCompression, flate.BestSpeed, 5, flate.BestCompression}

func TestInflateRoundTrip(t *testing.T) {
	for i, data := range samples() {
		for _, level := range levels {
			c := deflate(t, data, level)
			dst := make([]byte, len(data))
			if n, err := inflate(dst, c); err != nil || n != len(data) || !bytes.Equal(dst, data) {
				t.Fatalf("sample %d level %d: n=%d err=%v equal=%v", i, level, n, err, bytes.Equal(dst, data))
			}
			if len(data) > 0 {
				if _, err := inflate(make([]byte, len(data)-1), c); !errors.Is(err, errOverflow) {
					t.Fatalf("sample %d level %d, short buffer: %v", i, level, err)
				}
			}
			if _, err := inflate(make([]byte, len(data)+1), c); !errors.Is(err, errShort) {
				t.Fatalf("sample %d level %d, long buffer: %v", i, level, err)
			}
			if len(c) > 1 {
				if _, err := inflate(make([]byte, len(data)), c[:len(c)-1]); err == nil {
					t.Fatalf("sample %d level %d: truncated stream accepted", i, level)
				}
			}
		}
	}
}

// classify is the outcome of inflating src into size bytes, in the terms of zlibOutcome.
func classify(src []byte, size int) string {
	dst := make([]byte, size)
	_, err := inflate(dst, src)
	var ie *inflateError
	switch {
	case err == nil:
		sum := sha256.Sum256(dst)
		return "ok " + hex.EncodeToString(sum[:])
	case errors.Is(err, errOverflow):
		return "overflow"
	case errors.Is(err, errShort):
		return "short"
	case errors.Is(err, errTruncated):
		return "truncated"
	case errors.As(err, &ie):
		return "error " + ie.msg
	}
	return "unexpected " + err.Error()
}

// zlibScript inflates each "<size> <hex>" line with the system libz (raw deflate, one inflate
// call with size+1 bytes of output room) and prints the outcome in the terms of classify: a
// stream that writes past size is "overflow", even when zlib fails later.
const zlibScript = `
import sys, ctypes, ctypes.util, hashlib
z = ctypes.CDLL(ctypes.util.find_library("z"))
class Stream(ctypes.Structure):
    _fields_ = [("next_in", ctypes.c_void_p), ("avail_in", ctypes.c_uint), ("total_in", ctypes.c_ulong),
                ("next_out", ctypes.c_void_p), ("avail_out", ctypes.c_uint), ("total_out", ctypes.c_ulong),
                ("msg", ctypes.c_char_p), ("state", ctypes.c_void_p), ("zalloc", ctypes.c_void_p),
                ("zfree", ctypes.c_void_p), ("opaque", ctypes.c_void_p), ("data_type", ctypes.c_int),
                ("adler", ctypes.c_ulong), ("reserved", ctypes.c_ulong)]
z.zlibVersion.restype = ctypes.c_char_p
version = z.zlibVersion()
def outcome(data, n):
    s = Stream()
    if z.inflateInit2_(ctypes.byref(s), -15, version, ctypes.sizeof(s)) != 0:
        raise RuntimeError("inflateInit2")
    src = ctypes.create_string_buffer(data, len(data))
    dst = ctypes.create_string_buffer(n + 1)
    s.next_in, s.avail_in = ctypes.cast(src, ctypes.c_void_p), len(data)
    s.next_out, s.avail_out = ctypes.cast(dst, ctypes.c_void_p), n + 1
    ret = z.inflate(ctypes.byref(s), 0)
    out, msg = s.total_out, s.msg
    z.inflateEnd(ctypes.byref(s))
    if out > n:
        return "overflow"
    if ret == -3:
        return "error " + msg.decode()
    if ret != 1:
        return "truncated"
    return "ok " + hashlib.sha256(dst.raw[:n]).hexdigest() if out == n else "short"
for line in sys.stdin:
    n, h = line.split()
    print(outcome(bytes.fromhex(h) if h != "-" else b"", int(n)))
`

// sameOutcome compares outcomes; Apple's libz reports both invalid codes of its fast path as
// "invalid literal/length/distance code" (stock zlib, as bundled with the JDK, does not).
func sameOutcome(zlib, got string) bool {
	if zlib == "error invalid literal/length/distance code" {
		return got == "error invalid literal/length code" || got == "error invalid distance code"
	}
	return zlib == got
}

type stream struct {
	data []byte
	size int
}

func mutants(seed uint64, valid []stream, n int) []stream {
	r := rand.New(rand.NewPCG(seed, 7))
	out := make([]stream, 0, n)
	for len(out) < n {
		s := valid[r.IntN(len(valid))]
		d := bytes.Clone(s.data)
		if len(d) == 0 {
			d = []byte{0}
		}
		// Mutate near the start often: block headers and code tables live there.
		at := r.IntN(len(d))
		if r.IntN(2) == 0 {
			at = r.IntN(min(len(d), 64))
		}
		switch r.IntN(5) {
		case 0:
			d[at] ^= 1 << r.IntN(8)
		case 1:
			d[at] = byte(r.Uint32())
		case 2:
			d = d[:at]
		case 3:
			d = append(d[:at], append([]byte{byte(r.Uint32())}, d[at:]...)...)
		case 4:
			for i := at; i < min(len(d), at+8); i++ {
				d[i] = byte(r.Uint32())
			}
		}
		out = append(out, stream{d, s.size})
	}
	return out
}

// The decoder accepts and rejects the same streams as zlib (the JDK's inflater), with the same
// output and, for corrupt data, the same message.
func TestInflateMatchesZlib(t *testing.T) {
	python, err := exec.LookPath("python3")
	if err != nil {
		t.Skip("python3 (with zlib) not found")
	}
	var valid []stream
	for _, data := range samples() {
		if len(data) > 20_000 {
			data = data[:20_000]
		}
		for _, level := range levels {
			valid = append(valid, stream{deflate(t, data, level), len(data)})
		}
	}
	// Hand-made blocks: fixed and dynamic headers with every kind of damage come from mutants.
	all := append(append([]stream{}, valid...), mutants(1, valid, 20_000)...)
	var in bytes.Buffer
	for _, s := range all {
		h := hex.EncodeToString(s.data)
		if h == "" {
			h = "-"
		}
		fmt.Fprintf(&in, "%d %s\n", s.size, h)
	}
	cmd := exec.Command(python, "-I", "-c", zlibScript)
	cmd.Stdin = &in
	cmd.Stderr = os.Stderr
	out, err := cmd.Output()
	if err != nil {
		t.Fatal(err)
	}
	sc := bufio.NewScanner(bytes.NewReader(out))
	kinds := map[string]int{}
	bad := 0
	for i := 0; sc.Scan(); i++ {
		want := sc.Text()
		got := classify(all[i].data, all[i].size)
		kinds[strings.Fields(want)[0]]++
		if !sameOutcome(want, got) {
			bad++
			if bad <= 10 {
				t.Errorf("stream %d (%d bytes, size %d): zlib %q, go %q", i, len(all[i].data), all[i].size, want, got)
			}
		}
	}
	if err := sc.Err(); err != nil {
		t.Fatal(err)
	}
	t.Logf("%d streams, zlib outcomes %v, %d differ", len(all), kinds, bad)
}

// Every deflated entry of real jars (KESTREL_JVM_ROOTS, else the Kotlin stdlib of the Gradle
// distribution) inflates to the bytes compress/flate produces.
func TestInflateRealJars(t *testing.T) {
	var jars []string
	if env := os.Getenv("KESTREL_JVM_ROOTS"); env != "" {
		for _, p := range strings.Split(env, ":") {
			if strings.HasSuffix(p, ".jar") {
				jars = append(jars, p)
			}
		}
	} else {
		home, err := os.UserHomeDir()
		if err != nil {
			t.Fatal(err)
		}
		jars, err = filepath.Glob(filepath.Join(home, ".gradle/wrapper/dists/*/*/*/lib/kotlin-stdlib-*.jar"))
		if err != nil {
			t.Fatal(err)
		}
	}
	if len(jars) == 0 {
		t.Skip("no jar found (set KESTREL_JVM_ROOTS)")
	}
	for _, path := range jars {
		a, err := Open(path, DefaultRelease)
		if err != nil {
			t.Fatal(err)
		}
		n := 0
		for i := range a.entries {
			raw, e, err := a.compressed(uint32(i), "")
			if err != nil {
				t.Fatal(err)
			}
			if e.method != methodDeflated {
				continue
			}
			want, err := io.ReadAll(flate.NewReader(bytes.NewReader(raw)))
			if err != nil {
				t.Fatal(err)
			}
			got, err := a.inflate(raw, e.uncompressedSize, "", nil)
			if err != nil || !bytes.Equal(got, want) {
				t.Fatalf("%s entry %d: err=%v equal=%v", path, i, err, bytes.Equal(got, want))
			}
			n++
		}
		if err := a.Close(); err != nil {
			t.Fatal(err)
		}
		t.Logf("%s: %d deflated entries identical", filepath.Base(path), n)
	}
}

// Arbitrary input never panics, and whatever is accepted is what compress/flate produces.
func FuzzInflate(f *testing.F) {
	for _, data := range samples()[:6] {
		for _, level := range levels {
			f.Add(deflate(f, data, level), uint16(len(data)))
		}
	}
	f.Fuzz(func(t *testing.T, src []byte, size uint16) {
		dst := make([]byte, size)
		if _, err := inflate(dst, src); err != nil {
			return
		}
		want, err := io.ReadAll(io.LimitReader(flate.NewReader(bytes.NewReader(src)), int64(size)+1))
		if err == nil && !bytes.Equal(dst, want) {
			t.Fatalf("output differs from compress/flate")
		}
	})
}
