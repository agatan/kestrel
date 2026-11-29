// Command ktrs is the Go port of the ktrs CLI (see docs/GO_REWRITE.md).
package main

import (
	"os"

	"github.com/agatan/ktrs/go/internal/cli"
)

func main() {
	os.Exit(cli.Run(cli.Env{Args: os.Args[1:], Stdout: os.Stdout, Stderr: os.Stderr}))
}
