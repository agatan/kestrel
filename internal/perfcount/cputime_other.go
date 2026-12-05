//go:build !unix

package perfcount

// ProcessCPU is the CPU time of the process so far (0: unknown on this platform).
func ProcessCPU() int64 { return 0 }
