//go:build unix

package perfcount

import "syscall"

// ProcessCPU is the user and system CPU time of the process so far (0: unknown).
func ProcessCPU() int64 {
	var u syscall.Rusage
	if err := syscall.Getrusage(syscall.RUSAGE_SELF, &u); err != nil {
		return 0
	}
	return u.Utime.Nano() + u.Stime.Nano()
}
