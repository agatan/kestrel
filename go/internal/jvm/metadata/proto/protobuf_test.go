package proto

import (
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestVarintsAndZigzag(t *testing.T) {
	r := reader{data: []byte{0x96, 0x01, 0x03, 0x04, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01}}
	if v, err := r.varint(); err != nil || v != 150 {
		t.Fatalf("varint %d %v", v, err)
	}
	if v, err := r.sint64(); err != nil || v != -2 {
		t.Fatalf("sint64 %d %v", v, err)
	}
	if v, err := r.sint64(); err != nil || v != 2 {
		t.Fatalf("sint64 %d %v", v, err)
	}
	if v, err := r.int32(); err != nil || v != -1 {
		t.Fatalf("int32 %d %v", v, err)
	}
	if !r.atEnd() {
		t.Fatal("not at end")
	}
	for _, b := range [][]byte{{0x80}, {0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF}} {
		r := reader{data: b}
		if _, err := r.varint(); err == nil {
			t.Fatalf("%x accepted", b)
		}
	}
}

// Like protobuf-java's readRawVarint64, the upper bits of a tenth byte are dropped, not
// rejected (only an eleventh byte is malformed).
func TestTenthVarintByteLikeProtobufJava(t *testing.T) {
	r := reader{data: []byte{0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F}}
	if v, err := r.varint(); err != nil || v != 1<<64-1 {
		t.Fatalf("%x %v", v, err)
	}
}

func TestPackedAndUnpacked(t *testing.T) {
	var out []int32
	r := reader{data: []byte{0x03, 0x01, 0x02, 0x03, 0x07}}
	if err := r.repeatedInt32(LEN, &out); err != nil {
		t.Fatal(err)
	}
	if err := r.repeatedInt32(VARINT, &out); err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(out, []int32{1, 2, 3, 7}) {
		t.Fatal(out)
	}
}

func TestSkipsGroups(t *testing.T) {
	// field 1 start group, field 2 varint, field 1 end group, field 3 varint
	r := reader{data: []byte{0x0B, 0x10, 0x05, 0x0C, 0x18, 0x01}}
	f, wt, ok, err := r.nextField()
	if err != nil || !ok {
		t.Fatal(ok, err)
	}
	if err := r.skip(wt, f); err != nil {
		t.Fatal(err)
	}
	if f, wt, ok, err := r.nextField(); err != nil || !ok || f != 3 || wt != VARINT {
		t.Fatal(f, wt, ok, err)
	}
}

// A singular message field that occurs twice is merged (protobuf semantics), and required
// fields are checked on the merged message, as protobuf-java's isInitialized does.
func TestMergeAndRequired(t *testing.T) {
	// AnnotationValue{annotation: {id: 5}} then {annotation: {argument: [{name_id: 1, value: {}}]}}.
	data := []byte{
		0x42, 0x02, 0x08, 0x05,
		0x42, 0x06, 0x12, 0x04, 0x08, 0x01, 0x12, 0x00,
	}
	v, err := Parse[AnnotationValue](data, true)
	if err != nil {
		t.Fatal(err)
	}
	if v.Annotation == nil || v.Annotation.Id != 5 || len(v.Annotation.Argument) != 1 || v.Annotation.Argument[0].NameId != 1 {
		t.Fatalf("not merged: %+v", v.Annotation)
	}
	// The id arrives in the second occurrence: still initialized after the merge.
	if _, err := Parse[AnnotationValue]([]byte{0x42, 0x06, 0x12, 0x04, 0x08, 0x01, 0x12, 0x00, 0x42, 0x02, 0x08, 0x05}, true); err != nil {
		t.Fatal(err)
	}
	if _, err := Parse[AnnotationValue]([]byte{0x42, 0x00}, true); err == nil || !strings.Contains(err.Error(), "missing required field Annotation.id") {
		t.Fatalf("missing id: %v", err)
	}
	// A malformed stream is reported as such even after a missing required field.
	if _, err := Parse[AnnotationValue]([]byte{0x42, 0x00, 0x08}, true); err == nil || strings.Contains(err.Error(), "required") {
		t.Fatalf("truncated: %v", err)
	}
}

// Merging two levels deep: AnnotationArgument.value occurs twice, and only its second
// occurrence carries value.annotation.id. protobuf-java checks the merged tree, so the parse
// succeeds; a never-supplied id is still reported.
func TestNestedMergeKeepsPresence(t *testing.T) {
	data := []byte{
		0x08, 0x01, // name_id = 1
		0x12, 0x02, 0x42, 0x00, // value { annotation {} }
		0x12, 0x04, 0x42, 0x02, 0x08, 0x05, // value { annotation { id: 5 } }
	}
	a, err := Parse[AnnotationArgument](data, true)
	if err != nil {
		t.Fatal(err)
	}
	if a.Value.Annotation == nil || a.Value.Annotation.Id != 5 {
		t.Fatalf("%+v", a.Value.Annotation)
	}
	if _, err := Parse[AnnotationArgument](data[:6], true); err == nil || !strings.Contains(err.Error(), "Annotation.id") {
		t.Fatalf("missing id: %v", err)
	}
}

// Like protobuf-java's CodedInputStream, a message may nest 100 levels deep, not 101.
func TestRecursionLimit(t *testing.T) {
	nest := func(levels int) []byte {
		var data []byte
		for range levels {
			// Type.flexible_upper_bound (field 5, length-delimited) around the previous level.
			hdr := []byte{0x2A}
			for n := len(data); ; n >>= 7 {
				if n < 0x80 {
					hdr = append(hdr, byte(n))
					break
				}
				hdr = append(hdr, byte(n)|0x80)
			}
			data = append(hdr, data...)
		}
		return data
	}
	if _, err := Parse[Type](nest(recursionLimit), true); err != nil {
		t.Fatalf("nesting %d: %v", recursionLimit, err)
	}
	if _, err := Parse[Type](nest(recursionLimit+1), true); err == nil || !strings.Contains(err.Error(), "recursion limit") {
		t.Fatalf("nesting %d: %v", recursionLimit+1, err)
	}
}

// proto_gen.go is what protogen.py generates from the vendored upstream schema.
func TestGeneratedCodeIsCurrent(t *testing.T) {
	python, err := exec.LookPath("python3")
	if err != nil {
		t.Skip("python3 not found")
	}
	gofmt, err := exec.LookPath("gofmt")
	if err != nil {
		t.Skip("gofmt not found")
	}
	repo, err := filepath.Abs("../../../../..")
	if err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(python, "-I", "go/internal/jvm/metadata/protogen/protogen.py")
	cmd.Dir = repo
	cmd.Env = append(os.Environ(), "PROTOGEN_CHECK=1", "PATH="+filepath.Dir(gofmt)+string(os.PathListSeparator)+os.Getenv("PATH"))
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("protogen check: %v\n%s", err, out)
	}
}
