package perfcount

import (
	"errors"
	"fmt"
	"os"
	"runtime"
	"runtime/pprof"
	"sync"
)

// KESTREL_MEMPROFILE_AT=<point> moves the KESTREL_MEMPROFILE heap profile from the end of the run to
// a named point of it, after a collection there: "body-end" is the end of the body phase
// (every file resolved, checked and linted, the phase still held), where the live heap peaks.
var memProfileAt = os.Getenv("KESTREL_MEMPROFILE_AT")

// HeapProfileAtExit: KESTREL_MEMPROFILE is written at the end of the run (no KESTREL_MEMPROFILE_AT).
func HeapProfileAtExit() bool { return memProfileAt == "" }

var heapSnapshotOnce sync.Once

// HeapSnapshot writes the KESTREL_MEMPROFILE heap profile when KESTREL_MEMPROFILE_AT names point
// (once per process; nothing otherwise).
func HeapSnapshot(point string) error {
	path := os.Getenv("KESTREL_MEMPROFILE")
	if path == "" || memProfileAt != point {
		return nil
	}
	var err error
	heapSnapshotOnce.Do(func() {
		runtime.GC()
		f, cerr := os.Create(path)
		if cerr != nil {
			err = cerr
			return
		}
		err = errors.Join(pprof.Lookup("heap").WriteTo(f, 0), f.Close())
	})
	if err != nil {
		return fmt.Errorf("KESTREL_MEMPROFILE_AT=%s: %w", point, err)
	}
	return nil
}
