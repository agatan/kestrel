package cli

import (
	"bytes"
	"testing"
)

func TestCheckJSONOnBadArguments(t *testing.T) {
	var out, errOut bytes.Buffer
	code := Run(Env{Args: []string{"check", "--bogus", "--format", "json"}, Stdout: &out, Stderr: &errOut})
	if code != 2 || !bytes.Contains(out.Bytes(), []byte(`"exitCode": 2`)) {
		t.Fatalf("code %d, stdout %q", code, out.String())
	}
}
