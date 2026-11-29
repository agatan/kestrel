package cli

import (
	"bytes"
	"os"
	"regexp"
	"testing"
)

func TestVersionMatchesCargo(t *testing.T) {
	cargo, err := os.ReadFile("../../../Cargo.toml")
	if err != nil {
		t.Fatal(err)
	}
	m := regexp.MustCompile(`(?m)^\[workspace\.package\]\nversion = "([^"]+)"`).FindSubmatch(cargo)
	if m == nil {
		t.Fatal("no [workspace.package] version in Cargo.toml")
	}
	if string(m[1]) != Version {
		t.Fatalf("cli.Version %s, Cargo.toml %s", Version, m[1])
	}
}

func TestCheckJSONOnBadArguments(t *testing.T) {
	var out, errOut bytes.Buffer
	code := Run(Env{Args: []string{"check", "--bogus", "--format", "json"}, Stdout: &out, Stderr: &errOut})
	if code != 2 || !bytes.Contains(out.Bytes(), []byte(`"exitCode": 2`)) {
		t.Fatalf("code %d, stdout %q", code, out.String())
	}
}
